//! Versioned `.rmotion` JSON clip format, sampling helpers and kinematic
//! template extraction.

use std::collections::BTreeMap;
use std::fs;

use glam::Quat;
use raiden_avatar::{BoneRole, CORE_BONES};
use serde::Serialize;
use serde_json::Value;

use crate::error::{MotionError, role_from_name, role_name};
use crate::geometry::{
    CORE_BONE_COUNT, absolute_rotations, core_index, is_valid_rotation, mirror_role,
    mirror_rotation, rest_direction, sanitize_normalize, slerp,
};
use crate::solver::SolvedPose;

/// Supported `.rmotion` schema version.
pub const SCHEMA_VERSION: u32 = 1;
/// Number of normalized-phase samples in a [`KinematicTemplate`] reference curve.
pub const PHASE_SAMPLE_COUNT: usize = 65;
/// Minimum primary-driver amplitude (radians, about 20 degrees) for the
/// generic camera counter to treat a template as distinguishable from jitter.
pub const GENERIC_MIN_AMPLITUDE_RAD: f32 = 0.35;
/// Minimum gap between the hysteresis peak/valley thresholds.
pub const GENERIC_MIN_HYSTERESIS_GAP_RAD: f32 = 0.15;
/// Shortest cycle the generic counter accepts (very fast clips are ambiguous).
pub const GENERIC_MIN_CYCLE_SECONDS: f32 = 0.30;
/// Longest cycle the generic counter accepts (longer clips are not rep cycles).
pub const GENERIC_MAX_CYCLE_SECONDS: f32 = 30.0;
/// Core roles the generic 2D camera mappings can measure from COCO-17 points.
pub const GENERIC_2D_ROLES: [BoneRole; 13] = [
    BoneRole::Hips,
    BoneRole::Spine,
    BoneRole::Chest,
    BoneRole::Neck,
    BoneRole::Head,
    BoneRole::LeftUpperArm,
    BoneRole::RightUpperArm,
    BoneRole::LeftForeArm,
    BoneRole::RightForeArm,
    BoneRole::LeftThigh,
    BoneRole::RightThigh,
    BoneRole::LeftShin,
    BoneRole::RightShin,
];

/// Whether `role` has a deterministic 2D COCO-17 angle mapping.
pub fn has_generic_2d_mapping(role: BoneRole) -> bool {
    GENERIC_2D_ROLES.contains(&role)
}

/// One canonical-pose keyframe with root motion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionKeyframe {
    /// Local rotations of the 17 core bones aligned with [`CORE_BONES`].
    pub rotations: [Quat; CORE_BONE_COUNT],
    /// Downward root translation in metres.
    pub hip_drop: f32,
    /// Horizontal root displacement `[x_left, z_forward]`.
    pub root_xz: [f32; 2],
}

impl MotionKeyframe {
    /// Canonical rest pose with no root offset.
    pub fn rest() -> Self {
        Self {
            rotations: [Quat::IDENTITY; CORE_BONE_COUNT],
            hip_drop: 0.0,
            root_xz: [0.0, 0.0],
        }
    }

    /// Validates finite unit quaternions and finite root fields.
    pub fn validate(&self, frame: usize) -> Result<(), MotionError> {
        if !self.hip_drop.is_finite() {
            return Err(MotionError::ClipNonFiniteNumber {
                frame,
                field: "hip_drop".to_string(),
            });
        }
        if !self.root_xz[0].is_finite() || !self.root_xz[1].is_finite() {
            return Err(MotionError::ClipNonFiniteNumber {
                frame,
                field: "root_xz".to_string(),
            });
        }
        for role in CORE_BONES {
            let rotation = self.rotations[core_index(role)];
            if !rotation.is_finite() || !is_valid_rotation(rotation) {
                return Err(MotionError::ClipInvalidQuaternion { frame, role });
            }
        }
        Ok(())
    }

    /// Local rotation of a core role.
    pub fn rotation(&self, role: BoneRole) -> Quat {
        if role.is_core() {
            self.rotations[core_index(role)]
        } else {
            Quat::IDENTITY
        }
    }

    /// Absolute canonical rotations derived from the local hierarchy.
    pub fn absolute_rotations(&self) -> [Quat; CORE_BONE_COUNT] {
        absolute_rotations(&self.rotations)
    }

    /// Mirrors the keyframe left/right across the sagittal plane.
    pub fn mirrored(&self) -> Self {
        let mut rotations = [Quat::IDENTITY; CORE_BONE_COUNT];
        for role in CORE_BONES {
            let source = mirror_role(role);
            rotations[core_index(role)] = mirror_rotation(self.rotations[core_index(source)]);
        }
        Self {
            rotations,
            hip_drop: self.hip_drop,
            root_xz: [-self.root_xz[0], self.root_xz[1]],
        }
    }
}

impl From<SolvedPose> for MotionKeyframe {
    fn from(pose: SolvedPose) -> Self {
        Self {
            rotations: pose.rotations,
            hip_drop: pose.hip_drop,
            root_xz: pose.root_xz,
        }
    }
}

impl From<MotionKeyframe> for SolvedPose {
    fn from(keyframe: MotionKeyframe) -> Self {
        Self {
            rotations: keyframe.rotations,
            hip_drop: keyframe.hip_drop,
            root_xz: keyframe.root_xz,
        }
    }
}

/// One primary driver joint inside a [`KinematicTemplate`].
#[derive(Debug, Clone, PartialEq)]
pub struct KinematicDriver {
    /// Core bone role driven through the largest angular range.
    pub role: BoneRole,
    /// Peak-to-valley angular amplitude in radians.
    pub amplitude_rad: f32,
    /// Maximum absolute bone-direction angle from rest in radians.
    pub peak_angle_rad: f32,
    /// Minimum absolute bone-direction angle from rest in radians.
    pub valley_angle_rad: f32,
    /// Schmitt high threshold (valley + 75% amplitude) for generic counting.
    pub peak_threshold_rad: f32,
    /// Schmitt low threshold (valley + 25% amplitude) for generic counting.
    pub valley_threshold_rad: f32,
    /// Reference angle curve sampled from normalized phase `0.0` to `1.0`.
    pub reference_curve: Vec<f32>,
}

/// Lightweight motion-kinematics template for Phase 2 generic rep counting.
#[derive(Debug, Clone, PartialEq)]
pub struct KinematicTemplate {
    /// Duration of one cycle in seconds.
    pub cycle_seconds: f32,
    /// Number of samples in each reference curve.
    pub phase_sample_count: usize,
    /// Primary driver joints sorted by descending amplitude.
    pub drivers: Vec<KinematicDriver>,
}

impl KinematicTemplate {
    /// Extracts a template from a clip by sampling absolute bone-direction
    /// angles over normalized phase.
    pub fn extract(clip: &MotionClip) -> Self {
        if clip.keyframes.is_empty() || !clip.cycle_seconds.is_finite() || clip.cycle_seconds <= 0.0
        {
            return Self {
                cycle_seconds: if clip.cycle_seconds.is_finite() && clip.cycle_seconds > 0.0 {
                    clip.cycle_seconds
                } else {
                    0.0
                },
                phase_sample_count: PHASE_SAMPLE_COUNT,
                drivers: Vec::new(),
            };
        }
        let candidate_roles = [
            BoneRole::Hips,
            BoneRole::Spine,
            BoneRole::Chest,
            BoneRole::Neck,
            BoneRole::Head,
            BoneRole::LeftUpperArm,
            BoneRole::RightUpperArm,
            BoneRole::LeftForeArm,
            BoneRole::RightForeArm,
            BoneRole::LeftThigh,
            BoneRole::RightThigh,
            BoneRole::LeftShin,
            BoneRole::RightShin,
        ];
        let mut curves: Vec<(BoneRole, Vec<f32>)> = candidate_roles
            .iter()
            .map(|role| (*role, vec![0.0_f32; PHASE_SAMPLE_COUNT]))
            .collect();
        for sample_index in 0..PHASE_SAMPLE_COUNT {
            let phase = sample_index as f32 / (PHASE_SAMPLE_COUNT - 1) as f32;
            let pose = clip.sample(phase * clip.cycle_seconds);
            let absolute = pose.absolute_rotations();
            for (role, curve) in &mut curves {
                let index = core_index(*role);
                let rest = rest_direction(*role);
                let direction = absolute[index] * rest;
                let angle = direction.dot(rest).clamp(-1.0, 1.0).acos();
                curve[sample_index] = if angle.is_finite() { angle } else { 0.0 };
            }
        }
        let mut candidates: Vec<(f32, BoneRole, Vec<f32>)> = curves
            .into_iter()
            .map(|(role, curve)| {
                let minimum = curve.iter().copied().fold(f32::INFINITY, f32::min);
                let maximum = curve.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                ((maximum - minimum).max(0.0), role, curve)
            })
            .collect();
        let max_amplitude = candidates
            .iter()
            .map(|(amplitude, _, _)| *amplitude)
            .fold(0.0_f32, f32::max);
        if max_amplitude < 1e-4 {
            return Self {
                cycle_seconds: clip.cycle_seconds,
                phase_sample_count: PHASE_SAMPLE_COUNT,
                drivers: Vec::new(),
            };
        }
        let minimum_amplitude = 0.15_f32.max(max_amplitude * 0.25);
        candidates.retain(|(amplitude, _, _)| *amplitude >= minimum_amplitude);
        candidates.sort_by(|left, right| right.0.total_cmp(&left.0));
        let drivers = candidates
            .into_iter()
            .take(6)
            .map(|(amplitude, role, curve)| {
                let valley = curve.iter().copied().fold(f32::INFINITY, f32::min);
                let peak = curve.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                KinematicDriver {
                    role,
                    amplitude_rad: amplitude,
                    peak_angle_rad: peak,
                    valley_angle_rad: valley,
                    peak_threshold_rad: valley + 0.75 * amplitude,
                    valley_threshold_rad: valley + 0.25 * amplitude,
                    reference_curve: curve,
                }
            })
            .collect();
        Self {
            cycle_seconds: clip.cycle_seconds,
            phase_sample_count: PHASE_SAMPLE_COUNT,
            drivers,
        }
    }

    /// Picks the best driver that the generic 2D camera counter can actually
    /// measure and whose amplitude/hysteresis is strong enough to distinguish
    /// a real repetition from noise. Returns `None` for a missing, flat or
    /// low-discrimination template.
    pub fn generic_driver(&self) -> Option<&KinematicDriver> {
        if !self.cycle_seconds.is_finite()
            || !(GENERIC_MIN_CYCLE_SECONDS..=GENERIC_MAX_CYCLE_SECONDS)
                .contains(&self.cycle_seconds)
        {
            return None;
        }
        self.drivers.iter().find(|driver| {
            has_generic_2d_mapping(driver.role)
                && driver.amplitude_rad.is_finite()
                && driver.amplitude_rad >= GENERIC_MIN_AMPLITUDE_RAD
                && driver.peak_angle_rad.is_finite()
                && driver.valley_angle_rad.is_finite()
                && driver.peak_angle_rad > driver.valley_angle_rad
                && driver.peak_threshold_rad.is_finite()
                && driver.valley_threshold_rad.is_finite()
                && driver.peak_threshold_rad - driver.valley_threshold_rad
                    >= GENERIC_MIN_HYSTERESIS_GAP_RAD
                && driver.valley_threshold_rad >= driver.valley_angle_rad - 1e-3
                && driver.peak_threshold_rad <= driver.peak_angle_rad + 1e-3
                && driver.reference_curve.len() >= 2
                && driver.reference_curve.iter().all(|value| value.is_finite())
                && curve_range(&driver.reference_curve) >= GENERIC_MIN_AMPLITUDE_RAD
        })
    }

    /// Whether the template is valid and discriminative enough for generic
    /// camera-based counting and phase hints.
    pub fn is_generic_usable(&self) -> bool {
        self.validate().is_ok() && self.generic_driver().is_some()
    }

    /// Validates the template fields and reference curves.
    pub fn validate(&self) -> Result<(), MotionError> {
        if !self.cycle_seconds.is_finite() || self.cycle_seconds <= 0.0 {
            return Err(MotionError::ClipInvalidTemplate(
                "cycle_seconds 必须为有限正数".to_string(),
            ));
        }
        if self.phase_sample_count < 2 || self.phase_sample_count > 1024 {
            return Err(MotionError::ClipInvalidTemplate(format!(
                "phase_sample_count={} 超出支持范围",
                self.phase_sample_count
            )));
        }
        for driver in &self.drivers {
            if !driver.role.is_core() {
                return Err(MotionError::ClipInvalidTemplate(format!(
                    "驱动关节 {role:?} 不是核心骨骼",
                    role = driver.role
                )));
            }
            let finite_fields = [
                driver.amplitude_rad,
                driver.peak_angle_rad,
                driver.valley_angle_rad,
                driver.peak_threshold_rad,
                driver.valley_threshold_rad,
            ];
            if finite_fields.iter().any(|value| !value.is_finite())
                || driver.amplitude_rad < -1e-5
                || driver.peak_angle_rad + 1e-4 < driver.valley_angle_rad
            {
                return Err(MotionError::ClipInvalidTemplate(format!(
                    "驱动关节 {role} 的角度/阈值数据无效",
                    role = role_name(driver.role)
                )));
            }
            if driver.reference_curve.len() != self.phase_sample_count {
                return Err(MotionError::ClipInvalidTemplate(format!(
                    "驱动关节 {role} 的参考曲线长度为 {actual}，预期 {expected}",
                    role = role_name(driver.role),
                    actual = driver.reference_curve.len(),
                    expected = self.phase_sample_count
                )));
            }
            if driver
                .reference_curve
                .iter()
                .any(|value| !value.is_finite())
            {
                return Err(MotionError::ClipInvalidTemplate(format!(
                    "驱动关节 {role} 的参考曲线包含 NaN/Inf",
                    role = role_name(driver.role)
                )));
            }
        }
        Ok(())
    }
}

/// Versioned `.rmotion` motion clip.
#[derive(Debug, Clone, PartialEq)]
pub struct MotionClip {
    /// Format schema version (currently 1).
    pub schema_version: u32,
    /// Frames per second of the keyframes.
    pub fps: f32,
    /// Duration of one loop cycle in seconds.
    pub cycle_seconds: f32,
    /// Free-form metadata string map.
    pub metadata: BTreeMap<String, String>,
    /// Canonical keyframes including identical first/last endpoint frames.
    pub keyframes: Vec<MotionKeyframe>,
    /// Optional extracted kinematic template.
    pub kinematic_template: Option<KinematicTemplate>,
}

impl MotionClip {
    /// Builds a clip and validates it strictly.
    pub fn new(
        fps: f32,
        cycle_seconds: f32,
        metadata: BTreeMap<String, String>,
        keyframes: Vec<MotionKeyframe>,
    ) -> Result<Self, MotionError> {
        let clip = Self {
            schema_version: SCHEMA_VERSION,
            fps,
            cycle_seconds,
            metadata,
            keyframes,
            kinematic_template: None,
        };
        clip.validate()?;
        Ok(clip)
    }

    /// Strictly validates version, fps, timing, keyframes and template.
    pub fn validate(&self) -> Result<(), MotionError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(MotionError::ClipUnsupportedVersion {
                found: self.schema_version.to_string(),
            });
        }
        if !self.fps.is_finite() || self.fps <= 0.0 || self.fps > 1000.0 {
            return Err(MotionError::ClipInvalidFps {
                value: self.fps.to_string(),
            });
        }
        if !self.cycle_seconds.is_finite() || self.cycle_seconds <= 0.0 {
            return Err(MotionError::ClipInvalidCycleSeconds {
                value: self.cycle_seconds.to_string(),
            });
        }
        if self.keyframes.is_empty() {
            return Err(MotionError::ClipEmptyKeyframes);
        }
        if self.keyframes.len() < 2 {
            return Err(MotionError::ClipTooFewKeyframes {
                count: self.keyframes.len(),
            });
        }
        for (frame, keyframe) in self.keyframes.iter().enumerate() {
            keyframe.validate(frame)?;
        }
        let expected = (self.keyframes.len() - 1) as f32 / self.fps;
        let tolerance = 0.01 * expected.max(1.0 / self.fps) + 1e-4;
        if (self.cycle_seconds - expected).abs() > tolerance {
            return Err(MotionError::ClipTimingMismatch {
                cycle_seconds: self.cycle_seconds,
                expected,
            });
        }
        if let Some(template) = &self.kinematic_template {
            template.validate()?;
        }
        Ok(())
    }

    /// Samples the clip at `elapsed` seconds, wrapping around `cycle_seconds`.
    pub fn sample(&self, elapsed: f32) -> MotionKeyframe {
        let Some(first) = self.keyframes.first() else {
            return MotionKeyframe::rest();
        };
        if self.keyframes.len() == 1 {
            return *first;
        }
        let cycle = if self.cycle_seconds.is_finite() && self.cycle_seconds > 0.0 {
            self.cycle_seconds
        } else {
            (self.keyframes.len() - 1) as f32 / self.fps.max(1e-3)
        };
        let time = if elapsed.is_finite() {
            elapsed.rem_euclid(cycle)
        } else {
            0.0
        };
        let last_index = self.keyframes.len() - 1;
        let position = (time / cycle) * last_index as f32;
        let lower = position.floor() as usize;
        let lower = lower.min(last_index);
        let upper = (lower + 1).min(last_index);
        let alpha = (position - lower as f32).clamp(0.0, 1.0);
        let a = &self.keyframes[lower];
        let b = &self.keyframes[upper];
        let mut rotations = [Quat::IDENTITY; CORE_BONE_COUNT];
        for role in CORE_BONES {
            let index = core_index(role);
            rotations[index] = slerp(a.rotations[index], b.rotations[index], alpha);
        }
        MotionKeyframe {
            rotations,
            hip_drop: a.hip_drop + (b.hip_drop - a.hip_drop) * alpha,
            root_xz: [
                a.root_xz[0] + (b.root_xz[0] - a.root_xz[0]) * alpha,
                a.root_xz[1] + (b.root_xz[1] - a.root_xz[1]) * alpha,
            ],
        }
    }

    /// Returns a left/right mirrored copy of the clip.
    pub fn mirrored(&self) -> Result<Self, MotionError> {
        let keyframes = self
            .keyframes
            .iter()
            .map(MotionKeyframe::mirrored)
            .collect();
        let kinematic_template =
            self.kinematic_template
                .as_ref()
                .map(|template| KinematicTemplate {
                    cycle_seconds: template.cycle_seconds,
                    phase_sample_count: template.phase_sample_count,
                    drivers: template
                        .drivers
                        .iter()
                        .map(|driver| KinematicDriver {
                            role: mirror_role(driver.role),
                            ..driver.clone()
                        })
                        .collect(),
                });
        let mirrored = Self {
            schema_version: self.schema_version,
            fps: self.fps,
            cycle_seconds: self.cycle_seconds,
            metadata: self.metadata.clone(),
            keyframes,
            kinematic_template,
        };
        mirrored.validate()?;
        Ok(mirrored)
    }

    /// Validates and serializes compact JSON.
    pub fn to_json(&self) -> Result<String, MotionError> {
        self.validate()?;
        let dto = ClipOut::from(self);
        serde_json::to_string(&dto).map_err(|error| MotionError::ClipJson(error.to_string()))
    }

    /// Validates and serializes pretty JSON.
    pub fn to_json_pretty(&self) -> Result<String, MotionError> {
        self.validate()?;
        let dto = ClipOut::from(self);
        serde_json::to_string_pretty(&dto).map_err(|error| MotionError::ClipJson(error.to_string()))
    }

    /// Strictly parses and validates a `.rmotion` JSON string.
    pub fn from_json(json: &str) -> Result<Self, MotionError> {
        let value: Value =
            serde_json::from_str(json).map_err(|error| MotionError::ClipJson(error.to_string()))?;
        let object = value
            .as_object()
            .ok_or_else(|| MotionError::ClipFormat("顶层必须是 JSON 对象".to_string()))?;
        let version_value = object
            .get("schema_version")
            .ok_or_else(|| MotionError::ClipFormat("缺少必需字段 schema_version".to_string()))?;
        if version_value.as_u64() != Some(u64::from(SCHEMA_VERSION)) {
            return Err(MotionError::ClipUnsupportedVersion {
                found: version_value.to_string(),
            });
        }
        let fps_value = object
            .get("fps")
            .ok_or_else(|| MotionError::ClipFormat("缺少必需字段 fps".to_string()))?;
        let fps = parse_f32(fps_value)
            .filter(|fps| *fps > 0.0 && *fps <= 1000.0)
            .ok_or_else(|| MotionError::ClipInvalidFps {
                value: fps_value.to_string(),
            })?;
        let cycle_value = object
            .get("cycle_seconds")
            .ok_or_else(|| MotionError::ClipFormat("缺少必需字段 cycle_seconds".to_string()))?;
        let cycle_seconds = parse_f32(cycle_value)
            .filter(|cycle| *cycle > 0.0)
            .ok_or_else(|| MotionError::ClipInvalidCycleSeconds {
                value: cycle_value.to_string(),
            })?;
        let mut metadata = BTreeMap::new();
        if let Some(metadata_value) = object.get("metadata") {
            let metadata_object = metadata_value.as_object().ok_or_else(|| {
                MotionError::ClipFormat("metadata 必须为字符串键值对象".to_string())
            })?;
            for (key, value) in metadata_object {
                let Some(text) = value.as_str() else {
                    return Err(MotionError::ClipFormat(format!(
                        "metadata.{key} 必须为字符串"
                    )));
                };
                metadata.insert(key.clone(), text.to_string());
            }
        }
        let keyframes_value = object
            .get("keyframes")
            .ok_or_else(|| MotionError::ClipFormat("缺少必需字段 keyframes".to_string()))?;
        let keyframes_array = keyframes_value
            .as_array()
            .ok_or_else(|| MotionError::ClipFormat("keyframes 必须为数组".to_string()))?;
        if keyframes_array.is_empty() {
            return Err(MotionError::ClipEmptyKeyframes);
        }
        if keyframes_array.len() < 2 {
            return Err(MotionError::ClipTooFewKeyframes {
                count: keyframes_array.len(),
            });
        }
        let mut keyframes = Vec::with_capacity(keyframes_array.len());
        for (frame, keyframe_value) in keyframes_array.iter().enumerate() {
            keyframes.push(parse_keyframe(keyframe_value, frame)?);
        }
        let kinematic_template = if let Some(template_value) = object.get("kinematic_template")
            && !template_value.is_null()
        {
            Some(parse_template(template_value)?)
        } else {
            None
        };
        let clip = Self {
            schema_version: SCHEMA_VERSION,
            fps,
            cycle_seconds,
            metadata,
            keyframes,
            kinematic_template,
        };
        clip.validate()?;
        Ok(clip)
    }

    /// Writes pretty JSON to a `.rmotion` file.
    pub fn write_file(&self, path: impl AsRef<std::path::Path>) -> Result<(), MotionError> {
        let json = self.to_json_pretty()?;
        fs::write(path, json).map_err(|error| MotionError::ClipIo(error.to_string()))
    }

    /// Reads and validates a `.rmotion` file.
    pub fn read_file(path: impl AsRef<std::path::Path>) -> Result<Self, MotionError> {
        let json =
            fs::read_to_string(path).map_err(|error| MotionError::ClipIo(error.to_string()))?;
        Self::from_json(&json)
    }
}

fn curve_range(curve: &[f32]) -> f32 {
    let minimum = curve.iter().copied().fold(f32::INFINITY, f32::min);
    let maximum = curve.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    (maximum - minimum).max(0.0)
}

fn parse_f32(value: &Value) -> Option<f32> {
    let number = value.as_f64()?;
    if !number.is_finite() {
        return None;
    }
    let parsed = number as f32;
    parsed.is_finite().then_some(parsed)
}

fn parse_keyframe(value: &Value, frame: usize) -> Result<MotionKeyframe, MotionError> {
    let object = value
        .as_object()
        .ok_or_else(|| MotionError::ClipFormat(format!("第 {frame} 帧关键帧必须为对象")))?;
    let rotations_value = object.get("rotations").ok_or_else(|| {
        MotionError::ClipFormat(format!("第 {frame} 帧关键帧缺少 rotations 对象"))
    })?;
    let rotations_object = rotations_value.as_object().ok_or_else(|| {
        MotionError::ClipFormat(format!("第 {frame} 帧关键帧 rotations 必须为对象"))
    })?;
    for name in rotations_object.keys() {
        if role_from_name(name).is_none() {
            return Err(MotionError::ClipUnknownBone {
                frame,
                name: name.clone(),
            });
        }
    }
    let mut rotations = [Quat::IDENTITY; CORE_BONE_COUNT];
    for role in CORE_BONES {
        let name = role_name(role);
        let Some(value) = rotations_object.get(name) else {
            return Err(MotionError::ClipMissingCoreBone { frame, role });
        };
        let array = value
            .as_array()
            .ok_or(MotionError::ClipInvalidQuaternion { frame, role })?;
        if array.len() != 4 {
            return Err(MotionError::ClipInvalidQuaternion { frame, role });
        }
        let mut components = [0.0_f32; 4];
        for (slot, component) in array.iter().zip(components.iter_mut()) {
            let Some(number) = parse_f32(slot) else {
                return Err(MotionError::ClipInvalidQuaternion { frame, role });
            };
            *component = number;
        }
        let quaternion =
            Quat::from_xyzw(components[0], components[1], components[2], components[3]);
        if !quaternion.is_finite() || !is_valid_rotation(quaternion) {
            return Err(MotionError::ClipInvalidQuaternion { frame, role });
        }
        rotations[core_index(role)] = sanitize_normalize(quaternion);
    }
    let hip_drop_value = object
        .get("hip_drop")
        .ok_or_else(|| MotionError::ClipFormat(format!("第 {frame} 帧关键帧缺少 hip_drop")))?;
    let hip_drop = parse_f32(hip_drop_value).ok_or_else(|| MotionError::ClipNonFiniteNumber {
        frame,
        field: "hip_drop".to_string(),
    })?;
    let root_value = object
        .get("root_xz")
        .ok_or_else(|| MotionError::ClipFormat(format!("第 {frame} 帧关键帧缺少 root_xz")))?;
    let root_array = root_value
        .as_array()
        .ok_or_else(|| MotionError::ClipNonFiniteNumber {
            frame,
            field: "root_xz".to_string(),
        })?;
    if root_array.len() != 2 {
        return Err(MotionError::ClipNonFiniteNumber {
            frame,
            field: "root_xz".to_string(),
        });
    }
    let root_x = parse_f32(&root_array[0]).ok_or_else(|| MotionError::ClipNonFiniteNumber {
        frame,
        field: "root_xz".to_string(),
    })?;
    let root_z = parse_f32(&root_array[1]).ok_or_else(|| MotionError::ClipNonFiniteNumber {
        frame,
        field: "root_xz".to_string(),
    })?;
    Ok(MotionKeyframe {
        rotations,
        hip_drop,
        root_xz: [root_x, root_z],
    })
}

fn parse_template(value: &Value) -> Result<KinematicTemplate, MotionError> {
    let object = value.as_object().ok_or_else(|| {
        MotionError::ClipInvalidTemplate("kinematic_template 必须为对象".to_string())
    })?;
    let cycle_seconds = object
        .get("cycle_seconds")
        .and_then(parse_f32)
        .filter(|cycle| *cycle > 0.0)
        .ok_or_else(|| MotionError::ClipInvalidTemplate("cycle_seconds 无效".to_string()))?;
    let phase_sample_count = object
        .get("phase_sample_count")
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .filter(|count| (2..=1024).contains(count))
        .ok_or_else(|| MotionError::ClipInvalidTemplate("phase_sample_count 无效".to_string()))?;
    let drivers_value = object
        .get("drivers")
        .and_then(Value::as_array)
        .ok_or_else(|| MotionError::ClipInvalidTemplate("drivers 必须为数组".to_string()))?;
    let mut drivers = Vec::with_capacity(drivers_value.len());
    for (index, driver_value) in drivers_value.iter().enumerate() {
        let driver_object = driver_value.as_object().ok_or_else(|| {
            MotionError::ClipInvalidTemplate(format!("第 {index} 个驱动关节必须为对象"))
        })?;
        let role_text = driver_object
            .get("role")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                MotionError::ClipInvalidTemplate(format!("第 {index} 个驱动关节缺少 role"))
            })?;
        let role = role_from_name(role_text).ok_or_else(|| {
            MotionError::ClipInvalidTemplate(format!(
                "第 {index} 个驱动关节 role={role_text} 不是核心骨骼"
            ))
        })?;
        let number = |field: &str| -> Result<f32, MotionError> {
            driver_object.get(field).and_then(parse_f32).ok_or_else(|| {
                MotionError::ClipInvalidTemplate(format!("第 {index} 个驱动关节字段 {field} 无效"))
            })
        };
        let curve_value = driver_object
            .get("reference_curve")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                MotionError::ClipInvalidTemplate(format!(
                    "第 {index} 个驱动关节缺少 reference_curve"
                ))
            })?;
        if curve_value.len() != phase_sample_count {
            return Err(MotionError::ClipInvalidTemplate(format!(
                "第 {index} 个驱动关节参考曲线长度 {}，预期 {}",
                curve_value.len(),
                phase_sample_count
            )));
        }
        let mut reference_curve = Vec::with_capacity(curve_value.len());
        for value in curve_value {
            let Some(parsed) = parse_f32(value) else {
                return Err(MotionError::ClipInvalidTemplate(format!(
                    "第 {index} 个驱动关节参考曲线包含非有限数值"
                )));
            };
            reference_curve.push(parsed);
        }
        drivers.push(KinematicDriver {
            role,
            amplitude_rad: number("amplitude_rad")?,
            peak_angle_rad: number("peak_angle_rad")?,
            valley_angle_rad: number("valley_angle_rad")?,
            peak_threshold_rad: number("peak_threshold_rad")?,
            valley_threshold_rad: number("valley_threshold_rad")?,
            reference_curve,
        });
    }
    let template = KinematicTemplate {
        cycle_seconds,
        phase_sample_count,
        drivers,
    };
    template.validate()?;
    Ok(template)
}

#[derive(Serialize)]
struct ClipOut<'a> {
    schema_version: u32,
    fps: f32,
    cycle_seconds: f32,
    metadata: &'a BTreeMap<String, String>,
    keyframes: Vec<KeyframeOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kinematic_template: Option<TemplateOut>,
}

#[derive(Serialize)]
struct KeyframeOut {
    rotations: BTreeMap<&'static str, [f32; 4]>,
    hip_drop: f32,
    root_xz: [f32; 2],
}

#[derive(Serialize)]
struct TemplateOut {
    cycle_seconds: f32,
    phase_sample_count: usize,
    drivers: Vec<DriverOut>,
}

#[derive(Serialize)]
struct DriverOut {
    role: &'static str,
    amplitude_rad: f32,
    peak_angle_rad: f32,
    valley_angle_rad: f32,
    peak_threshold_rad: f32,
    valley_threshold_rad: f32,
    reference_curve: Vec<f32>,
}

impl<'a> From<&'a MotionClip> for ClipOut<'a> {
    fn from(clip: &'a MotionClip) -> Self {
        let keyframes = clip
            .keyframes
            .iter()
            .map(|keyframe| {
                let mut rotations = BTreeMap::new();
                for role in CORE_BONES {
                    let quaternion = keyframe.rotations[core_index(role)];
                    rotations.insert(
                        role_name(role),
                        [quaternion.x, quaternion.y, quaternion.z, quaternion.w],
                    );
                }
                KeyframeOut {
                    rotations,
                    hip_drop: keyframe.hip_drop,
                    root_xz: keyframe.root_xz,
                }
            })
            .collect();
        let kinematic_template = clip
            .kinematic_template
            .as_ref()
            .map(|template| TemplateOut {
                cycle_seconds: template.cycle_seconds,
                phase_sample_count: template.phase_sample_count,
                drivers: template
                    .drivers
                    .iter()
                    .map(|driver| DriverOut {
                        role: role_name(driver.role),
                        amplitude_rad: driver.amplitude_rad,
                        peak_angle_rad: driver.peak_angle_rad,
                        valley_angle_rad: driver.valley_angle_rad,
                        peak_threshold_rad: driver.peak_threshold_rad,
                        valley_threshold_rad: driver.valley_threshold_rad,
                        reference_curve: driver.reference_curve.clone(),
                    })
                    .collect(),
            });
        Self {
            schema_version: clip.schema_version,
            fps: clip.fps,
            cycle_seconds: clip.cycle_seconds,
            metadata: &clip.metadata,
            keyframes,
            kinematic_template,
        }
    }
}

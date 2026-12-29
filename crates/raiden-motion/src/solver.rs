//! Solves canonical humanoid local quaternions from 3D joint positions.
//!
//! Input positions are mapped through a torso frame built from the hip and
//! shoulder lines, then each limb bone's absolute orientation is recovered from
//! its 3D segment direction relative to the canonical rest direction. The result
//! matches the canonical humanoid space used by `raiden_app::avatar::pose`:
//! torso up `+Y`, arms/legs down `-Y`, feet forward `+Z`, left `+X`.

use glam::{Mat3, Quat, Vec3};
use raiden_avatar::{BoneRole, CORE_BONES};

use crate::error::MotionError;
use crate::geometry::{
    CHEST_TO_NECK, CHEST_TO_SHOULDER_CENTER, CORE_BONE_COUNT, HIP_HALF_WIDTH, HIPS_TO_SPINE,
    LEG_LENGTH, NECK_TO_HEAD, SHIN_LENGTH, SHOULDER_HALF_WIDTH, SHOULDER_WIDTH, SPINE_TO_CHEST,
    THIGH_LENGTH, absolute_rotations, core_index, is_valid_rotation, local_from_absolute,
    rotation_angle_between, rotation_between, sanitize_normalize, slerp,
};
use crate::pose3d::{Pose3dFrame, coco};

const DOWN: Vec3 = Vec3::NEG_Y;
const UP: Vec3 = Vec3::Y;
const SAGITTAL_AXIS: Vec3 = Vec3::X;

/// Natural rest pitch of the ankle-to-toe vector below horizontal when
/// standing flat on the ground: `atan2(REST_FOOT_HEIGHT, FOOT_LENGTH)` ≈ 29.7°
/// (canonical ankle height 0.08 m over foot length 0.14 m). Real 3D pose
/// models place the toe keypoints near the floor while the ankle joint sits
/// above it, so this downward slope is subtracted before solving ankle pitch;
/// otherwise a neutral standing foot would be misread as 20°–30° of
/// plantarflexion.
pub const NEUTRAL_ANKLE_TO_TOE_PITCH_RAD: f32 = 0.519_146_1;
/// Plausible ankle-to-toe distance as a fraction of the shin length. Points
/// outside this range are treated as depth noise and ignored for foot pitch.
const MIN_ANKLE_TO_TOE_SHIN_RATIO: f32 = 0.12;
const MAX_ANKLE_TO_TOE_SHIN_RATIO: f32 = 0.85;
const FALLBACK_SHIN_LENGTH_M: f32 = 0.40;

/// Minimum confidence for face landmarks to contribute to the head frame.
const HEAD_LANDMARK_CONFIDENCE: f32 = 0.30;
/// Neutral direction from the ear midpoint to the eye midpoint in head-local
/// coordinates (`+Y` up, `+Z` forward). Only the pitch is used to calibrate the
/// rest forward bias of the landmark triangle.
const NEUTRAL_EAR_TO_EYE: Vec3 = Vec3::new(0.0, 0.030, 0.087);
/// Neutral direction from the ear midpoint to the nose in head-local
/// coordinates. RTMW3D places the nose in front of the face, so this rest
/// pitch must be removed before deriving head flexion.
const NEUTRAL_EAR_TO_NOSE: Vec3 = Vec3::new(0.0, -0.013, 0.119);
/// Plausible ear span relative to the observed shoulder width.
const MIN_EAR_SPAN_RATIO: f32 = 0.12;
const MAX_EAR_SPAN_RATIO: f32 = 0.75;
/// Plausible eye span relative to the observed shoulder width.
const MIN_EYE_SPAN_RATIO: f32 = 0.10;
const MAX_EYE_SPAN_RATIO: f32 = 0.32;
/// Minimum ear-midpoint-to-face distance relative to the shoulder width.
const MIN_EAR_TO_FACE_RATIO: f32 = 0.08;
/// Eye- and nose-derived head rotations must agree within this angle.
const FACE_CANDIDATE_AGREEMENT_RAD: f32 = 30.0 * std::f32::consts::PI / 180.0;
/// Hard sanity bounds for a landmark-derived rotation. Violations imply noisy
/// or implausible face geometry and fall back to a neutral head posture instead
/// of forcing the head sideways/upside-down.
const HEAD_SANITY_PITCH_RAD: f32 = 85.0 * std::f32::consts::PI / 180.0;
const HEAD_SANITY_YAW_RAD: f32 = 120.0 * std::f32::consts::PI / 180.0;
const HEAD_SANITY_ROLL_RAD: f32 = 75.0 * std::f32::consts::PI / 180.0;
/// Maximum head rotation change per frame (~20 degrees) so a sudden facial
/// occlusion or nose depth spike cannot snap the head down in one frame.
const MAX_HEAD_STEP_RAD: f32 = 20.0 * std::f32::consts::PI / 180.0;

/// One keyframe's solved canonical pose and root motion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolvedPose {
    /// Local rotations of the 17 core bones, aligned with `CORE_BONES`.
    pub rotations: [Quat; CORE_BONE_COUNT],
    /// Downward root translation in metres needed to keep the lowest foot on
    /// the canonical ground plane.
    pub hip_drop: f32,
    /// Horizontal root displacement `[x_left, z_forward]` relative to the first
    /// frame of the solved segment.
    pub root_xz: [f32; 2],
}

/// Anatomical clamping and grounding options.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolverConfig {
    /// Maximum elbow flexion in radians (about 150 degrees).
    pub max_elbow_bend_rad: f32,
    /// Maximum knee flexion in radians (about 150 degrees).
    pub max_knee_bend_rad: f32,
    /// Maximum total head/neck pitch relative to the chest in radians, applied
    /// symmetrically to forward flexion and backward extension (~37 degrees).
    pub max_head_pitch_rad: f32,
    /// Maximum total head/neck yaw relative to the chest in radians (~60°).
    pub max_head_yaw_rad: f32,
    /// Maximum total head/neck roll relative to the chest in radians (~30°).
    pub max_head_roll_rad: f32,
    /// Fraction of the head-relative rotation carried by the neck; the rest is
    /// carried by the head bone itself (~38% neck, ~62% head).
    pub neck_rotation_share: f32,
    /// Maximum ankle dorsiflexion (toes lifted toward the shin) in radians
    /// (~35°), measured as an incremental pitch from the standing rest foot.
    pub max_ankle_dorsiflexion_rad: f32,
    /// Maximum ankle plantarflexion (toes pointed down while the heel lifts)
    /// in radians (~55°), measured from the standing rest foot.
    pub max_ankle_plantarflexion_rad: f32,
    /// Whether to derive `hip_drop` from the lowest foot joint each frame.
    pub foot_grounding: bool,
}

impl Default for SolverConfig {
    fn default() -> Self {
        Self {
            max_elbow_bend_rad: 2.62,
            max_knee_bend_rad: 2.62,
            max_head_pitch_rad: 0.65,
            max_head_yaw_rad: 1.05,
            max_head_roll_rad: 0.52,
            neck_rotation_share: 0.38,
            max_ankle_dorsiflexion_rad: 0.52,
            max_ankle_plantarflexion_rad: 0.78,
            foot_grounding: true,
        }
    }
}

/// Summary of solver corrections.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SolverReport {
    /// Number of elbow joints clamped against hyperextension/over-bending.
    pub clamped_elbows: usize,
    /// Number of knee joints clamped against hyperextension/over-bending.
    pub clamped_knees: usize,
    /// Number of frames where the head/neck orientation was clamped to
    /// anatomical pitch/yaw/roll limits.
    pub clamped_heads: usize,
    /// Number of frames where face landmarks were missing, low-confidence or
    /// implausible and the head fell back to a neutral/conservative estimate.
    pub head_fallback_frames: usize,
    /// Frames without optional toe keypoints (foot pitch defaulted to grounded).
    pub frames_without_toes: usize,
    /// Frames where at least one ankle pitch was clamped to anatomical limits.
    pub clamped_ankles: usize,
}

/// Output of solving a segment of filtered frames.
#[derive(Debug, Clone)]
pub struct SolvedSequence {
    pub poses: Vec<SolvedPose>,
    pub report: SolverReport,
}

/// Named 3D schematic points extracted from one frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BodyPoints {
    pub head: Vec3,
    pub left_eye: Vec3,
    pub right_eye: Vec3,
    pub left_ear: Vec3,
    pub right_ear: Vec3,
    /// Confidences for `[nose, left_eye, right_eye, left_ear, right_ear]`.
    pub face_confidences: [f32; 5],
    pub left_shoulder: Vec3,
    pub right_shoulder: Vec3,
    pub left_elbow: Vec3,
    pub right_elbow: Vec3,
    pub left_wrist: Vec3,
    pub right_wrist: Vec3,
    pub left_hip: Vec3,
    pub right_hip: Vec3,
    pub left_knee: Vec3,
    pub right_knee: Vec3,
    pub left_ankle: Vec3,
    pub right_ankle: Vec3,
    pub left_toe: Option<Vec3>,
    pub right_toe: Option<Vec3>,
}

impl BodyPoints {
    pub fn hip_center(&self) -> Vec3 {
        (self.left_hip + self.right_hip) * 0.5
    }

    pub fn shoulder_center(&self) -> Vec3 {
        (self.left_shoulder + self.right_shoulder) * 0.5
    }
}

pub(crate) fn extract_body_points(
    frame: &Pose3dFrame,
    frame_index: usize,
) -> Result<BodyPoints, MotionError> {
    let required = [
        (coco::NOSE, "头部"),
        (coco::LEFT_SHOULDER, "左肩"),
        (coco::RIGHT_SHOULDER, "右肩"),
        (coco::LEFT_ELBOW, "左肘"),
        (coco::RIGHT_ELBOW, "右肘"),
        (coco::LEFT_WRIST, "左腕"),
        (coco::RIGHT_WRIST, "右腕"),
        (coco::LEFT_HIP, "左髋"),
        (coco::RIGHT_HIP, "右髋"),
        (coco::LEFT_KNEE, "左膝"),
        (coco::RIGHT_KNEE, "右膝"),
        (coco::LEFT_ANKLE, "左踝"),
        (coco::RIGHT_ANKLE, "右踝"),
    ];
    for (index, label) in required {
        if !frame.positions[index].is_finite() {
            return Err(MotionError::DegenerateSkeleton {
                frame: frame_index,
                reason: format!("{label}关键点坐标不是有限数值（NaN/Inf）"),
            });
        }
    }
    let toes = frame
        .toes
        .filter(|toes| toes[0].is_finite() && toes[1].is_finite());
    let left_toe = toes.map(|points| points[0]).filter(|toe| {
        valid_ankle_to_toe(
            frame.positions[coco::LEFT_KNEE],
            frame.positions[coco::LEFT_ANKLE],
            *toe,
        )
    });
    let right_toe = toes.map(|points| points[1]).filter(|toe| {
        valid_ankle_to_toe(
            frame.positions[coco::RIGHT_KNEE],
            frame.positions[coco::RIGHT_ANKLE],
            *toe,
        )
    });
    Ok(BodyPoints {
        head: frame.positions[coco::NOSE],
        left_eye: frame.positions[coco::LEFT_EYE],
        right_eye: frame.positions[coco::RIGHT_EYE],
        left_ear: frame.positions[coco::LEFT_EAR],
        right_ear: frame.positions[coco::RIGHT_EAR],
        face_confidences: [
            frame.confidences[coco::NOSE],
            frame.confidences[coco::LEFT_EYE],
            frame.confidences[coco::RIGHT_EYE],
            frame.confidences[coco::LEFT_EAR],
            frame.confidences[coco::RIGHT_EAR],
        ],
        left_shoulder: frame.positions[coco::LEFT_SHOULDER],
        right_shoulder: frame.positions[coco::RIGHT_SHOULDER],
        left_elbow: frame.positions[coco::LEFT_ELBOW],
        right_elbow: frame.positions[coco::RIGHT_ELBOW],
        left_wrist: frame.positions[coco::LEFT_WRIST],
        right_wrist: frame.positions[coco::RIGHT_WRIST],
        left_hip: frame.positions[coco::LEFT_HIP],
        right_hip: frame.positions[coco::RIGHT_HIP],
        left_knee: frame.positions[coco::LEFT_KNEE],
        right_knee: frame.positions[coco::RIGHT_KNEE],
        left_ankle: frame.positions[coco::LEFT_ANKLE],
        right_ankle: frame.positions[coco::RIGHT_ANKLE],
        left_toe,
        right_toe,
    })
}

fn valid_ankle_to_toe(knee: Vec3, ankle: Vec3, toe: Vec3) -> bool {
    if !knee.is_finite() || !ankle.is_finite() || !toe.is_finite() {
        return false;
    }
    let shin = (ankle - knee).length();
    let shin = if shin.is_finite() && shin > 1e-3 {
        shin
    } else {
        FALLBACK_SHIN_LENGTH_M
    };
    let ratio = (toe - ankle).length() / shin;
    ratio.is_finite()
        && (MIN_ANKLE_TO_TOE_SHIN_RATIO..=MAX_ANKLE_TO_TOE_SHIN_RATIO).contains(&ratio)
}

/// Solves one foot rotation from the ankle-to-toe vector, removing the natural
/// standing downward slope of the foot and clamping sagittal ankle pitch to
/// anatomical dorsiflexion/plantarflexion limits.
fn solve_foot_rotation(ankle: Vec3, toe: Vec3, config: &SolverConfig) -> (Quat, bool) {
    let delta = toe - ankle;
    let horizontal = Vec3::new(delta.x, 0.0, delta.z);
    let horizontal_length = horizontal.length();
    let yaw = if horizontal_length > 1e-5 {
        horizontal.x.atan2(horizontal.z)
    } else {
        0.0
    };
    let measured_pitch = (-delta.y).atan2(horizontal_length.max(1e-6));
    let pitch = measured_pitch - NEUTRAL_ANKLE_TO_TOE_PITCH_RAD;
    let max_dorsiflexion = if config.max_ankle_dorsiflexion_rad.is_finite() {
        config.max_ankle_dorsiflexion_rad.abs()
    } else {
        0.0
    };
    let max_plantarflexion = if config.max_ankle_plantarflexion_rad.is_finite() {
        config.max_ankle_plantarflexion_rad.abs()
    } else {
        0.0
    };
    let clamped_pitch = pitch.clamp(-max_dorsiflexion, max_plantarflexion);
    let clamped = (clamped_pitch - pitch).abs() > 1e-5;
    let rotation =
        sanitize_normalize(Quat::from_rotation_y(yaw) * Quat::from_rotation_x(clamped_pitch));
    (rotation, clamped)
}

#[derive(Debug, Clone, Copy)]
enum HingeKind {
    Elbow,
    Knee,
}

/// Clamps an elbow or knee local rotation so it cannot hyperextend or bend
/// backwards beyond anatomical limits. The direction of the child bone in the
/// parent frame is clamped while preserving the rest of the rotation.
fn clamp_hinge(local: Quat, kind: HingeKind, max_bend: f32) -> (Quat, bool) {
    let local = sanitize_normalize(local);
    let max_bend = max_bend.clamp(0.0, std::f32::consts::PI - 1e-3);
    let direction = local * DOWN;
    let tolerance = 1e-4;
    let reverse = match kind {
        HingeKind::Elbow => direction.z < -tolerance,
        HingeKind::Knee => direction.z > tolerance,
    };
    let bend = direction.dot(DOWN).clamp(-1.0, 1.0).acos();
    if !reverse && bend <= max_bend + tolerance {
        return (local, false);
    }
    let mut target = direction;
    if reverse {
        target.z = 0.0;
    }
    if target.length_squared() < 1e-8 {
        target = DOWN;
    }
    let target = target.normalize();
    let target_bend = target.dot(DOWN).clamp(-1.0, 1.0).acos();
    let clamped_direction = if target_bend > max_bend {
        let parallel = target.dot(DOWN);
        let perpendicular = target - DOWN * parallel;
        if perpendicular.length_squared() < 1e-8 {
            DOWN
        } else {
            DOWN * max_bend.cos() + perpendicular.normalize() * max_bend.sin()
        }
    } else {
        target
    };
    let delta = rotation_between(direction, clamped_direction, SAGITTAL_AXIS);
    (sanitize_normalize(delta * local), true)
}

/// Decomposes a head-relative rotation into yaw (`Y`) * pitch (`X`) * roll
/// (`Z`) Euler angles. Positive pitch bows the head forward/down, positive yaw
/// turns the face toward the subject's left and positive roll tilts the head's
/// left ear upward.
fn head_euler_yxz(rotation: Quat) -> (f32, f32, f32) {
    let rotation = sanitize_normalize(rotation);
    let x_axis = rotation * Vec3::X;
    let y_axis = rotation * Vec3::Y;
    let z_axis = rotation * Vec3::Z;
    let pitch = (-z_axis.y).clamp(-1.0, 1.0).asin();
    let roll = x_axis.y.atan2(y_axis.y);
    let yaw = z_axis.x.atan2(z_axis.z);
    (pitch, yaw, roll)
}

fn compose_head_yxz(pitch: f32, yaw: f32, roll: f32) -> Quat {
    sanitize_normalize(
        Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch) * Quat::from_rotation_z(roll),
    )
}

fn head_is_plausible(rotation: Quat) -> bool {
    if !rotation.is_finite() {
        return false;
    }
    let (pitch, yaw, roll) = head_euler_yxz(rotation);
    pitch.is_finite()
        && yaw.is_finite()
        && roll.is_finite()
        && pitch.abs() <= HEAD_SANITY_PITCH_RAD
        && yaw.abs() <= HEAD_SANITY_YAW_RAD
        && roll.abs() <= HEAD_SANITY_ROLL_RAD
}

/// Whether face detail landmarks collapsed onto the single head point, as in
/// Human3.6M conversion or synthetic head-point fixtures. In that layout the
/// head point is the head-bone tip along `+Y` rather than a forward-biased
/// nose, so the conservative nose-vector estimate is appropriate.
fn face_is_placeholder(points: &BodyPoints) -> bool {
    let [
        nose_conf,
        left_eye_conf,
        right_eye_conf,
        left_ear_conf,
        right_ear_conf,
    ] = points.face_confidences;
    if !nose_conf.is_finite()
        || !left_eye_conf.is_finite()
        || !right_eye_conf.is_finite()
        || !left_ear_conf.is_finite()
        || !right_ear_conf.is_finite()
        || nose_conf < HEAD_LANDMARK_CONFIDENCE
        || left_eye_conf < HEAD_LANDMARK_CONFIDENCE
        || right_eye_conf < HEAD_LANDMARK_CONFIDENCE
        || left_ear_conf < HEAD_LANDMARK_CONFIDENCE
        || right_ear_conf < HEAD_LANDMARK_CONFIDENCE
    {
        return false;
    }
    let all_positions = [
        points.head,
        points.left_eye,
        points.right_eye,
        points.left_ear,
        points.right_ear,
    ];
    if !all_positions.iter().all(|point| point.is_finite()) {
        return false;
    }
    let shoulder_span = (points.left_shoulder - points.right_shoulder).length();
    let tolerance = (shoulder_span * 0.03).max(1e-4);
    (points.left_eye - points.right_eye).length() <= tolerance
        && (points.left_ear - points.right_ear).length() <= tolerance
}

/// Estimates a head rotation relative to the chest from the ear line and the
/// ear-midpoint-to-eye/nose vector, removing the neutral forward bias of the
/// landmark triangle. Returns `None` when the landmarks are missing,
/// low-confidence, implausible or self-degenerate.
fn face_head_candidate(
    points: &BodyPoints,
    abs_chest: Quat,
    shoulder_width: f32,
    use_eyes: bool,
) -> Option<Quat> {
    let [
        nose_conf,
        left_eye_conf,
        right_eye_conf,
        left_ear_conf,
        right_ear_conf,
    ] = points.face_confidences;
    if left_ear_conf < HEAD_LANDMARK_CONFIDENCE
        || right_ear_conf < HEAD_LANDMARK_CONFIDENCE
        || !left_ear_conf.is_finite()
        || !right_ear_conf.is_finite()
        || !points.left_ear.is_finite()
        || !points.right_ear.is_finite()
    {
        return None;
    }
    let scale = shoulder_width.max(SHOULDER_WIDTH * 0.25);
    let ear_world = points.left_ear - points.right_ear;
    let ear_span = ear_world.length();
    if !ear_span.is_finite()
        || ear_span < MIN_EAR_SPAN_RATIO * scale
        || ear_span > MAX_EAR_SPAN_RATIO * scale
    {
        return None;
    }
    let chest_inv = sanitize_normalize(abs_chest).conjugate();
    let ear_local = chest_inv * ear_world;
    if !ear_local.is_finite() || ear_local.length_squared() < 1e-10 {
        return None;
    }
    let x_axis = ear_local.normalize();
    let ear_mid = (points.left_ear + points.right_ear) * 0.5;
    let (face_world, rest_direction) = if use_eyes {
        if left_eye_conf < HEAD_LANDMARK_CONFIDENCE
            || right_eye_conf < HEAD_LANDMARK_CONFIDENCE
            || !left_eye_conf.is_finite()
            || !right_eye_conf.is_finite()
            || !points.left_eye.is_finite()
            || !points.right_eye.is_finite()
        {
            return None;
        }
        let eye_span = (points.left_eye - points.right_eye).length();
        if !eye_span.is_finite()
            || eye_span < MIN_EYE_SPAN_RATIO * scale
            || eye_span > MAX_EYE_SPAN_RATIO * scale
        {
            return None;
        }
        (
            (points.left_eye + points.right_eye) * 0.5 - ear_mid,
            NEUTRAL_EAR_TO_EYE,
        )
    } else {
        if nose_conf < HEAD_LANDMARK_CONFIDENCE
            || !nose_conf.is_finite()
            || !points.head.is_finite()
        {
            return None;
        }
        (points.head - ear_mid, NEUTRAL_EAR_TO_NOSE)
    };
    let face_local = chest_inv * face_world;
    if !face_local.is_finite() {
        return None;
    }
    let face_local = face_local - x_axis * face_local.dot(x_axis);
    if face_local.length() < MIN_EAR_TO_FACE_RATIO * scale {
        return None;
    }
    let forward = face_local.normalize();
    let up = forward.cross(x_axis);
    if !up.is_finite() || up.length_squared() < 1e-10 {
        return None;
    }
    let up = up.normalize();
    let basis = Mat3::from_cols(x_axis, up, forward);
    let observed = Quat::from_mat3(&basis);
    let rest_pitch = rest_direction.y.atan2(rest_direction.z);
    Some(sanitize_normalize(
        observed * Quat::from_rotation_x(rest_pitch),
    ))
}

fn clamp_head_rotation(rotation: Quat, config: &SolverConfig) -> (Quat, bool) {
    let (mut pitch, mut yaw, mut roll) = head_euler_yxz(rotation);
    if !pitch.is_finite() || !yaw.is_finite() || !roll.is_finite() {
        return (Quat::IDENTITY, true);
    }
    let max_pitch = if config.max_head_pitch_rad.is_finite() {
        config.max_head_pitch_rad.abs()
    } else {
        0.0
    };
    let max_yaw = if config.max_head_yaw_rad.is_finite() {
        config.max_head_yaw_rad.abs()
    } else {
        0.0
    };
    let max_roll = if config.max_head_roll_rad.is_finite() {
        config.max_head_roll_rad.abs()
    } else {
        0.0
    };
    let mut clamped = false;
    for (value, limit) in [
        (&mut pitch, max_pitch),
        (&mut yaw, max_yaw),
        (&mut roll, max_roll),
    ] {
        if *value > limit {
            *value = limit;
            clamped = true;
        } else if *value < -limit {
            *value = -limit;
            clamped = true;
        }
    }
    if clamped {
        (compose_head_yxz(pitch, yaw, roll), true)
    } else {
        (sanitize_normalize(rotation), false)
    }
}

fn estimate_head_relative(
    points: &BodyPoints,
    abs_chest: Quat,
    head_origin: Vec3,
    shoulder_width: f32,
    config: &SolverConfig,
) -> (Quat, bool, bool) {
    let mut fallback = false;
    let raw = if face_is_placeholder(points) {
        let chest_inv = sanitize_normalize(abs_chest).conjugate();
        let head_vector = chest_inv * (points.head - head_origin);
        if head_vector.is_finite() && head_vector.length() > 1e-4 {
            let candidate = rotation_between(UP, head_vector, SAGITTAL_AXIS);
            head_is_plausible(candidate).then_some(candidate)
        } else {
            None
        }
    } else {
        let eyes = face_head_candidate(points, abs_chest, shoulder_width, true)
            .filter(|rotation| head_is_plausible(*rotation));
        let nose = face_head_candidate(points, abs_chest, shoulder_width, false)
            .filter(|rotation| head_is_plausible(*rotation));
        match (eyes, nose) {
            (Some(eye), Some(nose)) => {
                if rotation_angle_between(eye, nose) <= FACE_CANDIDATE_AGREEMENT_RAD {
                    Some(slerp(eye, nose, 0.5))
                } else {
                    // Eye/nose depth noise disagreed strongly; trust neither
                    // and fall back to the neutral posture below.
                    None
                }
            }
            (Some(eye), None) => Some(eye),
            (None, Some(nose)) => Some(nose),
            (None, None) => None,
        }
    };
    let raw = match raw {
        Some(rotation) => rotation,
        None => {
            fallback = true;
            Quat::IDENTITY
        }
    };
    let (clamped, did_clamp) = clamp_head_rotation(raw, config);
    (clamped, did_clamp, fallback)
}

fn limit_head_step(previous: Option<Quat>, candidate: Quat) -> Quat {
    let candidate = sanitize_normalize(candidate);
    let Some(previous) = previous else {
        return candidate;
    };
    let previous = sanitize_normalize(previous);
    let angle = rotation_angle_between(previous, candidate);
    if !angle.is_finite() || angle <= MAX_HEAD_STEP_RAD {
        candidate
    } else {
        slerp(previous, candidate, MAX_HEAD_STEP_RAD / angle)
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct FrameSolverFlags {
    clamped_elbow: bool,
    clamped_knee: bool,
    clamped_head: bool,
    head_fallback: bool,
    clamped_ankle: bool,
}

fn solve_one_frame(
    points: &BodyPoints,
    frame_index: usize,
    config: &SolverConfig,
    root_xz: [f32; 2],
    previous_head: &mut Option<Quat>,
) -> Result<(SolvedPose, FrameSolverFlags), MotionError> {
    let degenerate = |reason: &str| MotionError::DegenerateSkeleton {
        frame: frame_index,
        reason: reason.to_string(),
    };
    let hip_center = points.hip_center();
    let shoulder_center = points.shoulder_center();
    let raw_torso = shoulder_center - hip_center;
    if raw_torso.length() < 1e-4 {
        return Err(degenerate("髋部到肩部向量长度退化，无法建立躯干坐标系"));
    }
    let raw_up = raw_torso.normalize();

    // Compensate optional clavicle/shoulder elevation: symmetric shoulder lift
    // raises the shoulder centre while shrinking the shoulder line by cos(lift).
    let shoulder_width = (points.left_shoulder - points.right_shoulder).length();
    let cos_lift = (shoulder_width / SHOULDER_WIDTH).clamp(-1.0, 1.0);
    let lift = cos_lift.acos();
    let corrected_shoulder_center = shoulder_center - raw_up * (SHOULDER_HALF_WIDTH * lift.sin());
    let torso_up_raw = corrected_shoulder_center - hip_center;
    if torso_up_raw.length() < 1e-4 {
        return Err(degenerate("校正后躯干向量长度退化"));
    }
    let up = torso_up_raw.normalize();
    let raw_left = points.left_shoulder - points.right_shoulder;
    let mut left = raw_left - up * raw_left.dot(up);
    if left.length_squared() < 1e-8 {
        let hip_line = points.left_hip - points.right_hip;
        left = hip_line - up * hip_line.dot(up);
    }
    if left.length_squared() < 1e-8 {
        return Err(degenerate("左右肩/髋连线退化，无法确定躯干平面法线"));
    }
    let x_axis = left.normalize();
    let z_axis = x_axis.cross(up);
    if z_axis.length_squared() < 1e-8 {
        return Err(degenerate("躯干平面法线退化"));
    }
    let z_axis = z_axis.normalize();
    let torso_rotation = Quat::from_mat3(&Mat3::from_cols(x_axis, up, z_axis));

    // Distribute the torso tilt over Hips/Spine/Chest proportionally to their
    // rest lever arms along the chain; absolute chest orientation equals
    // `torso_rotation`.
    let weights_sum = HIPS_TO_SPINE + SPINE_TO_CHEST + CHEST_TO_SHOULDER_CENTER;
    let scaled = torso_rotation.to_scaled_axis();
    let local_hips = Quat::from_scaled_axis(scaled * (HIPS_TO_SPINE / weights_sum));
    let local_spine = Quat::from_scaled_axis(scaled * (SPINE_TO_CHEST / weights_sum));
    let local_chest = Quat::from_scaled_axis(scaled * (CHEST_TO_SHOULDER_CENTER / weights_sum));
    let abs_hips = local_hips;
    let abs_spine = sanitize_normalize(abs_hips * local_spine);
    let abs_chest = sanitize_normalize(abs_spine * local_chest);

    // Head: prefer a head-relative orientation built from the ear line and
    // ear-midpoint-to-eye/nose vector (removing the neutral forward bias);
    // missing/noisy face landmarks fall back to a neutral or conservative
    // estimate instead of letting a forward-biased nose point bow the head.
    // The resulting rotation is anatomically clamped, rate-limited across
    // frames, then split between Neck and Head.
    let shoulder_to_head_origin = CHEST_TO_NECK + NECK_TO_HEAD - CHEST_TO_SHOULDER_CENTER;
    let head_origin =
        corrected_shoulder_center + abs_chest * Vec3::new(0.0, shoulder_to_head_origin, 0.0);
    let (head_relative, clamped_head, head_fallback) =
        estimate_head_relative(points, abs_chest, head_origin, shoulder_width, config);
    let head_relative = limit_head_step(*previous_head, head_relative);
    *previous_head = Some(head_relative);
    let neck_share = if config.neck_rotation_share.is_finite() {
        config.neck_rotation_share.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let head_relative_neck = slerp(Quat::IDENTITY, head_relative, neck_share);
    let abs_neck = sanitize_normalize(abs_chest * head_relative_neck);
    let head_absolute = sanitize_normalize(abs_chest * head_relative);

    // Limbs: absolute orientation from segment directions. When the optional
    // clavicle bones are elevated (detected from the narrowed shoulder line),
    // factor that rotation out before solving the arm so the elbow hinge keeps
    // its true sagittal twist; otherwise recover the shortest-arc orientation.
    let shoulder_left_lift = Quat::from_rotation_z(lift);
    let shoulder_right_lift = Quat::from_rotation_z(-lift);
    let (abs_left_upper, abs_right_upper) = if lift > 1e-4 {
        let base_left = sanitize_normalize(abs_chest * shoulder_left_lift);
        let base_right = sanitize_normalize(abs_chest * shoulder_right_lift);
        let local_left = rotation_between(
            DOWN,
            base_left.conjugate() * (points.left_elbow - points.left_shoulder),
            SAGITTAL_AXIS,
        );
        let local_right = rotation_between(
            DOWN,
            base_right.conjugate() * (points.right_elbow - points.right_shoulder),
            SAGITTAL_AXIS,
        );
        (
            sanitize_normalize(base_left * local_left),
            sanitize_normalize(base_right * local_right),
        )
    } else {
        (
            rotation_between(
                DOWN,
                points.left_elbow - points.left_shoulder,
                SAGITTAL_AXIS,
            ),
            rotation_between(
                DOWN,
                points.right_elbow - points.right_shoulder,
                SAGITTAL_AXIS,
            ),
        )
    };
    let abs_left_fore = {
        let local_direction = abs_left_upper.conjugate() * (points.left_wrist - points.left_elbow);
        sanitize_normalize(abs_left_upper * rotation_between(DOWN, local_direction, SAGITTAL_AXIS))
    };
    let abs_right_fore = {
        let local_direction =
            abs_right_upper.conjugate() * (points.right_wrist - points.right_elbow);
        sanitize_normalize(abs_right_upper * rotation_between(DOWN, local_direction, SAGITTAL_AXIS))
    };
    let abs_left_hand = abs_left_fore;
    let abs_right_hand = abs_right_fore;
    let abs_left_thigh = rotation_between(DOWN, points.left_knee - points.left_hip, SAGITTAL_AXIS);
    let abs_right_thigh =
        rotation_between(DOWN, points.right_knee - points.right_hip, SAGITTAL_AXIS);
    let abs_left_shin = rotation_between(DOWN, points.left_ankle - points.left_knee, SAGITTAL_AXIS);
    let abs_right_shin =
        rotation_between(DOWN, points.right_ankle - points.right_knee, SAGITTAL_AXIS);
    let (abs_left_foot, left_ankle_clamped) = match points.left_toe {
        Some(toe) => solve_foot_rotation(points.left_ankle, toe, config),
        None => (Quat::IDENTITY, false),
    };
    let (abs_right_foot, right_ankle_clamped) = match points.right_toe {
        Some(toe) => solve_foot_rotation(points.right_ankle, toe, config),
        None => (Quat::IDENTITY, false),
    };

    let mut absolute = [Quat::IDENTITY; CORE_BONE_COUNT];
    let mut assign = |role: BoneRole, rotation: Quat| {
        absolute[core_index(role)] = sanitize_normalize(rotation);
    };
    assign(BoneRole::Hips, abs_hips);
    assign(BoneRole::Spine, abs_spine);
    assign(BoneRole::Chest, abs_chest);
    assign(BoneRole::Neck, abs_neck);
    assign(BoneRole::Head, head_absolute);
    assign(BoneRole::LeftUpperArm, abs_left_upper);
    assign(BoneRole::LeftForeArm, abs_left_fore);
    assign(BoneRole::LeftHand, abs_left_hand);
    assign(BoneRole::RightUpperArm, abs_right_upper);
    assign(BoneRole::RightForeArm, abs_right_fore);
    assign(BoneRole::RightHand, abs_right_hand);
    assign(BoneRole::LeftThigh, abs_left_thigh);
    assign(BoneRole::LeftShin, abs_left_shin);
    assign(BoneRole::LeftFoot, abs_left_foot);
    assign(BoneRole::RightThigh, abs_right_thigh);
    assign(BoneRole::RightShin, abs_right_shin);
    assign(BoneRole::RightFoot, abs_right_foot);

    let mut local = local_from_absolute(&absolute);
    let mut flags = FrameSolverFlags {
        clamped_head,
        head_fallback,
        clamped_ankle: left_ankle_clamped || right_ankle_clamped,
        ..FrameSolverFlags::default()
    };
    for role in [BoneRole::LeftForeArm, BoneRole::RightForeArm] {
        let index = core_index(role);
        let (rotation, clamped) =
            clamp_hinge(local[index], HingeKind::Elbow, config.max_elbow_bend_rad);
        local[index] = rotation;
        flags.clamped_elbow |= clamped;
    }
    for role in [BoneRole::LeftShin, BoneRole::RightShin] {
        let index = core_index(role);
        let (rotation, clamped) =
            clamp_hinge(local[index], HingeKind::Knee, config.max_knee_bend_rad);
        local[index] = rotation;
        flags.clamped_knee |= clamped;
    }

    for role in CORE_BONES {
        let rotation = local[core_index(role)];
        if !rotation.is_finite() {
            return Err(MotionError::NonFinitePose {
                frame: frame_index,
                role,
            });
        }
        local[core_index(role)] = sanitize_normalize(rotation);
    }
    let final_absolute = absolute_rotations(&local);

    let hip_drop = if config.foot_grounding {
        compute_hip_drop(&final_absolute)
    } else {
        0.0
    };
    if !hip_drop.is_finite() || !root_xz[0].is_finite() || !root_xz[1].is_finite() {
        return Err(MotionError::DegenerateSkeleton {
            frame: frame_index,
            reason: "根骨位移求解出现非有限数值（NaN/Inf）".to_string(),
        });
    }
    for role in CORE_BONES {
        if !is_valid_rotation(local[core_index(role)]) {
            return Err(MotionError::NonFinitePose {
                frame: frame_index,
                role,
            });
        }
    }
    Ok((
        SolvedPose {
            rotations: local,
            hip_drop,
            root_xz,
        },
        flags,
    ))
}

fn compute_hip_drop(absolute: &[Quat; CORE_BONE_COUNT]) -> f32 {
    let hips = absolute[core_index(BoneRole::Hips)];
    let mut minimum_foot_y = f32::INFINITY;
    for (thigh_role, shin_role, foot_role, side) in [
        (
            BoneRole::LeftThigh,
            BoneRole::LeftShin,
            BoneRole::LeftFoot,
            -1.0_f32,
        ),
        (
            BoneRole::RightThigh,
            BoneRole::RightShin,
            BoneRole::RightFoot,
            1.0_f32,
        ),
    ] {
        let hip_joint = hips * Vec3::new(side * HIP_HALF_WIDTH, 0.0, 0.0);
        let knee =
            hip_joint + absolute[core_index(thigh_role)] * Vec3::new(0.0, -THIGH_LENGTH, 0.0);
        let ankle = knee + absolute[core_index(shin_role)] * Vec3::new(0.0, -SHIN_LENGTH, 0.0);
        let toe = ankle
            + absolute[core_index(foot_role)] * Vec3::new(0.0, 0.0, crate::geometry::FOOT_LENGTH);
        minimum_foot_y = minimum_foot_y.min(ankle.y).min(toe.y);
    }
    if !minimum_foot_y.is_finite() {
        return 0.0;
    }
    (LEG_LENGTH + minimum_foot_y).clamp(0.0, 2.0)
}

/// Solves a full segment of filtered frames.
pub fn solve_sequence(
    frames: &[Pose3dFrame],
    config: &SolverConfig,
) -> Result<SolvedSequence, MotionError> {
    if frames.is_empty() {
        return Err(MotionError::EmptySequence);
    }
    let body_points: Vec<BodyPoints> = frames
        .iter()
        .enumerate()
        .map(|(index, frame)| extract_body_points(frame, index))
        .collect::<Result<_, _>>()?;
    let origin = body_points[0].hip_center();
    let mut poses = Vec::with_capacity(frames.len());
    let mut report = SolverReport::default();
    let mut previous_head: Option<Quat> = None;
    for (index, points) in body_points.iter().enumerate() {
        let hip_center = points.hip_center();
        let root_xz = [hip_center.x - origin.x, hip_center.z - origin.z];
        let (pose, flags) = solve_one_frame(points, index, config, root_xz, &mut previous_head)?;
        if flags.clamped_elbow {
            report.clamped_elbows += 1;
        }
        if flags.clamped_knee {
            report.clamped_knees += 1;
        }
        if flags.clamped_head {
            report.clamped_heads += 1;
        }
        if flags.head_fallback {
            report.head_fallback_frames += 1;
        }
        if points.left_toe.is_none() || points.right_toe.is_none() {
            report.frames_without_toes += 1;
        }
        if flags.clamped_ankle {
            report.clamped_ankles += 1;
        }
        poses.push(pose);
    }
    Ok(SolvedSequence { poses, report })
}

/// Projects a solved pose onto canonical rest information for diagnostics.
pub fn foot_ground_offsets(pose: &SolvedPose) -> [f32; 2] {
    let absolute = absolute_rotations(&pose.rotations);
    let mut offsets = [0.0_f32; 2];
    for (slot, (thigh_role, shin_role, foot_role, side)) in [
        (
            BoneRole::LeftThigh,
            BoneRole::LeftShin,
            BoneRole::LeftFoot,
            -1.0_f32,
        ),
        (
            BoneRole::RightThigh,
            BoneRole::RightShin,
            BoneRole::RightFoot,
            1.0_f32,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let hips = absolute[core_index(BoneRole::Hips)];
        let hip_joint = hips * Vec3::new(side * HIP_HALF_WIDTH, 0.0, 0.0);
        let knee =
            hip_joint + absolute[core_index(thigh_role)] * Vec3::new(0.0, -THIGH_LENGTH, 0.0);
        let ankle = knee + absolute[core_index(shin_role)] * Vec3::new(0.0, -SHIN_LENGTH, 0.0);
        let toe = ankle
            + absolute[core_index(foot_role)] * Vec3::new(0.0, 0.0, crate::geometry::FOOT_LENGTH);
        offsets[slot] = ankle.y.min(toe.y);
    }
    offsets
}

/// Re-exported for downstream tools that want to check canonical bone names.
pub fn core_bone_roles() -> [BoneRole; CORE_BONE_COUNT] {
    CORE_BONES
}

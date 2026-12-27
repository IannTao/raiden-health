//! Long compilation-video analysis (#109): activity segmentation, cross-set
//! exercise deduplication, best-repetition selection and library similarity.
//!
//! The pipeline is linear in the number of pose frames for segmentation and
//! only compares one fingerprint per active segment when clustering, so a
//! 15–30 minute 30 FPS sequence stays fast and bounded in memory.
//!
//! Input frames are raw 3D pose observations. Rest, standing explanation,
//! transitions and heavily occluded frames are filtered by a smoothed joint
//! angular-velocity energy gate with an adaptive noise floor plus a periodicity
//! check. Each accepted action segment is split into candidate repetition
//! cycles from the dominant driver joint's extrema; every cycle contributes a
//! view/speed/length/mirror-robust fingerprint (dominant joint distribution +
//! normalized phase curves). Segments whose fingerprints match above the
//! configured threshold are merged into one unique exercise candidate, and all
//! candidate repetitions inside that cluster are ranked by a transparent
//! quality function (confidence, range completeness, rhythm balance, seam error
//! and anatomical clamp ratio) with diverse Top-K representatives retained.

use std::collections::HashSet;

use glam::{Quat, Vec3};
use raiden_avatar::{BoneRole, CORE_BONES};

const DIRECTION_COUNT: usize = 10;

use crate::clip::{KinematicTemplate, MotionClip};
use crate::error::MotionError;
use crate::filter::{FilterConfig, filter_sequence};
use crate::geometry::{
    CORE_BONE_COUNT, absolute_rotations, core_index, rest_direction, rotation_between,
    sanitize_normalize,
};
use crate::pose3d::{Pose3dFrame, Pose3dSequence, coco};
use crate::segment::loop_blend_keyframes;
use crate::solver::{SolverConfig, extract_body_points, solve_sequence};

/// Number of normalized-phase samples stored per role curve in a fingerprint.
pub const FEATURE_SAMPLES: usize = 24;
/// Number of body roles tracked by the collection fingerprint.
pub const FEATURE_ROLE_COUNT: usize = 9;
/// Roles tracked in a stable order; mirrored roles are adjacent pairs, torso last.
pub const FEATURE_ROLES: [BoneRole; FEATURE_ROLE_COUNT] = [
    BoneRole::LeftThigh,
    BoneRole::RightThigh,
    BoneRole::LeftShin,
    BoneRole::RightShin,
    BoneRole::LeftUpperArm,
    BoneRole::RightUpperArm,
    BoneRole::LeftForeArm,
    BoneRole::RightForeArm,
    BoneRole::Chest,
];
/// Index mapping that swaps left/right limb roles and keeps the torso.
const MIRROR_INDEX: [usize; FEATURE_ROLE_COUNT] = [1, 0, 3, 2, 5, 4, 7, 6, 8];
/// Required keypoints used for confidence statistics (same 13 as the filter).
const REQUIRED_JOINTS: [usize; 13] = [
    coco::NOSE,
    coco::LEFT_SHOULDER,
    coco::RIGHT_SHOULDER,
    coco::LEFT_ELBOW,
    coco::RIGHT_ELBOW,
    coco::LEFT_WRIST,
    coco::RIGHT_WRIST,
    coco::LEFT_HIP,
    coco::RIGHT_HIP,
    coco::LEFT_KNEE,
    coco::RIGHT_KNEE,
    coco::LEFT_ANKLE,
    coco::RIGHT_ANKLE,
];
/// Default count of diverse representative repetitions kept per cluster.
pub const DEFAULT_TOP_REP_COUNT: usize = 3;
/// Minimum similarity for the gentle existing-library hint.
pub const DEFAULT_LIBRARY_HINT_SIMILARITY: f32 = 0.80;

/// Tuning for long-video segmentation, clustering and rep selection.
#[derive(Debug, Clone, PartialEq)]
pub struct CollectionConfig {
    /// Minimum duration of one candidate repetition, in seconds.
    pub min_cycle_seconds: f32,
    /// Maximum duration of one candidate repetition, in seconds.
    pub max_cycle_seconds: f32,
    /// Minimum duration of an accepted action segment, in seconds.
    pub min_segment_seconds: f32,
    /// Minimum peak-to-peak driver amplitude for an action segment (rad).
    pub min_segment_amplitude_rad: f32,
    /// Minimum peak-to-peak driver amplitude for a candidate repetition (rad).
    pub min_rep_amplitude_rad: f32,
    /// Smoothing window applied to joint angle signals, in seconds.
    pub smooth_seconds: f32,
    /// Smoothing window applied to the angular-velocity energy, in seconds.
    pub energy_smooth_seconds: f32,
    /// Absolute floor of the active-motion energy threshold (rad/s).
    pub min_activity_energy: f32,
    /// Adaptive threshold multiplier over the low-activity noise floor.
    pub noise_multiplier: f32,
    /// Adaptive threshold margin above the low-activity noise floor.
    pub noise_margin: f32,
    /// Active gaps shorter than this are bridged within one set.
    pub bridge_gap_seconds: f32,
    /// Padding added at both sides of an active segment.
    pub pad_seconds: f32,
    /// Maximum acceptable first-vs-last solved seam before loop blending, in
    /// degrees, for a repetition cycle to enter a collection cluster.
    pub max_cycle_seam_degrees: f32,
    /// Full-body joint-angle loop closure tolerance (normalized RMS) when
    /// deciding whether a cycle returns to its starting pose or must merge
    /// adjacent alternating-side repetitions into one seamless cycle.
    pub loop_closure_threshold: f32,
    /// Maximum adjacent repetitions merged into one full-body cycle.
    pub max_cycle_merge: usize,
    /// Minimum mean waveform correlation for a multi-rep periodic segment.
    pub min_cycle_correlation: f32,
    /// Fingerprint similarity at or above which segments are merged.
    pub cluster_similarity_threshold: f32,
    /// A single demonstration repetition close in time to an established
    /// multi-rep cluster is merged if its fingerprint clears this threshold.
    pub demo_merge_similarity_threshold: f32,
    /// Maximum temporal gap (seconds) for the single-rep demonstration merge.
    pub demo_merge_max_gap_seconds: f32,
    /// Number of representative cycles retained per cluster.
    pub top_reps: usize,
    /// Camera/pose confidence threshold for a valid frame.
    pub confidence_threshold: f32,
    /// Minimum fraction of valid frames needed to analyze a sequence.
    pub min_valid_fraction: f32,
    /// Filter settings used when building preview clips for chosen reps.
    pub filter: FilterConfig,
    /// Solver settings used for seam/clamp scoring and preview clips.
    pub solver: SolverConfig,
}

impl Default for CollectionConfig {
    fn default() -> Self {
        Self {
            min_cycle_seconds: 0.8,
            max_cycle_seconds: 8.0,
            min_segment_seconds: 1.0,
            min_segment_amplitude_rad: 0.22,
            min_rep_amplitude_rad: 0.12,
            smooth_seconds: 0.22,
            energy_smooth_seconds: 0.35,
            min_activity_energy: 0.12,
            noise_multiplier: 1.6,
            noise_margin: 0.05,
            bridge_gap_seconds: 1.0,
            pad_seconds: 0.40,
            max_cycle_seam_degrees: 35.0,
            loop_closure_threshold: 0.55,
            max_cycle_merge: 4,
            min_cycle_correlation: 0.40,
            cluster_similarity_threshold: 0.87,
            demo_merge_similarity_threshold: 0.74,
            demo_merge_max_gap_seconds: 8.0,
            top_reps: DEFAULT_TOP_REP_COUNT,
            confidence_threshold: 0.30,
            min_valid_fraction: 0.10,
            filter: FilterConfig::default(),
            solver: SolverConfig::default(),
        }
    }
}

/// One accepted active action segment in the input sequence.
#[derive(Debug, Clone, PartialEq)]
pub struct ActivitySegment {
    /// Chronological 0-based segment index.
    pub index: usize,
    /// Inclusive first frame in the input sequence.
    pub start_frame: usize,
    /// Inclusive last frame in the input sequence.
    pub end_frame: usize,
    /// Start time relative to the first frame, in seconds.
    pub start_sec: f32,
    /// End time relative to the first frame, in seconds.
    pub end_sec: f32,
    /// Mean smoothed motion energy over the segment.
    pub mean_energy: f32,
    /// Number of detected candidate repetitions in this segment.
    pub rep_count: usize,
}

/// Diagnostics describing what the activity filter skipped.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ActivityFilterReport {
    pub total_frames: usize,
    pub total_seconds: f32,
    pub active_segments: Vec<ActivitySegment>,
    pub active_seconds: f32,
    pub filtered_rest_seconds: f32,
    pub filtered_low_confidence_seconds: f32,
    pub filtered_transition_seconds: f32,
    pub smoothed_energy_p20: f32,
    pub smoothed_energy_p90: f32,
    pub energy_threshold: f32,
    pub candidate_segments_before_dedup: usize,
    pub unique_action_count: usize,
    pub total_rep_candidates: usize,
}

/// One occurrence of an exercise cluster in the source sequence.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionOccurrence {
    /// Chronological active segment index this occurrence came from.
    pub segment_index: usize,
    pub start_frame: usize,
    pub end_frame: usize,
    pub start_sec: f32,
    pub end_sec: f32,
    /// Estimated repetitions detected in this occurrence (set).
    pub rep_count: usize,
}

/// Mirror-robust exercise fingerprint.
#[derive(Debug, Clone, PartialEq)]
pub struct ExerciseFingerprint {
    /// Relative amplitude weight per role (normalized to sum to 1).
    pub role_weights: [f32; FEATURE_ROLE_COUNT],
    /// Zero-mean unit-norm normalized-phase angle curve per role.
    pub curves: [[f32; FEATURE_SAMPLES]; FEATURE_ROLE_COUNT],
}

impl ExerciseFingerprint {
    fn mirrored(&self) -> Self {
        let mut role_weights = [0.0_f32; FEATURE_ROLE_COUNT];
        let mut curves = [[0.0_f32; FEATURE_SAMPLES]; FEATURE_ROLE_COUNT];
        for role in 0..FEATURE_ROLE_COUNT {
            let source = MIRROR_INDEX[role];
            role_weights[role] = self.role_weights[source];
            curves[role] = self.curves[source];
        }
        Self {
            role_weights,
            curves,
        }
    }

    fn best_shift_correlation(
        &self,
        other: &ExerciseFingerprint,
        weights: &[f32; FEATURE_ROLE_COUNT],
        total_weight: f32,
    ) -> f32 {
        if total_weight <= 1e-6 {
            return 0.0;
        }
        let mut best_shift = f32::NEG_INFINITY;
        for shift in 0_i32..FEATURE_SAMPLES as i32 {
            let mut sum = 0.0_f32;
            for role in 0..FEATURE_ROLE_COUNT {
                let weight = weights[role];
                if weight <= 1e-6 {
                    continue;
                }
                let a = &self.curves[role];
                let b = &other.curves[role];
                let mut dot = 0.0_f32;
                for (sample, value) in a.iter().enumerate() {
                    let source =
                        (sample as i32 + shift).rem_euclid(FEATURE_SAMPLES as i32) as usize;
                    dot += value * b[source];
                }
                sum += weight * dot;
            }
            let score = sum / total_weight;
            if score > best_shift {
                best_shift = score;
            }
        }
        if best_shift.is_finite() {
            best_shift
        } else {
            0.0
        }
    }

    fn similarity_parts_direct(&self, other: &ExerciseFingerprint) -> (f32, f32, f32, f32) {
        let mut norm_a = 0.0_f32;
        let mut norm_b = 0.0_f32;
        let mut role_dot = 0.0_f32;
        let mut weights = [0.0_f32; FEATURE_ROLE_COUNT];
        let mut total_weight = 0.0_f32;
        let mut l1_distance = 0.0_f32;
        for role in 0..FEATURE_ROLE_COUNT {
            let wa = self.role_weights[role].max(0.0);
            let wb = other.role_weights[role].max(0.0);
            norm_a += wa * wa;
            norm_b += wb * wb;
            role_dot += wa * wb;
            l1_distance += (wa - wb).abs();
            let weight = 0.5 * (wa + wb);
            weights[role] = weight;
            total_weight += weight;
        }
        let role_cosine = if norm_a > 1e-9 && norm_b > 1e-9 {
            (role_dot / (norm_a * norm_b).sqrt()).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let role_distribution = (1.0 - 0.5 * l1_distance).clamp(0.0, 1.0);
        let role_similarity = 0.5 * role_cosine.clamp(0.0, 1.0) + 0.5 * role_distribution;
        let curve_correlation = self.best_shift_correlation(other, &weights, total_weight);
        let curve_similarity = curve_correlation.clamp(0.0, 1.0).sqrt();
        let similarity = (0.8 * role_similarity + 0.2 * curve_similarity).clamp(0.0, 1.0);
        (role_cosine, role_distribution, curve_similarity, similarity)
    }

    fn similarity_direct(&self, other: &ExerciseFingerprint) -> f32 {
        self.similarity_parts_direct(other).3
    }

    /// Similarity in `0..=1`, taking the better of the direct and left/right
    /// mirrored comparison so alternating sides stay in one cluster.
    pub fn similarity(&self, other: &ExerciseFingerprint) -> f32 {
        let direct = self.similarity_direct(other);
        let mirrored = self.similarity_direct(&other.mirrored());
        direct.max(mirrored)
    }

    fn similarity_oriented(&self, other: &ExerciseFingerprint) -> (f32, ExerciseFingerprint) {
        let direct = self.similarity_direct(other);
        let mirror = other.mirrored();
        let mirrored = self.similarity_direct(&mirror);
        if mirrored > direct + 1e-6 {
            (mirrored, mirror)
        } else {
            (direct, other.clone())
        }
    }

    fn average(samples: &[Self]) -> Option<Self> {
        if samples.is_empty() {
            return None;
        }
        let mut role_weights = [0.0_f32; FEATURE_ROLE_COUNT];
        let mut curves = [[0.0_f32; FEATURE_SAMPLES]; FEATURE_ROLE_COUNT];
        for sample in samples {
            for role in 0..FEATURE_ROLE_COUNT {
                role_weights[role] += sample.role_weights[role];
                for index in 0..FEATURE_SAMPLES {
                    curves[role][index] += sample.curves[role][index];
                }
            }
        }
        let count = samples.len() as f32;
        for role in 0..FEATURE_ROLE_COUNT {
            role_weights[role] = (role_weights[role] / count).max(0.0);
            for value in &mut curves[role] {
                *value /= count;
            }
            curves[role] = normalize_curve(curves[role]);
        }
        let sum: f32 = role_weights.iter().sum();
        if sum > 1e-9 {
            for weight in &mut role_weights {
                *weight /= sum;
            }
        }
        Some(Self {
            role_weights,
            curves,
        })
    }
}

/// Transparent quality components of one repetition cycle.
#[derive(Debug, Clone, PartialEq)]
pub struct RepQuality {
    /// Mean required-keypoint confidence over the cycle.
    pub mean_confidence: f32,
    /// Lowest frame required-keypoint confidence over the cycle.
    pub min_confidence: f32,
    /// Peak-to-peak primary-driver amplitude in radians.
    pub amplitude_rad: f32,
    /// Range completeness relative to the cluster's fullest cycle (`0..=1`).
    pub completeness: f32,
    /// Rhythm balance/shape score (`0..=1`, higher is steadier).
    pub rhythm: f32,
    /// First-vs-last solved pose seam error before loop blending, in degrees.
    pub seam_angle_degrees: f32,
    /// Fraction of cycle frames where the solver clamped elbows/knees.
    pub clamp_ratio: f32,
    /// Combined quality index in `0..=1` (higher is better).
    pub quality: f32,
}

/// One selected representative repetition with a ready-to-preview clip.
#[derive(Debug, Clone)]
pub struct RepCandidate {
    /// 0-based rank within the cluster's best reps (0 = highest quality).
    pub rank: usize,
    /// Active segment index this repetition belongs to.
    pub segment_index: usize,
    pub start_frame: usize,
    pub end_frame: usize,
    pub start_sec: f32,
    pub end_sec: f32,
    pub cycle_seconds: f32,
    pub quality: RepQuality,
    pub clip: MotionClip,
}

/// One unique exercise cluster after cross-set deduplication.
#[derive(Debug, Clone)]
pub struct ActionCluster {
    /// 0-based chronological cluster index.
    pub index: usize,
    /// Suggested UI name (`候选动作 1`, ...).
    pub suggested_name: String,
    /// Cluster fingerprint used for matching.
    pub fingerprint: ExerciseFingerprint,
    /// Largest-amplitude driver role across the cluster.
    pub primary_role: BoneRole,
    /// All occurrences (sets) merged into this cluster.
    pub occurrences: Vec<ActionOccurrence>,
    /// Estimated total repetitions across all occurrences.
    pub total_reps_estimate: usize,
    /// Top-K diverse representative repetitions, highest quality first.
    pub best_reps: Vec<RepCandidate>,
}

/// Complete long-video analysis result.
#[derive(Debug, Clone)]
pub struct ExerciseCollection {
    pub clusters: Vec<ActionCluster>,
    pub activity_report: ActivityFilterReport,
}

/// Match against an existing local exercise library entry.
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryMatch {
    pub name: String,
    pub similarity: f32,
}

impl LibraryMatch {
    /// Gentle Chinese hint sentence used by the import page.
    pub fn hint_zh(&self) -> String {
        format!("与已有动作「{}」相似，可另存为新动作", self.name)
    }
}

fn vector_angle(a: Vec3, b: Vec3) -> f32 {
    if a.length_squared() < 1e-10 || b.length_squared() < 1e-10 {
        return 0.0;
    }
    let a = a.normalize();
    let b = b.normalize();
    let dot = a.dot(b).clamp(-1.0, 1.0);
    a.cross(b).length().atan2(dot)
}

fn sanitize_frames(frames: &[Pose3dFrame]) -> Vec<Pose3dFrame> {
    let all_finite = frames.iter().all(|frame| {
        REQUIRED_JOINTS
            .iter()
            .all(|joint| frame.positions[*joint].is_finite())
    });
    if all_finite {
        return frames.to_vec();
    }
    let count = frames.len();
    let valid: Vec<bool> = frames
        .iter()
        .map(|frame| {
            REQUIRED_JOINTS
                .iter()
                .all(|joint| frame.positions[*joint].is_finite())
        })
        .collect();
    let mut previous = vec![None; count];
    let mut last = None;
    for index in 0..count {
        if valid[index] {
            last = Some(index);
        }
        previous[index] = last;
    }
    let mut next = vec![None; count];
    let mut upcoming = None;
    for index in (0..count).rev() {
        if valid[index] {
            upcoming = Some(index);
        }
        next[index] = upcoming;
    }
    let mut cleaned = Vec::with_capacity(count);
    for (index, frame) in frames.iter().enumerate() {
        if valid[index] {
            cleaned.push(*frame);
            continue;
        }
        let mut patched = *frame;
        for joint in REQUIRED_JOINTS {
            if !patched.positions[joint].is_finite() {
                let replacement = previous[index]
                    .map(|source| frames[source].positions[joint])
                    .or_else(|| next[index].map(|source| frames[source].positions[joint]))
                    .filter(|value| value.is_finite())
                    .unwrap_or(Vec3::ZERO);
                patched.positions[joint] = replacement;
            }
        }
        if let Some(toes) = patched.toes
            && !(toes[0].is_finite() && toes[1].is_finite())
        {
            patched.toes = None;
        }
        cleaned.push(patched);
    }
    cleaned
}

fn angle_signals(frames: &[Pose3dFrame]) -> Result<Vec<[f32; FEATURE_ROLE_COUNT]>, MotionError> {
    let mut signals = vec![[0.0_f32; FEATURE_ROLE_COUNT]; frames.len()];
    for (index, frame) in frames.iter().enumerate() {
        let points = extract_body_points(frame, index)?;
        let torso = vector_angle(points.shoulder_center() - points.hip_center(), Vec3::Y);
        let values = [
            vector_angle(points.left_knee - points.left_hip, Vec3::NEG_Y),
            vector_angle(points.right_knee - points.right_hip, Vec3::NEG_Y),
            vector_angle(points.left_ankle - points.left_knee, Vec3::NEG_Y),
            vector_angle(points.right_ankle - points.right_knee, Vec3::NEG_Y),
            vector_angle(points.left_elbow - points.left_shoulder, Vec3::NEG_Y),
            vector_angle(points.right_elbow - points.right_shoulder, Vec3::NEG_Y),
            vector_angle(points.left_wrist - points.left_elbow, Vec3::NEG_Y),
            vector_angle(points.right_wrist - points.right_elbow, Vec3::NEG_Y),
            torso,
        ];
        signals[index] = values.map(|value| if value.is_finite() { value } else { 0.0 });
    }
    Ok(signals)
}

fn smooth_signals(
    signals: &[[f32; FEATURE_ROLE_COUNT]],
    window: usize,
) -> Vec<[f32; FEATURE_ROLE_COUNT]> {
    let count = signals.len();
    if count == 0 {
        return Vec::new();
    }
    let half = (window.max(1) / 2) as isize;
    let mut result = vec![[0.0_f32; FEATURE_ROLE_COUNT]; count];
    for (index, output) in result.iter_mut().enumerate() {
        let start = (index as isize - half).max(0) as usize;
        let end = ((index as isize + half) as usize).min(count - 1);
        let length = (end - start + 1) as f32;
        let mut sums = [0.0_f32; FEATURE_ROLE_COUNT];
        for sample in &signals[start..=end] {
            for role in 0..FEATURE_ROLE_COUNT {
                sums[role] += sample[role];
            }
        }
        for role in 0..FEATURE_ROLE_COUNT {
            output[role] = sums[role] / length;
        }
    }
    result
}

fn smooth_scalar(values: &[f32], window: usize) -> Vec<f32> {
    let count = values.len();
    if count == 0 {
        return Vec::new();
    }
    let half = (window.max(1) / 2) as isize;
    let mut result = vec![0.0_f32; count];
    for (index, output) in result.iter_mut().enumerate() {
        let start = (index as isize - half).max(0) as usize;
        let end = ((index as isize + half) as usize).min(count - 1);
        let length = (end - start + 1) as f32;
        let sum: f32 = values[start..=end].iter().sum();
        *output = sum / length;
    }
    result
}

fn percentile(sorted: &[f32], fraction: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() - 1) as f32 * fraction.clamp(0.0, 1.0)).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

fn sample_signal_at<F: Fn(usize) -> f32>(
    count: usize,
    sample: F,
    start: usize,
    end: usize,
    phase: f32,
) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let position = start as f32 + phase.clamp(0.0, 1.0) * (end.saturating_sub(start)) as f32;
    let lower = position.floor() as usize;
    let upper = (lower + 1).min(end).min(count - 1);
    let fraction = position - lower as f32;
    let lower = lower.min(count - 1);
    sample(lower) * (1.0 - fraction) + sample(upper) * fraction
}

fn resample_role(
    smoothed: &[[f32; FEATURE_ROLE_COUNT]],
    role: usize,
    start: usize,
    end: usize,
) -> [f32; FEATURE_SAMPLES] {
    let mut output = [0.0_f32; FEATURE_SAMPLES];
    for (index, slot) in output.iter_mut().enumerate() {
        let phase = index as f32 / (FEATURE_SAMPLES - 1) as f32;
        let value = sample_signal_at(
            smoothed.len(),
            |sample| smoothed[sample][role],
            start,
            end,
            phase,
        );
        *slot = if value.is_finite() { value } else { 0.0 };
    }
    output
}

fn bone_directions(
    frames: &[Pose3dFrame],
    window: usize,
) -> Result<Vec<[Vec3; DIRECTION_COUNT]>, MotionError> {
    let mut raw = vec![[Vec3::ZERO; DIRECTION_COUNT]; frames.len()];
    for (index, frame) in frames.iter().enumerate() {
        let points = extract_body_points(frame, index)?;
        let normalize = |vector: Vec3| {
            if vector.length_squared() > 1e-10 && vector.is_finite() {
                vector.normalize()
            } else {
                Vec3::ZERO
            }
        };
        raw[index] = [
            normalize(points.left_knee - points.left_hip),
            normalize(points.right_knee - points.right_hip),
            normalize(points.left_ankle - points.left_knee),
            normalize(points.right_ankle - points.right_knee),
            normalize(points.left_elbow - points.left_shoulder),
            normalize(points.right_elbow - points.right_shoulder),
            normalize(points.left_wrist - points.left_elbow),
            normalize(points.right_wrist - points.right_elbow),
            normalize(points.shoulder_center() - points.hip_center()),
            normalize(points.left_shoulder - points.right_shoulder),
        ];
    }
    let count = raw.len();
    if count == 0 {
        return Ok(raw);
    }
    let half = (window.max(1) / 2) as isize;
    let mut smoothed = vec![[Vec3::ZERO; DIRECTION_COUNT]; count];
    for (index, output) in smoothed.iter_mut().enumerate() {
        let start = (index as isize - half).max(0) as usize;
        let end = ((index as isize + half) as usize).min(count - 1);
        let length = (end - start + 1) as f32;
        for role in 0..DIRECTION_COUNT {
            let mut sum = Vec3::ZERO;
            for sample in &raw[start..=end] {
                sum += sample[role];
            }
            let average = sum / length;
            output[role] = if average.length_squared() > 1e-10 && average.is_finite() {
                average.normalize()
            } else {
                Vec3::ZERO
            };
        }
    }
    Ok(smoothed)
}

fn body_loop_error(directions: &[[Vec3; DIRECTION_COUNT]], start: usize, end: usize) -> f32 {
    if start >= directions.len() || end >= directions.len() || end <= start {
        return f32::INFINITY;
    }
    let mut worst_angle = 0.0_f32;
    let mut count = 0usize;
    for role in 0..DIRECTION_COUNT {
        let a = directions[start][role];
        let b = directions[end][role];
        if a.length_squared() < 1e-6 || b.length_squared() < 1e-6 {
            continue;
        }
        let angle = a.dot(b).clamp(-1.0, 1.0).acos();
        if angle.is_finite() {
            worst_angle = worst_angle.max(angle);
            count += 1;
        }
    }
    if count < DIRECTION_COUNT / 2 {
        f32::INFINITY
    } else {
        worst_angle
    }
}

fn robust_amplitude(values: &[f32]) -> f32 {
    let mut sorted: Vec<f32> = values
        .iter()
        .copied()
        .filter(|value| value.is_finite())
        .collect();
    if sorted.len() < 6 {
        return range(values);
    }
    sorted.sort_by(f32::total_cmp);
    let trim = (sorted.len() / 10).max(1);
    let trimmed = &sorted[trim..sorted.len() - trim];
    if trimmed.is_empty() {
        return 0.0;
    }
    let mean = trimmed.iter().sum::<f32>() / trimmed.len() as f32;
    let variance = trimmed
        .iter()
        .map(|value| {
            let delta = value - mean;
            delta * delta
        })
        .sum::<f32>()
        / trimmed.len() as f32;
    variance.sqrt().max(0.0)
}

fn range(values: &[f32]) -> f32 {
    let minimum = values.iter().copied().fold(f32::INFINITY, f32::min);
    let maximum = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if minimum.is_finite() && maximum.is_finite() {
        (maximum - minimum).max(0.0)
    } else {
        0.0
    }
}

fn normalize_curve(values: [f32; FEATURE_SAMPLES]) -> [f32; FEATURE_SAMPLES] {
    let mean = values.iter().sum::<f32>() / FEATURE_SAMPLES as f32;
    let mut centered = [0.0_f32; FEATURE_SAMPLES];
    let mut norm = 0.0_f32;
    for (index, value) in values.iter().enumerate() {
        let delta = if value.is_finite() {
            *value - mean
        } else {
            0.0
        };
        centered[index] = delta;
        norm += delta * delta;
    }
    let norm = norm.sqrt();
    if norm > 1e-6 {
        for value in &mut centered {
            *value /= norm;
        }
        centered
    } else {
        [0.0_f32; FEATURE_SAMPLES]
    }
}

fn percentile_waveform(curves: &[[f32; FEATURE_SAMPLES]]) -> [f32; FEATURE_SAMPLES] {
    let mut reference = [0.0_f32; FEATURE_SAMPLES];
    if curves.is_empty() {
        return reference;
    }
    let mut column = Vec::with_capacity(curves.len());
    for sample in 0..FEATURE_SAMPLES {
        column.clear();
        column.extend(curves.iter().map(|curve| curve[sample]));
        column.sort_by(f32::total_cmp);
        reference[sample] = column[column.len() / 2];
    }
    normalize_curve(reference)
}

fn pearson(a: &[f32], b: &[f32]) -> f32 {
    let length = a.len().min(b.len());
    if length < 2 {
        return 0.0;
    }
    let mean_a = a[..length].iter().sum::<f32>() / length as f32;
    let mean_b = b[..length].iter().sum::<f32>() / length as f32;
    let mut dot = 0.0_f32;
    let mut norm_a = 0.0_f32;
    let mut norm_b = 0.0_f32;
    for index in 0..length {
        let da = a[index] - mean_a;
        let db = b[index] - mean_b;
        dot += da * db;
        norm_a += da * da;
        norm_b += db * db;
    }
    let denominator = (norm_a * norm_b).sqrt();
    if denominator < 1e-12 {
        0.0
    } else {
        (dot / denominator).clamp(-1.0, 1.0)
    }
}

fn find_cycle_boundaries_with<F: Fn(usize) -> f32>(
    start: usize,
    end: usize,
    min_span: usize,
    value_at: F,
    find_minima: bool,
) -> Vec<usize> {
    let count = end.saturating_sub(start) + 1;
    if count < 2 {
        return Vec::new();
    }
    let mut minimum = f32::INFINITY;
    let mut maximum = f32::NEG_INFINITY;
    for index in start..=end {
        let value = value_at(index);
        minimum = minimum.min(value);
        maximum = maximum.max(value);
    }
    let span = (maximum - minimum).max(1e-6);
    let tolerance = span * 1e-4;
    let mut found: Vec<usize> = Vec::new();
    let qualifies = |value: f32| {
        if find_minima {
            value <= minimum + 0.30 * span
        } else {
            value >= maximum - 0.30 * span
        }
    };
    let push_collapse = |found: &mut Vec<usize>, global_index: usize| {
        let value = value_at(global_index);
        if let Some(last) = found.last().copied()
            && global_index - last < min_span
        {
            let last_value = value_at(last);
            let replace = if find_minima {
                value < last_value - 1e-6
            } else {
                value > last_value + 1e-6
            };
            if replace {
                *found.last_mut().unwrap() = global_index;
            }
        } else {
            found.push(global_index);
        }
    };
    let first = value_at(start);
    let second = value_at(start + 1);
    if (find_minima && first <= second + tolerance && qualifies(first))
        || (!find_minima && first >= second - tolerance && qualifies(first))
    {
        push_collapse(&mut found, start);
    }
    for index in (start + 1)..end {
        let previous = value_at(index - 1);
        let current = value_at(index);
        let next = value_at(index + 1);
        let is_extremum = if find_minima {
            current <= previous + tolerance && current <= next + tolerance
        } else {
            current >= previous - tolerance && current >= next - tolerance
        };
        if is_extremum && qualifies(current) {
            push_collapse(&mut found, index);
        }
    }
    let last = value_at(end);
    let before_last = value_at(end - 1);
    if (find_minima && last <= before_last + tolerance && qualifies(last))
        || (!find_minima && last >= before_last - tolerance && qualifies(last))
    {
        push_collapse(&mut found, end);
    }
    found
}

struct RawCycle {
    segment_index: usize,
    start: usize,
    end: usize,
    rep_span: usize,
    amplitudes: [f32; FEATURE_ROLE_COUNT],
    normalized_curves: [[f32; FEATURE_SAMPLES]; FEATURE_ROLE_COUNT],
    driver_curve: [f32; FEATURE_SAMPLES],
    driver_amplitude: f32,
    mean_confidence: f32,
    min_confidence: f32,
    seam_degrees: f32,
    clamp_ratio: f32,
    invalid: bool,
}

struct SegmentAnalysis {
    segment_index: usize,
    start: usize,
    end: usize,
    mean_energy: f32,
    primary_role: BoneRole,
    fingerprint: ExerciseFingerprint,
    cycles: Vec<RawCycle>,
}

struct ScoredCycle {
    quality: RepQuality,
}

fn frame_required_confidence(frame: &Pose3dFrame) -> (f32, bool) {
    let mut sum = 0.0_f32;
    for joint in REQUIRED_JOINTS {
        let confidence = frame.confidences[joint];
        if !frame.positions[joint].is_finite() || !confidence.is_finite() || confidence < 0.0 {
            return (0.0, false);
        }
        sum += confidence;
    }
    (sum / REQUIRED_JOINTS.len() as f32, true)
}

#[allow(
    clippy::too_many_arguments,
    reason = "cycle construction needs frame diagnostics, segment identity and tuning together"
)]
fn build_cycle(
    clean_frames: &[Pose3dFrame],
    valid: &[bool],
    frame_conf: &[f32],
    smoothed: &[[f32; FEATURE_ROLE_COUNT]],
    segment_index: usize,
    primary_index: usize,
    start: usize,
    end: usize,
    rep_span: usize,
    config: &CollectionConfig,
) -> RawCycle {
    let mut amplitudes = [0.0_f32; FEATURE_ROLE_COUNT];
    let mut raw_curves = [[0.0_f32; FEATURE_SAMPLES]; FEATURE_ROLE_COUNT];
    let mut normalized_curves = [[0.0_f32; FEATURE_SAMPLES]; FEATURE_ROLE_COUNT];
    for role in 0..FEATURE_ROLE_COUNT {
        let curve = resample_role(smoothed, role, start, end);
        raw_curves[role] = curve;
        amplitudes[role] = robust_amplitude(&curve);
        normalized_curves[role] = normalize_curve(curve);
    }
    let driver_curve = raw_curves[primary_index];
    let driver_amplitude = amplitudes[primary_index];

    let count = end.saturating_sub(start).max(1) as f32;
    let mut conf_sum = 0.0_f32;
    let mut min_confidence = f32::INFINITY;
    let mut all_valid = true;
    for frame_index in start..=end {
        if frame_index >= valid.len() {
            break;
        }
        let conf = frame_conf[frame_index];
        conf_sum += conf;
        min_confidence = min_confidence.min(conf);
        if !valid[frame_index] {
            all_valid = false;
        }
    }
    let mean_confidence = conf_sum / count;
    if !min_confidence.is_finite() {
        min_confidence = 0.0;
    }

    let mut invalid = !all_valid
        || !mean_confidence.is_finite()
        || !min_confidence.is_finite()
        || !driver_amplitude.is_finite();
    let mut seam_degrees = 180.0_f32;
    let mut clamp_ratio = 1.0_f32;
    let end = end.min(clean_frames.len().saturating_sub(1));
    if start < end && end < clean_frames.len() {
        let sub = &clean_frames[start..=end];
        match solve_sequence(sub, &config.solver) {
            Ok(solved) if !solved.poses.is_empty() => {
                let first = absolute_rotations(&solved.poses[0].rotations);
                let last = absolute_rotations(
                    &solved.poses[solved.poses.len().saturating_sub(1)].rotations,
                );
                let mut seam = 0.0_f32;
                let mut finite = true;
                for role in CORE_BONES {
                    let index = core_index(role);
                    if !first[index].is_finite() || !last[index].is_finite() {
                        finite = false;
                        break;
                    }
                    let rest = rest_direction(role);
                    let start_direction = first[index] * rest;
                    let end_direction = last[index] * rest;
                    let angle = vector_angle(start_direction, end_direction).to_degrees();
                    if angle > seam {
                        seam = angle;
                    }
                }
                if finite && seam.is_finite() {
                    seam_degrees = seam;
                } else {
                    invalid = true;
                }
                let clamps = solved.report.clamped_elbows + solved.report.clamped_knees;
                clamp_ratio = (clamps as f32 / (sub.len() as f32 * 2.0).max(1.0)).clamp(0.0, 1.0);
            }
            _ => {
                invalid = true;
            }
        }
    } else {
        invalid = true;
    }

    RawCycle {
        segment_index,
        start,
        end,
        rep_span,
        amplitudes,
        normalized_curves,
        driver_curve,
        driver_amplitude,
        mean_confidence,
        min_confidence,
        seam_degrees,
        clamp_ratio,
        invalid,
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "segment analysis needs the cleaned sequence, per-frame diagnostics and tuning together"
)]
fn analyze_segment(
    clean_frames: &[Pose3dFrame],
    valid: &[bool],
    frame_conf: &[f32],
    smoothed: &[[f32; FEATURE_ROLE_COUNT]],
    directions: &[[Vec3; DIRECTION_COUNT]],
    segment_index: usize,
    start: usize,
    end: usize,
    fps: f32,
    config: &CollectionConfig,
) -> Option<SegmentAnalysis> {
    if end <= start || end >= smoothed.len() {
        return None;
    }
    let min_cycle_frames = ((config.min_cycle_seconds.max(0.1) * fps).round() as usize).max(2);
    let max_cycle_frames = ((config.max_cycle_seconds.max(config.min_cycle_seconds) * fps).round()
        as usize)
        .max(min_cycle_frames + 1);
    let mut whole_role_amplitudes = [0.0_f32; FEATURE_ROLE_COUNT];
    let segment_frames = end.saturating_sub(start) + 1;
    let edge_frames = (((config.pad_seconds.max(0.0) * fps).round() as usize)
        .min(segment_frames / 4))
    .min(segment_frames.saturating_sub(2) / 2);
    let core_start = (start + edge_frames).min(end);
    let core_end = end.saturating_sub(edge_frames).max(core_start);
    let mut column = Vec::with_capacity(core_end.saturating_sub(core_start) + 1);
    for (role, amplitude) in whole_role_amplitudes.iter_mut().enumerate() {
        column.clear();
        for frame in &smoothed[core_start..=core_end] {
            let value = frame[role];
            if value.is_finite() {
                column.push(value);
            }
        }
        column.sort_by(f32::total_cmp);
        if column.len() >= 4 {
            let low = percentile(&column, 0.10);
            let high = percentile(&column, 0.90);
            *amplitude = (high - low).max(0.0);
        } else if let (Some(first), Some(last)) = (column.first(), column.last()) {
            *amplitude = (last - first).max(0.0);
        }
    }
    type FrameInterval = (usize, usize);
    type OrientationCandidate = (Vec<FrameInterval>, f32, f32);
    type RoleCandidate = (usize, f32, f32, Vec<FrameInterval>);

    let collapse_span = (((0.35_f32 * fps).round() as usize).max(2)).min(min_cycle_frames);
    let mut best_role: Option<RoleCandidate> = None;
    for role in 0..FEATURE_ROLE_COUNT {
        let amplitude = whole_role_amplitudes[role];
        if amplitude < config.min_segment_amplitude_rad {
            continue;
        }
        let primary_value = |frame: usize| smoothed[frame][role];
        let mut best_orientation: Option<OrientationCandidate> = None;
        for find_minima in [true, false] {
            let boundaries =
                find_cycle_boundaries_with(start, end, collapse_span, primary_value, find_minima);
            let mut intervals: Vec<(usize, usize)> = boundaries
                .windows(2)
                .map(|pair| (pair[0], pair[1]))
                .filter(|(cycle_start, cycle_end)| {
                    let duration = cycle_end.saturating_sub(*cycle_start);
                    duration >= min_cycle_frames && duration <= max_cycle_frames
                })
                .collect();
            if intervals.is_empty()
                && end.saturating_sub(start) >= min_cycle_frames
                && end.saturating_sub(start) <= max_cycle_frames
            {
                intervals.push((start, end));
            }
            intervals.retain(|(cycle_start, cycle_end)| {
                let curve = resample_role(smoothed, role, *cycle_start, *cycle_end);
                robust_amplitude(&curve) >= config.min_rep_amplitude_rad
            });
            if intervals.is_empty() {
                continue;
            }
            let mean_correlation = if intervals.len() >= 2 {
                let waveforms: Vec<[f32; FEATURE_SAMPLES]> = intervals
                    .iter()
                    .map(|(cycle_start, cycle_end)| {
                        resample_role(smoothed, role, *cycle_start, *cycle_end)
                    })
                    .collect();
                let mut sum = 0.0_f32;
                let mut pairs = 0usize;
                for left in 0..waveforms.len() {
                    for right in (left + 1)..waveforms.len() {
                        sum += pearson(&waveforms[left], &waveforms[right]);
                        pairs += 1;
                    }
                }
                if pairs > 0 { sum / pairs as f32 } else { 0.0 }
            } else {
                1.0
            };
            let mut amplitudes: Vec<f32> = intervals
                .iter()
                .map(|(cycle_start, cycle_end)| {
                    robust_amplitude(&resample_role(smoothed, role, *cycle_start, *cycle_end))
                })
                .collect();
            let median_amplitude = if amplitudes.is_empty() {
                0.0
            } else {
                let middle = amplitudes.len() / 2;
                let (_, value, _) = amplitudes.select_nth_unstable_by(middle, f32::total_cmp);
                *value
            };
            let score = median_amplitude
                * if intervals.len() >= 2 {
                    if mean_correlation >= config.min_cycle_correlation {
                        intervals.len() as f32 * mean_correlation.clamp(0.0, 1.0)
                    } else {
                        0.25 * intervals.len() as f32 * mean_correlation.clamp(0.0, 1.0)
                    }
                } else {
                    0.5
                };
            if best_orientation
                .as_ref()
                .is_none_or(|(_, _, best_score)| score > *best_score)
            {
                best_orientation = Some((intervals, mean_correlation, score));
            }
        }
        let Some((intervals, mean_correlation, score)) = best_orientation else {
            continue;
        };
        if best_role
            .as_ref()
            .is_none_or(|(_, best_score, _, _)| score > *best_score)
        {
            best_role = Some((role, score, mean_correlation, intervals));
        }
    }
    let (primary_index, _, mean_correlation, intervals) = best_role?;
    if intervals.len() >= 2
        && (!mean_correlation.is_finite() || mean_correlation < config.min_cycle_correlation)
    {
        return None;
    }
    // Merge adjacent base intervals when a single repetition swaps sides
    // (alternating left/right) or completes a circular motion so the full
    // body returns to its start pose in 3D bone directions.
    let max_merge = config.max_cycle_merge.max(1);
    let mut merged_intervals: Vec<(usize, usize, usize)> = Vec::new();
    let mut cursor = 0usize;
    while cursor < intervals.len() {
        let start_frame = intervals[cursor].0;
        let mut end_frame = intervals[cursor].1;
        let mut span = 1usize;
        let base_error = body_loop_error(directions, start_frame, intervals[cursor].1);
        let mut error = base_error;
        while error > config.loop_closure_threshold
            && span < max_merge
            && cursor + span < intervals.len()
        {
            let candidate_end = intervals[cursor + span].1;
            if candidate_end.saturating_sub(start_frame) > max_cycle_frames {
                break;
            }
            end_frame = candidate_end;
            span += 1;
            error = body_loop_error(directions, start_frame, end_frame);
        }
        merged_intervals.push((start_frame, end_frame, span));
        cursor += span;
    }
    if merged_intervals.len() < 2 && segment_frames > max_cycle_frames * 2 {
        return None;
    }
    let mut cycles = Vec::with_capacity(merged_intervals.len());
    for (cycle_start, cycle_end, rep_span) in merged_intervals {
        let cycle = build_cycle(
            clean_frames,
            valid,
            frame_conf,
            smoothed,
            segment_index,
            primary_index,
            cycle_start,
            cycle_end,
            rep_span,
            config,
        );
        if !cycle.invalid
            && cycle.seam_degrees.is_finite()
            && cycle.seam_degrees <= config.max_cycle_seam_degrees
        {
            cycles.push(cycle);
        }
    }
    if cycles.is_empty() {
        return None;
    }
    let surviving_span: usize = cycles.iter().map(|cycle| cycle.rep_span).sum();
    if surviving_span < 2 && segment_frames > max_cycle_frames * 2 {
        return None;
    }
    let single_span_cycles: Vec<&RawCycle> =
        cycles.iter().filter(|cycle| cycle.rep_span == 1).collect();
    let fingerprint_cycle_refs: Vec<&RawCycle> = if single_span_cycles.is_empty() {
        cycles.iter().collect()
    } else {
        single_span_cycles
    };
    let cycle_count = fingerprint_cycle_refs.len();
    let mut role_amplitudes = [0.0_f32; FEATURE_ROLE_COUNT];
    let mut curves = [[0.0_f32; FEATURE_SAMPLES]; FEATURE_ROLE_COUNT];
    let mut sorted_amplitudes: Vec<f32> = Vec::with_capacity(cycle_count);
    for role in 0..FEATURE_ROLE_COUNT {
        sorted_amplitudes.clear();
        sorted_amplitudes.extend(
            fingerprint_cycle_refs
                .iter()
                .map(|cycle| cycle.amplitudes[role])
                .filter(|value| value.is_finite()),
        );
        sorted_amplitudes.sort_by(f32::total_cmp);
        let median_amplitude = if sorted_amplitudes.is_empty() {
            0.0
        } else {
            sorted_amplitudes[sorted_amplitudes.len() / 2]
        };
        role_amplitudes[role] = median_amplitude;
        if median_amplitude > 1e-6 {
            let representative = fingerprint_cycle_refs
                .iter()
                .enumerate()
                .min_by(|(_, left), (_, right)| {
                    (left.amplitudes[role] - median_amplitude)
                        .abs()
                        .total_cmp(&(right.amplitudes[role] - median_amplitude).abs())
                })
                .map(|(index, _)| index)
                .unwrap_or(0);
            curves[role] = fingerprint_cycle_refs[representative].normalized_curves[role];
        }
    }
    let max_amplitude = role_amplitudes.iter().copied().fold(0.0_f32, f32::max);
    let mut role_weights = [0.0_f32; FEATURE_ROLE_COUNT];
    for role in 0..FEATURE_ROLE_COUNT {
        if role_amplitudes[role] >= max_amplitude * 0.10 {
            role_weights[role] = role_amplitudes[role].max(0.0);
        }
    }
    let sum: f32 = role_weights.iter().sum();
    if sum > 1e-9 {
        for weight in &mut role_weights {
            *weight /= sum;
        }
    }
    for role in 0..FEATURE_ROLE_COUNT {
        if role_weights[role] > 1e-6 {
            curves[role] = normalize_curve(curves[role]);
        } else {
            curves[role] = [0.0_f32; FEATURE_SAMPLES];
        }
    }
    let mean_energy = 0.0;
    Some(SegmentAnalysis {
        segment_index,
        start,
        end,
        mean_energy,
        primary_role: FEATURE_ROLES[primary_index],
        fingerprint: ExerciseFingerprint {
            role_weights,
            curves,
        },
        cycles,
    })
}

struct ClusterDraft {
    oriented_fingerprints: Vec<ExerciseFingerprint>,
    centroid: ExerciseFingerprint,
    members: Vec<usize>,
    primary_role: BoneRole,
}

fn build_rep_clip(
    clean_frames: &[Pose3dFrame],
    start: usize,
    end: usize,
    fps: f32,
    config: &CollectionConfig,
) -> Result<MotionClip, MotionError> {
    let end = end.min(clean_frames.len().saturating_sub(1));
    if start >= end {
        return Err(MotionError::TooShort {
            frames: end.saturating_sub(start) + 1,
            min_frames: 2,
        });
    }
    let sub_frames = clean_frames[start..=end].to_vec();
    let base_sequence = Pose3dSequence::new(fps, sub_frames.clone())?;
    let mut relaxed = config.filter;
    relaxed.min_coverage = relaxed.min_coverage.min(0.45);
    relaxed.max_gap_seconds = relaxed.max_gap_seconds.max(1.0);
    let filtered = filter_sequence(&base_sequence, &relaxed);
    if let Ok(filtered) = filtered
        && filtered.frames.len() >= 4
    {
        let solved = solve_sequence(&filtered.frames, &config.solver)?;
        let keyframes: Vec<crate::clip::MotionKeyframe> = solved
            .poses
            .into_iter()
            .map(crate::clip::MotionKeyframe::from)
            .collect();
        return finish_rep_clip(keyframes, fps, start, end);
    }
    let solved = solve_sequence(&sub_frames, &config.solver)?;
    let keyframes: Vec<crate::clip::MotionKeyframe> = solved
        .poses
        .into_iter()
        .map(crate::clip::MotionKeyframe::from)
        .collect();
    finish_rep_clip(keyframes, fps, start, end)
}

fn finish_rep_clip(
    mut keyframes: Vec<crate::clip::MotionKeyframe>,
    fps: f32,
    start: usize,
    end: usize,
) -> Result<MotionClip, MotionError> {
    if keyframes.len() < 2 {
        return Err(MotionError::TooShort {
            frames: keyframes.len(),
            min_frames: 2,
        });
    }
    for keyframe in &mut keyframes {
        for rotation in &mut keyframe.rotations {
            *rotation = sanitize_normalize(*rotation);
        }
    }
    loop_blend_keyframes(&mut keyframes, 0.10)?;
    clamp_preview_hinges(&mut keyframes);
    let cycle_seconds = keyframes.len().saturating_sub(1) as f32 / fps;
    let mut metadata = std::collections::BTreeMap::new();
    metadata.insert("generator".to_string(), "raiden-motion".to_string());
    metadata.insert("collection_rep_start_frame".to_string(), start.to_string());
    metadata.insert("collection_rep_end_frame".to_string(), end.to_string());
    let mut clip = MotionClip {
        schema_version: crate::clip::SCHEMA_VERSION,
        fps,
        cycle_seconds,
        metadata,
        keyframes,
        kinematic_template: None,
    };
    clip.validate()?;
    let template = KinematicTemplate::extract(&clip);
    template.validate()?;
    clip.kinematic_template = Some(template);
    clip.validate()?;
    Ok(clip)
}

fn clamp_preview_hinges(keyframes: &mut [crate::clip::MotionKeyframe]) {
    for keyframe in keyframes {
        for (roles, reverse_positive_z) in [
            ([BoneRole::LeftForeArm, BoneRole::RightForeArm], false),
            ([BoneRole::LeftShin, BoneRole::RightShin], true),
        ] {
            for role in roles {
                let index = core_index(role);
                let local = sanitize_normalize(keyframe.rotations[index]);
                let direction = local * Vec3::NEG_Y;
                let reverse = if reverse_positive_z {
                    direction.z > 1e-4
                } else {
                    direction.z < -1e-4
                };
                if !reverse {
                    keyframe.rotations[index] = local;
                    continue;
                }
                let mut target = Vec3::new(direction.x, direction.y, 0.0);
                if target.length_squared() < 1e-8 {
                    target = Vec3::NEG_Y;
                }
                let target = target.normalize();
                let delta = rotation_between(direction, target, Vec3::X);
                keyframe.rotations[index] = sanitize_normalize(delta * local);
            }
        }
    }
}

fn score_cluster(cycles: &[&RawCycle]) -> Vec<ScoredCycle> {
    if cycles.is_empty() {
        return Vec::new();
    }
    let reference_amplitude = cycles
        .iter()
        .map(|cycle| cycle.driver_amplitude)
        .filter(|value| value.is_finite())
        .fold(0.0_f32, f32::max);
    let normalized_drivers: Vec<[f32; FEATURE_SAMPLES]> = cycles
        .iter()
        .map(|cycle| normalize_curve(cycle.driver_curve))
        .collect();
    let reference_curve = percentile_waveform(&normalized_drivers);
    let mut durations: Vec<f32> = cycles
        .iter()
        .map(|cycle| cycle.end.saturating_sub(cycle.start) as f32)
        .filter(|value| value.is_finite() && *value > 0.0)
        .collect();
    durations.sort_by(f32::total_cmp);
    let median_duration = if durations.is_empty() {
        0.0
    } else {
        durations[durations.len() / 2]
    };
    let mut scored = Vec::with_capacity(cycles.len());
    for (index, cycle) in cycles.iter().enumerate() {
        let mean_confidence = if cycle.mean_confidence.is_finite() {
            cycle.mean_confidence.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let min_confidence = if cycle.min_confidence.is_finite() {
            cycle.min_confidence.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let confidence_score = 0.6 * mean_confidence + 0.4 * min_confidence;
        let completeness = if reference_amplitude > 1e-6 && cycle.driver_amplitude.is_finite() {
            (cycle.driver_amplitude / reference_amplitude).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let amplitude_score = completeness * completeness;
        let driver_norm = normalized_drivers[index];
        let shape_similarity = {
            let dot: f32 = driver_norm
                .iter()
                .zip(reference_curve.iter())
                .map(|(a, b)| a * b)
                .sum();
            if dot.is_finite() {
                dot.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let curve = cycle.driver_curve;
        let minimum = curve.iter().copied().fold(f32::INFINITY, f32::min);
        let maximum = curve.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let midpoint = 0.5 * (minimum + maximum);
        let endpoints_high = curve[0] >= midpoint && curve[FEATURE_SAMPLES - 1] >= midpoint;
        let mut turn_index = 0usize;
        if endpoints_high {
            let mut best = f32::INFINITY;
            for (sample_index, value) in curve.iter().enumerate() {
                if *value < best {
                    best = *value;
                    turn_index = sample_index;
                }
            }
        } else {
            let mut best = f32::NEG_INFINITY;
            for (sample_index, value) in curve.iter().enumerate() {
                if *value > best {
                    best = *value;
                    turn_index = sample_index;
                }
            }
        }
        let turn_phase = turn_index as f32 / (FEATURE_SAMPLES - 1) as f32;
        let balance = (1.0 - 2.0 * (turn_phase - 0.5).abs()).clamp(0.0, 1.0);
        let balance_score = balance * balance;
        let duration = cycle.end.saturating_sub(cycle.start) as f32;
        let duration_score = if median_duration > 0.0 && duration.is_finite() {
            let deviation = (duration - median_duration).abs() / median_duration;
            (1.0 - deviation.min(0.5)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let rhythm_score =
            ((0.5 * balance_score + 0.5 * shape_similarity) * duration_score).clamp(0.0, 1.0);
        let seam_degrees = if cycle.seam_degrees.is_finite() {
            cycle.seam_degrees.max(0.0)
        } else {
            180.0
        };
        let seam_score = (1.0 - seam_degrees / 12.0).clamp(0.0, 1.0);
        let clamp_ratio = if cycle.clamp_ratio.is_finite() {
            cycle.clamp_ratio.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let clamp_score = (1.0 - clamp_ratio).clamp(0.0, 1.0);
        let mut quality = 0.26 * confidence_score
            + 0.24 * amplitude_score
            + 0.20 * rhythm_score
            + 0.20 * seam_score
            + 0.10 * clamp_score;
        if cycle.invalid || !quality.is_finite() {
            quality = 0.0;
        }
        scored.push(ScoredCycle {
            quality: RepQuality {
                mean_confidence,
                min_confidence,
                amplitude_rad: cycle.driver_amplitude.max(0.0),
                completeness,
                rhythm: rhythm_score,
                seam_angle_degrees: seam_degrees,
                clamp_ratio,
                quality: quality.clamp(0.0, 1.0),
            },
        });
    }
    scored
}

/// Analyzes a long pose sequence into deduplicated unique exercise clusters
/// with scored representative repetitions.
pub fn analyze_collection(
    sequence: &Pose3dSequence,
    config: &CollectionConfig,
) -> Result<ExerciseCollection, MotionError> {
    if sequence.is_empty() {
        return Err(MotionError::EmptySequence);
    }
    if !sequence.fps.is_finite() || sequence.fps <= 0.0 {
        return Err(MotionError::InvalidFps { fps: sequence.fps });
    }
    let fps = sequence.fps;
    let frames = &sequence.frames;
    let min_frames = ((config.min_cycle_seconds.max(0.1) * fps).round() as usize).max(2);
    if frames.len() < min_frames {
        return Err(MotionError::TooShort {
            frames: frames.len(),
            min_frames,
        });
    }
    let sanitized = sanitize_frames(frames);
    let sanitized = if sanitized.as_ptr() == frames.as_ptr() {
        None
    } else {
        Some(sanitized)
    };
    let clean_frames = sanitized.as_deref().unwrap_or(frames);

    let count = clean_frames.len();
    let mut valid = vec![false; count];
    let mut frame_conf = vec![0.0_f32; count];
    let mut valid_count = 0usize;
    let mut confidence_sum = 0.0_f32;
    for (index, frame) in frames.iter().enumerate() {
        let (conf, finite) = frame_required_confidence(frame);
        frame_conf[index] = if conf.is_finite() { conf } else { 0.0 };
        confidence_sum += frame_conf[index];
        valid[index] = finite && conf.is_finite() && conf >= config.confidence_threshold;
        if valid[index] {
            valid_count += 1;
        }
    }
    let valid_fraction = valid_count as f32 / count as f32;
    let mean_confidence = confidence_sum / count as f32;
    if valid_count == 0
        || valid_fraction < config.min_valid_fraction
        || mean_confidence < config.confidence_threshold * 0.5
    {
        return Err(MotionError::CollectionLowConfidence {
            coverage: valid_fraction,
            required: config.min_valid_fraction,
        });
    }

    let raw_signals = angle_signals(clean_frames)?;
    let smooth_window = ((config.smooth_seconds.max(0.0) * fps).round() as usize).max(1);
    let smoothed = smooth_signals(&raw_signals, smooth_window);
    let direction_window = ((config.smooth_seconds.max(0.0) * fps).round() as usize).max(1);
    let directions = bone_directions(clean_frames, direction_window)?;

    let mut energy = vec![0.0_f32; count];
    let mut last_valid: Option<usize> = None;
    let max_dt = (0.25_f32).max(1.5 / fps);
    for index in 0..count {
        if !valid[index] {
            last_valid = None;
            continue;
        }
        if let Some(previous) = last_valid {
            let dt = (frames[index].timestamp - frames[previous].timestamp) as f32;
            if dt.is_finite() && dt > 0.0 && dt <= max_dt {
                let mut diff = 0.0_f32;
                for role in 0..FEATURE_ROLE_COUNT {
                    diff += (smoothed[index][role] - smoothed[previous][role]).abs();
                }
                let value = diff / FEATURE_ROLE_COUNT as f32 / dt;
                energy[index] = if value.is_finite() {
                    value.max(0.0)
                } else {
                    0.0
                };
            }
        }
        last_valid = Some(index);
    }
    let energy_window = ((config.energy_smooth_seconds.max(0.0) * fps).round() as usize).max(1);
    let energy_smoothed = smooth_scalar(&energy, energy_window);
    let mut values: Vec<f32> = (0..count)
        .filter(|index| valid[*index])
        .map(|index| energy_smoothed[index])
        .filter(|value| value.is_finite())
        .collect();
    values.sort_by(f32::total_cmp);
    let p20 = percentile(&values, 0.20);
    let p90 = percentile(&values, 0.90);
    let threshold_high = config
        .min_activity_energy
        .max(p20 * config.noise_multiplier + config.noise_margin);
    let threshold_low = (threshold_high * 0.45).max(0.01);

    // Hysteresis activity mask.
    let mut raw_segments: Vec<(usize, usize)> = Vec::new();
    let mut in_segment = false;
    let mut segment_start = 0usize;
    for index in 0..count {
        let value = energy_smoothed[index];
        if !in_segment {
            if valid[index] && value >= threshold_high {
                in_segment = true;
                segment_start = index;
            }
        } else if !valid[index] || value < threshold_low {
            raw_segments.push((segment_start, index.saturating_sub(1)));
            in_segment = false;
        }
    }
    if in_segment {
        raw_segments.push((segment_start, count - 1));
    }

    let bridge_frames = ((config.bridge_gap_seconds.max(0.0) * fps).round() as usize).max(1);
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in raw_segments {
        if end < start {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && start <= last.1 + bridge_frames + 1
        {
            last.1 = end;
        } else {
            merged.push((start, end));
        }
    }
    let pad_frames = (config.pad_seconds.max(0.0) * fps).round() as usize;
    let min_segment_frames =
        ((config.min_segment_seconds.max(0.0) * fps).round() as usize).max(min_frames);
    for (index, segment) in merged.iter_mut().enumerate() {
        let pad_start = segment.0.saturating_sub(pad_frames);
        let pad_end = (segment.1 + pad_frames).min(count - 1);
        segment.0 = pad_start;
        segment.1 = pad_end;
        let _ = index;
    }
    // Avoid overlapping padded segments from adjacent sets.
    for index in 1..merged.len() {
        if merged[index].0 <= merged[index - 1].1 {
            let midpoint = (merged[index - 1].1 + merged[index].0) / 2;
            merged[index - 1].1 = midpoint;
            merged[index].0 = (midpoint + 1).min(merged[index].1);
        }
    }

    let mut analyses: Vec<SegmentAnalysis> = Vec::new();
    let mut rejected_transition_frames = 0usize;
    for (start, end) in merged {
        if end <= start || end - start + 1 < min_segment_frames {
            rejected_transition_frames += end.saturating_sub(start) + 1;
            continue;
        }
        let segment_index = analyses.len();
        match analyze_segment(
            clean_frames,
            &valid,
            &frame_conf,
            &smoothed,
            &directions,
            segment_index,
            start,
            end,
            fps,
            config,
        ) {
            Some(mut analysis) => {
                let energy: f32 =
                    energy_smoothed[start..=end].iter().sum::<f32>() / (end - start + 1) as f32;
                analysis.mean_energy = if energy.is_finite() { energy } else { 0.0 };
                analyses.push(analysis);
            }
            None => {
                rejected_transition_frames += end.saturating_sub(start) + 1;
            }
        }
    }
    if analyses.is_empty() {
        return Err(MotionError::CollectionNoActiveSegments {
            frames: count,
            filtered_rest_seconds: (count as f32 / fps).max(0.0),
        });
    }

    // Cluster segments by mirror-robust fingerprint.
    let mut clusters: Vec<ClusterDraft> = Vec::new();
    for (analysis_index, analysis) in analyses.iter().enumerate() {
        let mut best_cluster: Option<(usize, f32, ExerciseFingerprint)> = None;
        let mut relaxed_cluster: Option<(usize, f32, ExerciseFingerprint)> = None;
        for (index, cluster) in clusters.iter().enumerate() {
            let (similarity, oriented) =
                cluster.centroid.similarity_oriented(&analysis.fingerprint);
            let eligible_for_merge = similarity >= config.cluster_similarity_threshold;
            if eligible_for_merge
                && best_cluster
                    .as_ref()
                    .is_none_or(|(_, best, _)| similarity > *best)
            {
                best_cluster = Some((index, similarity, oriented.clone()));
            }
            if !eligible_for_merge
                && analysis.cycles.len() == 1
                && cluster
                    .members
                    .iter()
                    .any(|member_index| analyses[*member_index].cycles.len() >= 2)
            {
                let gap_frames = cluster
                    .members
                    .iter()
                    .map(|member_index| {
                        let member = &analyses[*member_index];
                        if analysis.start > member.end {
                            analysis.start - member.end
                        } else {
                            member.start.saturating_sub(analysis.end)
                        }
                    })
                    .min()
                    .unwrap_or(usize::MAX);
                let gap_seconds = gap_frames as f32 / fps;
                if gap_seconds <= config.demo_merge_max_gap_seconds
                    && similarity >= config.demo_merge_similarity_threshold
                    && relaxed_cluster
                        .as_ref()
                        .is_none_or(|(_, best, _)| similarity > *best)
                {
                    relaxed_cluster = Some((index, similarity, oriented));
                }
            }
        }
        let selected = best_cluster.or(relaxed_cluster);
        if let Some((index, _similarity, oriented)) = selected {
            let cluster = &mut clusters[index];
            cluster.oriented_fingerprints.push(oriented);
            cluster.members.push(analysis_index);
            if let Some(centroid) = ExerciseFingerprint::average(&cluster.oriented_fingerprints) {
                cluster.centroid = centroid;
            }
        } else {
            clusters.push(ClusterDraft {
                oriented_fingerprints: vec![analysis.fingerprint.clone()],
                centroid: analysis.fingerprint.clone(),
                members: vec![analysis_index],
                primary_role: analysis.primary_role,
            });
        }
    }

    // Agglomerative cleanup pass: sequential centroid updates can leave two
    // clusters whose final centroids are still clearly the same action.
    loop {
        let mut merged_pair = None;
        'search: for left in 0..clusters.len() {
            for right in (left + 1)..clusters.len() {
                let similarity = clusters[left]
                    .centroid
                    .similarity(&clusters[right].centroid);
                if similarity >= config.cluster_similarity_threshold {
                    merged_pair = Some((left, right));
                    break 'search;
                }
            }
        }
        let Some((left, right)) = merged_pair else {
            break;
        };
        let right_cluster = clusters.remove(right);
        let left_cluster = &mut clusters[left];
        let direct = left_cluster
            .centroid
            .similarity_direct(&right_cluster.centroid);
        let mirrored = left_cluster
            .centroid
            .similarity_direct(&right_cluster.centroid.mirrored());
        let should_mirror = mirrored > direct + 1e-6;
        for fingerprint in right_cluster.oriented_fingerprints {
            left_cluster.oriented_fingerprints.push(if should_mirror {
                fingerprint.mirrored()
            } else {
                fingerprint
            });
        }
        left_cluster.members.extend(right_cluster.members);
        if let Some(centroid) = ExerciseFingerprint::average(&left_cluster.oriented_fingerprints) {
            left_cluster.centroid = centroid;
        }
    }

    // Order clusters by their earliest occurrence.
    let mut cluster_order: Vec<usize> = (0..clusters.len()).collect();
    cluster_order.sort_by_key(|index| {
        clusters[*index]
            .members
            .iter()
            .filter_map(|analysis_index| analyses.get(*analysis_index))
            .map(|analysis| analysis.start)
            .min()
            .unwrap_or(usize::MAX)
    });

    let mut action_clusters: Vec<ActionCluster> = Vec::new();
    let mut total_rep_candidates = 0usize;
    for (output_index, cluster_index) in cluster_order.into_iter().enumerate() {
        let cluster = &clusters[cluster_index];
        let members = &cluster.members;
        let mut occurrences = Vec::new();
        let mut all_cycles: Vec<&RawCycle> = Vec::new();
        let mut primary_role = cluster.primary_role;
        let mut best_primary_amp = -1.0_f32;
        for &analysis_index in members {
            let analysis = &analyses[analysis_index];
            let rep_count: usize = analysis.cycles.iter().map(|cycle| cycle.rep_span).sum();
            total_rep_candidates += rep_count;
            let start_sec = (analysis.start as f32 / fps).max(0.0);
            let end_sec = (analysis.end as f32 / fps).max(start_sec);
            occurrences.push(ActionOccurrence {
                segment_index: analysis.segment_index,
                start_frame: analysis.start,
                end_frame: analysis.end,
                start_sec,
                end_sec,
                rep_count,
            });
            let amp = analysis
                .cycles
                .iter()
                .map(|cycle| cycle.driver_amplitude)
                .fold(0.0_f32, f32::max);
            if amp > best_primary_amp {
                best_primary_amp = amp;
                primary_role = analysis.primary_role;
            }
            all_cycles.extend(analysis.cycles.iter());
        }
        let scored = score_cluster(&all_cycles);
        let mut ranked: Vec<usize> = (0..scored.len()).collect();
        ranked.sort_by(|left, right| {
            scored[*right]
                .quality
                .quality
                .total_cmp(&scored[*left].quality.quality)
                .then_with(|| all_cycles[*left].start.cmp(&all_cycles[*right].start))
        });
        let top_count = config.top_reps.max(1).min(ranked.len());
        let mut selected_indices: Vec<usize> = Vec::new();
        let mut used_segments: HashSet<usize> = HashSet::new();
        for &scored_index in &ranked {
            if selected_indices.len() >= top_count {
                break;
            }
            let segment = all_cycles[scored_index].segment_index;
            if used_segments.insert(segment) {
                selected_indices.push(scored_index);
            }
        }
        for &scored_index in &ranked {
            if selected_indices.len() >= top_count {
                break;
            }
            if !selected_indices.contains(&scored_index) {
                selected_indices.push(scored_index);
            }
        }
        selected_indices.sort_by(|left, right| {
            scored[*right]
                .quality
                .quality
                .total_cmp(&scored[*left].quality.quality)
                .then_with(|| all_cycles[*left].start.cmp(&all_cycles[*right].start))
        });
        let mut best_reps: Vec<RepCandidate> = Vec::new();
        for &scored_index in &selected_indices {
            if best_reps.len() >= top_count {
                break;
            }
            let cycle = all_cycles[scored_index];
            let Ok(clip) = build_rep_clip(clean_frames, cycle.start, cycle.end, fps, config) else {
                continue;
            };
            let rank = best_reps.len();
            best_reps.push(RepCandidate {
                rank,
                segment_index: cycle.segment_index,
                start_frame: cycle.start,
                end_frame: cycle.end,
                start_sec: (cycle.start as f32 / fps).max(0.0),
                end_sec: (cycle.end as f32 / fps).max(0.0),
                cycle_seconds: (cycle.end.saturating_sub(cycle.start)) as f32 / fps,
                quality: scored[scored_index].quality.clone(),
                clip,
            });
        }
        let total_reps_estimate: usize = occurrences.iter().map(|item| item.rep_count).sum();
        action_clusters.push(ActionCluster {
            index: output_index,
            suggested_name: format!("候选动作 {}", output_index + 1),
            fingerprint: cluster.centroid.clone(),
            primary_role,
            occurrences,
            total_reps_estimate,
            best_reps,
        });
    }

    let active_frames: usize = analyses
        .iter()
        .map(|analysis| analysis.end.saturating_sub(analysis.start) + 1)
        .sum();
    let active_seconds = active_frames as f32 / fps;
    let low_conf_frames = valid.iter().filter(|value| !**value).count();
    let low_conf_seconds = low_conf_frames as f32 / fps;
    let transition_seconds = rejected_transition_frames as f32 / fps;
    let total_frames = count;
    let total_seconds = (total_frames as f32 / fps).max(0.0);
    let rest_seconds =
        (total_seconds - active_seconds - low_conf_seconds - transition_seconds).max(0.0);
    let active_segments: Vec<ActivitySegment> = analyses
        .iter()
        .map(|analysis| ActivitySegment {
            index: analysis.segment_index,
            start_frame: analysis.start,
            end_frame: analysis.end,
            start_sec: (analysis.start as f32 / fps).max(0.0),
            end_sec: (analysis.end as f32 / fps).max(0.0),
            mean_energy: analysis.mean_energy,
            rep_count: analysis.cycles.iter().map(|cycle| cycle.rep_span).sum(),
        })
        .collect();
    let candidate_segments_before_dedup = active_segments.len();
    let unique_action_count = action_clusters.len();
    let report = ActivityFilterReport {
        total_frames,
        total_seconds,
        active_segments,
        active_seconds,
        filtered_rest_seconds: rest_seconds,
        filtered_low_confidence_seconds: low_conf_seconds,
        filtered_transition_seconds: transition_seconds,
        smoothed_energy_p20: p20,
        smoothed_energy_p90: p90,
        energy_threshold: threshold_high,
        candidate_segments_before_dedup,
        unique_action_count,
        total_rep_candidates,
    };
    Ok(ExerciseCollection {
        clusters: action_clusters,
        activity_report: report,
    })
}

fn resample_to_feature_samples(values: &[f32]) -> [f32; FEATURE_SAMPLES] {
    let mut output = [0.0_f32; FEATURE_SAMPLES];
    if values.is_empty() {
        return output;
    }
    for (index, slot) in output.iter_mut().enumerate() {
        let phase = index as f32 / (FEATURE_SAMPLES - 1) as f32;
        let position = phase * (values.len() - 1) as f32;
        let lower = position.floor() as usize;
        let upper = (lower + 1).min(values.len() - 1);
        let fraction = position - lower as f32;
        let value = values[lower] * (1.0 - fraction) + values[upper] * fraction;
        *slot = if value.is_finite() { value } else { 0.0 };
    }
    output
}

fn feature_role_index(role: BoneRole) -> Option<usize> {
    FEATURE_ROLES
        .iter()
        .position(|candidate| *candidate == role)
}

fn fingerprint_from_role_curves(
    raw_curves: &[[f32; FEATURE_SAMPLES]; FEATURE_ROLE_COUNT],
) -> Option<ExerciseFingerprint> {
    let mut amplitudes = [0.0_f32; FEATURE_ROLE_COUNT];
    for (role, amplitude) in amplitudes.iter_mut().enumerate() {
        *amplitude = robust_amplitude(&raw_curves[role]);
    }
    let max_amplitude = amplitudes.iter().copied().fold(0.0_f32, f32::max);
    if max_amplitude < 1e-5 {
        return None;
    }
    let mut role_weights = [0.0_f32; FEATURE_ROLE_COUNT];
    let mut curves = [[0.0_f32; FEATURE_SAMPLES]; FEATURE_ROLE_COUNT];
    for role in 0..FEATURE_ROLE_COUNT {
        if amplitudes[role] >= max_amplitude * 0.10 {
            role_weights[role] = amplitudes[role];
        }
        curves[role] = normalize_curve(raw_curves[role]);
    }
    let sum: f32 = role_weights.iter().sum();
    if sum <= 1e-9 {
        return None;
    }
    for weight in &mut role_weights {
        *weight /= sum;
    }
    Some(ExerciseFingerprint {
        role_weights,
        curves,
    })
}

/// Builds a comparable fingerprint from a stored [`KinematicTemplate`].
pub fn fingerprint_from_template(template: &KinematicTemplate) -> Option<ExerciseFingerprint> {
    if template.phase_sample_count < 2 || template.drivers.is_empty() {
        return None;
    }
    let mut raw_curves = [[0.0_f32; FEATURE_SAMPLES]; FEATURE_ROLE_COUNT];
    let mut has_role = [false; FEATURE_ROLE_COUNT];
    for driver in &template.drivers {
        let Some(role) = feature_role_index(driver.role) else {
            continue;
        };
        if driver.reference_curve.len() < 2
            || !driver.amplitude_rad.is_finite()
            || driver.amplitude_rad <= 1e-5
        {
            continue;
        }
        raw_curves[role] = resample_to_feature_samples(&driver.reference_curve);
        has_role[role] = true;
    }
    if !has_role.iter().any(|value| *value) {
        return None;
    }
    fingerprint_from_role_curves(&raw_curves)
}

/// Builds a comparable fingerprint directly from a `.rmotion` clip.
pub fn fingerprint_from_clip(clip: &MotionClip) -> Option<ExerciseFingerprint> {
    if clip.keyframes.len() < 2 || !clip.cycle_seconds.is_finite() || clip.cycle_seconds <= 0.0 {
        return None;
    }
    let absolute_frames: Vec<[Quat; CORE_BONE_COUNT]> = (0..FEATURE_SAMPLES)
        .map(|index| {
            let phase = index as f32 / (FEATURE_SAMPLES - 1) as f32;
            clip.sample(phase * clip.cycle_seconds).absolute_rotations()
        })
        .collect();
    let mut raw_curves = [[0.0_f32; FEATURE_SAMPLES]; FEATURE_ROLE_COUNT];
    for (role_index, role) in FEATURE_ROLES.iter().enumerate() {
        let rest = rest_direction(*role);
        for (index, slot) in raw_curves[role_index].iter_mut().enumerate() {
            let rotation = absolute_frames[index][core_index(*role)];
            let direction = rotation * rest;
            let angle = direction.dot(rest).clamp(-1.0, 1.0).acos();
            *slot = if angle.is_finite() { angle } else { 0.0 };
        }
    }
    fingerprint_from_role_curves(&raw_curves)
}

/// Picks the most similar existing library reference above `min_similarity`.
pub fn best_library_match(
    fingerprint: &ExerciseFingerprint,
    references: &[(String, ExerciseFingerprint)],
    min_similarity: f32,
) -> Option<LibraryMatch> {
    let mut best: Option<LibraryMatch> = None;
    for (name, reference) in references {
        let similarity = fingerprint.similarity(reference);
        if similarity >= min_similarity
            && best
                .as_ref()
                .is_none_or(|current| similarity > current.similarity)
        {
            best = Some(LibraryMatch {
                name: name.clone(),
                similarity,
            });
        }
    }
    best
}

/// Helper used by the import UI to summarize occurrences as Chinese time ranges.
pub fn format_time_range(seconds: f32) -> String {
    let clamped = if seconds.is_finite() {
        seconds.max(0.0)
    } else {
        0.0
    };
    let total = clamped.round() as u64;
    let minutes = total / 60;
    let remainder = total % 60;
    format!("{minutes:02}:{remainder:02}")
}

#[allow(
    dead_code,
    reason = "kept for tests that fabricate fingerprints manually"
)]
pub(crate) fn quat_is_valid(rotation: Quat) -> bool {
    rotation.is_finite() && (rotation.length_squared() - 1.0).abs() < 1e-3
}

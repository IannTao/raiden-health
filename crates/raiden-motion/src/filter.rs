//! Confidence gating, short-occlusion interpolation and One-Euro smoothing.
//!
//! The filter never emits a partially filled malformed skeleton: low-confidence
//! or non-finite points become missing, short gaps are filled with a smooth
//! interpolation, and if the sequence coverage is too low or a gap is longer
//! than the configured limit a structured Chinese diagnostic is returned with
//! the offending frame intervals. One-Euro smoothing runs as a zero-phase
//! forward/backward pass so offline clips keep their movement onsets and peaks
//! while monocular high-frequency jitter is removed.

use glam::Vec3;

use crate::error::{MotionError, OcclusionInterval};
use crate::pose3d::{KEYPOINT_COUNT, Pose3dFrame, Pose3dSequence, coco};
/// Required keypoints for skeleton solving, with stable names and Chinese labels.
const REQUIRED_JOINTS: [(usize, &str, &str); 13] = [
    (coco::NOSE, "head", "头部"),
    (coco::LEFT_SHOULDER, "left_shoulder", "左肩"),
    (coco::RIGHT_SHOULDER, "right_shoulder", "右肩"),
    (coco::LEFT_ELBOW, "left_elbow", "左肘"),
    (coco::RIGHT_ELBOW, "right_elbow", "右肘"),
    (coco::LEFT_WRIST, "left_wrist", "左腕"),
    (coco::RIGHT_WRIST, "right_wrist", "右腕"),
    (coco::LEFT_HIP, "left_hip", "左髋"),
    (coco::RIGHT_HIP, "right_hip", "右髋"),
    (coco::LEFT_KNEE, "left_knee", "左膝"),
    (coco::RIGHT_KNEE, "right_knee", "右膝"),
    (coco::LEFT_ANKLE, "left_ankle", "左踝"),
    (coco::RIGHT_ANKLE, "right_ankle", "右踝"),
];

/// Filtering thresholds and One-Euro tuning.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterConfig {
    /// Minimum confidence for a keypoint to count as visible.
    pub confidence_threshold: f32,
    /// Longest contiguous gap that may be interpolated.
    pub max_gap_seconds: f32,
    /// Required fraction of visible required-keypoint cells.
    pub min_coverage: f32,
    /// One-Euro minimum cutoff frequency in Hz.
    pub one_euro_min_cutoff: f32,
    /// One-Euro speed coefficient.
    pub one_euro_beta: f32,
    /// One-Euro derivative cutoff frequency in Hz.
    pub one_euro_derivative_cutoff: f32,
}

impl Default for FilterConfig {
    fn default() -> Self {
        Self {
            confidence_threshold: 0.30,
            max_gap_seconds: 0.50,
            min_coverage: 0.75,
            one_euro_min_cutoff: 5.0,
            one_euro_beta: 0.5,
            one_euro_derivative_cutoff: 2.0,
        }
    }
}

/// Report describing what the filter repaired.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FilterReport {
    /// Number of keypoint cells filled by interpolation/hold.
    pub interpolated_samples: usize,
    /// All occlusion intervals repaired (short gaps).
    pub gaps: Vec<OcclusionInterval>,
    /// Overall required-keypoint visibility before repair.
    pub coverage: f32,
}

/// Filtered sequence ready for segmentation and solving.
#[derive(Debug, Clone)]
pub struct FilteredSequence {
    pub fps: f32,
    pub frames: Vec<Pose3dFrame>,
    pub report: FilterReport,
}

#[derive(Debug, Clone, Copy)]
struct OneEuroFilter3 {
    min_cutoff: f32,
    beta: f32,
    derivative_cutoff: f32,
    initialized: bool,
    previous_raw: Vec3,
    filtered: Vec3,
    derivative: Vec3,
}

impl OneEuroFilter3 {
    fn new(config: &FilterConfig) -> Self {
        Self {
            min_cutoff: config.one_euro_min_cutoff.max(1e-3),
            beta: config.one_euro_beta.max(0.0),
            derivative_cutoff: config.one_euro_derivative_cutoff.max(1e-3),
            initialized: false,
            previous_raw: Vec3::ZERO,
            filtered: Vec3::ZERO,
            derivative: Vec3::ZERO,
        }
    }

    fn alpha(cutoff: f32, dt: f32) -> f32 {
        let tau = 1.0 / (std::f32::consts::TAU * cutoff.max(1e-4));
        1.0 / (1.0 + tau / dt.max(1e-6))
    }

    fn filter(&mut self, input: Vec3, dt: f32) -> Vec3 {
        if !input.is_finite() {
            return self.filtered;
        }
        if !self.initialized {
            self.initialized = true;
            self.previous_raw = input;
            self.filtered = input;
            self.derivative = Vec3::ZERO;
            return input;
        }
        let dt = dt.max(1e-5);
        let raw_delta = (input - self.previous_raw) / dt;
        let alpha_d = Self::alpha(self.derivative_cutoff, dt);
        self.derivative = self.derivative.lerp(raw_delta, alpha_d);
        let cutoff = Vec3::new(
            self.min_cutoff + self.beta * self.derivative.x.abs(),
            self.min_cutoff + self.beta * self.derivative.y.abs(),
            self.min_cutoff + self.beta * self.derivative.z.abs(),
        );
        let alpha_x = Self::alpha(cutoff.x, dt);
        let alpha_y = Self::alpha(cutoff.y, dt);
        let alpha_z = Self::alpha(cutoff.z, dt);
        self.filtered = Vec3::new(
            self.filtered.x + alpha_x * (input.x - self.filtered.x),
            self.filtered.y + alpha_y * (input.y - self.filtered.y),
            self.filtered.z + alpha_z * (input.z - self.filtered.z),
        );
        self.previous_raw = input;
        if self.filtered.is_finite() {
            self.filtered
        } else {
            input
        }
    }
}

/// Smoothstep interpolation weight `3t² - 2t³`.
fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn interpolate_channel(raw: &[Vec3], valid: &[bool]) -> (Vec<Vec3>, usize) {
    let count = raw.len();
    let mut filled = vec![Vec3::ZERO; count];
    let mut repaired = 0;
    let mut previous_valid = vec![None; count];
    let mut last = None;
    for index in 0..count {
        if valid[index] {
            last = Some(index);
        }
        previous_valid[index] = last;
    }
    let mut next_valid = vec![None; count];
    let mut next = None;
    for index in (0..count).rev() {
        if valid[index] {
            next = Some(index);
        }
        next_valid[index] = next;
    }
    for index in 0..count {
        if valid[index] {
            filled[index] = raw[index];
            continue;
        }
        repaired += 1;
        match (previous_valid[index], next_valid[index]) {
            (Some(before), Some(after)) if before < after => {
                let t = (index - before) as f32 / (after - before) as f32;
                filled[index] = raw[before].lerp(raw[after], smoothstep(t));
            }
            (Some(before), _) => filled[index] = raw[before],
            (_, Some(after)) => filled[index] = raw[after],
            (None, None) => filled[index] = Vec3::ZERO,
        }
    }
    (filled, repaired)
}

fn joint_interval(
    index: usize,
    start_frame: usize,
    end_frame: usize,
    fps: f32,
) -> OcclusionInterval {
    let (_, name, label) = REQUIRED_JOINTS
        .iter()
        .find(|(joint, _, _)| *joint == index)
        .copied()
        .unwrap_or((index, "unknown", "未知关键点"));
    OcclusionInterval {
        joint: name,
        joint_label: label,
        start_frame,
        end_frame,
        seconds: (end_frame - start_frame + 1) as f32 / fps,
    }
}

/// Filters a 3D pose sequence.
pub fn filter_sequence(
    sequence: &Pose3dSequence,
    config: &FilterConfig,
) -> Result<FilteredSequence, MotionError> {
    let frames = &sequence.frames;
    if frames.is_empty() {
        return Err(MotionError::EmptySequence);
    }
    let fps = sequence.fps;
    if !fps.is_finite() || fps <= 0.0 {
        return Err(MotionError::InvalidFps { fps });
    }
    let count = frames.len();
    let max_gap_frames = ((config.max_gap_seconds.max(0.0) * fps).round() as usize).max(1);

    // Build per-joint validity masks.
    let mut per_joint_valid = vec![vec![false; count]; KEYPOINT_COUNT];
    for (frame_index, frame) in frames.iter().enumerate() {
        for joint in 0..KEYPOINT_COUNT {
            let confidence = frame.confidences[joint];
            let position = frame.positions[joint];
            per_joint_valid[joint][frame_index] = position.is_finite()
                && confidence.is_finite()
                && confidence >= config.confidence_threshold;
        }
    }

    // Required-keypoint coverage and gap diagnostics.
    let mut visible_required = 0usize;
    let total_required = count * REQUIRED_JOINTS.len();
    let mut all_gaps = Vec::new();
    let mut fatal_gaps = Vec::new();
    let mut per_required_mask: Vec<Vec<bool>> = vec![vec![true; count]; KEYPOINT_COUNT];
    for (index, _, _) in REQUIRED_JOINTS {
        let mask = &per_joint_valid[index];
        per_required_mask[index] = mask.clone();
        visible_required += mask.iter().filter(|visible| **visible).count();
        let mut cursor = 0;
        while cursor < count {
            if mask[cursor] {
                cursor += 1;
                continue;
            }
            let start = cursor;
            while cursor < count && !mask[cursor] {
                cursor += 1;
            }
            let end = cursor - 1;
            let interval = joint_interval(index, start, end, fps);
            let gap_length = end - start + 1;
            let whole_missing = start == 0 && end + 1 == count;
            all_gaps.push(interval.clone());
            if gap_length > max_gap_frames || whole_missing {
                fatal_gaps.push(interval);
            }
        }
    }
    let coverage = visible_required as f32 / total_required as f32;
    if coverage < config.min_coverage {
        let mut intervals = all_gaps;
        intervals.sort_by_key(|interval| interval.start_frame);
        intervals.dedup_by(|a, b| {
            a.start_frame == b.start_frame && a.end_frame == b.end_frame && a.joint == b.joint
        });
        return Err(MotionError::LowCoverage {
            coverage,
            required: config.min_coverage,
            intervals,
        });
    }
    if !fatal_gaps.is_empty() {
        fatal_gaps.sort_by_key(|interval| interval.start_frame);
        return Err(MotionError::OcclusionTooLong {
            max_gap_seconds: config.max_gap_seconds,
            intervals: fatal_gaps,
        });
    }

    // Interpolate every joint. Non-required face detail joints never create a
    // fatal diagnostic; if they are completely invisible they fall back to zero.
    let mut cleaned_positions = vec![vec![Vec3::ZERO; KEYPOINT_COUNT]; count];
    let mut interpolated_samples = 0usize;
    for joint in 0..KEYPOINT_COUNT {
        let raw: Vec<Vec3> = frames.iter().map(|frame| frame.positions[joint]).collect();
        let valid = if REQUIRED_JOINTS.iter().any(|(index, _, _)| *index == joint) {
            per_required_mask[joint].clone()
        } else {
            per_joint_valid[joint].clone()
        };
        if REQUIRED_JOINTS.iter().any(|(index, _, _)| *index == joint)
            || valid.iter().any(|value| *value)
        {
            let (filled, repaired) = interpolate_channel(&raw, &valid);
            interpolated_samples += repaired;
            for (frame_index, position) in filled.into_iter().enumerate() {
                cleaned_positions[frame_index][joint] = position;
            }
        }
    }

    // Optional toes: filter them when usable, otherwise drop them cleanly and
    // let the solver use grounded flat-foot orientation.
    let has_toes = frames.iter().any(|frame| frame.toes.is_some());
    let mut cleaned_toes: Vec<Option<[Vec3; 2]>> = vec![None; count];
    if has_toes {
        let mut usable = true;
        let mut sides: [Vec<Vec3>; 2] = [vec![Vec3::ZERO; count], vec![Vec3::ZERO; count]];
        for side in 0..2 {
            let mut raw = vec![Vec3::ZERO; count];
            let mut valid = vec![false; count];
            for (frame_index, frame) in frames.iter().enumerate() {
                if let Some(toes) = frame.toes {
                    raw[frame_index] = toes[side];
                    valid[frame_index] = toes[side].is_finite()
                        && frame.ankle_confidence(side).is_finite()
                        && frame.ankle_confidence(side) >= config.confidence_threshold;
                }
            }
            let first = valid.iter().position(|value| *value);
            let last = valid.iter().rposition(|value| *value);
            let (Some(first), Some(last)) = (first, last) else {
                usable = false;
                break;
            };
            if (last - first + 1) != count {
                // Check that leading/trailing/interior gaps are all short.
                let mut cursor = 0;
                let mut too_long = false;
                while cursor < count {
                    if valid[cursor] {
                        cursor += 1;
                        continue;
                    }
                    let start = cursor;
                    while cursor < count && !valid[cursor] {
                        cursor += 1;
                    }
                    if cursor - start > max_gap_frames {
                        too_long = true;
                        break;
                    }
                }
                if too_long {
                    usable = false;
                    break;
                }
            }
            let (filled, repaired) = interpolate_channel(&raw, &valid);
            interpolated_samples += repaired;
            sides[side] = filled;
        }
        if usable {
            for frame_index in 0..count {
                cleaned_toes[frame_index] = Some([sides[0][frame_index], sides[1][frame_index]]);
            }
        }
    }

    // Zero-phase One-Euro smoothing per joint (forward pass then backward pass)
    // removes high-frequency monocular jitter without phase lag, preserving
    // movement onsets and peak amplitude for round-trip reconstruction.
    let frame_dt = |index: usize| -> f32 {
        if index == 0 {
            1.0 / fps
        } else {
            let delta = frames[index].timestamp - frames[index - 1].timestamp;
            if delta.is_finite() && delta > 1e-6 {
                delta as f32
            } else {
                1.0 / fps
            }
        }
    };
    let mut forward_filters = vec![OneEuroFilter3::new(config); KEYPOINT_COUNT];
    let mut forward_toe_filters = [OneEuroFilter3::new(config), OneEuroFilter3::new(config)];
    let mut forward_positions = vec![[Vec3::ZERO; KEYPOINT_COUNT]; count];
    let mut forward_toes: Vec<Option<[Vec3; 2]>> = vec![None; count];
    for frame_index in 0..count {
        let dt = frame_dt(frame_index);
        for joint in 0..KEYPOINT_COUNT {
            forward_positions[frame_index][joint] =
                forward_filters[joint].filter(cleaned_positions[frame_index][joint], dt);
        }
        forward_toes[frame_index] = cleaned_toes[frame_index].map(|toes| {
            [
                forward_toe_filters[0].filter(toes[0], dt),
                forward_toe_filters[1].filter(toes[1], dt),
            ]
        });
    }
    let mut backward_filters = vec![OneEuroFilter3::new(config); KEYPOINT_COUNT];
    let mut backward_toe_filters = [OneEuroFilter3::new(config), OneEuroFilter3::new(config)];
    let mut final_positions = vec![[Vec3::ZERO; KEYPOINT_COUNT]; count];
    let mut final_toes: Vec<Option<[Vec3; 2]>> = vec![None; count];
    for frame_index in (0..count).rev() {
        let dt = if frame_index + 1 < count {
            frame_dt(frame_index + 1)
        } else {
            1.0 / fps
        };
        for joint in 0..KEYPOINT_COUNT {
            final_positions[frame_index][joint] =
                backward_filters[joint].filter(forward_positions[frame_index][joint], dt);
        }
        final_toes[frame_index] = forward_toes[frame_index].map(|toes| {
            [
                backward_toe_filters[0].filter(toes[0], dt),
                backward_toe_filters[1].filter(toes[1], dt),
            ]
        });
    }
    let mut filtered_frames = Vec::with_capacity(count);
    for frame_index in 0..count {
        let frame = &frames[frame_index];
        filtered_frames.push(Pose3dFrame {
            timestamp: frame.timestamp,
            positions: final_positions[frame_index],
            confidences: frame.confidences,
            toes: final_toes[frame_index],
        });
    }

    let mut gaps = all_gaps;
    gaps.sort_by_key(|interval| interval.start_frame);
    Ok(FilteredSequence {
        fps,
        frames: filtered_frames,
        report: FilterReport {
            interpolated_samples,
            gaps,
            coverage,
        },
    })
}

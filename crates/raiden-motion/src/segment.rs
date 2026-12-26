//! Automatic single-cycle segmentation, seamless loop blending and primary
//! motion joint detection.

use glam::{Quat, Vec3};
use raiden_avatar::{BoneRole, CORE_BONES};

use crate::clip::MotionKeyframe;
use crate::error::MotionError;
use crate::geometry::{
    CORE_BONE_COUNT, absolute_rotations, core_index, local_from_absolute, sanitize_normalize, slerp,
};
use crate::pose3d::Pose3dFrame;
use crate::solver::extract_body_points;

/// How the cycle range is chosen after cropping and filtering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CycleSelection {
    /// Detect the primary joint and pick the most stable complete cycle.
    Auto,
    /// Use an explicit inclusive range `[start_frame, end_frame]` in the
    /// cropped/filtered sequence.
    Explicit {
        start_frame: usize,
        end_frame: usize,
    },
}

/// Segmentation and loop blending options.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentConfig {
    /// Minimum duration of a candidate cycle, in seconds.
    pub min_cycle_seconds: f32,
    /// Minimum autocorrelation coefficient to accept a period estimate.
    pub min_autocorr: f32,
    /// Minimum number of frames in a valid cycle segment.
    pub min_frames: usize,
    /// Fraction of frames at each end used for quaternion slerp loop blending.
    pub blend_fraction: f32,
}

impl Default for SegmentConfig {
    fn default() -> Self {
        Self {
            min_cycle_seconds: 0.8,
            min_autocorr: 0.5,
            min_frames: 8,
            blend_fraction: 0.10,
        }
    }
}

/// Report of the chosen cycle and primary motion joint.
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentReport {
    /// Inclusive first frame of the chosen cycle.
    pub start_frame: usize,
    /// Inclusive last frame of the chosen cycle.
    pub end_frame: usize,
    /// Largest-amplitude motion joint used as the cycle driver.
    pub primary_role: BoneRole,
    /// Peak-to-peak angular amplitude of the driver in radians.
    pub driver_amplitude: f32,
    /// Duration of the chosen cycle in seconds.
    pub cycle_seconds: f32,
    /// Stability score in `0.0..=1.0` (1.0 for a single or explicit cycle).
    pub stability: f32,
    /// Autocorrelation lag estimate of one period, in frames.
    pub autocorr_period: Option<usize>,
    /// Whether the cycle was explicitly overridden by the caller.
    pub explicit: bool,
}

fn vector_angle(a: Vec3, b: Vec3) -> f32 {
    if a.length_squared() < 1e-10 || b.length_squared() < 1e-10 {
        return 0.0;
    }
    let a = a.normalize();
    let b = b.normalize();
    let dot = a.dot(b).clamp(-1.0, 1.0);
    // atan2 with the cross-product magnitude avoids acos precision loss near 0
    // and pi, where rest-pose signals can otherwise jitter between frames.
    a.cross(b).length().atan2(dot)
}

fn driver_signals(frames: &[Pose3dFrame]) -> Result<Vec<(BoneRole, Vec<f32>)>, MotionError> {
    let points = frames
        .iter()
        .enumerate()
        .map(|(index, frame)| extract_body_points(frame, index))
        .collect::<Result<Vec<_>, _>>()?;
    let toes_available = points
        .iter()
        .all(|point| point.left_toe.is_some() && point.right_toe.is_some());
    let mut signals = Vec::new();
    let mut push = |role: BoneRole, signal: Vec<f32>| signals.push((role, signal));

    let mut thigh_left = Vec::with_capacity(frames.len());
    let mut thigh_right = Vec::with_capacity(frames.len());
    let mut shin_left = Vec::with_capacity(frames.len());
    let mut shin_right = Vec::with_capacity(frames.len());
    let mut upper_left = Vec::with_capacity(frames.len());
    let mut upper_right = Vec::with_capacity(frames.len());
    let mut fore_left = Vec::with_capacity(frames.len());
    let mut fore_right = Vec::with_capacity(frames.len());
    let mut torso = Vec::with_capacity(frames.len());
    let mut foot_left = Vec::with_capacity(frames.len());
    let mut foot_right = Vec::with_capacity(frames.len());
    for point in &points {
        thigh_left.push(vector_angle(point.left_knee - point.left_hip, Vec3::NEG_Y));
        thigh_right.push(vector_angle(
            point.right_knee - point.right_hip,
            Vec3::NEG_Y,
        ));
        shin_left.push(vector_angle(
            point.left_ankle - point.left_knee,
            Vec3::NEG_Y,
        ));
        shin_right.push(vector_angle(
            point.right_ankle - point.right_knee,
            Vec3::NEG_Y,
        ));
        upper_left.push(vector_angle(
            point.left_elbow - point.left_shoulder,
            Vec3::NEG_Y,
        ));
        upper_right.push(vector_angle(
            point.right_elbow - point.right_shoulder,
            Vec3::NEG_Y,
        ));
        fore_left.push(vector_angle(
            point.left_wrist - point.left_elbow,
            Vec3::NEG_Y,
        ));
        fore_right.push(vector_angle(
            point.right_wrist - point.right_elbow,
            Vec3::NEG_Y,
        ));
        torso.push(vector_angle(
            point.shoulder_center() - point.hip_center(),
            Vec3::Y,
        ));
        if let (Some(left_toe), Some(right_toe)) = (point.left_toe, point.right_toe) {
            foot_left.push(vector_angle(left_toe - point.left_ankle, Vec3::Z));
            foot_right.push(vector_angle(right_toe - point.right_ankle, Vec3::Z));
        }
    }
    push(BoneRole::LeftThigh, thigh_left);
    push(BoneRole::RightThigh, thigh_right);
    push(BoneRole::LeftShin, shin_left);
    push(BoneRole::RightShin, shin_right);
    push(BoneRole::LeftUpperArm, upper_left);
    push(BoneRole::RightUpperArm, upper_right);
    push(BoneRole::LeftForeArm, fore_left);
    push(BoneRole::RightForeArm, fore_right);
    push(BoneRole::Chest, torso);
    if toes_available {
        push(BoneRole::LeftFoot, foot_left);
        push(BoneRole::RightFoot, foot_right);
    }
    Ok(signals)
}

fn amplitude(signal: &[f32]) -> f32 {
    let mut minimum = f32::INFINITY;
    let mut maximum = f32::NEG_INFINITY;
    for value in signal {
        minimum = minimum.min(*value);
        maximum = maximum.max(*value);
    }
    if minimum.is_finite() && maximum.is_finite() {
        maximum - minimum
    } else {
        0.0
    }
}

fn select_primary(signals: &[(BoneRole, Vec<f32>)]) -> (BoneRole, Vec<f32>, f32) {
    let mut best_role = BoneRole::LeftThigh;
    let mut best_signal = Vec::new();
    let mut best_amplitude = -1.0_f32;
    for (role, signal) in signals {
        let current = amplitude(signal);
        if current > best_amplitude + 1e-6 {
            best_amplitude = current;
            best_role = *role;
            best_signal = signal.clone();
        }
    }
    (best_role, best_signal, best_amplitude.max(0.0))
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

fn autocorrelation_peak(
    signal: &[f32],
    min_lag: usize,
    max_lag: usize,
    min_correlation: f32,
) -> Option<usize> {
    let count = signal.len();
    if count < 4 || min_lag >= count {
        return None;
    }
    let max_lag = max_lag.min(count.saturating_sub(2));
    if min_lag > max_lag {
        return None;
    }
    let correlations: Vec<f32> = (min_lag..=max_lag)
        .map(|lag| pearson(&signal[..count - lag], &signal[lag..]))
        .collect();
    let best = correlations
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    if !best.is_finite() || best < min_correlation {
        return None;
    }
    let threshold = min_correlation.max(best - 0.08);
    for (offset, correlation) in correlations.iter().enumerate() {
        let lag = min_lag + offset;
        if *correlation < threshold {
            continue;
        }
        let left_ok = offset == 0 || *correlation >= correlations[offset - 1] - 1e-4;
        let right_ok =
            offset + 1 == correlations.len() || *correlation >= correlations[offset + 1] - 1e-4;
        if left_ok && right_ok {
            return Some(lag);
        }
    }
    None
}

fn find_extrema(signal: &[f32], find_minima: bool) -> Vec<usize> {
    let count = signal.len();
    if count < 2 {
        return Vec::new();
    }
    let minimum = signal.iter().copied().fold(f32::INFINITY, f32::min);
    let maximum = signal.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let span = (maximum - minimum).max(1e-6);
    let tolerance = span * 1e-4;
    let mut boundaries = Vec::new();
    let qualifies = |value: f32| {
        if find_minima {
            value <= minimum + 0.30 * span
        } else {
            value >= maximum - 0.30 * span
        }
    };
    if find_minima {
        if signal[0] <= signal[1] + tolerance && qualifies(signal[0]) {
            boundaries.push(0);
        }
        for index in 1..count - 1 {
            if signal[index] <= signal[index - 1] + tolerance
                && signal[index] <= signal[index + 1] + tolerance
                && qualifies(signal[index])
            {
                if boundaries.last().is_some_and(|last| *last + 1 == index) {
                    if signal[index] < signal[*boundaries.last().unwrap()] {
                        *boundaries.last_mut().unwrap() = index;
                    }
                } else {
                    boundaries.push(index);
                }
            }
        }
        if signal[count - 1] <= signal[count - 2] + tolerance && qualifies(signal[count - 1]) {
            boundaries.push(count - 1);
        }
    } else {
        if signal[0] >= signal[1] - tolerance && qualifies(signal[0]) {
            boundaries.push(0);
        }
        for index in 1..count - 1 {
            if signal[index] >= signal[index - 1] - tolerance
                && signal[index] >= signal[index + 1] - tolerance
                && qualifies(signal[index])
            {
                if boundaries.last().is_some_and(|last| *last + 1 == index) {
                    if signal[index] > signal[*boundaries.last().unwrap()] {
                        *boundaries.last_mut().unwrap() = index;
                    }
                } else {
                    boundaries.push(index);
                }
            }
        }
        if signal[count - 1] >= signal[count - 2] - tolerance && qualifies(signal[count - 1]) {
            boundaries.push(count - 1);
        }
    }
    boundaries
}

fn sample_phase(signal: &[f32], start: usize, end: usize, phase: f32) -> f32 {
    let position = start as f32 + phase.clamp(0.0, 1.0) * (end - start) as f32;
    let lower = position.floor() as usize;
    let upper = (lower + 1).min(end).min(signal.len() - 1);
    let fraction = position - lower as f32;
    let lower = lower.min(signal.len() - 1);
    signal[lower] * (1.0 - fraction) + signal[upper] * fraction
}

fn resample_cycle(signal: &[f32], start: usize, end: usize) -> Vec<f32> {
    const SAMPLES: usize = 32;
    (0..SAMPLES)
        .map(|index| sample_phase(signal, start, end, index as f32 / (SAMPLES - 1) as f32))
        .collect()
}

fn detect_auto_cycle(
    signal: &[f32],
    fps: f32,
    config: &SegmentConfig,
) -> Result<(usize, usize, f32, Option<usize>), MotionError> {
    let count = signal.len();
    let min_span_frames = ((config.min_cycle_seconds * fps).ceil() as usize)
        .max(config.min_frames.saturating_sub(1))
        .max(2);
    let min_lag = min_span_frames;
    let max_lag = ((count as f32) * 0.6).floor() as usize;
    let autocorr = autocorrelation_peak(signal, min_lag, max_lag, config.min_autocorr);

    let mut is_minima = true;
    let mut boundaries = find_extrema(signal, true);
    if boundaries.len() < 2 {
        is_minima = false;
        boundaries = find_extrema(signal, false);
    }
    // Collapse spurious near-duplicate extrema (tiny numerical wiggles in flat
    // regions) so only one boundary survives per cycle phase.
    let mut collapsed: Vec<usize> = Vec::new();
    for boundary in boundaries {
        if let Some(last) = collapsed.last().copied()
            && boundary - last < min_span_frames
        {
            let replace = if is_minima {
                signal[boundary] < signal[last] - 1e-6
            } else {
                signal[boundary] > signal[last] + 1e-6
            };
            if replace {
                *collapsed.last_mut().unwrap() = boundary;
            }
        } else {
            collapsed.push(boundary);
        }
    }
    let boundaries = collapsed;
    let mut intervals: Vec<(usize, usize)> = boundaries
        .windows(2)
        .map(|pair| (pair[0], pair[1]))
        .filter(|(start, end)| end - start >= min_span_frames)
        .collect();
    if let Some(period) = autocorr
        && !intervals.is_empty()
    {
        let near: Vec<(usize, usize)> = intervals
            .iter()
            .copied()
            .filter(|(start, end)| {
                let length = (end - start) as f32;
                (length - period as f32).abs() <= 0.30 * period as f32
            })
            .collect();
        if !near.is_empty() {
            intervals = near;
        }
    }
    if intervals.is_empty() {
        if count.saturating_sub(1) >= min_span_frames {
            intervals.push((0, count - 1));
        } else {
            return Err(MotionError::TooShort {
                frames: count,
                min_frames: config.min_frames,
            });
        }
    }

    let waveforms: Vec<Vec<f32>> = intervals
        .iter()
        .map(|(start, end)| resample_cycle(signal, *start, *end))
        .collect();
    let mut best_index = 0usize;
    let mut best_score = -2.0_f32;
    for (index, waveform) in waveforms.iter().enumerate() {
        let mut score = 1.0_f32;
        if waveforms.len() > 1 {
            let mut sum = 0.0_f32;
            let mut count_pairs = 0usize;
            for (other_index, other) in waveforms.iter().enumerate() {
                if other_index == index {
                    continue;
                }
                sum += pearson(waveform, other);
                count_pairs += 1;
            }
            score = if count_pairs == 0 {
                1.0
            } else {
                sum / count_pairs as f32
            };
        }
        // Mild preference for a duration closest to the autocorrelation period
        // when shapes tie.
        if let Some(period) = autocorr {
            let (start, end) = intervals[index];
            let deviation = ((end - start) as f32 - period as f32).abs() / period as f32;
            score -= deviation * 0.1;
        }
        if score > best_score + 1e-6 {
            best_score = score;
            best_index = index;
        }
    }
    let (start, end) = intervals[best_index];
    Ok((start, end, best_score.clamp(-1.0, 1.0), autocorr))
}

/// Chooses a single complete cycle on filtered frames.
pub fn segment_sequence(
    frames: &[Pose3dFrame],
    fps: f32,
    selection: CycleSelection,
    config: &SegmentConfig,
) -> Result<SegmentReport, MotionError> {
    if frames.is_empty() {
        return Err(MotionError::EmptySequence);
    }
    if !fps.is_finite() || fps <= 0.0 {
        return Err(MotionError::InvalidFps { fps });
    }
    let min_frames = config.min_frames.max(2);
    if frames.len() < min_frames {
        return Err(MotionError::TooShort {
            frames: frames.len(),
            min_frames,
        });
    }
    let signals = driver_signals(frames)?;
    let (primary_role, signal, driver_amplitude) = select_primary(&signals);
    if driver_amplitude < 1e-3 {
        return Err(MotionError::DegenerateSkeleton {
            frame: 0,
            reason: "所有驱动关节的运动幅度都接近零，无法识别有效动作周期".to_string(),
        });
    }
    match selection {
        CycleSelection::Explicit {
            start_frame,
            end_frame,
        } => {
            if start_frame >= end_frame
                || end_frame >= frames.len()
                || end_frame - start_frame + 1 < min_frames
            {
                return Err(MotionError::InvalidCycleRange {
                    start_frame,
                    end_frame,
                    frame_count: frames.len(),
                    min_frames,
                });
            }
            Ok(SegmentReport {
                start_frame,
                end_frame,
                primary_role,
                driver_amplitude,
                cycle_seconds: (end_frame - start_frame) as f32 / fps,
                stability: 1.0,
                autocorr_period: None,
                explicit: true,
            })
        }
        CycleSelection::Auto => {
            let (start_frame, end_frame, stability, autocorr_period) =
                detect_auto_cycle(&signal, fps, config)?;
            Ok(SegmentReport {
                start_frame,
                end_frame,
                primary_role,
                driver_amplitude,
                cycle_seconds: (end_frame - start_frame) as f32 / fps,
                stability,
                autocorr_period,
                explicit: false,
            })
        }
    }
}

/// Applies a symmetric quaternion slerp loop blend over the first and last
/// `blend_fraction` frames, making first and last keyframes identical while
/// smoothly distributing any seam mismatch on both ends.
pub fn loop_blend_keyframes(
    keyframes: &mut [MotionKeyframe],
    blend_fraction: f32,
) -> Result<(), MotionError> {
    let count = keyframes.len();
    if count < 3 {
        return Ok(());
    }
    let fraction = if blend_fraction.is_finite() {
        blend_fraction.clamp(0.0, 0.4)
    } else {
        0.0
    };
    if fraction <= 1e-6 {
        return Ok(());
    }
    let blend = (((count - 1) as f32 * fraction).round() as usize)
        .max(1)
        .min((count - 1) / 2);
    if blend == 0 {
        return Ok(());
    }
    let first = keyframes[0];
    let last = keyframes[count - 1];
    let abs_start = absolute_rotations(&first.rotations);
    let abs_end = absolute_rotations(&last.rotations);
    let mut mid = [Quat::IDENTITY; CORE_BONE_COUNT];
    for role in CORE_BONES {
        let index = core_index(role);
        mid[index] = slerp(abs_end[index], abs_start[index], 0.5);
    }
    let mid_drop = 0.5 * (first.hip_drop + last.hip_drop);
    let mid_root = [
        0.5 * (first.root_xz[0] + last.root_xz[0]),
        0.5 * (first.root_xz[1] + last.root_xz[1]),
    ];

    for (index, keyframe) in keyframes.iter_mut().take(blend).enumerate() {
        let weight = index as f32 / blend as f32;
        // Head region: from the shared midpoint back to the original start.
        let mut absolute = [Quat::IDENTITY; CORE_BONE_COUNT];
        for role in CORE_BONES {
            let slot = core_index(role);
            absolute[slot] = slerp(mid[slot], abs_start[slot], weight);
        }
        keyframe.rotations = local_from_absolute(&absolute);
        keyframe.hip_drop = mid_drop + (first.hip_drop - mid_drop) * weight;
        keyframe.root_xz = [
            mid_root[0] + (first.root_xz[0] - mid_root[0]) * weight,
            mid_root[1] + (first.root_xz[1] - mid_root[1]) * weight,
        ];
    }
    for (offset, keyframe) in keyframes.iter_mut().skip(count - blend).enumerate() {
        let weight = (offset + 1) as f32 / blend as f32;
        // Tail region: from the original end into the shared midpoint.
        let mut absolute = [Quat::IDENTITY; CORE_BONE_COUNT];
        for role in CORE_BONES {
            let slot = core_index(role);
            absolute[slot] = slerp(abs_end[slot], mid[slot], weight);
        }
        keyframe.rotations = local_from_absolute(&absolute);
        keyframe.hip_drop = last.hip_drop + (mid_drop - last.hip_drop) * weight;
        keyframe.root_xz = [
            last.root_xz[0] + (mid_root[0] - last.root_xz[0]) * weight,
            last.root_xz[1] + (mid_root[1] - last.root_xz[1]) * weight,
        ];
    }

    for keyframe in keyframes.iter_mut() {
        keyframe.hip_drop = if keyframe.hip_drop.is_finite() {
            keyframe.hip_drop
        } else {
            mid_drop
        };
        keyframe.root_xz = [
            if keyframe.root_xz[0].is_finite() {
                keyframe.root_xz[0]
            } else {
                mid_root[0]
            },
            if keyframe.root_xz[1].is_finite() {
                keyframe.root_xz[1]
            } else {
                mid_root[1]
            },
        ];
        for rotation in &mut keyframe.rotations {
            *rotation = sanitize_normalize(*rotation);
        }
    }
    Ok(())
}

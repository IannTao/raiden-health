//! Input data structures for 3D human joint sequences.
//!
//! Both standard 17-point COCO-3D and Human3.6M-17 layouts are accepted and
//! normalised into the canonical 17-point COCO ordering used by the rest of the
//! crate. Coordinates are expected in metres in canonical humanoid/world axes:
//! `+X` is the subject's left, `+Y` is up, `+Z` is the subject's forward
//! direction. Frames carry a timestamp in seconds and one confidence per
//! keypoint; optional toe points can be supplied to recover exact foot pitch.

use glam::Vec3;

use crate::error::MotionError;

/// Number of keypoints in the canonical layout (COCO-17).
pub const KEYPOINT_COUNT: usize = 17;

/// COCO-17 keypoint indices.
pub mod coco {
    pub const NOSE: usize = 0;
    pub const LEFT_EYE: usize = 1;
    pub const RIGHT_EYE: usize = 2;
    pub const LEFT_EAR: usize = 3;
    pub const RIGHT_EAR: usize = 4;
    pub const LEFT_SHOULDER: usize = 5;
    pub const RIGHT_SHOULDER: usize = 6;
    pub const LEFT_ELBOW: usize = 7;
    pub const RIGHT_ELBOW: usize = 8;
    pub const LEFT_WRIST: usize = 9;
    pub const RIGHT_WRIST: usize = 10;
    pub const LEFT_HIP: usize = 11;
    pub const RIGHT_HIP: usize = 12;
    pub const LEFT_KNEE: usize = 13;
    pub const RIGHT_KNEE: usize = 14;
    pub const LEFT_ANKLE: usize = 15;
    pub const RIGHT_ANKLE: usize = 16;
}

/// Human3.6M 17-joint benchmark indices.
pub mod h36m {
    pub const PELVIS: usize = 0;
    pub const RIGHT_HIP: usize = 1;
    pub const RIGHT_KNEE: usize = 2;
    pub const RIGHT_ANKLE: usize = 3;
    pub const LEFT_HIP: usize = 4;
    pub const LEFT_KNEE: usize = 5;
    pub const LEFT_ANKLE: usize = 6;
    pub const SPINE: usize = 7;
    pub const THORAX: usize = 8;
    pub const NECK_NOSE: usize = 9;
    pub const HEAD: usize = 10;
    pub const LEFT_SHOULDER: usize = 11;
    pub const LEFT_ELBOW: usize = 12;
    pub const LEFT_WRIST: usize = 13;
    pub const RIGHT_SHOULDER: usize = 14;
    pub const RIGHT_ELBOW: usize = 15;
    pub const RIGHT_WRIST: usize = 16;
}

/// One 3D pose observation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose3dFrame {
    /// Seconds from an arbitrary but monotonic sequence origin.
    pub timestamp: f64,
    /// Canonical COCO-17 keypoints in metres.
    pub positions: [Vec3; KEYPOINT_COUNT],
    /// Per-keypoint confidence in `0.0..=1.0` (or any comparable score).
    pub confidences: [f32; KEYPOINT_COUNT],
    /// Optional `[left_toe, right_toe]` 3D points used to recover foot pitch.
    pub toes: Option<[Vec3; 2]>,
}

impl Pose3dFrame {
    /// Builds a frame from the standard COCO-17 layout.
    pub fn from_coco17(
        timestamp: f64,
        positions: [Vec3; KEYPOINT_COUNT],
        confidences: [f32; KEYPOINT_COUNT],
    ) -> Self {
        Self {
            timestamp,
            positions,
            confidences,
            toes: None,
        }
    }

    /// Builds a frame from the standard Human3.6M-17 layout, mapping it onto
    /// the canonical COCO-17 ordering. Face keypoints default to the head point.
    pub fn from_h36m17(
        timestamp: f64,
        positions: [Vec3; KEYPOINT_COUNT],
        confidences: [f32; KEYPOINT_COUNT],
    ) -> Self {
        let head = positions[h36m::HEAD];
        let head_confidence = confidences[h36m::HEAD];
        let mut mapped_positions = [head; KEYPOINT_COUNT];
        let mut mapped_confidences = [0.0_f32; KEYPOINT_COUNT];
        for index in 0..=coco::RIGHT_EAR {
            mapped_positions[index] = head;
            mapped_confidences[index] = head_confidence;
        }
        mapped_positions[coco::LEFT_SHOULDER] = positions[h36m::LEFT_SHOULDER];
        mapped_positions[coco::RIGHT_SHOULDER] = positions[h36m::RIGHT_SHOULDER];
        mapped_positions[coco::LEFT_ELBOW] = positions[h36m::LEFT_ELBOW];
        mapped_positions[coco::RIGHT_ELBOW] = positions[h36m::RIGHT_ELBOW];
        mapped_positions[coco::LEFT_WRIST] = positions[h36m::LEFT_WRIST];
        mapped_positions[coco::RIGHT_WRIST] = positions[h36m::RIGHT_WRIST];
        mapped_positions[coco::LEFT_HIP] = positions[h36m::LEFT_HIP];
        mapped_positions[coco::RIGHT_HIP] = positions[h36m::RIGHT_HIP];
        mapped_positions[coco::LEFT_KNEE] = positions[h36m::LEFT_KNEE];
        mapped_positions[coco::RIGHT_KNEE] = positions[h36m::RIGHT_KNEE];
        mapped_positions[coco::LEFT_ANKLE] = positions[h36m::LEFT_ANKLE];
        mapped_positions[coco::RIGHT_ANKLE] = positions[h36m::RIGHT_ANKLE];
        mapped_confidences[coco::LEFT_SHOULDER] = confidences[h36m::LEFT_SHOULDER];
        mapped_confidences[coco::RIGHT_SHOULDER] = confidences[h36m::RIGHT_SHOULDER];
        mapped_confidences[coco::LEFT_ELBOW] = confidences[h36m::LEFT_ELBOW];
        mapped_confidences[coco::RIGHT_ELBOW] = confidences[h36m::RIGHT_ELBOW];
        mapped_confidences[coco::LEFT_WRIST] = confidences[h36m::LEFT_WRIST];
        mapped_confidences[coco::RIGHT_WRIST] = confidences[h36m::RIGHT_WRIST];
        mapped_confidences[coco::LEFT_HIP] = confidences[h36m::LEFT_HIP];
        mapped_confidences[coco::RIGHT_HIP] = confidences[h36m::RIGHT_HIP];
        mapped_confidences[coco::LEFT_KNEE] = confidences[h36m::LEFT_KNEE];
        mapped_confidences[coco::RIGHT_KNEE] = confidences[h36m::RIGHT_KNEE];
        mapped_confidences[coco::LEFT_ANKLE] = confidences[h36m::LEFT_ANKLE];
        mapped_confidences[coco::RIGHT_ANKLE] = confidences[h36m::RIGHT_ANKLE];
        Self {
            timestamp,
            positions: mapped_positions,
            confidences: mapped_confidences,
            toes: None,
        }
    }

    /// Adds optional left/right toe points for foot-pitch recovery.
    pub fn with_toes(mut self, left_toe: Vec3, right_toe: Vec3) -> Self {
        self.toes = Some([left_toe, right_toe]);
        self
    }

    /// Returns the confidence of the ankle associated with a toe side.
    pub(crate) fn ankle_confidence(&self, side: usize) -> f32 {
        if side == 0 {
            self.confidences[coco::LEFT_ANKLE]
        } else {
            self.confidences[coco::RIGHT_ANKLE]
        }
    }
}

/// A timestamped 3D joint sequence with a nominal frame rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Pose3dSequence {
    pub fps: f32,
    pub frames: Vec<Pose3dFrame>,
}

impl Pose3dSequence {
    /// Creates a sequence, validating fps and monotonic timestamps.
    pub fn new(fps: f32, frames: Vec<Pose3dFrame>) -> Result<Self, MotionError> {
        if !fps.is_finite() || fps <= 0.0 {
            return Err(MotionError::InvalidFps { fps });
        }
        let mut previous = f64::NEG_INFINITY;
        for (index, frame) in frames.iter().enumerate() {
            if !frame.timestamp.is_finite() || frame.timestamp < previous {
                return Err(MotionError::InvalidTimestamp { frame: index });
            }
            previous = frame.timestamp;
        }
        Ok(Self { fps, frames })
    }

    /// Number of frames.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// Whether the sequence has no frames.
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Nominal duration based on `fps` (number of frame intervals).
    pub fn duration_seconds(&self) -> f32 {
        self.frames.len().saturating_sub(1) as f32 / self.fps
    }

    /// Crops an inclusive frame range `[start_frame, end_frame]`.
    pub fn crop_frames(&self, start_frame: usize, end_frame: usize) -> Result<Self, MotionError> {
        let frame_count = self.frames.len();
        if frame_count == 0 {
            return Err(MotionError::EmptySequence);
        }
        if start_frame > end_frame || end_frame >= frame_count {
            return Err(MotionError::InvalidCrop {
                start_frame,
                end_frame,
                frame_count,
            });
        }
        Ok(Self {
            fps: self.fps,
            frames: self.frames[start_frame..=end_frame].to_vec(),
        })
    }

    /// Crops an inclusive time range `[start_sec, end_sec]` relative to the
    /// first frame's timestamp.
    pub fn crop_seconds(&self, start_sec: f32, end_sec: f32) -> Result<Self, MotionError> {
        if self.frames.is_empty() {
            return Err(MotionError::EmptySequence);
        }
        if !start_sec.is_finite() || !end_sec.is_finite() {
            return Err(MotionError::InvalidCropSeconds {
                start_sec,
                end_sec,
                reason: "时间必须为有限数值".to_string(),
            });
        }
        if start_sec < 0.0 || end_sec < start_sec {
            return Err(MotionError::InvalidCropSeconds {
                start_sec,
                end_sec,
                reason: "需满足 0 ≤ start_sec ≤ end_sec".to_string(),
            });
        }
        let origin = self.frames[0].timestamp;
        let tolerance = 1e-4_f64.max(1.0 / f64::from(self.fps) * 1e-3);
        let start_frame = self
            .frames
            .iter()
            .position(|frame| frame.timestamp - origin + tolerance >= f64::from(start_sec))
            .ok_or_else(|| MotionError::InvalidCropSeconds {
                start_sec,
                end_sec,
                reason: "起始时间超出序列范围".to_string(),
            })?;
        let end_frame = self
            .frames
            .iter()
            .rposition(|frame| frame.timestamp - origin <= f64::from(end_sec) + tolerance)
            .ok_or_else(|| MotionError::InvalidCropSeconds {
                start_sec,
                end_sec,
                reason: "结束时间早于序列起点".to_string(),
            })?;
        if start_frame > end_frame {
            return Err(MotionError::InvalidCropSeconds {
                start_sec,
                end_sec,
                reason: "区间内没有完整帧".to_string(),
            });
        }
        self.crop_frames(start_frame, end_frame)
    }
}

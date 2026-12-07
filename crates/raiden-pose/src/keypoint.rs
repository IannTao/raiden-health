//! COCO-17 body keypoints shared by the pose estimator, camera pipeline and
//! station self-check.
//!
//! Coordinates are normalised to the source frame: `(0, 0)` is the top-left
//! corner and `(1, 1)` the bottom-right corner. `confidence` is the model's
//! per-keypoint score (for RTMPose this is the SimCC response, not a
//! probability).

use serde::{Deserialize, Serialize};

/// The 17 COCO body keypoints, in the canonical COCO order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeypointKind {
    Nose,
    LeftEye,
    RightEye,
    LeftEar,
    RightEar,
    LeftShoulder,
    RightShoulder,
    LeftElbow,
    RightElbow,
    LeftWrist,
    RightWrist,
    LeftHip,
    RightHip,
    LeftKnee,
    RightKnee,
    LeftAnkle,
    RightAnkle,
}

impl KeypointKind {
    /// Canonical COCO order.
    pub const ALL: [Self; 17] = [
        Self::Nose,
        Self::LeftEye,
        Self::RightEye,
        Self::LeftEar,
        Self::RightEar,
        Self::LeftShoulder,
        Self::RightShoulder,
        Self::LeftElbow,
        Self::RightElbow,
        Self::LeftWrist,
        Self::RightWrist,
        Self::LeftHip,
        Self::RightHip,
        Self::LeftKnee,
        Self::RightKnee,
        Self::LeftAnkle,
        Self::RightAnkle,
    ];

    /// Index in the canonical COCO array.
    pub const fn coco_index(self) -> usize {
        self as usize
    }

    /// Keypoints the station self-check needs for a full-body view.
    pub const REQUIRED: [Self; 8] = [
        Self::LeftShoulder,
        Self::RightShoulder,
        Self::LeftHip,
        Self::RightHip,
        Self::LeftKnee,
        Self::RightKnee,
        Self::LeftAnkle,
        Self::RightAnkle,
    ];

    /// Short Chinese label used by the self-check UI.
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Nose => "鼻",
            Self::LeftEye => "左眼",
            Self::RightEye => "右眼",
            Self::LeftEar => "左耳",
            Self::RightEar => "右耳",
            Self::LeftShoulder => "左肩",
            Self::RightShoulder => "右肩",
            Self::LeftElbow => "左肘",
            Self::RightElbow => "右肘",
            Self::LeftWrist => "左腕",
            Self::RightWrist => "右腕",
            Self::LeftHip => "左髋",
            Self::RightHip => "右髋",
            Self::LeftKnee => "左膝",
            Self::RightKnee => "右膝",
            Self::LeftAnkle => "左踝",
            Self::RightAnkle => "右踝",
        }
    }

    /// Whether this keypoint belongs to the left side of the body.
    pub const fn is_left(self) -> bool {
        matches!(
            self,
            Self::LeftEye
                | Self::LeftEar
                | Self::LeftShoulder
                | Self::LeftElbow
                | Self::LeftWrist
                | Self::LeftHip
                | Self::LeftKnee
                | Self::LeftAnkle
        )
    }
}

/// One body keypoint in normalised frame coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Keypoint {
    pub x: f32,
    pub y: f32,
    pub confidence: f32,
}

impl Keypoint {
    pub const fn new(x: f32, y: f32, confidence: f32) -> Self {
        Self { x, y, confidence }
    }

    /// A keypoint that is unavailable. `x`/`y` are outside the frame and the
    /// score is zero, so every visibility check rejects it.
    pub const fn missing() -> Self {
        Self {
            x: -1.0,
            y: -1.0,
            confidence: 0.0,
        }
    }

    pub fn distance(self, other: Self) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }

    pub fn midpoint(self, other: Self) -> Self {
        Self {
            x: (self.x + other.x) * 0.5,
            y: (self.y + other.y) * 0.5,
            confidence: self.confidence.min(other.confidence),
        }
    }
}

/// A full COCO-17 pose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pose {
    keypoints: [Keypoint; 17],
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            keypoints: [Keypoint::missing(); 17],
        }
    }
}

impl Pose {
    pub fn new(keypoints: [Keypoint; 17]) -> Self {
        Self { keypoints }
    }

    /// Builds a pose from a slice in canonical COCO order. Short or oversized
    /// slices are padded with missing keypoints so malformed model output can
    /// never panic the pipeline.
    pub fn from_coco_slice(keypoints: &[Keypoint]) -> Self {
        let mut pose = Self::default();
        for (slot, keypoint) in pose.keypoints.iter_mut().zip(keypoints) {
            *slot = *keypoint;
        }
        pose
    }

    pub fn get(&self, kind: KeypointKind) -> Keypoint {
        self.keypoints[kind.coco_index()]
    }

    pub fn set(&mut self, kind: KeypointKind, keypoint: Keypoint) {
        self.keypoints[kind.coco_index()] = keypoint;
    }

    pub fn keypoints(&self) -> &[Keypoint; 17] {
        &self.keypoints
    }

    /// Whether every required full-body keypoint is at least `threshold`
    /// confident. The caller still needs to check framing and orientation.
    pub fn visible_required(&self, threshold: f32) -> bool {
        KeypointKind::REQUIRED
            .iter()
            .all(|kind| self.get(*kind).confidence >= threshold)
    }

    /// Horizontal distance between the shoulders.
    pub fn shoulder_width(&self) -> f32 {
        self.get(KeypointKind::LeftShoulder)
            .distance(self.get(KeypointKind::RightShoulder))
    }

    /// Distance between the shoulder midpoint and the ankle midpoint. This is
    /// the torso-plus-legs reference used by the yaw heuristic.
    pub fn standing_height(&self) -> f32 {
        let shoulders = self
            .get(KeypointKind::LeftShoulder)
            .midpoint(self.get(KeypointKind::RightShoulder));
        let ankles = self
            .get(KeypointKind::LeftAnkle)
            .midpoint(self.get(KeypointKind::RightAnkle));
        shoulders.distance(ankles)
    }
}

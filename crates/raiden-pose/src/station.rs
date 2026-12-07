//! Device-free station self-check.
//!
//! The user must stand front-on or at a 30–45° front-oblique angle with their
//! shoulders, hips, knees and ankles visible. A keypoint set is "stable" only
//! while every required keypoint stays visible; the timer starts on the first
//! valid frame and unlocks at exactly [`StationConfig::hold`]. Any missing,
//! low-confidence, out-of-frame or badly oriented frame resets the timer and
//! keeps "开始跟练" locked.

use std::time::Duration;

use crate::keypoint::{Keypoint, KeypointKind, Pose};

/// Tunables for the self-check. All thresholds are deliberately public so
/// tests and the UI can explain the same numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StationConfig {
    /// Minimum SimCC confidence for a keypoint to count as visible.
    pub visibility_threshold: f32,
    /// How long every required keypoint must stay visible.
    pub hold: Duration,
    /// Accept front-on through 45° front-oblique; reject side-on views.
    pub max_yaw_degrees: f32,
    /// Required shoulder-to-ankle vertical span, as a fraction of frame height.
    pub min_body_height: f32,
    /// Required distance from the frame edge, as a fraction of frame size.
    pub frame_margin: f32,
    /// Frontal shoulder width divided by standing height. The bundled RTMPose
    /// input and typical adult proportions put this near 0.30; a narrower
    /// silhouette means the torso is rotated away from the camera.
    pub frontal_shoulder_ratio: f32,
    /// Tolerance for shoulder/hip/knee/ankle vertical ordering.
    pub ordering_tolerance: f32,
}

impl Default for StationConfig {
    fn default() -> Self {
        Self {
            visibility_threshold: 0.30,
            hold: Duration::from_millis(1_500),
            max_yaw_degrees: 45.0,
            min_body_height: 0.45,
            frame_margin: 0.02,
            frontal_shoulder_ratio: 0.30,
            ordering_tolerance: 0.05,
        }
    }
}

/// Why the current frame cannot count towards the hold timer.
#[derive(Debug, Clone, PartialEq)]
pub enum StationIssue {
    /// No pose was produced at all.
    NoPerson,
    /// Required keypoints are missing or below the visibility threshold.
    MissingKeypoints(Vec<KeypointKind>),
    /// All required keypoints are visible but one is too close to the edge.
    OutOfFrame,
    /// The full body is visible but too far away to analyse reliably.
    TooFar,
    /// The body is not in a standing, head-up arrangement.
    NotStanding,
    /// The user is turned too far to the side.
    SideOn { yaw_degrees: f32 },
}

impl StationIssue {
    /// Primary Chinese status line.
    pub fn message_zh(&self) -> String {
        match self {
            Self::NoPerson => "未检测到完整人体".to_string(),
            Self::MissingKeypoints(kinds) => {
                let names = kinds
                    .iter()
                    .map(|kind| kind.label_zh())
                    .collect::<Vec<_>>()
                    .join("、");
                format!("以下部位未稳定可见：{names}")
            }
            Self::OutOfFrame => "身体有部位超出画面，请后退半步或调整摄像头".to_string(),
            Self::TooFar => "请靠近摄像头，让全身占据画面大部分".to_string(),
            Self::NotStanding => "请保持自然站立，肩膀、髋、膝、踝从上到下依次入镜".to_string(),
            Self::SideOn { yaw_degrees } => {
                format!("当前侧身约 {yaw_degrees:.0}°，请转向正面或前斜 30°–45°")
            }
        }
    }

    /// Secondary, actionable Chinese hint.
    pub fn hint_zh(&self) -> &'static str {
        match self {
            Self::NoPerson => "请站到镜头前 2–3 米处，确保光线充足，不要背光。",
            Self::MissingKeypoints(_) => {
                "请让肩膀、髋部、膝盖和脚踝全部进入画面；不要穿与背景颜色相近的宽松衣物。"
            }
            Self::OutOfFrame => "镜头稍微向上或向后退，让头顶和脚踝都留出一点空隙。",
            Self::TooFar => "向前走一步，直到画面里只剩你和少量背景。",
            Self::NotStanding => "坐姿、弯腰或只露出上半身都不会解锁；请自然站直。",
            Self::SideOn { .. } => "正面站立，或把身体向一侧转 30°–45°；完全侧身不会被接受。",
        }
    }
}

/// Snapshot of the self-check after one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct StationSnapshot {
    pub state: StationState,
    pub progress: f32,
    pub yaw_degrees: Option<f32>,
    pub visible_required: u8,
}

impl StationSnapshot {
    pub fn is_ready(&self) -> bool {
        matches!(self.state, StationState::Ready { .. })
    }

    pub fn remaining(&self, config: &StationConfig) -> Duration {
        match &self.state {
            StationState::Holding { elapsed } => config.hold.saturating_sub(*elapsed),
            StationState::Ready { .. } => Duration::ZERO,
            StationState::Waiting(_) => config.hold,
        }
    }
}

/// Unlocked or waiting.
#[derive(Debug, Clone, PartialEq)]
pub enum StationState {
    Waiting(StationIssue),
    Holding { elapsed: Duration },
    Ready { yaw_degrees: f32 },
}

/// Stateful self-check timer.
#[derive(Debug, Clone)]
pub struct StationCheck {
    config: StationConfig,
    hold_started_at: Option<Duration>,
    last_timestamp: Option<Duration>,
    state: StationState,
    yaw_degrees: Option<f32>,
    visible_required: u8,
}

impl Default for StationCheck {
    fn default() -> Self {
        Self::new(StationConfig::default())
    }
}

impl StationCheck {
    pub fn new(config: StationConfig) -> Self {
        Self {
            config,
            hold_started_at: None,
            last_timestamp: None,
            state: StationState::Waiting(StationIssue::NoPerson),
            yaw_degrees: None,
            visible_required: 0,
        }
    }

    pub fn config(&self) -> &StationConfig {
        &self.config
    }

    /// Forgets the timer, for example when re-entering the screen.
    pub fn reset(&mut self) {
        self.hold_started_at = None;
        self.last_timestamp = None;
        self.state = StationState::Waiting(StationIssue::NoPerson);
        self.yaw_degrees = None;
        self.visible_required = 0;
    }

    pub fn state(&self) -> &StationState {
        &self.state
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.state, StationState::Ready { .. })
    }

    /// Feeds one timestamped pose. `timestamp` must be the frame/capture time,
    /// not wall-clock time at the call site, so recorded video replays behave
    /// exactly like a live camera.
    pub fn update(&mut self, timestamp: Duration, pose: Option<&Pose>) -> StationSnapshot {
        // A replayed file or a clock adjustment must never produce a negative
        // hold duration. Restart the timer in that case.
        if let Some(previous) = self.last_timestamp
            && timestamp < previous
        {
            self.hold_started_at = None;
        }
        self.last_timestamp = Some(timestamp);

        let Some(pose) = pose else {
            self.visible_required = 0;
            self.reset_hold(StationIssue::NoPerson);
            return self.snapshot();
        };

        self.visible_required = KeypointKind::REQUIRED
            .iter()
            .filter(|kind| pose.get(**kind).confidence >= self.config.visibility_threshold)
            .count() as u8;

        if let Err(issue) = self.evaluate(pose) {
            self.reset_hold(issue);
            return self.snapshot();
        }

        let yaw = estimate_yaw_degrees(pose, self.config.frontal_shoulder_ratio)
            .unwrap_or(0.0)
            .clamp(0.0, 90.0);
        self.yaw_degrees = Some(yaw);

        let elapsed = match self.hold_started_at {
            Some(start) => timestamp.saturating_sub(start),
            None => {
                self.hold_started_at = Some(timestamp);
                Duration::ZERO
            }
        };

        if elapsed >= self.config.hold {
            self.state = StationState::Ready { yaw_degrees: yaw };
        } else {
            self.state = StationState::Holding { elapsed };
        }
        self.snapshot()
    }

    fn reset_hold(&mut self, issue: StationIssue) {
        self.hold_started_at = None;
        self.yaw_degrees = None;
        self.state = StationState::Waiting(issue);
    }

    fn snapshot(&self) -> StationSnapshot {
        let progress = match &self.state {
            StationState::Waiting(_) => 0.0,
            StationState::Holding { elapsed } => {
                (elapsed.as_secs_f32() / self.config.hold.as_secs_f32()).clamp(0.0, 1.0)
            }
            StationState::Ready { .. } => 1.0,
        };
        StationSnapshot {
            state: self.state.clone(),
            progress,
            yaw_degrees: self.yaw_degrees,
            visible_required: self.visible_required,
        }
    }

    fn evaluate(&self, pose: &Pose) -> Result<(), StationIssue> {
        let missing: Vec<KeypointKind> = KeypointKind::REQUIRED
            .iter()
            .copied()
            .filter(|kind| pose.get(*kind).confidence < self.config.visibility_threshold)
            .collect();
        if !missing.is_empty() {
            return Err(StationIssue::MissingKeypoints(missing));
        }

        let margin = self.config.frame_margin;
        let inside = |keypoint: Keypoint| {
            keypoint.x >= margin
                && keypoint.x <= 1.0 - margin
                && keypoint.y >= margin
                && keypoint.y <= 1.0 - margin
        };
        if KeypointKind::REQUIRED
            .iter()
            .any(|kind| !inside(pose.get(*kind)))
        {
            return Err(StationIssue::OutOfFrame);
        }

        let shoulders = pose
            .get(KeypointKind::LeftShoulder)
            .midpoint(pose.get(KeypointKind::RightShoulder));
        let hips = pose
            .get(KeypointKind::LeftHip)
            .midpoint(pose.get(KeypointKind::RightHip));
        let knees = pose
            .get(KeypointKind::LeftKnee)
            .midpoint(pose.get(KeypointKind::RightKnee));
        let ankles = pose
            .get(KeypointKind::LeftAnkle)
            .midpoint(pose.get(KeypointKind::RightAnkle));

        let tolerance = self.config.ordering_tolerance;
        let ordered = shoulders.y + tolerance <= hips.y
            && hips.y + tolerance <= knees.y
            && knees.y + tolerance <= ankles.y;
        if !ordered {
            return Err(StationIssue::NotStanding);
        }

        let body_height = ankles.y - shoulders.y;
        if body_height < self.config.min_body_height {
            return Err(StationIssue::TooFar);
        }

        if let Some(yaw) = estimate_yaw_degrees(pose, self.config.frontal_shoulder_ratio)
            && yaw > self.config.max_yaw_degrees
        {
            return Err(StationIssue::SideOn { yaw_degrees: yaw });
        }

        Ok(())
    }
}

/// Estimates torso yaw away from the camera from shoulder foreshortening.
///
/// A front-facing adult's shoulder width divided by shoulder-to-ankle height is
/// about [`StationConfig::frontal_shoulder_ratio`]. When the torso rotates by
/// `θ`, the projected width shrinks by `cos θ`, so `θ = acos(ratio / frontal)`.
/// This is intentionally a coarse, explainable heuristic rather than a calibrated
/// 3-D pose estimate; it only needs to reject side-on views and accept front or
/// front-oblique ones.
pub fn estimate_yaw_degrees(pose: &Pose, frontal_shoulder_ratio: f32) -> Option<f32> {
    if frontal_shoulder_ratio <= 0.0 {
        return None;
    }
    let height = pose.standing_height();
    if height <= f32::EPSILON {
        return None;
    }
    let ratio = pose.shoulder_width() / height;
    let cosine = (ratio / frontal_shoulder_ratio).clamp(-1.0, 1.0);
    Some(cosine.acos().to_degrees())
}

/// Convenience for tests and recorded fixtures: a symmetric, fully visible
/// standing pose. `yaw_degrees` compresses the shoulder span to simulate a
/// rotated torso.
pub fn synthetic_pose(yaw_degrees: f32) -> Pose {
    let yaw = yaw_degrees.to_radians();
    // Shoulder-to-ankle span is 0.70 in this fixture, so a 0.21 shoulder span
    // gives the 0.30 frontal ratio the heuristic expects.
    let half_shoulder = 0.105 * yaw.cos();
    let mut keypoints = [Keypoint::missing(); 17];
    let set = |keypoints: &mut [Keypoint; 17], kind: KeypointKind, x: f32, y: f32| {
        keypoints[kind.coco_index()] = Keypoint::new(x, y, 0.9);
    };
    set(&mut keypoints, KeypointKind::Nose, 0.5, 0.12);
    set(&mut keypoints, KeypointKind::LeftEye, 0.48, 0.11);
    set(&mut keypoints, KeypointKind::RightEye, 0.52, 0.11);
    set(
        &mut keypoints,
        KeypointKind::LeftShoulder,
        0.5 - half_shoulder,
        0.22,
    );
    set(
        &mut keypoints,
        KeypointKind::RightShoulder,
        0.5 + half_shoulder,
        0.22,
    );
    set(&mut keypoints, KeypointKind::LeftElbow, 0.38, 0.38);
    set(&mut keypoints, KeypointKind::RightElbow, 0.62, 0.38);
    set(&mut keypoints, KeypointKind::LeftWrist, 0.40, 0.48);
    set(&mut keypoints, KeypointKind::RightWrist, 0.60, 0.48);
    set(&mut keypoints, KeypointKind::LeftHip, 0.43, 0.50);
    set(&mut keypoints, KeypointKind::RightHip, 0.57, 0.50);
    set(&mut keypoints, KeypointKind::LeftKnee, 0.42, 0.72);
    set(&mut keypoints, KeypointKind::RightKnee, 0.58, 0.72);
    set(&mut keypoints, KeypointKind::LeftAnkle, 0.41, 0.92);
    set(&mut keypoints, KeypointKind::RightAnkle, 0.59, 0.92);
    Pose::new(keypoints)
}

/// Returns the required keypoints that are not visible in `pose`.
pub fn missing_required(pose: &Pose, threshold: f32) -> Vec<KeypointKind> {
    KeypointKind::REQUIRED
        .iter()
        .copied()
        .filter(|kind| pose.get(*kind).confidence < threshold)
        .collect()
}

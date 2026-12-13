//! Deterministic dumbbell biceps-curl rep counting and set summaries.
//!
//! This is the biceps-curl sibling of [`raiden_squat::SquatAnalyzer`] and
//! shares its contract: the only inputs are a frame timestamp and an optional
//! COCO-17 [`Pose`]. No system clock, random source or render frame rate is
//! read, so replaying the same keypoint sequence always produces the same
//! events.
//!
//! One counted rep is one complete curl: from the arms-extended start, through
//! a contracted top position, and back to the start. The leading arm is the
//! more flexed one, so alternating single-dumbbell curls and two-arm curls
//! both count exactly one rep per complete cycle.
//!
//! The three headline metrics are defined by [`raiden_exercise::BICEPS_CURL_SPEC`]:
//!
//! 1. 幅度完整度 (higher is better) — share of counted reps that reached the
//!    full top contraction;
//! 2. 上臂前移漂移 (lower is better) — share of counted reps whose elbow moved
//!    away from its resting (torso-side) horizontal position during the curl;
//! 3. 上-下节奏 (lower is better) — share of counted reps that were completed
//!    too quickly.
//!
//! Upper-arm forward drift is measured as the elbow's horizontal excursion
//! away from its bottom-position baseline, normalised by shoulder width. In
//! the V1 front / front-oblique camera this is the observable projection of
//! the upper arm leaving the torso; side-view depth is explicitly out of scope
//! (ADR-0009) and the detail page declares that the app does not assess torso
//! swing.

use std::time::Duration;

use raiden_pose::keypoint::{Keypoint, KeypointKind, Pose};

use crate::{
    AttemptRecord, ExerciseAnalyzer, ExerciseEvent, ExerciseId, MetricValue, RepRecord,
    SetEndReason, SetSummary,
};

/// Smallest allowed target rep count for the curl (product range 8–15).
pub const MIN_TARGET_REPS: u8 = 8;
/// Largest allowed target rep count for the curl (product range 8–15).
pub const MAX_TARGET_REPS: u8 = 15;
/// Default target rep count.
pub const DEFAULT_TARGET_REPS: u8 = 10;

/// Keypoints the curl analyzer must see: both shoulders, elbows and wrists.
/// The legs are not needed for counting, so a close-up upper-body view still
/// counts while the station self-check keeps its own full-body rule.
const CURL_KEYPOINTS: [KeypointKind; 6] = [
    KeypointKind::LeftShoulder,
    KeypointKind::RightShoulder,
    KeypointKind::LeftElbow,
    KeypointKind::RightElbow,
    KeypointKind::LeftWrist,
    KeypointKind::RightWrist,
];

/// All thresholds used by the curl analyzer, in one reviewable place.
///
/// Angles are in degrees at the elbow: `180` is a straight arm, `0` is fully
/// contracted. Distances are fractions of the current shoulder width, so they
/// do not depend on camera resolution or how far the user stands away.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BicepsCurlConfig {
    /// Minimum SimCC confidence for a required keypoint to count as visible.
    pub visibility_threshold: f32,
    /// Required-keypoint loss longer than this pauses counting and emits one
    /// station guidance event.
    pub loss_timeout: Duration,
    /// At or above this elbow angle the arm counts as extended (bottom).
    pub bottom_angle: f32,
    /// A cycle must reach at or below this angle to count as an effective rep.
    pub top_angle: f32,
    /// Any dip at or below this angle starts an attempt (even if it never
    /// reaches [`Self::top_angle`]), which is what lets a shallow curl still
    /// produce one gentle cue.
    pub attempt_angle: f32,
    /// A counted rep at or below this angle is reported as fully complete.
    pub full_angle: f32,
    /// A counted rep must last at least this long from the last extended
    /// frame to the next one.
    pub min_rep_duration: Duration,
    /// A counted rep shorter than this is reported as too fast.
    pub fast_rep: Duration,
    /// Elbow excursion beyond the bottom baseline, in shoulder widths, that
    /// counts as an upper-arm forward drift.
    pub drift_threshold: f32,
    /// Target reps in one set, clamped to [`MIN_TARGET_REPS`]..[`MAX_TARGET_REPS`].
    pub target_reps: u8,
}

impl Default for BicepsCurlConfig {
    fn default() -> Self {
        Self {
            visibility_threshold: 0.30,
            loss_timeout: Duration::from_millis(2_000),
            bottom_angle: 150.0,
            top_angle: 80.0,
            attempt_angle: 130.0,
            full_angle: 50.0,
            min_rep_duration: Duration::from_millis(400),
            fast_rep: Duration::from_millis(1_800),
            drift_threshold: 0.22,
            target_reps: DEFAULT_TARGET_REPS,
        }
    }
}

impl BicepsCurlConfig {
    /// Sets the target and clamps it to the product range 8..=15.
    pub fn with_target_reps(mut self, target: u8) -> Self {
        self.target_reps = target.clamp(MIN_TARGET_REPS, MAX_TARGET_REPS);
        self
    }

    fn sanitized(self) -> Self {
        let mut config = self;
        config.target_reps = config.target_reps.clamp(MIN_TARGET_REPS, MAX_TARGET_REPS);
        config.bottom_angle = config.bottom_angle.clamp(120.0, 179.0);
        config.top_angle = config.top_angle.clamp(10.0, config.attempt_angle);
        config.attempt_angle = config
            .attempt_angle
            .clamp(config.top_angle, config.bottom_angle);
        config.full_angle = config.full_angle.clamp(0.0, config.top_angle);
        config.fast_rep = config.fast_rep.max(config.min_rep_duration);
        config.drift_threshold = config.drift_threshold.max(0.01);
        config
    }
}

/// Which arm is currently the more flexed one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arm {
    Left,
    Right,
}

impl Arm {
    fn angle(self, left: f32, right: f32) -> f32 {
        match self {
            Self::Left => left,
            Self::Right => right,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct CurlCycle {
    /// Timestamp of the last fully extended frame before the curl started.
    bottom_at: Duration,
    /// Elbow angle at that frame.
    bottom_angle: f32,
    /// Smallest elbow angle reached so far.
    min_angle: f32,
    /// Timestamp of the smallest angle.
    top_at: Duration,
    /// Whether the cycle reached [`BicepsCurlConfig::top_angle`].
    top_reached: bool,
    /// Largest elbow excursion beyond the bottom baseline during the cycle.
    drift_peak: f32,
}

/// One counted rep, curl-specific detail.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CurlRep {
    index: u8,
    bottom_angle: f32,
    top_angle: f32,
    drift_peak: f32,
    /// Time from the last extended frame to the top.
    raising: Duration,
    /// Time from the top back to the extended position.
    lowering: Duration,
}

/// Deterministic biceps-curl rep counter and set summariser.
#[derive(Debug, Clone)]
pub struct BicepsCurlAnalyzer {
    config: BicepsCurlConfig,
    curling: bool,
    bottom_at: Option<Duration>,
    bottom_angle: f32,
    bottom_offsets: [f32; 2],
    cycle: Option<CurlCycle>,
    last_timestamp: Option<Duration>,
    lost_since: Option<Duration>,
    paused: bool,
    last_angles: [f32; 2],
    reps: Vec<CurlRep>,
    attempts: u32,
    ended: Option<SetSummary>,
}

impl Default for BicepsCurlAnalyzer {
    fn default() -> Self {
        Self::new(BicepsCurlConfig::default())
    }
}

impl BicepsCurlAnalyzer {
    /// Creates an analyzer with `config`, sanitised and target-clamped.
    pub fn new(config: BicepsCurlConfig) -> Self {
        let config = config.sanitized();
        Self {
            bottom_angle: config.bottom_angle,
            config,
            curling: false,
            bottom_at: None,
            bottom_offsets: [0.0; 2],
            cycle: None,
            last_timestamp: None,
            lost_since: None,
            paused: false,
            last_angles: [180.0; 2],
            reps: Vec::new(),
            attempts: 0,
            ended: None,
        }
    }

    /// Active configuration.
    pub fn config(&self) -> &BicepsCurlConfig {
        &self.config
    }

    /// Headline metric ratios from the counted reps so far.
    pub fn metric_values(&self) -> [f32; 3] {
        let reps = self.reps.len() as u8;
        let count = |predicate: &dyn Fn(&CurlRep) -> bool| {
            if reps == 0 {
                0.0
            } else {
                f32::from(
                    self.reps
                        .iter()
                        .filter(|rep| predicate(rep))
                        .count()
                        .min(usize::from(u8::MAX)) as u8,
                ) / f32::from(reps)
            }
        };
        [
            count(&|rep| rep.top_angle <= self.config.full_angle),
            count(&|rep| rep.drift_peak > self.config.drift_threshold),
            count(&|rep| rep.raising + rep.lowering < self.config.fast_rep),
        ]
    }

    /// Feeds one timestamped frame; same contract as [`ExerciseAnalyzer`].
    pub fn update(&mut self, timestamp: Duration, pose: Option<&Pose>) -> Vec<ExerciseEvent> {
        let mut events = Vec::new();
        if self.ended.is_some() {
            return events;
        }
        if let Some(previous) = self.last_timestamp
            && timestamp < previous
        {
            self.reset_state();
        }
        self.last_timestamp = Some(timestamp);

        let Some(pose) = pose else {
            self.handle_missing(timestamp, &mut events);
            return events;
        };
        if !self.body_visible(pose) {
            self.handle_missing(timestamp, &mut events);
            return events;
        }

        if self.paused {
            self.paused = false;
            self.lost_since = None;
            self.curling = false;
            self.cycle = None;
            self.bottom_at = Some(timestamp);
            self.bottom_angle = self.config.bottom_angle;
            events.push(ExerciseEvent::Resumed);
            return events;
        }
        self.lost_since = None;

        let (left_angle, right_angle) = match (
            self.arm_angle(pose, Arm::Left),
            self.arm_angle(pose, Arm::Right),
        ) {
            (Some(left), Some(right)) => (left, right),
            _ => {
                self.handle_missing(timestamp, &mut events);
                return events;
            }
        };
        self.last_angles = [left_angle, right_angle];
        let leading = if left_angle <= right_angle {
            Arm::Left
        } else {
            Arm::Right
        };
        let min_angle = leading.angle(left_angle, right_angle);
        let offsets = self.elbow_offsets(pose);

        if !self.curling {
            if min_angle >= self.config.bottom_angle {
                self.bottom_at = Some(timestamp);
                self.bottom_angle = min_angle;
                self.bottom_offsets = offsets;
                return events;
            }
            if min_angle > self.config.attempt_angle {
                return events;
            }
            let bottom_at = self.bottom_at.unwrap_or(timestamp);
            self.cycle = Some(CurlCycle {
                bottom_at,
                bottom_angle: self.bottom_angle,
                min_angle,
                top_at: timestamp,
                top_reached: min_angle <= self.config.top_angle,
                drift_peak: self.drift_peak(offsets),
            });
            self.curling = true;
            return events;
        }

        let drift = self.drift_peak(offsets);
        let Some(cycle) = self.cycle.as_mut() else {
            self.curling = false;
            return events;
        };
        if min_angle < cycle.min_angle {
            cycle.min_angle = min_angle;
            cycle.top_at = timestamp;
        }
        if min_angle <= self.config.top_angle {
            cycle.top_reached = true;
        }
        cycle.drift_peak = cycle.drift_peak.max(drift);

        if min_angle < self.config.bottom_angle {
            return events;
        }

        let cycle = self.cycle.take().expect("cycle was just checked");
        self.curling = false;
        let duration = timestamp.saturating_sub(cycle.bottom_at);
        let counted = cycle.top_reached && duration >= self.config.min_rep_duration;
        let amplitude_issue = !counted || cycle.min_angle > self.config.full_angle;
        let drift_issue = cycle.drift_peak > self.config.drift_threshold;
        let tempo_issue = counted && duration < self.config.fast_rep;

        self.attempts = self.attempts.saturating_add(1);
        events.push(ExerciseEvent::Attempt(AttemptRecord {
            index: self.attempts,
            counted,
            issues: [amplitude_issue, drift_issue, tempo_issue],
            completed_at: timestamp,
        }));

        self.bottom_at = Some(timestamp);
        self.bottom_angle = min_angle;
        self.bottom_offsets = offsets;

        if !counted {
            return events;
        }

        let rep = CurlRep {
            index: (self.reps.len() + 1) as u8,
            bottom_angle: cycle.bottom_angle,
            top_angle: cycle.min_angle,
            drift_peak: cycle.drift_peak,
            raising: cycle.top_at.saturating_sub(cycle.bottom_at),
            lowering: timestamp.saturating_sub(cycle.top_at),
        };
        events.push(ExerciseEvent::Rep(RepRecord {
            index: rep.index,
            completed_at: timestamp,
        }));
        self.reps.push(rep);

        if self.reps.len() as u8 >= self.config.target_reps {
            let summary = self.build_summary(SetEndReason::TargetReached);
            self.ended = Some(summary.clone());
            events.push(ExerciseEvent::SetEnded(summary));
        }
        events
    }

    fn handle_missing(&mut self, timestamp: Duration, events: &mut Vec<ExerciseEvent>) {
        let lost_since = *self.lost_since.get_or_insert(timestamp);
        if !self.paused && timestamp.saturating_sub(lost_since) > self.config.loss_timeout {
            self.paused = true;
            self.curling = false;
            self.cycle = None;
            self.bottom_at = None;
            self.bottom_angle = self.config.bottom_angle;
            events.push(ExerciseEvent::Paused {
                guidance: pause_guidance().to_string(),
            });
        }
    }

    fn reset_state(&mut self) {
        self.curling = false;
        self.bottom_at = None;
        self.bottom_angle = self.config.bottom_angle;
        self.bottom_offsets = [0.0; 2];
        self.cycle = None;
        self.last_timestamp = None;
        self.lost_since = None;
        self.paused = false;
    }

    fn arm_angle(&self, pose: &Pose, arm: Arm) -> Option<f32> {
        let (shoulder, elbow, wrist) = match arm {
            Arm::Left => (
                KeypointKind::LeftShoulder,
                KeypointKind::LeftElbow,
                KeypointKind::LeftWrist,
            ),
            Arm::Right => (
                KeypointKind::RightShoulder,
                KeypointKind::RightElbow,
                KeypointKind::RightWrist,
            ),
        };
        elbow_angle(pose.get(shoulder), pose.get(elbow), pose.get(wrist))
    }

    fn elbow_offsets(&self, pose: &Pose) -> [f32; 2] {
        let width = pose
            .get(KeypointKind::LeftShoulder)
            .distance(pose.get(KeypointKind::RightShoulder))
            .max(0.02);
        [
            (pose.get(KeypointKind::LeftElbow).x - pose.get(KeypointKind::LeftShoulder).x) / width,
            (pose.get(KeypointKind::RightElbow).x - pose.get(KeypointKind::RightShoulder).x)
                / width,
        ]
    }

    fn drift_peak(&self, offsets: [f32; 2]) -> f32 {
        let left = (offsets[0] - self.bottom_offsets[0]).abs();
        let right = (offsets[1] - self.bottom_offsets[1]).abs();
        left.max(right)
    }

    fn build_summary(&self, reason: SetEndReason) -> SetSummary {
        let reps = self.reps.len() as u8;
        let metrics = self.metric_values();
        let raising: Duration = self.reps.iter().map(|rep| rep.raising).sum();
        let lowering: Duration = self.reps.iter().map(|rep| rep.lowering).sum();
        let average = |total: Duration| {
            if reps == 0 {
                0.0
            } else {
                total.as_secs_f32() / f32::from(reps)
            }
        };
        let advice = self.advice_lines(reps, metrics);
        SetSummary {
            exercise_id: ExerciseId::BicepsCurl,
            reps,
            target_reps: self.config.target_reps,
            reason,
            attempts: self.attempts,
            metrics: [
                MetricValue { value: metrics[0] },
                MetricValue { value: metrics[1] },
                MetricValue { value: metrics[2] },
            ],
            average_phase_seconds: [average(raising), average(lowering)],
            advice,
        }
    }

    fn advice_lines(&self, reps: u8, metrics: [f32; 3]) -> [String; 3] {
        let complete = (metrics[0] * f32::from(reps)).round() as u8;
        let drift = (metrics[1] * f32::from(reps)).round() as u8;
        let fast = (metrics[2] * f32::from(reps)).round() as u8;
        let average = |total: Duration| {
            if reps == 0 {
                0.0
            } else {
                total.as_secs_f32() / f32::from(reps)
            }
        };
        let raising: Duration = self.reps.iter().map(|rep| rep.raising).sum();
        let lowering: Duration = self.reps.iter().map(|rep| rep.lowering).sum();
        let amplitude = if reps == 0 {
            "本组还没有完成有效次数，下一次可以先把站姿稳定下来，再慢慢把动作做完整。".to_string()
        } else if complete == reps {
            format!("本组 {reps} 次弯举的幅度都比较完整，动作收得很到位。")
        } else if complete > 0 {
            format!(
                "本组有 {complete}/{reps} 次弯举幅度比较完整，其余几次可以在舒适范围内再收紧一点。"
            )
        } else {
            "本组弯举幅度还有一点空间，可以试着在舒适范围内把动作做完整。".to_string()
        };
        let drift_text = if reps == 0 {
            "本组还没有足够数据观察上臂位置；保持肘部贴近身体两侧即可。".to_string()
        } else if drift == 0 {
            "上臂位置整体比较稳定，继续保持肘部贴近身体两侧。".to_string()
        } else {
            format!("本组有 {drift} 次上臂有向前移动的倾向，可以留意让肘部贴近身体两侧。")
        };
        let tempo_text = if reps == 0 {
            "本组还没有足够数据观察节奏；下放时可以试着放慢一点。".to_string()
        } else if fast == 0 {
            format!(
                "弯举约 {:.1} 秒、下放约 {:.1} 秒，节奏比较平稳。",
                average(raising),
                average(lowering)
            )
        } else {
            format!(
                "本组有 {fast} 次节奏偏快（弯举约 {:.1} 秒、下放约 {:.1} 秒），可以试着把下放放慢一点。",
                average(raising),
                average(lowering)
            )
        };
        [amplitude, drift_text, tempo_text]
    }
}

impl ExerciseAnalyzer for BicepsCurlAnalyzer {
    fn spec(&self) -> &'static crate::ExerciseSpec {
        &crate::BICEPS_CURL_SPEC
    }

    fn push_frame(&mut self, timestamp: Duration, pose: Option<&Pose>) -> Vec<ExerciseEvent> {
        self.update(timestamp, pose)
    }

    fn finish_set(&mut self) -> SetSummary {
        if let Some(summary) = &self.ended {
            return summary.clone();
        }
        let summary = self.build_summary(SetEndReason::Manual);
        self.ended = Some(summary.clone());
        self.curling = false;
        self.cycle = None;
        summary
    }

    fn interrupt(&mut self) {
        if self.ended.is_some() {
            return;
        }
        self.reset_state();
    }

    fn reset_set(&mut self) {
        self.reps.clear();
        self.attempts = 0;
        self.ended = None;
        self.reset_state();
        self.last_angles = [180.0; 2];
    }

    fn counted_reps(&self) -> u8 {
        self.reps.len() as u8
    }

    fn attempts(&self) -> u32 {
        self.attempts
    }

    fn amplitude(&self) -> f32 {
        let min = self.last_angles[0].min(self.last_angles[1]);
        ((180.0 - min) / 150.0).clamp(0.0, 1.0)
    }

    fn visibility_threshold(&self) -> f32 {
        self.config.visibility_threshold
    }

    fn body_visible(&self, pose: &Pose) -> bool {
        CURL_KEYPOINTS
            .iter()
            .all(|kind| pose.get(*kind).confidence >= self.config.visibility_threshold)
            && self.arm_angle(pose, Arm::Left).is_some()
            && self.arm_angle(pose, Arm::Right).is_some()
    }
}

/// Angle at the elbow between the shoulder and wrist directions.
fn elbow_angle(shoulder: Keypoint, elbow: Keypoint, wrist: Keypoint) -> Option<f32> {
    let ux = shoulder.x - elbow.x;
    let uy = shoulder.y - elbow.y;
    let vx = wrist.x - elbow.x;
    let vy = wrist.y - elbow.y;
    let nu = (ux * ux + uy * uy).sqrt();
    let nv = (vx * vx + vy * vy).sqrt();
    if nu < 1e-6 || nv < 1e-6 {
        return None;
    }
    let cosine = ((ux * vx + uy * vy) / (nu * nv)).clamp(-1.0, 1.0);
    Some(cosine.acos().to_degrees())
}

/// The single guidance line emitted when counting pauses.
pub fn pause_guidance() -> &'static str {
    "计数已暂停：请退后半步，让肩膀、肘部和手腕重新完整进入画面。"
}

/// Creates the biceps-curl analyzer for the shared trait. The app routes the
/// goblet squat to `raiden-squat`; every other metadata-only exercise still
/// returns `None`.
pub fn create_analyzer(target_reps: u8) -> Box<dyn ExerciseAnalyzer> {
    Box::new(BicepsCurlAnalyzer::new(
        BicepsCurlConfig::default().with_target_reps(target_reps),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(left: f32, right: f32) -> Pose {
        // One shoulder-width apart, straight down from each shoulder; the
        // wrist is placed on a circle around the elbow at the requested
        // elbow angle.
        let mut pose = Pose::default();
        let left_shoulder = Keypoint::new(0.40, 0.30, 0.9);
        let right_shoulder = Keypoint::new(0.60, 0.30, 0.9);
        pose.set(KeypointKind::LeftShoulder, left_shoulder);
        pose.set(KeypointKind::RightShoulder, right_shoulder);
        for (kinds, angle) in [
            (
                (
                    KeypointKind::LeftShoulder,
                    KeypointKind::LeftElbow,
                    KeypointKind::LeftWrist,
                    KeypointKind::LeftHip,
                ),
                left,
            ),
            (
                (
                    KeypointKind::RightShoulder,
                    KeypointKind::RightElbow,
                    KeypointKind::RightWrist,
                    KeypointKind::RightHip,
                ),
                right,
            ),
        ] {
            let (shoulder_kind, elbow_kind, wrist_kind, hip_kind) = kinds;
            let shoulder = pose.get(shoulder_kind);
            let elbow = Keypoint::new(shoulder.x, shoulder.y + 0.20, 0.9);
            let hip = Keypoint::new(shoulder.x, shoulder.y + 0.30, 0.9);
            let rad = angle.to_radians();
            // `angle` is the elbow angle: 0 folds the wrist up towards the
            // shoulder, 180 leaves the forearm straight down.
            let wrist = Keypoint::new(elbow.x + rad.sin() * 0.20, elbow.y - rad.cos() * 0.20, 0.9);
            pose.set(hip_kind, hip);
            pose.set(elbow_kind, elbow);
            pose.set(wrist_kind, wrist);
        }
        pose
    }

    /// Drives one full cycle at 15 FPS and returns the events.
    fn cycle(
        analyzer: &mut BicepsCurlAnalyzer,
        start: Duration,
        bottom: f32,
        top: f32,
        frames_per_phase: u32,
    ) -> Vec<ExerciseEvent> {
        let mut events = Vec::new();
        let mut timestamp = start;
        for index in 0..=frames_per_phase {
            let t = index as f32 / frames_per_phase as f32;
            let angle = bottom + (top - bottom) * t;
            events.extend(analyzer.push_frame(timestamp, Some(&pose(angle, angle))));
            timestamp += Duration::from_millis(67);
        }
        for index in 0..=frames_per_phase {
            let t = index as f32 / frames_per_phase as f32;
            let angle = top + (bottom - top) * t;
            events.extend(analyzer.push_frame(timestamp, Some(&pose(angle, angle))));
            timestamp += Duration::from_millis(67);
        }
        events
    }

    #[test]
    fn one_full_cycle_counts_exactly_one_rep() {
        let mut analyzer = BicepsCurlAnalyzer::default();
        let events = cycle(&mut analyzer, Duration::ZERO, 170.0, 10.0, 20);
        assert_eq!(analyzer.counted_reps(), 1);
        assert_eq!(analyzer.attempts(), 1);
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ExerciseEvent::Rep(_)))
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ExerciseEvent::Attempt(attempt) if attempt.counted))
        );
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 1);
        assert_eq!(summary.metrics[0].value, 1.0);
        assert_eq!(summary.metrics[1].value, 0.0);
    }

    #[test]
    fn a_shallow_curl_is_an_attempt_without_counting() {
        let mut analyzer = BicepsCurlAnalyzer::default();
        let events = cycle(&mut analyzer, Duration::ZERO, 170.0, 100.0, 20);
        assert_eq!(analyzer.counted_reps(), 0);
        assert_eq!(analyzer.attempts(), 1);
        assert!(events.iter().any(
            |event| matches!(event, ExerciseEvent::Attempt(attempt) if !attempt.counted && attempt.issues[0])
        ));
    }

    #[test]
    fn an_upper_arm_that_moves_forward_flags_the_drift_metric() {
        let mut analyzer = BicepsCurlAnalyzer::default();
        let mut timestamp = Duration::ZERO;
        let frames = 20;
        for index in 0..=frames {
            let t = index as f32 / frames as f32;
            let angle = 170.0 + (10.0 - 170.0) * t;
            let mut pose = pose(angle, angle);
            // Slide the leading left elbow and wrist away from the torso.
            let shift = 0.10 * t;
            pose.set(
                KeypointKind::LeftElbow,
                Keypoint {
                    x: pose.get(KeypointKind::LeftElbow).x + shift,
                    ..pose.get(KeypointKind::LeftElbow)
                },
            );
            pose.set(
                KeypointKind::LeftWrist,
                Keypoint {
                    x: pose.get(KeypointKind::LeftWrist).x + shift,
                    ..pose.get(KeypointKind::LeftWrist)
                },
            );
            analyzer.push_frame(timestamp, Some(&pose));
            timestamp += Duration::from_millis(67);
        }
        for index in 0..=frames {
            let t = index as f32 / frames as f32;
            let angle = 10.0 + (170.0 - 10.0) * t;
            analyzer.push_frame(timestamp, Some(&pose(angle, angle)));
            timestamp += Duration::from_millis(67);
        }
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 1);
        assert_eq!(summary.metrics[1].value, 1.0);
    }

    #[test]
    fn a_compressed_rep_flags_the_tempo_metric() {
        let mut analyzer = BicepsCurlAnalyzer::new(BicepsCurlConfig {
            min_rep_duration: Duration::ZERO,
            fast_rep: Duration::from_millis(250),
            ..BicepsCurlConfig::default()
        });
        cycle(&mut analyzer, Duration::ZERO, 170.0, 10.0, 1);
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 1);
        assert_eq!(summary.metrics[2].value, 1.0);
    }

    #[test]
    fn a_loss_longer_than_two_seconds_pauses_once_and_resumes() {
        let mut analyzer = BicepsCurlAnalyzer::default();
        let mut paused = 0;
        let mut resumed = 0;
        for millis in (0..=4_200).step_by(67) {
            let events = analyzer.push_frame(Duration::from_millis(millis), None);
            for event in events {
                match event {
                    ExerciseEvent::Paused { guidance } => {
                        assert!(guidance.contains("计数已暂停"));
                        paused += 1;
                    }
                    ExerciseEvent::Resumed => resumed += 1,
                    _ => {}
                }
            }
        }
        assert_eq!(paused, 1);
        assert_eq!(resumed, 0, "resume only happens on a visible frame");
        let events = analyzer.push_frame(Duration::from_millis(4_267), Some(&pose(170.0, 170.0)));
        assert!(events.contains(&ExerciseEvent::Resumed));
    }

    #[test]
    fn the_target_is_clamped_to_the_product_range_and_ends_the_set() {
        assert_eq!(
            BicepsCurlConfig::default().with_target_reps(2).target_reps,
            8
        );
        assert_eq!(
            BicepsCurlConfig::default().with_target_reps(30).target_reps,
            15
        );
        let mut analyzer = BicepsCurlAnalyzer::new(BicepsCurlConfig::default().with_target_reps(8));
        let mut timestamp = Duration::ZERO;
        for _ in 0..8 {
            cycle(&mut analyzer, timestamp, 170.0, 10.0, 4);
            timestamp += Duration::from_secs(3);
        }
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 8);
        assert_eq!(summary.reason, SetEndReason::TargetReached);
    }

    #[test]
    fn repeated_runs_produce_identical_summaries() {
        let run = || {
            let mut analyzer = BicepsCurlAnalyzer::default();
            let mut timestamp = Duration::ZERO;
            for _ in 0..2 {
                cycle(&mut analyzer, timestamp, 170.0, 10.0, 12);
                timestamp += Duration::from_secs(3);
            }
            analyzer.finish_set()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn advice_avoids_absolute_and_medical_wording() {
        let mut analyzer = BicepsCurlAnalyzer::default();
        cycle(&mut analyzer, Duration::ZERO, 170.0, 100.0, 10);
        let summary = analyzer.finish_set();
        for line in &summary.advice {
            for banned in [
                "标准",
                "错误",
                "不达标",
                "诊断",
                "治疗",
                "处方",
                "医疗",
                "打分",
            ] {
                assert!(!line.contains(banned), "{line:?} contains {banned}");
            }
        }
    }
}

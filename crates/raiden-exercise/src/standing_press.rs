//! Deterministic standing dumbbell-press rep counting and set summaries.
//!
//! This is the standing-press sibling of [`raiden_squat::SquatAnalyzer`] and
//! [`crate::biceps_curl::BicepsCurlAnalyzer`]: the only inputs are a frame
//! timestamp and an optional COCO-17 [`Pose`]. No system clock, random source
//! or render frame rate is read, so replaying the same keypoint sequence
//! always produces the same events.
//!
//! One counted rep is one complete press: from the start position with the
//! dumbbells at shoulder height, up until both wrists are clearly above the
//! shoulders, and back down to the start. The press is symmetric by design,
//! so the rep is tracked from the higher of the two wrists; a large left/right
//! height difference is recorded as a symmetry issue instead of splitting the
//! rep into two.
//!
//! The three headline metrics are defined by
//! [`raiden_exercise::STANDING_PRESS_SPEC`]:
//!
//! 1. 推举幅度 (higher is better) — share of counted reps whose wrists reached
//!    the full overhead position;
//! 2. 左右高度对称度 (higher is better) — share of counted reps whose two
//!    wrists stayed within a small height difference;
//! 3. 上-下节奏 (lower is better) — share of counted reps that were completed
//!    too quickly.
//!
//! Vertical wrist travel is measured in shoulder widths, so it does not depend
//! on camera resolution or how far away the user stands. The V1 front /
//! front-oblique camera cannot see how far the torso leans back; that is
//! explicitly out of scope (ADR-0009) and the exercise detail page declares
//! that the app does not assess torso lean-back.

use std::time::Duration;

use raiden_pose::keypoint::{Keypoint, KeypointKind, Pose};

use crate::{
    AttemptRecord, ExerciseAnalyzer, ExerciseEvent, ExerciseId, MetricValue, RepRecord,
    SetEndReason, SetSummary,
};

/// Smallest allowed target rep count for the standing press (product range
/// 8–12).
pub const MIN_TARGET_REPS: u8 = 8;
/// Largest allowed target rep count for the standing press (product range
/// 8–12).
pub const MAX_TARGET_REPS: u8 = 12;
/// Default target rep count.
pub const DEFAULT_TARGET_REPS: u8 = 10;

/// Keypoints the press analyzer must see: both shoulders, elbows and wrists.
/// The legs are not needed for counting, so a close-up upper-body view still
/// counts while the station self-check keeps its own full-body rule.
const PRESS_KEYPOINTS: [KeypointKind; 6] = [
    KeypointKind::LeftShoulder,
    KeypointKind::RightShoulder,
    KeypointKind::LeftElbow,
    KeypointKind::RightElbow,
    KeypointKind::LeftWrist,
    KeypointKind::RightWrist,
];

/// Left/right height is only judged once the wrists have climbed to this
/// fraction of the top reach. Below it the press is still starting or already
/// returning, and a few centimetres of tracking jitter would otherwise count
/// as an asymmetry that the user never made.
const SYMMETRY_GATE: f32 = 0.8;

/// All thresholds used by the standing-press analyzer, in one reviewable
/// place.
///
/// Heights are wrist travel above the shoulder line in shoulder widths:
/// `0.0` is shoulder height, `1.0` is one shoulder width overhead. Distances
/// are fractions of the current shoulder width, so they do not depend on
/// camera resolution or how far the user stands away.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandingPressConfig {
    /// Minimum SimCC confidence for a required keypoint to count as visible.
    pub visibility_threshold: f32,
    /// Required-keypoint loss longer than this pauses counting and emits one
    /// station guidance event.
    pub loss_timeout: Duration,
    /// At or below this reach the wrists count as back at the start position.
    pub bottom_reach: f32,
    /// A cycle must reach at least this reach to count as an effective rep.
    pub top_reach: f32,
    /// Any rise above this reach starts an attempt (even if it never reaches
    /// [`Self::top_reach`]), which is what lets a shallow press still produce
    /// one gentle cue.
    pub attempt_reach: f32,
    /// A counted rep at or above this reach is reported as fully complete.
    pub full_reach: f32,
    /// A counted rep must last at least this long from the last start frame
    /// to the next one.
    pub min_rep_duration: Duration,
    /// A counted rep shorter than this is reported as too fast.
    pub fast_rep: Duration,
    /// Largest left/right wrist height difference, in shoulder widths, that
    /// still counts as symmetric.
    pub symmetry_threshold: f32,
    /// Target reps in one set, clamped to [`MIN_TARGET_REPS`]..[`MAX_TARGET_REPS`].
    pub target_reps: u8,
}

impl Default for StandingPressConfig {
    fn default() -> Self {
        Self {
            visibility_threshold: 0.30,
            loss_timeout: Duration::from_millis(2_000),
            bottom_reach: 0.35,
            top_reach: 1.00,
            attempt_reach: 0.55,
            full_reach: 1.30,
            min_rep_duration: Duration::from_millis(400),
            fast_rep: Duration::from_millis(1_600),
            symmetry_threshold: 0.20,
            target_reps: DEFAULT_TARGET_REPS,
        }
    }
}

impl StandingPressConfig {
    /// Sets the target and clamps it to the product range 8..=12.
    pub fn with_target_reps(mut self, target: u8) -> Self {
        self.target_reps = target.clamp(MIN_TARGET_REPS, MAX_TARGET_REPS);
        self
    }

    fn sanitized(self) -> Self {
        let mut config = self;
        config.target_reps = config.target_reps.clamp(MIN_TARGET_REPS, MAX_TARGET_REPS);
        config.bottom_reach = config.bottom_reach.max(0.0);
        config.attempt_reach = config.attempt_reach.max(config.bottom_reach);
        config.top_reach = config.top_reach.max(config.attempt_reach);
        config.full_reach = config.full_reach.max(config.top_reach);
        config.fast_rep = config.fast_rep.max(config.min_rep_duration);
        config.symmetry_threshold = config.symmetry_threshold.max(0.01);
        config
    }
}

/// The four keypoints of one arm, all in one place.
#[derive(Debug, Clone, Copy)]
struct ArmKeypoints {
    shoulder: Keypoint,
    elbow: Keypoint,
    wrist: Keypoint,
}

#[derive(Debug, Clone, Copy)]
struct PressCycle {
    /// Timestamp of the last start-position frame before the press began.
    bottom_at: Duration,
    /// Timestamp of the highest wrist position reached so far.
    top_at: Duration,
    /// Largest reach reached so far.
    max_reach: f32,
    /// Whether the cycle reached [`StandingPressConfig::top_reach`].
    top_reached: bool,
    /// Largest left/right wrist height difference during the cycle.
    asymmetry_peak: f32,
}

/// One counted rep, press-specific detail.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PressRep {
    index: u8,
    max_reach: f32,
    asymmetry_peak: f32,
    /// Time from the start position up to the highest wrist position.
    raising: Duration,
    /// Time from the highest point back to the start position.
    lowering: Duration,
}

/// Deterministic standing-press rep counter and set summariser.
#[derive(Debug, Clone)]
pub struct StandingPressAnalyzer {
    config: StandingPressConfig,
    pressing: bool,
    bottom_at: Option<Duration>,
    cycle: Option<PressCycle>,
    last_timestamp: Option<Duration>,
    lost_since: Option<Duration>,
    paused: bool,
    last_reach: f32,
    reps: Vec<PressRep>,
    attempts: u32,
    ended: Option<SetSummary>,
}

impl Default for StandingPressAnalyzer {
    fn default() -> Self {
        Self::new(StandingPressConfig::default())
    }
}

impl StandingPressAnalyzer {
    /// Creates an analyzer with `config`, sanitised and target-clamped.
    pub fn new(config: StandingPressConfig) -> Self {
        let config = config.sanitized();
        Self {
            config,
            pressing: false,
            bottom_at: None,
            cycle: None,
            last_timestamp: None,
            lost_since: None,
            paused: false,
            last_reach: 0.0,
            reps: Vec::new(),
            attempts: 0,
            ended: None,
        }
    }

    /// Active configuration.
    pub fn config(&self) -> &StandingPressConfig {
        &self.config
    }

    /// Headline metric ratios from the counted reps so far.
    pub fn metric_values(&self) -> [f32; 3] {
        let reps = self.reps.len() as u8;
        let count = |predicate: &dyn Fn(&PressRep) -> bool| {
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
            count(&|rep| rep.max_reach >= self.config.full_reach),
            count(&|rep| rep.asymmetry_peak <= self.config.symmetry_threshold),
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
            self.pressing = false;
            self.cycle = None;
            self.bottom_at = Some(timestamp);
            self.last_reach = 0.0;
            events.push(ExerciseEvent::Resumed);
            return events;
        }
        self.lost_since = None;

        let (Some(left), Some(right)) = (self.arm(pose, Side::Left), self.arm(pose, Side::Right))
        else {
            self.handle_missing(timestamp, &mut events);
            return events;
        };
        let width = pose
            .get(KeypointKind::LeftShoulder)
            .distance(pose.get(KeypointKind::RightShoulder))
            .max(0.02);
        let shoulder_y = (left.shoulder.y + right.shoulder.y) * 0.5;
        let left_reach = (shoulder_y - left.wrist.y) / width;
        let right_reach = (shoulder_y - right.wrist.y) / width;
        let reach = left_reach.max(right_reach);
        let asymmetry = (left_reach - right_reach).abs();
        self.last_reach = reach;

        if !self.pressing {
            if reach <= self.config.bottom_reach {
                self.bottom_at = Some(timestamp);
                return events;
            }
            if reach <= self.config.attempt_reach {
                return events;
            }
            let bottom_at = self.bottom_at.unwrap_or(timestamp);
            let near_top = reach >= self.config.top_reach * SYMMETRY_GATE;
            self.cycle = Some(PressCycle {
                bottom_at,
                top_at: timestamp,
                max_reach: reach,
                top_reached: reach >= self.config.top_reach,
                asymmetry_peak: if near_top { asymmetry } else { 0.0 },
            });
            self.pressing = true;
            return events;
        }

        let Some(cycle) = self.cycle.as_mut() else {
            self.pressing = false;
            return events;
        };
        if reach > cycle.max_reach {
            cycle.max_reach = reach;
            cycle.top_at = timestamp;
        }
        if reach >= self.config.top_reach {
            cycle.top_reached = true;
        }
        if reach >= self.config.top_reach * SYMMETRY_GATE {
            cycle.asymmetry_peak = cycle.asymmetry_peak.max(asymmetry);
        }

        if reach > self.config.bottom_reach {
            return events;
        }

        let cycle = self.cycle.take().expect("cycle was just checked");
        self.pressing = false;
        let duration = timestamp.saturating_sub(cycle.bottom_at);
        let counted = cycle.top_reached && duration >= self.config.min_rep_duration;
        let amplitude_issue = !counted || cycle.max_reach < self.config.full_reach;
        let symmetry_issue = cycle.asymmetry_peak > self.config.symmetry_threshold;
        let tempo_issue = counted && duration < self.config.fast_rep;

        self.attempts = self.attempts.saturating_add(1);
        events.push(ExerciseEvent::Attempt(AttemptRecord {
            index: self.attempts,
            counted,
            issues: [amplitude_issue, symmetry_issue, tempo_issue],
            completed_at: timestamp,
        }));

        self.bottom_at = Some(timestamp);

        if !counted {
            return events;
        }

        let rep = PressRep {
            index: (self.reps.len() + 1) as u8,
            max_reach: cycle.max_reach,
            asymmetry_peak: cycle.asymmetry_peak,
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
            self.pressing = false;
            self.cycle = None;
            self.bottom_at = None;
            self.last_reach = 0.0;
            events.push(ExerciseEvent::Paused {
                guidance: pause_guidance().to_string(),
            });
        }
    }

    fn reset_state(&mut self) {
        self.pressing = false;
        self.bottom_at = None;
        self.cycle = None;
        self.last_timestamp = None;
        self.lost_since = None;
        self.paused = false;
    }

    fn arm(&self, pose: &Pose, side: Side) -> Option<ArmKeypoints> {
        let (shoulder, elbow, wrist) = match side {
            Side::Left => (
                KeypointKind::LeftShoulder,
                KeypointKind::LeftElbow,
                KeypointKind::LeftWrist,
            ),
            Side::Right => (
                KeypointKind::RightShoulder,
                KeypointKind::RightElbow,
                KeypointKind::RightWrist,
            ),
        };
        let arm = ArmKeypoints {
            shoulder: pose.get(shoulder),
            elbow: pose.get(elbow),
            wrist: pose.get(wrist),
        };
        (arm.shoulder.confidence >= self.config.visibility_threshold
            && arm.elbow.confidence >= self.config.visibility_threshold
            && arm.wrist.confidence >= self.config.visibility_threshold)
            .then_some(arm)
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
            exercise_id: ExerciseId::StandingPress,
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
        let symmetric = (metrics[1] * f32::from(reps)).round() as u8;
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
            "本组还没有完成有效次数，下一次可以先把站姿稳定下来，再慢慢把哑铃推起。".to_string()
        } else if complete == reps {
            format!("本组 {reps} 次推举都举到了比较高的位置，动作比较舒展。")
        } else if complete > 0 {
            format!(
                "本组有 {complete}/{reps} 次推举举得比较充分，其余几次可以在舒适范围内再举高一点。"
            )
        } else {
            "本组推举的高度还有一点空间，可以试着在舒适范围内把手臂伸展开。".to_string()
        };
        let symmetry = if reps == 0 {
            "本组还没有足够数据观察左右高度；两侧一起向上推即可。".to_string()
        } else if symmetric == reps {
            "左右两侧的高度比较接近，继续保持一起向上推。".to_string()
        } else {
            format!(
                "本组有 {} 次左右两侧的高度稍有差别，可以留意让两边一起向上推。",
                reps - symmetric
            )
        };
        let tempo = if reps == 0 {
            "本组还没有足够数据观察节奏；放下时可以试着放慢一点。".to_string()
        } else if fast == 0 {
            format!(
                "推起约 {:.1} 秒、放下约 {:.1} 秒，节奏比较平稳。",
                average(raising),
                average(lowering)
            )
        } else {
            format!(
                "本组有 {fast} 次节奏偏快（推起约 {:.1} 秒、放下约 {:.1} 秒），可以试着把放下放慢一点。",
                average(raising),
                average(lowering)
            )
        };
        [amplitude, symmetry, tempo]
    }
}

impl ExerciseAnalyzer for StandingPressAnalyzer {
    fn spec(&self) -> &'static crate::ExerciseSpec {
        &crate::STANDING_PRESS_SPEC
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
        self.pressing = false;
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
        self.last_reach = 0.0;
    }

    fn counted_reps(&self) -> u8 {
        self.reps.len() as u8
    }

    fn attempts(&self) -> u32 {
        self.attempts
    }

    fn amplitude(&self) -> f32 {
        let span = (self.config.full_reach - self.config.bottom_reach).max(0.01);
        ((self.last_reach - self.config.bottom_reach) / span).clamp(0.0, 1.0)
    }

    fn visibility_threshold(&self) -> f32 {
        self.config.visibility_threshold
    }

    fn body_visible(&self, pose: &Pose) -> bool {
        PRESS_KEYPOINTS
            .iter()
            .all(|kind| pose.get(*kind).confidence >= self.config.visibility_threshold)
            && self.arm(pose, Side::Left).is_some()
            && self.arm(pose, Side::Right).is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// The single guidance line emitted when counting pauses.
pub fn pause_guidance() -> &'static str {
    "计数已暂停：请退后半步，让肩膀、肘部和手腕重新完整进入画面。"
}

/// Creates the standing-press analyzer for the shared trait. The app routes
/// the goblet squat to `raiden-squat`; every other metadata-only exercise
/// still returns `None`.
pub fn create_analyzer(target_reps: u8) -> Box<dyn ExerciseAnalyzer> {
    Box::new(StandingPressAnalyzer::new(
        StandingPressConfig::default().with_target_reps(target_reps),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a front-view press pose. `reach` is the wrist height above the
    /// shoulder line in shoulder widths; `left_offset` lowers the left wrist
    /// by that many shoulder widths so an asymmetry can be injected.
    fn pose(reach: f32, left_offset: f32) -> Pose {
        let mut pose = Pose::default();
        let width = 0.20;
        let shoulder_y = 0.30;
        let left_shoulder = Keypoint::new(0.40, shoulder_y, 0.9);
        let right_shoulder = Keypoint::new(0.60, shoulder_y, 0.9);
        pose.set(KeypointKind::LeftShoulder, left_shoulder);
        pose.set(KeypointKind::RightShoulder, right_shoulder);
        for (shoulder_kind, elbow_kind, wrist_kind, offset) in [
            (
                KeypointKind::LeftShoulder,
                KeypointKind::LeftElbow,
                KeypointKind::LeftWrist,
                left_offset,
            ),
            (
                KeypointKind::RightShoulder,
                KeypointKind::RightElbow,
                KeypointKind::RightWrist,
                0.0,
            ),
        ] {
            let shoulder = pose.get(shoulder_kind);
            let lift = (reach - offset).max(0.0) * width;
            let elbow = Keypoint::new(shoulder.x, shoulder.y - lift * 0.5, 0.9);
            let wrist = Keypoint::new(shoulder.x, shoulder.y - lift, 0.9);
            pose.set(elbow_kind, elbow);
            pose.set(wrist_kind, wrist);
        }
        pose
    }

    /// Drives one full cycle at 15 FPS and returns the events.
    fn cycle(
        analyzer: &mut StandingPressAnalyzer,
        start: Duration,
        bottom: f32,
        top: f32,
        frames_per_phase: u32,
    ) -> Vec<ExerciseEvent> {
        let mut events = Vec::new();
        let mut timestamp = start;
        for index in 0..=frames_per_phase {
            let t = index as f32 / frames_per_phase as f32;
            let reach = bottom + (top - bottom) * t;
            events.extend(analyzer.push_frame(timestamp, Some(&pose(reach, 0.0))));
            timestamp += Duration::from_millis(67);
        }
        for index in 0..=frames_per_phase {
            let t = index as f32 / frames_per_phase as f32;
            let reach = top + (bottom - top) * t;
            events.extend(analyzer.push_frame(timestamp, Some(&pose(reach, 0.0))));
            timestamp += Duration::from_millis(67);
        }
        events
    }

    #[test]
    fn one_full_cycle_counts_exactly_one_rep() {
        let mut analyzer = StandingPressAnalyzer::default();
        let events = cycle(&mut analyzer, Duration::ZERO, 0.0, 1.6, 20);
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
        assert_eq!(summary.metrics[1].value, 1.0);
        assert_eq!(summary.metrics[2].value, 0.0);
    }

    #[test]
    fn a_shallow_press_is_an_attempt_without_counting() {
        let mut analyzer = StandingPressAnalyzer::default();
        let events = cycle(&mut analyzer, Duration::ZERO, 0.0, 0.70, 20);
        assert_eq!(analyzer.counted_reps(), 0);
        assert_eq!(analyzer.attempts(), 1);
        assert!(events.iter().any(
            |event| matches!(event, ExerciseEvent::Attempt(attempt) if !attempt.counted && attempt.issues[0])
        ));
    }

    #[test]
    fn uneven_wrists_flag_the_symmetry_metric() {
        let mut analyzer = StandingPressAnalyzer::default();
        let mut timestamp = Duration::ZERO;
        let frames = 20;
        for index in 0..=frames {
            let t = index as f32 / frames as f32;
            let reach = 1.6 * t;
            // The left wrist lags 0.30 shoulder widths behind at the top.
            analyzer.push_frame(timestamp, Some(&pose(reach, 0.30 * t)));
            timestamp += Duration::from_millis(67);
        }
        for index in 0..=frames {
            let t = index as f32 / frames as f32;
            let reach = 1.6 * (1.0 - t);
            analyzer.push_frame(timestamp, Some(&pose(reach, 0.30 * (1.0 - t))));
            timestamp += Duration::from_millis(67);
        }
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 1);
        assert_eq!(summary.metrics[1].value, 0.0);
        assert!(summary.advice[1].contains("左右"));
    }

    #[test]
    fn a_compressed_rep_flags_the_tempo_metric() {
        let mut analyzer = StandingPressAnalyzer::new(StandingPressConfig {
            min_rep_duration: Duration::ZERO,
            fast_rep: Duration::from_millis(250),
            ..StandingPressConfig::default()
        });
        cycle(&mut analyzer, Duration::ZERO, 0.0, 1.6, 1);
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 1);
        assert_eq!(summary.metrics[2].value, 1.0);
    }

    #[test]
    fn a_loss_longer_than_two_seconds_pauses_once_and_resumes() {
        let mut analyzer = StandingPressAnalyzer::default();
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
        let events = analyzer.push_frame(Duration::from_millis(4_267), Some(&pose(0.0, 0.0)));
        assert!(events.contains(&ExerciseEvent::Resumed));
    }

    #[test]
    fn the_target_is_clamped_to_the_product_range_and_ends_the_set() {
        assert_eq!(
            StandingPressConfig::default()
                .with_target_reps(2)
                .target_reps,
            8
        );
        assert_eq!(
            StandingPressConfig::default()
                .with_target_reps(30)
                .target_reps,
            12
        );
        let mut analyzer =
            StandingPressAnalyzer::new(StandingPressConfig::default().with_target_reps(8));
        let mut timestamp = Duration::ZERO;
        for _ in 0..8 {
            cycle(&mut analyzer, timestamp, 0.0, 1.6, 4);
            timestamp += Duration::from_secs(3);
        }
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 8);
        assert_eq!(summary.reason, SetEndReason::TargetReached);
    }

    #[test]
    fn repeated_runs_produce_identical_summaries() {
        let run = || {
            let mut analyzer = StandingPressAnalyzer::default();
            let mut timestamp = Duration::ZERO;
            for _ in 0..2 {
                cycle(&mut analyzer, timestamp, 0.0, 1.6, 12);
                timestamp += Duration::from_secs(3);
            }
            analyzer.finish_set()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn advice_avoids_absolute_and_medical_wording() {
        let mut analyzer = StandingPressAnalyzer::default();
        cycle(&mut analyzer, Duration::ZERO, 0.0, 0.70, 10);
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

    #[test]
    fn a_set_without_reps_never_ends_itself() {
        let mut analyzer = StandingPressAnalyzer::default();
        for millis in (0..=1_000).step_by(67) {
            let events = analyzer.push_frame(Duration::from_millis(millis), Some(&pose(0.0, 0.0)));
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, ExerciseEvent::SetEnded(_)))
            );
        }
        assert_eq!(analyzer.counted_reps(), 0);
    }
}

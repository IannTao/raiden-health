//! Deterministic dumbbell lateral-raise rep counting and set summaries.
//!
//! This is the lateral-raise sibling of [`raiden_squat::SquatAnalyzer`] and
//! [`crate::biceps_curl::BicepsCurlAnalyzer`]: the only inputs are a frame
//! timestamp and an optional COCO-17 [`Pose`]. No system clock, random source
//! or render frame rate is read, so replaying the same keypoint sequence always
//! produces the same events.
//!
//! One counted rep is one complete lateral raise: from the arms hanging at the
//! sides, out and up until the upper arms reach shoulder height, and back down
//! to the start. The raise is symmetric by design, so the rep is tracked from
//! the higher of the two upper arms; a one-arm drift therefore cannot split one
//! cycle into two.
//!
//! The three headline metrics are defined by
//! [`raiden_exercise::LATERAL_RAISE_SPEC`]:
//!
//! 1. 抬臂高度 (higher is better) — share of counted reps whose upper arms
//!    reached shoulder height;
//! 2. 耸肩倾向 (lower is better) — share of counted reps whose shoulders rose
//!    towards the ears while the arms were up. The shoulder-to-ear distance is
//!    the observable proxy for shoulder elevation in the V1 front / front-oblique
//!    camera; side-view depth is out of scope (ADR-0009);
//! 3. 上-下节奏 (lower is better) — share of counted reps that were completed
//!    too quickly.
//!
//! Both angles and distances are normalised (degrees and shoulder widths), so
//! the rules do not depend on camera resolution or how far away the user stands.
//! Torso swing / momentum is not observable from the supported camera positions;
//! the exercise detail page declares that (ADR-0009).

use std::time::Duration;

use raiden_pose::keypoint::{Keypoint, KeypointKind, Pose};

use crate::{
    AttemptRecord, ExerciseAnalyzer, ExerciseEvent, ExerciseId, MetricValue, RepRecord,
    SetEndReason, SetSummary,
};

/// Smallest allowed target rep count for the lateral raise (product range
/// 10–15).
pub const MIN_TARGET_REPS: u8 = 10;
/// Largest allowed target rep count for the lateral raise (product range
/// 10–15).
pub const MAX_TARGET_REPS: u8 = 15;
/// Default target rep count.
pub const DEFAULT_TARGET_REPS: u8 = 12;

/// Keypoints the raise analyzer must see: both shoulders, elbows and wrists.
/// The legs are not needed for counting, so a close-up upper-body view still
/// counts while the station self-check keeps its own full-body rule. The ears
/// are read for the shoulder-elevation proxy but are not required: when they
/// are not visible the rep simply reports no shrug tendency.
const RAISE_KEYPOINTS: [KeypointKind; 6] = [
    KeypointKind::LeftShoulder,
    KeypointKind::RightShoulder,
    KeypointKind::LeftElbow,
    KeypointKind::RightElbow,
    KeypointKind::LeftWrist,
    KeypointKind::RightWrist,
];

/// All thresholds used by the lateral-raise analyzer, in one reviewable place.
///
/// Angles are the upper arm's elevation away from hanging straight down:
/// `0` is arms at the sides, `90` is shoulder height, `180` is overhead.
/// Shrug distances are shoulder widths. Nothing depends on camera resolution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LateralRaiseConfig {
    /// Minimum SimCC confidence for a required keypoint to count as visible.
    pub visibility_threshold: f32,
    /// Required-keypoint loss longer than this pauses counting and emits one
    /// station guidance event.
    pub loss_timeout: Duration,
    /// At or below this elevation the arms count as back at the sides.
    pub bottom_angle: f32,
    /// Any raise above this elevation starts an attempt (even if it never
    /// reaches [`Self::top_angle`]), which is what lets a shallow raise still
    /// produce one gentle cue.
    pub attempt_angle: f32,
    /// A cycle must reach at least this elevation to count as an effective rep.
    pub top_angle: f32,
    /// A counted rep at or above this elevation is reported as fully raised.
    pub full_angle: f32,
    /// A counted rep must last at least this long from the last bottom frame
    /// to the next one.
    pub min_rep_duration: Duration,
    /// A counted rep shorter than this is reported as too fast.
    pub fast_rep: Duration,
    /// Shoulder rise towards the ears, in shoulder widths, that counts as a
    /// shrug tendency.
    pub shrug_threshold: f32,
    /// Fraction of [`Self::top_angle`] above which the shoulder-to-ear
    /// distance is sampled. Below it the arms are still rising, and ordinary
    /// body sway would otherwise count as a shrug.
    pub shrug_gate: f32,
    /// Target reps in one set, clamped to [`MIN_TARGET_REPS`]..[`MAX_TARGET_REPS`].
    pub target_reps: u8,
}

impl Default for LateralRaiseConfig {
    fn default() -> Self {
        Self {
            visibility_threshold: 0.30,
            loss_timeout: Duration::from_millis(2_000),
            bottom_angle: 25.0,
            attempt_angle: 40.0,
            top_angle: 70.0,
            full_angle: 85.0,
            min_rep_duration: Duration::from_millis(400),
            fast_rep: Duration::from_millis(1_300),
            shrug_threshold: 0.32,
            shrug_gate: 0.8,
            target_reps: DEFAULT_TARGET_REPS,
        }
    }
}

impl LateralRaiseConfig {
    /// Sets the target and clamps it to the product range 10..=15.
    pub fn with_target_reps(mut self, target: u8) -> Self {
        self.target_reps = target.clamp(MIN_TARGET_REPS, MAX_TARGET_REPS);
        self
    }

    fn sanitized(self) -> Self {
        let mut config = self;
        config.target_reps = config.target_reps.clamp(MIN_TARGET_REPS, MAX_TARGET_REPS);
        config.bottom_angle = config.bottom_angle.clamp(0.0, 120.0);
        config.attempt_angle = config.attempt_angle.clamp(config.bottom_angle, 160.0);
        config.top_angle = config.top_angle.clamp(config.attempt_angle, 175.0);
        config.full_angle = config.full_angle.clamp(config.top_angle, 179.0);
        config.fast_rep = config.fast_rep.max(config.min_rep_duration);
        config.shrug_threshold = config.shrug_threshold.max(0.01);
        config.shrug_gate = config.shrug_gate.clamp(0.0, 1.0);
        config
    }
}

/// One arm's upper-arm elevation and the shoulder-to-ear distance of that side.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ArmSample {
    elevation: f32,
    ear_gap: Option<f32>,
}

#[derive(Debug, Clone, Copy)]
struct RaiseCycle {
    /// Timestamp of the last arms-at-the-sides frame before the raise began.
    bottom_at: Duration,
    /// Timestamp of the highest arm position reached so far.
    top_at: Duration,
    /// Largest elevation reached so far.
    max_elevation: f32,
    /// Whether the cycle reached [`LateralRaiseConfig::top_angle`].
    top_reached: bool,
    /// Largest shoulder rise towards the ears during the top part of the cycle.
    shrug_peak: f32,
    /// Whether at least one frame with both ears visible was sampled.
    shrug_sampled: bool,
}

/// One counted rep, lateral-raise-specific detail.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RaiseRep {
    index: u8,
    max_elevation: f32,
    shrug_peak: f32,
    /// Time from the arms-at-the-sides position to the highest point.
    raising: Duration,
    /// Time from the highest point back to the arms-at-the-sides position.
    lowering: Duration,
}

/// Deterministic lateral-raise rep counter and set summariser.
#[derive(Debug, Clone)]
pub struct LateralRaiseAnalyzer {
    config: LateralRaiseConfig,
    raising: bool,
    bottom_at: Option<Duration>,
    bottom_gaps: Option<[Option<f32>; 2]>,
    cycle: Option<RaiseCycle>,
    last_timestamp: Option<Duration>,
    lost_since: Option<Duration>,
    paused: bool,
    /// After a counting pause the arms must return to the sides before a new
    /// rep can be counted, so an interrupted half-cycle is never backfilled.
    resume_needs_bottom: bool,
    last_elevation: f32,
    reps: Vec<RaiseRep>,
    attempts: u32,
    ended: Option<SetSummary>,
}

impl Default for LateralRaiseAnalyzer {
    fn default() -> Self {
        Self::new(LateralRaiseConfig::default())
    }
}

impl LateralRaiseAnalyzer {
    /// Creates an analyzer with `config`, sanitised and target-clamped.
    pub fn new(config: LateralRaiseConfig) -> Self {
        let config = config.sanitized();
        Self {
            config,
            raising: false,
            bottom_at: None,
            bottom_gaps: None,
            cycle: None,
            last_timestamp: None,
            lost_since: None,
            paused: false,
            resume_needs_bottom: false,
            last_elevation: 0.0,
            reps: Vec::new(),
            attempts: 0,
            ended: None,
        }
    }

    /// Active configuration.
    pub fn config(&self) -> &LateralRaiseConfig {
        &self.config
    }

    /// Headline metric ratios from the counted reps so far.
    pub fn metric_values(&self) -> [f32; 3] {
        let reps = self.reps.len() as u8;
        let count = |predicate: &dyn Fn(&RaiseRep) -> bool| {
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
            count(&|rep| rep.max_elevation >= self.config.full_angle),
            count(&|rep| rep.shrug_peak >= self.config.shrug_threshold),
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
            self.raising = false;
            self.cycle = None;
            self.bottom_at = Some(timestamp);
            self.bottom_gaps = None;
            self.last_elevation = 0.0;
            self.resume_needs_bottom = true;
            events.push(ExerciseEvent::Resumed);
            return events;
        }
        self.lost_since = None;

        let (Some(left), Some(right)) = (self.arm(pose, Side::Left), self.arm(pose, Side::Right))
        else {
            self.handle_missing(timestamp, &mut events);
            return events;
        };
        let elevation = left.elevation.max(right.elevation);
        self.last_elevation = elevation;
        let gaps = [left.ear_gap, right.ear_gap];

        if !self.raising {
            if elevation <= self.config.bottom_angle {
                self.bottom_at = Some(timestamp);
                self.bottom_gaps = Some(gaps);
                self.resume_needs_bottom = false;
                return events;
            }
            if elevation <= self.config.attempt_angle || self.resume_needs_bottom {
                return events;
            }
            let bottom_at = self.bottom_at.unwrap_or(timestamp);
            self.cycle = Some(RaiseCycle {
                bottom_at,
                top_at: timestamp,
                max_elevation: elevation,
                top_reached: elevation >= self.config.top_angle,
                shrug_peak: self.shrug_peak(gaps),
                shrug_sampled: elevation >= self.shrug_gate_angle()
                    && gaps.iter().all(Option::is_some),
            });
            self.raising = true;
            return events;
        }

        let gate_angle = self.shrug_gate_angle();
        let shrug_peak = self.shrug_peak(gaps);
        let Some(cycle) = self.cycle.as_mut() else {
            self.raising = false;
            return events;
        };
        if elevation > cycle.max_elevation {
            cycle.max_elevation = elevation;
            cycle.top_at = timestamp;
        }
        if elevation >= self.config.top_angle {
            cycle.top_reached = true;
        }
        if elevation >= gate_angle && gaps.iter().all(Option::is_some) {
            cycle.shrug_sampled = true;
            cycle.shrug_peak = cycle.shrug_peak.max(shrug_peak);
        }

        if elevation > self.config.bottom_angle {
            return events;
        }

        let cycle = self.cycle.take().expect("cycle was just checked");
        self.raising = false;
        let duration = timestamp.saturating_sub(cycle.bottom_at);
        let counted = cycle.top_reached && duration >= self.config.min_rep_duration;
        let height_issue = !counted || cycle.max_elevation < self.config.full_angle;
        let shrug_issue = counted && cycle.shrug_peak >= self.config.shrug_threshold;
        let tempo_issue = counted && duration < self.config.fast_rep;

        self.attempts = self.attempts.saturating_add(1);
        events.push(ExerciseEvent::Attempt(AttemptRecord {
            index: self.attempts,
            counted,
            issues: [height_issue, shrug_issue, tempo_issue],
            completed_at: timestamp,
        }));

        self.bottom_at = Some(timestamp);
        self.bottom_gaps = Some(gaps);

        if !counted {
            return events;
        }

        let rep = RaiseRep {
            index: (self.reps.len() + 1) as u8,
            max_elevation: cycle.max_elevation,
            shrug_peak: if cycle.shrug_sampled {
                cycle.shrug_peak
            } else {
                0.0
            },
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

    fn shrug_gate_angle(&self) -> f32 {
        self.config.top_angle * self.config.shrug_gate
    }

    /// Shoulder rise of the more elevated side relative to the stored bottom
    /// baseline, in shoulder widths. `0.0` when the ears were not visible or
    /// the shoulders did not rise.
    fn shrug_peak(&self, gaps: [Option<f32>; 2]) -> f32 {
        let Some(baseline) = self.bottom_gaps else {
            return 0.0;
        };
        let mut peak = 0.0_f32;
        for (gap, base) in gaps.iter().zip(baseline) {
            if let (Some(gap), Some(base)) = (gap, base) {
                peak = peak.max((base - gap).max(0.0));
            }
        }
        peak
    }

    fn arm(&self, pose: &Pose, side: Side) -> Option<ArmSample> {
        let (shoulder, elbow, wrist, ear) = match side {
            Side::Left => (
                KeypointKind::LeftShoulder,
                KeypointKind::LeftElbow,
                KeypointKind::LeftWrist,
                KeypointKind::LeftEar,
            ),
            Side::Right => (
                KeypointKind::RightShoulder,
                KeypointKind::RightElbow,
                KeypointKind::RightWrist,
                KeypointKind::RightEar,
            ),
        };
        let shoulder = pose.get(shoulder);
        let elbow = pose.get(elbow);
        let wrist = pose.get(wrist);
        if shoulder.confidence < self.config.visibility_threshold
            || elbow.confidence < self.config.visibility_threshold
            || wrist.confidence < self.config.visibility_threshold
        {
            return None;
        }
        let width = pose
            .get(KeypointKind::LeftShoulder)
            .distance(pose.get(KeypointKind::RightShoulder))
            .max(0.02);
        let ear = pose.get(ear);
        let ear_gap = (ear.confidence >= self.config.visibility_threshold)
            .then(|| (shoulder.y - ear.y).abs() / width);
        Some(ArmSample {
            elevation: arm_elevation(shoulder, elbow),
            ear_gap,
        })
    }

    fn handle_missing(&mut self, timestamp: Duration, events: &mut Vec<ExerciseEvent>) {
        let lost_since = *self.lost_since.get_or_insert(timestamp);
        if !self.paused && timestamp.saturating_sub(lost_since) > self.config.loss_timeout {
            self.paused = true;
            self.raising = false;
            self.cycle = None;
            self.bottom_at = None;
            self.bottom_gaps = None;
            self.last_elevation = 0.0;
            events.push(ExerciseEvent::Paused {
                guidance: pause_guidance().to_string(),
            });
        }
    }

    fn reset_state(&mut self) {
        self.raising = false;
        self.bottom_at = None;
        self.bottom_gaps = None;
        self.cycle = None;
        self.last_timestamp = None;
        self.lost_since = None;
        self.paused = false;
        self.resume_needs_bottom = false;
        self.last_elevation = 0.0;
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
            exercise_id: ExerciseId::LateralRaise,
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
        let shrugged = (metrics[1] * f32::from(reps)).round() as u8;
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
        let height = if reps == 0 {
            "本组还没有完成有效次数，下一次可以先把站姿稳定下来，再慢慢把手臂抬到肩高。".to_string()
        } else if complete == reps {
            format!("本组 {reps} 次侧平举都抬到了接近肩高的位置，动作比较舒展。")
        } else if complete > 0 {
            format!(
                "本组有 {complete}/{reps} 次抬到了接近肩高，其余几次可以在舒适范围内再抬高一点。"
            )
        } else {
            "本组抬臂高度还有一点空间，可以试着在舒适范围内把手臂抬到接近肩高。".to_string()
        };
        let shrug = if reps == 0 {
            "本组还没有足够数据观察肩部位置；抬臂时让肩膀保持放松就好。".to_string()
        } else if shrugged == 0 {
            "抬臂时没有观察到明显的耸肩倾向，继续保持肩膀放松。".to_string()
        } else {
            format!("本组有 {shrugged} 次抬臂时肩膀稍微向耳朵靠拢，可以留意让肩膀保持放松。")
        };
        let tempo = if reps == 0 {
            "本组还没有足够数据观察节奏；放下时可以试着放慢一点。".to_string()
        } else if fast == 0 {
            format!(
                "抬臂约 {:.1} 秒、下放约 {:.1} 秒，节奏比较平稳。",
                average(raising),
                average(lowering)
            )
        } else {
            format!(
                "本组有 {fast} 次节奏偏快（抬臂约 {:.1} 秒、下放约 {:.1} 秒），可以试着把下放放慢一点。",
                average(raising),
                average(lowering)
            )
        };
        [height, shrug, tempo]
    }
}

impl ExerciseAnalyzer for LateralRaiseAnalyzer {
    fn spec(&self) -> &'static crate::ExerciseSpec {
        &crate::LATERAL_RAISE_SPEC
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
        self.raising = false;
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
    }

    fn counted_reps(&self) -> u8 {
        self.reps.len() as u8
    }

    fn attempts(&self) -> u32 {
        self.attempts
    }

    fn amplitude(&self) -> f32 {
        (self.last_elevation / self.config.full_angle).clamp(0.0, 1.0)
    }

    fn visibility_threshold(&self) -> f32 {
        self.config.visibility_threshold
    }

    fn body_visible(&self, pose: &Pose) -> bool {
        RAISE_KEYPOINTS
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

/// Upper-arm elevation in degrees away from hanging straight down: `0` is at
/// the side, `90` is shoulder height, `180` is overhead. Only the magnitude
/// matters, so either arm uses the same scale.
fn arm_elevation(shoulder: Keypoint, elbow: Keypoint) -> f32 {
    let dx = elbow.x - shoulder.x;
    let dy = elbow.y - shoulder.y;
    let length = (dx * dx + dy * dy).sqrt();
    if length < 1e-6 {
        return 0.0;
    }
    (dy / length).clamp(-1.0, 1.0).acos().to_degrees()
}

/// The single guidance line emitted when counting pauses.
pub fn pause_guidance() -> &'static str {
    "计数已暂停：请退后半步，让肩膀、肘部和手腕重新完整进入画面。"
}

/// Creates the lateral-raise analyzer for the shared trait. The app routes the
/// goblet squat to `raiden-squat`; every other exercise still returns `None`.
pub fn create_analyzer(target_reps: u8) -> Box<dyn ExerciseAnalyzer> {
    Box::new(LateralRaiseAnalyzer::new(
        LateralRaiseConfig::default().with_target_reps(target_reps),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a front-view lateral-raise pose. `elevation` rotates both upper
    /// arms away from the body sides by that many degrees; `shrug` raises both
    /// shoulders towards the ears by that many shoulder widths (a negative
    /// value lowers them).
    fn pose(elevation: f32, shrug: f32) -> Pose {
        let mut pose = Pose::default();
        let width = 0.20;
        let shoulder_y = 0.30 - shrug * width;
        let left_shoulder = Keypoint::new(0.40, shoulder_y, 0.9);
        let right_shoulder = Keypoint::new(0.60, shoulder_y, 0.9);
        pose.set(KeypointKind::LeftShoulder, left_shoulder);
        pose.set(KeypointKind::RightShoulder, right_shoulder);
        pose.set(KeypointKind::LeftEar, Keypoint::new(0.34, 0.17, 0.9));
        pose.set(KeypointKind::RightEar, Keypoint::new(0.66, 0.17, 0.9));
        for (shoulder_kind, elbow_kind, wrist_kind, sign) in [
            (
                KeypointKind::LeftShoulder,
                KeypointKind::LeftElbow,
                KeypointKind::LeftWrist,
                1.0,
            ),
            (
                KeypointKind::RightShoulder,
                KeypointKind::RightElbow,
                KeypointKind::RightWrist,
                -1.0,
            ),
        ] {
            let shoulder = pose.get(shoulder_kind);
            let rad = elevation.to_radians();
            // Arm length 0.26 of the frame: hanging straight down at 0°.
            let elbow = Keypoint::new(
                shoulder.x + sign * rad.sin() * 0.26,
                shoulder.y + rad.cos() * 0.26,
                0.9,
            );
            let wrist = Keypoint::new(
                shoulder.x + sign * rad.sin() * 0.52,
                shoulder.y + rad.cos() * 0.52,
                0.9,
            );
            pose.set(elbow_kind, elbow);
            pose.set(wrist_kind, wrist);
        }
        pose
    }

    fn frame() -> Duration {
        Duration::from_millis(67)
    }

    /// Drives one full cycle at 15 FPS and returns the events. `shrug` is
    /// applied with the same shape as the arm elevation, so it peaks at the
    /// top of the raise.
    fn cycle(
        analyzer: &mut LateralRaiseAnalyzer,
        start: Duration,
        bottom: f32,
        top: f32,
        shrug: f32,
        frames_per_phase: u32,
    ) -> Vec<ExerciseEvent> {
        let mut events = Vec::new();
        let mut timestamp = start;
        for index in 0..=frames_per_phase {
            let t = index as f32 / frames_per_phase as f32;
            let elevation = bottom + (top - bottom) * t;
            events.extend(analyzer.push_frame(timestamp, Some(&pose(elevation, shrug * t))));
            timestamp += frame();
        }
        for index in 0..=frames_per_phase {
            let t = index as f32 / frames_per_phase as f32;
            let elevation = top + (bottom - top) * t;
            events
                .extend(analyzer.push_frame(timestamp, Some(&pose(elevation, shrug * (1.0 - t)))));
            timestamp += frame();
        }
        events
    }

    #[test]
    fn one_full_cycle_counts_exactly_one_rep() {
        let mut analyzer = LateralRaiseAnalyzer::default();
        let events = cycle(&mut analyzer, Duration::ZERO, 10.0, 100.0, 0.0, 20);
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
        assert_eq!(summary.metrics[2].value, 0.0);
    }

    #[test]
    fn a_shallow_raise_is_an_attempt_without_counting() {
        let mut analyzer = LateralRaiseAnalyzer::default();
        let events = cycle(&mut analyzer, Duration::ZERO, 10.0, 55.0, 0.0, 20);
        assert_eq!(analyzer.counted_reps(), 0);
        assert_eq!(analyzer.attempts(), 1);
        assert!(events.iter().any(
            |event| matches!(event, ExerciseEvent::Attempt(attempt) if !attempt.counted && attempt.issues[0])
        ));
    }

    #[test]
    fn shoulders_rising_towards_the_ears_flag_the_shrug_metric() {
        let mut analyzer = LateralRaiseAnalyzer::default();
        cycle(&mut analyzer, Duration::ZERO, 10.0, 100.0, 0.40, 20);
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 1);
        assert_eq!(summary.metrics[1].value, 1.0);
        assert!(summary.advice[1].contains("耸肩") || summary.advice[1].contains("向耳朵"));
    }

    #[test]
    fn a_compressed_rep_flags_the_tempo_metric() {
        let mut analyzer = LateralRaiseAnalyzer::new(LateralRaiseConfig {
            min_rep_duration: Duration::ZERO,
            fast_rep: Duration::from_millis(250),
            ..LateralRaiseConfig::default()
        });
        cycle(&mut analyzer, Duration::ZERO, 10.0, 100.0, 0.0, 1);
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 1);
        assert_eq!(summary.metrics[2].value, 1.0);
    }

    #[test]
    fn a_loss_longer_than_two_seconds_pauses_once_and_resumes() {
        let mut analyzer = LateralRaiseAnalyzer::default();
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
        let events = analyzer.push_frame(Duration::from_millis(4_267), Some(&pose(10.0, 0.0)));
        assert!(events.contains(&ExerciseEvent::Resumed));
    }

    #[test]
    fn the_target_is_clamped_to_the_product_range_and_ends_the_set() {
        assert_eq!(
            LateralRaiseConfig::default()
                .with_target_reps(2)
                .target_reps,
            10
        );
        assert_eq!(
            LateralRaiseConfig::default()
                .with_target_reps(30)
                .target_reps,
            15
        );
        let mut analyzer =
            LateralRaiseAnalyzer::new(LateralRaiseConfig::default().with_target_reps(10));
        let mut timestamp = Duration::ZERO;
        for _ in 0..10 {
            cycle(&mut analyzer, timestamp, 10.0, 100.0, 0.0, 4);
            timestamp += Duration::from_secs(3);
        }
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 10);
        assert_eq!(summary.reason, SetEndReason::TargetReached);
    }

    #[test]
    fn repeated_runs_produce_identical_summaries() {
        let run = || {
            let mut analyzer = LateralRaiseAnalyzer::default();
            let mut timestamp = Duration::ZERO;
            for _ in 0..2 {
                cycle(&mut analyzer, timestamp, 10.0, 100.0, 0.0, 12);
                timestamp += Duration::from_secs(3);
            }
            analyzer.finish_set()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn advice_avoids_absolute_and_medical_wording() {
        let mut analyzer = LateralRaiseAnalyzer::default();
        cycle(&mut analyzer, Duration::ZERO, 10.0, 55.0, 0.0, 10);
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
        let mut analyzer = LateralRaiseAnalyzer::default();
        for index in 0..=15 {
            let events =
                analyzer.push_frame(Duration::from_millis(index * 67), Some(&pose(10.0, 0.0)));
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, ExerciseEvent::SetEnded(_)))
            );
        }
        assert_eq!(analyzer.counted_reps(), 0);
    }
}

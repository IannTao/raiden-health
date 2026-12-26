//! Generic camera analyzer for locally imported custom exercises.
//!
//! The analyzer consumes the primary driver stored in a `.rmotion`
//! [`KinematicTemplate`] and maps real-time COCO-17 keypoints from
//! `raiden-pose` onto that joint's 2D angle from its rest direction. Counting is
//! a pure state machine with:
//!
//! - hysteresis thresholds copied from the template (`peak_threshold_rad` /
//!   `valley_threshold_rad`);
//! - a refractory window proportional to the reference cycle so jitter cannot
//!   double-count;
//! - confidence/framing gating on the keypoints the driver actually needs;
//! - per-rep amplitude, phase-alignment (DTW against the normalized reference
//!   curve) and duration records for the set summary and history.
//!
//! No clock, random source, camera or renderer is read here, so the same
//! synthetic keypoint sequence always yields the same events.

use std::time::Duration;

use raiden_motion::{BoneRole, KinematicDriver, KinematicTemplate};
use raiden_pose::keypoint::{Keypoint, KeypointKind, Pose};

use crate::{
    AttemptRecord, ExerciseAnalyzer, ExerciseEvent, ExerciseId, MetricValue, RepRecord,
    SetEndReason, SetSummary,
};

/// Smallest accepted target rep count for a custom action.
pub const MIN_TARGET_REPS: u8 = 1;
/// Largest accepted target rep count for a custom action (matches the custom
/// exercise metadata range).
pub const MAX_TARGET_REPS: u8 = 99;
/// Default target rep count.
pub const DEFAULT_TARGET_REPS: u8 = 10;

const TORSO_POINTS: &[KeypointKind] = &[
    KeypointKind::LeftShoulder,
    KeypointKind::RightShoulder,
    KeypointKind::LeftHip,
    KeypointKind::RightHip,
];
const HEAD_POINTS: &[KeypointKind] = &[
    KeypointKind::LeftShoulder,
    KeypointKind::RightShoulder,
    KeypointKind::Nose,
];
const LEFT_UPPER_ARM_POINTS: &[KeypointKind] =
    &[KeypointKind::LeftShoulder, KeypointKind::LeftElbow];
const RIGHT_UPPER_ARM_POINTS: &[KeypointKind] =
    &[KeypointKind::RightShoulder, KeypointKind::RightElbow];
const LEFT_FOREARM_POINTS: &[KeypointKind] = &[KeypointKind::LeftElbow, KeypointKind::LeftWrist];
const RIGHT_FOREARM_POINTS: &[KeypointKind] = &[KeypointKind::RightElbow, KeypointKind::RightWrist];
const LEFT_THIGH_POINTS: &[KeypointKind] = &[KeypointKind::LeftHip, KeypointKind::LeftKnee];
const RIGHT_THIGH_POINTS: &[KeypointKind] = &[KeypointKind::RightHip, KeypointKind::RightKnee];
const LEFT_SHIN_POINTS: &[KeypointKind] = &[KeypointKind::LeftKnee, KeypointKind::LeftAnkle];
const RIGHT_SHIN_POINTS: &[KeypointKind] = &[KeypointKind::RightKnee, KeypointKind::RightAnkle];

/// Tunables for the generic camera analyzer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GenericMotionConfig {
    /// Minimum confidence for the keypoints needed by the primary driver.
    pub visibility_threshold: f32,
    /// Continuous driver-keypoint loss longer than this pauses counting and
    /// emits one station guidance event.
    pub loss_timeout: Duration,
    /// Target reps in one set, clamped to [`MIN_TARGET_REPS`]..[`MAX_TARGET_REPS`].
    pub target_reps: u8,
    /// Exponential smoothing factor for the driver angle (`0..=1`).
    pub smoothing: f32,
    /// Refractory window as a fraction of the template cycle.
    pub refractory_fraction: f32,
    /// Lower bound for the refractory window in wall time.
    pub min_refractory: Duration,
    /// A counted rep shorter than `cycle_seconds * fast_cycle_fraction` gets the
    /// gentle "节奏偏快" hint.
    pub fast_cycle_fraction: f32,
    /// A counted rep whose peak is below `valley + full_amplitude_fraction *
    /// amplitude` gets the gentle "幅度略小" hint.
    pub full_amplitude_fraction: f32,
    /// Phase alignment below this ratio is reported as a phase-fit issue.
    pub phase_alignment_floor: f32,
}

impl Default for GenericMotionConfig {
    fn default() -> Self {
        Self {
            visibility_threshold: 0.30,
            loss_timeout: Duration::from_millis(2_000),
            target_reps: DEFAULT_TARGET_REPS,
            smoothing: 0.35,
            refractory_fraction: 0.30,
            min_refractory: Duration::from_millis(250),
            fast_cycle_fraction: 0.60,
            full_amplitude_fraction: 0.90,
            phase_alignment_floor: 0.35,
        }
    }
}

impl GenericMotionConfig {
    /// Sets the target and clamps it to the custom-action range.
    pub fn with_target_reps(mut self, target: u8) -> Self {
        self.target_reps = target.clamp(MIN_TARGET_REPS, MAX_TARGET_REPS);
        self
    }

    fn sanitized(self) -> Self {
        let mut config = self;
        config.target_reps = config.target_reps.clamp(MIN_TARGET_REPS, MAX_TARGET_REPS);
        config.visibility_threshold = config.visibility_threshold.clamp(0.0, 1.0);
        config.smoothing = config.smoothing.clamp(0.05, 1.0);
        config.refractory_fraction = config.refractory_fraction.clamp(0.05, 0.9);
        config.fast_cycle_fraction = config.fast_cycle_fraction.clamp(0.1, 1.0);
        config.full_amplitude_fraction = config.full_amplitude_fraction.clamp(0.1, 1.0);
        config.phase_alignment_floor = config.phase_alignment_floor.clamp(0.0, 1.0);
        config
    }
}

/// One counted repetition with its measured amplitude and timing.
#[derive(Debug, Clone, PartialEq)]
pub struct GenericRepRecord {
    /// 1-based rep number inside the set.
    pub index: u8,
    /// Peak progress through the template amplitude, in `0.0..=1.0`.
    pub amplitude_ratio: f32,
    /// Total cycle duration from valley to valley.
    pub duration: Duration,
    /// Time from the start valley to the peak.
    pub raising: Duration,
    /// Time from the peak back to the starting valley.
    pub lowering: Duration,
    /// DTW-based fit to the normalized template phase curve, `0.0..=1.0`.
    pub phase_alignment: f32,
    /// Whether this rep was shorter than the template's fast threshold.
    pub fast: bool,
}

/// A single in-progress cycle.
#[derive(Debug, Clone)]
struct ActiveCycle {
    started_at: Duration,
    max_angle: f32,
    peak_at: Duration,
    samples: Vec<(f32, f32)>,
}

/// Deterministic generic camera analyzer for a custom exercise template.
#[derive(Debug, Clone)]
pub struct GenericMotionAnalyzer {
    exercise_id: ExerciseId,
    template: KinematicTemplate,
    driver: KinematicDriver,
    config: GenericMotionConfig,
    smoothed_angle: Option<f32>,
    last_timestamp: Option<Duration>,
    lost_since: Option<Duration>,
    paused: bool,
    armed: bool,
    last_valley_at: Option<Duration>,
    last_valley_angle: Option<f32>,
    cycle: Option<ActiveCycle>,
    last_rep_completed_at: Option<Duration>,
    reps: Vec<GenericRepRecord>,
    attempts: u32,
    ended: Option<SetSummary>,
}

impl GenericMotionAnalyzer {
    /// Builds an analyzer when `template` is valid, discriminative and has a
    /// primary driver that the 2D COCO-17 mapping can measure.
    pub fn new(
        exercise_id: ExerciseId,
        template: KinematicTemplate,
        config: GenericMotionConfig,
    ) -> Option<Self> {
        if !exercise_id.is_custom() || !template.validate().is_ok() {
            return None;
        }
        let driver = template.generic_driver()?.clone();
        let config = config.sanitized();
        Some(Self {
            exercise_id,
            template,
            driver,
            config,
            smoothed_angle: None,
            last_timestamp: None,
            lost_since: None,
            paused: false,
            armed: false,
            last_valley_at: None,
            last_valley_angle: None,
            cycle: None,
            last_rep_completed_at: None,
            reps: Vec::new(),
            attempts: 0,
            ended: None,
        })
    }

    /// Active configuration.
    pub fn config(&self) -> &GenericMotionConfig {
        &self.config
    }

    /// Consumed template.
    pub fn template(&self) -> &KinematicTemplate {
        &self.template
    }

    /// Selected primary driver.
    pub fn driver(&self) -> &KinematicDriver {
        &self.driver
    }

    /// Counted repetitions with measured amplitude, duration and phase fit.
    pub fn reps(&self) -> &[GenericRepRecord] {
        &self.reps
    }

    /// Refractory window derived from the template cycle.
    fn refractory(&self) -> Duration {
        let by_cycle = Duration::from_secs_f32(
            (self.template.cycle_seconds * self.config.refractory_fraction).max(0.0),
        );
        by_cycle.max(self.config.min_refractory)
    }

    fn attempt_threshold(&self) -> f32 {
        let amplitude = self.driver.amplitude_rad.max(1e-4);
        (self.driver.valley_threshold_rad + 0.10 * amplitude)
            .min(self.driver.peak_threshold_rad - 0.05 * amplitude)
            .max(self.driver.valley_threshold_rad)
    }

    fn full_peak_threshold(&self) -> f32 {
        self.driver.valley_angle_rad
            + self.config.full_amplitude_fraction * self.driver.amplitude_rad.max(1e-4)
    }

    fn update(&mut self, timestamp: Duration, pose: Option<&Pose>) -> Vec<ExerciseEvent> {
        let mut events = Vec::new();
        if self.ended.is_some() {
            return events;
        }
        if let Some(previous) = self.last_timestamp
            && timestamp < previous
        {
            self.reset_transient_state();
            self.last_rep_completed_at = None;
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
        let Some(raw_angle) =
            driver_angle(self.driver.role, pose, self.config.visibility_threshold)
        else {
            self.handle_missing(timestamp, &mut events);
            return events;
        };
        if self.paused {
            self.paused = false;
            self.lost_since = None;
            self.reset_cycle();
            self.smoothed_angle = Some(raw_angle);
            events.push(ExerciseEvent::Resumed);
            return events;
        }
        self.lost_since = None;
        let angle = match self.smoothed_angle {
            Some(previous) => previous + self.config.smoothing * (raw_angle - previous),
            None => raw_angle,
        };
        self.smoothed_angle = Some(angle);
        self.step_angle(timestamp, angle, &mut events);
        events
    }

    fn handle_missing(&mut self, timestamp: Duration, events: &mut Vec<ExerciseEvent>) {
        self.reset_cycle();
        self.smoothed_angle = None;
        let lost_since = *self.lost_since.get_or_insert(timestamp);
        if !self.paused && timestamp.saturating_sub(lost_since) > self.config.loss_timeout {
            self.paused = true;
            events.push(ExerciseEvent::Paused {
                guidance: pause_guidance().to_string(),
            });
        }
    }

    fn reset_cycle(&mut self) {
        self.armed = false;
        self.last_valley_at = None;
        self.last_valley_angle = None;
        self.cycle = None;
    }

    fn reset_transient_state(&mut self) {
        self.reset_cycle();
        self.smoothed_angle = None;
        self.last_timestamp = None;
        self.lost_since = None;
        self.paused = false;
    }

    fn step_angle(&mut self, timestamp: Duration, angle: f32, events: &mut Vec<ExerciseEvent>) {
        let valley_threshold = self.driver.valley_threshold_rad;
        let peak_threshold = self.driver.peak_threshold_rad;
        if self.cycle.is_none() {
            if !self.armed {
                if angle <= valley_threshold {
                    self.armed = true;
                    self.last_valley_at = Some(timestamp);
                    self.last_valley_angle = Some(angle);
                }
                return;
            }
            if angle <= valley_threshold {
                self.last_valley_at = Some(timestamp);
                self.last_valley_angle = Some(angle);
                return;
            }
            if angle < self.attempt_threshold() {
                return;
            }
            let started_at = self.last_valley_at.unwrap_or(timestamp);
            let start_angle = self.last_valley_angle.unwrap_or(angle).min(angle);
            let elapsed = timestamp.saturating_sub(started_at).as_secs_f32();
            self.cycle = Some(ActiveCycle {
                started_at,
                max_angle: angle,
                peak_at: timestamp,
                samples: vec![(0.0, start_angle), (elapsed, angle)],
            });
            return;
        }

        let finish;
        {
            let cycle = self.cycle.as_mut().expect("cycle checked above");
            if angle > cycle.max_angle {
                cycle.max_angle = angle;
                cycle.peak_at = timestamp;
            }
            let elapsed = timestamp.saturating_sub(cycle.started_at).as_secs_f32();
            if cycle
                .samples
                .last()
                .is_some_and(|(last, _)| elapsed > *last)
            {
                cycle.samples.push((elapsed, angle));
            }
            finish = angle <= valley_threshold;
        }
        if !finish {
            return;
        }

        let mut completed = self.cycle.take().expect("cycle completed");
        let duration = timestamp.saturating_sub(completed.started_at);
        let cycle_elapsed = duration.as_secs_f32();
        if completed
            .samples
            .last()
            .is_none_or(|(last, _)| cycle_elapsed > *last)
        {
            completed.samples.push((cycle_elapsed, angle));
        }

        let refractory = self.refractory();
        let blocked_by_refractory = duration < refractory
            || self
                .last_rep_completed_at
                .is_some_and(|last| timestamp.saturating_sub(last) < refractory);
        let peak_reached = completed.max_angle >= peak_threshold;

        self.armed = true;
        self.last_valley_at = Some(timestamp);
        self.last_valley_angle = Some(angle);

        if blocked_by_refractory {
            // A jitter bounce that is too fast to be a real repetition.
            return;
        }

        let amplitude = self.driver.amplitude_rad.max(1e-4);
        let peak_ratio =
            ((completed.max_angle - self.driver.valley_angle_rad) / amplitude).clamp(0.0, 1.0);
        let full_peak = completed.max_angle >= self.full_peak_threshold();
        let raised = completed.peak_at.saturating_sub(completed.started_at);
        let lowered = timestamp.saturating_sub(completed.peak_at);

        if !peak_reached {
            self.attempts = self.attempts.saturating_add(1);
            events.push(ExerciseEvent::Attempt(AttemptRecord {
                index: self.attempts,
                counted: false,
                issues: [true, false, false],
                completed_at: timestamp,
            }));
            return;
        }

        let phase_alignment =
            phase_alignment(&completed.samples, duration.as_secs_f32(), &self.driver);
        let phase_issue = phase_alignment < self.config.phase_alignment_floor;
        let amplitude_issue = !full_peak;
        let fast =
            duration.as_secs_f32() < self.template.cycle_seconds * self.config.fast_cycle_fraction;
        self.attempts = self.attempts.saturating_add(1);
        events.push(ExerciseEvent::Attempt(AttemptRecord {
            index: self.attempts,
            counted: true,
            issues: [amplitude_issue, phase_issue, fast],
            completed_at: timestamp,
        }));

        let rep = GenericRepRecord {
            index: (self.reps.len() + 1).min(usize::from(u8::MAX)) as u8,
            amplitude_ratio: peak_ratio,
            duration,
            raising: raised,
            lowering: lowered,
            phase_alignment,
            fast,
        };
        events.push(ExerciseEvent::Rep(RepRecord {
            index: rep.index,
            completed_at: timestamp,
        }));
        self.reps.push(rep);
        self.last_rep_completed_at = Some(timestamp);

        if self.reps.len() as u8 >= self.config.target_reps {
            let summary = self.build_summary(SetEndReason::TargetReached);
            self.ended = Some(summary.clone());
            events.push(ExerciseEvent::SetEnded(summary));
        }
    }

    fn build_summary(&self, reason: SetEndReason) -> SetSummary {
        let count = self.reps.len();
        let reps = count.min(usize::from(u8::MAX)) as u8;
        let average_metric = |extract: &dyn Fn(&GenericRepRecord) -> f32| {
            if count == 0 {
                0.0
            } else {
                self.reps.iter().map(extract).sum::<f32>() / count as f32
            }
        };
        let amplitude = average_metric(&|rep| rep.amplitude_ratio).clamp(0.0, 1.0);
        let phase = average_metric(&|rep| rep.phase_alignment).clamp(0.0, 1.0);
        let fast_reps = self.reps.iter().filter(|rep| rep.fast).count();
        let tempo = if count == 0 {
            0.0
        } else {
            fast_reps as f32 / count as f32
        };
        let average_duration = |extract: &dyn Fn(&GenericRepRecord) -> Duration| {
            if count == 0 {
                0.0
            } else {
                self.reps
                    .iter()
                    .map(|rep| extract(rep).as_secs_f32())
                    .sum::<f32>()
                    / count as f32
            }
        };
        let raising = average_duration(&|rep| rep.raising);
        let lowering = average_duration(&|rep| rep.lowering);
        let total = raising + lowering;
        let advice = [
            if count == 0 {
                "本组还没有完成有效次数，下一次先把动作幅度做充分，再慢慢回到起始位置。".to_string()
            } else if amplitude >= 0.95 {
                format!("本组 {reps} 次动作幅度都比较充分，整体起落比较稳定。")
            } else {
                format!(
                    "本组动作幅度平均约 {:.0}%，下一次可以在舒适范围内再把动作做充分一点。",
                    amplitude * 100.0
                )
            },
            if count == 0 {
                "本组还没有足够数据观察动作贴合度；可以先跟着 3D 示范熟悉起落节奏。".to_string()
            } else if phase >= 0.75 {
                "本组动作起落和示范曲线比较贴合，继续保持稳定的节奏。".to_string()
            } else {
                "本组动作起落和示范曲线的贴合度还有一点空间，可以试着跟随示范的起落节奏。"
                    .to_string()
            },
            if count == 0 {
                "本组还没有足够数据观察节奏；下一次可以试着放慢一点，按自己的节奏完成。".to_string()
            } else if fast_reps == 0 {
                format!("本组节奏比较平稳，平均每次约 {total:.1} 秒。")
            } else {
                format!(
                    "本组有 {fast_reps} 次节奏偏快，平均每次约 {total:.1} 秒，可以试着放慢控制。"
                )
            },
        ];
        SetSummary {
            exercise_id: self.exercise_id,
            reps,
            target_reps: self.config.target_reps,
            reason,
            attempts: self.attempts,
            metrics: [
                MetricValue { value: amplitude },
                MetricValue { value: phase },
                MetricValue { value: tempo },
            ],
            average_phase_seconds: [raising, lowering],
            advice,
        }
    }
}

impl ExerciseAnalyzer for GenericMotionAnalyzer {
    fn spec(&self) -> &'static crate::ExerciseSpec {
        &crate::CUSTOM_EXERCISE_SPEC
    }

    fn exercise_id(&self) -> ExerciseId {
        self.exercise_id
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
        self.reset_cycle();
        self.smoothed_angle = None;
        summary
    }

    fn interrupt(&mut self) {
        if self.ended.is_some() {
            return;
        }
        self.reset_transient_state();
    }

    fn reset_set(&mut self) {
        self.reps.clear();
        self.attempts = 0;
        self.ended = None;
        self.last_rep_completed_at = None;
        self.reset_transient_state();
    }

    fn counted_reps(&self) -> u8 {
        self.reps.len().min(usize::from(u8::MAX)) as u8
    }

    fn attempts(&self) -> u32 {
        self.attempts
    }

    fn amplitude(&self) -> f32 {
        let Some(angle) = self.smoothed_angle else {
            return 0.0;
        };
        let amplitude = self.driver.amplitude_rad.max(1e-4);
        ((angle - self.driver.valley_angle_rad) / amplitude).clamp(0.0, 1.0)
    }

    fn visibility_threshold(&self) -> f32 {
        self.config.visibility_threshold
    }

    fn body_visible(&self, pose: &Pose) -> bool {
        driver_angle(self.driver.role, pose, self.config.visibility_threshold).is_some()
    }
}

/// Creates the generic camera analyzer for one custom exercise template.
/// Returns `None` when the template has no usable, discriminative driver.
pub fn create_analyzer(
    exercise_id: ExerciseId,
    template: KinematicTemplate,
    target_reps: u8,
) -> Option<Box<dyn ExerciseAnalyzer>> {
    Some(Box::new(GenericMotionAnalyzer::new(
        exercise_id,
        template,
        GenericMotionConfig::default().with_target_reps(target_reps),
    )?))
}

/// The single guidance line emitted when counting pauses.
pub fn pause_guidance() -> &'static str {
    "计数已暂停：请退后半步，让全身保持在画面内。"
}

fn required_keypoints(role: BoneRole) -> Option<&'static [KeypointKind]> {
    Some(match role {
        BoneRole::Hips | BoneRole::Spine | BoneRole::Chest => TORSO_POINTS,
        BoneRole::Neck | BoneRole::Head => HEAD_POINTS,
        BoneRole::LeftUpperArm => LEFT_UPPER_ARM_POINTS,
        BoneRole::RightUpperArm => RIGHT_UPPER_ARM_POINTS,
        BoneRole::LeftForeArm => LEFT_FOREARM_POINTS,
        BoneRole::RightForeArm => RIGHT_FOREARM_POINTS,
        BoneRole::LeftThigh => LEFT_THIGH_POINTS,
        BoneRole::RightThigh => RIGHT_THIGH_POINTS,
        BoneRole::LeftShin => LEFT_SHIN_POINTS,
        BoneRole::RightShin => RIGHT_SHIN_POINTS,
        _ => return None,
    })
}

fn visible(pose: &Pose, kind: KeypointKind, threshold: f32) -> Option<Keypoint> {
    let point = pose.get(kind);
    (point.confidence >= threshold && point.x.is_finite() && point.y.is_finite()).then_some(point)
}

/// Absolute angle from the downward rest direction for limb segments.
fn down_angle(start: Keypoint, end: Keypoint) -> Option<f32> {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    if dx.abs() < 1e-6 && dy.abs() < 1e-6 {
        return None;
    }
    let angle = dx.abs().atan2(dy);
    angle.is_finite().then_some(angle)
}

/// Absolute angle from the upward rest direction for torso/head segments.
fn up_angle(lower: Keypoint, upper: Keypoint) -> Option<f32> {
    let dx = upper.x - lower.x;
    let dy = upper.y - lower.y;
    if dx.abs() < 1e-6 && dy.abs() < 1e-6 {
        return None;
    }
    let angle = dx.abs().atan2(-dy);
    angle.is_finite().then_some(angle)
}

fn midpoint(
    pose: &Pose,
    left: KeypointKind,
    right: KeypointKind,
    threshold: f32,
) -> Option<Keypoint> {
    let left = visible(pose, left, threshold)?;
    let right = visible(pose, right, threshold)?;
    Some(left.midpoint(right))
}

fn driver_angle(role: BoneRole, pose: &Pose, threshold: f32) -> Option<f32> {
    let required = required_keypoints(role)?;
    if required
        .iter()
        .any(|kind| visible(pose, *kind, threshold).is_none())
    {
        return None;
    }
    match role {
        BoneRole::Hips | BoneRole::Spine | BoneRole::Chest => {
            let hips = midpoint(
                pose,
                KeypointKind::LeftHip,
                KeypointKind::RightHip,
                threshold,
            )?;
            let shoulders = midpoint(
                pose,
                KeypointKind::LeftShoulder,
                KeypointKind::RightShoulder,
                threshold,
            )?;
            up_angle(hips, shoulders)
        }
        BoneRole::Neck | BoneRole::Head => {
            let shoulders = midpoint(
                pose,
                KeypointKind::LeftShoulder,
                KeypointKind::RightShoulder,
                threshold,
            )?;
            let nose = visible(pose, KeypointKind::Nose, threshold)?;
            up_angle(shoulders, nose)
        }
        BoneRole::LeftUpperArm => down_angle(
            visible(pose, KeypointKind::LeftShoulder, threshold)?,
            visible(pose, KeypointKind::LeftElbow, threshold)?,
        ),
        BoneRole::RightUpperArm => down_angle(
            visible(pose, KeypointKind::RightShoulder, threshold)?,
            visible(pose, KeypointKind::RightElbow, threshold)?,
        ),
        BoneRole::LeftForeArm => down_angle(
            visible(pose, KeypointKind::LeftElbow, threshold)?,
            visible(pose, KeypointKind::LeftWrist, threshold)?,
        ),
        BoneRole::RightForeArm => down_angle(
            visible(pose, KeypointKind::RightElbow, threshold)?,
            visible(pose, KeypointKind::RightWrist, threshold)?,
        ),
        BoneRole::LeftThigh => down_angle(
            visible(pose, KeypointKind::LeftHip, threshold)?,
            visible(pose, KeypointKind::LeftKnee, threshold)?,
        ),
        BoneRole::RightThigh => down_angle(
            visible(pose, KeypointKind::RightHip, threshold)?,
            visible(pose, KeypointKind::RightKnee, threshold)?,
        ),
        BoneRole::LeftShin => down_angle(
            visible(pose, KeypointKind::LeftKnee, threshold)?,
            visible(pose, KeypointKind::LeftAnkle, threshold)?,
        ),
        BoneRole::RightShin => down_angle(
            visible(pose, KeypointKind::RightKnee, threshold)?,
            visible(pose, KeypointKind::RightAnkle, threshold)?,
        ),
        _ => None,
    }
}

/// Lightweight DTW alignment between one observed cycle and the template's
/// normalized phase reference curve. Returns `1.0` for an exact shape match.
fn phase_alignment(samples: &[(f32, f32)], duration_seconds: f32, driver: &KinematicDriver) -> f32 {
    let count = driver.reference_curve.len().max(2);
    let amplitude = driver.amplitude_rad.max(1e-4);
    let observed = resample_normalized(samples, duration_seconds, count, driver, amplitude);
    let reference: Vec<f32> = driver
        .reference_curve
        .iter()
        .map(|value| ((value - driver.valley_angle_rad) / amplitude).clamp(0.0, 1.0))
        .collect();
    if observed.len() < 2 || reference.len() < 2 {
        return 0.0;
    }
    let n = observed.len().min(reference.len());
    let mut previous = vec![f32::INFINITY; n];
    let mut current = vec![f32::INFINITY; n];
    for (i, observed_value) in observed.iter().take(n).enumerate() {
        for (j, reference_value) in reference.iter().take(n).enumerate() {
            let cost = (*observed_value - *reference_value).abs();
            let best = if i == 0 && j == 0 {
                0.0
            } else {
                let from_up = if i > 0 { previous[j] } else { f32::INFINITY };
                let from_left = if j > 0 { current[j - 1] } else { f32::INFINITY };
                let from_diagonal = if i > 0 && j > 0 {
                    previous[j - 1]
                } else {
                    f32::INFINITY
                };
                from_up.min(from_left).min(from_diagonal)
            };
            current[j] = cost + best;
        }
        std::mem::swap(&mut previous, &mut current);
        current.fill(f32::INFINITY);
    }
    let error = (previous[n - 1] / n as f32).clamp(0.0, 1.0);
    if error.is_finite() {
        (1.0 - error).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn resample_normalized(
    samples: &[(f32, f32)],
    duration_seconds: f32,
    count: usize,
    driver: &KinematicDriver,
    amplitude: f32,
) -> Vec<f32> {
    if samples.is_empty() || duration_seconds <= 1e-6 {
        return Vec::new();
    }
    let mut result = Vec::with_capacity(count);
    for index in 0..count {
        let target = duration_seconds * index as f32 / (count - 1) as f32;
        let angle = interpolate_angle(samples, target);
        result.push(((angle - driver.valley_angle_rad) / amplitude).clamp(0.0, 1.0));
    }
    result
}

fn interpolate_angle(samples: &[(f32, f32)], target: f32) -> f32 {
    if target <= samples[0].0 {
        return samples[0].1;
    }
    for pair in samples.windows(2) {
        let (t0, a0) = pair[0];
        let (t1, a1) = pair[1];
        if target <= t1 {
            if t1 - t0 <= 1e-6 {
                return a1;
            }
            let alpha = ((target - t0) / (t1 - t0)).clamp(0.0, 1.0);
            return a0 + (a1 - a0) * alpha;
        }
    }
    samples.last().map_or(0.0, |(_, angle)| *angle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_motion::clip::{KinematicDriver, PHASE_SAMPLE_COUNT};

    fn custom_id() -> ExerciseId {
        ExerciseId::custom("demo_move").expect("valid custom id")
    }

    fn template(cycle_seconds: f32, amplitude: f32) -> KinematicTemplate {
        let valley = 0.20_f32;
        let peak = valley + amplitude;
        let reference_curve = (0..PHASE_SAMPLE_COUNT)
            .map(|index| {
                let phase = index as f32 / (PHASE_SAMPLE_COUNT - 1) as f32;
                valley + amplitude * 0.5 * (1.0 - (std::f32::consts::TAU * phase).cos())
            })
            .collect();
        KinematicTemplate {
            cycle_seconds,
            phase_sample_count: PHASE_SAMPLE_COUNT,
            drivers: vec![KinematicDriver {
                role: BoneRole::LeftUpperArm,
                amplitude_rad: amplitude,
                peak_angle_rad: peak,
                valley_angle_rad: valley,
                peak_threshold_rad: valley + 0.75 * amplitude,
                valley_threshold_rad: valley + 0.25 * amplitude,
                reference_curve,
            }],
        }
    }

    fn standing_pose(angle: f32, confidence: f32, noise: f32) -> Pose {
        let mut pose = Pose::default();
        let set = |pose: &mut Pose, kind: KeypointKind, x: f32, y: f32| {
            pose.set(kind, Keypoint::new(x, y, confidence));
        };
        set(&mut pose, KeypointKind::Nose, 0.50, 0.12);
        set(&mut pose, KeypointKind::LeftShoulder, 0.40, 0.30);
        set(&mut pose, KeypointKind::RightShoulder, 0.60, 0.30);
        set(&mut pose, KeypointKind::LeftElbow, 0.40, 0.50);
        set(&mut pose, KeypointKind::RightElbow, 0.60, 0.50);
        set(&mut pose, KeypointKind::LeftWrist, 0.40, 0.68);
        set(&mut pose, KeypointKind::RightWrist, 0.60, 0.68);
        set(&mut pose, KeypointKind::LeftHip, 0.44, 0.50);
        set(&mut pose, KeypointKind::RightHip, 0.56, 0.50);
        set(&mut pose, KeypointKind::LeftKnee, 0.43, 0.72);
        set(&mut pose, KeypointKind::RightKnee, 0.57, 0.72);
        set(&mut pose, KeypointKind::LeftAnkle, 0.42, 0.94);
        set(&mut pose, KeypointKind::RightAnkle, 0.58, 0.94);
        let shoulder = pose.get(KeypointKind::LeftShoulder);
        let length = 0.20;
        let jitter = noise;
        let elbow = Keypoint::new(
            shoulder.x + (angle + jitter).sin() * length,
            shoulder.y + (angle + jitter).cos() * length,
            confidence,
        );
        pose.set(KeypointKind::LeftElbow, elbow);
        pose
    }

    fn drive_reps(
        analyzer: &mut GenericMotionAnalyzer,
        reps: usize,
        cycle_seconds: f32,
        amplitude_scale: f32,
        noise_amplitude: f32,
    ) -> Vec<ExerciseEvent> {
        let driver = analyzer.driver().clone();
        let cycle_amp = driver.amplitude_rad * amplitude_scale;
        let mut events = Vec::new();
        let dt = Duration::from_millis(33);
        let frames_per_cycle = ((cycle_seconds / 0.033).round() as usize).max(4);
        let mut timestamp = Duration::ZERO;
        // Start with two frames at the valley so the state machine is armed.
        for _ in 0..2 {
            events.extend(analyzer.push_frame(
                timestamp,
                Some(&standing_pose(
                    driver.valley_angle_rad,
                    0.95,
                    noise_amplitude,
                )),
            ));
            timestamp += dt;
        }
        for _ in 0..reps {
            for frame in 1..=frames_per_cycle {
                let phase = frame as f32 / frames_per_cycle as f32;
                let angle = driver.valley_angle_rad
                    + cycle_amp * 0.5 * (1.0 - (std::f32::consts::TAU * phase).cos())
                    + noise_amplitude * ((frame as f32 * 1.37).sin());
                events
                    .extend(analyzer.push_frame(timestamp, Some(&standing_pose(angle, 0.95, 0.0))));
                timestamp += dt;
            }
        }
        for _ in 0..2 {
            events.extend(analyzer.push_frame(
                timestamp,
                Some(&standing_pose(
                    driver.valley_angle_rad,
                    0.95,
                    noise_amplitude,
                )),
            ));
            timestamp += dt;
        }
        events
    }

    #[test]
    fn standard_five_rep_stream_counts_exactly_five() {
        let template = template(2.0, 1.3);
        assert!(template.is_generic_usable());
        let mut analyzer = GenericMotionAnalyzer::new(
            custom_id(),
            template,
            GenericMotionConfig::default().with_target_reps(10),
        )
        .expect("usable template");
        let events = drive_reps(&mut analyzer, 5, 2.0, 1.0, 0.0);
        assert_eq!(analyzer.counted_reps(), 5);
        assert_eq!(analyzer.attempts(), 5);
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, ExerciseEvent::Rep(_)))
                .count(),
            5
        );
        let summary = analyzer.finish_set();
        assert_eq!(summary.exercise_id, custom_id());
        assert_eq!(summary.reps, 5);
        assert!(summary.metrics[0].value > 0.95, "{:?}", summary.metrics);
        let rep = analyzer.reps()[0].clone();
        assert!(summary.metrics[2].value == 0.0, "{:?}", summary.metrics);
        assert!(summary.average_phase_seconds[0] > 0.0);
        assert!(summary.average_phase_seconds[1] > 0.0);
        assert!(rep.amplitude_ratio > 0.95);
        assert!(!rep.fast);
        for line in &summary.advice {
            for banned in [
                "标准",
                "错误",
                "不达标",
                "诊断",
                "治疗",
                "处方",
                "医疗",
                "评分",
            ] {
                assert!(!line.contains(banned), "{line:?} contains {banned}");
            }
        }
    }

    #[test]
    fn slow_reps_count_without_a_tempo_hint() {
        let template = template(2.0, 1.3);
        let mut analyzer = GenericMotionAnalyzer::new(
            custom_id(),
            template,
            GenericMotionConfig::default().with_target_reps(10),
        )
        .unwrap();
        let events = drive_reps(&mut analyzer, 3, 3.2, 1.0, 0.0);
        assert_eq!(analyzer.counted_reps(), 3);
        assert!(events.iter().all(|event| match event {
            ExerciseEvent::Attempt(attempt) => !attempt.issues[2],
            _ => true,
        }));
        assert_eq!(analyzer.finish_set().metrics[2].value, 0.0);
    }

    #[test]
    fn fast_reps_still_count_and_flag_the_tempo_hint() {
        let template = template(2.0, 1.3);
        let mut analyzer = GenericMotionAnalyzer::new(
            custom_id(),
            template,
            GenericMotionConfig::default().with_target_reps(10),
        )
        .unwrap();
        let events = drive_reps(&mut analyzer, 4, 0.9, 1.0, 0.0);
        assert_eq!(analyzer.counted_reps(), 4);
        let flagged = events
            .iter()
            .filter(|event| {
                matches!(event, ExerciseEvent::Attempt(attempt) if attempt.counted && attempt.issues[2])
            })
            .count();
        assert_eq!(flagged, 4);
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 4);
        assert_eq!(summary.metrics[2].value, 1.0);
        assert!(summary.advice[2].contains("节奏偏快"));
    }

    #[test]
    fn shallow_half_reps_are_not_counted_and_flag_amplitude() {
        let template = template(2.0, 1.3);
        let mut analyzer = GenericMotionAnalyzer::new(
            custom_id(),
            template,
            GenericMotionConfig::default().with_target_reps(10),
        )
        .unwrap();
        let events = drive_reps(&mut analyzer, 3, 2.0, 0.45, 0.0);
        assert_eq!(analyzer.counted_reps(), 0);
        assert_eq!(analyzer.attempts(), 3);
        assert_eq!(
            events
                .iter()
                .filter(|event| {
                    matches!(event, ExerciseEvent::Attempt(attempt) if !attempt.counted && attempt.issues[0])
                })
                .count(),
            3
        );
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 0);
        assert!(summary.advice[0].contains("幅度"));
    }

    #[test]
    fn noise_and_short_occlusions_never_add_false_reps_or_panic() {
        let template = template(2.0, 1.3);
        let mut analyzer = GenericMotionAnalyzer::new(
            custom_id(),
            template,
            GenericMotionConfig::default().with_target_reps(10),
        )
        .unwrap();
        let driver = analyzer.driver().clone();
        let mut timestamp = Duration::ZERO;
        let dt = Duration::from_millis(33);
        let mut state = 123_456_789_u32;
        let mut next_noise = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let unit = (state >> 8) as f32 / 16_777_216.0;
            (unit - 0.5) * 0.24
        };
        // Three complete cycles with random noise and short occlusion gaps
        // between cycles (never during the peak).
        for _ in 0..2 {
            analyzer.push_frame(
                timestamp,
                Some(&standing_pose(driver.valley_angle_rad, 0.95, 0.0)),
            );
            timestamp += dt;
        }
        for _ in 0..3 {
            let frames = 60;
            for frame in 1..=frames {
                let phase = frame as f32 / frames as f32;
                let clean = driver.valley_angle_rad
                    + driver.amplitude_rad * 0.5 * (1.0 - (std::f32::consts::TAU * phase).cos());
                let angle = clean + next_noise();
                analyzer.push_frame(timestamp, Some(&standing_pose(angle, 0.95, 0.0)));
                timestamp += dt;
            }
            // A few missing/low-confidence frames at the valley.
            for _ in 0..3 {
                analyzer.push_frame(timestamp, None);
                timestamp += dt;
            }
            let low_confidence = standing_pose(driver.valley_angle_rad, 0.05, 0.0);
            analyzer.push_frame(timestamp, Some(&low_confidence));
            timestamp += dt;
        }
        let counted = analyzer.counted_reps();
        assert!(
            counted <= 3,
            "occlusion gaps must not invent reps: {counted}"
        );
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, counted);
        assert!(
            summary
                .metrics
                .iter()
                .all(|metric| metric.value.is_finite())
        );
    }

    #[test]
    fn empty_flat_or_short_templates_are_rejected() {
        let empty = KinematicTemplate {
            cycle_seconds: 2.0,
            phase_sample_count: PHASE_SAMPLE_COUNT,
            drivers: Vec::new(),
        };
        assert!(!empty.is_generic_usable());
        assert!(
            GenericMotionAnalyzer::new(custom_id(), empty, GenericMotionConfig::default())
                .is_none()
        );

        let mut weak = template(2.0, 0.15);
        weak.drivers[0].amplitude_rad = 0.15;
        assert!(!weak.is_generic_usable());
        assert!(
            GenericMotionAnalyzer::new(custom_id(), weak, GenericMotionConfig::default()).is_none()
        );

        let mut invalid_cycle = template(2.0, 1.3);
        invalid_cycle.cycle_seconds = 0.05;
        assert!(!invalid_cycle.is_generic_usable());
    }

    #[test]
    fn a_long_keypoint_loss_pauses_once_and_resumes_without_backfill() {
        let template = template(2.0, 1.3);
        let mut analyzer = GenericMotionAnalyzer::new(
            custom_id(),
            template,
            GenericMotionConfig::default().with_target_reps(10),
        )
        .unwrap();
        let mut events = Vec::new();
        for millis in (0..=2_400).step_by(100) {
            events.extend(analyzer.push_frame(Duration::from_millis(millis), None));
        }
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, ExerciseEvent::Paused { .. }))
                .count(),
            1
        );
        let events = analyzer.push_frame(
            Duration::from_millis(2_500),
            Some(&standing_pose(0.20, 0.95, 0.0)),
        );
        assert!(events.contains(&ExerciseEvent::Resumed));
        assert_eq!(analyzer.counted_reps(), 0);
    }
}

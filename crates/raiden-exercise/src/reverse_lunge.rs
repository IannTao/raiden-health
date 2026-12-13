//! Deterministic reverse-lunge rep counting and set summaries.
//!
//! This is the reverse-lunge sibling of [`raiden_squat::SquatAnalyzer`] and
//! [`crate::standing_press::StandingPressAnalyzer`]: the only inputs are a
//! frame timestamp and an optional COCO-17 [`Pose`]. No system clock, random
//! source or render frame rate is read, so replaying the same keypoint
//! sequence always produces the same events.
//!
//! One counted rep is one complete reverse lunge: from standing, step one leg
//! back, lower the hips until the front leg is deeply bent, and come back up to
//! standing. A cycle that never lowers enough, never shows one leg trailing
//! behind the other, or is too short is recorded as an attempt but not counted.
//!
//! The three headline metrics are defined by
//! [`raiden_exercise::REVERSE_LUNGE_SPEC`]:
//!
//! 1. 前腿屈膝深度 (higher is better) — hip descent of each counted rep,
//!    measured in standing hip-to-knee spans. The V1 front / front-oblique
//!    camera cannot see the sagittal knee angle directly, so the front-leg
//!    bend is read through the hip descent it produces (ADR-0009);
//! 2. 前膝内扣倾向 (lower is better) — share of counted reps whose front knee
//!    kept drifting towards the body midline during the last part of the
//!    descent, measured in shoulder widths. The first part of the descent is
//!    excluded because the front knee travels forward there, which a
//!    front-oblique projection turns into an apparent sideways motion;
//! 3. 下-上节奏 (lower is better) — share of counted reps whose descent was
//!    shorter than the comfortable tempo.
//!
//! Everything is normalised (hip-to-knee spans, shoulder widths), so the rules
//! do not depend on camera resolution or how far away the user stands. Torso
//! lean, the height of the rear knee off the floor and the actual step
//! direction are not observable from the supported camera positions; the
//! exercise detail page declares that (ADR-0009).

use std::time::Duration;

use raiden_pose::keypoint::{KeypointKind, Pose};

use crate::{
    AttemptRecord, ExerciseAnalyzer, ExerciseEvent, ExerciseId, MetricValue, RepRecord,
    SetEndReason, SetSummary,
};

/// Smallest allowed target rep count for the reverse lunge (product range
/// 8–12).
pub const MIN_TARGET_REPS: u8 = 8;
/// Largest allowed target rep count for the reverse lunge (product range
/// 8–12).
pub const MAX_TARGET_REPS: u8 = 12;
/// Default target rep count.
pub const DEFAULT_TARGET_REPS: u8 = 10;

/// Keypoints the lunge analyzer must see: both shoulders (only for the
/// shoulder-width scale), both hips, knees and ankles. The whole lower body is
/// needed, so this is the same full-body set the station self-check uses.
const LUNGE_KEYPOINTS: [KeypointKind; 8] = [
    KeypointKind::LeftShoulder,
    KeypointKind::RightShoulder,
    KeypointKind::LeftHip,
    KeypointKind::RightHip,
    KeypointKind::LeftKnee,
    KeypointKind::RightKnee,
    KeypointKind::LeftAnkle,
    KeypointKind::RightAnkle,
];

/// All thresholds used by the reverse-lunge analyzer, in one reviewable place.
///
/// Depths are hip descents in standing hip-to-knee spans (`0.0` standing,
/// `1.0` the hips dropped by the whole standing thigh length). Lateral
/// distances are shoulder widths. Nothing depends on the camera resolution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReverseLungeConfig {
    /// Minimum SimCC confidence for a required keypoint to count as visible.
    pub visibility_threshold: f32,
    /// Required-keypoint loss longer than this pauses counting and emits one
    /// station guidance event.
    pub loss_timeout: Duration,
    /// Hip descent that starts a rep.
    pub descend_depth: f32,
    /// Hip descent at or below this value counts as standing again.
    pub stand_depth: f32,
    /// Lowest hip descent that may count as an effective rep; shallower
    /// attempts are recorded but not counted.
    pub min_rep_depth: f32,
    /// How far the hips must rise from the lowest point before the rep enters
    /// the ascent phase. Two consecutive frames must agree.
    pub bottom_rise: f32,
    /// A counted rep must last at least this long.
    pub min_rep_duration: Duration,
    /// Minimum time standing tall before the next rep can start.
    pub min_standing_gap: Duration,
    /// Exponential smoothing factor for the hip height (0..=1).
    pub smoothing: f32,
    /// Target reps in one set, clamped to [`MIN_TARGET_REPS`]..[`MAX_TARGET_REPS`].
    pub target_reps: u8,
    /// A rep reaching this hip descent is reported as fully bent.
    pub depth_good: f32,
    /// Descent shorter than this is reported as too fast.
    pub fast_descent: Duration,
    /// Smallest knee-height difference, in shoulder widths, that proves one
    /// leg is trailing behind the other. A symmetric squat never reaches it.
    pub stance_asymmetry: f32,
    /// Fraction of the rep's deepest point above which the knee-height
    /// difference is sampled.
    pub stance_gate: f32,
    /// Fraction of the rep's deepest point at which the front-knee midline
    /// offset is sampled as the reference for the inward drift.
    pub valgus_mid_gate: f32,
    /// Fraction of the rep's deepest point above which the front-knee inward
    /// drift is measured (the bottom window).
    pub valgus_bottom_gate: f32,
    /// Inward drift, in shoulder widths, that counts as a knee-inward tendency.
    pub valgus_drift: f32,
}

impl Default for ReverseLungeConfig {
    fn default() -> Self {
        Self {
            visibility_threshold: 0.30,
            loss_timeout: Duration::from_millis(2_000),
            descend_depth: 0.18,
            stand_depth: 0.10,
            min_rep_depth: 0.30,
            bottom_rise: 0.045,
            min_rep_duration: Duration::from_millis(300),
            min_standing_gap: Duration::from_millis(150),
            smoothing: 0.45,
            target_reps: DEFAULT_TARGET_REPS,
            depth_good: 0.55,
            fast_descent: Duration::from_millis(800),
            stance_asymmetry: 0.60,
            stance_gate: 0.50,
            valgus_mid_gate: 0.60,
            valgus_bottom_gate: 0.90,
            valgus_drift: 0.18,
        }
    }
}

impl ReverseLungeConfig {
    /// Sets the target and clamps it to the product range 8..=12.
    pub fn with_target_reps(mut self, target: u8) -> Self {
        self.target_reps = target.clamp(MIN_TARGET_REPS, MAX_TARGET_REPS);
        self
    }

    fn sanitized(self) -> Self {
        let mut config = self;
        config.target_reps = config.target_reps.clamp(MIN_TARGET_REPS, MAX_TARGET_REPS);
        config.descend_depth = config.descend_depth.max(0.01);
        config.stand_depth = config.stand_depth.clamp(0.0, config.descend_depth - 0.001);
        config.min_rep_depth = config.min_rep_depth.max(config.descend_depth);
        config.bottom_rise = config.bottom_rise.max(0.001);
        config.smoothing = config.smoothing.clamp(0.0, 1.0);
        config.depth_good = config.depth_good.clamp(0.0, 2.0);
        config.fast_descent = config.fast_descent.max(config.min_rep_duration);
        config.stance_asymmetry = config.stance_asymmetry.max(0.01);
        config.stance_gate = config.stance_gate.clamp(0.0, 1.0);
        config.valgus_mid_gate = config.valgus_mid_gate.clamp(0.0, 0.99);
        config.valgus_bottom_gate = config
            .valgus_bottom_gate
            .clamp(config.valgus_mid_gate + 0.001, 1.0);
        config.valgus_drift = config.valgus_drift.max(0.01);
        config
    }
}

/// One frame of pose geometry sampled inside a rep.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample {
    /// Hip descent at this frame.
    depth: f32,
    /// Front-knee midline offset in shoulder widths (positive = outside).
    medial: f32,
    /// Knee-height difference in shoulder widths.
    stance: f32,
}

/// A rep that is still in progress.
#[derive(Debug, Clone)]
struct ActiveRep {
    /// Timestamp of the last standing frame before the descent.
    started_at: Duration,
    /// Deepest hip descent so far.
    max_depth: f32,
    /// Timestamp of the deepest hip descent so far.
    max_depth_at: Duration,
    /// Consecutive frames the hips rose from the deepest point.
    rise_frames: u8,
    /// Per-frame samples, used for the stance and knee-inward measurements.
    samples: Vec<Sample>,
}

/// The three phases of one reverse-lunge cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Standing tall, waiting for the next descent.
    Standing,
    /// Hips are moving down after crossing the descend threshold.
    Descending,
    /// The lowest point was passed and the hips are moving back up.
    Ascending,
}

/// One counted rep, lunge-specific detail.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LungeRep {
    /// Deepest hip descent of the rep.
    max_depth: f32,
    /// Front-knee inward drift during the bottom part of the rep.
    inward_drift: f32,
    /// Time from the last standing frame to the lowest point.
    lowering: Duration,
    /// Time from the lowest point back to standing.
    raising: Duration,
}

/// Deterministic reverse-lunge rep counter and set summariser.
#[derive(Debug, Clone)]
pub struct ReverseLungeAnalyzer {
    config: ReverseLungeConfig,
    phase: Phase,
    active: Option<ActiveRep>,
    baseline: Option<Baseline>,
    smoothed_hip_y: Option<f32>,
    last_timestamp: Option<Duration>,
    lost_since: Option<Duration>,
    paused: bool,
    standing_since: Option<Duration>,
    last_standing_at: Option<Duration>,
    /// After a counting pause the next rep must start from standing again, so
    /// the interrupted half-cycle is never counted as a short rep.
    resume_needs_standing: bool,
    last_depth: f32,
    reps: Vec<LungeRep>,
    attempts: u32,
    ended: Option<SetSummary>,
}

#[derive(Debug, Clone, Copy)]
struct Baseline {
    /// Smoothed standing hip height.
    standing_hip_y: f32,
    /// Standing hip-to-knee vertical span, the depth unit.
    hip_knee_span: f32,
}

impl Default for ReverseLungeAnalyzer {
    fn default() -> Self {
        Self::new(ReverseLungeConfig::default())
    }
}

impl ReverseLungeAnalyzer {
    /// Creates an analyzer with `config`, sanitised and target-clamped.
    pub fn new(config: ReverseLungeConfig) -> Self {
        let config = config.sanitized();
        Self {
            config,
            phase: Phase::Standing,
            active: None,
            baseline: None,
            smoothed_hip_y: None,
            last_timestamp: None,
            lost_since: None,
            paused: false,
            standing_since: None,
            last_standing_at: None,
            resume_needs_standing: false,
            last_depth: 0.0,
            reps: Vec::new(),
            attempts: 0,
            ended: None,
        }
    }

    /// Active configuration.
    pub fn config(&self) -> &ReverseLungeConfig {
        &self.config
    }

    /// Headline metric ratios from the counted reps so far.
    pub fn metric_values(&self) -> [f32; 3] {
        let reps = self.reps.len() as u8;
        let count = |predicate: &dyn Fn(&LungeRep) -> bool| {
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
            count(&|rep| rep.max_depth >= self.config.depth_good),
            count(&|rep| rep.inward_drift >= self.config.valgus_drift),
            count(&|rep| rep.lowering < self.config.fast_descent),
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
            self.phase = Phase::Standing;
            self.active = None;
            self.smoothed_hip_y = None;
            self.last_depth = 0.0;
            self.standing_since = Some(timestamp);
            self.last_standing_at = Some(timestamp);
            self.resume_needs_standing = true;
            events.push(ExerciseEvent::Resumed);
            return events;
        }
        self.lost_since = None;

        let hip_y = hip_center_y(pose);
        let hip_knee_span = knee_center_y(pose) - hip_y;
        if !hip_knee_span.is_finite() || hip_knee_span <= 0.02 {
            // The pose is visible but the hip/knee ordering is unusable. Treat
            // it like a short loss without emitting guidance.
            self.handle_missing(timestamp, &mut events);
            return events;
        }

        self.smoothed_hip_y = Some(match self.smoothed_hip_y {
            Some(previous) => previous + (hip_y - previous) * self.config.smoothing,
            None => hip_y,
        });
        let smoothed_hip_y = self.smoothed_hip_y.unwrap_or(hip_y);

        let Some(baseline) = self.baseline else {
            self.baseline = Some(Baseline {
                standing_hip_y: smoothed_hip_y,
                hip_knee_span,
            });
            self.standing_since = Some(timestamp);
            self.last_standing_at = Some(timestamp);
            return events;
        };
        let depth =
            ((smoothed_hip_y - baseline.standing_hip_y) / baseline.hip_knee_span).clamp(-0.5, 2.5);
        self.last_depth = depth;

        if depth <= self.config.stand_depth {
            self.last_standing_at = Some(timestamp);
            self.resume_needs_standing = false;
            if self.standing_since.is_none() {
                self.standing_since = Some(timestamp);
            }
        }

        match self.phase {
            Phase::Standing => {
                let standing_long_enough = self.standing_since.is_none_or(|since| {
                    timestamp.saturating_sub(since) >= self.config.min_standing_gap
                });
                if depth >= self.config.descend_depth
                    && standing_long_enough
                    && !self.resume_needs_standing
                {
                    let started_at = self.last_standing_at.unwrap_or(timestamp);
                    self.active = Some(ActiveRep {
                        started_at,
                        max_depth: depth,
                        max_depth_at: timestamp,
                        rise_frames: 0,
                        samples: Vec::new(),
                    });
                    self.phase = Phase::Descending;
                    self.standing_since = None;
                }
            }
            Phase::Descending | Phase::Ascending => {
                let Some(active) = self.active.take() else {
                    self.phase = Phase::Standing;
                    return events;
                };
                let mut active = active;
                if depth >= active.max_depth {
                    active.max_depth = depth;
                    active.max_depth_at = timestamp;
                    active.rise_frames = 0;
                } else if depth <= active.max_depth - self.config.bottom_rise {
                    active.rise_frames = active.rise_frames.saturating_add(1);
                }
                if let Some(sample) = self.sample(pose, depth) {
                    active.samples.push(sample);
                }

                if self.phase == Phase::Descending
                    && active.rise_frames >= 2
                    && active.max_depth >= self.config.min_rep_depth
                {
                    self.active = Some(active);
                    self.phase = Phase::Ascending;
                    return events;
                }
                if depth <= self.config.stand_depth {
                    self.phase = Phase::Standing;
                    self.standing_since = Some(timestamp);
                    self.last_standing_at = Some(timestamp);
                    self.finish_rep(timestamp, active, &mut events);
                    return events;
                }
                self.active = Some(active);
            }
        }

        events
    }

    /// One frame's stance and knee-offset geometry, or `None` when the two
    /// knees/ankles cannot be told apart (close-up, crossed legs).
    fn sample(&self, pose: &Pose, depth: f32) -> Option<Sample> {
        let width = pose
            .get(KeypointKind::LeftShoulder)
            .distance(pose.get(KeypointKind::RightShoulder))
            .max(0.02);
        let left_ankle = pose.get(KeypointKind::LeftAnkle);
        let right_ankle = pose.get(KeypointKind::RightAnkle);
        let (front_hip, front_knee) = if left_ankle.y >= right_ankle.y {
            (
                pose.get(KeypointKind::LeftHip),
                pose.get(KeypointKind::LeftKnee),
            )
        } else {
            (
                pose.get(KeypointKind::RightHip),
                pose.get(KeypointKind::RightKnee),
            )
        };
        let midline =
            (pose.get(KeypointKind::LeftHip).x + pose.get(KeypointKind::RightHip).x) * 0.5;
        let side = if front_hip.x >= midline { 1.0 } else { -1.0 };
        let medial = (midline - front_knee.x) * side / width;
        let stance = (pose.get(KeypointKind::LeftKnee).y - pose.get(KeypointKind::RightKnee).y)
            .abs()
            / width;
        Some(Sample {
            depth,
            medial,
            stance,
        })
    }

    fn finish_rep(
        &mut self,
        timestamp: Duration,
        active: ActiveRep,
        events: &mut Vec<ExerciseEvent>,
    ) {
        let duration = timestamp.saturating_sub(active.started_at);
        let stance = max_stance(&active.samples, active.max_depth, self.config.stance_gate);
        let drift = inward_drift(&active.samples, active.max_depth, &self.config);
        let lunge = stance >= self.config.stance_asymmetry;
        let counted = active.max_depth >= self.config.min_rep_depth
            && duration >= self.config.min_rep_duration
            && lunge;

        self.attempts = self.attempts.saturating_add(1);
        events.push(ExerciseEvent::Attempt(AttemptRecord {
            index: self.attempts,
            counted,
            issues: [
                active.max_depth < self.config.depth_good,
                counted && drift >= self.config.valgus_drift,
                counted
                    && active.max_depth_at.saturating_sub(active.started_at)
                        < self.config.fast_descent,
            ],
            completed_at: timestamp,
        }));

        if !counted {
            return;
        }

        let rep = LungeRep {
            max_depth: active.max_depth,
            inward_drift: drift,
            lowering: active.max_depth_at.saturating_sub(active.started_at),
            raising: timestamp.saturating_sub(active.max_depth_at),
        };
        events.push(ExerciseEvent::Rep(RepRecord {
            index: (self.reps.len() + 1) as u8,
            completed_at: timestamp,
        }));
        self.reps.push(rep);

        if self.reps.len() as u8 >= self.config.target_reps {
            let summary = self.build_summary(SetEndReason::TargetReached);
            self.ended = Some(summary.clone());
            events.push(ExerciseEvent::SetEnded(summary));
        }
    }

    fn handle_missing(&mut self, timestamp: Duration, events: &mut Vec<ExerciseEvent>) {
        let lost_since = *self.lost_since.get_or_insert(timestamp);
        if !self.paused && timestamp.saturating_sub(lost_since) > self.config.loss_timeout {
            self.paused = true;
            self.phase = Phase::Standing;
            self.active = None;
            self.smoothed_hip_y = None;
            self.standing_since = None;
            self.last_depth = 0.0;
            events.push(ExerciseEvent::Paused {
                guidance: pause_guidance().to_string(),
            });
        }
    }

    fn reset_state(&mut self) {
        self.phase = Phase::Standing;
        self.active = None;
        self.smoothed_hip_y = None;
        self.last_timestamp = None;
        self.lost_since = None;
        self.paused = false;
        self.standing_since = None;
        self.last_standing_at = None;
        self.resume_needs_standing = false;
        self.last_depth = 0.0;
    }

    fn build_summary(&self, reason: SetEndReason) -> SetSummary {
        let reps = self.reps.len() as u8;
        let metrics = self.metric_values();
        let lowering: Duration = self.reps.iter().map(|rep| rep.lowering).sum();
        let raising: Duration = self.reps.iter().map(|rep| rep.raising).sum();
        let average = |total: Duration| {
            if reps == 0 {
                0.0
            } else {
                total.as_secs_f32() / f32::from(reps)
            }
        };
        let advice = self.advice_lines(reps, metrics);
        SetSummary {
            exercise_id: ExerciseId::ReverseLunge,
            reps,
            target_reps: self.config.target_reps,
            reason,
            attempts: self.attempts,
            metrics: [
                MetricValue { value: metrics[0] },
                MetricValue { value: metrics[1] },
                MetricValue { value: metrics[2] },
            ],
            average_phase_seconds: [average(lowering), average(raising)],
            advice,
        }
    }

    fn advice_lines(&self, reps: u8, metrics: [f32; 3]) -> [String; 3] {
        let bent = (metrics[0] * f32::from(reps)).round() as u8;
        let inward = (metrics[1] * f32::from(reps)).round() as u8;
        let fast = (metrics[2] * f32::from(reps)).round() as u8;
        let average = |total: Duration| {
            if reps == 0 {
                0.0
            } else {
                total.as_secs_f32() / f32::from(reps)
            }
        };
        let lowering: Duration = self.reps.iter().map(|rep| rep.lowering).sum();
        let raising: Duration = self.reps.iter().map(|rep| rep.raising).sum();
        let depth = if reps == 0 {
            "本组还没有完成有效次数，下一次可以先把站姿稳定下来，再慢慢向后撤步。".to_string()
        } else if bent == reps {
            format!("本组 {reps} 次的前腿都弯到了比较深的位置，动作比较充分。")
        } else if bent > 0 {
            format!("本组有 {bent}/{reps} 次前腿弯得比较深，其余几次可以在稳定前提下再往下一点。")
        } else {
            "本组前腿弯曲的深度还有一点空间，可以试着在舒服的范围内再往下坐一点。".to_string()
        };
        let valgus = if reps == 0 {
            "本组还没有足够数据观察前膝方向；后撤时让前膝朝向脚尖即可。".to_string()
        } else if inward == 0 {
            "前膝的方向比较稳定，全程朝向脚尖，继续保持。".to_string()
        } else {
            format!("本组有 {inward} 次前膝稍微向内靠，可以留意让前膝一直朝向脚尖。")
        };
        let tempo = if reps == 0 {
            "本组还没有足够数据观察节奏；下蹲时可以试着放慢一点。".to_string()
        } else if fast == 0 {
            format!(
                "下蹲约 {:.1} 秒、起身约 {:.1} 秒，节奏比较平稳。",
                average(lowering),
                average(raising)
            )
        } else {
            format!(
                "本组有 {fast} 次下蹲偏快（下蹲约 {:.1} 秒、起身约 {:.1} 秒），可以试着把下蹲放慢一点。",
                average(lowering),
                average(raising)
            )
        };
        [depth, valgus, tempo]
    }
}

impl ExerciseAnalyzer for ReverseLungeAnalyzer {
    fn spec(&self) -> &'static crate::ExerciseSpec {
        &crate::REVERSE_LUNGE_SPEC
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
        self.phase = Phase::Standing;
        self.active = None;
        summary
    }

    fn interrupt(&mut self) {
        if self.ended.is_some() {
            return;
        }
        self.phase = Phase::Standing;
        self.active = None;
        self.smoothed_hip_y = None;
        self.standing_since = None;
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
        (self.last_depth / self.config.depth_good).clamp(0.0, 1.0)
    }

    fn visibility_threshold(&self) -> f32 {
        self.config.visibility_threshold
    }

    fn body_visible(&self, pose: &Pose) -> bool {
        LUNGE_KEYPOINTS
            .iter()
            .all(|kind| pose.get(*kind).confidence >= self.config.visibility_threshold)
    }
}

fn hip_center_y(pose: &Pose) -> f32 {
    (pose.get(KeypointKind::LeftHip).y + pose.get(KeypointKind::RightHip).y) * 0.5
}

fn knee_center_y(pose: &Pose) -> f32 {
    (pose.get(KeypointKind::LeftKnee).y + pose.get(KeypointKind::RightKnee).y) * 0.5
}

/// Largest knee-height difference, in shoulder widths, over the samples inside
/// the configured part of the deepest point.
fn max_stance(samples: &[Sample], max_depth: f32, gate: f32) -> f32 {
    let threshold = max_depth * gate;
    samples
        .iter()
        .filter(|sample| sample.depth >= threshold)
        .map(|sample| sample.stance)
        .fold(0.0_f32, f32::max)
}

/// Front-knee inward drift between the mid-descent reference and the deepest
/// part of the rep, in shoulder widths. Positive means the knee moved towards
/// the body midline during the last part of the descent.
fn inward_drift(samples: &[Sample], max_depth: f32, config: &ReverseLungeConfig) -> f32 {
    let mid_threshold = max_depth * config.valgus_mid_gate;
    let bottom_threshold = max_depth * config.valgus_bottom_gate;
    let reference = samples
        .iter()
        .filter(|sample| sample.depth >= mid_threshold)
        .min_by(|left, right| {
            left.depth
                .partial_cmp(&right.depth)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|sample| sample.medial);
    let deepest = samples
        .iter()
        .filter(|sample| sample.depth >= bottom_threshold)
        .map(|sample| sample.medial)
        .fold(f32::NEG_INFINITY, f32::max);
    match reference {
        Some(reference) if deepest.is_finite() => (deepest - reference).max(0.0),
        _ => 0.0,
    }
}

/// The single guidance line emitted when counting pauses.
pub fn pause_guidance() -> &'static str {
    "计数已暂停：请退后半步，让肩膀、髋部、膝盖和脚踝重新完整进入画面。"
}

/// Creates the reverse-lunge analyzer for the shared trait.
pub fn create_analyzer(target_reps: u8) -> Box<dyn ExerciseAnalyzer> {
    Box::new(ReverseLungeAnalyzer::new(
        ReverseLungeConfig::default().with_target_reps(target_reps),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_pose::keypoint::Keypoint;

    /// Builds a front-view reverse-lunge pose. `depth` is the hip descent in
    /// standing hip-to-knee spans; `rear_lift` raises the trailing ankle by
    /// that many shoulder widths (which is what marks the trailing leg);
    /// `inward` shifts the front knee towards the body midline by that many
    /// shoulder widths.
    fn pose(depth: f32, rear_lift: f32, inward: f32, rear_left: bool) -> Pose {
        let mut pose = Pose::default();
        let width = 0.10;
        let shoulder_y = 0.30;
        let hip_y = 0.50 + 0.19 * depth;
        let front_knee_y = 0.69;
        let rear_knee_y = 0.69 + 0.10 * (rear_lift / 1.6).clamp(0.0, 1.0);
        pose.set(
            KeypointKind::LeftShoulder,
            Keypoint::new(0.40, shoulder_y, 0.9),
        );
        pose.set(
            KeypointKind::RightShoulder,
            Keypoint::new(0.50, shoulder_y, 0.9),
        );
        pose.set(KeypointKind::LeftHip, Keypoint::new(0.42, hip_y, 0.9));
        pose.set(KeypointKind::RightHip, Keypoint::new(0.48, hip_y, 0.9));
        let midline = 0.45;
        let (front_hip_x, front_knee_kind, rear_knee_kind, rear_ankle_kind, front_ankle_kind) =
            if rear_left {
                (
                    0.48,
                    KeypointKind::RightKnee,
                    KeypointKind::LeftKnee,
                    KeypointKind::LeftAnkle,
                    KeypointKind::RightAnkle,
                )
            } else {
                (
                    0.42,
                    KeypointKind::LeftKnee,
                    KeypointKind::RightKnee,
                    KeypointKind::RightAnkle,
                    KeypointKind::LeftAnkle,
                )
            };
        let inward_sign = if front_hip_x >= midline { -1.0 } else { 1.0 };
        pose.set(
            front_knee_kind,
            Keypoint::new(
                front_hip_x + inward_sign * inward * width,
                front_knee_y,
                0.9,
            ),
        );
        pose.set(rear_knee_kind, Keypoint::new(0.42, rear_knee_y, 0.9));
        pose.set(front_ankle_kind, Keypoint::new(front_hip_x, 0.90, 0.9));
        pose.set(
            rear_ankle_kind,
            Keypoint::new(0.42, 0.90 - rear_lift * width, 0.9),
        );
        pose
    }

    /// Drives one full cycle at `step` per frame. `inward` is applied only over
    /// the last 40% of the descent, which is the window the analyzer judges.
    fn cycle(
        analyzer: &mut ReverseLungeAnalyzer,
        start: Duration,
        bottom: f32,
        rear_lift: f32,
        inward: f32,
        frames: u32,
        step: Duration,
    ) -> Vec<ExerciseEvent> {
        let mut events = Vec::new();
        let mut timestamp = start;
        let late = |depth: f32| ((depth - 0.6 * bottom) / (0.4 * bottom)).clamp(0.0, 1.0);
        for index in 0..=frames {
            let t = index as f32 / frames as f32;
            let depth = bottom * t;
            let shift = inward * late(depth);
            events
                .extend(analyzer.push_frame(timestamp, Some(&pose(depth, rear_lift, shift, true))));
            timestamp += step;
        }
        for index in 0..=frames {
            let t = index as f32 / frames as f32;
            let depth = bottom * (1.0 - t);
            let shift = inward * late(depth);
            events
                .extend(analyzer.push_frame(timestamp, Some(&pose(depth, rear_lift, shift, true))));
            timestamp += step;
        }
        // A short standing pause after each rep, like a real set.
        for _ in 0..4 {
            events.extend(analyzer.push_frame(timestamp, Some(&pose(0.0, 0.0, 0.0, true))));
            timestamp += step;
        }
        events
    }

    fn frame() -> Duration {
        Duration::from_millis(67)
    }

    #[test]
    fn one_full_cycle_counts_exactly_one_rep() {
        let mut analyzer = ReverseLungeAnalyzer::default();
        let events = cycle(&mut analyzer, Duration::ZERO, 1.0, 1.6, 0.0, 20, frame());
        assert_eq!(analyzer.counted_reps(), 1);
        assert_eq!(analyzer.attempts(), 1);
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ExerciseEvent::Rep(_)))
        );
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 1);
        assert_eq!(summary.metrics[0].value, 1.0);
        assert_eq!(summary.metrics[1].value, 0.0);
        assert_eq!(summary.metrics[2].value, 0.0);
    }

    #[test]
    fn a_shallow_lunge_is_an_attempt_without_counting() {
        let mut analyzer = ReverseLungeAnalyzer::default();
        let events = cycle(&mut analyzer, Duration::ZERO, 0.25, 1.6, 0.0, 20, frame());
        assert_eq!(analyzer.counted_reps(), 0);
        assert_eq!(
            analyzer.attempts(),
            1,
            "the cycle starts a rep but never reaches the counting depth"
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, ExerciseEvent::Rep(_)))
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ExerciseEvent::Attempt(attempt) if !attempt.counted))
        );
    }

    #[test]
    fn a_squat_without_a_trailing_leg_is_not_counted() {
        let mut analyzer = ReverseLungeAnalyzer::default();
        cycle(&mut analyzer, Duration::ZERO, 1.0, 0.0, 0.0, 20, frame());
        assert_eq!(analyzer.counted_reps(), 0);
        assert_eq!(analyzer.attempts(), 1);
    }

    #[test]
    fn a_knee_collapsing_inward_flags_the_valgus_metric() {
        let mut analyzer = ReverseLungeAnalyzer::default();
        cycle(&mut analyzer, Duration::ZERO, 1.0, 1.6, 0.6, 20, frame());
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 1);
        assert_eq!(summary.metrics[1].value, 1.0);
        assert!(summary.advice[1].contains("前膝"));
    }

    #[test]
    fn a_compressed_rep_flags_the_tempo_metric() {
        let mut analyzer = ReverseLungeAnalyzer::new(ReverseLungeConfig {
            fast_descent: Duration::from_millis(250),
            ..ReverseLungeConfig::default()
        });
        cycle(
            &mut analyzer,
            Duration::ZERO,
            1.0,
            1.6,
            0.0,
            20,
            Duration::from_millis(15),
        );
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 1);
        assert_eq!(summary.metrics[2].value, 1.0);
    }

    #[test]
    fn a_loss_longer_than_two_seconds_pauses_once_and_resumes() {
        let mut analyzer = ReverseLungeAnalyzer::default();
        cycle(&mut analyzer, Duration::ZERO, 1.0, 1.6, 0.0, 5, frame());
        let mut paused = 0;
        let mut resumed = 0;
        let mut timestamp = Duration::from_millis(800);
        for _ in 0..=70 {
            for event in analyzer.push_frame(timestamp, None) {
                match event {
                    ExerciseEvent::Paused { guidance } => {
                        assert!(guidance.contains("计数已暂停"));
                        paused += 1;
                    }
                    ExerciseEvent::Resumed => resumed += 1,
                    _ => {}
                }
            }
            timestamp += Duration::from_millis(67);
        }
        assert_eq!(paused, 1);
        assert_eq!(resumed, 0, "resume only happens on a visible frame");
        let events = analyzer.push_frame(timestamp, Some(&pose(0.0, 0.0, 0.0, true)));
        assert!(events.contains(&ExerciseEvent::Resumed));
    }

    #[test]
    fn the_target_is_clamped_to_the_product_range_and_ends_the_set() {
        assert_eq!(
            ReverseLungeConfig::default()
                .with_target_reps(2)
                .target_reps,
            8
        );
        assert_eq!(
            ReverseLungeConfig::default()
                .with_target_reps(30)
                .target_reps,
            12
        );
        let mut analyzer =
            ReverseLungeAnalyzer::new(ReverseLungeConfig::default().with_target_reps(8));
        let mut timestamp = Duration::ZERO;
        for _ in 0..8 {
            cycle(&mut analyzer, timestamp, 1.0, 1.6, 0.0, 8, frame());
            timestamp += Duration::from_secs(3);
        }
        let summary = analyzer.finish_set();
        assert_eq!(summary.reps, 8);
        assert_eq!(summary.reason, SetEndReason::TargetReached);
    }

    #[test]
    fn repeated_runs_produce_identical_summaries() {
        let run = || {
            let mut analyzer = ReverseLungeAnalyzer::default();
            let mut timestamp = Duration::ZERO;
            for _ in 0..2 {
                cycle(&mut analyzer, timestamp, 1.0, 1.6, 0.0, 12, frame());
                timestamp += Duration::from_secs(3);
            }
            analyzer.finish_set()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn advice_avoids_absolute_and_medical_wording() {
        let mut analyzer = ReverseLungeAnalyzer::default();
        cycle(&mut analyzer, Duration::ZERO, 0.20, 0.0, 0.0, 10, frame());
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
        let mut analyzer = ReverseLungeAnalyzer::default();
        for index in 0..=15 {
            let events = analyzer.push_frame(
                Duration::from_millis(index * 67),
                Some(&pose(0.0, 0.0, 0.0, true)),
            );
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, ExerciseEvent::SetEnded(_)))
            );
        }
        assert_eq!(analyzer.counted_reps(), 0);
    }
}

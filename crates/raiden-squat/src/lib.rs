//! Deterministic squat rep counting and set summaries.
//!
//! [`SquatAnalyzer`] is a pure state machine: its only inputs are a frame
//! timestamp and an optional COCO-17 [`Pose`]. It never reads the system clock,
//! a random source or a render frame rate, so replaying the same timestamped
//! keypoint sequence always produces the same events. The bundled application
//! and the benchmark regression test both feed the same sequence type.
//!
//! One counted rep is a full cycle: standing -> passing the lowest point ->
//! standing tall again. A cycle whose lowest point is too shallow, too short or
//! interrupted by a long keypoint loss is not counted as an effective rep.
//!
//! Every tunable lives in [`SquatConfig`]; the defaults and their rationale are
//! documented in `docs/adr/0006-squat-analyzer-and-set-summary.md`.

use std::time::Duration;

use raiden_exercise::{ExerciseAnalyzer, ExerciseId};
use raiden_pose::keypoint::{KeypointKind, Pose};

/// Where a set ended. Defined with the generic exercise types and
/// re-exported here so existing `raiden_squat::SetEndReason` paths keep
/// working after the #22 up-move.
pub use raiden_exercise::SetEndReason;

/// Smallest allowed target rep count.
pub const MIN_TARGET_REPS: u8 = 8;
/// Largest allowed target rep count.
pub const MAX_TARGET_REPS: u8 = 12;
/// Default target rep count.
pub const DEFAULT_TARGET_REPS: u8 = 10;

/// All thresholds used by the analyzer, in one reviewable place.
///
/// Distances are fractions of the shoulder-to-ankle body height of the
/// calibrated standing pose, so they do not depend on camera resolution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SquatConfig {
    /// Minimum SimCC confidence for a required keypoint to count as visible.
    pub visibility_threshold: f32,
    /// Required-keypoint loss longer than this pauses counting and emits one
    /// station guidance event.
    pub loss_timeout: Duration,
    /// Hip descent (relative to standing hip-to-knee span) that starts a rep.
    pub descend_depth: f32,
    /// Hip descent at which the descent clock starts. This is deliberately
    /// below [`Self::descend_depth`] so the first part of the lowering phase is
    /// included in the tempo measurement.
    pub descent_origin_depth: f32,
    /// Hip descent at or below this value counts as standing tall again.
    pub stand_depth: f32,
    /// Lowest hip descent that may count as an effective rep. Shallower
    /// attempts are recorded but not counted.
    pub min_rep_depth: f32,
    /// How far the hips must rise from the lowest point before the rep enters
    /// the ascent phase. Two consecutive frames must agree.
    pub bottom_rise: f32,
    /// A counted rep must last at least this long.
    pub min_rep_duration: Duration,
    /// Minimum time standing tall before the next descent can start.
    pub min_standing_gap: Duration,
    /// Target reps in one set. Always clamped to [`MIN_TARGET_REPS`]..
    /// [`MAX_TARGET_REPS`].
    pub target_reps: u8,
    /// A rep reaching this depth is reported as "比较充分".
    pub depth_good: f32,
    /// A rep below this depth is reported as "略浅".
    pub depth_shallow: f32,
    /// Fraction of the rep's deepest point above which the knee/ankle ratio is
    /// sampled for the knee-inward tendency. `0.65` means the bottom 35%.
    pub valgus_window: f32,
    /// Per-rep knee-width / ankle-width ratio below
    /// `standing_ratio * valgus_ratio` counts as a knee-inward tendency.
    pub valgus_ratio: f32,
    /// Descent shorter than this is reported as "偏快".
    pub fast_descent: Duration,
    /// Exponential smoothing factor for the hip height (0..=1).
    pub smoothing: f32,
}

impl Default for SquatConfig {
    fn default() -> Self {
        Self {
            visibility_threshold: 0.30,
            loss_timeout: Duration::from_millis(2_000),
            descend_depth: 0.18,
            descent_origin_depth: 0.04,
            stand_depth: 0.10,
            min_rep_depth: 0.30,
            bottom_rise: 0.045,
            min_rep_duration: Duration::from_millis(300),
            min_standing_gap: Duration::from_millis(150),
            target_reps: DEFAULT_TARGET_REPS,
            depth_good: 0.55,
            depth_shallow: 0.40,
            valgus_window: 0.65,
            valgus_ratio: 0.88,
            fast_descent: Duration::from_millis(1_200),
            smoothing: 0.45,
        }
    }
}

impl SquatConfig {
    /// Sets the target and clamps it to the product range 8..=12.
    pub fn with_target_reps(mut self, target: u8) -> Self {
        self.target_reps = target.clamp(MIN_TARGET_REPS, MAX_TARGET_REPS);
        self
    }

    fn sanitized(self) -> Self {
        let mut config = self;
        config.target_reps = config.target_reps.clamp(MIN_TARGET_REPS, MAX_TARGET_REPS);
        config.descend_depth = config.descend_depth.max(0.01);
        config.descent_origin_depth = config
            .descent_origin_depth
            .clamp(0.0, config.descend_depth - 0.001);
        config.stand_depth = config.stand_depth.clamp(0.0, config.descend_depth - 0.001);
        config.min_rep_depth = config.min_rep_depth.max(config.descend_depth);
        config.bottom_rise = config.bottom_rise.max(0.001);
        config.smoothing = config.smoothing.clamp(0.0, 1.0);
        config.depth_good = config.depth_good.clamp(0.0, 2.0);
        config.depth_shallow = config.depth_shallow.clamp(0.0, config.depth_good);
        config.valgus_window = config.valgus_window.clamp(0.1, 1.0);
        config.valgus_ratio = config.valgus_ratio.clamp(0.05, 1.0);
        config
    }
}

/// The three phases of one squat cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SquatPhase {
    /// Standing tall, waiting for the next descent.
    Standing,
    /// Hips are moving down after crossing [`SquatConfig::descend_depth`].
    Descending,
    /// The lowest point was passed and the hips are moving back up.
    Ascending,
}

/// One effective rep.
#[derive(Debug, Clone, PartialEq)]
pub struct RepRecord {
    /// 1-based rep number inside the set.
    pub index: u8,
    /// Maximum normalised hip descent. `0.0` is standing, `1.0` is the hip at
    /// the height of the knee measured while standing.
    pub depth: f32,
    /// Narrowest knee-width / ankle-width ratio in the bottom part of the rep
    /// (depth at or above [`SquatConfig::valgus_window`] of that rep's lowest
    /// point). This is where a knee-inward tendency is most meaningful; the
    /// ratio near standing is ignored because the ankles and perspective move
    /// independently.
    pub knee_ankle_ratio: f32,
    /// Time from the last standing frame to the lowest point.
    pub descent: Duration,
    /// Time from the lowest point back to standing.
    pub ascent: Duration,
    /// Timestamp of the last standing frame before the descent.
    pub started_at: Duration,
    /// Timestamp of the lowest point.
    pub bottom_at: Duration,
    /// Timestamp at which the user was standing tall again.
    pub completed_at: Duration,
}

/// Depth summary for one set.
#[derive(Debug, Clone, PartialEq)]
pub struct DepthSummary {
    /// Counted effective reps.
    pub reps: u8,
    /// Reps at or above [`SquatConfig::depth_good`].
    pub sufficient: u8,
    /// Reps between [`SquatConfig::depth_shallow`] and `depth_good`.
    pub partial: u8,
    /// Reps below [`SquatConfig::depth_shallow`].
    pub shallow: u8,
    /// `sufficient / reps`, or `0.0` for an empty set.
    pub sufficient_ratio: f32,
}

/// Knee-inward tendency summary for one set.
#[derive(Debug, Clone, PartialEq)]
pub struct ValgusSummary {
    /// Counted effective reps.
    pub reps: u8,
    /// Reps whose narrowest knee/ankle ratio fell below the standing baseline
    /// by more than [`SquatConfig::valgus_ratio`].
    pub tendency_reps: u8,
    /// Standing knee-width / ankle-width baseline.
    pub baseline_ratio: f32,
}

/// Descent/ascent summary for one set.
#[derive(Debug, Clone, PartialEq)]
pub struct TempoSummary {
    /// Counted effective reps.
    pub reps: u8,
    /// Reps whose descent was shorter than [`SquatConfig::fast_descent`].
    pub fast_descent_reps: u8,
    /// Mean descent duration, or zero for an empty set.
    pub average_descent: Duration,
    /// Mean ascent duration, or zero for an empty set.
    pub average_ascent: Duration,
}

/// Detailed squat post-set summary. This is squat-internal detail kept for
/// replay tooling and the analyzer unit tests; the generic form consumed by
/// the app, history and trends is `raiden_exercise::SetSummary`, produced by
/// the [`ExerciseAnalyzer`] implementation below (issue #22 up-move).
#[derive(Debug, Clone, PartialEq)]
pub struct SquatSetSummary {
    pub reps: u8,
    pub target_reps: u8,
    pub reason: SetEndReason,
    pub depth: DepthSummary,
    pub valgus: ValgusSummary,
    pub tempo: TempoSummary,
    /// Exactly three gentle suggestions: depth, knee direction, tempo.
    pub advice: [String; 3],
}

/// One completed squat cycle, counted or not.
///
/// This event exists for live feedback: the set summary only sees counted
/// reps, while the UI still wants to react to a shallow attempt or a fast
/// descent. It is emitted before a matching [`SquatEvent::Rep`] and follows the
/// same deterministic timestamp rules.
#[derive(Debug, Clone, PartialEq)]
pub struct AttemptRecord {
    /// 1-based completed cycle number inside the set (counted and discarded).
    pub index: u32,
    /// Whether the cycle became an effective rep.
    pub counted: bool,
    /// Maximum normalised hip descent.
    pub depth: f32,
    /// `depth` stayed below [`SquatConfig::depth_good`] (or the attempt was not
    /// counted at all).
    pub depth_insufficient: bool,
    /// Descent was shorter than [`SquatConfig::fast_descent`].
    pub fast_descent: bool,
    /// Bottom knee/ankle ratio fell below the standing baseline by more than
    /// [`SquatConfig::valgus_ratio`].
    pub knee_inward: bool,
    /// Narrowest bottom knee-width / ankle-width ratio.
    pub knee_ankle_ratio: f32,
    /// Time from the descent origin to the lowest point.
    pub descent: Duration,
    /// Timestamp of the completed cycle.
    pub completed_at: Duration,
}

/// Events emitted by [`SquatAnalyzer::update`] or [`SquatAnalyzer::end_set`].
#[derive(Debug, Clone, PartialEq)]
pub enum SquatEvent {
    /// One effective rep was counted.
    Rep(RepRecord),
    /// One squat cycle finished. Emitted for effective reps and for shallow
    /// attempts; used for live cue detection.
    Attempt(AttemptRecord),
    /// Required keypoints were missing for longer than
    /// [`SquatConfig::loss_timeout`]. Counting is paused and this is the only
    /// guidance emitted for the loss episode.
    Paused {
        missing: Vec<KeypointKind>,
        guidance: String,
    },
    /// Required keypoints are visible again; counting resumes.
    Resumed,
    /// The set ended, either automatically or manually.
    SetEnded(SquatSetSummary),
}

/// Current state of the analyzer, for the UI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SquatSnapshot {
    pub phase: SquatPhase,
    pub reps: u8,
    pub target_reps: u8,
    pub depth: f32,
    pub paused: bool,
    pub ended: bool,
}

#[derive(Debug, Clone, Copy)]
struct Baseline {
    standing_hip_y: f32,
    hip_knee_span: f32,
    knee_ankle_ratio: f32,
}

#[derive(Debug, Clone, Copy)]
struct ActiveRep {
    started_at: Duration,
    max_depth: f32,
    max_depth_at: Duration,
    bottom_knee_ankle_ratio: f32,
    rise_frames: u8,
}

/// Deterministic squat rep counter and set summariser.
#[derive(Debug, Clone)]
pub struct SquatAnalyzer {
    config: SquatConfig,
    phase: SquatPhase,
    baseline: Option<Baseline>,
    smoothed_hip_y: Option<f32>,
    last_timestamp: Option<Duration>,
    last_standing_at: Option<Duration>,
    descent_origin_at: Option<Duration>,
    standing_since: Option<Duration>,
    lost_since: Option<Duration>,
    paused: bool,
    active: Option<ActiveRep>,
    reps: Vec<RepRecord>,
    attempts: u32,
    shallow_attempts: u32,
    ended: Option<SquatSetSummary>,
}

impl Default for SquatAnalyzer {
    fn default() -> Self {
        Self::new(SquatConfig::default())
    }
}

impl SquatAnalyzer {
    pub fn new(config: SquatConfig) -> Self {
        Self {
            config: config.sanitized(),
            phase: SquatPhase::Standing,
            baseline: None,
            smoothed_hip_y: None,
            last_timestamp: None,
            last_standing_at: None,
            descent_origin_at: None,
            standing_since: None,
            lost_since: None,
            paused: false,
            active: None,
            reps: Vec::new(),
            attempts: 0,
            shallow_attempts: 0,
            ended: None,
        }
    }

    pub fn config(&self) -> &SquatConfig {
        &self.config
    }

    pub fn target_reps(&self) -> u8 {
        self.config.target_reps
    }

    pub fn reps(&self) -> &[RepRecord] {
        &self.reps
    }

    pub fn shallow_attempts(&self) -> u32 {
        self.shallow_attempts
    }

    /// Number of completed squat cycles (counted and discarded).
    pub fn attempts(&self) -> u32 {
        self.attempts
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn is_ended(&self) -> bool {
        self.ended.is_some()
    }

    pub fn summary(&self) -> Option<&SquatSetSummary> {
        self.ended.as_ref()
    }

    /// Replaces the target and restarts an empty set. Intended for the "再练
    /// 一组" button and for tests.
    pub fn reset(&mut self) {
        self.reps.clear();
        self.attempts = 0;
        self.shallow_attempts = 0;
        self.ended = None;
        self.phase = SquatPhase::Standing;
        self.baseline = None;
        self.smoothed_hip_y = None;
        self.last_timestamp = None;
        self.last_standing_at = None;
        self.descent_origin_at = None;
        self.standing_since = None;
        self.lost_since = None;
        self.paused = false;
        self.active = None;
    }

    /// Discards the in-progress cycle without touching counted reps.
    ///
    /// The app calls this when the user resumes after a manual pause: the
    /// paused interval must not be counted as descent/ascent time, so the
    /// baseline and active rep are re-established from the next visible frame.
    pub fn interrupt(&mut self) {
        if self.ended.is_some() {
            return;
        }
        self.phase = SquatPhase::Standing;
        self.baseline = None;
        self.smoothed_hip_y = None;
        self.last_timestamp = None;
        self.last_standing_at = None;
        self.descent_origin_at = None;
        self.standing_since = None;
        self.lost_since = None;
        self.paused = false;
        self.active = None;
    }

    pub fn set_target_reps(&mut self, target: u8) {
        self.config.target_reps = target.clamp(MIN_TARGET_REPS, MAX_TARGET_REPS);
    }

    pub fn snapshot(&self) -> SquatSnapshot {
        SquatSnapshot {
            phase: self.phase,
            reps: self.reps.len() as u8,
            target_reps: self.config.target_reps,
            depth: self
                .active
                .map(|active| active.max_depth)
                .or_else(|| self.current_depth())
                .unwrap_or(0.0),
            paused: self.paused,
            ended: self.ended.is_some(),
        }
    }

    /// Ends the set now, with [`SetEndReason::Manual`], and returns its summary.
    /// Calling this twice returns the already-built summary unchanged.
    pub fn end_set(&mut self) -> SquatSetSummary {
        if let Some(summary) = &self.ended {
            return summary.clone();
        }
        let summary = self.build_summary(SetEndReason::Manual);
        self.ended = Some(summary.clone());
        self.phase = SquatPhase::Standing;
        self.active = None;
        summary
    }

    /// Feeds one timestamped frame.
    ///
    /// `timestamp` must come from the capture/replay stream, never from the
    /// system clock at the call site. `pose` is `None` when the pipeline found
    /// no body; a pose with low-confidence required joints is treated as a
    /// missing body for counting purposes.
    pub fn update(&mut self, timestamp: Duration, pose: Option<&Pose>) -> Vec<SquatEvent> {
        let mut events = Vec::new();
        if self.ended.is_some() {
            return events;
        }

        if let Some(previous) = self.last_timestamp
            && timestamp < previous
        {
            // A non-monotonic timestamp cannot be compared deterministically.
            // Restart the set instead of inventing a negative duration.
            self.reset();
        }
        self.last_timestamp = Some(timestamp);

        let Some(pose) = pose else {
            self.handle_missing(timestamp, &mut events);
            return events;
        };
        let missing = missing_required(pose, self.config.visibility_threshold);
        if !missing.is_empty() {
            self.handle_missing_with(timestamp, missing, &mut events);
            return events;
        }

        if self.paused {
            self.paused = false;
            self.lost_since = None;
            self.phase = SquatPhase::Standing;
            self.active = None;
            self.smoothed_hip_y = None;
            self.descent_origin_at = None;
            self.standing_since = Some(timestamp);
            self.last_standing_at = Some(timestamp);
            events.push(SquatEvent::Resumed);
            return events;
        }
        self.lost_since = None;

        let hips = midpoint(pose, KeypointKind::LeftHip, KeypointKind::RightHip);
        let knees = midpoint(pose, KeypointKind::LeftKnee, KeypointKind::RightKnee);

        let hip_knee_span = knees.y - hips.y;
        if !hip_knee_span.is_finite() || hip_knee_span <= 0.02 {
            // The pose is visible but the hip/knee ordering is unusable. Treat
            // it like a short loss without emitting guidance.
            self.handle_missing(timestamp, &mut events);
            return events;
        }

        self.smoothed_hip_y = Some(match self.smoothed_hip_y {
            Some(previous) => previous + (hips.y - previous) * self.config.smoothing,
            None => hips.y,
        });
        let hip_y = self.smoothed_hip_y.unwrap_or(hips.y);

        if self.baseline.is_none() {
            let knee_ankle_ratio = knee_ankle_ratio(pose).unwrap_or(1.0);
            self.baseline = Some(Baseline {
                standing_hip_y: hip_y,
                hip_knee_span,
                knee_ankle_ratio,
            });
            self.standing_since = Some(timestamp);
            self.last_standing_at = Some(timestamp);
            return events;
        }
        let baseline = self.baseline.expect("baseline was just checked");
        let depth = ((hip_y - baseline.standing_hip_y) / baseline.hip_knee_span).clamp(-0.5, 2.5);
        let ratio = knee_ankle_ratio(pose).unwrap_or(baseline.knee_ankle_ratio);

        if depth <= self.config.stand_depth {
            self.last_standing_at = Some(timestamp);
            self.standing_since.get_or_insert(timestamp);
        }
        if depth <= self.config.descent_origin_depth {
            self.descent_origin_at = None;
        } else if depth < self.config.descend_depth {
            self.descent_origin_at.get_or_insert(timestamp);
        }

        match self.phase {
            SquatPhase::Standing => {
                let standing_long_enough = self
                    .standing_since
                    .map(|since| timestamp.saturating_sub(since) >= self.config.min_standing_gap)
                    .unwrap_or(true);
                if depth >= self.config.descend_depth && standing_long_enough {
                    let started_at = self
                        .descent_origin_at
                        .take()
                        .or(self.last_standing_at)
                        .unwrap_or(timestamp);
                    self.active = Some(ActiveRep {
                        started_at,
                        max_depth: depth,
                        max_depth_at: timestamp,
                        bottom_knee_ankle_ratio: ratio,
                        rise_frames: 0,
                    });
                    self.phase = SquatPhase::Descending;
                    self.standing_since = None;
                }
            }
            SquatPhase::Descending => {
                let Some(active) = self.active.as_mut() else {
                    self.phase = SquatPhase::Standing;
                    return events;
                };
                if depth >= active.max_depth {
                    active.max_depth = depth;
                    active.max_depth_at = timestamp;
                    active.rise_frames = 0;
                } else if depth <= active.max_depth - self.config.bottom_rise {
                    active.rise_frames = active.rise_frames.saturating_add(1);
                }
                if depth >= active.max_depth * self.config.valgus_window {
                    active.bottom_knee_ankle_ratio = active.bottom_knee_ankle_ratio.min(ratio);
                }

                if active.rise_frames >= 2 && active.max_depth >= self.config.min_rep_depth {
                    self.phase = SquatPhase::Ascending;
                } else if depth <= self.config.stand_depth {
                    let active = self.active.take().expect("active rep exists");
                    self.finish_rep(timestamp, active, &mut events);
                }
            }
            SquatPhase::Ascending => {
                let Some(active) = self.active.as_mut() else {
                    self.phase = SquatPhase::Standing;
                    return events;
                };
                if depth >= active.max_depth * self.config.valgus_window {
                    active.bottom_knee_ankle_ratio = active.bottom_knee_ankle_ratio.min(ratio);
                }
                if depth > active.max_depth {
                    // A second, deeper dip before standing tall again is still
                    // one rep; keep tracking from the new low point.
                    active.max_depth = depth;
                    active.max_depth_at = timestamp;
                    self.phase = SquatPhase::Descending;
                } else if depth <= self.config.stand_depth {
                    let active = self.active.take().expect("active rep exists");
                    self.finish_rep(timestamp, active, &mut events);
                }
            }
        }

        events
    }

    fn handle_missing(&mut self, timestamp: Duration, events: &mut Vec<SquatEvent>) {
        let missing = KeypointKind::REQUIRED.to_vec();
        self.handle_missing_with(timestamp, missing, events);
    }

    fn handle_missing_with(
        &mut self,
        timestamp: Duration,
        missing: Vec<KeypointKind>,
        events: &mut Vec<SquatEvent>,
    ) {
        let lost_since = *self.lost_since.get_or_insert(timestamp);
        if !self.paused && timestamp.saturating_sub(lost_since) > self.config.loss_timeout {
            self.paused = true;
            self.phase = SquatPhase::Standing;
            self.active = None;
            self.smoothed_hip_y = None;
            self.descent_origin_at = None;
            self.standing_since = None;
            events.push(SquatEvent::Paused {
                missing,
                guidance: pause_guidance().to_string(),
            });
        }
    }

    fn finish_rep(&mut self, timestamp: Duration, active: ActiveRep, events: &mut Vec<SquatEvent>) {
        self.phase = SquatPhase::Standing;
        self.standing_since = Some(timestamp);
        self.last_standing_at = Some(timestamp);
        self.descent_origin_at = None;

        let duration = timestamp.saturating_sub(active.started_at);
        let counted = active.max_depth >= self.config.min_rep_depth
            && duration >= self.config.min_rep_duration;
        let baseline_ratio = self
            .baseline
            .map(|baseline| baseline.knee_ankle_ratio)
            .unwrap_or(1.0);
        self.attempts = self.attempts.saturating_add(1);
        let attempt = AttemptRecord {
            index: self.attempts,
            counted,
            depth: active.max_depth.clamp(0.0, 1.5),
            depth_insufficient: active.max_depth < self.config.depth_good,
            fast_descent: active.max_depth_at.saturating_sub(active.started_at)
                < self.config.fast_descent,
            knee_inward: active.bottom_knee_ankle_ratio < baseline_ratio * self.config.valgus_ratio,
            knee_ankle_ratio: active.bottom_knee_ankle_ratio,
            descent: active.max_depth_at.saturating_sub(active.started_at),
            completed_at: timestamp,
        };

        if !counted {
            self.shallow_attempts = self.shallow_attempts.saturating_add(1);
            events.push(SquatEvent::Attempt(attempt));
            return;
        }

        let rep = RepRecord {
            index: (self.reps.len() + 1) as u8,
            depth: attempt.depth,
            knee_ankle_ratio: attempt.knee_ankle_ratio,
            descent: attempt.descent,
            ascent: timestamp.saturating_sub(active.max_depth_at),
            started_at: active.started_at,
            bottom_at: active.max_depth_at,
            completed_at: timestamp,
        };
        events.push(SquatEvent::Attempt(attempt));
        self.reps.push(rep.clone());
        events.push(SquatEvent::Rep(rep));

        if self.reps.len() as u8 >= self.config.target_reps {
            let summary = self.build_summary(SetEndReason::TargetReached);
            self.ended = Some(summary.clone());
            events.push(SquatEvent::SetEnded(summary));
        }
    }

    fn current_depth(&self) -> Option<f32> {
        let baseline = self.baseline?;
        let hip_y = self.smoothed_hip_y?;
        Some(((hip_y - baseline.standing_hip_y) / baseline.hip_knee_span).clamp(-0.5, 2.5))
    }

    fn build_summary(&self, reason: SetEndReason) -> SquatSetSummary {
        let reps = self.reps.len() as u8;
        let baseline_ratio = self
            .baseline
            .map(|baseline| baseline.knee_ankle_ratio)
            .unwrap_or(1.0);

        let mut sufficient = 0u8;
        let mut partial = 0u8;
        let mut shallow = 0u8;
        let mut tendency = 0u8;
        let mut fast = 0u8;
        let mut descent_total = Duration::ZERO;
        let mut ascent_total = Duration::ZERO;
        let valgus_limit = baseline_ratio * self.config.valgus_ratio;

        for rep in &self.reps {
            if rep.depth >= self.config.depth_good {
                sufficient = sufficient.saturating_add(1);
            } else if rep.depth >= self.config.depth_shallow {
                partial = partial.saturating_add(1);
            } else {
                shallow = shallow.saturating_add(1);
            }
            if rep.knee_ankle_ratio < valgus_limit {
                tendency = tendency.saturating_add(1);
            }
            if rep.descent < self.config.fast_descent {
                fast = fast.saturating_add(1);
            }
            descent_total += rep.descent;
            ascent_total += rep.ascent;
        }

        let depth = DepthSummary {
            reps,
            sufficient,
            partial,
            shallow,
            sufficient_ratio: if reps == 0 {
                0.0
            } else {
                sufficient as f32 / reps as f32
            },
        };
        let valgus = ValgusSummary {
            reps,
            tendency_reps: tendency,
            baseline_ratio,
        };
        let tempo = TempoSummary {
            reps,
            fast_descent_reps: fast,
            average_descent: average(descent_total, reps),
            average_ascent: average(ascent_total, reps),
        };
        let advice = [
            depth_advice(&depth),
            valgus_advice(&valgus),
            tempo_advice(&tempo),
        ];

        SquatSetSummary {
            reps,
            target_reps: self.config.target_reps,
            reason,
            depth,
            valgus,
            tempo,
            advice,
        }
    }
}

fn average(total: Duration, count: u8) -> Duration {
    if count == 0 {
        Duration::ZERO
    } else {
        total / u32::from(count)
    }
}

fn midpoint(pose: &Pose, left: KeypointKind, right: KeypointKind) -> raiden_pose::Keypoint {
    pose.get(left).midpoint(pose.get(right))
}

fn knee_ankle_ratio(pose: &Pose) -> Option<f32> {
    let knee_width =
        (pose.get(KeypointKind::LeftKnee).x - pose.get(KeypointKind::RightKnee).x).abs();
    let ankle_width =
        (pose.get(KeypointKind::LeftAnkle).x - pose.get(KeypointKind::RightAnkle).x).abs();
    (ankle_width > 1e-3).then_some(knee_width / ankle_width)
}

/// Required keypoints below the visibility threshold.
pub fn missing_required(pose: &Pose, threshold: f32) -> Vec<KeypointKind> {
    KeypointKind::REQUIRED
        .iter()
        .copied()
        .filter(|kind| pose.get(*kind).confidence < threshold)
        .collect()
}

/// The single guidance line emitted when counting pauses.
pub fn pause_guidance() -> &'static str {
    "计数已暂停：请让肩膀、髋部、膝盖和脚踝重新完整进入画面。"
}

fn depth_advice(depth: &DepthSummary) -> String {
    if depth.reps == 0 {
        return "本组还没有完成有效次数，下一次可以先把站姿稳定下来。".to_string();
    }
    if depth.sufficient as f32 / depth.reps as f32 >= 0.8 {
        format!(
            "本组有 {}/{} 次下蹲比较充分，深度保持得不错。",
            depth.sufficient, depth.reps
        )
    } else if depth.sufficient > 0 {
        format!(
            "本组有 {}/{} 次下蹲比较充分，其余 {} 次可以在稳定前提下再坐低一点。",
            depth.sufficient,
            depth.reps,
            depth.partial + depth.shallow
        )
    } else if depth.shallow > 0 {
        format!(
            "本组有 {} 次下蹲略浅，可以在稳定前提下慢慢坐低一点。",
            depth.shallow
        )
    } else {
        "本组下蹲深度还有一点空间，可以在稳定前提下慢慢坐低一点。".to_string()
    }
}

fn valgus_advice(valgus: &ValgusSummary) -> String {
    if valgus.reps == 0 {
        return "本组还没有足够数据观察膝盖方向；保持膝盖朝向脚尖即可。".to_string();
    }
    if valgus.tendency_reps == 0 {
        "膝盖方向整体比较稳定，继续保持膝盖朝向脚尖。".to_string()
    } else {
        format!(
            "本组有 {} 次下蹲时膝盖有向内靠拢的倾向，可以留意让膝盖朝向脚尖方向。",
            valgus.tendency_reps
        )
    }
}

fn tempo_advice(tempo: &TempoSummary) -> String {
    if tempo.reps == 0 {
        return "本组还没有足够数据观察节奏；下放时可以试着放慢一点。".to_string();
    }
    if tempo.fast_descent_reps == 0 {
        format!(
            "下放平均约 {:.1} 秒、起身约 {:.1} 秒，节奏比较平稳。",
            tempo.average_descent.as_secs_f32(),
            tempo.average_ascent.as_secs_f32()
        )
    } else {
        format!(
            "本组有 {} 次下放偏快（平均约 {:.1} 秒），起身约 {:.1} 秒；可以试着把下放放慢到约 2 秒。",
            tempo.fast_descent_reps,
            tempo.average_descent.as_secs_f32(),
            tempo.average_ascent.as_secs_f32()
        )
    }
}

/// Creates the shared-interface analyzer for `id` when this crate implements
/// it. Only the goblet squat lives here; the other four V1 exercises are
/// implemented in `raiden-exercise` and return `None` instead of panicking, so
/// a routing mistake cannot break the squat flow.
pub fn create_analyzer(id: ExerciseId, config: SquatConfig) -> Option<Box<dyn ExerciseAnalyzer>> {
    match id {
        ExerciseId::GobletSquat => Some(Box::new(SquatAnalyzer::new(config))),
        ExerciseId::ReverseLunge
        | ExerciseId::StandingPress
        | ExerciseId::BicepsCurl
        | ExerciseId::LateralRaise
        | ExerciseId::Custom(_) => None,
    }
}

fn ratio(part: u8, reps: u8) -> f32 {
    if reps == 0 {
        0.0
    } else {
        f32::from(part) / f32::from(reps)
    }
}

/// Converts the detailed squat summary into the generic up-moved form.
/// Metric order follows [`ExerciseSpec::metrics`](raiden_exercise::ExerciseSpec::metrics)
/// for the goblet squat: depth sufficient ratio, knee-inward tendency
/// ratio, fast-descent ratio. Advice and phase averages are carried over
/// unchanged, so wording and numbers are identical to the detailed form.
fn to_generic_summary(detailed: &SquatSetSummary, attempts: u32) -> raiden_exercise::SetSummary {
    raiden_exercise::SetSummary {
        exercise_id: ExerciseId::GobletSquat,
        reps: detailed.reps,
        target_reps: detailed.target_reps,
        reason: detailed.reason,
        attempts,
        metrics: [
            raiden_exercise::MetricValue {
                value: detailed.depth.sufficient_ratio,
            },
            raiden_exercise::MetricValue {
                value: ratio(detailed.valgus.tendency_reps, detailed.reps),
            },
            raiden_exercise::MetricValue {
                value: ratio(detailed.tempo.fast_descent_reps, detailed.reps),
            },
        ],
        average_phase_seconds: [
            detailed.tempo.average_descent.as_secs_f32(),
            detailed.tempo.average_ascent.as_secs_f32(),
        ],
        advice: detailed.advice.clone(),
    }
}

impl ExerciseAnalyzer for SquatAnalyzer {
    fn spec(&self) -> &'static raiden_exercise::ExerciseSpec {
        &raiden_exercise::GOBLET_SQUAT_SPEC
    }

    fn push_frame(
        &mut self,
        timestamp: Duration,
        pose: Option<&Pose>,
    ) -> Vec<raiden_exercise::ExerciseEvent> {
        self.update(timestamp, pose)
            .into_iter()
            .map(|event| match event {
                SquatEvent::Rep(rep) => {
                    raiden_exercise::ExerciseEvent::Rep(raiden_exercise::RepRecord {
                        index: rep.index,
                        completed_at: rep.completed_at,
                    })
                }
                SquatEvent::Attempt(attempt) => {
                    raiden_exercise::ExerciseEvent::Attempt(raiden_exercise::AttemptRecord {
                        index: attempt.index,
                        counted: attempt.counted,
                        // Spec metric order: depth, knee direction, tempo.
                        issues: [
                            attempt.depth_insufficient,
                            attempt.knee_inward,
                            attempt.fast_descent,
                        ],
                        completed_at: attempt.completed_at,
                    })
                }
                SquatEvent::Paused { guidance, .. } => {
                    raiden_exercise::ExerciseEvent::Paused { guidance }
                }
                SquatEvent::Resumed => raiden_exercise::ExerciseEvent::Resumed,
                SquatEvent::SetEnded(summary) => {
                    let attempts = self.attempts;
                    raiden_exercise::ExerciseEvent::SetEnded(to_generic_summary(&summary, attempts))
                }
            })
            .collect()
    }

    fn finish_set(&mut self) -> raiden_exercise::SetSummary {
        let detailed = self.end_set();
        to_generic_summary(&detailed, self.attempts)
    }

    fn interrupt(&mut self) {
        SquatAnalyzer::interrupt(self);
    }

    fn reset_set(&mut self) {
        self.reset();
    }

    fn counted_reps(&self) -> u8 {
        self.snapshot().reps
    }

    fn attempts(&self) -> u32 {
        self.attempts
    }

    fn amplitude(&self) -> f32 {
        self.snapshot().depth
    }

    fn visibility_threshold(&self) -> f32 {
        self.config.visibility_threshold
    }
}

//! Pure single-exercise workout-sequence state machine.
//!
//! The immersive workout pages used to own their stage rules in
//! `raiden-app::workout` next to Bevy resources. This crate carries those rules
//! without Bevy, rendering, file I/O, audio or a system clock:
//!
//! ```text
//! Demonstration ─► StationCheck ─► [Countdown] ─► Training ─► Rest ─┐
//!                        │              │            │              │
//!                        │              │            │              │
//!                        │              │            └──► AwaitingSave ─► Summary
//!                        │              └──► StationCheck            (≥ 1 set)
//!                        └──────────────────────────────────────────► Ended
//!                                                                     (0 sets)
//! ```
//!
//! The caller forwards user/analyzer events together with the event timestamp
//! (a capture timestamp or a Bevy frame delta). Every decision — which stage
//! comes next, how much countdown is left, whether a rep counts, what the
//! summary page must show — is made here; the machine never asks for the
//! clock, the file system or a window.
//!
//! # Save before summary
//!
//! A finished practice with at least one set stops in [`Stage::AwaitingSave`]
//! and exposes a [`PendingRecord`]. The caller writes it, then reports
//! [`FlowEvent::RecordSaved`] or [`FlowEvent::RecordSaveFailed`]. Only then
//! does the machine enter [`Stage::Summary`], carrying the
//! [`SaveStatus`] the page must render. A practice that never finishes a set
//! goes to [`Stage::Ended`] and never produces a record.

use std::time::Duration;

use raiden_domain::{REST_EXTEND_SECONDS, REST_SECONDS_MAX, REST_SECONDS_MIN, RestTimer};
use raiden_exercise::{ExerciseId, MetricValue, SetEndReason, SetSummary};
use raiden_history::{Feel, PlanSnapshot, RecordMode, TrainingRecord};

mod day;
pub use day::{
    DEFAULT_INTER_EXERCISE_REST_SECONDS, DayConfig, DayExercise, DayExerciseOutcome, DayFlow,
    INTER_EXERCISE_REST_EXTEND_SECONDS, MAX_INTER_EXERCISE_REST_SECONDS,
    MIN_INTER_EXERCISE_REST_SECONDS,
};

/// Upper bound accepted for the configured set count. The UI only offers 1–5,
/// but the record schema already allows up to 12 sets.
pub const MAX_TOTAL_SETS: u8 = 12;

/// Automatic countdown after the station unlocks (#26): the product spec is a
/// three-second voice + visual countdown before the first set starts.
pub const AUTO_COUNTDOWN_SECONDS: u64 = 3;

/// Rep indices that always get a short spoken count (#28). The last two reps
/// are added on top of these, derived from the set target.
pub const REP_MILESTONES: [u8; 3] = [3, 5, 8];

/// Range the rest page's "next set target" stepper may reach. The app clamps
/// to the exercise's own safe range first; this is the last line of defence so
/// a bad caller can never create a zero- or absurd-target set.
pub const TARGET_REPS_MIN: u8 = 1;
/// Upper bound for the rest page's next-set target adjustment.
pub const TARGET_REPS_MAX: u8 = 99;

/// Whether `reps` is one of the spoken milestones for a set targeting
/// `target_reps`: the fixed 3/5/8 marks plus the last two reps.
pub fn is_rep_milestone(reps: u8, target_reps: u8) -> bool {
    REP_MILESTONES.contains(&reps)
        || (target_reps > 0 && (reps == target_reps || reps.saturating_add(1) == target_reps))
}

/// One stage of a single exercise practice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stage {
    /// Opening 3D demonstration and narration.
    Demonstration,
    /// Framing self-check before the next set unlocks.
    StationCheck,
    /// Optional automatic countdown between the locked station and training.
    /// The current app configures a zero-length countdown, so it behaves
    /// exactly like entering [`Self::Training`] directly (issue #24 keeps the
    /// pre-extraction behaviour). A non-zero countdown is fully supported.
    Countdown,
    /// Live counting for the current set.
    Training,
    /// Between-set rest countdown showing the finished set's summary.
    Rest,
    /// Rest between two exercises of the same training day (#45). The day
    /// flow owns its timer; the page announces the next exercise and its
    /// camera position.
    InterExerciseRest,
    /// The practice finished with at least one set; the pending record must be
    /// written before the summary page can be shown.
    AwaitingSave,
    /// The record write was attempted; the page renders [`SaveStatus`].
    Summary,
    /// The user left before finishing a single set; nothing is written.
    Ended,
}

impl Stage {
    /// Whether the practice can no longer advance without a new session.
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Summary | Self::Ended)
    }

    /// Whether the stage is one of the workout pages that can be left by
    /// routing to another stage's screen.
    pub const fn is_workout(self) -> bool {
        matches!(
            self,
            Self::Demonstration
                | Self::StationCheck
                | Self::Countdown
                | Self::Training
                | Self::Rest
                | Self::InterExerciseRest
        )
    }
}

/// Whether the finished record reached the disk in this run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SaveStatus {
    /// No write was requested yet (the practice is still running, or has no
    /// completed set).
    #[default]
    NotRequested,
    /// The caller must write [`PendingRecord`] and report the outcome.
    Pending,
    /// The record was written and survives a restart.
    Saved,
    /// The write failed; the summary page shows the inline failure message.
    Failed,
}

/// Configuration for one single-exercise practice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowConfig {
    /// Assessed practice or the no-recognition companion mode (#30). In
    /// `demo_only` the flow itself counts manual completions, skips the
    /// station check/countdown and never accepts analyzer metrics.
    pub mode: RecordMode,
    /// Exercise being practiced. Assessed summaries carry their own id; the
    /// manual companion summary uses this one.
    pub exercise_id: ExerciseId,
    /// Requested set count, clamped to 1–[`MAX_TOTAL_SETS`].
    pub total_sets: u8,
    /// Target effective reps per set (the analyzer enforces its own range).
    pub target_reps: u8,
    /// Between-set rest in seconds, clamped to 60–90.
    pub rest_seconds: u16,
    /// Automatic countdown after the station locks. Zero means "start the set
    /// immediately", which is the behaviour issue #24 must preserve.
    pub countdown: Duration,
    /// Extra rest added by "+15 秒"; defaults to the shared 15 seconds.
    pub rest_extend: Duration,
}

impl FlowConfig {
    /// Assessed practice with no automatic countdown.
    pub fn new(total_sets: u8, target_reps: u8, rest_seconds: u16) -> Self {
        Self {
            mode: RecordMode::Assessed,
            exercise_id: ExerciseId::GobletSquat,
            total_sets,
            target_reps,
            rest_seconds,
            countdown: Duration::ZERO,
            rest_extend: Duration::from_secs(REST_EXTEND_SECONDS),
        }
    }

    /// Selects the exercise whose manual companion summary is recorded.
    pub fn with_exercise(mut self, exercise_id: ExerciseId) -> Self {
        self.exercise_id = exercise_id;
        self
    }

    /// No-recognition companion mode entry (#30). Manual "完成一次" / "完成本组"
    /// events drive the set; the finished record stores `mode = demo_only` and
    /// no posture metrics.
    pub fn demo_only(mut self) -> Self {
        self.mode = RecordMode::DemoOnly;
        self
    }

    /// Enables the automatic countdown (3 seconds in the #21 product spec).
    pub fn with_countdown(mut self, countdown: Duration) -> Self {
        self.countdown = countdown;
        self
    }

    /// The default automatic-start configuration: a three-second countdown.
    pub fn with_auto_countdown(mut self) -> Self {
        self.countdown = Duration::from_secs(AUTO_COUNTDOWN_SECONDS);
        self
    }
}

/// Everything the sequence reacts to. Every call to [`FlowMachine::handle`]
/// carries the event timestamp separately, so the machine can express "how
/// long the pause lasted" without reading a clock.
#[derive(Debug, Clone, PartialEq)]
pub enum FlowEvent {
    /// The opening demonstration played to the end.
    DemonstrationFinished,
    /// The user skipped the opening demonstration.
    DemonstrationSkipped,
    /// "重新观看开场示范" from the station check.
    ReviewDemonstration,
    /// The framing check unlocked: start the countdown or the set.
    StationLocked,
    /// Required keypoints left the frame while the countdown was running.
    StationLost,
    /// Advance the automatic countdown by the carried delta.
    CountdownTick(Duration),
    /// `Space` or an out-of-frame event cancelled the countdown.
    CountdownCancelled,
    /// One effective rep was counted by the analyzer.
    RepCompleted,
    /// One manually completed rep in `demo_only` mode.
    ManualRepCompleted,
    /// The current set ended, at the target or manually. The analyzer's
    /// summary rides on the event so the flow owns the pending record.
    SetFinished(SetSummary),
    /// The user tapped "完成本组" in `demo_only` mode. The flow builds the
    /// zero-metric summary from the manual completion count.
    ManualSetFinished,
    /// Switch this practice to the no-recognition companion mode (#30)
    /// without losing the sets already finished. Used when the camera is
    /// missing, permission is denied or the device disconnects mid-session.
    SwitchToDemoOnly,
    /// Advance the between-set rest countdown by the carried delta.
    RestTick(Duration),
    /// "+15 秒".
    RestExtended,
    /// "提前开始下一组".
    RestSkipped,
    /// Rest-page stepper: change the next set's target effective reps. The
    /// override covers that one upcoming set; the persisted defaults are
    /// never written.
    NextTargetAdjusted(u8),
    /// Freeze counting, the countdown and voice.
    Pause,
    /// Continue without backfilling the paused interval.
    Resume,
    /// Stop for good: save + summary when at least one set finished,
    /// otherwise home.
    EndSession,
    /// Skip the current exercise and continue with the rest of the training
    /// day (#45). Finished sets are kept as a partial record; a skip with zero
    /// sets writes nothing.
    SkipExercise,
    /// "重做本组": discard the in-progress set and go back to the station
    /// check with the same set number.
    RedoSet,
    /// One-tap feel on the summary page.
    FeelSelected(Feel),
    /// Optional note on the summary page.
    NoteEdited(String),
    /// The caller wrote [`PendingRecord`] successfully.
    RecordSaved,
    /// The caller could not write [`PendingRecord`].
    RecordSaveFailed,
}

/// A voice or on-screen prompt the caller should emit. Prompts are pure data:
/// the machine never touches the voice backend.
#[derive(Debug, Clone, PartialEq)]
pub enum FlowPrompt {
    /// The demonstration finished or was skipped.
    DemonstrationFinished,
    /// The automatic countdown started.
    CountdownStarted {
        /// Whole seconds requested by the configuration.
        seconds: u8,
    },
    /// The countdown crossed a whole-second boundary. Emitted once per
    /// remaining second (for example `2` then `1` for a three-second
    /// countdown); the start value comes from [`Self::CountdownStarted`].
    CountdownSecond {
        /// Whole seconds still left.
        remaining_seconds: u8,
    },
    /// The countdown was cancelled; the station check is required again.
    CountdownCancelled,
    /// The set started.
    TrainingStarted {
        /// 1-based set number.
        set: u8,
        /// Target reps for this set.
        target_reps: u8,
    },
    /// One effective rep was counted.
    RepCounted {
        /// Reps counted so far in the set.
        reps: u8,
        /// Target reps for this set.
        target_reps: u8,
    },
    /// One effective rep landed on a spoken milestone (3/5/8 or the last two
    /// reps). The caller submits it with [`raiden_cue::SpeechPriority::RepCount`];
    /// a dropped milestone is never replayed.
    RepMilestone {
        /// Reps counted so far in the set.
        reps: u8,
        /// Target reps for this set.
        target_reps: u8,
    },
    /// A set finished and was added to the pending record.
    SetFinished {
        /// 1-based set number.
        set: u8,
        /// Counted effective reps.
        reps: u8,
        /// Target reps for this set.
        target_reps: u8,
        /// Whether the target or the user ended the set.
        reason: SetEndReason,
    },
    /// The rest countdown started.
    RestStarted {
        /// Configured rest seconds.
        seconds: u16,
    },
    /// The rest countdown was extended.
    RestExtended {
        /// Whole seconds left after the extension.
        remaining_seconds: u64,
    },
    /// The rest countdown was skipped.
    RestSkipped,
    /// The next set's target effective reps changed from the rest page.
    NextTargetAdjusted {
        /// 1-based set number that will use the new target.
        set: u8,
        /// New target effective reps for that set.
        target_reps: u8,
    },
    /// Ten seconds of rest remain (voice reminder).
    RestTenSeconds,
    /// Five seconds of rest remain (voice reminder).
    RestFiveSeconds,
    /// The rest countdown reached zero.
    RestFinished,
    /// Counting, countdown and voice must stop.
    Paused,
    /// Counting and countdown continue; the partial rep was discarded.
    Resumed {
        /// How long the practice was paused.
        paused_for: Duration,
    },
    /// The in-progress set was discarded and the station check is required.
    SetDiscarded {
        /// 1-based set number, unchanged.
        set: u8,
    },
    /// The record is ready to be written.
    RecordReady,
    /// The record was written.
    RecordSaved,
    /// The record could not be written; the summary shows the failure.
    RecordSaveFailed,
    /// The summary page's feel/note changed; apply it to the written record.
    SummaryEdited {
        /// Latest one-tap feel.
        feel: Option<Feel>,
        /// Latest optional note.
        note: Option<String>,
    },
    /// The practice ended without a single completed set.
    SessionDiscarded,
    /// The practice switched to the no-recognition companion mode.
    DemoOnlyEnabled,
    /// A new exercise of the training day started (day flow only).
    ExerciseStarted {
        /// Zero-based slot index.
        index: usize,
        /// Exercise that just started.
        exercise_id: ExerciseId,
    },
    /// The current exercise was explicitly skipped with zero sets; the next
    /// exercise (or the day summary) follows at once.
    ExerciseSkipped {
        /// Skipped exercise.
        exercise_id: ExerciseId,
    },
    /// The inter-exercise rest started before the next exercise.
    InterExerciseRestStarted {
        /// Configured rest seconds.
        seconds: u16,
        /// Zero-based index of the next exercise.
        next_index: usize,
        /// Next exercise to practice.
        next_exercise: ExerciseId,
    },
    /// The inter-exercise rest was extended by "+15 秒".
    InterExerciseRestExtended {
        /// Whole seconds left after the extension.
        remaining_seconds: u64,
    },
    /// The inter-exercise rest was ended early ("提前开始下一动作").
    InterExerciseRestSkipped,
    /// The inter-exercise rest reached zero.
    InterExerciseRestFinished {
        /// Zero-based index of the exercise that starts now.
        index: usize,
        /// Exercise that starts now.
        exercise_id: ExerciseId,
    },
    /// Ten seconds of the inter-exercise rest remain (voice reminder).
    InterRestTenSeconds,
    /// Five seconds of the inter-exercise rest remain (voice reminder).
    InterRestFiveSeconds,
    /// Every exercise of the day reached the day summary.
    DaySummaryReady,
}

/// The record content the flow produces before the app stamps wall-clock
/// identity and writes it.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingRecord {
    /// Exercise of every set in [`Self::sets`].
    pub exercise_id: ExerciseId,
    /// Assessed or no-recognition companion mode.
    pub mode: RecordMode,
    /// Configured set count.
    pub total_sets: u8,
    /// Finished sets in order.
    pub sets: Vec<SetSummary>,
}

impl PendingRecord {
    /// Builds the persisted record. `session_group`, the unix timestamps and
    /// the optional plan snapshot are wall-clock/identity data the app owns;
    /// the flow never reads a clock.
    pub fn to_training_record(
        &self,
        session_group: u64,
        started_at_unix_seconds: i64,
        finished_at_unix_seconds: i64,
        plan: Option<PlanSnapshot>,
    ) -> Option<TrainingRecord> {
        TrainingRecord::from_summaries(
            session_group,
            started_at_unix_seconds,
            finished_at_unix_seconds,
            plan,
            self.mode,
            self.total_sets,
            &self.sets,
        )
    }
}

/// Deterministic stage, pause, rest and save-gate state for one practice.
#[derive(Debug, Clone)]
pub struct FlowMachine {
    config: FlowConfig,
    stage: Stage,
    paused: bool,
    pause_started_at: Option<Duration>,
    current_reps: u8,
    /// Target for the current set, or the next set while resting. Adjusted
    /// only through [`FlowEvent::NextTargetAdjusted`]; the original
    /// configuration in [`Self::config`] is never rewritten.
    target_reps: u8,
    /// Whether the upcoming set received a rest-page target override. The
    /// override covers exactly one set, then the configured target returns.
    next_target_adjusted: bool,
    sets: Vec<SetSummary>,
    rest: Option<RestTimer>,
    rest_ten_announced: bool,
    rest_five_announced: bool,
    countdown: Duration,
    save: SaveStatus,
    feel: Option<Feel>,
    note: Option<String>,
}

impl FlowMachine {
    /// Starts a fresh practice at the opening demonstration.
    ///
    /// `config.total_sets` is clamped to 1–[`MAX_TOTAL_SETS`] and
    /// `config.rest_seconds` to the shared 60–90 second range.
    pub fn new(config: FlowConfig) -> Self {
        Self {
            config: FlowConfig {
                total_sets: config.total_sets.clamp(1, MAX_TOTAL_SETS),
                rest_seconds: config
                    .rest_seconds
                    .clamp(REST_SECONDS_MIN, REST_SECONDS_MAX),
                ..config
            },
            stage: Stage::Demonstration,
            paused: false,
            pause_started_at: None,
            current_reps: 0,
            target_reps: config.target_reps,
            next_target_adjusted: false,
            sets: Vec::new(),
            rest: None,
            rest_ten_announced: false,
            rest_five_announced: false,
            countdown: Duration::ZERO,
            save: SaveStatus::NotRequested,
            feel: None,
            note: None,
        }
    }

    /// Applies one timestamped event.
    ///
    /// Events that do not belong to the current stage are ignored, so the app
    /// can forward every button press and shortcut without guarding each one.
    /// `at` is the event timestamp from the capture/frame stream; the machine
    /// only uses it to measure pause time.
    pub fn handle(&mut self, at: Duration, event: FlowEvent) -> Vec<FlowPrompt> {
        let mut prompts = Vec::new();
        match event {
            FlowEvent::DemonstrationFinished | FlowEvent::DemonstrationSkipped => {
                if self.stage == Stage::Demonstration {
                    prompts.push(FlowPrompt::DemonstrationFinished);
                    if self.is_demo_only() {
                        // No station check without a camera: the manual
                        // companion starts counting immediately.
                        self.stage = Stage::StationCheck;
                        self.start_set(&mut prompts);
                    } else {
                        self.stage = Stage::StationCheck;
                    }
                }
            }
            FlowEvent::ReviewDemonstration => {
                if self.stage == Stage::StationCheck && !self.is_demo_only() {
                    self.stage = Stage::Demonstration;
                }
            }
            FlowEvent::StationLocked => {
                if self.stage == Stage::StationCheck {
                    self.start_set(&mut prompts);
                }
            }
            FlowEvent::StationLost | FlowEvent::CountdownCancelled => {
                if self.stage == Stage::Countdown {
                    self.stage = Stage::StationCheck;
                    self.countdown = Duration::ZERO;
                    prompts.push(FlowPrompt::CountdownCancelled);
                }
            }
            FlowEvent::CountdownTick(delta) => {
                if self.stage == Stage::Countdown {
                    self.tick_countdown(delta, &mut prompts);
                }
            }
            FlowEvent::RepCompleted => {
                if self.stage == Stage::Training && !self.paused && !self.is_demo_only() {
                    self.count_rep(&mut prompts);
                }
            }
            FlowEvent::ManualRepCompleted => {
                if self.stage == Stage::Training && !self.paused && self.is_demo_only() {
                    self.count_rep(&mut prompts);
                }
            }
            FlowEvent::SetFinished(summary) => {
                if !self.is_demo_only() {
                    self.finish_set(summary, &mut prompts);
                }
            }
            FlowEvent::ManualSetFinished => {
                if self.stage == Stage::Training && !self.paused && self.is_demo_only() {
                    let summary = self.manual_summary();
                    self.finish_set(summary, &mut prompts);
                }
            }
            FlowEvent::SwitchToDemoOnly => {
                self.switch_to_demo_only(&mut prompts);
            }
            FlowEvent::RestTick(delta) => {
                if self.stage == Stage::Rest {
                    self.tick_rest(delta, &mut prompts);
                }
            }
            FlowEvent::RestExtended => {
                if self.stage == Stage::Rest {
                    if let Some(rest) = self.rest.as_mut() {
                        rest.add(self.config.rest_extend);
                    }
                    let remaining = self.rest_remaining_seconds();
                    // New time beyond a threshold means the reminder may play
                    // again when the countdown reaches it once more.
                    if remaining > 10 {
                        self.rest_ten_announced = false;
                    }
                    if remaining > 5 {
                        self.rest_five_announced = false;
                    }
                    prompts.push(FlowPrompt::RestExtended {
                        remaining_seconds: remaining,
                    });
                }
            }
            FlowEvent::RestSkipped => {
                if self.stage == Stage::Rest {
                    if let Some(rest) = self.rest.as_mut() {
                        rest.finish_early();
                    }
                    prompts.push(FlowPrompt::RestSkipped);
                    self.leave_rest(&mut prompts);
                }
            }
            FlowEvent::NextTargetAdjusted(target_reps) => {
                if self.stage == Stage::Rest {
                    self.target_reps = target_reps.clamp(TARGET_REPS_MIN, TARGET_REPS_MAX);
                    self.next_target_adjusted = true;
                    prompts.push(FlowPrompt::NextTargetAdjusted {
                        set: self.completed_sets().saturating_add(1),
                        target_reps: self.target_reps,
                    });
                }
            }
            FlowEvent::Pause => {
                self.pause(at, &mut prompts);
            }
            FlowEvent::Resume => {
                self.resume(at, &mut prompts);
            }
            FlowEvent::EndSession => {
                self.end_session(&mut prompts);
            }
            // Day-level intent (#45): a single exercise has nothing to skip
            // to, so the machine ignores it instead of failing.
            FlowEvent::SkipExercise => {}
            FlowEvent::RedoSet => {
                self.redo_set(&mut prompts);
            }
            FlowEvent::FeelSelected(feel) => {
                if matches!(self.stage, Stage::AwaitingSave | Stage::Summary) {
                    self.feel = Some(feel);
                    prompts.push(self.summary_edited());
                }
            }
            FlowEvent::NoteEdited(note) => {
                if matches!(self.stage, Stage::AwaitingSave | Stage::Summary) {
                    let trimmed = note.trim();
                    self.note = if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_string())
                    };
                    prompts.push(self.summary_edited());
                }
            }
            FlowEvent::RecordSaved => {
                if self.stage == Stage::AwaitingSave {
                    self.stage = Stage::Summary;
                    self.save = SaveStatus::Saved;
                    prompts.push(FlowPrompt::RecordSaved);
                }
            }
            FlowEvent::RecordSaveFailed => {
                if self.stage == Stage::AwaitingSave {
                    self.stage = Stage::Summary;
                    self.save = SaveStatus::Failed;
                    prompts.push(FlowPrompt::RecordSaveFailed);
                }
            }
        }
        prompts
    }

    fn count_rep(&mut self, prompts: &mut Vec<FlowPrompt>) {
        self.current_reps = self.current_reps.saturating_add(1);
        prompts.push(FlowPrompt::RepCounted {
            reps: self.current_reps,
            target_reps: self.target_reps,
        });
        if is_rep_milestone(self.current_reps, self.target_reps) {
            prompts.push(FlowPrompt::RepMilestone {
                reps: self.current_reps,
                target_reps: self.target_reps,
            });
        }
    }

    /// Zero-metric summary for a manually finished companion set.
    fn manual_summary(&self) -> SetSummary {
        SetSummary {
            exercise_id: self.config.exercise_id,
            reps: self.current_reps,
            target_reps: self.target_reps,
            reason: SetEndReason::Manual,
            attempts: u32::from(self.current_reps),
            metrics: [MetricValue { value: 0.0 }; 3],
            average_phase_seconds: [0.0; 2],
            advice: [String::new(), String::new(), String::new()],
        }
    }

    fn switch_to_demo_only(&mut self, prompts: &mut Vec<FlowPrompt>) {
        if self.stage.is_terminal() || self.stage == Stage::AwaitingSave {
            return;
        }
        if self.is_demo_only() {
            return;
        }
        self.config.mode = RecordMode::DemoOnly;
        prompts.push(FlowPrompt::DemoOnlyEnabled);
        match self.stage {
            Stage::Demonstration | Stage::StationCheck | Stage::Countdown => {
                // The station check needs a camera; the companion starts at
                // the next set immediately and keeps the completed sets.
                self.stage = Stage::StationCheck;
                self.countdown = Duration::ZERO;
                self.start_set(prompts);
            }
            Stage::Training | Stage::Rest => {
                // Keep the current stage and count; the next taps use the
                // manual "完成一次 / 完成本组" controls.
            }
            Stage::AwaitingSave | Stage::Summary | Stage::Ended | Stage::InterExerciseRest => {}
        }
    }

    fn start_set(&mut self, prompts: &mut Vec<FlowPrompt>) {
        self.current_reps = 0;
        if self.is_demo_only() || self.config.countdown.is_zero() {
            self.stage = Stage::Training;
            prompts.push(FlowPrompt::TrainingStarted {
                set: self.current_set(),
                target_reps: self.target_reps,
            });
        } else {
            self.stage = Stage::Countdown;
            self.countdown = self.config.countdown;
            prompts.push(FlowPrompt::CountdownStarted {
                seconds: self.countdown.as_secs().min(u64::from(u8::MAX)) as u8,
            });
        }
    }

    fn tick_countdown(&mut self, delta: Duration, prompts: &mut Vec<FlowPrompt>) {
        if self.paused {
            return;
        }
        let before = self.countdown_whole_seconds();
        self.countdown = self.countdown.saturating_sub(delta);
        if self.countdown.is_zero() {
            self.stage = Stage::Training;
            prompts.push(FlowPrompt::TrainingStarted {
                set: self.current_set(),
                target_reps: self.target_reps,
            });
            return;
        }
        let after = self.countdown_whole_seconds();
        if after < before && after > 0 {
            prompts.push(FlowPrompt::CountdownSecond {
                remaining_seconds: after,
            });
        }
    }

    fn countdown_whole_seconds(&self) -> u8 {
        let millis = self.countdown.as_millis();
        let seconds = millis.div_ceil(1_000);
        seconds.min(u128::from(u8::MAX)) as u8
    }

    fn finish_set(&mut self, summary: SetSummary, prompts: &mut Vec<FlowPrompt>) {
        if self.stage != Stage::Training || self.paused {
            return;
        }
        self.current_reps = summary.reps;
        prompts.push(FlowPrompt::SetFinished {
            set: self.completed_sets().saturating_add(1),
            reps: summary.reps,
            target_reps: summary.target_reps,
            reason: summary.reason,
        });
        self.sets.push(summary);
        // A rest-page adjustment covers exactly the set that just finished;
        // the following rest page shows the configured target again.
        if self.next_target_adjusted {
            self.target_reps = self.config.target_reps;
            self.next_target_adjusted = false;
        }
        if self.completed_sets() >= self.config.total_sets {
            self.begin_save(prompts);
        } else {
            self.stage = Stage::Rest;
            self.rest = Some(RestTimer::new(self.config.rest_seconds));
            self.rest_ten_announced = false;
            self.rest_five_announced = false;
            prompts.push(FlowPrompt::RestStarted {
                seconds: self.config.rest_seconds,
            });
        }
    }

    fn tick_rest(&mut self, delta: Duration, prompts: &mut Vec<FlowPrompt>) {
        if self.paused {
            return;
        }
        let finished = self.rest.as_mut().is_some_and(|rest| rest.tick(delta));
        if finished {
            prompts.push(FlowPrompt::RestFinished);
            self.leave_rest(prompts);
            return;
        }
        let remaining = self.rest_remaining_seconds();
        let five_due = !self.rest_five_announced && remaining <= 5;
        let ten_due = !self.rest_ten_announced && remaining <= 10;
        if five_due {
            // One frame may jump over both thresholds (for example after a
            // stalled render loop). The arbiter allows at most one sentence,
            // so the more urgent five-second line wins and the ten-second one
            // is marked spoken instead of arriving late on the next tick.
            self.rest_ten_announced = true;
            self.rest_five_announced = true;
            prompts.push(FlowPrompt::RestFiveSeconds);
        } else if ten_due {
            self.rest_ten_announced = true;
            prompts.push(FlowPrompt::RestTenSeconds);
        }
    }

    fn leave_rest(&mut self, prompts: &mut Vec<FlowPrompt>) {
        self.rest = None;
        self.paused = false;
        self.pause_started_at = None;
        self.stage = Stage::StationCheck;
        if self.is_demo_only() {
            // No camera to frame: the next set starts manually right away.
            self.start_set(prompts);
        }
    }

    fn pause(&mut self, at: Duration, prompts: &mut Vec<FlowPrompt>) {
        if self.paused || !matches!(self.stage, Stage::Training | Stage::Rest | Stage::Countdown) {
            return;
        }
        self.paused = true;
        self.pause_started_at = Some(at);
        if let Some(rest) = self.rest.as_mut() {
            rest.pause();
        }
        prompts.push(FlowPrompt::Paused);
    }

    fn resume(&mut self, at: Duration, prompts: &mut Vec<FlowPrompt>) {
        if !self.paused {
            return;
        }
        let paused_for = self
            .pause_started_at
            .map_or(Duration::ZERO, |started| at.saturating_sub(started));
        self.paused = false;
        self.pause_started_at = None;
        // The in-progress rep is discarded by the caller (analyzer interrupt);
        // the pause interval is never backfilled.
        if let Some(rest) = self.rest.as_mut() {
            rest.resume();
        }
        prompts.push(FlowPrompt::Resumed { paused_for });
    }

    fn redo_set(&mut self, prompts: &mut Vec<FlowPrompt>) {
        if self.stage != Stage::Training {
            return;
        }
        self.current_reps = 0;
        self.paused = false;
        self.pause_started_at = None;
        self.rest = None;
        prompts.push(FlowPrompt::SetDiscarded {
            set: self.current_set(),
        });
        if self.is_demo_only() {
            self.stage = Stage::StationCheck;
            self.start_set(prompts);
        } else {
            self.stage = Stage::StationCheck;
        }
    }

    fn end_session(&mut self, prompts: &mut Vec<FlowPrompt>) {
        if !self.stage.is_workout() {
            return;
        }
        self.paused = false;
        self.pause_started_at = None;
        self.rest = None;
        self.countdown = Duration::ZERO;
        // The half-finished set is discarded, exactly like a redo.
        self.current_reps = 0;
        if self.sets.is_empty() {
            self.stage = Stage::Ended;
            prompts.push(FlowPrompt::SessionDiscarded);
        } else {
            self.begin_save(prompts);
        }
    }

    fn begin_save(&mut self, prompts: &mut Vec<FlowPrompt>) {
        if self.sets.is_empty() {
            self.stage = Stage::Ended;
            prompts.push(FlowPrompt::SessionDiscarded);
            return;
        }
        self.stage = Stage::AwaitingSave;
        self.save = SaveStatus::Pending;
        self.rest = None;
        self.paused = false;
        self.pause_started_at = None;
        prompts.push(FlowPrompt::RecordReady);
    }

    fn summary_edited(&self) -> FlowPrompt {
        FlowPrompt::SummaryEdited {
            feel: self.feel,
            note: self.note.clone(),
        }
    }

    /// Current stage.
    pub fn stage(&self) -> Stage {
        self.stage
    }

    /// Whether the practice reached a terminal stage.
    pub fn is_terminal(&self) -> bool {
        self.stage.is_terminal()
    }

    /// Whether the stage machine is paused. Counting, the countdown, rest and
    /// voice are frozen until [`FlowEvent::Resume`].
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Whether the live counting stage currently accepts reps.
    pub fn is_training(&self) -> bool {
        self.stage == Stage::Training
    }

    /// Whether the between-set rest timer is running.
    pub fn is_resting(&self) -> bool {
        self.stage == Stage::Rest
    }

    /// Whether the record is waiting for the caller's write.
    pub fn is_awaiting_save(&self) -> bool {
        self.stage == Stage::AwaitingSave
    }

    /// Reps counted in the current (or just-finished) set.
    pub fn current_reps(&self) -> u8 {
        self.current_reps
    }

    /// Sets that finished, regardless of whether they hit the target.
    pub fn completed_sets(&self) -> u8 {
        self.sets.len().min(usize::from(u8::MAX)) as u8
    }

    /// Finished set summaries in order.
    pub fn summaries(&self) -> &[SetSummary] {
        &self.sets
    }

    /// Record content waiting for the caller's write. Available only once the
    /// practice reached the save gate or the summary, and only with at least
    /// one finished set.
    pub fn pending_record(&self) -> Option<PendingRecord> {
        if self.sets.is_empty() || !matches!(self.stage, Stage::AwaitingSave | Stage::Summary) {
            return None;
        }
        Some(PendingRecord {
            exercise_id: self.sets[0].exercise_id,
            mode: self.config.mode,
            total_sets: self.config.total_sets,
            sets: self.sets.clone(),
        })
    }

    /// Write outcome the summary page must render.
    pub fn save_status(&self) -> SaveStatus {
        self.save
    }

    /// Latest one-tap feel selected on the summary page.
    pub fn feel(&self) -> Option<Feel> {
        self.feel
    }

    /// Latest note edited on the summary page.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Configured set count for this practice.
    pub fn total_sets(&self) -> u8 {
        self.config.total_sets
    }

    /// Target effective reps for the current set (or the upcoming set while
    /// resting). Starts from the configured target; a rest-page adjustment
    /// overrides exactly the next set, then the configured target returns.
    pub fn target_reps(&self) -> u8 {
        self.target_reps
    }

    /// Whether the practice records assessed metrics or the companion mode.
    pub fn mode(&self) -> RecordMode {
        self.config.mode
    }

    /// Whether this practice currently runs in the no-recognition companion
    /// mode (`demo_only`, #30).
    pub fn is_demo_only(&self) -> bool {
        self.config.mode == RecordMode::DemoOnly
    }

    /// Configured between-set rest in seconds, clamped to 60–90.
    pub fn rest_seconds(&self) -> u16 {
        self.config.rest_seconds
    }

    /// Whole seconds left on the rest countdown; `0` outside a rest stage.
    pub fn rest_remaining_seconds(&self) -> u64 {
        self.rest
            .as_ref()
            .map(RestTimer::remaining_seconds)
            .unwrap_or(0)
    }

    /// Countdown left before the set starts; `0` outside the countdown stage.
    pub fn countdown_remaining(&self) -> Duration {
        if self.stage == Stage::Countdown {
            self.countdown
        } else {
            Duration::ZERO
        }
    }

    /// 1-based set number shown while training or resting. During rest it is
    /// the set that just finished; after the last set it is the total.
    pub fn current_set(&self) -> u8 {
        match self.stage {
            Stage::Rest | Stage::AwaitingSave | Stage::Summary | Stage::Ended => {
                self.completed_sets().max(1)
            }
            _ => self
                .completed_sets()
                .saturating_add(1)
                .min(self.config.total_sets.max(1)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn construction_clamps_sets_and_rest() {
        let flow = FlowMachine::new(FlowConfig::new(0, 10, 5));
        assert_eq!(flow.stage(), Stage::Demonstration);
        assert_eq!(flow.total_sets(), 1);
        assert_eq!(flow.rest_seconds(), 60);
        assert_eq!(flow.mode(), RecordMode::Assessed);
        assert_eq!(flow.save_status(), SaveStatus::NotRequested);

        let flow = FlowMachine::new(FlowConfig::new(200, 10, 500));
        assert_eq!(flow.total_sets(), MAX_TOTAL_SETS);
        assert_eq!(flow.rest_seconds(), 90);
        assert_eq!(flow.current_set(), 1);
    }

    #[test]
    fn demo_only_is_an_entry_point_only() {
        let flow = FlowMachine::new(FlowConfig::new(3, 10, 60).demo_only());
        assert_eq!(flow.mode(), RecordMode::DemoOnly);
    }

    #[test]
    fn a_configured_countdown_can_be_cancelled() {
        let mut flow =
            FlowMachine::new(FlowConfig::new(1, 10, 60).with_countdown(Duration::from_secs(3)));
        flow.handle(Duration::ZERO, FlowEvent::DemonstrationFinished);
        flow.handle(Duration::ZERO, FlowEvent::StationLocked);
        assert_eq!(flow.stage(), Stage::Countdown);
        flow.handle(Duration::ZERO, FlowEvent::CountdownCancelled);
        assert_eq!(flow.stage(), Stage::StationCheck);
    }
}

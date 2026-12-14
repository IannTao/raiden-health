//! Sequential multi-exercise training day (#45).
//!
//! A plan training day can hold several exercises. `raiden-flow::FlowMachine`
//! owns one exercise; [`DayFlow`] owns the day: it drives the exercises in
//! order, inserts the inter-exercise rest (90 seconds by default) that
//! announces the next exercise, records a skipped / partially finished
//! exercise correctly and only then hands over to the day summary.
//!
//! ```text
//! Exercise A: demo ─► station ─► training ─► set rest ─► … ─► save gate
//!                                                        │
//!                        ┌───────────────────────────────┘
//!                        ▼
//!               inter-exercise rest (90 s, +15 s / start early / skip next)
//!                        │
//!                        ▼
//! Exercise B: demo ─► station ─► … ─► save gate
//!                        │
//!                        ▼
//!                 day summary (≥ 1 finished set somewhere)
//!                 home, nothing written (0 sets everywhere)
//! ```
//!
//! Every rule here is deterministic and clock-free: the caller forwards
//! timestamped events and writes the [`PendingRecord`] the machine exposes at
//! each per-exercise save gate. Records of one day share the caller-allocated
//! `session_group`.

use std::time::Duration;

use raiden_exercise::ExerciseId;
use raiden_history::{Feel, RecordMode};

use crate::{
    AUTO_COUNTDOWN_SECONDS, FlowConfig, FlowEvent, FlowMachine, FlowPrompt, PendingRecord,
    SaveStatus, Stage,
};

/// Product default for the rest between two exercises of one training day.
pub const DEFAULT_INTER_EXERCISE_REST_SECONDS: u16 = 90;
/// Lower bound accepted for the inter-exercise rest.
pub const MIN_INTER_EXERCISE_REST_SECONDS: u16 = 30;
/// Upper bound accepted for the inter-exercise rest.
pub const MAX_INTER_EXERCISE_REST_SECONDS: u16 = 600;
/// Extra seconds added by "＋15 秒" on the inter-exercise rest page. It reuses
/// the shared between-set extension so the two pages behave identically.
pub const INTER_EXERCISE_REST_EXTEND_SECONDS: u64 = raiden_domain::REST_EXTEND_SECONDS;

/// One exercise slot of a training day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayExercise {
    /// Exercise to practice.
    pub exercise_id: ExerciseId,
    /// Requested sets, clamped by the inner flow to 1–[`crate::MAX_TOTAL_SETS`].
    pub total_sets: u8,
    /// Target effective reps for every set.
    pub target_reps: u8,
    /// Between-set rest, clamped to 60–90 by the inner flow.
    pub rest_seconds: u16,
    /// Assessed practice or no-recognition companion mode.
    pub mode: RecordMode,
}

impl DayExercise {
    /// Assessed exercise slot.
    pub fn new(
        exercise_id: ExerciseId,
        total_sets: u8,
        target_reps: u8,
        rest_seconds: u16,
    ) -> Self {
        Self {
            exercise_id,
            total_sets,
            target_reps,
            rest_seconds,
            mode: RecordMode::Assessed,
        }
    }

    /// Selects the no-recognition companion mode for this slot.
    pub fn in_mode(mut self, mode: RecordMode) -> Self {
        self.mode = mode;
        self
    }

    fn flow_config(&self, countdown: Duration) -> FlowConfig {
        let mut config = FlowConfig::new(self.total_sets, self.target_reps, self.rest_seconds)
            .with_exercise(self.exercise_id)
            .with_countdown(countdown);
        if self.mode == RecordMode::DemoOnly {
            config = config.demo_only();
        }
        config
    }
}

/// Everything the day sequence needs before the first exercise starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayConfig {
    /// Exercises in plan order. An empty list is inert (the day ends at once).
    pub exercises: Vec<DayExercise>,
    /// Rest between two exercises, clamped to
    /// [`MIN_INTER_EXERCISE_REST_SECONDS`]–[`MAX_INTER_EXERCISE_REST_SECONDS`].
    pub inter_exercise_rest_seconds: u16,
    /// Automatic countdown after each station lock; zero starts at once.
    pub countdown: Duration,
}

impl DayConfig {
    /// A day with the shared 90-second inter-exercise rest and no countdown.
    pub fn new(exercises: Vec<DayExercise>) -> Self {
        Self {
            exercises,
            inter_exercise_rest_seconds: DEFAULT_INTER_EXERCISE_REST_SECONDS,
            countdown: Duration::ZERO,
        }
    }

    /// One-exercise day, the shape the quick-start card and single-exercise
    /// plan days use.
    pub fn single(exercise: DayExercise) -> Self {
        Self::new(vec![exercise])
    }

    /// Sets the inter-exercise rest in seconds (clamped when the machine is
    /// built).
    pub fn with_inter_exercise_rest(mut self, seconds: u16) -> Self {
        self.inter_exercise_rest_seconds = seconds;
        self
    }

    /// Enables the automatic 3-second countdown after each station lock.
    pub fn with_auto_countdown(mut self) -> Self {
        self.countdown = Duration::from_secs(AUTO_COUNTDOWN_SECONDS);
        self
    }

    /// Enables an explicit countdown duration.
    pub fn with_countdown(mut self, countdown: Duration) -> Self {
        self.countdown = countdown;
        self
    }
}

/// What the day did with one exercise, for the plan gate and the summary page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayExerciseOutcome {
    /// Zero-based position in the plan day.
    pub index: usize,
    /// Exercise of the slot.
    pub exercise_id: ExerciseId,
    /// Target sets of the slot.
    pub target_sets: u8,
    /// Sets finished in this session (0 when skipped).
    pub completed_sets: u8,
    /// Assessed or companion mode.
    pub mode: RecordMode,
    /// The user explicitly skipped the exercise (no record is written).
    pub skipped: bool,
    /// History gets a record for this exercise (`completed_sets > 0`).
    pub recorded: bool,
    /// Every target set of this slot was finished.
    pub target_reached: bool,
}

impl DayExerciseOutcome {
    /// 「2/3 组」 label used by the summary rows.
    pub fn sets_label(&self) -> String {
        format!("{}/{} 组", self.completed_sets, self.target_sets)
    }
}

/// Which step follows the per-exercise save gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SaveIntent {
    /// Natural finish or explicit skip: continue with the rest of the day.
    Continue,
    /// "结束训练" on the whole day: summary right after this record.
    FinishDay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Exercise,
    Save,
    InterRest,
    Summary,
    Ended,
}

impl Phase {
    fn is_terminal(self) -> bool {
        matches!(self, Self::Summary | Self::Ended)
    }
}

/// Clock-free inter-exercise rest countdown. Its own tiny timer (rather than
/// `raiden_domain::RestTimer`) because the long rest may legally run past the
/// 60–90 second between-set range after a "+15 秒".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct InterRest {
    total_seconds: u16,
    remaining: Duration,
    paused: bool,
}

impl InterRest {
    fn new(seconds: u16) -> Self {
        let total_seconds = seconds.clamp(
            MIN_INTER_EXERCISE_REST_SECONDS,
            MAX_INTER_EXERCISE_REST_SECONDS,
        );
        Self {
            total_seconds,
            remaining: Duration::from_secs(u64::from(total_seconds)),
            paused: false,
        }
    }

    fn tick(&mut self, delta: Duration) -> bool {
        if self.paused {
            return false;
        }
        self.remaining = self.remaining.saturating_sub(delta);
        self.remaining.is_zero()
    }

    fn extend(&mut self) {
        self.remaining += Duration::from_secs(INTER_EXERCISE_REST_EXTEND_SECONDS);
    }

    fn remaining_seconds(&self) -> u64 {
        let millis = self.remaining.as_millis();
        u64::try_from(millis.div_ceil(1_000)).unwrap_or(u64::MAX)
    }
}

/// Deterministic stage, rest and save-gate state for one training day.
#[derive(Debug, Clone)]
pub struct DayFlow {
    config: DayConfig,
    current: usize,
    flow: FlowMachine,
    /// Sets finished this session for every slot.
    session_sets: Vec<u8>,
    /// Explicitly skipped slots.
    skipped: Vec<bool>,
    phase: Phase,
    save: SaveStatus,
    intent: SaveIntent,
    inter_rest: Option<InterRest>,
    /// The slot the inter-exercise rest is waiting for.
    next_index: usize,
    rest_ten_announced: bool,
    rest_five_announced: bool,
    feel: Option<Feel>,
    note: Option<String>,
}

impl DayFlow {
    /// Starts a fresh day at its first exercise's opening demonstration.
    ///
    /// `inter_exercise_rest_seconds` is clamped to
    /// [`MIN_INTER_EXERCISE_REST_SECONDS`]–[`MAX_INTER_EXERCISE_REST_SECONDS`]
    /// and every inner flow clamps sets / rest itself. An empty day starts in
    /// [`Stage::Ended`] so a broken plan can never trap the caller.
    pub fn new(config: DayConfig) -> Self {
        let DayConfig {
            exercises,
            inter_exercise_rest_seconds,
            countdown,
        } = config;
        let config = DayConfig {
            exercises,
            inter_exercise_rest_seconds: inter_exercise_rest_seconds.clamp(
                MIN_INTER_EXERCISE_REST_SECONDS,
                MAX_INTER_EXERCISE_REST_SECONDS,
            ),
            countdown,
        };
        let session_sets = vec![0; config.exercises.len()];
        let skipped = vec![false; config.exercises.len()];
        let (phase, flow) = match config.exercises.first() {
            Some(exercise) => (
                Phase::Exercise,
                FlowMachine::new(exercise.flow_config(countdown)),
            ),
            None => (Phase::Ended, FlowMachine::new(FlowConfig::new(1, 1, 60))),
        };
        Self {
            config,
            current: 0,
            flow,
            session_sets,
            skipped,
            phase,
            save: SaveStatus::NotRequested,
            intent: SaveIntent::Continue,
            inter_rest: None,
            next_index: 0,
            rest_ten_announced: false,
            rest_five_announced: false,
            feel: None,
            note: None,
        }
    }

    /// Applies one timestamped event.
    pub fn handle(&mut self, at: Duration, event: FlowEvent) -> Vec<FlowPrompt> {
        let mut prompts = Vec::new();
        match self.phase {
            Phase::Summary | Phase::Ended => {
                self.handle_terminal(event, &mut prompts);
                return prompts;
            }
            Phase::Save => {
                match event {
                    FlowEvent::RecordSaved => {
                        self.save = SaveStatus::Saved;
                        prompts.push(FlowPrompt::RecordSaved);
                        self.advance_after_save(&mut prompts);
                    }
                    FlowEvent::RecordSaveFailed => {
                        self.save = SaveStatus::Failed;
                        prompts.push(FlowPrompt::RecordSaveFailed);
                        self.advance_after_save(&mut prompts);
                    }
                    _ => {}
                }
                return prompts;
            }
            Phase::InterRest => {
                self.handle_inter_rest(at, event, &mut prompts);
                return prompts;
            }
            Phase::Exercise => {}
        }

        // Phase::Exercise: day-level intents first, everything else goes to
        // the current exercise's own machine.
        match event {
            FlowEvent::SkipExercise => {
                self.sync_sets();
                prompts.extend(self.flow.handle(at, FlowEvent::EndSession));
                self.sync_sets();
                if self.flow.stage() == Stage::AwaitingSave {
                    // Sets were finished: keep them as a partial record.
                    self.enter_save(SaveIntent::Continue);
                } else {
                    self.skipped[self.current] = true;
                    prompts.push(FlowPrompt::ExerciseSkipped {
                        exercise_id: self.current_exercise(),
                    });
                    self.start_next_or_finish(&mut prompts);
                }
            }
            FlowEvent::EndSession => {
                self.sync_sets();
                prompts.extend(self.flow.handle(at, FlowEvent::EndSession));
                self.sync_sets();
                if self.flow.stage() == Stage::AwaitingSave {
                    self.enter_save(SaveIntent::FinishDay);
                } else {
                    self.finish_day(&mut prompts);
                }
            }
            FlowEvent::SwitchToDemoOnly => {
                // The whole training day keeps running: switching because the
                // camera is missing would otherwise force the same switch on
                // every following exercise (#45).
                for slot in &mut self.config.exercises {
                    slot.mode = RecordMode::DemoOnly;
                }
                prompts.extend(self.flow.handle(at, FlowEvent::SwitchToDemoOnly));
                self.sync_sets();
            }
            other => {
                prompts.extend(self.flow.handle(at, other));
                self.sync_sets();
                match self.flow.stage() {
                    Stage::AwaitingSave => self.enter_save(SaveIntent::Continue),
                    Stage::Ended => {
                        // A zero-set exercise ended on its own (only possible
                        // through an explicit stop). Never trap the day.
                        self.finish_day(&mut prompts);
                    }
                    _ => {}
                }
            }
        }
        prompts
    }

    fn handle_terminal(&mut self, event: FlowEvent, prompts: &mut Vec<FlowPrompt>) {
        if self.phase != Phase::Summary {
            return;
        }
        match event {
            FlowEvent::FeelSelected(feel) => {
                self.feel = Some(feel);
                prompts.push(self.summary_edited());
            }
            FlowEvent::NoteEdited(note) => {
                let trimmed = note.trim();
                self.note = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
                prompts.push(self.summary_edited());
            }
            _ => {}
        }
    }

    fn handle_inter_rest(
        &mut self,
        _at: Duration,
        event: FlowEvent,
        prompts: &mut Vec<FlowPrompt>,
    ) {
        match event {
            FlowEvent::RestTick(delta) => self.tick_inter_rest(delta, prompts),
            FlowEvent::RestExtended => {
                let remaining = match self.inter_rest.as_mut() {
                    Some(rest) => {
                        rest.extend();
                        rest.remaining_seconds()
                    }
                    None => 0,
                };
                if remaining > 10 {
                    self.rest_ten_announced = false;
                }
                if remaining > 5 {
                    self.rest_five_announced = false;
                }
                prompts.push(FlowPrompt::InterExerciseRestExtended {
                    remaining_seconds: remaining,
                });
            }
            FlowEvent::RestSkipped => {
                prompts.push(FlowPrompt::InterExerciseRestSkipped);
                let next = self.next_index;
                self.start_exercise(next, prompts);
            }
            FlowEvent::SkipExercise => {
                // Skip the exercise the rest is waiting for.
                let next = self.next_index;
                if let Some(slot) = self.skipped.get_mut(next) {
                    *slot = true;
                }
                prompts.push(FlowPrompt::ExerciseSkipped {
                    exercise_id: self.config.exercises[next].exercise_id,
                });
                self.current = next;
                self.start_next_or_finish(prompts);
            }
            FlowEvent::EndSession => self.finish_day(prompts),
            FlowEvent::Pause => {
                if let Some(rest) = self.inter_rest.as_mut()
                    && !rest.paused
                {
                    rest.paused = true;
                    prompts.push(FlowPrompt::Paused);
                }
            }
            FlowEvent::Resume => {
                if let Some(rest) = self.inter_rest.as_mut()
                    && rest.paused
                {
                    rest.paused = false;
                    prompts.push(FlowPrompt::Resumed {
                        paused_for: Duration::ZERO,
                    });
                }
            }
            _ => {}
        }
    }

    fn tick_inter_rest(&mut self, delta: Duration, prompts: &mut Vec<FlowPrompt>) {
        let finished = self
            .inter_rest
            .as_mut()
            .is_some_and(|rest| rest.tick(delta));
        if finished {
            prompts.push(FlowPrompt::InterExerciseRestFinished {
                index: self.next_index,
                exercise_id: self.config.exercises[self.next_index].exercise_id,
            });
            let next = self.next_index;
            self.start_exercise(next, prompts);
            return;
        }
        let remaining = self.inter_rest_remaining_seconds();
        let five_due = !self.rest_five_announced && remaining <= 5;
        let ten_due = !self.rest_ten_announced && remaining <= 10;
        if five_due {
            self.rest_ten_announced = true;
            self.rest_five_announced = true;
            prompts.push(FlowPrompt::InterRestFiveSeconds);
        } else if ten_due {
            self.rest_ten_announced = true;
            prompts.push(FlowPrompt::InterRestTenSeconds);
        }
    }

    fn sync_sets(&mut self) {
        if let Some(slot) = self.session_sets.get_mut(self.current) {
            *slot = self.flow.completed_sets();
        }
    }

    fn enter_save(&mut self, intent: SaveIntent) {
        self.phase = Phase::Save;
        self.save = SaveStatus::Pending;
        self.intent = intent;
        self.inter_rest = None;
    }

    fn advance_after_save(&mut self, prompts: &mut Vec<FlowPrompt>) {
        if self.intent == SaveIntent::FinishDay {
            self.finish_day(prompts);
        } else {
            self.start_next_or_finish(prompts);
        }
    }

    /// Moves on after the current exercise, or finishes the day. The caller
    /// pushes no prompt for "same exercise": the next station check is the
    /// visible sign.
    fn start_next_or_finish(&mut self, prompts: &mut Vec<FlowPrompt>) {
        let next = self.current.saturating_add(1);
        if next >= self.config.exercises.len() {
            self.finish_day(prompts);
            return;
        }
        self.next_index = next;
        let performed = self.completed_sets_at(self.current) > 0;
        if self.config.inter_exercise_rest_seconds == 0 || !performed {
            // A skipped exercise earns no rest before the next one.
            self.start_exercise(next, prompts);
            return;
        }
        let rest = InterRest::new(self.config.inter_exercise_rest_seconds);
        self.phase = Phase::InterRest;
        self.inter_rest = Some(rest);
        self.rest_ten_announced = false;
        self.rest_five_announced = false;
        prompts.push(FlowPrompt::InterExerciseRestStarted {
            seconds: rest.total_seconds,
            next_index: next,
            next_exercise: self.config.exercises[next].exercise_id,
        });
    }

    fn start_exercise(&mut self, index: usize, prompts: &mut Vec<FlowPrompt>) {
        self.current = index;
        self.phase = Phase::Exercise;
        self.inter_rest = None;
        self.intent = SaveIntent::Continue;
        let exercise = self.config.exercises[index];
        self.flow = FlowMachine::new(exercise.flow_config(self.config.countdown));
        prompts.push(FlowPrompt::ExerciseStarted {
            index,
            exercise_id: exercise.exercise_id,
        });
    }

    /// Summary when anything was finished somewhere in the day, otherwise the
    /// 0-set home exit. Skipped and never-attempted exercises produce no
    /// record.
    fn finish_day(&mut self, prompts: &mut Vec<FlowPrompt>) {
        self.inter_rest = None;
        self.sync_sets();
        if self.session_sets.iter().any(|sets| *sets > 0) {
            self.phase = Phase::Summary;
            prompts.push(FlowPrompt::DaySummaryReady);
        } else {
            self.phase = Phase::Ended;
            prompts.push(FlowPrompt::SessionDiscarded);
        }
    }

    fn summary_edited(&self) -> FlowPrompt {
        FlowPrompt::SummaryEdited {
            feel: self.feel,
            note: self.note.clone(),
        }
    }

    /// Whether this day runs the no-recognition companion mode.
    pub fn is_demo_only(&self) -> bool {
        self.flow.is_demo_only()
    }

    /// Whether the day is paused: either the current exercise's inner flow
    /// (counting, countdown, between-set rest) or the inter-exercise rest.
    pub fn is_paused(&self) -> bool {
        match self.phase {
            Phase::Exercise => self.flow.is_paused(),
            Phase::InterRest => self.inter_rest.is_some_and(|rest| rest.paused),
            _ => false,
        }
    }

    /// Reported stage. `InterExerciseRest` is the only day-only value; the
    /// rest is the current inner exercise's own stage.
    pub fn stage(&self) -> Stage {
        match self.phase {
            Phase::Exercise => self.flow.stage(),
            Phase::Save => Stage::AwaitingSave,
            Phase::InterRest => Stage::InterExerciseRest,
            Phase::Summary => Stage::Summary,
            Phase::Ended => Stage::Ended,
        }
    }

    /// Whether the day reached its summary or 0-set exit.
    pub fn is_terminal(&self) -> bool {
        self.phase.is_terminal()
    }

    /// Whether the day reached its summary (it may still accept feel/note).
    pub fn is_summary(&self) -> bool {
        self.phase == Phase::Summary
    }

    /// Whether at least one exercise was saved and the day is between
    /// exercises.
    pub fn is_inter_resting(&self) -> bool {
        self.phase == Phase::InterRest
    }

    /// Whether the current exercise's record is waiting for the caller's
    /// write.
    pub fn is_awaiting_save(&self) -> bool {
        self.phase == Phase::Save
    }

    /// Record of the exercise at the save gate (or the one that just reached
    /// the day summary), for the app's in-memory copy.
    pub fn pending_record(&self) -> Option<PendingRecord> {
        match self.phase {
            Phase::Save | Phase::Summary => self.flow.pending_record(),
            _ => None,
        }
    }

    /// Write outcome of the latest per-exercise save.
    pub fn save_status(&self) -> SaveStatus {
        self.save
    }

    /// Zero-based index of the exercise currently practiced (or last one).
    pub fn exercise_index(&self) -> usize {
        self.current
    }

    /// Exercise currently practiced (or last one while resting/summarising).
    pub fn current_exercise(&self) -> ExerciseId {
        self.config
            .exercises
            .get(self.current)
            .map_or(ExerciseId::GobletSquat, |slot| slot.exercise_id)
    }

    /// Exercise the inter-exercise rest is waiting for.
    pub fn next_exercise(&self) -> Option<ExerciseId> {
        self.config
            .exercises
            .get(self.next_index)
            .map(|slot| slot.exercise_id)
    }

    /// Index the inter-exercise rest is waiting for.
    pub fn next_exercise_index(&self) -> usize {
        self.next_index
    }

    /// Configured exercises in plan order.
    pub fn exercises(&self) -> &[DayExercise] {
        &self.config.exercises
    }

    /// Configured inter-exercise rest in seconds.
    pub fn inter_exercise_rest_seconds(&self) -> u16 {
        self.config.inter_exercise_rest_seconds
    }

    /// Whole seconds left on the inter-exercise rest; `0` outside it.
    pub fn inter_rest_remaining_seconds(&self) -> u64 {
        self.inter_rest
            .as_ref()
            .map_or(0, InterRest::remaining_seconds)
    }

    /// Total seconds of the inter-exercise rest currently shown.
    pub fn inter_rest_total_seconds(&self) -> u16 {
        self.inter_rest.map_or(0, |rest| rest.total_seconds)
    }

    /// Sets finished this session for one slot.
    pub fn completed_sets_at(&self, index: usize) -> u8 {
        self.session_sets.get(index).copied().unwrap_or(0)
    }

    /// Whether one slot was explicitly skipped.
    pub fn is_skipped(&self, index: usize) -> bool {
        self.skipped.get(index).copied().unwrap_or(false)
    }

    /// Per-slot outcome list for the plan gate and the summary page.
    pub fn outcomes(&self) -> Vec<DayExerciseOutcome> {
        self.config
            .exercises
            .iter()
            .enumerate()
            .map(|(index, slot)| {
                let completed_sets = self.completed_sets_at(index);
                let skipped = self.is_skipped(index);
                DayExerciseOutcome {
                    index,
                    exercise_id: slot.exercise_id,
                    target_sets: slot.total_sets.clamp(1, crate::MAX_TOTAL_SETS),
                    completed_sets: if skipped { 0 } else { completed_sets },
                    mode: slot.mode,
                    skipped,
                    recorded: !skipped && completed_sets > 0,
                    target_reached: !skipped && completed_sets >= slot.total_sets,
                }
            })
            .collect()
    }

    /// Day-level completion by target sets: at least one non-skipped exercise
    /// and every non-skipped exercise reached its target. The plan layer stays
    /// authoritative for progress (it also aggregates resumed sessions).
    pub fn target_reached(&self) -> bool {
        let mut any = false;
        for (index, slot) in self.config.exercises.iter().enumerate() {
            if self.is_skipped(index) {
                continue;
            }
            any = true;
            if self.completed_sets_at(index) < slot.total_sets {
                return false;
            }
        }
        any
    }

    /// Sets finished this session across every exercise.
    pub fn total_completed_sets(&self) -> u32 {
        self.session_sets.iter().map(|sets| u32::from(*sets)).sum()
    }

    /// Latest one-tap feel of the day summary.
    pub fn feel(&self) -> Option<Feel> {
        self.feel
    }

    /// Latest note of the day summary.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// The current exercise's inner flow, for the screens that still need
    /// per-set data (target reps, last summary, rest countdown).
    pub fn exercise_flow(&self) -> &FlowMachine {
        &self.flow
    }

    /// The current exercise's inner flow, mutably.
    pub fn exercise_flow_mut(&mut self) -> &mut FlowMachine {
        &mut self.flow
    }

    /// Configured countdown between station lock and the first set.
    pub fn countdown(&self) -> Duration {
        self.config.countdown
    }

    /// Whether the day summary is the final page and no new session can start
    /// from this machine.
    pub fn is_terminal_reached(&self) -> bool {
        self.phase.is_terminal()
    }
}

//! Three-set workout runtime: the pure `raiden-flow` sequence, the deterministic
//! analyzer, live-cue arbitration and the single pause/stop entry point.
//!
//! Stage rules (demonstration → station → training → rest → save gate →
//! summary), pause, redo-set, feel/note edits and the 0-set/≥1-set split live in
//! `raiden-flow`. This module only feeds it analyzer events and frame
//! timestamps, owns the Bevy resources the screens render, and maps the
//! resulting stage to a screen. It never reads the system clock for gameplay
//! decisions; `Instant` is used only to measure the live-cue delivery latency
//! reported in the logs.

use std::time::{Duration, Instant};

use bevy::prelude::*;
use raiden_cue::{
    CueDecision, CueDisplay, CueObservation, IssueFlags, LiveCue, LiveCueArbitrator, LiveIssue,
};
use raiden_domain::{DEFAULT_SETS, REST_SECONDS_DEFAULT};
use raiden_exercise::{AttemptRecord, ExerciseAnalyzer, ExerciseEvent, ExerciseId, SetSummary};
use raiden_flow::{
    DayConfig, DayExercise, DayExerciseOutcome, DayFlow, FlowEvent, FlowPrompt, Stage,
};
use raiden_history::{Feel, RecordMode, TrainingRecord};
use raiden_motion::clip::KinematicTemplate;
use raiden_plan::PlanExercise;
use raiden_pose::Pose;
use raiden_squat::SquatConfig;
use raiden_voice::{CuePriority, SpeechPriority};

use crate::history::{SummaryState, TrainingHistoryResource, now_unix_seconds, save_record};
use crate::plan_state::{
    PlanLaunch, PlanLibraryResource, day_baseline, persist_plans, record_day_outcomes,
};
use crate::pose::PoseRuntime;
use crate::quick_start::QuickStart;
use crate::screens::Screen;
use crate::session::{AppSession, SessionStoreResource};
use crate::voice::VoiceRuntime;

/// How long required keypoints may be continuously missing before the
/// full-body-lost cue is allowed. Deliberately shorter than the analyzer's
/// 2-second counting pause so the user hears about the framing before counting
/// stops.
const FULL_BODY_LOSS_GRACE: Duration = Duration::from_millis(500);

/// Creates the deterministic analyzer for one exercise.
///
/// The goblet squat lives in `raiden-squat`; the biceps curl and standing
/// press live in `raiden-exercise`. Metadata-only exercises keep returning
/// `None` so a registration can never break the existing flow.
fn create_analyzer(id: ExerciseId, target_reps: u8) -> Option<Box<dyn ExerciseAnalyzer>> {
    match id {
        ExerciseId::BicepsCurl => Some(raiden_exercise::biceps_curl::create_analyzer(target_reps)),
        ExerciseId::StandingPress => Some(raiden_exercise::standing_press::create_analyzer(
            target_reps,
        )),
        ExerciseId::ReverseLunge => {
            Some(raiden_exercise::reverse_lunge::create_analyzer(target_reps))
        }
        ExerciseId::LateralRaise => {
            Some(raiden_exercise::lateral_raise::create_analyzer(target_reps))
        }
        ExerciseId::Custom(_) => None,
        _ => {
            raiden_squat::create_analyzer(id, SquatConfig::default().with_target_reps(target_reps))
        }
    }
}

/// Resolves the analyzer for `id`, using the generic template analyzer for a
/// custom exercise whose loaded template is valid and discriminative.
fn create_analyzer_for(
    id: ExerciseId,
    target_reps: u8,
    template: Option<&KinematicTemplate>,
) -> Option<Box<dyn ExerciseAnalyzer>> {
    match id {
        ExerciseId::Custom(_) => template.and_then(|template| {
            raiden_exercise::generic::create_analyzer(id, template.clone(), target_reps)
        }),
        _ => create_analyzer(id, target_reps),
    }
}

/// What happens when the user interrupts training.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interrupt {
    /// Space or the pause button: freeze the timer, counting and voice; a
    /// second pause request resumes.
    Pause,
    /// Esc or the end button: stop everything for good.
    End,
}

/// A cue that must be handed to the voice coach in the same frame as the
/// display update.
#[derive(Debug, Clone)]
pub struct PendingLiveCue {
    pub text: &'static str,
    pub issue: LiveIssue,
    pub priority: CuePriority,
    pub detected_at: Instant,
}

/// A spoken prompt produced by the station countdown. It goes through the same
/// arbiter as every other cue, so a dropped countdown number is never replayed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingVoice {
    pub text: String,
    pub priority: SpeechPriority,
}

fn countdown_number_zh(seconds: u8) -> String {
    match seconds {
        1 => "一".to_string(),
        2 => "二".to_string(),
        3 => "三".to_string(),
        other => other.to_string(),
    }
}

/// Short Chinese number used by the milestone rep count. The exercise registry
/// keeps targets within 8–15 in V1; anything beyond 20 falls back to digits,
/// which the offline Chinese voice still reads naturally.
fn rep_count_number_zh(reps: u8) -> String {
    const DIGITS: [&str; 10] = ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    match reps {
        0..=9 => DIGITS[usize::from(reps)].to_string(),
        10 => "十".to_string(),
        11..=19 => format!("十{}", DIGITS[usize::from(reps - 10)]),
        20 => "二十".to_string(),
        other => other.to_string(),
    }
}

/// Spoken milestone text, for example `三次`.
pub fn rep_count_text(reps: u8) -> String {
    format!("{}次", rep_count_number_zh(reps))
}

/// Rest-tail reminder lines. They share the single-sentence arbiter with every
/// other spoken cue.
pub const REST_TEN_SECONDS_TEXT: &str = "休息还剩十秒";
pub const REST_FIVE_SECONDS_TEXT: &str = "休息还剩五秒";

/// "跳过这个动作": a skipped exercise with zero sets writes no record; finished
/// sets are kept as a partial record (#45).
pub const SKIP_EXERCISE_LABEL: &str = "跳过这个动作";

#[derive(Debug, Default)]
struct LiveCueRuntime {
    arbitrator: LiveCueArbitrator,
    display: CueDisplay,
    missing_since: Option<Duration>,
    cycle_offset: u32,
}

impl LiveCueRuntime {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn clear(&mut self) {
        self.display.clear();
        self.missing_since = None;
    }

    fn interrupt(&mut self) {
        self.clear();
        // The paused cycle was discarded, so the next cycle gets a fresh id
        // instead of inheriting the cue budget of the interrupted one.
        self.cycle_offset = self.cycle_offset.saturating_add(1);
    }

    fn mark_missing(&mut self, timestamp: Duration) {
        self.missing_since.get_or_insert(timestamp);
    }

    fn mark_present(&mut self) {
        self.missing_since = None;
    }

    fn full_body_lost(&self, timestamp: Duration) -> bool {
        self.missing_since
            .is_some_and(|since| timestamp.saturating_sub(since) >= FULL_BODY_LOSS_GRACE)
    }

    fn cycle_for_attempt(&self, attempt: &AttemptRecord) -> u32 {
        attempt.index.saturating_add(self.cycle_offset)
    }

    fn cycle_between_attempts(&self, attempts: u32) -> u32 {
        attempts.saturating_add(self.cycle_offset).saturating_add(1)
    }

    fn observe(
        &mut self,
        exercise: ExerciseId,
        timestamp: Duration,
        cycle: u32,
        issues: IssueFlags,
        muted: bool,
    ) -> Option<PendingLiveCue> {
        let observation = CueObservation::new(timestamp, cycle)
            .with_issues(issues.iter())
            .with_visible(self.display.is_visible(timestamp))
            .with_muted(muted);
        let decision = match self.arbitrator.observe(observation) {
            CueDecision::Show { cue, speak } => CueDecision::Show {
                cue: LiveCue::for_exercise_issue(exercise, cue.issue),
                speak,
            },
            other => other,
        };
        self.display.apply(timestamp, decision);
        match decision {
            CueDecision::Show { cue, speak } => {
                if !speak {
                    return None;
                }
                Some(PendingLiveCue {
                    text: cue.text,
                    issue: cue.issue,
                    priority: cue.issue.speech_priority(),
                    detected_at: Instant::now(),
                })
            }
            CueDecision::CoolingDown { .. } | CueDecision::Dropped(_) | CueDecision::Idle => None,
        }
    }
}

/// Parameters chosen on the 3D exercise detail page (#31). The page writes a
/// [`QuickStart`] here and routes through the normal demonstration/station
/// entry; the first workout screen consumes it instead of the home defaults.
/// Consuming once keeps a later start from reusing stale detail values.
#[derive(Resource, Debug, Default)]
pub struct WorkoutLaunch {
    quick: Option<QuickStart>,
    mode: Option<RecordMode>,
    plan: Option<PlanLaunch>,
}

impl WorkoutLaunch {
    /// Queues the detail page's chosen exercise, sets, reps and rest.
    pub fn request(&mut self, quick_start: QuickStart) {
        self.quick = Some(quick_start);
        self.mode = None;
        self.plan = None;
    }

    /// Queues one training day of the active plan (#44/#45). The whole day —
    /// every exercise, its sets and the inter-exercise rest — rides along, so
    /// the flow can chain them and write one record each with a shared
    /// `session_group`.
    pub fn request_plan(&mut self, plan: PlanLaunch) {
        self.mode = Some(RecordMode::Assessed);
        self.quick = plan.first_exercise().map(|exercise| {
            let slot = &plan.day.exercises[0];
            QuickStart::new(exercise, slot.sets, slot.target_reps, slot.rest_seconds)
        });
        self.plan = Some(plan);
    }

    /// Queues a no-recognition companion practice (#30). The next workout
    /// starts in `demo_only`: no station check, manual completion counting.
    pub fn request_demo_only(&mut self, quick_start: QuickStart) {
        self.quick = Some(quick_start);
        self.mode = Some(RecordMode::DemoOnly);
        self.plan = None;
    }

    /// Takes the queued parameters, mode and optional plan context, or falls
    /// back to the home quick start with the assessed mode.
    pub fn take_launch(
        &mut self,
        fallback: QuickStart,
    ) -> (QuickStart, RecordMode, Option<PlanLaunch>) {
        let plan = self.plan.take();
        let quick = match (self.quick.take(), plan.as_ref()) {
            (Some(quick), _) => quick,
            (None, Some(plan)) => plan.first_exercise().map_or(fallback, |exercise| {
                let slot = &plan.day.exercises[0];
                QuickStart::new(exercise, slot.sets, slot.target_reps, slot.rest_seconds)
            }),
            (None, None) => fallback,
        };
        let mode = self.mode.take().unwrap_or(RecordMode::Assessed);
        (quick, mode, plan)
    }

    /// Takes the queued parameters and mode, dropping the plan context (used
    /// by tests that only need the quick-start values).
    #[cfg(test)]
    pub fn take_or(&mut self, fallback: QuickStart) -> (QuickStart, RecordMode) {
        let (quick, mode, _plan) = self.take_launch(fallback);
        (quick, mode)
    }

    /// The queued mode without consuming it. The demonstration page uses this
    /// for its badge when the flow has not been initialised yet.
    pub fn pending_mode(&self) -> Option<RecordMode> {
        self.mode
    }
}

/// Shared live-workout state for the workout, rest, transition and summary
/// screens.
#[derive(Resource)]
pub struct WorkoutState {
    flow: Option<DayFlow>,
    exercise_id: ExerciseId,
    analyzer: Option<Box<dyn ExerciseAnalyzer>>,
    last_timestamp: Option<Duration>,
    guidance: Option<String>,
    reps: u8,
    depth: f32,
    live: LiveCueRuntime,
    pending_cue: Option<PendingLiveCue>,
    pending_voice: Option<PendingVoice>,
    /// Whether a locked station starts the automatic countdown. Read from the
    /// local session configuration (#26); `false` keeps manual click-to-start.
    auto_countdown: bool,
    /// Wall-clock start of the current exercise, stamped by the app layer
    /// (gameplay never reads it); `None` until its first set starts.
    exercise_started_at: Option<i64>,
    /// Wall-clock start of the whole training day.
    day_started_at: Option<i64>,
    /// Whether the terminal stage has already been turned into the summary or
    /// the 0-set home exit.
    day_finalized: bool,
    /// Set when the demonstration was explicitly re-opened ("重看示范"), so the
    /// demo page plays the full programme even if the stored strategy is
    /// 精简 or 自动跳过.
    demo_review_requested: bool,
    /// Exercise index whose 自动跳过 strategy was already applied, so a
    /// re-opened demonstration is never skipped again.
    demo_skip_applied: Option<usize>,
    /// Monotonic id of the training session this state belongs to. It only
    /// exists so render-side features (the #27 companion window) can tell a
    /// new session from a new set of the same session; the flow never reads
    /// it.
    session_serial: u64,
    /// Plan training day this session belongs to, if any (#44/#45). The flow
    /// never reads it; the record snapshot and the post-save pointer update
    /// do.
    plan_launch: Option<PlanLaunch>,
    /// `session_group` shared by every record of this training day, allocated
    /// when the first record reaches its save gate.
    session_group: Option<u64>,
    /// Cumulative sets of each slot before this session (续练 baseline),
    /// captured once so repeated per-exercise writes stay idempotent.
    plan_baseline: Option<Vec<u8>>,
    /// Latest plan verdict of this day, used by the summary page.
    plan_result: Option<raiden_plan::DayAttemptResult>,
    /// User-visible names of the exercises in this day, including local
    /// custom action names kept in sync from [`crate::custom_exercises`].
    exercise_names: std::collections::HashMap<ExerciseId, String>,
    /// Valid, discriminative kinematic templates of loaded custom exercises,
    /// injected by the app before a session starts. A custom exercise without
    /// an entry stays in no-recognition companion mode.
    custom_templates: std::collections::HashMap<ExerciseId, KinematicTemplate>,
}

// Manual Debug: the trait-object analyzer has no Debug impl, and the full
// state (summaries, cues) is noise in logs anyway.
impl std::fmt::Debug for WorkoutState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkoutState")
            .field("has_analyzer", &self.analyzer.is_some())
            .field("stage", &self.stage())
            .field("reps", &self.reps)
            .field("completed_sets", &self.completed_sets())
            .finish_non_exhaustive()
    }
}

impl Default for WorkoutState {
    fn default() -> Self {
        Self {
            flow: None,
            exercise_id: ExerciseId::GobletSquat,
            analyzer: None,
            last_timestamp: None,
            guidance: None,
            reps: 0,
            depth: 0.0,
            live: LiveCueRuntime::default(),
            pending_cue: None,
            pending_voice: None,
            auto_countdown: true,
            exercise_started_at: None,
            day_started_at: None,
            day_finalized: false,
            demo_review_requested: false,
            demo_skip_applied: None,
            session_serial: 0,
            plan_launch: None,
            session_group: None,
            plan_baseline: None,
            plan_result: None,
            exercise_names: std::collections::HashMap::new(),
            custom_templates: std::collections::HashMap::new(),
        }
    }
}

impl WorkoutState {
    /// Starts a fresh practice at the opening demonstration. The first set's
    /// analyzer is created when the workout screen is entered.
    #[cfg(test)]
    pub fn begin_session(&mut self, target_reps: u8, rest_seconds: u16) {
        // Most flow tests exercise set/rest rules directly; the automatic
        // countdown has its own tests.
        self.begin_quick_start_with(
            QuickStart::new(
                ExerciseId::GobletSquat,
                DEFAULT_SETS,
                target_reps,
                rest_seconds,
            ),
            false,
        );
    }

    /// Starts a fresh practice and chooses whether a locked station starts the
    /// automatic countdown (`true`) or waits for the user to click start
    /// (`false`). The switch comes from the local training settings (#26).
    /// Starts a fresh assessed practice. Convenience for tests and internal
    /// helpers; production entry points choose the mode explicitly.
    #[cfg(test)]
    pub fn begin_quick_start_with(&mut self, quick_start: QuickStart, auto_countdown: bool) {
        self.begin_quick_start_in_mode(quick_start, auto_countdown, RecordMode::Assessed);
    }

    /// Registers usable custom kinematic templates before a session starts.
    /// Templates that are invalid or lack discrimination are ignored so the
    /// custom exercise falls back to companion mode.
    pub fn set_custom_templates(
        &mut self,
        templates: impl IntoIterator<Item = (ExerciseId, KinematicTemplate)>,
    ) {
        self.custom_templates.clear();
        for (id, template) in templates {
            self.register_custom_template(id, template);
        }
    }

    /// Registers one usable custom template (used by tests and direct entry
    /// points that already resolved the library).
    pub fn register_custom_template(&mut self, id: ExerciseId, template: KinematicTemplate) {
        if id.is_custom() && template.is_generic_usable() {
            self.custom_templates.insert(id, template);
        }
    }

    /// Loaded discriminative template for a custom exercise, if any.
    pub fn custom_template(&self, id: ExerciseId) -> Option<&KinematicTemplate> {
        self.custom_templates.get(&id)
    }

    /// Starts a fresh practice in the requested mode. `demo_only` is the
    /// no-recognition companion entry (#30); it skips the station check and
    /// records only completed sets/reps. A custom exercise stays assessed only
    /// when a valid, discriminative kinematic template is registered.
    pub fn begin_quick_start_in_mode(
        &mut self,
        quick_start: QuickStart,
        auto_countdown: bool,
        mode: RecordMode,
    ) {
        let mode = if quick_start.exercise().is_custom()
            && self.custom_template(quick_start.exercise()).is_none()
        {
            RecordMode::DemoOnly
        } else {
            mode
        };
        let exercise = DayExercise::new(
            quick_start.exercise(),
            quick_start.sets(),
            quick_start.target_reps(),
            quick_start.rest_seconds(),
        )
        .in_mode(mode);
        let mut config = DayConfig::single(exercise);
        if auto_countdown && mode != RecordMode::DemoOnly {
            config = config.with_auto_countdown();
        }
        self.begin_day(config, auto_countdown);
    }

    /// Starts one whole plan training day (#45): every exercise in plan order,
    /// the plan's inter-exercise rest and the selected mode per slot.
    pub fn begin_plan_day(&mut self, plan: &PlanLaunch, auto_countdown: bool) {
        // Built-in slots keep their dedicated analyzers; custom action slots
        // use their generic template analyzer when usable, otherwise they
        // switch to no-recognition companion mode.
        let exercises: Vec<DayExercise> = plan
            .day
            .exercises
            .iter()
            .map(|slot: &PlanExercise| {
                let mode = if slot.exercise_id.is_custom()
                    && self.custom_template(slot.exercise_id).is_none()
                {
                    RecordMode::DemoOnly
                } else {
                    RecordMode::Assessed
                };
                DayExercise::new(
                    slot.exercise_id,
                    slot.sets,
                    slot.target_reps,
                    slot.rest_seconds,
                )
                .in_mode(mode)
            })
            .collect();
        let any_assessed = exercises
            .iter()
            .any(|exercise| exercise.mode != RecordMode::DemoOnly);
        let mut config = DayConfig::new(exercises)
            .with_inter_exercise_rest(plan.day.inter_exercise_rest_seconds);
        if auto_countdown && any_assessed {
            config = config.with_auto_countdown();
        }
        self.begin_day(config, auto_countdown);
        self.plan_launch = Some(plan.clone());
    }

    /// Common construction for the quick-start and plan-day entry points.
    fn begin_day(&mut self, config: DayConfig, auto_countdown: bool) {
        self.exercise_id = config
            .exercises
            .first()
            .map_or(ExerciseId::GobletSquat, |slot| slot.exercise_id);
        self.auto_countdown = auto_countdown;
        self.session_serial = self.session_serial.wrapping_add(1);
        self.flow = Some(DayFlow::new(config));
        self.analyzer = None;
        self.guidance = None;
        self.exercise_started_at = None;
        self.day_started_at = None;
        self.day_finalized = false;
        self.demo_review_requested = false;
        self.demo_skip_applied = None;
        self.plan_launch = None;
        self.session_group = None;
        self.plan_baseline = None;
        self.plan_result = None;
        self.exercise_names.clear();
        self.reset_set_view();
    }

    /// Records display names for every exercise of the current day so logs,
    /// voice prompts and the summary/rest screens can show a custom action's
    /// own Chinese name without a separate lookup resource.
    pub fn set_exercise_names(&mut self, names: impl IntoIterator<Item = (ExerciseId, String)>) {
        self.exercise_names = names.into_iter().collect();
    }

    /// Display name for `id` in this session, falling back to the built-in
    /// registry / generic custom template.
    pub fn exercise_name(&self, id: ExerciseId) -> &str {
        self.exercise_names
            .get(&id)
            .map(String::as_str)
            .unwrap_or_else(|| id.spec().name_zh)
    }

    /// Attaches the plan training day this session belongs to. Called by the
    /// entry screens right after the flow is initialised.
    #[cfg(test)]
    pub fn set_plan_launch(&mut self, plan_launch: PlanLaunch) {
        self.plan_launch = Some(plan_launch);
    }

    /// Plan training day of this session, if it was started from a plan.
    pub fn plan_launch(&self) -> Option<&PlanLaunch> {
        self.plan_launch.as_ref()
    }

    /// Stamps the wall-clock session start once (app layer only; the pure
    /// session rules never read it).
    pub fn mark_session_started(&mut self, started_at_unix_seconds: i64) {
        if self.day_started_at.is_none() {
            self.day_started_at = Some(started_at_unix_seconds);
        }
        if self.exercise_started_at.is_none() {
            self.exercise_started_at = Some(started_at_unix_seconds);
        }
    }

    /// Wall-clock start of the current exercise, if any.
    pub fn started_at_unix_seconds(&self) -> Option<i64> {
        self.exercise_started_at.or(self.day_started_at)
    }

    /// Clears everything when returning home.
    pub fn reset_session(&mut self) {
        // The serial survives a reset so the next session can never alias the
        // previous one; no rules read it, only render-side session identity.
        let serial = self.session_serial;
        *self = Self::default();
        self.session_serial = serial;
    }

    /// Monotonic training-session id (render-side identity only).
    pub fn session_serial(&self) -> u64 {
        self.session_serial
    }

    /// The exercise being practiced.
    pub fn exercise_id(&self) -> ExerciseId {
        self.exercise_id
    }

    /// Current stage, or `None` before a session starts.
    pub fn stage(&self) -> Option<Stage> {
        self.flow.as_ref().map(DayFlow::stage)
    }

    /// Whether the record is waiting for this module's write.
    pub fn is_awaiting_save(&self) -> bool {
        self.flow.as_ref().is_some_and(DayFlow::is_awaiting_save)
    }

    /// Whether the write outcome is known and the summary page can render it.
    #[cfg(test)]
    pub fn save_status(&self) -> Option<raiden_flow::SaveStatus> {
        self.flow
            .as_ref()
            .map(DayFlow::save_status)
            .filter(|status| !matches!(status, raiden_flow::SaveStatus::NotRequested))
    }

    /// Timestamp of the latest forwarded frame, or zero before the first one.
    fn event_time(&self) -> Duration {
        self.last_timestamp.unwrap_or_default()
    }

    fn send(&mut self, event: FlowEvent) -> Vec<FlowPrompt> {
        let at = self.event_time();
        let previous_exercise = self.flow.as_ref().map(DayFlow::exercise_index);
        let prompts = self
            .flow
            .as_mut()
            .map_or_else(Vec::new, |flow| flow.handle(at, event));
        let index_changed = match (previous_exercise, self.flow.as_ref()) {
            (Some(previous), Some(flow)) => previous != flow.exercise_index(),
            _ => false,
        };
        if index_changed {
            // A new exercise of the same day: its own demonstration, its own
            // analyzer, its own wall-clock start.
            self.exercise_started_at = None;
            self.analyzer = None;
            self.reps = 0;
            self.depth = 0.0;
            self.reset_set_view();
        }
        if let Some(flow) = self.flow.as_ref() {
            self.exercise_id = flow.current_exercise();
        }
        self.log_prompts(&prompts);
        prompts
    }

    /// Maps the machine's prompt events onto log lines and the shared voice
    /// queue. Rest reminders and rep milestones are submitted to the same
    /// arbiter as every other cue (#28); a dropped line is never replayed.
    fn log_prompts(&mut self, prompts: &[FlowPrompt]) {
        for prompt in prompts {
            match prompt {
                FlowPrompt::DemonstrationFinished | FlowPrompt::RepCounted { .. } => {}
                FlowPrompt::RepMilestone { reps, target_reps } => {
                    info!("里程碑报数：第 {reps} / {target_reps} 次");
                    self.pending_voice = Some(PendingVoice {
                        text: rep_count_text(*reps),
                        priority: SpeechPriority::RepCount,
                    });
                }
                FlowPrompt::CountdownStarted { seconds } => {
                    info!("站位已锁定：{seconds} 秒后自动开始跟练");
                    // Short on purpose: the next countdown number arrives one
                    // second later and the arbiter never queues, so a long
                    // opening sentence would silence the rest of the count.
                    self.pending_voice = Some(PendingVoice {
                        text: format!("准备，{}", countdown_number_zh(*seconds)),
                        priority: SpeechPriority::StationGuidance,
                    });
                }
                FlowPrompt::CountdownSecond { remaining_seconds } => {
                    info!("自动倒数：还剩 {remaining_seconds} 秒");
                    self.pending_voice = Some(PendingVoice {
                        text: countdown_number_zh(*remaining_seconds),
                        priority: SpeechPriority::StationGuidance,
                    });
                }
                FlowPrompt::CountdownCancelled => info!("倒数已取消，回到站位自检"),
                FlowPrompt::TrainingStarted { set, target_reps } => info!(
                    "开始第 {set} / {} 组：目标 {target_reps} 次",
                    self.total_sets()
                ),
                FlowPrompt::SetFinished {
                    set, reps, reason, ..
                } => info!("第 {set} 组结束：{reps} 次（{reason:?}）"),
                FlowPrompt::RestStarted { seconds } => info!(
                    "进入组间休息：第 {} 组已完成，倒计时 {} 秒",
                    self.completed_sets(),
                    seconds
                ),
                FlowPrompt::RestExtended { remaining_seconds } => {
                    info!("组间休息延长 15 秒，剩余 {remaining_seconds} 秒")
                }
                FlowPrompt::RestSkipped => {
                    info!("提前开始下一组：进入第 {} 组站位准备", self.current_set())
                }
                FlowPrompt::NextTargetAdjusted { set, target_reps } => {
                    info!("第 {set} 组目标有效次数调整为 {target_reps} 次（仅本次训练）")
                }
                FlowPrompt::RestTenSeconds => {
                    debug!("组间休息剩余 10 秒");
                    self.pending_voice = Some(PendingVoice {
                        text: REST_TEN_SECONDS_TEXT.to_string(),
                        priority: SpeechPriority::RestReminder,
                    });
                }
                FlowPrompt::RestFiveSeconds => {
                    debug!("组间休息剩余 5 秒");
                    self.pending_voice = Some(PendingVoice {
                        text: REST_FIVE_SECONDS_TEXT.to_string(),
                        priority: SpeechPriority::RestReminder,
                    });
                }
                FlowPrompt::RestFinished => {
                    info!("组间休息结束，进入第 {} 组站位准备", self.current_set())
                }
                FlowPrompt::Paused => info!("训练已暂停：计次、倒计时与语音立即停止"),
                FlowPrompt::Resumed { paused_for } => info!(
                    "训练继续：计次与倒计时从当前状态恢复，不补算暂停期间动作（暂停 {paused_for:?}）"
                ),
                FlowPrompt::SetDiscarded { set } => {
                    info!("重做本组：已清空第 {set} 组未完成计数，回到站位自检")
                }
                FlowPrompt::RecordReady => info!(
                    "本次训练结束：完成 {}，写入本地训练记录",
                    self.completed_sets()
                ),
                FlowPrompt::RecordSaved
                | FlowPrompt::RecordSaveFailed
                | FlowPrompt::SummaryEdited { .. } => {}
                FlowPrompt::SessionDiscarded => info!("本次训练未完成任何组，不写入本地训练记录"),
                FlowPrompt::DemoOnlyEnabled => {
                    info!(
                        "已切换到无识别伴练模式：未启用姿态评估，记录只含完成组数、时长、体感与备注"
                    );
                    self.pending_voice = Some(PendingVoice {
                        text: "已切换到无识别伴练模式，未启用姿态评估".to_string(),
                        priority: SpeechPriority::StationGuidance,
                    });
                }
                FlowPrompt::ExerciseStarted { index, exercise_id } => {
                    let name = self.exercise_name(*exercise_id).to_string();
                    info!(
                        "训练日第 {} / {} 个动作：{}",
                        index + 1,
                        self.exercise_count(),
                        name
                    );
                }
                FlowPrompt::ExerciseSkipped { exercise_id } => {
                    let name = self.exercise_name(*exercise_id).to_string();
                    info!("已跳过这个动作：{}", name);
                    self.pending_voice = Some(PendingVoice {
                        text: "已跳过这个动作".to_string(),
                        priority: SpeechPriority::StationGuidance,
                    });
                }
                FlowPrompt::InterExerciseRestStarted {
                    seconds,
                    next_index,
                    next_exercise,
                } => {
                    let name = self.exercise_name(*next_exercise).to_string();
                    info!(
                        "进入动作间休息 {} 秒；下一个动作：第 {} 个 {}",
                        seconds,
                        next_index + 1,
                        name
                    );
                    self.pending_voice = Some(PendingVoice {
                        text: format!("下一个动作：{name}"),
                        priority: SpeechPriority::RestReminder,
                    });
                }
                FlowPrompt::InterExerciseRestExtended { remaining_seconds } => {
                    info!("动作间休息延长 15 秒，剩余 {remaining_seconds} 秒")
                }
                FlowPrompt::InterExerciseRestSkipped => info!("提前开始下一个动作"),
                FlowPrompt::InterExerciseRestFinished { index, exercise_id } => {
                    let name = self.exercise_name(*exercise_id).to_string();
                    info!(
                        "动作间休息结束：开始第 {} 个动作 {} 的开场示范",
                        index + 1,
                        name
                    );
                    self.pending_voice = Some(PendingVoice {
                        text: format!("开始{name}"),
                        priority: SpeechPriority::StationGuidance,
                    });
                }
                FlowPrompt::InterRestTenSeconds => {
                    debug!("动作间休息剩余 10 秒");
                    self.pending_voice = Some(PendingVoice {
                        text: REST_TEN_SECONDS_TEXT.to_string(),
                        priority: SpeechPriority::RestReminder,
                    });
                }
                FlowPrompt::InterRestFiveSeconds => {
                    debug!("动作间休息剩余 5 秒");
                    self.pending_voice = Some(PendingVoice {
                        text: REST_FIVE_SECONDS_TEXT.to_string(),
                        priority: SpeechPriority::RestReminder,
                    });
                }
                FlowPrompt::DaySummaryReady => info!(
                    "训练日结束：本次共完成 {} 组，进入训练总结",
                    self.flow
                        .as_ref()
                        .map_or(0, raiden_flow::DayFlow::total_completed_sets)
                ),
            }
        }
    }

    /// The opening demonstration played to the end.
    pub fn finish_demonstration(&mut self) {
        self.send(FlowEvent::DemonstrationFinished);
    }

    /// The user skipped the opening demonstration.
    pub fn skip_demonstration(&mut self) {
        self.send(FlowEvent::DemonstrationSkipped);
    }

    /// "重新观看开场示范": keep completed sets, show the demo again. The
    /// re-opened demonstration always plays the full 36-second programme, even
    /// when the stored strategy is 精简 or 自动跳过 (issue #29 acceptance).
    pub fn review_demonstration(&mut self) {
        self.demo_review_requested = true;
        self.send(FlowEvent::ReviewDemonstration);
    }

    /// Consumes the 完整重看 request for this visit to the demonstration page.
    pub fn take_demo_review(&mut self) -> bool {
        std::mem::take(&mut self.demo_review_requested)
    }

    /// Applies the 自动跳过 demonstration strategy once per exercise of the
    /// day. Returns `true` when this call should skip the demonstration; a
    /// re-opened demonstration for the same exercise is never skipped again.
    pub fn apply_demo_skip_strategy(&mut self, skip_configured: bool) -> bool {
        if !skip_configured {
            return false;
        }
        let index = self.exercise_index();
        if self.demo_skip_applied == Some(index) {
            return false;
        }
        self.demo_skip_applied = Some(index);
        true
    }

    /// The station check unlocked. In the default configuration this starts
    /// the automatic three-second countdown; in manual mode it starts the set
    /// directly.
    pub fn mark_station_ready(&mut self) {
        self.send(FlowEvent::StationLocked);
    }

    /// Whether the automatic countdown is enabled for this practice.
    pub fn auto_countdown(&self) -> bool {
        self.auto_countdown
    }

    /// Whether the machine is currently in the automatic countdown stage.
    pub fn is_counting_down(&self) -> bool {
        self.stage() == Some(Stage::Countdown)
    }

    /// Time left on the automatic countdown.
    pub fn countdown_remaining(&self) -> Duration {
        self.flow.as_ref().map_or(Duration::ZERO, |flow| {
            flow.exercise_flow().countdown_remaining()
        })
    }

    /// Whole seconds left on the countdown, rounded up for display.
    pub fn countdown_seconds(&self) -> u8 {
        let millis = self.countdown_remaining().as_millis();
        millis
            .div_ceil(1_000)
            .min(u128::from(u8::MAX))
            .try_into()
            .unwrap_or(u8::MAX)
    }

    /// Advances the automatic countdown. Returns `true` when it reached zero
    /// and the stage is now training.
    pub fn tick_countdown(&mut self, delta: Duration) -> bool {
        if !self.is_counting_down() {
            return false;
        }
        self.send(FlowEvent::CountdownTick(delta));
        !self.is_counting_down()
    }

    /// `Space` or the on-screen cancel button during the countdown. Returns to
    /// the station check; the caller must also reset the pose hold so the full
    /// 1.5 seconds are accumulated again.
    pub fn cancel_countdown(&mut self) -> bool {
        if !self.is_counting_down() {
            return false;
        }
        self.send(FlowEvent::CountdownCancelled);
        self.pending_voice = None;
        true
    }

    /// Required keypoints left the frame during the countdown.
    pub fn station_lost(&mut self) -> bool {
        if !self.is_counting_down() {
            return false;
        }
        self.send(FlowEvent::StationLost);
        self.pending_voice = None;
        true
    }

    /// Voice prompt for the station screen, if any.
    pub fn take_pending_voice(&mut self) -> Option<PendingVoice> {
        self.pending_voice.take()
    }

    /// Creates the analyzer for the current set. Safe to call every time the
    /// workout screen is entered.
    pub fn start_set(&mut self) {
        if !self.stage_is_active() {
            return;
        }
        self.reset_set_view();
        if self.is_demo_only() {
            return;
        }
        self.analyzer = if self.exercise_id.is_custom() {
            let template = self.custom_template(self.exercise_id).cloned();
            template.and_then(|template| {
                create_analyzer_for(self.exercise_id, self.target_reps(), Some(&template))
            })
        } else {
            create_analyzer_for(self.exercise_id, self.target_reps(), None)
        };
    }

    /// Whether this practice runs the no-recognition companion mode (#30).
    pub fn is_demo_only(&self) -> bool {
        self.flow.as_ref().is_some_and(DayFlow::is_demo_only)
    }

    /// Switches an in-progress practice to `demo_only` without losing the
    /// finished sets. Returns whether the machine changed mode.
    pub fn switch_to_demo_only(&mut self) -> bool {
        if self.is_demo_only() || self.stage().is_none() {
            return false;
        }
        self.send(FlowEvent::SwitchToDemoOnly);
        self.analyzer = None;
        self.guidance = None;
        self.pending_cue = None;
        self.live.clear();
        self.is_demo_only()
    }

    /// One manually completed rep in the companion mode.
    pub fn manual_rep(&mut self) -> bool {
        if !self.is_demo_only() || !self.stage_is_active() || self.is_paused() {
            return false;
        }
        self.send(FlowEvent::ManualRepCompleted);
        self.reps = self
            .flow
            .as_ref()
            .map_or(0, |flow| flow.exercise_flow().current_reps());
        true
    }

    /// "完成本组" in the companion mode: the flow builds a zero-metric
    /// summary from the manual count and enters rest/save as usual.
    pub fn finish_manual_set(&mut self) -> Option<SetSummary> {
        if !self.is_demo_only() || !self.stage_is_active() || self.is_paused() {
            return None;
        }
        self.send(FlowEvent::ManualSetFinished);
        self.reps = self
            .flow
            .as_ref()
            .map_or(0, |flow| flow.exercise_flow().current_reps());
        self.last_summary().cloned()
    }

    fn reset_set_view(&mut self) {
        self.last_timestamp = None;
        self.guidance = None;
        self.reps = 0;
        self.depth = 0.0;
        self.pending_cue = None;
        self.pending_voice = None;
        self.live.reset();
    }

    pub fn stage_is_active(&self) -> bool {
        self.flow
            .as_ref()
            .is_some_and(|flow| flow.exercise_flow().is_training())
    }

    pub fn is_resting(&self) -> bool {
        self.flow
            .as_ref()
            .is_some_and(|flow| flow.exercise_flow().is_resting())
    }

    /// Whether the day is between two exercises (#45).
    pub fn is_inter_resting(&self) -> bool {
        self.flow.as_ref().is_some_and(DayFlow::is_inter_resting)
    }

    pub fn is_complete(&self) -> bool {
        self.stage() == Some(Stage::Summary)
    }

    /// Terminal 0-set exit; the app goes home without writing a record.
    pub fn is_ended(&self) -> bool {
        self.stage() == Some(Stage::Ended)
    }

    pub fn is_paused(&self) -> bool {
        self.flow.as_ref().is_some_and(DayFlow::is_paused)
    }

    pub fn reps(&self) -> u8 {
        self.reps
    }

    pub fn target_reps(&self) -> u8 {
        self.flow
            .as_ref()
            .map_or(self.exercise_id.spec().rep_range.default, |flow| {
                flow.exercise_flow().target_reps()
            })
    }

    pub fn depth(&self) -> f32 {
        self.depth
    }

    pub fn guidance(&self) -> Option<&str> {
        self.guidance.as_deref()
    }

    pub fn last_summary(&self) -> Option<&SetSummary> {
        self.flow
            .as_ref()
            .and_then(|flow| flow.exercise_flow().summaries().last())
    }

    pub fn completed_sets(&self) -> u8 {
        self.flow
            .as_ref()
            .map_or(0, |flow| flow.exercise_flow().completed_sets())
    }

    pub fn total_sets(&self) -> u8 {
        self.flow
            .as_ref()
            .map_or(DEFAULT_SETS, |flow| flow.exercise_flow().total_sets())
    }

    /// Number of exercises in this training day (1 for a quick start).
    pub fn exercise_count(&self) -> usize {
        self.flow.as_ref().map_or(1, |flow| flow.exercises().len())
    }

    /// Zero-based index of the exercise currently practiced.
    pub fn exercise_index(&self) -> usize {
        self.flow.as_ref().map_or(0, DayFlow::exercise_index)
    }

    /// The exercise the inter-exercise rest is waiting for.
    pub fn next_exercise(&self) -> Option<ExerciseId> {
        self.flow.as_ref().and_then(DayFlow::next_exercise)
    }

    /// Zero-based index of the exercise the inter-exercise rest waits for.
    pub fn next_exercise_index(&self) -> usize {
        self.flow.as_ref().map_or(0, DayFlow::next_exercise_index)
    }

    /// Whole seconds left on the inter-exercise rest.
    pub fn inter_rest_remaining_seconds(&self) -> u64 {
        self.flow
            .as_ref()
            .map_or(0, DayFlow::inter_rest_remaining_seconds)
    }

    /// Total seconds of the inter-exercise rest currently shown.
    pub fn inter_rest_total_seconds(&self) -> u16 {
        self.flow
            .as_ref()
            .map_or(0, DayFlow::inter_rest_total_seconds)
    }

    /// Per-exercise outcome list of the day.
    pub fn day_outcomes(&self) -> Vec<DayExerciseOutcome> {
        self.flow.as_ref().map_or_else(Vec::new, DayFlow::outcomes)
    }

    /// Exercises of the day with their targets, for the summary page.
    pub fn day_exercises(&self) -> Vec<DayExercise> {
        self.flow
            .as_ref()
            .map(|flow| flow.exercises().to_vec())
            .unwrap_or_default()
    }

    /// "跳过这个动作": keeps finished sets as a partial record and moves on to
    /// the next exercise (or the day summary).
    pub fn skip_exercise(&mut self) {
        if !matches!(
            self.stage(),
            Some(Stage::Demonstration)
                | Some(Stage::StationCheck)
                | Some(Stage::Countdown)
                | Some(Stage::Training)
                | Some(Stage::Rest)
                | Some(Stage::InterExerciseRest)
        ) {
            return;
        }
        self.send(FlowEvent::SkipExercise);
        self.analyzer = None;
        self.guidance = None;
        self.pending_cue = None;
        self.live.clear();
    }

    /// Captured plan baseline, if any.
    pub fn plan_baseline(&self) -> Option<&[u8]> {
        self.plan_baseline.as_deref()
    }

    /// Allocates (once) and returns the `session_group` every record of this
    /// training day shares.
    pub fn take_session_group(&mut self, next: impl FnOnce() -> u64) -> u64 {
        *self.session_group.get_or_insert_with(next)
    }

    /// Captures the plan baseline (cumulative sets before this session) once
    /// so repeated per-exercise writes stay idempotent.
    pub fn set_plan_baseline(&mut self, baseline: Vec<u8>) {
        if self.plan_baseline.is_none() {
            self.plan_baseline = Some(baseline);
        }
    }

    /// Latest plan verdict of this day.
    pub fn plan_result(&self) -> Option<&raiden_plan::DayAttemptResult> {
        self.plan_result.as_ref()
    }

    /// Stores the plan verdict returned by the recording helper.
    pub fn set_plan_result(&mut self, result: raiden_plan::DayAttemptResult) {
        self.plan_result = Some(result);
    }

    /// Snapshot of the finished session for the local history. Returns `None`
    /// until the flow reaches its save gate with at least one finished set,
    /// which is exactly the no-write contract for a first-set abort.
    /// `session_group` is allocated by the caller (the app takes
    /// `history.next_session_group()` once per training session/day);
    /// `started_at`/`finished_at` are wall-clock stamps supplied by the app.
    pub fn training_record(
        &self,
        session_group: u64,
        started_at_unix_seconds: i64,
        finished_at_unix_seconds: i64,
    ) -> Option<TrainingRecord> {
        self.flow.as_ref()?.pending_record()?.to_training_record(
            session_group,
            started_at_unix_seconds,
            finished_at_unix_seconds,
            self.plan_launch.as_ref().map(PlanLaunch::snapshot),
        )
    }

    /// 1-based number shown while a set is active; during rest this is the set
    /// that just finished.
    pub fn current_set(&self) -> u8 {
        self.flow
            .as_ref()
            .map_or(1, |flow| flow.exercise_flow().current_set())
    }

    pub fn rest_remaining_seconds(&self) -> u64 {
        self.flow
            .as_ref()
            .map_or(0, |flow| flow.exercise_flow().rest_remaining_seconds())
    }

    pub fn rest_seconds(&self) -> u16 {
        self.flow.as_ref().map_or(REST_SECONDS_DEFAULT, |flow| {
            flow.exercise_flow().rest_seconds()
        })
    }

    /// The cue that should currently be visible, if any.
    pub fn live_cue(&self) -> Option<LiveCue> {
        if self.is_paused() || !self.stage_is_active() {
            return None;
        }
        let timestamp = self.last_timestamp.unwrap_or_default();
        self.live.display.current(timestamp)
    }

    pub fn take_pending_cue(&mut self) -> Option<PendingLiveCue> {
        self.pending_cue.take()
    }

    /// Feeds one observation. `muted` only affects speech; the arbiter still
    /// applies the same display/cycle/cooldown rules.
    pub fn advance(
        &mut self,
        timestamp: Duration,
        pose: Option<&Pose>,
        muted: bool,
    ) -> Vec<ExerciseEvent> {
        if !self.stage_is_active() || self.is_paused() || self.is_demo_only() {
            return Vec::new();
        }
        if self.last_timestamp == Some(timestamp) {
            return Vec::new();
        }
        self.last_timestamp = Some(timestamp);

        let Some(analyzer) = self.analyzer.as_mut() else {
            return Vec::new();
        };
        let missing = pose.is_none_or(|pose| !analyzer.body_visible(pose));
        if missing {
            self.live.mark_missing(timestamp);
        } else {
            self.live.mark_present();
        }
        let body_lost = self.live.full_body_lost(timestamp);

        let events = analyzer.push_frame(timestamp, pose);
        self.reps = analyzer.counted_reps();
        self.depth = analyzer.amplitude();
        let attempts = analyzer.attempts();
        let set_ends_now = events
            .iter()
            .any(|event| matches!(event, ExerciseEvent::SetEnded(_)));

        for event in &events {
            match event {
                ExerciseEvent::Attempt(attempt) => {
                    if !set_ends_now {
                        self.observe_attempt(timestamp, attempt, muted);
                    }
                }
                ExerciseEvent::Rep(_) => {
                    self.send(FlowEvent::RepCompleted);
                }
                ExerciseEvent::Paused { guidance } => {
                    self.guidance = Some(guidance.clone());
                }
                ExerciseEvent::Resumed => {
                    self.guidance = None;
                    self.live.interrupt();
                }
                ExerciseEvent::SetEnded(summary) => {
                    self.send(FlowEvent::SetFinished(summary.clone()));
                }
            }
        }

        if set_ends_now {
            // The flow left Training; the next set gets a fresh analyzer when
            // its workout screen is entered.
            self.analyzer = None;
            self.guidance = None;
            self.live.clear();
            self.pending_cue = None;
        } else if body_lost && self.stage_is_active() {
            let mut issues = IssueFlags::empty();
            issues.insert(LiveIssue::FullBodyLost);
            let cycle = self.live.cycle_between_attempts(attempts);
            if let Some(cue) = self
                .live
                .observe(self.exercise_id, timestamp, cycle, issues, muted)
            {
                self.pending_cue = Some(cue);
            }
        }

        events
    }

    fn observe_attempt(&mut self, timestamp: Duration, attempt: &AttemptRecord, muted: bool) {
        // Generic attempt flags are in spec metric order (amplitude,
        // alignment, tempo). For the goblet squat that is depth-insufficient,
        // knee-inward and fast-descent, mapped onto the unchanged cue
        // priorities; the arbitrator still picks the highest-priority issue.
        // Semanticising `LiveIssue` itself is issue #28, not this prefactor.
        let mut issues = IssueFlags::empty();
        if attempt.issues[2] {
            issues.insert(LiveIssue::DescentTooFast);
        }
        if attempt.issues[1] {
            issues.insert(LiveIssue::KneeInward);
        }
        if attempt.issues[0] {
            issues.insert(LiveIssue::ShallowDepth);
        }
        if issues.is_empty() {
            return;
        }
        let cycle = self.live.cycle_for_attempt(attempt);
        if let Some(cue) = self
            .live
            .observe(self.exercise_id, timestamp, cycle, issues, muted)
        {
            self.pending_cue = Some(cue);
        }
    }

    /// Ends the current set early (the "结束本组" button).
    pub fn end_set(&mut self) -> Option<SetSummary> {
        if !self.stage_is_active() || self.is_paused() {
            return None;
        }
        let summary = self.analyzer.as_mut()?.finish_set();
        self.send(FlowEvent::SetFinished(summary.clone()));
        self.analyzer = None;
        self.guidance = None;
        self.live.clear();
        self.pending_cue = None;
        Some(summary)
    }

    /// Advances a rest countdown — between sets or between exercises — by the
    /// frame delta. Returns `true` when the rest just ended.
    pub fn tick_rest(&mut self, delta: Duration) -> bool {
        if !self.is_resting() && !self.is_inter_resting() {
            return false;
        }
        self.send(FlowEvent::RestTick(delta));
        !self.is_resting() && !self.is_inter_resting()
    }

    /// "+15 秒" on either rest page.
    pub fn extend_rest(&mut self) {
        if !self.is_resting() && !self.is_inter_resting() {
            return;
        }
        self.send(FlowEvent::RestExtended);
    }

    /// "提前开始": ends the between-set or inter-exercise rest early.
    pub fn skip_rest(&mut self) {
        if !self.is_resting() && !self.is_inter_resting() {
            return;
        }
        self.send(FlowEvent::RestSkipped);
    }

    /// Rest-page stepper for the next set's target effective reps.
    ///
    /// Clamped to the exercise's safe range, applies to this session's next
    /// set only and never touches the stored quick-start defaults or any
    /// already-finished set. Returns whether the value changed.
    pub fn adjust_next_target(&mut self, delta: i16) -> bool {
        if !self.is_resting() {
            return false;
        }
        let range = self.exercise_id.spec().rep_range;
        let current = i32::from(self.target_reps());
        let next = (current + i32::from(delta)).clamp(i32::from(range.min), i32::from(range.max));
        let next = u8::try_from(next).unwrap_or(self.target_reps());
        if next == self.target_reps() {
            return false;
        }
        self.send(FlowEvent::NextTargetAdjusted(next));
        true
    }

    /// "重做本组": discard the in-progress set and return to the station check.
    /// Completed sets are kept; the set index does not advance.
    pub fn redo_set(&mut self) -> bool {
        if !self.stage_is_active() {
            return false;
        }
        self.send(FlowEvent::RedoSet);
        self.analyzer = None;
        self.reset_set_view();
        true
    }

    /// Freezes counting, the rest countdown and the live cue; the current
    /// in-progress rep is discarded so the paused interval is never counted.
    pub fn pause(&mut self) {
        if self.is_paused() {
            return;
        }
        if !matches!(
            self.stage(),
            Some(Stage::Training | Stage::Rest | Stage::Countdown | Stage::InterExerciseRest)
        ) {
            return;
        }
        self.send(FlowEvent::Pause);
        self.pending_cue = None;
        self.pending_voice = None;
        self.live.clear();
    }

    /// Resumes after a pause without backfilling the paused interval.
    pub fn resume(&mut self) {
        if !self.is_paused() {
            return;
        }
        self.send(FlowEvent::Resume);
        if let Some(analyzer) = self.analyzer.as_mut() {
            analyzer.interrupt();
        }
        self.last_timestamp = None;
        self.live.interrupt();
        self.pending_cue = None;
    }

    /// Stops counting and rest for good. The terminal stage is either the save
    /// gate (≥ 1 finished set) or the 0-set home exit.
    pub fn stop(&mut self) {
        self.send(FlowEvent::EndSession);
        self.pending_cue = None;
        self.pending_voice = None;
        self.live.clear();
        self.analyzer = None;
        self.guidance = None;
    }

    /// Reports the caller's record write back to the flow. The summary page is
    /// entered either way; only the rendered status differs.
    pub fn report_save(&mut self, write: crate::history::HistoryWrite) {
        let event = if write.is_failure() {
            FlowEvent::RecordSaveFailed
        } else {
            FlowEvent::RecordSaved
        };
        self.send(event);
    }

    /// One-tap feel on the summary page. The app then applies
    /// [`Self::feel`] to the record it just wrote.
    pub fn select_feel(&mut self, feel: Feel) {
        self.send(FlowEvent::FeelSelected(feel));
    }

    /// Optional note on the summary page. Blank clears it.
    pub fn edit_note(&mut self, note: impl Into<String>) {
        self.send(FlowEvent::NoteEdited(note.into()));
    }

    /// Latest feel selected through the flow.
    pub fn feel(&self) -> Option<Feel> {
        self.flow.as_ref().and_then(DayFlow::feel)
    }

    /// Latest note edited through the flow.
    pub fn note(&self) -> Option<&str> {
        self.flow.as_ref().and_then(DayFlow::note)
    }
}

/// The single pause/stop entry point shared by the buttons and the keyboard.
pub fn interrupt_training(
    state: &mut WorkoutState,
    voice: &mut VoiceRuntime,
    commands: &mut Commands,
    interrupt: Interrupt,
) {
    match interrupt {
        Interrupt::Pause => {
            if state.is_paused() {
                state.resume();
            } else {
                state.pause();
                voice.stop(raiden_voice::StopReason::Skipped);
                voice.stop_playback(commands);
            }
        }
        Interrupt::End => {
            state.stop();
            voice.stop(raiden_voice::StopReason::Skipped);
            voice.stop_playback(commands);
            info!("训练已结束：计次、倒计时与语音立即停止");
        }
    }
}

pub struct WorkoutPlugin;

impl Plugin for WorkoutPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorkoutState>()
            .init_resource::<WorkoutLaunch>()
            .add_systems(OnEnter(Screen::Demonstration), prepare_demonstration)
            .add_systems(OnEnter(Screen::StationCheck), prepare_station)
            .add_systems(OnEnter(Screen::WorkoutPreview), prepare_workout)
            .add_systems(OnEnter(Screen::Home), reset_session)
            .add_systems(Update, (finalize_flow, drive_flow_screen).chain())
            .add_systems(
                Update,
                (advance_workout, forward_live_cue, forward_workout_voice)
                    .chain()
                    .run_if(in_state(Screen::WorkoutPreview)),
            )
            .add_systems(
                Update,
                handle_shortcuts.run_if(in_state(Screen::WorkoutPreview)),
            )
            .add_systems(
                Update,
                handle_shortcuts.run_if(in_state(Screen::Transition)),
            )
            .add_systems(Update, handle_shortcuts.run_if(in_state(Screen::Rest)));
    }
}

/// Starts the queued launch (quick start or a whole plan day) once.
fn start_launch(
    session: &AppSession,
    custom: &crate::custom_exercises::CustomExercises,
    launch: &mut WorkoutLaunch,
    state: &mut WorkoutState,
) {
    if state.flow.is_some() {
        return;
    }
    let (quick, mode, plan) = launch.take_launch(session.quick_start());
    // A custom exercise with a valid, discriminative template keeps the
    // requested mode (assessed with camera); otherwise the flow below falls
    // back to no-recognition companion mode with a clear explanation.
    state.set_custom_templates(custom.usable_templates());
    let names: Vec<(ExerciseId, String)> = match plan.as_ref() {
        Some(plan) => plan
            .day
            .exercises
            .iter()
            .map(|slot| (slot.exercise_id, custom.name_zh(slot.exercise_id)))
            .collect(),
        None => vec![(quick.exercise(), custom.name_zh(quick.exercise()))],
    };
    if let Some(plan) = plan {
        state.begin_plan_day(&plan, session.auto_countdown());
    } else {
        state.begin_quick_start_in_mode(quick, session.auto_countdown(), mode);
    }
    state.set_exercise_names(names);
    state.mark_session_started(now_unix_seconds());
}

fn prepare_demonstration(
    session: Res<AppSession>,
    custom: Res<crate::custom_exercises::CustomExercises>,
    mut launch: ResMut<WorkoutLaunch>,
    mut state: ResMut<WorkoutState>,
    mut summary: ResMut<SummaryState>,
) {
    if !session.can_start_workout() {
        return;
    }
    if state.flow.is_none() {
        summary.reset();
    }
    start_launch(&session, &custom, &mut launch, &mut state);
    // 自动跳过策略 applies once per exercise of the day, so a re-opened
    // demonstration ("完整重看") is never skipped again.
    if state.apply_demo_skip_strategy(session.demo_mode() == raiden_exercise::DemoMode::Skip) {
        state.skip_demonstration();
    }
    state.mark_session_started(now_unix_seconds());
}

fn prepare_station(
    session: Res<AppSession>,
    custom: Res<crate::custom_exercises::CustomExercises>,
    mut launch: ResMut<WorkoutLaunch>,
    mut state: ResMut<WorkoutState>,
    mut summary: ResMut<SummaryState>,
) {
    if state.flow.is_none() {
        summary.reset();
    }
    start_launch(&session, &custom, &mut launch, &mut state);
    // A direct station entry (developer switch or a fresh session) skips the
    // demonstration without touching completed sets.
    if state.stage() == Some(Stage::Demonstration) {
        state.finish_demonstration();
    }
    state.mark_session_started(now_unix_seconds());
}

fn prepare_workout(
    session: Res<AppSession>,
    custom: Res<crate::custom_exercises::CustomExercises>,
    mut launch: ResMut<WorkoutLaunch>,
    mut state: ResMut<WorkoutState>,
    mut summary: ResMut<SummaryState>,
) {
    if state.flow.is_none() {
        summary.reset();
    }
    start_launch(&session, &custom, &mut launch, &mut state);
    if state.stage() == Some(Stage::Demonstration) {
        state.finish_demonstration();
    }
    // Manual mode: a direct workout-screen entry still needs the explicit
    // start. In automatic mode the countdown belongs to the station screen,
    // which keeps the camera preview and the reference frame visible.
    if state.stage() == Some(Stage::StationCheck)
        && (!state.auto_countdown() || state.is_demo_only())
    {
        state.mark_station_ready();
    }
    state.mark_session_started(now_unix_seconds());
    if state.stage_is_active() && state.analyzer.is_none() {
        state.start_set();
    }
}

fn reset_session(mut state: ResMut<WorkoutState>) {
    state.reset_session();
}

/// Writes each finished exercise once it reaches the flow's save gate, feeds
/// the day's outcomes back to the plan, and turns the terminal stage into the
/// day summary (or the 0-set home exit). Every record of the day shares one
/// `session_group`.
fn finalize_flow(
    mut state: ResMut<WorkoutState>,
    mut history: ResMut<TrainingHistoryResource>,
    mut plans: ResMut<PlanLibraryResource>,
    mut summary: ResMut<SummaryState>,
    store: Res<SessionStoreResource>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if state.is_awaiting_save() {
        let finished_at = now_unix_seconds();
        let started_at = state.started_at_unix_seconds().unwrap_or(finished_at);
        let session_group = state.take_session_group(|| history.0.next_session_group());
        let Some(record) = state.training_record(session_group, started_at, finished_at) else {
            error!("训练流到达保存门但没有可写记录，按未写入处理");
            state.reset_session();
            next_screen.set(Screen::Home);
            return;
        };
        info!(
            "训练日动作结束：{}，共 {} 次{}，写入本地训练记录（session_group {session_group}）",
            record.sets_label(),
            record.total_reps(),
            if record.mode() == RecordMode::DemoOnly {
                "完成次数"
            } else {
                "有效次数"
            }
        );
        let write = save_record(&mut history.0, &store, record.clone());
        summary.records.push(record);
        summary.write = Some(write);
        // Moves the day flow on: next exercise's inter rest, or the summary.
        state.report_save(write);
        apply_plan_progress(&mut state, &mut plans, &store);
        match write {
            crate::history::HistoryWrite::Saved => info!("训练记录已保存到本机"),
            crate::history::HistoryWrite::Failed => {
                warn!("训练记录未写入磁盘，仅当前运行可见")
            }
        }
    }

    if state.is_complete() && !state.day_finalized {
        state.day_finalized = true;
        finish_summary(&state, &mut summary, &plans);
    } else if state.is_ended() && !state.day_finalized {
        state.day_finalized = true;
        summary.reset();
        state.reset_session();
        next_screen.set(Screen::Home);
    }
}

/// Records the day's cumulative outcomes in the plan library. Safe to call
/// after every exercise: the baseline keeps the values idempotent and the pure
/// plan layer owns completion, skipping and replay counting.
fn apply_plan_progress(
    state: &mut WorkoutState,
    plans: &mut PlanLibraryResource,
    store: &SessionStoreResource,
) {
    let Some(launch) = state.plan_launch().cloned() else {
        return;
    };
    if state.plan_baseline().is_none() {
        state.set_plan_baseline(day_baseline(&plans.0, &launch));
    }
    let baseline = state.plan_baseline().unwrap_or_default().to_vec();
    let outcomes = state.day_outcomes();
    match record_day_outcomes(&mut plans.0, &launch, &baseline, &outcomes) {
        Ok(result) => {
            info!(
                "计划训练日已记录：第 {} 天，完成 {}，下一天 {}",
                result.day_index + 1,
                result.day_completed,
                result.next_day_index
            );
            state.set_plan_result(result);
            if !persist_plans(&plans.0, store) {
                warn!("计划进度未能写入磁盘，仅当前运行可见");
            }
        }
        Err(error) => warn!("计划训练日未能记录：{error}"),
    }
}

/// Fills the summary page's per-exercise rows and plan progress.
fn finish_summary(state: &WorkoutState, summary: &mut SummaryState, plans: &PlanLibraryResource) {
    summary.rows = state
        .day_outcomes()
        .into_iter()
        .map(|outcome| crate::history::DaySummaryRow {
            exercise_id: outcome.exercise_id,
            completed_sets: outcome.completed_sets,
            target_sets: outcome.target_sets,
            mode: outcome.mode,
            skipped: outcome.skipped,
        })
        .collect();
    let Some(launch) = state.plan_launch() else {
        summary.plan = None;
        return;
    };
    let plan = plans.0.plan(&launch.plan_id);
    let progress = plans.0.progress_for(&launch.plan_id);
    let result = state.plan_result();
    summary.plan = Some(crate::history::DayPlanProgress {
        plan_name: launch.plan_name.clone(),
        day_index: launch.day_index,
        total_days: plan.map_or(0, |plan| plan.days.len()),
        day_completed: result.is_some_and(|result| result.day_completed),
        newly_completed: result.is_some_and(|result| result.newly_completed),
        finished: result.is_some_and(|result| result.finished),
        next_day_index: progress.map_or(0, |progress| progress.next_day_index()),
        completed_days: progress.map_or(0, |progress| progress.completed_count()),
        completed_cycles: progress.map_or(0, |progress| progress.completed_cycles()),
    });
}

/// Keeps the visible screen on the stage the pure flow reports. The save gate
/// is not a page: the write happens in the same frame, so the user stays on
/// the workout/rest screen until the summary is actually ready.
fn drive_flow_screen(
    state: Res<WorkoutState>,
    current: Res<State<Screen>>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    let Some(stage) = state.stage() else {
        return;
    };
    if !matches!(
        current.get(),
        Screen::Demonstration
            | Screen::StationCheck
            | Screen::WorkoutPreview
            | Screen::Rest
            | Screen::Transition
    ) {
        return;
    }
    let target = match stage {
        Stage::Demonstration => Screen::Demonstration,
        // The countdown stays on the station screen so the preview, the human
        // reference frame and the out-of-frame cancel keep working.
        Stage::StationCheck | Stage::Countdown => Screen::StationCheck,
        Stage::Training => Screen::WorkoutPreview,
        Stage::Rest => Screen::Rest,
        Stage::InterExerciseRest => Screen::Transition,
        Stage::AwaitingSave => return,
        Stage::Summary => Screen::Summary,
        Stage::Ended => Screen::Home,
    };
    if *current.get() != target {
        next_screen.set(target);
    }
}

fn advance_workout(
    mut runtime: ResMut<PoseRuntime>,
    voice: Res<VoiceRuntime>,
    mut state: ResMut<WorkoutState>,
) {
    runtime.poll();
    let Some(observation) = runtime.observation() else {
        return;
    };
    let timestamp = observation.timestamp;
    let pose = observation.pose.clone();
    state.advance(timestamp, pose.as_ref(), voice.is_muted());
}

fn forward_live_cue(mut state: ResMut<WorkoutState>, mut voice: ResMut<VoiceRuntime>) {
    if let Some(cue) = state.take_pending_cue() {
        voice.submit_live_cue(cue.text, cue.priority, cue.detected_at, cue.issue);
    }
}

/// Sends the rep-count / rest-reminder line produced this frame through the
/// same arbiter as the live cues. The station screen keeps its own forwarder
/// for the countdown.
pub fn forward_workout_voice(mut state: ResMut<WorkoutState>, mut voice: ResMut<VoiceRuntime>) {
    if let Some(prompt) = state.take_pending_voice() {
        voice.speak_priority(&prompt.text, prompt.priority);
    }
}

fn handle_shortcuts(
    keys: Res<ButtonInput<KeyCode>>,
    mut state: ResMut<WorkoutState>,
    mut voice: ResMut<VoiceRuntime>,
    mut commands: Commands,
) {
    match shortcut_interrupt(&keys) {
        Some(Interrupt::End) => {
            interrupt_training(&mut state, &mut voice, &mut commands, Interrupt::End);
        }
        Some(Interrupt::Pause) => {
            interrupt_training(&mut state, &mut voice, &mut commands, Interrupt::Pause);
        }
        None => {}
    }
}

/// Keyboard mapping shared by the workout and rest screens. Kept separate so
/// the mapping can be tested without constructing a real voice backend.
fn shortcut_interrupt(keys: &ButtonInput<KeyCode>) -> Option<Interrupt> {
    if keys.just_pressed(KeyCode::Escape) {
        Some(Interrupt::End)
    } else if keys.just_pressed(KeyCode::Space) {
        Some(Interrupt::Pause)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{HistoryWrite, load_history, save_record, update_record};
    use crate::session::SessionStoreResource;
    use raiden_exercise::SetEndReason;
    use raiden_history::TrainingHistory;
    use raiden_plan::{Plan, PlanLibrary};
    use raiden_pose::{Keypoint, KeypointKind};
    use raiden_store::SessionStore;
    use tempfile::tempdir;

    fn standing() -> Pose {
        let mut keypoints = [Keypoint::missing(); 17];
        let set = |keypoints: &mut [Keypoint; 17], kind: KeypointKind, x: f32, y: f32| {
            keypoints[kind.coco_index()] = Keypoint::new(x, y, 0.95);
        };
        set(&mut keypoints, KeypointKind::LeftShoulder, 0.44, 0.20);
        set(&mut keypoints, KeypointKind::RightShoulder, 0.56, 0.20);
        set(&mut keypoints, KeypointKind::LeftHip, 0.44, 0.46);
        set(&mut keypoints, KeypointKind::RightHip, 0.56, 0.46);
        set(&mut keypoints, KeypointKind::LeftKnee, 0.42, 0.70);
        set(&mut keypoints, KeypointKind::RightKnee, 0.58, 0.70);
        set(&mut keypoints, KeypointKind::LeftAnkle, 0.41, 0.92);
        set(&mut keypoints, KeypointKind::RightAnkle, 0.59, 0.92);
        Pose::new(keypoints)
    }

    fn active_state() -> WorkoutState {
        let mut state = WorkoutState::default();
        state.begin_session(10, 60);
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        state
    }

    fn next_set(state: &mut WorkoutState) {
        state.mark_station_ready();
        state.start_set();
    }

    const CUSTOM_VALLEY: f32 = 0.20;
    const CUSTOM_AMPLITUDE: f32 = 1.30;

    fn custom_template(cycle_seconds: f32) -> KinematicTemplate {
        let curve = (0..raiden_motion::PHASE_SAMPLE_COUNT)
            .map(|index| {
                let phase = index as f32 / (raiden_motion::PHASE_SAMPLE_COUNT - 1) as f32;
                CUSTOM_VALLEY
                    + CUSTOM_AMPLITUDE * 0.5 * (1.0 - (std::f32::consts::TAU * phase).cos())
            })
            .collect();
        KinematicTemplate {
            cycle_seconds,
            phase_sample_count: raiden_motion::PHASE_SAMPLE_COUNT,
            drivers: vec![raiden_motion::KinematicDriver {
                role: raiden_motion::BoneRole::LeftUpperArm,
                amplitude_rad: CUSTOM_AMPLITUDE,
                peak_angle_rad: CUSTOM_VALLEY + CUSTOM_AMPLITUDE,
                valley_angle_rad: CUSTOM_VALLEY,
                peak_threshold_rad: CUSTOM_VALLEY + 0.75 * CUSTOM_AMPLITUDE,
                valley_threshold_rad: CUSTOM_VALLEY + 0.25 * CUSTOM_AMPLITUDE,
                reference_curve: curve,
            }],
        }
    }

    fn custom_pose(angle: f32) -> Pose {
        let mut pose = standing();
        let shoulder = pose.get(KeypointKind::LeftShoulder);
        let elbow = Keypoint::new(
            shoulder.x + angle.sin() * 0.20,
            shoulder.y + angle.cos() * 0.20,
            0.95,
        );
        pose.set(KeypointKind::LeftElbow, elbow);
        pose.set(
            KeypointKind::LeftWrist,
            Keypoint {
                x: elbow.x,
                y: elbow.y + 0.18,
                ..elbow
            },
        );
        pose
    }

    fn feed_custom_reps(
        state: &mut WorkoutState,
        cycles: usize,
        cycle_seconds: f32,
        amplitude_scale: f32,
    ) -> (Vec<PendingLiveCue>, Vec<PendingVoice>) {
        let frame_ms = 33_u64;
        let mut timestamp = Duration::ZERO;
        let mut cues = Vec::new();
        let mut voices = Vec::new();
        let feed = |state: &mut WorkoutState,
                    timestamp: Duration,
                    angle: f32,
                    cues: &mut Vec<PendingLiveCue>,
                    voices: &mut Vec<PendingVoice>| {
            state.advance(timestamp, Some(&custom_pose(angle)), false);
            if let Some(cue) = state.take_pending_cue() {
                cues.push(cue);
            }
            while let Some(voice) = state.take_pending_voice() {
                voices.push(voice);
            }
        };
        for _ in 0..2 {
            feed(state, timestamp, CUSTOM_VALLEY, &mut cues, &mut voices);
            timestamp += Duration::from_millis(frame_ms);
        }
        let frames = ((cycle_seconds / 0.033).round() as usize).max(4);
        for _ in 0..cycles {
            for frame in 1..=frames {
                let phase = frame as f32 / frames as f32;
                let angle = CUSTOM_VALLEY
                    + CUSTOM_AMPLITUDE
                        * amplitude_scale
                        * 0.5
                        * (1.0 - (std::f32::consts::TAU * phase).cos());
                feed(state, timestamp, angle, &mut cues, &mut voices);
                timestamp += Duration::from_millis(frame_ms);
            }
        }
        for _ in 0..4 {
            feed(state, timestamp, CUSTOM_VALLEY, &mut cues, &mut voices);
            timestamp += Duration::from_millis(frame_ms);
        }
        (cues, voices)
    }

    fn custom_active_state(cycle_seconds: f32, target_reps: u8) -> (WorkoutState, ExerciseId) {
        let custom_id = ExerciseId::custom("demo_move").expect("custom id");
        let mut state = WorkoutState::default();
        state.register_custom_template(custom_id, custom_template(cycle_seconds));
        state.set_exercise_names([(custom_id, "我的示范动作".to_string())]);
        state.begin_quick_start_in_mode(
            QuickStart::new(custom_id, 1, target_reps, 60),
            false,
            RecordMode::Assessed,
        );
        assert!(!state.is_demo_only());
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        (state, custom_id)
    }

    #[test]
    fn a_biceps_curl_session_counts_the_real_benchmark_end_to_end() {
        #[derive(serde::Deserialize)]
        struct Dump {
            frames: Vec<DumpFrame>,
        }
        #[derive(serde::Deserialize)]
        struct DumpFrame {
            timestamp_ms: u64,
            #[serde(default)]
            keypoints: Vec<DumpKeypoint>,
        }
        #[derive(serde::Deserialize)]
        struct DumpKeypoint {
            x: f32,
            y: f32,
            confidence: f32,
        }

        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../benchmarks/biceps_curl/standard.keypoints.json");
        let dump: Dump = serde_json::from_str(
            &std::fs::read_to_string(&path).expect("read curl benchmark keypoints"),
        )
        .expect("parse curl benchmark keypoints");

        let mut state = WorkoutState::default();
        state.begin_quick_start_with(QuickStart::new(ExerciseId::BicepsCurl, 1, 10, 60), false);
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        assert_eq!(state.exercise_id(), ExerciseId::BicepsCurl);

        for frame in &dump.frames {
            let pose = if frame.keypoints.len() == 17 {
                let mut keypoints = [Keypoint::missing(); 17];
                for (slot, keypoint) in keypoints.iter_mut().zip(&frame.keypoints) {
                    *slot = Keypoint::new(keypoint.x, keypoint.y, keypoint.confidence);
                }
                Some(Pose::new(keypoints))
            } else {
                None
            };
            state.advance(
                Duration::from_millis(frame.timestamp_ms),
                pose.as_ref(),
                false,
            );
        }

        assert_eq!(state.reps(), 2);
        let summary = state.end_set().expect("curl set ends manually");
        assert_eq!(summary.exercise_id, ExerciseId::BicepsCurl);
        assert_eq!(summary.reps, 2);
        assert_eq!(summary.advice.len(), 3);
        assert!(summary.metrics[0].value >= 0.99);
        assert_eq!(summary.metrics[1].value, 0.0);
        assert_eq!(summary.metrics[2].value, 0.0);
        // The curl's upper-body visibility rule must not mistake the cropped
        // legs for a lost body and fire the whole-body cue.
        assert!(state.live_cue().is_none());
    }

    #[test]
    fn a_standing_press_session_counts_the_real_benchmark_end_to_end() {
        #[derive(serde::Deserialize)]
        struct Dump {
            frames: Vec<DumpFrame>,
        }
        #[derive(serde::Deserialize)]
        struct DumpFrame {
            timestamp_ms: u64,
            #[serde(default)]
            keypoints: Vec<StandardPressKeypoint>,
        }
        #[derive(serde::Deserialize)]
        struct StandardPressKeypoint {
            x: f32,
            y: f32,
            confidence: f32,
        }

        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../benchmarks/shoulder_press/standard.keypoints.json");
        let dump: Dump = serde_json::from_str(
            &std::fs::read_to_string(&path).expect("read press benchmark keypoints"),
        )
        .expect("parse press benchmark keypoints");

        let mut state = WorkoutState::default();
        state.begin_quick_start_with(QuickStart::new(ExerciseId::StandingPress, 1, 10, 60), false);
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        assert_eq!(state.exercise_id(), ExerciseId::StandingPress);

        for frame in &dump.frames {
            let pose = if frame.keypoints.len() == 17 {
                let mut keypoints = [Keypoint::missing(); 17];
                for (slot, keypoint) in keypoints.iter_mut().zip(&frame.keypoints) {
                    *slot = Keypoint::new(keypoint.x, keypoint.y, keypoint.confidence);
                }
                Some(Pose::new(keypoints))
            } else {
                None
            };
            state.advance(
                Duration::from_millis(frame.timestamp_ms),
                pose.as_ref(),
                false,
            );
        }

        assert_eq!(state.reps(), 3);
        let summary = state.end_set().expect("press set ends manually");
        assert_eq!(summary.exercise_id, ExerciseId::StandingPress);
        assert_eq!(summary.reps, 3);
        assert_eq!(summary.advice.len(), 3);
        assert!(summary.metrics[0].value >= 0.99);
        assert!(summary.metrics[1].value >= 0.99);
        assert_eq!(summary.metrics[2].value, 0.0);
        assert!(state.live_cue().is_none());
    }

    #[test]
    fn a_reverse_lunge_session_counts_the_real_benchmark_end_to_end() {
        #[derive(serde::Deserialize)]
        struct Dump {
            frames: Vec<DumpFrame>,
        }
        #[derive(serde::Deserialize)]
        struct DumpFrame {
            timestamp_ms: u64,
            #[serde(default)]
            keypoints: Vec<LungeKeypoint>,
        }
        #[derive(serde::Deserialize)]
        struct LungeKeypoint {
            x: f32,
            y: f32,
            confidence: f32,
        }

        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../benchmarks/reverse_lunge/standard.keypoints.json");
        let dump: Dump = serde_json::from_str(
            &std::fs::read_to_string(&path).expect("read lunge benchmark keypoints"),
        )
        .expect("parse lunge benchmark keypoints");

        let mut state = WorkoutState::default();
        state.begin_quick_start_with(QuickStart::new(ExerciseId::ReverseLunge, 1, 10, 60), false);
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        assert_eq!(state.exercise_id(), ExerciseId::ReverseLunge);

        for frame in &dump.frames {
            let pose = if frame.keypoints.len() == 17 {
                let mut keypoints = [Keypoint::missing(); 17];
                for (slot, keypoint) in keypoints.iter_mut().zip(&frame.keypoints) {
                    *slot = Keypoint::new(keypoint.x, keypoint.y, keypoint.confidence);
                }
                Some(Pose::new(keypoints))
            } else {
                None
            };
            state.advance(
                Duration::from_millis(frame.timestamp_ms),
                pose.as_ref(),
                false,
            );
        }

        assert_eq!(state.reps(), 3);
        let summary = state.end_set().expect("lunge set ends manually");
        assert_eq!(summary.exercise_id, ExerciseId::ReverseLunge);
        assert_eq!(summary.reps, 3);
        assert_eq!(summary.advice.len(), 3);
        assert!(summary.metrics[0].value >= 0.99);
        assert_eq!(summary.metrics[1].value, 0.0);
        assert_eq!(summary.metrics[2].value, 0.0);
    }

    #[test]
    fn a_lateral_raise_session_counts_the_real_benchmark_end_to_end() {
        #[derive(serde::Deserialize)]
        struct Dump {
            frames: Vec<DumpFrame>,
        }
        #[derive(serde::Deserialize)]
        struct DumpFrame {
            timestamp_ms: u64,
            #[serde(default)]
            keypoints: Vec<LateralRaiseKeypoint>,
        }
        #[derive(serde::Deserialize)]
        struct LateralRaiseKeypoint {
            x: f32,
            y: f32,
            confidence: f32,
        }

        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../benchmarks/lateral_raise/standard.keypoints.json");
        let dump: Dump = serde_json::from_str(
            &std::fs::read_to_string(&path).expect("read raise benchmark keypoints"),
        )
        .expect("parse raise benchmark keypoints");

        let mut state = WorkoutState::default();
        state.begin_quick_start_with(QuickStart::new(ExerciseId::LateralRaise, 1, 12, 60), false);
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        assert_eq!(state.exercise_id(), ExerciseId::LateralRaise);

        for frame in &dump.frames {
            let pose = if frame.keypoints.len() == 17 {
                let mut keypoints = [Keypoint::missing(); 17];
                for (slot, keypoint) in keypoints.iter_mut().zip(&frame.keypoints) {
                    *slot = Keypoint::new(keypoint.x, keypoint.y, keypoint.confidence);
                }
                Some(Pose::new(keypoints))
            } else {
                None
            };
            state.advance(
                Duration::from_millis(frame.timestamp_ms),
                pose.as_ref(),
                false,
            );
        }

        assert_eq!(state.reps(), 6);
        let summary = state.end_set().expect("raise set ends manually");
        assert_eq!(summary.exercise_id, ExerciseId::LateralRaise);
        assert_eq!(summary.reps, 6);
        assert_eq!(summary.advice.len(), 3);
        assert!(summary.metrics[0].value >= 0.99);
        assert_eq!(summary.metrics[1].value, 0.0);
        assert_eq!(summary.metrics[2].value, 0.0);
        // The raise's upper-body visibility rule must not mistake the cropped
        // legs for a lost body and fire the whole-body cue.
        assert!(state.live_cue().is_none());
    }

    #[test]
    fn a_three_set_session_rests_twice_then_completes() {
        let mut state = active_state();
        let first = state.end_set().expect("first set ends");
        assert_eq!(first.reason, SetEndReason::Manual);
        assert!(state.is_resting());
        assert_eq!(state.completed_sets(), 1);
        assert_eq!(state.current_set(), 1);
        assert_eq!(state.rest_remaining_seconds(), 60);

        assert!(!state.tick_rest(Duration::from_secs(59)));
        assert!(state.tick_rest(Duration::from_secs(1)));
        assert_eq!(state.stage(), Some(Stage::StationCheck));
        assert_eq!(state.current_set(), 2);
        next_set(&mut state);
        assert_eq!(state.reps(), 0);
        state.end_set().expect("second set ends");
        assert!(state.is_resting());
        assert_eq!(state.completed_sets(), 2);

        state.skip_rest();
        assert_eq!(state.stage(), Some(Stage::StationCheck));
        next_set(&mut state);
        state.end_set().expect("third set ends");
        assert!(state.is_awaiting_save());
        assert_eq!(state.completed_sets(), 3);
        state.report_save(HistoryWrite::Saved);
        assert!(state.is_complete());
        assert_eq!(state.stage(), Some(Stage::Summary));
    }

    #[test]
    fn plus_fifteen_stacks_and_early_start_skips_the_rest() {
        let mut state = active_state();
        state.end_set().expect("set ends");
        assert_eq!(state.rest_remaining_seconds(), 60);
        state.extend_rest();
        state.extend_rest();
        assert_eq!(state.rest_remaining_seconds(), 90);
        assert!(!state.tick_rest(Duration::from_secs(10)));
        assert_eq!(state.rest_remaining_seconds(), 80);
        state.skip_rest();
        assert_eq!(state.stage(), Some(Stage::StationCheck));
        assert_eq!(state.rest_remaining_seconds(), 0);
    }

    #[test]
    fn a_paused_rest_does_not_advance() {
        let mut state = active_state();
        state.end_set().expect("set ends");
        state.pause();
        assert!(state.is_paused());
        assert!(!state.tick_rest(Duration::from_secs(120)));
        assert_eq!(state.rest_remaining_seconds(), 60);
        state.resume();
        assert!(!state.is_paused());
        assert!(!state.tick_rest(Duration::from_secs(59)));
        assert!(state.tick_rest(Duration::from_secs(1)));
    }

    #[test]
    fn pausing_freezes_counting_and_resume_discards_the_partial_cycle() {
        let mut state = active_state();
        let pose = standing();
        state.advance(Duration::ZERO, Some(&pose), false);
        state.pause();
        assert!(state.is_paused());
        assert!(
            state
                .advance(Duration::from_secs(5), Some(&pose), false)
                .is_empty()
        );
        state.resume();
        assert!(!state.is_paused());
        // The analyzer starts a fresh baseline from the next frame.
        state.advance(Duration::from_secs(6), Some(&pose), false);
        assert_eq!(state.reps(), 0);
    }

    #[test]
    fn stopping_prevents_every_further_frame() {
        let mut state = active_state();
        let pose = standing();
        state.advance(Duration::ZERO, Some(&pose), false);
        state.stop();
        assert!(state.is_ended());
        assert!(
            state
                .advance(Duration::from_secs(1), Some(&pose), false)
                .is_empty()
        );
        assert!(state.end_set().is_none());
        assert_eq!(state.rest_remaining_seconds(), 0);
    }

    #[test]
    fn redoing_a_set_clears_counting_and_returns_to_the_station() {
        let mut state = active_state();
        let pose = standing();
        state.advance(Duration::ZERO, Some(&pose), false);
        state.pause();
        assert!(state.redo_set());
        assert_eq!(state.stage(), Some(Stage::StationCheck));
        assert_eq!(state.completed_sets(), 0);
        assert_eq!(state.reps(), 0);
        assert!(!state.is_paused());
        assert_eq!(state.current_set(), 1);

        next_set(&mut state);
        assert!(state.stage_is_active());
        state.end_set().expect("the redone set ends");
        assert_eq!(state.completed_sets(), 1);
    }

    #[test]
    fn a_completed_set_cannot_be_redone_from_rest() {
        let mut state = active_state();
        state.end_set().expect("set ends");
        assert!(!state.redo_set());
        assert_eq!(state.stage(), Some(Stage::Rest));
        assert_eq!(state.completed_sets(), 1);
    }

    #[test]
    fn full_body_loss_produces_one_critical_cue_after_the_grace_period() {
        let mut state = active_state();
        assert!(state.advance(Duration::ZERO, None, false).is_empty());
        assert!(state.take_pending_cue().is_none());
        state.advance(Duration::from_millis(400), None, false);
        assert!(state.take_pending_cue().is_none());
        let created = state.advance(Duration::from_millis(600), None, false);
        assert!(!created.is_empty() || state.last_timestamp.is_some());
        let cue = state
            .take_pending_cue()
            .expect("full-body loss must create a cue");
        assert_eq!(cue.issue, LiveIssue::FullBodyLost);
        assert_eq!(cue.priority, CuePriority::Emergency);

        // Consecutive frames must not stack a second cue.
        state.advance(Duration::from_millis(700), None, false);
        assert!(state.take_pending_cue().is_none());
    }

    #[test]
    fn muting_keeps_the_visual_cue_but_not_the_pending_speech() {
        let mut state = active_state();
        state.advance(Duration::ZERO, None, true);
        state.advance(Duration::from_millis(600), None, true);
        assert!(state.live_cue().is_some(), "the visual cue still shows");
        assert!(
            state.take_pending_cue().is_none(),
            "muted cues must not reach the voice path"
        );
    }

    #[test]
    fn attempt_flags_map_to_the_documented_issue_priority() {
        let timestamp = Duration::from_secs(10);
        let mut state = active_state();
        state.observe_attempt(
            timestamp,
            &AttemptRecord {
                index: 1,
                counted: true,
                // Spec order: depth insufficient, knee inward, fast descent.
                issues: [true, true, true],
                completed_at: timestamp,
            },
            false,
        );
        let cue = state.take_pending_cue().expect("one cue");
        assert_eq!(cue.issue, LiveIssue::DescentTooFast);
    }

    #[test]
    fn curl_cues_keep_the_global_priority_and_speak_curl_copy() {
        let timestamp = Duration::from_secs(10);
        let mut state = WorkoutState::default();
        state.begin_quick_start_with(QuickStart::new(ExerciseId::BicepsCurl, 1, 10, 60), false);
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        state.observe_attempt(
            timestamp,
            &AttemptRecord {
                index: 1,
                counted: true,
                // Curl spec order: amplitude, upper-arm drift, tempo.
                issues: [true, true, true],
                completed_at: timestamp,
            },
            false,
        );
        let cue = state.take_pending_cue().expect("one curl cue");
        assert_eq!(cue.issue, LiveIssue::DescentTooFast);
        assert_eq!(cue.priority, CuePriority::Correction);
        assert!(cue.text.contains("弯举"));
        assert!(!cue.text.contains("下放"));
    }

    #[test]
    fn lateral_raise_cues_keep_the_global_priority_and_speak_raise_copy() {
        let timestamp = Duration::from_secs(10);
        let mut state = WorkoutState::default();
        state.begin_quick_start_with(QuickStart::new(ExerciseId::LateralRaise, 1, 12, 60), false);
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        state.observe_attempt(
            timestamp,
            &AttemptRecord {
                index: 1,
                counted: true,
                // Raise spec order: height, shrug, tempo.
                issues: [true, true, true],
                completed_at: timestamp,
            },
            false,
        );
        let cue = state.take_pending_cue().expect("one raise cue");
        assert_eq!(cue.issue, LiveIssue::DescentTooFast);
        assert_eq!(cue.priority, CuePriority::Correction);
        assert!(cue.text.contains("抬臂"));
        assert!(!cue.text.contains("下蹲"));
    }

    #[test]
    fn lateral_raise_shrug_maps_to_the_alignment_class() {
        let timestamp = Duration::from_secs(10);
        let mut state = WorkoutState::default();
        state.begin_quick_start_with(QuickStart::new(ExerciseId::LateralRaise, 1, 12, 60), false);
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        state.observe_attempt(
            timestamp,
            &AttemptRecord {
                index: 1,
                counted: true,
                issues: [false, true, false],
                completed_at: timestamp,
            },
            false,
        );
        let cue = state.take_pending_cue().expect("one shrug cue");
        assert_eq!(cue.issue, LiveIssue::KneeInward);
        assert_eq!(cue.priority, CuePriority::Correction);
        assert!(cue.text.contains("肩膀"));
        assert!(cue.text.contains("耳朵"));
    }

    #[test]
    fn pause_clears_the_visible_cue() {
        let mut state = active_state();
        state.advance(Duration::ZERO, None, false);
        state.advance(Duration::from_millis(600), None, false);
        assert!(state.live_cue().is_some());
        state.pause();
        assert!(state.live_cue().is_none());
    }

    #[test]
    fn space_and_escape_map_to_the_shared_interrupt_entry() {
        let mut keys = ButtonInput::<KeyCode>::default();
        assert_eq!(shortcut_interrupt(&keys), None);
        keys.press(KeyCode::Space);
        assert_eq!(shortcut_interrupt(&keys), Some(Interrupt::Pause));
        keys.clear();
        keys.press(KeyCode::Escape);
        assert_eq!(shortcut_interrupt(&keys), Some(Interrupt::End));
        // Escape wins when both arrive in the same frame.
        keys.press(KeyCode::Space);
        assert_eq!(shortcut_interrupt(&keys), Some(Interrupt::End));
    }

    #[test]
    fn a_new_session_resets_completed_sets_and_the_target() {
        let mut state = active_state();
        state.end_set().expect("set ends");
        assert!(state.is_resting());
        state.reset_session();
        assert!(state.stage().is_none());
        state.begin_session(8, 90);
        state.finish_demonstration();
        assert_eq!(state.stage(), Some(Stage::StationCheck));
        assert_eq!(state.completed_sets(), 0);
        assert_eq!(state.target_reps(), 8);
        assert_eq!(state.total_sets(), 3);
        assert_eq!(state.rest_seconds(), 90);
    }

    #[test]
    fn the_render_session_serial_never_aliases_a_new_session() {
        // #27 uses this serial to keep the companion's one-time performance
        // notice scoped to one session; the flow itself never reads it.
        let mut state = WorkoutState::default();
        assert_eq!(state.session_serial(), 0);
        state.begin_session(10, 60);
        let first = state.session_serial();
        assert_ne!(first, 0);
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        assert_eq!(
            state.session_serial(),
            first,
            "sets of one session share the serial"
        );
        state.reset_session();
        state.begin_session(10, 60);
        assert_ne!(state.session_serial(), first);
        assert_eq!(state.exercise_id(), ExerciseId::GobletSquat);
    }

    #[test]
    fn the_countdown_setting_switches_between_automatic_and_manual_start() {
        let quick = QuickStart::new(ExerciseId::GobletSquat, 3, 10, 60);

        let mut automatic = WorkoutState::default();
        automatic.begin_quick_start_with(quick, true);
        automatic.finish_demonstration();
        automatic.mark_station_ready();
        assert_eq!(automatic.stage(), Some(Stage::Countdown));
        assert_eq!(automatic.countdown_seconds(), 3);
        let voice = automatic
            .take_pending_voice()
            .expect("the countdown must speak through the arbiter");
        assert_eq!(voice.priority, SpeechPriority::StationGuidance);
        assert!(voice.text.contains('三'));
        assert!(!automatic.tick_countdown(Duration::from_secs(2)));
        assert!(automatic.tick_countdown(Duration::from_secs(1)));
        assert_eq!(automatic.stage(), Some(Stage::Training));

        let mut manual = WorkoutState::default();
        manual.begin_quick_start_with(quick, false);
        manual.finish_demonstration();
        manual.mark_station_ready();
        assert_eq!(
            manual.stage(),
            Some(Stage::Training),
            "manual mode never inserts a countdown"
        );
        assert!(manual.take_pending_voice().is_none());
        assert!(!manual.tick_countdown(Duration::from_secs(1)));
    }

    #[test]
    fn cancelling_the_countdown_returns_to_the_station_without_resuming() {
        let mut state = WorkoutState::default();
        state.begin_quick_start_with(QuickStart::new(ExerciseId::GobletSquat, 3, 10, 60), true);
        state.finish_demonstration();
        state.mark_station_ready();
        state.tick_countdown(Duration::from_secs(1));
        assert_eq!(state.countdown_seconds(), 2);
        assert!(state.take_pending_voice().is_some());

        assert!(state.cancel_countdown());
        assert_eq!(state.stage(), Some(Stage::StationCheck));
        assert_eq!(state.countdown_remaining(), Duration::ZERO);
        assert!(!state.cancel_countdown(), "nothing is left to cancel");

        // A fresh lock starts the whole three seconds again, not the remaining
        // two, and the cancelled voice prompt is not replayed.
        state.mark_station_ready();
        assert_eq!(state.countdown_seconds(), 3);
        assert!(
            state
                .take_pending_voice()
                .is_some_and(|voice| voice.text.contains('三'))
        );
    }

    #[test]
    fn quick_start_parameters_reach_the_flow() {
        let mut state = WorkoutState::default();
        state.begin_quick_start_with(QuickStart::new(ExerciseId::GobletSquat, 4, 11, 75), false);
        assert_eq!(state.stage(), Some(Stage::Demonstration));
        state.finish_demonstration();
        assert_eq!(state.total_sets(), 4);
        assert_eq!(state.target_reps(), 11);
        assert_eq!(state.rest_seconds(), 75);

        state.mark_station_ready();
        state.start_set();
        assert_eq!(state.stage(), Some(Stage::Training));
        assert_eq!(state.exercise_id, ExerciseId::GobletSquat);
    }

    #[test]
    fn a_detail_launch_replaces_the_home_defaults_exactly_once() {
        let mut launch = WorkoutLaunch::default();
        launch.request(QuickStart::new(ExerciseId::GobletSquat, 5, 12, 85));
        let home_default = QuickStart::new(ExerciseId::GobletSquat, 3, 10, 60);

        let (chosen, mode) = launch.take_or(home_default);
        assert_eq!(mode, RecordMode::Assessed);
        let mut state = WorkoutState::default();
        state.begin_quick_start_with(chosen, false);
        assert_eq!(state.total_sets(), 5);
        assert_eq!(state.target_reps(), 12);
        assert_eq!(state.rest_seconds(), 85);
        assert_eq!(state.exercise_id, ExerciseId::GobletSquat);

        // The launch is consumed: a later plain entry uses the home defaults
        // instead of silently reusing stale detail values.
        assert!(launch.quick.is_none());
        assert_eq!(
            launch.take_or(home_default),
            (home_default, RecordMode::Assessed)
        );
    }

    #[test]
    fn a_demo_only_launch_reaches_the_flow_and_skips_the_station() {
        let mut launch = WorkoutLaunch::default();
        launch.request_demo_only(QuickStart::new(ExerciseId::BicepsCurl, 2, 12, 60));
        assert_eq!(launch.pending_mode(), Some(RecordMode::DemoOnly));
        let (quick, mode) = launch.take_or(QuickStart::new(ExerciseId::GobletSquat, 3, 10, 60));
        assert_eq!(mode, RecordMode::DemoOnly);
        assert_eq!(launch.pending_mode(), None);
        let mut state = WorkoutState::default();
        state.begin_quick_start_in_mode(quick, true, mode);
        assert!(state.is_demo_only());
        state.finish_demonstration();
        assert_eq!(state.stage(), Some(Stage::Training));
        assert_eq!(state.exercise_id, ExerciseId::BicepsCurl);
        assert_eq!(state.total_sets(), 2);
        assert!(state.advance(Duration::ZERO, None, false).is_empty());
    }

    #[test]
    fn a_demo_only_practice_writes_only_after_a_finished_set() {
        let mut state = WorkoutState::default();
        state.begin_quick_start_in_mode(
            QuickStart::new(ExerciseId::GobletSquat, 2, 10, 60),
            true,
            RecordMode::DemoOnly,
        );
        state.finish_demonstration();
        // Zero completed sets: no record, even after ending the session.
        state.stop();
        assert!(state.training_record(1, 1, 2).is_none());

        let mut state = WorkoutState::default();
        state.begin_quick_start_in_mode(
            QuickStart::new(ExerciseId::GobletSquat, 2, 10, 60),
            true,
            RecordMode::DemoOnly,
        );
        state.finish_demonstration();
        for _ in 0..10 {
            assert!(state.manual_rep());
        }
        state.finish_manual_set().expect("manual set ends");
        assert_eq!(state.completed_sets(), 1);
        // The practice has two configured sets, so the record is written when
        // the user ends after the first one (or after the last set).
        state.stop();
        let record = state
            .training_record(7, 1_000, 1_120)
            .expect("one completed set is written");
        assert_eq!(record.mode(), RecordMode::DemoOnly);
        assert_eq!(record.completed_sets(), 1);
        assert_eq!(record.duration_seconds(), 120);
        assert_eq!(record.sets()[0].reps, 10);
        assert_eq!(record.sets()[0].values, [0.0; 3]);
        assert_eq!(record.sets()[0].average_phase_seconds, [0.0; 2]);
    }

    #[test]
    fn switching_mid_session_keeps_completed_sets_and_continues_manually() {
        let mut state = active_state();
        state.end_set().expect("first assessed set ends");
        assert_eq!(state.completed_sets(), 1);
        assert!(state.is_resting());
        assert!(state.switch_to_demo_only());
        assert!(state.is_demo_only());
        assert_eq!(state.completed_sets(), 1, "finished sets are kept");
        state.skip_rest();
        assert_eq!(state.stage(), Some(Stage::Training));
        assert_eq!(state.current_set(), 2);
        for _ in 0..6 {
            assert!(state.manual_rep());
        }
        state.finish_manual_set().expect("manual second set ends");
        assert_eq!(state.completed_sets(), 2);
        state.stop();
        let record = state.training_record(9, 1, 2).expect("two sets");
        assert_eq!(record.mode(), RecordMode::DemoOnly);
        assert_eq!(record.completed_sets(), 2);
        assert!(record.sets().iter().all(|set| set.values == [0.0; 3]));
    }

    #[test]
    fn the_skip_strategy_leaves_the_demonstration_for_the_station_check() {
        // `prepare_demonstration` starts the flow and then calls
        // `skip_demonstration`; the result must be the station check, and
        // nothing about the stored strategy changes here.
        let mut state = WorkoutState::default();
        state.begin_quick_start_with(QuickStart::new(ExerciseId::GobletSquat, 3, 10, 60), false);
        assert_eq!(state.stage(), Some(Stage::Demonstration));
        state.skip_demonstration();
        assert_eq!(state.stage(), Some(Stage::StationCheck));
        assert_eq!(state.completed_sets(), 0);
    }

    #[test]
    fn reopening_the_demonstration_requests_one_full_review() {
        let mut state = WorkoutState::default();
        state.begin_quick_start_with(QuickStart::new(ExerciseId::GobletSquat, 3, 10, 60), false);
        state.finish_demonstration();
        assert_eq!(state.stage(), Some(Stage::StationCheck));
        state.review_demonstration();
        assert_eq!(state.stage(), Some(Stage::Demonstration));
        assert!(
            state.take_demo_review(),
            "the re-opened demonstration must play the full programme"
        );
        assert!(
            !state.take_demo_review(),
            "the request is consumed by exactly one demonstration visit"
        );
    }

    #[test]
    fn a_first_set_abort_produces_no_training_record() {
        let state = active_state();
        assert!(state.training_record(1, 900, 1_000).is_none());
    }

    #[test]
    fn ending_after_one_set_produces_a_one_of_three_record() {
        let mut state = active_state();
        state.end_set().expect("set ends");
        state.stop();
        assert!(state.is_awaiting_save());
        let record = state
            .training_record(4, 900, 1_000)
            .expect("one completed set must be recorded");
        assert_eq!(record.session_group(), 4);
        assert_eq!(record.started_at_unix_seconds(), 900);
        assert_eq!(record.sets_label(), "1/3 组");
        assert_eq!(record.completed_sets(), 1);
        assert_eq!(record.total_sets(), 3);
        assert_eq!(record.sets().len(), 1);
        assert_eq!(record.finished_at_unix_seconds(), 1_000);
        state.report_save(HistoryWrite::Saved);
        assert!(state.is_complete());
    }

    #[test]
    fn a_full_three_set_session_records_three_of_three() {
        let mut state = active_state();
        for _ in 0..3 {
            state.end_set().expect("set ends");
            if state.is_resting() {
                state.skip_rest();
                next_set(&mut state);
            }
        }
        assert!(state.is_awaiting_save());
        let record = state.training_record(2, 1_900, 2_000).expect("record");
        assert_eq!(record.sets_label(), "3/3 组");
        assert_eq!(record.sets().len(), 3);
        assert_eq!(record.total_reps(), 0);
        assert_eq!(
            record.trend(ExerciseId::GobletSquat.spec()).trends[0],
            raiden_history::Trend::Stable
        );
    }

    #[test]
    fn the_flow_feel_and_note_edits_update_the_record_that_was_just_written() {
        let directory = tempdir().unwrap();
        let store = SessionStoreResource(SessionStore::new(directory.path().join("session.json")));
        let mut history = TrainingHistory::new();
        let mut state = active_state();
        state.end_set().expect("one set finishes");
        state.stop();
        let record = state.training_record(7, 1_000, 1_100).expect("record");
        assert_eq!(
            save_record(&mut history, &store, record.clone()),
            HistoryWrite::Saved
        );
        state.report_save(HistoryWrite::Saved);
        assert!(state.is_complete());

        state.select_feel(raiden_history::Feel::Hard);
        state.edit_note("  今天 6 kg  ");
        let mut edited = record;
        edited.set_feel(state.feel());
        edited.set_note(state.note().map(str::to_string));
        assert_eq!(
            update_record(&mut history, &store, &edited),
            HistoryWrite::Saved
        );

        let restarted = load_history(&store.0);
        let stored = restarted.latest().expect("the record survives restart");
        assert_eq!(stored.feel(), Some(raiden_history::Feel::Hard));
        assert_eq!(stored.note(), Some("今天 6 kg"));
        assert_eq!(restarted.len(), 1, "the edit never appends a record");
    }

    #[test]
    fn a_failed_write_still_shows_the_summary_with_a_failure_status() {
        let directory = tempdir().unwrap();
        // A file where the store's parent directory should be makes the write
        // fail deterministically on every platform.
        let blocker = directory.path().join("blocker");
        std::fs::write(&blocker, b"x").unwrap();
        let store = SessionStoreResource(SessionStore::new(blocker.join("session.json")));
        let mut history = TrainingHistory::new();
        let mut state = active_state();
        state.end_set().expect("one set finishes");
        state.stop();
        let record = state.training_record(1, 10, 20).expect("record");

        let write = save_record(&mut history, &store, record);
        assert!(write.is_failure(), "the write must fail for this test");
        state.report_save(write);
        assert!(
            state.is_complete(),
            "a failed write still reaches the summary page"
        );
        assert_eq!(state.save_status(), Some(raiden_flow::SaveStatus::Failed));
        assert!(
            state.training_record(1, 10, 20).is_some(),
            "the in-memory record stays available for this run"
        );
    }

    #[test]
    fn metadata_only_registry_entries_do_not_break_the_goblet_flow() {
        // Acceptance #22-5 at the app seam: the registry already carries
        // metadata-only exercises, and an extended registry changes nothing
        // about creating or running the goblet analyzer.
        {
            let id = ExerciseId::LateralRaise;
            assert!(id.spec().has_analyzer, "#41 delivers the raise analyzer");
            assert!(
                create_analyzer(id, 12).is_some(),
                "{} must be routable after #41",
                id.as_str()
            );
        }
        assert!(create_analyzer(ExerciseId::BicepsCurl, 10).is_some());
        assert!(create_analyzer(ExerciseId::StandingPress, 10).is_some());
        assert!(
            create_analyzer(ExerciseId::ReverseLunge, 10).is_some(),
            "#43 delivers the reverse-lunge analyzer"
        );
        let mut extended: Vec<raiden_exercise::ExerciseSpec> =
            raiden_exercise::all_specs().to_vec();
        extended.push(extended[0]);
        assert_eq!(
            raiden_exercise::find_spec(&extended, ExerciseId::GobletSquat)
                .expect("goblet survives an extended registry")
                .name_zh,
            "哑铃高脚杯深蹲"
        );

        let mut state = WorkoutState::default();
        state.begin_session(10, 60);
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        let pose = standing();
        state.advance(Duration::ZERO, Some(&pose), false);
        assert_eq!(state.reps(), 0);
        let summary = state.end_set().expect("goblet set through the trait");
        assert_eq!(summary.exercise_id, ExerciseId::GobletSquat);
        assert_eq!(summary.metrics.len(), 3);
        assert_eq!(summary.advice.len(), 3);
    }

    #[test]
    fn milestone_reps_are_voiced_with_the_rep_count_priority() {
        let mut state = active_state();
        let mut spoken = Vec::new();
        for _ in 0..10 {
            state.send(FlowEvent::RepCompleted);
            if let Some(voice) = state.take_pending_voice() {
                assert_eq!(voice.priority, SpeechPriority::RepCount);
                spoken.push(voice.text);
            }
        }
        assert_eq!(
            spoken,
            vec!["三次", "五次", "八次", "九次", "十次"],
            "only 3/5/8 and the last two reps may be spoken"
        );
        assert!(
            state.take_pending_voice().is_none(),
            "the voice queue never accumulates a backlog"
        );
    }

    #[test]
    fn pausing_or_stopping_clears_a_pending_rep_count() {
        let mut state = active_state();
        for _ in 0..3 {
            state.send(FlowEvent::RepCompleted);
        }
        assert_eq!(
            state.take_pending_voice().map(|voice| voice.text),
            Some("三次".to_string())
        );

        state.send(FlowEvent::RepCompleted);
        assert!(
            state.take_pending_voice().is_none(),
            "rep four is not a milestone"
        );
        state.pause();
        assert!(
            state.take_pending_voice().is_none(),
            "pause goes through the immediate-stop path"
        );

        state.resume();
        for _ in 0..2 {
            state.send(FlowEvent::RepCompleted);
        }
        assert!(state.take_pending_voice().is_some());
        state.stop();
        assert!(
            state.take_pending_voice().is_none(),
            "emergency stop never leaves a queued sentence"
        );
    }

    #[test]
    fn rest_tail_reminders_are_voiced_once_each_through_the_same_arbiter() {
        let mut state = active_state();
        state.end_set().expect("first set ends");
        assert!(state.is_resting());
        assert!(state.take_pending_voice().is_none());

        state.tick_rest(Duration::from_secs(50));
        let ten = state.take_pending_voice().expect("ten-second reminder");
        assert_eq!(ten.text, REST_TEN_SECONDS_TEXT);
        assert_eq!(ten.priority, SpeechPriority::RestReminder);

        state.tick_rest(Duration::from_secs(1));
        assert!(state.take_pending_voice().is_none(), "no repeat");

        state.tick_rest(Duration::from_secs(4));
        let five = state.take_pending_voice().expect("five-second reminder");
        assert_eq!(five.text, REST_FIVE_SECONDS_TEXT);
        assert_eq!(five.priority, SpeechPriority::RestReminder);

        state.tick_rest(Duration::from_secs(4));
        assert!(state.take_pending_voice().is_none(), "no repeat");
    }

    #[test]
    fn the_rest_target_change_is_session_only_and_survives_a_store_roundtrip() {
        use crate::session::AppSession;
        use raiden_domain::WorkoutPreferences;
        use raiden_store::SessionSnapshot;

        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        let store = SessionStore::new(&path);
        let mut snapshot = SessionSnapshot::new(true, WorkoutPreferences::default());
        snapshot.training.target_reps = 10;
        store.save(&snapshot).unwrap();

        let session = AppSession::from_snapshot(store.load().session);
        assert_eq!(session.quick_start().target_reps(), 10);

        let mut state = WorkoutState::default();
        state.begin_quick_start_with(session.quick_start(), false);
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        let first = state.end_set().expect("first set ends");
        assert_eq!(first.target_reps, 10);

        assert!(state.adjust_next_target(2));
        assert_eq!(state.target_reps(), 12, "the next set uses the new target");
        assert_eq!(
            session.quick_start().target_reps(),
            10,
            "the stored defaults are never rewritten by the rest page"
        );
        assert_eq!(
            state.last_summary().expect("finished set").target_reps,
            10,
            "an already-finished set keeps its original target"
        );
        assert!(!state.adjust_next_target(1), "the safe range clamps at 12");

        state.skip_rest();
        state.mark_station_ready();
        state.start_set();
        let second = state.end_set().expect("second set ends");
        assert_eq!(second.target_reps, 12);
        assert_eq!(
            state.target_reps(),
            10,
            "the override covered only the set that just finished"
        );

        state.skip_rest();
        state.mark_station_ready();
        state.start_set();
        let third = state.end_set().expect("third set ends");
        assert_eq!(third.target_reps, 10);
        let record = state.training_record(1, 0, 0).expect("record");
        assert_eq!(
            record
                .sets()
                .iter()
                .map(|set| set.target_reps)
                .collect::<Vec<_>>(),
            vec![10, 12, 10]
        );

        let reloaded = SessionStore::new(&path).load().session;
        assert_eq!(
            reloaded.training.target_reps, 10,
            "session.json still carries the default target after the session"
        );
        assert_eq!(reloaded.training.sets, session.quick_start().sets());
    }

    #[test]
    fn a_custom_exercise_quick_start_is_forced_into_demo_only_and_completes_a_record() {
        let custom_id = ExerciseId::custom("demo_move").expect("custom id");
        let mut state = WorkoutState::default();
        // Even an assessed request is forced to no-recognition companion mode.
        state.begin_quick_start_in_mode(
            QuickStart::new(custom_id, 2, 15, 60),
            true,
            RecordMode::Assessed,
        );
        state.set_exercise_names([(custom_id, "我的示范动作".to_string())]);
        assert!(state.is_demo_only());
        assert_eq!(state.exercise_name(custom_id), "我的示范动作");
        state.finish_demonstration();
        assert_eq!(state.stage(), Some(Stage::Training));
        for _ in 0..12 {
            assert!(state.manual_rep());
        }
        assert_eq!(state.reps(), 12);
        state.finish_manual_set().expect("manual set ends");
        assert_eq!(state.completed_sets(), 1);
        state.stop();
        let record = state
            .training_record(11, 1_000, 1_240)
            .expect("custom practice record");
        assert_eq!(record.exercise_id(), custom_id);
        assert_eq!(record.mode(), RecordMode::DemoOnly);
        assert_eq!(record.completed_sets(), 1);
        assert_eq!(record.sets()[0].reps, 12);
        assert_eq!(record.sets()[0].target_reps, 15);
    }

    #[test]
    fn a_plan_day_runs_builtin_and_custom_slots_in_their_own_modes() {
        let custom_id = ExerciseId::custom("demo_move").expect("custom id");
        let day = raiden_plan::PlanDay::with_inter_exercise_rest(
            vec![
                raiden_plan::PlanExercise::new(ExerciseId::GobletSquat, 1, 10, 60),
                raiden_plan::PlanExercise::new(custom_id, 1, 15, 60),
            ],
            60,
        );
        let launch = PlanLaunch::new("mixed", "混合计划", 0, day);
        let mut state = WorkoutState::default();
        let mut history = TrainingHistory::new();
        state.begin_plan_day(&launch, false);
        state.set_exercise_names([
            (ExerciseId::GobletSquat, "哑铃高脚杯深蹲".to_string()),
            (custom_id, "我的示范动作".to_string()),
        ]);
        assert_eq!(state.exercise_id(), ExerciseId::GobletSquat);
        assert!(!state.is_demo_only(), "the built-in slot stays assessed");
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        assert!(state.analyzer.is_some());
        state.end_set().expect("builtin set finished");
        if state.is_resting() {
            state.skip_rest();
        }
        assert!(state.is_awaiting_save());
        let group = state.take_session_group(|| history.next_session_group());
        let record = state
            .training_record(group, 1_000, 1_100)
            .expect("builtin record");
        assert_eq!(record.mode(), RecordMode::Assessed);
        history.push(record);
        state.report_save(HistoryWrite::Saved);
        assert_eq!(state.stage(), Some(Stage::InterExerciseRest));
        state.skip_rest();
        assert_eq!(state.stage(), Some(Stage::Demonstration));
        assert_eq!(state.exercise_id(), custom_id);
        assert!(
            state.is_demo_only(),
            "custom plan slot switches to companion mode"
        );
        assert_eq!(state.exercise_name(custom_id), "我的示范动作");
        state.finish_demonstration();
        assert_eq!(state.stage(), Some(Stage::Training));
        for _ in 0..15 {
            assert!(state.manual_rep());
        }
        state.finish_manual_set().expect("custom manual set ends");
        if state.is_resting() {
            state.skip_rest();
        }
        if !state.is_awaiting_save() {
            state.stop();
        }
        assert!(state.is_awaiting_save());
        let group = state.take_session_group(|| history.next_session_group());
        let record = state
            .training_record(group, 1_100, 1_300)
            .expect("custom record");
        assert_eq!(record.exercise_id(), custom_id);
        assert_eq!(record.mode(), RecordMode::DemoOnly);
        assert_eq!(record.sets()[0].reps, 15);
    }

    #[test]
    fn a_plan_day_uses_the_generic_analyzer_for_a_custom_slot_with_a_usable_template() {
        let custom_id = ExerciseId::custom("demo_move").expect("custom id");
        let day = raiden_plan::PlanDay::with_inter_exercise_rest(
            vec![raiden_plan::PlanExercise::new(custom_id, 1, 2, 60)],
            60,
        );
        let launch = PlanLaunch::new("custom_only", "自定义计划", 0, day);
        let mut state = WorkoutState::default();
        state.register_custom_template(custom_id, custom_template(2.0));
        state.begin_plan_day(&launch, false);
        assert!(!state.is_demo_only());
        assert_eq!(state.exercise_id(), custom_id);
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        assert!(state.analyzer.is_some());
        feed_custom_reps(&mut state, 2, 2.0, 1.0);
        assert_eq!(state.reps(), 2);
        assert!(state.is_awaiting_save());
        let record = state.training_record(3, 1_000, 1_100).expect("plan record");
        assert_eq!(record.exercise_id(), custom_id);
        assert_eq!(record.mode(), RecordMode::Assessed);
        assert_eq!(record.sets()[0].reps, 2);
    }

    #[test]
    fn a_custom_exercise_with_a_low_discrimination_template_falls_back_to_companion_mode() {
        let custom_id = ExerciseId::custom("demo_move").expect("custom id");
        let mut weak = custom_template(2.0);
        weak.drivers[0].amplitude_rad = 0.10;
        let mut state = WorkoutState::default();
        state.register_custom_template(custom_id, weak);
        state.begin_quick_start_in_mode(
            QuickStart::new(custom_id, 1, 10, 60),
            false,
            RecordMode::Assessed,
        );
        assert!(state.is_demo_only());
        assert!(state.custom_template(custom_id).is_none());
        state.finish_demonstration();
        assert_eq!(state.stage(), Some(Stage::Training));
        assert!(state.analyzer.is_none());
    }

    #[test]
    fn a_custom_exercise_with_a_usable_template_counts_five_reps_assessed_and_records_them() {
        let (mut state, custom_id) = custom_active_state(2.0, 5);
        assert!(!state.is_demo_only());
        assert!(state.analyzer.is_some());
        let (cues, voices) = feed_custom_reps(&mut state, 5, 2.0, 1.0);
        assert_eq!(state.reps(), 5, "five complete cycles must count 5/5");
        assert!(state.is_awaiting_save());
        let record = state
            .training_record(1, 1_000, 1_100)
            .expect("custom assessed record");
        assert_eq!(record.exercise_id(), custom_id);
        assert_eq!(record.mode(), RecordMode::Assessed);
        assert_eq!(record.completed_sets(), 1);
        let set = &record.sets()[0];
        assert_eq!(set.reps, 5);
        assert_eq!(set.target_reps, 5);
        assert!(set.values[0] > 0.90, "{:?}", set.values);
        assert!(set.values[1] >= 0.0 && set.values[1] <= 1.0);
        assert!(set.average_phase_seconds[0] > 0.0);
        assert!(set.average_phase_seconds[1] > 0.0);
        assert!(cues.is_empty(), "a clean full set needs no live cue");
        assert!(
            voices.iter().any(|voice| {
                voice.priority == SpeechPriority::RepCount && voice.text == rep_count_text(3)
            }),
            "a counted custom rep still feeds the shared rep-count voice"
        );
    }

    #[test]
    fn a_usable_custom_exercise_can_switch_to_companion_mode_mid_practice() {
        let (mut state, _) = custom_active_state(2.0, 10);
        assert!(!state.is_demo_only());
        assert!(state.switch_to_demo_only());
        assert!(state.is_demo_only());
        assert!(state.analyzer.is_none());
        state.finish_demonstration();
    }

    #[test]
    fn fast_custom_reps_count_and_trigger_the_gentle_tempo_cue_through_the_arbiter() {
        let (mut state, _) = custom_active_state(2.0, 10);
        let (cues, _) = feed_custom_reps(&mut state, 3, 0.9, 1.0);
        assert_eq!(state.reps(), 3, "fast reps still count");
        let cue = cues
            .iter()
            .find(|cue| cue.text.contains("节奏偏快，试着放慢控制"))
            .expect("fast reps must produce a tempo cue");
        assert_eq!(cue.issue, LiveIssue::DescentTooFast);
        assert_eq!(cue.priority, CuePriority::Correction);
        let visible = state.live_cue().expect("the cue is on screen");
        assert_eq!(visible.text, cue.text);
    }

    #[test]
    fn shallow_custom_reps_do_not_count_and_trigger_the_gentle_amplitude_cue() {
        let (mut state, custom_id) = custom_active_state(2.0, 10);
        let (cues, _) = feed_custom_reps(&mut state, 3, 2.0, 0.45);
        assert_eq!(state.reps(), 0, "half-range cycles must not count");
        let cue = cues
            .iter()
            .find(|cue| cue.text.contains("动作幅度略小"))
            .expect("shallow cycles must produce an amplitude cue");
        assert_eq!(cue.issue, LiveIssue::ShallowDepth);
        let summary = state.end_set().expect("manual end still summarizes");
        assert_eq!(summary.exercise_id, custom_id);
        assert_eq!(summary.reps, 0);
        assert_eq!(summary.attempts, 3);
    }

    #[test]
    fn losing_the_custom_body_uses_the_gentle_full_body_copy() {
        let (mut state, _) = custom_active_state(2.0, 10);
        state.advance(Duration::ZERO, None, false);
        state.advance(Duration::from_millis(400), None, false);
        assert!(state.take_pending_cue().is_none());
        state.advance(Duration::from_millis(600), None, false);
        let cue = state.take_pending_cue().expect("full-body loss cue");
        assert_eq!(cue.issue, LiveIssue::FullBodyLost);
        assert!(cue.text.contains("全身请保持在画面内"));
    }

    #[test]
    fn custom_camera_replay_through_video_file_source_counts_syncs_and_writes_history() {
        use raiden_pose::camera::{CameraError, CameraSource, VideoFileCameraSource};

        let directory = tempdir().unwrap();
        let frame_path = directory.path().join("frame.png");
        image::RgbImage::from_pixel(1, 1, image::Rgb([24, 48, 72]))
            .save(&frame_path)
            .expect("tiny replay frame");
        let frame_ms = 33_u64;
        let frames_per_cycle = ((2.0_f32 / 0.033_f32).round() as usize).max(4);
        let cycle_count = 5_usize;
        let total_frames = 2 + cycle_count * frames_per_cycle + 4;
        let mut manifest_frames = Vec::with_capacity(total_frames);
        for index in 0..total_frames {
            manifest_frames.push(format!(
                "{{\"path\":\"frame.png\",\"timestamp_ms\":{}}}",
                index as u64 * frame_ms
            ));
        }
        let manifest_path = directory.path().join("frames.json");
        std::fs::write(
            &manifest_path,
            format!("{{\"frames\":[{}]}}", manifest_frames.join(",")),
        )
        .unwrap();

        let (mut state, custom_id) = custom_active_state(2.0, 5);
        let mut source = VideoFileCameraSource::open(&manifest_path).expect("open replay manifest");
        let mut voices = Vec::new();
        let mut frames_seen = 0_usize;
        while let Ok(frame) = source.next_frame() {
            assert_eq!(
                frame.timestamp,
                Duration::from_millis(frames_seen as u64 * frame_ms)
            );
            let angle = if frames_seen < 2 {
                CUSTOM_VALLEY
            } else {
                let local = frames_seen - 2;
                if local < cycle_count * frames_per_cycle {
                    let frame_in_cycle = (local % frames_per_cycle) + 1;
                    let phase = frame_in_cycle as f32 / frames_per_cycle as f32;
                    CUSTOM_VALLEY
                        + CUSTOM_AMPLITUDE * 0.5 * (1.0 - (std::f32::consts::TAU * phase).cos())
                } else {
                    CUSTOM_VALLEY
                }
            };
            let pose = custom_pose(angle);
            assert!(pose.get(KeypointKind::LeftElbow).confidence > 0.30);
            state.advance(frame.timestamp, Some(&pose), false);
            while let Some(voice) = state.take_pending_voice() {
                voices.push(voice);
            }
            frames_seen += 1;
        }
        assert_eq!(frames_seen, total_frames);
        assert_eq!(source.next_frame().unwrap_err(), CameraError::EndOfStream);
        assert_eq!(state.reps(), 5);
        assert!(state.is_awaiting_save());
        assert!(
            voices
                .iter()
                .any(|voice| voice.priority == SpeechPriority::RepCount)
        );

        let record = state
            .training_record(7, 1_000, 1_120)
            .expect("replayed custom record");
        assert_eq!(record.exercise_id(), custom_id);
        assert_eq!(record.mode(), RecordMode::Assessed);
        assert_eq!(record.sets()[0].reps, 5);
        let store_path = directory.path().join("session.json");
        let store = SessionStoreResource(SessionStore::new(&store_path));
        let mut history = TrainingHistory::new();
        let write = save_record(&mut history, &store, record);
        assert_eq!(write, HistoryWrite::Saved);
        let loaded = SessionStore::new(&store_path).load_history();
        assert_eq!(loaded.dropped, 0);
        assert_eq!(loaded.history.len(), 1);
        let saved = loaded.history.latest().expect("saved custom record");
        assert_eq!(saved.exercise_id(), custom_id);
        assert_eq!(saved.sets()[0].reps, 5);
    }

    #[test]
    fn new_spoken_copy_avoids_absolute_and_medical_wording() {
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方", "打分"];
        let mut texts = vec![
            REST_TEN_SECONDS_TEXT.to_string(),
            REST_FIVE_SECONDS_TEXT.to_string(),
        ];
        for reps in 1..=20 {
            texts.push(rep_count_text(reps));
        }
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains banned word {word}");
            }
        }
        assert_eq!(rep_count_text(3), "三次");
        assert_eq!(rep_count_text(10), "十次");
        assert_eq!(rep_count_text(12), "十二次");
        for text in [SKIP_EXERCISE_LABEL, "+15 秒"] {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains banned word {word}");
            }
        }
    }

    // ---- #45: multi-exercise training day end to end -------------------

    fn circuit_day() -> raiden_plan::PlanDay {
        raiden_plan::PlanDay::with_inter_exercise_rest(
            vec![
                raiden_plan::PlanExercise::new(ExerciseId::GobletSquat, 2, 10, 60),
                raiden_plan::PlanExercise::new(ExerciseId::StandingPress, 2, 10, 60),
                raiden_plan::PlanExercise::new(ExerciseId::BicepsCurl, 2, 10, 60),
            ],
            90,
        )
    }

    fn circuit_library() -> (PlanLibraryResource, PlanLaunch) {
        let launch = PlanLaunch::new("circuit", "基础全身哑铃循环计划", 0, circuit_day());
        let mut library = PlanLibrary::new();
        library
            .add_plan(
                Plan::new("circuit", "基础全身哑铃循环计划", vec![launch.day.clone()]).unwrap(),
            )
            .unwrap();
        library.activate_plan("circuit").unwrap();
        (PlanLibraryResource(library), launch)
    }

    /// Plays one exercise of the day through the app state: demonstration,
    /// every set, then the save gate and the inter-exercise transition.
    fn play_exercise(state: &mut WorkoutState, history: &mut TrainingHistory, sets: u8) {
        state.finish_demonstration();
        for _ in 0..sets {
            state.mark_station_ready();
            state.start_set();
            state.end_set().expect("a finished set");
            if state.is_resting() {
                state.skip_rest();
            }
        }
        assert!(
            state.is_awaiting_save(),
            "the exercise reaches its save gate"
        );
        let group = state.take_session_group(|| history.next_session_group());
        let record = state
            .training_record(group, 1_000, 1_100)
            .expect("record of the finished exercise");
        history.push(record);
        state.report_save(HistoryWrite::Saved);
    }

    fn apply_plan(
        state: &mut WorkoutState,
        plans: &mut PlanLibraryResource,
        launch: &PlanLaunch,
    ) -> raiden_plan::DayAttemptResult {
        if state.plan_baseline().is_none() {
            state.set_plan_baseline(day_baseline(&plans.0, launch));
        }
        let baseline = state.plan_baseline().unwrap_or_default().to_vec();
        let result =
            record_day_outcomes(&mut plans.0, launch, &baseline, &state.day_outcomes()).unwrap();
        state.set_plan_result(result.clone());
        result
    }

    #[test]
    fn a_three_exercise_day_writes_each_record_with_the_same_session_group() {
        let (mut plans, launch) = circuit_library();
        let mut state = WorkoutState::default();
        let mut history = TrainingHistory::new();
        let mut summary = SummaryState::default();
        state.begin_plan_day(&launch, false);
        assert_eq!(state.exercise_count(), 3);
        assert_eq!(
            state.inter_rest_total_seconds(),
            0,
            "no rest before the first exercise"
        );

        // Squat: two sets, then the 90-second inter-exercise rest.
        play_exercise(&mut state, &mut history, 2);
        let first = apply_plan(&mut state, &mut plans, &launch);
        assert!(!first.day_completed, "two exercises are still missing");
        assert_eq!(state.stage(), Some(Stage::InterExerciseRest));
        assert_eq!(state.inter_rest_total_seconds(), 90);
        assert_eq!(state.next_exercise(), Some(ExerciseId::StandingPress));
        assert_eq!(state.day_outcomes()[0].target_sets, 2);
        assert!(
            state.day_outcomes()[0].target_reached,
            "two finished sets reach the plan target"
        );

        state.skip_rest();
        assert_eq!(state.stage(), Some(Stage::Demonstration));
        assert_eq!(state.exercise_id(), ExerciseId::StandingPress);

        play_exercise(&mut state, &mut history, 2);
        apply_plan(&mut state, &mut plans, &launch);
        state.skip_rest();
        assert_eq!(state.exercise_id(), ExerciseId::BicepsCurl);

        play_exercise(&mut state, &mut history, 2);
        let result = apply_plan(&mut state, &mut plans, &launch);
        assert!(result.day_completed);
        assert!(result.newly_completed);
        assert_eq!(result.next_day_index, 1);
        assert_eq!(state.stage(), Some(Stage::Summary));
        assert!(state.is_complete());

        // Every record shares one group and carries the plan snapshot.
        assert_eq!(history.len(), 3);
        let groups: Vec<u64> = history
            .records()
            .map(raiden_history::TrainingRecord::session_group)
            .collect();
        assert!(groups.iter().all(|group| *group == groups[0]));
        assert_eq!(groups[0], 1, "the first group of a fresh history");
        for record in history.records() {
            assert!(record.plan().is_some());
            assert_eq!(record.completed_sets(), 2);
        }
        let exercises: Vec<ExerciseId> = history
            .records()
            .map(raiden_history::TrainingRecord::exercise_id)
            .collect();
        assert_eq!(
            exercises,
            vec![
                ExerciseId::GobletSquat,
                ExerciseId::StandingPress,
                ExerciseId::BicepsCurl
            ]
        );

        // The summary lists every action and reports 「今日计划已完成」.
        summary.records = history.records().cloned().collect();
        finish_summary(&state, &mut summary, &plans);
        assert_eq!(summary.rows.len(), 3);
        assert!(summary.rows.iter().all(|row| row.target_reached()));
        assert_eq!(summary.completed_sets(), 6);
        let plan = summary.plan.as_ref().expect("plan progress on the summary");
        assert!(plan.day_completed);
        assert!(plan.newly_completed);
        assert_eq!(plan.remaining_days(), 0);
    }

    #[test]
    fn skipping_the_press_and_training_squat_and_curl_still_completes_the_day() {
        let (mut plans, launch) = circuit_library();
        let mut state = WorkoutState::default();
        let mut history = TrainingHistory::new();
        state.begin_plan_day(&launch, false);

        play_exercise(&mut state, &mut history, 2);
        assert_eq!(state.stage(), Some(Stage::InterExerciseRest));

        // Skip the press straight from the transition page: 0 sets, no record.
        state.skip_exercise();
        assert_eq!(state.stage(), Some(Stage::Demonstration));
        assert_eq!(state.exercise_id(), ExerciseId::BicepsCurl);
        assert!(state.day_outcomes()[1].skipped);
        assert!(!state.day_outcomes()[1].recorded);

        play_exercise(&mut state, &mut history, 2);
        let result = apply_plan(&mut state, &mut plans, &launch);
        assert!(
            result.day_completed,
            "a skipped exercise does not block the day"
        );
        assert_eq!(result.recordable.len(), 2, "0 组跳过不写历史");
        assert_eq!(history.len(), 2);
        assert_eq!(state.stage(), Some(Stage::Summary));

        let mut summary = SummaryState {
            records: history.records().cloned().collect(),
            ..SummaryState::default()
        };
        finish_summary(&state, &mut summary, &plans);
        assert_eq!(summary.rows.len(), 3);
        assert!(summary.rows[1].skipped);
        assert!(summary.plan.as_ref().expect("plan").day_completed);
        assert_eq!(
            plans
                .0
                .exercise_status("circuit", 0, ExerciseId::StandingPress),
            Some(raiden_plan::ExerciseStatus::Skipped)
        );
    }

    #[test]
    fn stopping_after_the_first_exercise_keeps_the_day_incomplete() {
        let (mut plans, launch) = circuit_library();
        let mut state = WorkoutState::default();
        let mut history = TrainingHistory::new();
        state.begin_plan_day(&launch, false);

        // Only one of the squat's two target sets, then stop the whole day.
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        state.end_set().expect("one finished set");
        assert!(state.is_resting());
        state.stop();
        assert!(state.is_awaiting_save());
        let record = state
            .training_record(1, 1_000, 1_100)
            .expect("partial record");
        history.push(record);
        state.report_save(HistoryWrite::Saved);
        assert_eq!(state.stage(), Some(Stage::Summary));

        let result = apply_plan(&mut state, &mut plans, &launch);
        assert!(!result.day_completed, "the day is only partially done");
        assert!(!result.newly_completed);
        assert_eq!(plans.0.progress_for("circuit").unwrap().next_day_index(), 0);
        assert_eq!(history.len(), 1);
        assert_eq!(
            plans
                .0
                .exercise_status("circuit", 0, ExerciseId::GobletSquat),
            Some(raiden_plan::ExerciseStatus::Partial {
                completed_sets: 1,
                target_sets: 2
            })
        );

        let mut summary = SummaryState {
            records: history.records().cloned().collect(),
            ..SummaryState::default()
        };
        finish_summary(&state, &mut summary, &plans);
        let plan = summary.plan.as_ref().expect("plan progress");
        assert!(!plan.day_completed);
        assert_eq!(plan.next_day_index, 0);
        assert!(summary.rows[1].completed_sets == 0 && !summary.rows[1].skipped);
    }

    #[test]
    fn a_replayed_completed_day_writes_records_without_counting_it_twice() {
        let (mut plans, launch) = circuit_library();
        let first_group = {
            let mut state = WorkoutState::default();
            let mut history = TrainingHistory::new();
            state.begin_plan_day(&launch, false);
            play_exercise(&mut state, &mut history, 2);
            state.skip_exercise(); // skip press at the transition
            play_exercise(&mut state, &mut history, 2);
            let result = apply_plan(&mut state, &mut plans, &launch);
            assert!(result.day_completed && result.newly_completed);
            history.records().next().unwrap().session_group()
        };

        // Replay the same (now completed) day: history still gets records,
        // the pointer and the completed count do not move.
        let before = plans.0.progress_for("circuit").unwrap().completed_count();
        let mut state = WorkoutState::default();
        let mut history = TrainingHistory::new();
        // A fresh history allocates group 1 again; assert the plan rule only.
        state.begin_plan_day(&launch, false);
        play_exercise(&mut state, &mut history, 2);
        state.skip_exercise();
        play_exercise(&mut state, &mut history, 2);
        let replay = apply_plan(&mut state, &mut plans, &launch);
        assert!(replay.day_completed, "the day stays completed");
        assert!(!replay.newly_completed, "补练不重复计数");
        assert_eq!(
            plans.0.progress_for("circuit").unwrap().completed_count(),
            before
        );
        assert_eq!(history.len(), 2);
        assert_eq!(first_group, 1);
    }

    #[test]
    fn a_skipped_single_exercise_day_ends_without_a_record() {
        let (mut plans, launch) = circuit_library();
        let mut state = WorkoutState::default();
        state.begin_plan_day(&launch, false);
        state.finish_demonstration();
        state.skip_exercise();
        // The press starts right away (nothing was performed), then skip it.
        state.skip_exercise();
        state.skip_exercise();
        assert_eq!(state.stage(), Some(Stage::Ended));
        assert!(state.is_ended());
        assert!(state.training_record(1, 1, 2).is_none());
        let result = apply_plan(&mut state, &mut plans, &launch);
        assert!(!result.day_completed);
        assert!(result.recordable.is_empty());
    }

    #[test]
    fn the_transition_timer_extends_and_skips_with_the_shared_controls() {
        let (mut plans, launch) = circuit_library();
        let mut state = WorkoutState::default();
        let mut history = TrainingHistory::new();
        state.begin_plan_day(&launch, false);
        play_exercise(&mut state, &mut history, 2);
        let _ = apply_plan(&mut state, &mut plans, &launch);
        assert_eq!(state.inter_rest_remaining_seconds(), 90);
        state.extend_rest();
        assert_eq!(state.inter_rest_remaining_seconds(), 105);
        assert!(!state.tick_rest(Duration::from_secs(15)));
        assert_eq!(state.inter_rest_remaining_seconds(), 90);
        assert!(state.tick_rest(Duration::from_secs(90)));
        assert_eq!(state.stage(), Some(Stage::Demonstration));
        assert_eq!(state.exercise_id(), ExerciseId::StandingPress);
    }
}

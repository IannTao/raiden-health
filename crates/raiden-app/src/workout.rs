//! Three-set workout state: the deterministic analyzer, live-cue arbitration,
//! rest countdown and the single pause/stop entry point.
//!
//! Pure rules stay in `raiden-squat`, `raiden-cue` and `raiden-domain`. This
//! module only sequences them and exposes snapshots for the screens. It never
//! reads the system clock for gameplay decisions; the analyzer and cue
//! arbitrator receive capture/replay frame timestamps. `Instant` is used only
//! to measure the live-cue delivery latency reported in the logs.

use std::time::{Duration, Instant};

use bevy::prelude::*;
use raiden_cue::{
    CueDecision, CueDisplay, CueObservation, IssueFlags, LiveCue, LiveCueArbitrator, LiveIssue,
};
use raiden_domain::{DEFAULT_SETS, RestTimer};
use raiden_exercise::{AttemptRecord, ExerciseAnalyzer, ExerciseEvent, ExerciseId, SetSummary};
use raiden_history::{RecordMode, TrainingRecord};
use raiden_pose::Pose;
use raiden_squat::SquatConfig;
use raiden_voice::CuePriority;

use crate::history::{SummaryState, TrainingHistoryResource, now_unix_seconds, save_record};
use crate::pose::PoseRuntime;
use crate::screens::Screen;
use crate::session::{AppSession, SessionStoreResource};
use crate::voice::VoiceRuntime;

/// How long required keypoints may be continuously missing before the
/// full-body-lost cue is allowed. Deliberately shorter than the analyzer's
/// 2-second counting pause so the user hears about the framing before counting
/// stops.
const FULL_BODY_LOSS_GRACE: Duration = Duration::from_millis(500);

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

/// Screens consume this when a set ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkoutTransition {
    /// Sets 1 and 2 ended; show the rest screen with the finished summary.
    ToRest,
    /// Set 3 ended; the session is complete and the summary page takes over.
    ToComplete,
}

/// Set when a screen or shortcut wants to leave training and show the summary
/// (or go home when no set was finished). A single system consumes it so the
/// record is written exactly once.
#[derive(Resource, Debug, Default)]
pub struct SessionEndRequest {
    pending: bool,
}

impl SessionEndRequest {
    pub fn request_end(&mut self) {
        self.pending = true;
    }

    pub fn take(&mut self) -> bool {
        std::mem::take(&mut self.pending)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Idle,
    Active,
    Resting,
    Complete,
    Stopped,
}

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
        timestamp: Duration,
        cycle: u32,
        issues: IssueFlags,
        muted: bool,
    ) -> Option<PendingLiveCue> {
        let observation = CueObservation::new(timestamp, cycle)
            .with_issues(issues.iter())
            .with_visible(self.display.is_visible(timestamp))
            .with_muted(muted);
        let decision = self.arbitrator.observe(observation);
        self.display.apply(timestamp, decision);
        match decision {
            CueDecision::Show { cue, speak } => {
                if !speak {
                    return None;
                }
                Some(PendingLiveCue {
                    text: cue.text,
                    issue: cue.issue,
                    priority: if cue.issue == LiveIssue::FullBodyLost {
                        CuePriority::Critical
                    } else {
                        CuePriority::Normal
                    },
                    detected_at: Instant::now(),
                })
            }
            CueDecision::CoolingDown { .. } | CueDecision::Dropped(_) | CueDecision::Idle => None,
        }
    }
}

/// Shared live-workout state for the workout and rest screens.
#[derive(Resource)]
pub struct WorkoutState {
    analyzer: Option<Box<dyn ExerciseAnalyzer>>,
    target_reps: u8,
    rest_seconds: u16,
    last_timestamp: Option<Duration>,
    summary: Option<SetSummary>,
    summaries: Vec<SetSummary>,
    guidance: Option<String>,
    paused: bool,
    reps: u8,
    depth: f32,
    stage: Stage,
    completed_sets: u8,
    total_sets: u8,
    rest: Option<RestTimer>,
    live: LiveCueRuntime,
    pending_cue: Option<PendingLiveCue>,
    transition: Option<WorkoutTransition>,
    /// Wall-clock start of the current session, stamped by the app layer
    /// (gameplay never reads it); `None` until the first workout screen.
    started_at_unix_seconds: Option<i64>,
}

// Manual Debug: the trait-object analyzer has no Debug impl, and the full
// state (summaries, cues) is noise in logs anyway.
impl std::fmt::Debug for WorkoutState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkoutState")
            .field("has_analyzer", &self.analyzer.is_some())
            .field("stage", &self.stage)
            .field("reps", &self.reps)
            .field("completed_sets", &self.completed_sets)
            .finish_non_exhaustive()
    }
}

impl Default for WorkoutState {
    fn default() -> Self {
        Self {
            analyzer: None,
            target_reps: raiden_squat::DEFAULT_TARGET_REPS,
            rest_seconds: raiden_domain::REST_SECONDS_DEFAULT,
            last_timestamp: None,
            summary: None,
            summaries: Vec::new(),
            guidance: None,
            paused: false,
            reps: 0,
            depth: 0.0,
            stage: Stage::Idle,
            completed_sets: 0,
            total_sets: DEFAULT_SETS,
            rest: None,
            live: LiveCueRuntime::default(),
            pending_cue: None,
            transition: None,
            started_at_unix_seconds: None,
        }
    }
}

impl WorkoutState {
    /// Starts a fresh three-set session. The first set's analyzer is created
    /// when the workout screen is entered.
    pub fn begin_session(&mut self, target_reps: u8, rest_seconds: u16) {
        self.target_reps =
            target_reps.clamp(raiden_squat::MIN_TARGET_REPS, raiden_squat::MAX_TARGET_REPS);
        self.rest_seconds = rest_seconds.clamp(
            raiden_domain::REST_SECONDS_MIN,
            raiden_domain::REST_SECONDS_MAX,
        );
        self.summaries.clear();
        self.completed_sets = 0;
        self.total_sets = DEFAULT_SETS;
        self.stage = Stage::Active;
        self.paused = false;
        self.summary = None;
        self.guidance = None;
        self.rest = None;
        self.analyzer = None;
        self.transition = None;
        self.started_at_unix_seconds = None;
        self.reset_set_view();
    }

    /// Stamps the wall-clock session start once (app layer only; the pure
    /// session rules never read it).
    pub fn mark_session_started(&mut self, started_at_unix_seconds: i64) {
        if self.started_at_unix_seconds.is_none() {
            self.started_at_unix_seconds = Some(started_at_unix_seconds);
        }
    }

    /// Wall-clock session start stamped by the app layer, if any.
    pub fn started_at_unix_seconds(&self) -> Option<i64> {
        self.started_at_unix_seconds
    }

    /// Clears everything when returning home.
    pub fn reset_session(&mut self) {
        *self = Self::default();
    }

    /// Enters the station-check screen. A brand-new session starts there; a
    /// rest flow keeps its completed-set progress.
    pub fn prepare_station(&mut self, target_reps: u8, rest_seconds: u16) {
        if matches!(self.stage, Stage::Idle | Stage::Complete | Stage::Stopped) {
            self.begin_session(target_reps, rest_seconds);
        }
    }

    /// Creates the analyzer for the current set. Safe to call every time the
    /// workout screen is entered.
    pub fn start_set(&mut self) {
        if self.stage != Stage::Active {
            return;
        }
        self.analyzer = raiden_squat::create_analyzer(
            ExerciseId::GobletSquat,
            SquatConfig::default().with_target_reps(self.target_reps),
        );
        self.reset_set_view();
        info!(
            "开始第 {} / {} 组：目标 {} 次",
            self.current_set(),
            self.total_sets,
            self.target_reps
        );
    }

    fn reset_set_view(&mut self) {
        self.last_timestamp = None;
        self.summary = None;
        self.guidance = None;
        self.paused = false;
        self.reps = 0;
        self.depth = 0.0;
        self.pending_cue = None;
        self.live.reset();
    }

    pub fn stage_is_active(&self) -> bool {
        self.stage == Stage::Active
    }

    pub fn is_resting(&self) -> bool {
        self.stage == Stage::Resting
    }

    pub fn is_complete(&self) -> bool {
        self.stage == Stage::Complete
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn reps(&self) -> u8 {
        self.reps
    }

    pub fn target_reps(&self) -> u8 {
        self.target_reps
    }

    pub fn depth(&self) -> f32 {
        self.depth
    }

    pub fn guidance(&self) -> Option<&str> {
        self.guidance.as_deref()
    }

    pub fn last_summary(&self) -> Option<&SetSummary> {
        self.summary.as_ref().or_else(|| self.summaries.last())
    }

    pub fn completed_sets(&self) -> u8 {
        self.completed_sets
    }

    pub fn total_sets(&self) -> u8 {
        self.total_sets
    }

    /// Snapshot of the finished session for the local history. Returns `None`
    /// when no set was completed, which is exactly the no-write contract for a
    /// first-set abort. `session_group` is allocated by the caller (the app
    /// takes `history.next_session_group()` once per training session/day);
    /// `started_at`/`finished_at` are wall-clock stamps supplied by the app.
    pub fn training_record(
        &self,
        session_group: u64,
        started_at_unix_seconds: i64,
        finished_at_unix_seconds: i64,
    ) -> Option<TrainingRecord> {
        TrainingRecord::from_summaries(
            session_group,
            started_at_unix_seconds,
            finished_at_unix_seconds,
            None,
            RecordMode::Assessed,
            self.total_sets,
            &self.summaries,
        )
    }

    /// 1-based number shown while a set is active; during rest this is the set
    /// that just finished.
    pub fn current_set(&self) -> u8 {
        match self.stage {
            Stage::Resting => self.completed_sets.max(1),
            Stage::Complete => self.total_sets,
            _ => self.completed_sets.saturating_add(1).min(self.total_sets),
        }
    }

    pub fn rest_remaining_seconds(&self) -> u64 {
        self.rest
            .as_ref()
            .map(RestTimer::remaining_seconds)
            .unwrap_or(0)
    }

    pub fn rest_seconds(&self) -> u16 {
        self.rest_seconds
    }

    /// The cue that should currently be visible, if any.
    pub fn live_cue(&self) -> Option<LiveCue> {
        if self.paused || self.stage != Stage::Active {
            return None;
        }
        let timestamp = self.last_timestamp.unwrap_or_default();
        self.live.display.current(timestamp)
    }

    pub fn take_pending_cue(&mut self) -> Option<PendingLiveCue> {
        self.pending_cue.take()
    }

    pub fn take_transition(&mut self) -> Option<WorkoutTransition> {
        self.transition.take()
    }

    /// Feeds one observation. `muted` only affects speech; the arbiter still
    /// applies the same display/cycle/cooldown rules.
    pub fn advance(
        &mut self,
        timestamp: Duration,
        pose: Option<&Pose>,
        muted: bool,
    ) -> Vec<ExerciseEvent> {
        if self.stage != Stage::Active || self.paused {
            return Vec::new();
        }
        if self.last_timestamp == Some(timestamp) {
            return Vec::new();
        }
        self.last_timestamp = Some(timestamp);

        let Some(analyzer) = self.analyzer.as_mut() else {
            return Vec::new();
        };
        let threshold = analyzer.visibility_threshold();
        let missing = pose.is_none_or(|pose| !pose.visible_required(threshold));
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
                ExerciseEvent::Rep(_) => {}
                ExerciseEvent::Paused { guidance } => {
                    self.guidance = Some(guidance.clone());
                }
                ExerciseEvent::Resumed => {
                    self.guidance = None;
                    self.live.interrupt();
                }
                ExerciseEvent::SetEnded(summary) => self.apply_set_end(summary.clone()),
            }
        }

        if !set_ends_now && body_lost {
            let mut issues = IssueFlags::empty();
            issues.insert(LiveIssue::FullBodyLost);
            let cycle = self.live.cycle_between_attempts(attempts);
            if let Some(cue) = self.live.observe(timestamp, cycle, issues, muted) {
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
        if let Some(cue) = self.live.observe(timestamp, cycle, issues, muted) {
            self.pending_cue = Some(cue);
        }
    }

    /// Ends the current set early (the "结束本组" button).
    pub fn end_set(&mut self) -> Option<SetSummary> {
        if self.stage != Stage::Active || self.paused {
            return None;
        }
        let summary = self.analyzer.as_mut()?.finish_set();
        self.apply_set_end(summary.clone());
        Some(summary)
    }

    fn apply_set_end(&mut self, summary: SetSummary) {
        self.summary = Some(summary.clone());
        self.summaries.push(summary);
        self.analyzer = None;
        self.completed_sets = self.summaries.len().min(u8::MAX as usize) as u8;
        self.reps = self
            .summary
            .as_ref()
            .map(|summary| summary.reps)
            .unwrap_or(0);
        info!(
            "第 {} 组结束：{} 次（{:?}）",
            self.completed_sets,
            self.reps,
            self.summary.as_ref().map(|summary| summary.reason)
        );
        self.guidance = None;
        self.paused = false;
        self.live.clear();
        self.pending_cue = None;
        if self.completed_sets >= self.total_sets {
            self.stage = Stage::Complete;
            self.rest = None;
            self.transition = Some(WorkoutTransition::ToComplete);
            info!("三组训练全部完成");
        } else {
            self.stage = Stage::Resting;
            self.rest = Some(RestTimer::new(self.rest_seconds));
            self.transition = Some(WorkoutTransition::ToRest);
            info!(
                "进入组间休息：第 {} 组已完成，倒计时 {} 秒",
                self.completed_sets, self.rest_seconds
            );
        }
    }

    /// Advances the rest countdown. Returns `true` when it just reached zero;
    /// the stage then becomes active for the next station check.
    pub fn tick_rest(&mut self, delta: Duration) -> bool {
        if self.stage != Stage::Resting || self.paused {
            return false;
        }
        let Some(rest) = self.rest.as_mut() else {
            return false;
        };
        if rest.tick(delta) {
            self.stage = Stage::Active;
            self.rest = None;
            info!("组间休息结束，进入第 {} 组站位准备", self.current_set());
            true
        } else {
            false
        }
    }

    /// "+15 秒".
    pub fn extend_rest(&mut self) {
        if let Some(rest) = self.rest.as_mut() {
            rest.extend();
            info!("组间休息延长 15 秒，剩余 {} 秒", rest.remaining_seconds());
        }
    }

    /// "提前开始下一组": ends the countdown and unlocks the station check.
    pub fn skip_rest(&mut self) {
        if self.stage != Stage::Resting {
            return;
        }
        if let Some(rest) = self.rest.as_mut() {
            rest.finish_early();
        }
        self.stage = Stage::Active;
        self.rest = None;
        info!("提前开始下一组：进入第 {} 组站位准备", self.current_set());
    }

    /// Freezes counting, the rest countdown and the live cue; the current
    /// in-progress rep is discarded so the paused interval is never counted.
    pub fn pause(&mut self) {
        if self.paused || matches!(self.stage, Stage::Idle | Stage::Complete | Stage::Stopped) {
            return;
        }
        self.paused = true;
        if let Some(rest) = self.rest.as_mut() {
            rest.pause();
        }
        self.pending_cue = None;
        self.transition = None;
        self.live.clear();
    }

    /// Resumes after a pause without backfilling the paused interval.
    pub fn resume(&mut self) {
        if !self.paused {
            return;
        }
        self.paused = false;
        if let Some(rest) = self.rest.as_mut() {
            rest.resume();
        }
        if let Some(analyzer) = self.analyzer.as_mut() {
            analyzer.interrupt();
        }
        self.last_timestamp = None;
        self.live.interrupt();
        self.pending_cue = None;
    }

    /// Stops counting and rest for good.
    pub fn stop(&mut self) {
        self.paused = false;
        self.stage = Stage::Stopped;
        self.rest = None;
        self.pending_cue = None;
        self.live.clear();
        self.analyzer = None;
        self.guidance = None;
        self.transition = None;
    }
}

/// The single pause/stop entry point shared by the buttons and the keyboard.
pub fn interrupt_training(
    state: &mut WorkoutState,
    voice: &mut VoiceRuntime,
    commands: &mut Commands,
    request: &mut SessionEndRequest,
    interrupt: Interrupt,
) {
    match interrupt {
        Interrupt::Pause => {
            if state.is_paused() {
                state.resume();
                info!("训练继续：计次与倒计时从当前状态恢复，不补算暂停期间动作");
            } else {
                state.pause();
                voice.stop(raiden_voice::StopReason::Skipped);
                voice.stop_playback(commands);
                info!("训练已暂停：计次、倒计时与语音立即停止");
            }
        }
        Interrupt::End => {
            state.stop();
            voice.stop(raiden_voice::StopReason::Skipped);
            voice.stop_playback(commands);
            request.request_end();
            info!("训练已结束：计次、倒计时与语音立即停止");
        }
    }
}

pub struct WorkoutPlugin;

impl Plugin for WorkoutPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorkoutState>()
            .init_resource::<SessionEndRequest>()
            .add_systems(OnEnter(Screen::WorkoutPreview), prepare_workout)
            .add_systems(OnEnter(Screen::StationCheck), prepare_station)
            .add_systems(OnEnter(Screen::Home), reset_session)
            .add_systems(Update, (drive_transitions, finalize_session).chain())
            .add_systems(
                Update,
                (advance_workout, forward_live_cue)
                    .chain()
                    .run_if(in_state(Screen::WorkoutPreview)),
            )
            .add_systems(
                Update,
                handle_shortcuts.run_if(in_state(Screen::WorkoutPreview)),
            )
            .add_systems(Update, handle_shortcuts.run_if(in_state(Screen::Rest)));
    }
}

fn prepare_workout(session: Res<AppSession>, mut state: ResMut<WorkoutState>) {
    if !session.can_start_workout() {
        return;
    }
    if state.stage == Stage::Idle {
        state.begin_session(
            session.preferences().target_reps(),
            session.preferences().rest_seconds(),
        );
    }
    state.mark_session_started(now_unix_seconds());
    if state.stage == Stage::Active && state.analyzer.is_none() {
        state.start_set();
    }
}

fn prepare_station(session: Res<AppSession>, mut state: ResMut<WorkoutState>) {
    state.prepare_station(
        session.preferences().target_reps(),
        session.preferences().rest_seconds(),
    );
    state.mark_session_started(now_unix_seconds());
}

fn reset_session(mut state: ResMut<WorkoutState>) {
    state.reset_session();
}

fn drive_transitions(
    mut state: ResMut<WorkoutState>,
    mut request: ResMut<SessionEndRequest>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    match state.take_transition() {
        Some(WorkoutTransition::ToRest) => next_screen.set(Screen::Rest),
        // The summary page replaces the old in-workout completion panel; the
        // single finalize system writes the record and changes the screen.
        Some(WorkoutTransition::ToComplete) => request.request_end(),
        None => {}
    }
}

/// Writes the finished session (if it has at least one completed set) and
/// routes to the summary page. A zero-set abort goes home without touching the
/// stored history.
fn finalize_session(
    mut request: ResMut<SessionEndRequest>,
    mut state: ResMut<WorkoutState>,
    mut history: ResMut<TrainingHistoryResource>,
    mut summary: ResMut<SummaryState>,
    store: Res<SessionStoreResource>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if !request.take() {
        return;
    };
    let finished_at = now_unix_seconds();
    let started_at = state.started_at_unix_seconds().unwrap_or(finished_at);
    // One group per training session today; a multi-exercise training day
    // (#45) takes this once at day start and reuses it for every exercise.
    let session_group = history.0.next_session_group();
    let Some(record) = state.training_record(session_group, started_at, finished_at) else {
        info!("本次训练未完成任何组，不写入本地训练记录");
        state.reset_session();
        next_screen.set(Screen::Home);
        return;
    };
    info!(
        "本次训练结束：完成 {}，共 {} 次有效次数，写入本地训练记录",
        record.sets_label(),
        record.total_reps()
    );
    let write = save_record(&mut history.0, &store, record.clone());
    if write.is_failure() {
        warn!("训练记录未写入磁盘，仅当前运行可见");
    }
    summary.record = Some(record);
    summary.write = Some(write);
    next_screen.set(Screen::Summary);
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

fn handle_shortcuts(
    keys: Res<ButtonInput<KeyCode>>,
    mut state: ResMut<WorkoutState>,
    mut voice: ResMut<VoiceRuntime>,
    mut commands: Commands,
    mut request: ResMut<SessionEndRequest>,
) {
    match shortcut_interrupt(&keys) {
        Some(Interrupt::End) => {
            interrupt_training(
                &mut state,
                &mut voice,
                &mut commands,
                &mut request,
                Interrupt::End,
            );
        }
        Some(Interrupt::Pause) => {
            interrupt_training(
                &mut state,
                &mut voice,
                &mut commands,
                &mut request,
                Interrupt::Pause,
            );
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
    use raiden_exercise::SetEndReason;
    use raiden_pose::{Keypoint, KeypointKind};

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
        state.start_set();
        state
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
        assert_eq!(state.take_transition(), Some(WorkoutTransition::ToRest));

        assert!(!state.tick_rest(Duration::from_secs(59)));
        assert!(state.tick_rest(Duration::from_secs(1)));
        assert!(state.stage_is_active());
        assert_eq!(state.current_set(), 2);

        state.start_set();
        assert_eq!(state.reps(), 0);
        state.end_set().expect("second set ends");
        assert!(state.is_resting());
        assert_eq!(state.completed_sets(), 2);
        assert_eq!(state.take_transition(), Some(WorkoutTransition::ToRest));

        state.skip_rest();
        state.start_set();
        state.end_set().expect("third set ends");
        assert!(state.is_complete());
        assert_eq!(state.completed_sets(), 3);
        assert_eq!(state.take_transition(), Some(WorkoutTransition::ToComplete));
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
        assert!(state.stage_is_active());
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
        assert_eq!(state.stage, Stage::Stopped);
        assert!(
            state
                .advance(Duration::from_secs(1), Some(&pose), false)
                .is_empty()
        );
        assert!(state.end_set().is_none());
        assert_eq!(state.rest_remaining_seconds(), 0);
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
        assert_eq!(cue.priority, CuePriority::Critical);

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
        state.prepare_station(8, 90);
        assert!(state.is_resting(), "an ongoing rest flow is preserved");
        state.reset_session();
        state.prepare_station(8, 90);
        assert!(state.stage_is_active());
        assert_eq!(state.completed_sets(), 0);
        assert_eq!(state.target_reps(), 8);
        assert_eq!(state.total_sets(), 3);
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
    }

    #[test]
    fn a_full_three_set_session_records_three_of_three() {
        let mut state = active_state();
        for _ in 0..3 {
            state.end_set().expect("set ends");
            if state.is_resting() {
                state.skip_rest();
                state.start_set();
            }
        }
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
    fn metadata_only_registry_entries_do_not_break_the_goblet_flow() {
        // Acceptance #22-5 at the app seam: the registry already carries
        // metadata-only exercises, and an extended registry changes nothing
        // about creating or running the goblet analyzer.
        for id in [
            ExerciseId::ReverseLunge,
            ExerciseId::StandingPress,
            ExerciseId::BicepsCurl,
            ExerciseId::LateralRaise,
        ] {
            assert!(!id.spec().has_analyzer);
            assert!(
                raiden_squat::create_analyzer(id, SquatConfig::default()).is_none(),
                "{} must stay metadata-only in #22",
                id.as_str()
            );
        }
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
        state.start_set();
        let pose = standing();
        state.advance(Duration::ZERO, Some(&pose), false);
        assert_eq!(state.reps(), 0);
        let summary = state.end_set().expect("goblet set through the trait");
        assert_eq!(summary.exercise_id, ExerciseId::GobletSquat);
        assert_eq!(summary.metrics.len(), 3);
        assert_eq!(summary.advice.len(), 3);
    }
}

//! Offline voice-coach wiring for the Bevy desktop app.
//!
//! Pure decisions (mute, drop, preempt, stop, category gates, rate/volume)
//! live in `raiden-voice`. This module owns the two real backends, engine
//! selection, and the Bevy audio pipeline:
//!
//! - `sherpa` synthesises PCM on a background thread from the configured
//!   sherpa-onnx VITS model; `pcm` normalises it to 48 kHz stereo WAV and
//!   Bevy's `AudioSource`/rodio plays it.
//! - `sapi` uses the offline Chinese Windows system voice when no model is
//!   available or when the model fails.
//!
//! The demo calls [`CueArbiter::submit`] through [`VoiceRuntime`]; it has no
//! queue, and muting/skipping despawns the active `AudioPlayer` in the same
//! frame. Since #37 the runtime also mirrors the persisted `voice` partition:
//! global mute, volume, rate tier, the four category switches and the local
//! VITS directory are applied from [`AppSession`] without a restart.

mod engine;
mod sapi;
mod settings;
mod sherpa;

pub use engine::VoiceEngineKind;
pub use settings::{VoicePreferences, apply_to, speech_rate, store_rate};

use bevy::audio::{AudioPlayer, AudioSource, PlaybackSettings, Volume};
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::ui_widgets::observe;
use crossbeam_channel::{Receiver, TryRecvError};
use raiden_cue::LiveIssue;
use raiden_voice::{
    CueArbiter, CueId, CuePriority, DemoNarration, NarrationLine, StopReason, SubmitOutcome,
};
use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use crate::avatar::{DemoClock, DemoProgramState, DemoStatus, demo::DemoOutcome};
use crate::screens::Screen;
use crate::session::{AppSession, SaveStatus, SessionStoreResource, persist};
use crate::{theme, ui};
use engine::VoiceEngine;
use sherpa::WorkerEvent;

/// Small grace period after the WAV duration before releasing "speaking".
const PLAYBACK_GRACE_SECONDS: f32 = 0.08;
/// Do not read a coaching tip that is already this late (for example while the
/// model is still loading); wait for the next line instead of replaying stale
/// advice.
const MAX_NARRATION_LATENESS_SECONDS: f32 = 2.0;

/// Text spoken by the settings-page 试听 button.
pub const PREVIEW_SENTENCE: &str = "我是你的语音教练，接下来的动作提示都会用这个音量与语速。";

/// What the 试听 button should do right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewDecision {
    /// Play one sentence.
    Play,
    /// Global mute is on; asking the user to unmute first is clearer than
    /// playing a sound the app said it would not make.
    Muted,
    /// No backend is ready; the button explains the text-only mode instead.
    Unavailable,
}

/// Pure 试听 gate so the three states are testable without a device.
pub const fn preview_decision(ready: bool, muted: bool) -> PreviewDecision {
    if !ready {
        PreviewDecision::Unavailable
    } else if muted {
        PreviewDecision::Muted
    } else {
        PreviewDecision::Play
    }
}

#[derive(Component)]
pub struct MuteButtonLabel;

#[derive(Component)]
pub struct VoiceStatusText;

#[derive(Component)]
struct VoicePlayback;

struct ActivePlayback {
    entity: Entity,
    id: CueId,
    remaining: f32,
}

/// Bevy resource owning the arbiter, the worker event stream and the active
/// audio entity.
#[derive(Resource)]
pub struct VoiceRuntime {
    arbiter: CueArbiter<VoiceEngine>,
    /// Script cursor plus the subtitle currently on screen; both read the same
    /// `NarrationLine`, so speech and captions cannot diverge.
    narration: DemoNarration,
    events: Option<Receiver<WorkerEvent>>,
    playback: Option<ActivePlayback>,
    notice: Option<String>,
    live_detections: HashMap<CueId, (Instant, LiveIssue)>,
    last_live_latency_ms: Option<f32>,
    /// Model directory this engine was built from (`None` = packaged model).
    model_dir: Option<String>,
}

impl VoiceRuntime {
    fn new_with_model_dir(model_dir: Option<String>) -> Self {
        let path = model_dir.as_deref().map(Path::new);
        let (engine, events) = VoiceEngine::bootstrap(path);
        Self {
            arbiter: CueArbiter::new(engine),
            narration: DemoNarration::default(),
            events,
            playback: None,
            notice: None,
            live_detections: HashMap::new(),
            last_live_latency_ms: None,
            model_dir,
        }
    }

    /// Subtitle for the bottom of the demonstration screen.
    ///
    /// It advances with the demonstration clock whether the voice engine is
    /// ready, muted or unavailable, so the user can always read along.
    pub fn subtitle(&self) -> Option<&'static str> {
        self.narration.subtitle()
    }

    /// Restarts the narration for this script (the 完整重看 button).
    pub fn restart_narration(&mut self, script: &'static [NarrationLine]) {
        if self.narration.is_playing_script(script) {
            self.narration.restart();
        } else {
            self.narration.set_script(script);
        }
    }

    /// Follows the programme resolved for this visit.
    fn follow_program(&mut self, script: Option<&'static [NarrationLine]>) {
        match script {
            Some(script) if !self.narration.is_playing_script(script) => {
                self.narration.set_script(script);
            }
            None if !self.narration.script().is_empty() => {
                self.narration.set_script(raiden_voice::EMPTY_NARRATION);
            }
            _ => {}
        }
    }

    pub fn is_muted(&self) -> bool {
        self.arbiter.is_muted()
    }

    pub fn is_ready(&self) -> bool {
        self.arbiter.coach().kind().is_ready()
    }

    pub fn engine_kind(&self) -> VoiceEngineKind {
        self.arbiter.coach().kind()
    }

    /// Chinese explanation of the active engine (or why it fell back).
    pub fn engine_detail(&self) -> &str {
        self.arbiter.coach().detail()
    }

    /// Directory the active neural engine was built from, if any.
    pub fn engine_model_dir(&self) -> Option<&str> {
        self.arbiter.coach().model_dir()
    }

    /// Applies the persisted voice settings to the live arbiter (#37).
    ///
    /// Muting takes effect immediately (the caller despawns the active audio
    /// entity through the returned flag); volume, rate and the four category
    /// switches apply to the next cue.
    pub fn apply_preferences(&mut self, preferences: &VoicePreferences, commands: &mut Commands) {
        if apply_to(&mut self.arbiter, preferences) {
            self.stop_playback(commands);
        }
    }

    /// Whether the persisted model directory differs from the engine in use.
    pub fn needs_engine_reload(&self, preferences: &VoicePreferences) -> bool {
        self.model_dir != preferences.vits_dir
    }

    /// Rebuilds the engine from `dir` (or the packaged model when `None`).
    ///
    /// The current sentence is stopped first; mute, category gates and the
    /// rate/volume profile are kept by the arbiter. A failure lands on the
    /// documented system-voice / plain-text fallback and never blocks training.
    pub fn reload_engine(&mut self, dir: Option<String>, commands: &mut Commands) {
        self.stop(StopReason::EngineFallback);
        self.stop_playback(commands);
        let (engine, events) = VoiceEngine::bootstrap(dir.as_deref().map(Path::new));
        self.arbiter.replace_coach(engine);
        self.events = events;
        self.model_dir = dir;
        self.notice = None;
        info!("语音引擎已按设置重建：{}", self.engine_kind().label());
    }

    /// Plays the settings-page 试听 sentence.
    ///
    /// Returns the pure decision so the button can explain mute / text-only
    /// mode instead of silently doing nothing.
    pub fn preview(&mut self, text: &str, commands: &mut Commands) -> PreviewDecision {
        let decision = preview_decision(self.is_ready(), self.is_muted());
        if decision != PreviewDecision::Play {
            return decision;
        }
        // The preview is the only sound while it plays: an in-progress cue is
        // stopped first, and any later real cue preempts the preview.
        self.stop_playback(commands);
        if self.arbiter.speak_preview(text).is_none() {
            return PreviewDecision::Muted;
        }
        self.notice = None;
        decision
    }

    pub fn status_label(&self) -> String {
        let kind = self.engine_kind();
        let mut label = match kind {
            VoiceEngineKind::Neural { sample_rate } => {
                format!("{} {sample_rate} Hz", kind.label())
            }
            _ => kind.label().to_string(),
        };
        if let Some(notice) = &self.notice {
            label = format!("{label} · {notice}");
        }
        if self.is_muted() {
            label = format!("{label} · 已静音");
        }
        label
    }

    /// Returns the new mute state. The caller despawns the active Bevy audio
    /// entity immediately when the new state is muted.
    pub fn toggle_muted(&mut self) -> bool {
        let muted = self.arbiter.toggle_muted();
        info!("全局静音：{}", if muted { "开" } else { "关" });
        muted
    }

    /// Applies an explicit mute state (settings page) and stops the current
    /// playback immediately when muting.
    pub fn set_muted(&mut self, muted: bool, commands: &mut Commands) {
        self.arbiter.set_muted(muted);
        if muted {
            self.stop_playback(commands);
        }
        info!("全局静音：{}", if muted { "开" } else { "关" });
    }

    /// Immediately stops the current utterance but keeps the caption on
    /// screen (pausing the demonstration leaves the line readable).
    pub fn stop_speech(&mut self, reason: StopReason) {
        if let Some(id) = self.arbiter.stop(reason) {
            info!("语音立即中止：{id:?}（{reason:?}）");
        }
        self.live_detections.clear();
    }

    /// Stops the current utterance and clears the caption (skip / Esc).
    pub fn stop(&mut self, reason: StopReason) {
        self.stop_speech(reason);
        self.narration.clear();
    }

    pub fn stop_playback(&mut self, commands: &mut Commands) {
        if let Some(playback) = self.playback.take()
            && let Ok(mut entity) = commands.get_entity(playback.entity)
        {
            entity.despawn();
        }
    }

    /// Offers a live workout cue through the same [`CueArbiter`] as the demo
    /// narration. Returns `None` when the cue was dropped (busy, muted, empty)
    /// or when no voice backend is ready yet; the visual cue is unaffected.
    pub fn submit_live_cue(
        &mut self,
        text: &str,
        priority: CuePriority,
        detected_at: Instant,
        issue: LiveIssue,
    ) -> Option<CueId> {
        if !self.is_ready() {
            info!("实时提示暂无可播报语音：{issue}（界面提示仍然显示）");
            return None;
        }
        let outcome = self.arbiter.submit(text, priority);
        match outcome {
            SubmitOutcome::Started(id) => {
                self.track_live_latency(id, detected_at, issue);
                info!("实时提示播报开始：{issue} {id:?}");
                Some(id)
            }
            SubmitOutcome::Preempted { started, stopped } => {
                self.track_live_latency(started, detected_at, issue);
                info!("实时提示抢占播报：{issue} {started:?}（停止 {stopped:?}）");
                Some(started)
            }
            SubmitOutcome::Dropped(reason) => {
                info!("实时提示未播报：{issue}（{reason:?}）");
                None
            }
        }
    }

    /// Offers a non-live-cue sentence (station guidance, countdown, rest
    /// reminder, rep count) through the same arbiter. Returns `None` when the
    /// cue was dropped or no backend is ready; a dropped prompt is never
    /// replayed.
    pub fn speak_priority(&mut self, text: &str, priority: CuePriority) -> Option<CueId> {
        if !self.is_ready() {
            return None;
        }
        match self.arbiter.submit(text, priority) {
            SubmitOutcome::Started(id) => Some(id),
            SubmitOutcome::Preempted { started, .. } => Some(started),
            SubmitOutcome::Dropped(_) => None,
        }
    }

    fn track_live_latency(&mut self, id: CueId, detected_at: Instant, issue: LiveIssue) {
        if matches!(self.engine_kind(), VoiceEngineKind::System) {
            // The system backend starts synchronously inside `speak`.
            self.record_live_latency(detected_at, issue);
        } else {
            self.live_detections.insert(id, (detected_at, issue));
        }
    }

    fn record_live_latency(&mut self, detected_at: Instant, issue: LiveIssue) {
        let elapsed = detected_at.elapsed();
        self.last_live_latency_ms = Some(elapsed.as_secs_f32() * 1_000.0);
        info!(
            "实时提示端到端延迟：{issue} 检测到播报开始 {:.1} ms",
            elapsed.as_secs_f32() * 1_000.0
        );
    }

    pub fn last_live_latency_ms(&self) -> Option<f32> {
        self.last_live_latency_ms
    }

    fn tick_playback(&mut self, delta_seconds: f32, commands: &mut Commands) {
        let Some(playback) = self.playback.as_mut() else {
            return;
        };
        playback.remaining -= delta_seconds.max(0.0);
        if playback.remaining > 0.0 {
            return;
        }

        let playback = self
            .playback
            .take()
            .expect("playback was checked immediately above");
        if let Ok(mut entity) = commands.get_entity(playback.entity) {
            entity.despawn();
        }
        self.arbiter.finish(playback.id);
        info!("语音播报结束：{:?}", playback.id);
    }

    fn spawn_clip(
        &mut self,
        commands: &mut Commands,
        audio_sources: &mut Assets<AudioSource>,
        id: CueId,
        wav: std::sync::Arc<[u8]>,
        duration_seconds: f32,
    ) {
        if self.is_muted() || self.arbiter.current_id() != Some(id) {
            self.live_detections.remove(&id);
            return;
        }
        if let Some((detected_at, issue)) = self.live_detections.remove(&id) {
            self.record_live_latency(detected_at, issue);
        }
        self.stop_playback(commands);
        self.notice = None;

        let handle = audio_sources.add(AudioSource { bytes: wav });
        let volume = self.arbiter.profile().volume;
        let entity = commands
            .spawn((
                AudioPlayer::new(handle),
                PlaybackSettings::DESPAWN.with_volume(Volume::Linear(volume)),
                VoicePlayback,
            ))
            .id();
        self.playback = Some(ActivePlayback {
            entity,
            id,
            remaining: duration_seconds.max(0.0) + PLAYBACK_GRACE_SECONDS,
        });
        info!("开始播报语音：{:?}（{duration_seconds:.2}s）", id);
    }

    fn poll_events(&mut self, commands: &mut Commands, audio_sources: &mut Assets<AudioSource>) {
        let Some(events) = self.events.clone() else {
            return;
        };

        let mut disconnected = false;
        loop {
            match events.try_recv() {
                Ok(WorkerEvent::Ready { sample_rate }) => {
                    self.arbiter.coach_mut().mark_neural_ready(sample_rate);
                    info!("离线神经网络语音就绪：{sample_rate} Hz");
                }
                Ok(WorkerEvent::Failed { reason }) => {
                    warn!("神经网络语音失败：{reason}");
                    self.fallback_to_system(commands);
                    disconnected = true;
                    break;
                }
                Ok(WorkerEvent::Clip {
                    id,
                    wav,
                    duration_seconds,
                }) => self.spawn_clip(commands, audio_sources, id, wav, duration_seconds),
                Ok(WorkerEvent::ClipFailed { id, reason }) => {
                    warn!("离线语音合成失败：{reason}");
                    self.notice = Some("本条语音合成失败".to_string());
                    if self.arbiter.current_id() == Some(id) {
                        self.arbiter.finish(id);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }

        if disconnected {
            self.events = None;
            if matches!(
                self.arbiter.coach().kind(),
                VoiceEngineKind::Initializing | VoiceEngineKind::Neural { .. }
            ) {
                warn!("离线语音线程已退出，切换到系统语音");
                self.fallback_to_system(commands);
            }
        }
    }

    fn fallback_to_system(&mut self, commands: &mut Commands) {
        self.arbiter.stop(StopReason::EngineFallback);
        self.stop_playback(commands);
        if !self.arbiter.coach_mut().fallback_to_system() {
            self.notice = Some("语音不可用".to_string());
        }
    }
}

pub fn plugin(app: &mut App) {
    // The stored model directory is known before the first frame, so the
    // runtime can start on the user's choice instead of loading the packaged
    // model and switching a frame later.
    let model_dir = app
        .world()
        .get_resource::<AppSession>()
        .and_then(|session| session.vits_dir().map(str::to_string));
    app.insert_resource(VoiceRuntime::new_with_model_dir(model_dir))
        .add_systems(Startup, log_voice_startup)
        .add_systems(
            Update,
            (
                sync_voice_preferences,
                tick_narration,
                poll_engine_events,
                poll_system_voice,
                tick_playback,
                sync_mute_buttons,
                sync_voice_status,
            )
                .chain(),
        )
        .add_systems(OnEnter(Screen::Demonstration), begin_narration)
        .add_systems(OnExit(Screen::Demonstration), end_narration);
}

/// Mirrors the persisted `voice` partition onto the live runtime (#37).
///
/// Runs on every screen, not just the settings page: a change written there
/// must apply to the next spoken cue wherever the user goes, and muting must
/// be able to stop the current sentence.
fn sync_voice_preferences(
    session: Res<AppSession>,
    mut voice: ResMut<VoiceRuntime>,
    mut commands: Commands,
) {
    if !session.is_changed() {
        return;
    }
    let preferences = VoicePreferences::from_store(&session.voice_settings());
    voice.apply_preferences(&preferences, &mut commands);
    if voice.needs_engine_reload(&preferences) {
        voice.reload_engine(preferences.vits_dir.clone(), &mut commands);
    }
}

fn log_voice_startup(voice: Res<VoiceRuntime>) {
    let kind = voice.engine_kind();
    match kind {
        VoiceEngineKind::Initializing => info!("离线语音：正在后台加载本地 VITS 模型"),
        VoiceEngineKind::Neural { .. } => info!("离线语音：本地 VITS"),
        VoiceEngineKind::System => {
            info!("离线语音：系统中文语音兜底（{}）", voice.engine_detail())
        }
        VoiceEngineKind::Unavailable => {
            warn!("离线语音不可用：{}", voice.engine_detail())
        }
    }
}

fn begin_narration(mut voice: ResMut<VoiceRuntime>) {
    voice.narration.restart();
    voice.notice = None;
}

fn end_narration(mut voice: ResMut<VoiceRuntime>, mut commands: Commands) {
    voice.stop(StopReason::Skipped);
    voice.stop_playback(&mut commands);
}

/// Advances the demonstration narration from the same clock and the same
/// script as the subtitle.
///
/// The caption always follows the newest due line, even while the voice engine
/// is still loading, muted or unavailable. Only the speech part obeys the
/// readiness and lateness budgets; a late line is dropped (never replayed)
/// instead of stacking on top of the current one.
fn tick_narration(
    program: Res<DemoProgramState>,
    timeline: Res<DemoClock>,
    status: Res<DemoStatus>,
    mut voice: ResMut<VoiceRuntime>,
) {
    voice.follow_program(program.script());
    if status.0 != DemoOutcome::Playing {
        return;
    }

    let step = voice
        .narration
        .advance(timeline.0.elapsed(), MAX_NARRATION_LATENESS_SECONDS);
    let Some(line) = step.speech else {
        return;
    };
    if !voice.is_ready() || voice.is_muted() {
        // The subtitle already shows the line; reading along still works.
        return;
    }
    match voice.arbiter.submit(line.text, CuePriority::Narration) {
        SubmitOutcome::Started(id) => {
            info!("语音播报开始：{id:?} {}", line.text);
        }
        SubmitOutcome::Preempted { .. } | SubmitOutcome::Dropped(_) => {}
    }
}

fn poll_engine_events(
    mut commands: Commands,
    mut voice: ResMut<VoiceRuntime>,
    mut audio_sources: ResMut<Assets<AudioSource>>,
) {
    voice.poll_events(&mut commands, &mut audio_sources);
}

fn poll_system_voice(mut voice: ResMut<VoiceRuntime>) {
    if let Some(id) = voice.arbiter.poll_finished() {
        debug!("系统语音播报结束：{id:?}");
    }
}

fn tick_playback(time: Res<Time>, mut voice: ResMut<VoiceRuntime>, mut commands: Commands) {
    voice.tick_playback(time.delta_secs(), &mut commands);
}

fn sync_mute_buttons(
    voice: Res<VoiceRuntime>,
    mut labels: Query<(&mut Text, &mut TextColor), With<MuteButtonLabel>>,
) {
    let (label, color) = if voice.is_muted() {
        ("声音：关", theme::WARNING)
    } else {
        ("声音：开", theme::TEXT_PRIMARY)
    };
    for (mut text, mut text_color) in &mut labels {
        if text.as_str() != label {
            **text = label.to_string();
        }
        if text_color.0 != color {
            text_color.0 = color;
        }
    }
}

type StatusSignature = (VoiceEngineKind, bool, Option<String>);

fn sync_voice_status(
    voice: Res<VoiceRuntime>,
    mut last: Local<Option<(StatusSignature, String)>>,
    mut labels: Query<(&mut Text, &mut TextColor), With<VoiceStatusText>>,
) {
    let signature = (voice.engine_kind(), voice.is_muted(), voice.notice.clone());
    let cached = last
        .as_ref()
        .filter(|(cached_signature, _)| *cached_signature == signature)
        .map(|(_, label)| label.as_str());

    let needs_update = match cached {
        Some(label) => labels.iter().any(|(text, _)| text.as_str() != label),
        None => true,
    };
    if !needs_update {
        return;
    }

    let label = voice.status_label();
    let color = match voice.engine_kind() {
        VoiceEngineKind::Unavailable => theme::WARNING,
        _ => theme::TEXT_FAINT,
    };
    for (mut text, mut text_color) in &mut labels {
        **text = label.clone();
        text_color.0 = color;
    }
    *last = Some((signature, label));
}

/// Compact global mute button. Used on both the home and demonstration screens.
///
/// The new state is written through the same `persist` path as every other
/// setting, so the global mute survives a restart (#37).
pub fn mute_button() -> impl Bundle {
    mute_button_sized(14.0, px(112), 52.0)
}

/// Far-field mute button for the immersive workout flow (#85): larger label and
/// touch target while sharing the exact same persistence/observer path.
pub fn mute_button_large() -> impl Bundle {
    mute_button_sized(
        crate::workout_layout::HUD_MUTE_FONT,
        px(crate::workout_layout::HUD_MUTE_WIDTH),
        crate::workout_layout::HUD_MUTE_HEIGHT,
    )
}

fn mute_button_sized(font_size: f32, width: Val, height: f32) -> impl Bundle {
    (
        ui::button_marked_sized(
            "声音：开",
            font_size,
            ui::ButtonPalette::secondary(),
            width,
            height,
            MuteButtonLabel,
        ),
        observe(
            |_: On<PointerClick>,
             mut voice: ResMut<VoiceRuntime>,
             mut commands: Commands,
             mut session: ResMut<AppSession>,
             store: Res<SessionStoreResource>,
             mut status: ResMut<SaveStatus>| {
                if voice.toggle_muted() {
                    voice.stop_playback(&mut commands);
                }
                session.set_voice_muted(voice.is_muted());
                persist(&session, &store, &mut status);
            },
        ),
    )
}

/// Bottom-bar status text for the active voice backend.
pub fn status_text() -> impl Bundle {
    (ui::text("", 12.0, theme::TEXT_FAINT), VoiceStatusText)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::AssetPlugin;
    use bevy::audio::{AudioPlugin, AudioSink, AudioSinkPlayback};
    use bevy::log::LogPlugin;
    use bevy::transform::TransformPlugin;
    use raiden_voice::DEMO_NARRATION;
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    #[derive(Resource, Default)]
    struct MuteRequest(bool);

    #[test]
    fn the_preview_button_explains_mute_and_text_only_mode() {
        assert_eq!(preview_decision(true, false), PreviewDecision::Play);
        assert_eq!(
            preview_decision(true, true),
            PreviewDecision::Muted,
            "global mute wins over a ready backend"
        );
        assert_eq!(
            preview_decision(false, false),
            PreviewDecision::Unavailable,
            "plain-text mode never pretends to play"
        );
        assert_eq!(preview_decision(false, true), PreviewDecision::Unavailable);
    }

    #[test]
    fn the_preview_sentence_is_gentle_and_uses_the_settings_vocabulary() {
        assert!(!PREVIEW_SENTENCE.trim().is_empty());
        for word in ["错误", "不达标", "诊断", "治疗", "处方", "告警"] {
            assert!(
                !PREVIEW_SENTENCE.contains(word),
                "{PREVIEW_SENTENCE:?} contains {word}"
            );
        }
        assert!(PREVIEW_SENTENCE.contains("音量"));
        assert!(PREVIEW_SENTENCE.contains("语速"));
    }

    fn apply_mute(
        mut request: ResMut<MuteRequest>,
        mut voice: ResMut<VoiceRuntime>,
        mut commands: Commands,
    ) {
        if std::mem::take(&mut request.0) && voice.toggle_muted() {
            voice.stop_playback(&mut commands);
        }
    }

    fn run_for(app: &mut App, duration: Duration) {
        let started = Instant::now();
        while started.elapsed() < duration {
            app.update();
            sleep(Duration::from_millis(16));
        }
    }

    fn sink_position(app: &mut App) -> Option<Duration> {
        let world = app.world_mut();
        let mut query = world.query::<&AudioSink>();
        query.iter(world).next().map(AudioSinkPlayback::position)
    }

    /// Real audible verification, ignored by default so CI never opens an
    /// audio device. Run on a Windows dev machine with:
    ///
    /// `cargo test -p raiden-app real_neural_voice -- --ignored --nocapture`
    /// Measures the latency budget for a live cue without opening an audio
    /// device: bundled neural model -> synthesised WAV. The app spawns the
    /// Bevy audio entity on the next engine-event poll, so playback starts
    /// within one render frame of this number.
    #[test]
    #[ignore = "loads and synthesises with the bundled neural model; no audio device"]
    fn live_cue_audio_ready_latency_is_below_500ms() {
        let (engine, events) = VoiceEngine::bootstrap(None);
        let events = events.expect("the bundled neural model should be present");

        let ready_deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let remaining = ready_deadline.saturating_duration_since(Instant::now());
            match events.recv_timeout(remaining) {
                Ok(WorkerEvent::Ready { .. }) => break,
                Ok(_) => continue,
                Err(error) => panic!("neural model did not become ready: {error}"),
            }
        }

        let mut arbiter = CueArbiter::new(engine);
        let detected_at = Instant::now();
        assert!(matches!(
            arbiter.submit(
                "这次下放有点快，下一次试着数两秒慢慢下。",
                CuePriority::Correction
            ),
            SubmitOutcome::Started(_)
        ));

        let clip_deadline = Instant::now() + Duration::from_secs(3);
        let mut latency = None;
        while Instant::now() < clip_deadline {
            match events.recv_timeout(Duration::from_millis(50)) {
                Ok(WorkerEvent::Clip { .. }) => {
                    latency = Some(detected_at.elapsed());
                    break;
                }
                Ok(_) => continue,
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
                Err(error) => panic!("neural worker stopped before producing a clip: {error}"),
            }
        }
        let latency = latency.expect("the live cue never produced a WAV clip");
        println!("live cue detected -> clip ready: {latency:?}");
        assert!(
            latency < Duration::from_millis(500),
            "live cue latency budget is 500 ms, got {latency:?}"
        );
    }

    #[test]
    #[ignore = "plays real audio through the default output device"]
    fn real_neural_voice_plays_then_mutes_and_resumes() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            LogPlugin::default(),
            AssetPlugin::default(),
            AudioPlugin::default(),
        ))
        .insert_resource(VoiceRuntime::new_with_model_dir(None))
        .init_resource::<MuteRequest>()
        .add_systems(
            Update,
            (
                poll_engine_events,
                poll_system_voice,
                tick_playback,
                apply_mute,
            ),
        );
        app.finish();
        app.cleanup();

        let deadline = Instant::now() + Duration::from_secs(20);
        while !app.world().resource::<VoiceRuntime>().is_ready() && Instant::now() < deadline {
            app.update();
            sleep(Duration::from_millis(20));
        }
        let kind = app.world().resource::<VoiceRuntime>().engine_kind();
        println!("voice engine: {kind:?}");
        assert!(
            app.world().resource::<VoiceRuntime>().is_ready(),
            "voice engine did not become ready"
        );

        app.world_mut()
            .resource_mut::<VoiceRuntime>()
            .arbiter
            .submit(DEMO_NARRATION[0].text, CuePriority::Narration);
        let clip_deadline = Instant::now() + Duration::from_secs(10);
        while app.world().resource::<VoiceRuntime>().playback.is_none()
            && Instant::now() < clip_deadline
        {
            app.update();
            sleep(Duration::from_millis(16));
        }
        assert!(
            app.world().resource::<VoiceRuntime>().playback.is_some(),
            "the first cue never reached Bevy audio"
        );

        run_for(&mut app, Duration::from_millis(900));
        let position = sink_position(&mut app).expect("Bevy should have created an AudioSink");
        println!("first cue sink position: {position:?}");
        assert!(
            position > Duration::ZERO,
            "the audio sink never advanced, so nothing was really played"
        );

        app.world_mut().resource_mut::<MuteRequest>().0 = true;
        app.update();
        assert!(
            app.world().resource::<VoiceRuntime>().playback.is_none(),
            "muting must despawn the active audio entity immediately"
        );
        run_for(&mut app, Duration::from_millis(250));
        assert!(
            sink_position(&mut app).is_none(),
            "no audio sink may remain after mute"
        );
        println!("muted: playback entity removed, no sink remains");

        app.world_mut().resource_mut::<MuteRequest>().0 = true;
        app.update();
        assert!(!app.world().resource::<VoiceRuntime>().is_muted());

        app.world_mut()
            .resource_mut::<VoiceRuntime>()
            .arbiter
            .submit(DEMO_NARRATION[1].text, CuePriority::Narration);
        let clip_deadline = Instant::now() + Duration::from_secs(10);
        while app.world().resource::<VoiceRuntime>().playback.is_none()
            && Instant::now() < clip_deadline
        {
            app.update();
            sleep(Duration::from_millis(16));
        }
        let remaining = app
            .world()
            .resource::<VoiceRuntime>()
            .playback
            .as_ref()
            .expect("second cue should be playing")
            .remaining;
        run_for(&mut app, Duration::from_secs_f32(remaining + 0.4));
        assert!(!app.world().resource::<VoiceRuntime>().arbiter.is_speaking());
        println!("unmuted: second cue played and finished after {remaining:.2}s");
    }
}

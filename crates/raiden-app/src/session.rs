use std::path::{Path, PathBuf};

use bevy::prelude::*;
use raiden_domain::{GateError, SafetyGate};
use raiden_exercise::{DemoMode, ExerciseId};
use raiden_store::{
    CachedAvatar, LoadStatus, MAX_CACHED_AVATARS, SAFETY_POLICY_VERSION, SessionSnapshot,
    SessionStore, UiSettings, VoiceRate, VoiceSettings,
};
use raiden_voice::VoiceGates;

use crate::quick_start::QuickStart;
use crate::screens::Screen;

/// Default rest between two exercises of one training day, in seconds.
pub const INTER_EXERCISE_REST_DEFAULT: u16 = 90;
/// Smallest configurable inter-exercise rest.
pub const INTER_EXERCISE_REST_MIN: u16 = 60;
/// Largest configurable inter-exercise rest (matches the store's clamp).
pub const INTER_EXERCISE_REST_MAX: u16 = 600;
/// Stepper step for the inter-exercise rest.
pub const INTER_EXERCISE_REST_STEP: u16 = 15;

/// Bevy resource wrapper around the UI-independent store.
#[derive(Resource)]
pub struct SessionStoreResource(pub SessionStore);

/// Why the session file did not load as written.
///
/// The store already falls back to defaults and keeps a `.corrupt.bak`; this
/// resource only carries the user-visible reason into the settings centre so
/// the fallback is never silent.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConfigNotice {
    /// The file loaded, was missing (first launch) or defaults are expected.
    #[default]
    Ok,
    /// The file existed but could not be read.
    Unreadable,
    /// The file was not valid JSON or had invalid fields; it was moved aside.
    Corrupt,
    /// The file came from a newer schema version; it was moved aside.
    UnsupportedVersion,
}

impl ConfigNotice {
    /// Maps a store load status onto the settings notice.
    pub const fn from_status(status: LoadStatus) -> Self {
        match status {
            LoadStatus::Loaded | LoadStatus::Missing => Self::Ok,
            LoadStatus::Unreadable => Self::Unreadable,
            LoadStatus::Corrupt => Self::Corrupt,
            LoadStatus::UnsupportedVersion => Self::UnsupportedVersion,
        }
    }

    /// Whether the user should be told that defaults were restored.
    pub const fn is_problem(self) -> bool {
        !matches!(self, Self::Ok)
    }

    /// Gentle, non-technical explanation shown in the settings centre.
    pub const fn message(self) -> Option<&'static str> {
        match self {
            Self::Ok => None,
            Self::Unreadable => {
                Some("本地配置这次没能读取，已按默认值启动；修改任意设置会重新写入本机配置。")
            }
            Self::Corrupt => Some(
                "本地配置内容异常，已按默认值启动，原文件已留档为 .corrupt.bak；修改设置会写入新的配置。",
            ),
            Self::UnsupportedVersion => Some(
                "本地配置来自更新的版本，已按默认值启动并留档原文件；升级应用后可继续使用原配置。",
            ),
        }
    }
}

/// Read-only snapshot of the safety acknowledgement, for 「安全与关于」.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SafetyReview {
    /// Whether the user confirmed the gate at least once.
    pub acknowledged: bool,
    /// Policy version the user last acknowledged.
    pub acknowledged_version: u32,
    /// Policy version published by this build.
    pub policy_version: u32,
}

/// Read-only camera picture switches shared by the station and workout screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CameraViewSettings {
    /// Preview mirroring.
    pub mirror: bool,
    /// Draw detected keypoints over the preview.
    pub show_keypoints: bool,
    /// Draw the human station reference frame.
    pub show_reference_frame: bool,
    /// Show the FPS / latency line.
    pub show_debug_metrics: bool,
}

/// Runtime view of everything restored from and written to the local store.
///
/// The gate, quick-start parameters and the editable v1 settings partitions
/// are edited live; every other partition is carried through untouched so
/// saving never resets settings this build does not edit yet.
#[derive(Resource)]
pub struct AppSession {
    gate: SafetyGate,
    quick_start: QuickStart,
    partitions: SessionSnapshot,
}

impl AppSession {
    pub fn from_snapshot(mut snapshot: SessionSnapshot) -> Self {
        // The running build publishes its own policy version; a file written
        // by an older build must not keep its old number and skip the gate.
        snapshot.safety.policy_version = SAFETY_POLICY_VERSION;
        let acknowledged = snapshot.safety.covers_current_policy();
        let quick_start = QuickStart::from_training(ExerciseId::GobletSquat, snapshot.training);
        let mut session = Self {
            gate: SafetyGate::restored(acknowledged),
            quick_start,
            partitions: snapshot,
        };
        // Files written before #35 have no cache list. Seed it from the
        // persisted current role so an existing local character also appears
        // in the new library.
        if let Some(path) = session.selected_avatar()
            && !session
                .avatar_cache()
                .iter()
                .any(|entry| same_avatar_path(&entry.path, &path.display().to_string()))
        {
            session.remember_cached_avatar(&path);
        }
        session
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        let mut snapshot = self.partitions.clone();
        snapshot.safety.policy_version = SAFETY_POLICY_VERSION;
        snapshot.safety.acknowledged =
            self.gate.is_acknowledged() && self.partitions.safety.covers_current_policy();
        snapshot.training.sets = self.quick_start.sets();
        snapshot.training.target_reps = self.quick_start.target_reps();
        snapshot.training.rest_seconds = self.quick_start.rest_seconds();
        snapshot
    }

    pub fn gate(&self) -> SafetyGate {
        self.gate
    }

    /// Whether the one-time device check still has to be shown (#38).
    ///
    /// It is only considered *after* the gate passes; [`initial_screen`] and
    /// [`screen_after_gate`] are the only two places that consult it, so a
    /// stale safety acknowledgement can never be skipped by the wizard.
    pub fn needs_onboarding(&self) -> bool {
        self.partitions.onboarding.is_first_run()
    }

    /// Records that the device check was finished **or** skipped.
    ///
    /// The wizard is an orientation, not a gate: both exits write the same
    /// `onboarding.done` marker, so it never appears again unless the user
    /// restores factory defaults. Callers persist right after this.
    pub fn finish_onboarding(&mut self) {
        self.partitions.onboarding.done = true;
    }

    pub fn quick_start(&self) -> QuickStart {
        self.quick_start
    }

    /// Opening-demonstration strategy restored from `session.json`
    /// (`training.demo_mode`). The settings centre (#34) writes it and the
    /// demonstration programme/entry routing consume it.
    pub fn demo_mode(&self) -> DemoMode {
        self.partitions.training.demo_mode
    }

    /// Replaces the stored opening-demonstration strategy.
    pub fn set_demo_mode(&mut self, mode: DemoMode) {
        self.partitions.training.demo_mode = mode;
    }

    /// Where a workout starts: the demonstration screen, or straight to the
    /// station check when the stored strategy is 自动跳过.
    pub fn workout_entry_screen(&self) -> Screen {
        match self.demo_mode() {
            DemoMode::Full | DemoMode::Brief => Screen::Demonstration,
            DemoMode::Skip => Screen::StationCheck,
        }
    }

    /// Rest between two exercises of one training day, in seconds.
    pub fn inter_exercise_rest_seconds(&self) -> u16 {
        self.partitions.training.inter_exercise_rest_seconds
    }

    /// Moves the inter-exercise rest by `delta` steps and clamps it.
    pub fn adjust_inter_exercise_rest(&mut self, delta: i16) {
        let step = i32::from(INTER_EXERCISE_REST_STEP);
        let next = i32::from(self.partitions.training.inter_exercise_rest_seconds)
            + i32::from(delta) * step;
        self.partitions.training.inter_exercise_rest_seconds = next
            .clamp(
                i32::from(INTER_EXERCISE_REST_MIN),
                i32::from(INTER_EXERCISE_REST_MAX),
            )
            .try_into()
            .unwrap_or(INTER_EXERCISE_REST_DEFAULT);
    }

    /// The persisted 「当前角色」: the user's own `.glb`, or `None` for the
    /// built-in character. Shared with the settings-page character library
    /// (#35); the per-run cache is rebuilt from this path.
    pub fn selected_avatar(&self) -> Option<PathBuf> {
        self.partitions
            .avatar
            .selected_path
            .as_ref()
            .map(PathBuf::from)
    }

    /// Previously used local roles, newest first (#35).
    ///
    /// Entries only hold the user's own path plus display metadata; the model
    /// bytes are never copied into the repository or the insight list.
    pub fn avatar_cache(&self) -> &[CachedAvatar] {
        &self.partitions.avatar.cache
    }

    /// Whether `path` is the currently selected local role.
    pub fn current_avatar_is(&self, path: &str) -> bool {
        self.partitions
            .avatar
            .selected_path
            .as_deref()
            .is_some_and(|current| same_avatar_path(current, path))
    }

    /// Remembers the current character for the next launch.
    ///
    /// The cache file name is per run, so it is cleared here. A successful
    /// local choice also moves to the front of the cache list (#35); choosing
    /// the built-in character leaves that list untouched so previously used
    /// roles can still be switched back to.
    pub fn remember_avatar(&mut self, selected: Option<PathBuf>) {
        self.partitions.avatar.selected_path =
            selected.as_ref().map(|path| path.display().to_string());
        self.partitions.avatar.cached_file = None;
        if let Some(path) = selected {
            self.remember_cached_avatar(&path);
        }
    }

    /// Adds or refreshes one local role in the cache list, newest first.
    pub fn remember_cached_avatar(&mut self, path: &Path) {
        let entry = cached_avatar_entry(path);
        self.partitions
            .avatar
            .cache
            .retain(|cached| !same_avatar_path(&cached.path, &entry.path));
        self.partitions.avatar.cache.insert(0, entry);
        self.partitions.avatar.cache.truncate(MAX_CACHED_AVATARS);
    }

    /// Drops one entry from the cache list.
    ///
    /// The user's own file is never touched. When the removed entry was the
    /// current role, the selection falls back to the built-in character.
    /// Returns whether an entry was found.
    pub fn remove_cached_avatar(&mut self, path: &str) -> bool {
        let before = self.partitions.avatar.cache.len();
        self.partitions
            .avatar
            .cache
            .retain(|cached| !same_avatar_path(&cached.path, path));
        let removed = self.partitions.avatar.cache.len() != before;
        if removed && self.current_avatar_is(path) {
            self.partitions.avatar.selected_path = None;
            self.partitions.avatar.cached_file = None;
        }
        removed
    }

    /// Whether a locked station starts the 3-second countdown automatically.
    /// `false` is the manual-click mode (#26); the settings centre (#34)
    /// writes this switch.
    pub fn auto_countdown(&self) -> bool {
        self.partitions.training.auto_countdown
    }

    /// Replaces the automatic-countdown switch.
    pub fn set_auto_countdown(&mut self, enabled: bool) {
        self.partitions.training.auto_countdown = enabled;
    }

    /// Mirror the camera preview left-to-right. Defaults to `true` (#26).
    pub fn camera_mirror(&self) -> bool {
        self.partitions.camera.mirror
    }

    /// Replaces the preview mirroring switch (#36).
    pub fn set_camera_mirror(&mut self, mirror: bool) {
        self.partitions.camera.mirror = mirror;
    }

    /// Persisted camera id (`None` = system default).
    pub fn camera_device_id(&self) -> Option<&str> {
        self.partitions.camera.device_id.as_deref()
    }

    /// Remembers the selected camera. An empty/whitespace id clears the choice
    /// and restores the system default.
    pub fn set_camera_device_id(&mut self, device_id: Option<String>) {
        self.partitions.camera.device_id = device_id
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty());
    }

    /// Draw detected keypoints over the station preview (#36, off by default).
    pub fn show_keypoints(&self) -> bool {
        self.partitions.camera.show_keypoints
    }

    /// Replaces the skeleton-keypoint switch.
    pub fn set_show_keypoints(&mut self, show: bool) {
        self.partitions.camera.show_keypoints = show;
    }

    /// Draw the human station reference frame (#36, on by default).
    pub fn show_reference_frame(&self) -> bool {
        self.partitions.camera.show_reference_frame
    }

    /// Replaces the station-reference-frame switch.
    pub fn set_show_reference_frame(&mut self, show: bool) {
        self.partitions.camera.show_reference_frame = show;
    }

    /// The one snapshot consumed by the station and workout screens, so the
    /// settings page and every picture always read the same values (#36).
    pub fn camera_view_settings(&self) -> CameraViewSettings {
        let camera = &self.partitions.camera;
        CameraViewSettings {
            mirror: camera.mirror,
            show_keypoints: camera.show_keypoints,
            show_reference_frame: camera.show_reference_frame,
            show_debug_metrics: camera.show_debug_metrics,
        }
    }

    /// Default state of the 3D rhythm companion window
    /// (`training.companion_window`, on by default). #27 reads it; the
    /// settings centre (#34) writes the persisted default.
    pub fn companion_window(&self) -> bool {
        self.partitions.training.companion_window
    }

    /// Replaces the 3D companion-window default.
    pub fn set_companion_window(&mut self, enabled: bool) {
        self.partitions.training.companion_window = enabled;
    }

    /// UI switches restored from `session.json` (`ui` partition).
    pub fn ui_settings(&self) -> UiSettings {
        self.partitions.ui
    }

    /// Whether the window should start in fullscreen.
    pub fn fullscreen(&self) -> bool {
        self.partitions.ui.fullscreen
    }

    /// Toggles the window/fullscreen preference.
    pub fn toggle_fullscreen(&mut self) {
        self.partitions.ui.fullscreen = !self.partitions.ui.fullscreen;
    }

    /// Whether entering the immersive workout flow switches to fullscreen.
    pub fn fullscreen_on_workout(&self) -> bool {
        self.partitions.ui.fullscreen_on_workout
    }

    /// Replaces the 「进入运动自动全屏」 switch.
    pub fn set_fullscreen_on_workout(&mut self, enabled: bool) {
        self.partitions.ui.fullscreen_on_workout = enabled;
    }

    /// Whether the far-reading large-text mode is on.
    pub fn large_text(&self) -> bool {
        self.partitions.ui.large_text
    }

    /// Replaces the far-reading large-text switch.
    pub fn set_large_text(&mut self, enabled: bool) {
        self.partitions.ui.large_text = enabled;
    }

    /// Read-only view of the acknowledgement shown in 「安全与关于」.
    /// Reading it never changes any acknowledgement field.
    pub fn safety_review(&self) -> SafetyReview {
        SafetyReview {
            acknowledged: self.partitions.safety.acknowledged,
            acknowledged_version: self.partitions.safety.acknowledged_version,
            policy_version: self.partitions.safety.policy_version,
        }
    }

    /// Voice-coach settings restored from `session.json` (`voice` partition).
    ///
    /// The settings page edits this partition; [`crate::voice::VoiceRuntime`]
    /// consumes the same snapshot so persisted values and live speech cannot
    /// drift apart (#37).
    pub fn voice_settings(&self) -> VoiceSettings {
        self.partitions.voice.clone()
    }

    /// Whether the voice coach is globally muted.
    pub fn voice_muted(&self) -> bool {
        self.partitions.voice.muted
    }

    /// Replaces the global mute switch. Muting also stops the current
    /// utterance through [`crate::voice::VoiceRuntime`].
    pub fn set_voice_muted(&mut self, muted: bool) {
        self.partitions.voice.muted = muted;
    }

    /// Playback volume in `0.0..=1.0`.
    pub fn voice_volume(&self) -> f32 {
        self.partitions.voice.volume
    }

    /// Replaces the playback volume, clamped into the supported range.
    pub fn set_voice_volume(&mut self, volume: f32) {
        self.partitions.voice.volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            VoiceSettings::default().volume
        };
    }

    /// Speaking-rate tier (`慢 / 标准 / 略快`).
    pub fn voice_rate(&self) -> VoiceRate {
        self.partitions.voice.rate
    }

    /// Replaces the speaking-rate tier.
    pub fn set_voice_rate(&mut self, rate: VoiceRate) {
        self.partitions.voice.rate = rate;
    }

    /// The four independent category switches, in the arbiter's vocabulary.
    pub fn voice_gates(&self) -> VoiceGates {
        let voice = &self.partitions.voice;
        VoiceGates {
            demo_narration: voice.demo_voice,
            live_cue: voice.live_cue_voice,
            rep_count: voice.rep_count_voice,
            rest_reminder: voice.rest_voice,
        }
    }

    /// Replaces all four category switches at once (the settings page toggles
    /// one at a time via [`VoiceGates::with`]).
    pub fn set_voice_gates(&mut self, gates: VoiceGates) {
        let voice = &mut self.partitions.voice;
        voice.demo_voice = gates.demo_narration;
        voice.live_cue_voice = gates.live_cue;
        voice.rep_count_voice = gates.rep_count;
        voice.rest_voice = gates.rest_reminder;
    }

    /// The local VITS model directory chosen in the settings page, if any.
    pub fn vits_dir(&self) -> Option<&str> {
        self.partitions.voice.vits_dir.as_deref()
    }

    /// Remembers (or clears with `None`) the local VITS model directory.
    /// Empty or whitespace-only paths clear the choice.
    pub fn set_vits_dir(&mut self, dir: Option<String>) {
        self.partitions.voice.vits_dir = dir
            .map(|dir| dir.trim().to_string())
            .filter(|dir| !dir.is_empty());
    }

    /// Whether the FPS / latency debug line is shown
    /// (`camera.show_debug_metrics`, off by default). Hidden unless the user
    /// turns it on in the settings centre (#34/#36).
    pub fn show_debug_metrics(&self) -> bool {
        self.partitions.camera.show_debug_metrics
    }

    /// Replaces the debug performance line switch.
    pub fn set_show_debug_metrics(&mut self, show: bool) {
        self.partitions.camera.show_debug_metrics = show;
    }

    /// The most recently practiced exercise becomes the quick-start default.
    /// The target is reclamped into that exercise's safe range.
    pub fn remember_last_exercise(&mut self, exercise: ExerciseId) {
        self.quick_start = self.quick_start.with_exercise(exercise);
    }

    pub fn select_exercise(&mut self, exercise: ExerciseId) {
        self.quick_start = self.quick_start.with_exercise(exercise);
    }

    /// Selects a local custom exercise with its `exercise.json` default sets
    /// and target reps, keeping the current rest preference.
    pub fn select_exercise_defaults(&mut self, exercise: ExerciseId, sets: u8, target_reps: u8) {
        self.quick_start =
            QuickStart::new(exercise, sets, target_reps, self.quick_start.rest_seconds());
    }

    pub fn toggle_confirmation(&mut self) {
        self.gate
            .set_confirmation_checked(!self.gate.is_confirmation_checked());
    }

    pub fn confirm_safety_gate(&mut self) -> Result<(), GateError> {
        self.gate.confirm()?;
        // The user just acknowledged the currently published policy.
        self.partitions.safety.acknowledged = true;
        self.partitions.safety.policy_version = SAFETY_POLICY_VERSION;
        self.partitions.safety.acknowledged_version = SAFETY_POLICY_VERSION;
        Ok(())
    }

    pub fn adjust_sets(&mut self, delta: i16) {
        self.quick_start = self.quick_start.adjust_sets(delta);
    }

    pub fn adjust_target_reps(&mut self, delta: i16) {
        self.quick_start = self.quick_start.adjust_target_reps(delta);
    }

    pub fn adjust_rest_seconds(&mut self, delta: i16) {
        self.quick_start = self.quick_start.adjust_rest_seconds(delta);
    }

    /// Whether the previous acknowledgement is behind the current policy and
    /// the gate must be shown again.
    pub fn needs_reacknowledgement(&self) -> bool {
        self.partitions.safety.acknowledged && !self.partitions.safety.covers_current_policy()
    }

    pub fn can_start_workout(&self) -> bool {
        self.gate.can_start_workout() && self.partitions.safety.covers_current_policy()
    }
}

/// Compares two stored avatar paths the way Windows does (case-insensitive)
/// while staying deterministic on every platform.
pub fn same_avatar_path(left: &str, right: &str) -> bool {
    left.trim().to_lowercase() == right.trim().to_lowercase()
}

fn cached_avatar_entry(path: &Path) -> CachedAvatar {
    let display = path.display().to_string();
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| display.clone());
    let size_bytes = std::fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    CachedAvatar {
        path: display,
        name,
        size_bytes,
    }
}

/// Feedback shown on the home screen after a write attempt.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SaveStatus {
    #[default]
    Idle,
    Saved,
    Failed,
}

impl SaveStatus {
    pub const fn message(self) -> &'static str {
        match self {
            Self::Idle => "设置会在修改后自动保存到本机",
            Self::Saved => "设置已保存到本机",
            Self::Failed => "设置保存失败，本次修改仅在当前运行中生效",
        }
    }
}

/// Writes the current session, turning I/O failure into a visible status
/// instead of a crash or a panic in an observer.
pub fn persist(session: &AppSession, store: &SessionStoreResource, status: &mut SaveStatus) {
    let store = &store.0;
    match store.save(&session.snapshot()) {
        Ok(()) => *status = SaveStatus::Saved,
        Err(error) => {
            warn!("无法保存本地会话：{error}");
            *status = SaveStatus::Failed;
        }
    }
}

/// The screen shown immediately after startup.
///
/// Order matters: the gate first (including a stale acknowledgement that must
/// be confirmed again), then the one-time device check, then the shell.
pub fn initial_screen(session: &AppSession) -> Screen {
    if !session.can_start_workout() {
        Screen::SafetyGate
    } else if session.needs_onboarding() {
        Screen::Onboarding
    } else {
        Screen::Home
    }
}

/// The destination of a successful gate confirmation: the device check on a
/// first pass, the shell for a returning user (including a re-acknowledgement
/// after a policy bump).
pub fn screen_after_gate(session: &AppSession) -> Screen {
    if session.needs_onboarding() {
        Screen::Onboarding
    } else {
        Screen::Home
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_domain::WorkoutPreferences;
    use raiden_store::SafetySettings;
    use tempfile::tempdir;

    fn snapshot_with_version(acknowledged_version: u32) -> SessionSnapshot {
        SessionSnapshot {
            safety: SafetySettings {
                acknowledged: true,
                acknowledged_version,
                policy_version: SAFETY_POLICY_VERSION,
            },
            ..SessionSnapshot::default()
        }
    }

    #[test]
    fn a_fresh_snapshot_opens_the_safety_gate() {
        let session = AppSession::from_snapshot(SessionSnapshot::default());
        assert_eq!(initial_screen(&session), Screen::SafetyGate);
        assert!(!session.can_start_workout());
        assert!(!session.needs_reacknowledgement());
    }

    #[test]
    fn a_first_run_confirmation_opens_the_device_check_before_the_shell() {
        let session =
            AppSession::from_snapshot(SessionSnapshot::new(true, WorkoutPreferences::default()));
        assert!(session.can_start_workout());
        assert!(session.needs_onboarding(), "no marker yet");
        assert_eq!(initial_screen(&session), Screen::Onboarding);
        assert_eq!(screen_after_gate(&session), Screen::Onboarding);
        assert!(!session.needs_reacknowledgement());
    }

    fn returning_snapshot() -> SessionSnapshot {
        let mut snapshot = SessionSnapshot::new(true, WorkoutPreferences::default());
        snapshot.onboarding.done = true;
        snapshot
    }

    #[test]
    fn a_returning_user_with_the_marker_goes_straight_home() {
        let session = AppSession::from_snapshot(returning_snapshot());
        assert!(!session.needs_onboarding());
        assert_eq!(initial_screen(&session), Screen::Home);
        assert_eq!(screen_after_gate(&session), Screen::Home);
    }

    #[test]
    fn finishing_the_device_check_opens_the_shell_and_survives_a_store_rebuild() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        let store = SessionStore::new(&path);

        let mut session =
            AppSession::from_snapshot(SessionSnapshot::new(true, WorkoutPreferences::default()));
        assert_eq!(initial_screen(&session), Screen::Onboarding);
        session.finish_onboarding();
        let mut status = SaveStatus::Idle;
        persist(&session, &SessionStoreResource(store.clone()), &mut status);
        assert_eq!(status, SaveStatus::Saved);
        assert_eq!(initial_screen(&session), Screen::Home);

        let restarted = AppSession::from_snapshot(SessionStore::new(&path).load().session);
        assert!(!restarted.needs_onboarding());
        assert_eq!(initial_screen(&restarted), Screen::Home);
    }

    #[test]
    fn skipping_the_device_check_writes_the_same_marker() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        let store = SessionStore::new(&path);

        // 「稍后跳过」 calls the same `finish_onboarding` as the last step.
        let mut session =
            AppSession::from_snapshot(SessionSnapshot::new(true, WorkoutPreferences::default()));
        session.finish_onboarding();
        let mut status = SaveStatus::Idle;
        persist(&session, &SessionStoreResource(store.clone()), &mut status);

        let restarted = AppSession::from_snapshot(SessionStore::new(&path).load().session);
        assert!(!restarted.needs_onboarding());
        assert_eq!(initial_screen(&restarted), Screen::Home);
    }

    #[test]
    fn a_stale_acknowledgement_still_shows_the_gate_before_the_device_check() {
        let session = AppSession::from_snapshot(snapshot_with_version(0));
        assert!(session.needs_onboarding(), "the wizard is still pending");
        assert_eq!(
            initial_screen(&session),
            Screen::SafetyGate,
            "the gate wins over a pending device check"
        );

        // After re-confirming, an existing marker means no second wizard.
        let mut returning = snapshot_with_version(0);
        returning.onboarding.done = true;
        let mut session = AppSession::from_snapshot(returning);
        session.toggle_confirmation();
        session.confirm_safety_gate().unwrap();
        assert_eq!(screen_after_gate(&session), Screen::Home);
    }

    #[test]
    fn an_acknowledgement_behind_the_policy_requires_the_gate_again() {
        let session = AppSession::from_snapshot(snapshot_with_version(0));
        assert_eq!(initial_screen(&session), Screen::SafetyGate);
        assert!(!session.can_start_workout());
        assert!(session.needs_reacknowledgement());
    }

    #[test]
    fn reacknowledging_records_the_current_version_then_runs_the_device_check() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        let store = SessionStore::new(&path);
        store.save(&snapshot_with_version(0)).unwrap();

        let mut session = AppSession::from_snapshot(store.load().session);
        assert!(session.needs_reacknowledgement());

        session.toggle_confirmation();
        session.confirm_safety_gate().unwrap();
        let mut status = SaveStatus::Idle;
        persist(&session, &SessionStoreResource(store.clone()), &mut status);
        assert_eq!(status, SaveStatus::Saved);
        assert_eq!(
            screen_after_gate(&session),
            Screen::Onboarding,
            "a freshly re-confirmed install still gets the one-time device check"
        );

        session.finish_onboarding();
        persist(&session, &SessionStoreResource(store.clone()), &mut status);
        assert_eq!(initial_screen(&session), Screen::Home);

        let restarted = AppSession::from_snapshot(SessionStore::new(&path).load().session);
        assert_eq!(initial_screen(&restarted), Screen::Home);
        assert!(!restarted.needs_reacknowledgement());
        assert!(!restarted.needs_onboarding());
    }

    #[test]
    fn acknowledging_without_ticking_the_box_is_refused() {
        let mut session = AppSession::from_snapshot(snapshot_with_version(0));
        assert!(session.confirm_safety_gate().is_err());
        assert_eq!(initial_screen(&session), Screen::SafetyGate);
    }

    #[test]
    fn acknowledgement_and_adjusted_quick_start_survive_a_restart() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("raiden-health/session.json");

        {
            let store = SessionStore::new(&path);
            let mut session = AppSession::from_snapshot(SessionSnapshot::default());

            session.toggle_confirmation();
            session.confirm_safety_gate().unwrap();
            session.finish_onboarding();
            session.adjust_sets(1);
            session.adjust_target_reps(2);
            session.adjust_rest_seconds(30);

            store.save(&session.snapshot()).unwrap();
        }

        let store = SessionStore::new(&path);
        let restarted_snapshot = store.load().session;
        let restarted = AppSession::from_snapshot(restarted_snapshot.clone());

        assert_eq!(initial_screen(&restarted), Screen::Home);
        assert!(restarted.can_start_workout());
        assert_eq!(restarted.quick_start().sets(), 4);
        assert_eq!(restarted.quick_start().target_reps(), 12);
        assert_eq!(restarted.quick_start().rest_seconds(), 90);
        assert!(restarted_snapshot.safety.acknowledged);
        assert_eq!(
            restarted_snapshot.safety.acknowledged_version, SAFETY_POLICY_VERSION,
            "confirming records the published policy version"
        );
    }

    #[test]
    fn the_station_settings_are_read_from_the_training_and_camera_partitions() {
        let mut snapshot = SessionSnapshot::new(true, WorkoutPreferences::default());
        assert!(AppSession::from_snapshot(snapshot.clone()).auto_countdown());
        assert!(AppSession::from_snapshot(snapshot.clone()).camera_mirror());

        snapshot.training.auto_countdown = false;
        snapshot.camera.mirror = false;
        let session = AppSession::from_snapshot(snapshot);
        assert!(!session.auto_countdown());
        assert!(!session.camera_mirror());
    }

    #[test]
    fn the_companion_and_debug_line_defaults_come_from_the_stored_settings() {
        // Acceptance #27: the companion window is on by default and the
        // FPS/latency line is hidden by default; both are read-only here and
        // edited by the settings centre (#34).
        let defaults = SessionSnapshot::new(true, WorkoutPreferences::default());
        let session = AppSession::from_snapshot(defaults.clone());
        assert!(session.companion_window());
        assert!(!session.show_debug_metrics());

        let mut configured = defaults;
        configured.training.companion_window = false;
        configured.camera.show_debug_metrics = true;
        let session = AppSession::from_snapshot(configured);
        assert!(!session.companion_window());
        assert!(session.show_debug_metrics());
    }

    #[test]
    fn the_last_practiced_exercise_becomes_the_quick_start_default() {
        let mut session =
            AppSession::from_snapshot(SessionSnapshot::new(true, WorkoutPreferences::default()));
        assert_eq!(session.quick_start().exercise(), ExerciseId::GobletSquat);
        session.remember_last_exercise(ExerciseId::BicepsCurl);
        assert_eq!(session.quick_start().exercise(), ExerciseId::BicepsCurl);
        assert_eq!(session.quick_start().target_reps(), 10);
    }

    #[test]
    fn untouched_partitions_pass_through_a_save_unchanged() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        let store = SessionStore::new(&path);
        let mut original = SessionSnapshot::default();
        original.camera.mirror = false;
        original.voice.volume = 0.25;
        original.ui.large_text = true;
        store.save(&original).unwrap();

        let mut session = AppSession::from_snapshot(store.load().session);
        session.adjust_target_reps(1);
        store.save(&session.snapshot()).unwrap();

        let reloaded = store.load().session;
        assert!(!reloaded.camera.mirror);
        assert_eq!(reloaded.voice.volume, 0.25);
        assert!(reloaded.ui.large_text);
        assert_eq!(reloaded.training.target_reps, 11);
    }

    fn snapshot_with_demo_mode(mode: DemoMode) -> SessionSnapshot {
        let mut snapshot = SessionSnapshot::new(true, WorkoutPreferences::default());
        snapshot.training.demo_mode = mode;
        snapshot
    }

    #[test]
    fn the_stored_demo_strategy_drives_the_workout_entry_screen() {
        // 自动跳过 goes straight to the station check; full and brief both
        // open the demonstration page.
        let skip = AppSession::from_snapshot(snapshot_with_demo_mode(DemoMode::Skip));
        assert_eq!(skip.demo_mode(), DemoMode::Skip);
        assert_eq!(skip.workout_entry_screen(), Screen::StationCheck);

        for (mode, expected) in [
            (DemoMode::Full, Screen::Demonstration),
            (DemoMode::Brief, Screen::Demonstration),
        ] {
            let session = AppSession::from_snapshot(snapshot_with_demo_mode(mode));
            assert_eq!(session.demo_mode(), mode);
            assert_eq!(session.workout_entry_screen(), expected);
        }
    }

    #[test]
    fn the_selected_avatar_survives_a_restart() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        let coach = directory.path().join("coach.glb");
        std::fs::write(&coach, b"user model placeholder").unwrap();

        {
            let store = SessionStore::new(&path);
            let mut session = AppSession::from_snapshot(SessionSnapshot::new(
                true,
                WorkoutPreferences::default(),
            ));
            assert_eq!(session.selected_avatar(), None);
            session.remember_avatar(Some(coach.clone()));
            store.save(&session.snapshot()).unwrap();
        }

        let restarted = AppSession::from_snapshot(SessionStore::new(&path).load().session);
        assert_eq!(restarted.selected_avatar(), Some(coach.clone()));
        assert_eq!(restarted.avatar_cache().len(), 1);
        assert_eq!(
            restarted.avatar_cache()[0].path,
            coach.display().to_string()
        );
    }

    #[test]
    fn the_cache_list_keeps_the_newest_role_first_and_drops_stale_paths() {
        let directory = tempdir().unwrap();
        let first = directory.path().join("first.glb");
        let second = directory.path().join("second.glb");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let mut session = acknowledged_session();

        session.remember_avatar(Some(first.clone()));
        session.remember_avatar(Some(second.clone()));
        session.remember_avatar(Some(first.clone()));

        assert_eq!(session.avatar_cache().len(), 2);
        assert_eq!(session.avatar_cache()[0].path, first.display().to_string());
        assert_eq!(session.avatar_cache()[1].path, second.display().to_string());

        assert!(session.remove_cached_avatar(&second.display().to_string()));
        assert_eq!(session.avatar_cache().len(), 1);
        assert_eq!(
            session.selected_avatar().as_deref(),
            Some(first.as_path()),
            "removing a non-current entry keeps the current role"
        );
        assert!(!session.remove_cached_avatar("C:\\models\\not-there.glb"));
    }

    #[test]
    fn removing_the_current_cache_entry_returns_to_the_builtin() {
        let directory = tempdir().unwrap();
        let coach = directory.path().join("coach.glb");
        std::fs::write(&coach, b"coach").unwrap();
        let mut session = acknowledged_session();
        session.remember_avatar(Some(coach.clone()));

        assert!(session.remove_cached_avatar(&coach.display().to_string()));

        assert_eq!(session.selected_avatar(), None);
        assert!(session.avatar_cache().is_empty());
        assert!(coach.exists(), "the user's own file is untouched");
    }

    #[test]
    fn restoring_the_builtin_clears_the_choice_but_keeps_the_cache_list() {
        let directory = tempdir().unwrap();
        let coach = directory.path().join("coach.glb");
        std::fs::write(&coach, b"coach").unwrap();
        let mut session = acknowledged_session();
        session.remember_avatar(Some(coach.clone()));

        session.remember_avatar(None);

        assert_eq!(session.selected_avatar(), None);
        assert_eq!(session.avatar_cache().len(), 1);
    }

    #[test]
    fn an_existing_selected_role_is_seeded_into_the_cache_list_on_first_load() {
        // #29 wrote `avatar.selected_path` without a cache list; #35 upgrades
        // that file in memory so the role also appears in the new library.
        let directory = tempdir().unwrap();
        let coach = directory.path().join("legacy-coach.glb");
        std::fs::write(&coach, b"legacy").unwrap();
        let mut snapshot = SessionSnapshot::new(true, WorkoutPreferences::default());
        snapshot.avatar.selected_path = Some(coach.display().to_string());

        let session = AppSession::from_snapshot(snapshot);

        assert_eq!(session.selected_avatar().as_deref(), Some(coach.as_path()));
        assert_eq!(session.avatar_cache().len(), 1);
        assert_eq!(session.avatar_cache()[0].path, coach.display().to_string());
    }

    #[test]
    fn restoring_the_builtin_character_clears_the_stored_path() {
        let directory = tempdir().unwrap();
        let store = SessionStore::new(directory.path().join("session.json"));
        let mut snapshot = SessionSnapshot::new(true, WorkoutPreferences::default());
        snapshot.avatar.selected_path = Some("C:\\models\\coach.glb".to_string());
        snapshot.avatar.cached_file = Some("avatar-1-1.glb".to_string());
        store.save(&snapshot).unwrap();

        let mut session = AppSession::from_snapshot(store.load().session);
        assert_eq!(
            session.selected_avatar(),
            Some(std::path::PathBuf::from("C:\\models\\coach.glb"))
        );
        session.remember_avatar(None);
        store.save(&session.snapshot()).unwrap();

        let reloaded = store.load().session;
        assert_eq!(reloaded.avatar.selected_path, None);
        assert_eq!(
            reloaded.avatar.cached_file, None,
            "per-run cache names are not persisted"
        );
    }

    fn acknowledged_session() -> AppSession {
        AppSession::from_snapshot(SessionSnapshot::new(true, WorkoutPreferences::default()))
    }

    #[test]
    fn training_number_preferences_survive_a_restart() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        {
            let store = SessionStore::new(&path);
            let mut session = acknowledged_session();
            session.adjust_sets(2);
            session.adjust_target_reps(2);
            session.adjust_rest_seconds(30);
            session.adjust_inter_exercise_rest(4);
            store.save(&session.snapshot()).unwrap();
        }

        let restarted = AppSession::from_snapshot(SessionStore::new(&path).load().session);
        assert_eq!(restarted.quick_start().sets(), 5);
        assert_eq!(restarted.quick_start().target_reps(), 12);
        assert_eq!(restarted.quick_start().rest_seconds(), 90);
        assert_eq!(restarted.inter_exercise_rest_seconds(), 150);
    }

    #[test]
    fn training_switches_and_demo_strategy_survive_a_restart() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        {
            let store = SessionStore::new(&path);
            let mut session = acknowledged_session();
            session.set_demo_mode(DemoMode::Brief);
            session.set_auto_countdown(false);
            session.set_companion_window(false);
            store.save(&session.snapshot()).unwrap();
        }

        let restarted = AppSession::from_snapshot(SessionStore::new(&path).load().session);
        assert_eq!(restarted.demo_mode(), DemoMode::Brief);
        assert!(!restarted.auto_countdown());
        assert!(!restarted.companion_window());
    }

    #[test]
    fn interface_preferences_survive_a_restart() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        {
            let store = SessionStore::new(&path);
            let mut session = acknowledged_session();
            session.toggle_fullscreen();
            session.set_fullscreen_on_workout(false);
            session.set_large_text(true);
            store.save(&session.snapshot()).unwrap();
        }

        let restarted = AppSession::from_snapshot(SessionStore::new(&path).load().session);
        assert!(restarted.fullscreen());
        assert!(!restarted.fullscreen_on_workout());
        assert!(restarted.large_text());
        assert_eq!(
            restarted.ui_settings(),
            UiSettings {
                fullscreen: true,
                fullscreen_on_workout: false,
                large_text: true,
            }
        );
    }

    #[test]
    fn the_inter_exercise_rest_clamps_to_the_supported_range() {
        let mut session = acknowledged_session();
        assert_eq!(session.inter_exercise_rest_seconds(), 90);
        session.adjust_inter_exercise_rest(i16::MAX);
        assert_eq!(session.inter_exercise_rest_seconds(), 600);
        session.adjust_inter_exercise_rest(i16::MIN);
        assert_eq!(session.inter_exercise_rest_seconds(), 60);
    }

    #[test]
    fn the_next_flow_starts_from_the_changed_preferences() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        let store = SessionStore::new(&path);

        let mut session = acknowledged_session();
        session.adjust_sets(2);
        session.adjust_target_reps(2);
        session.adjust_rest_seconds(30);
        session.set_demo_mode(DemoMode::Skip);
        session.set_auto_countdown(false);
        session.set_companion_window(false);
        store.save(&session.snapshot()).unwrap();

        let restarted = AppSession::from_snapshot(SessionStore::new(&path).load().session);
        // Acceptance #34: the changed defaults are consumed by the next
        // `raiden-flow` session rather than merely stored.
        let mut workout = crate::workout::WorkoutState::default();
        workout.begin_quick_start_with(restarted.quick_start(), restarted.auto_countdown());
        assert_eq!(workout.total_sets(), 5);
        assert_eq!(workout.target_reps(), 12);
        assert_eq!(workout.rest_seconds(), 90);
        assert!(!workout.auto_countdown());
        assert_eq!(
            restarted.workout_entry_screen(),
            Screen::StationCheck,
            "自动跳过 skips the opening demonstration"
        );
        assert!(!restarted.companion_window());

        // Manual countdown mode starts the set as soon as the station locks;
        // automatic mode would stop in the countdown stage instead.
        workout.finish_demonstration();
        workout.mark_station_ready();
        assert_eq!(workout.stage(), Some(raiden_flow::Stage::Training));
    }

    #[test]
    fn reviewing_the_safety_clauses_never_changes_the_acknowledgement() {
        let mut session = AppSession::from_snapshot(snapshot_with_version(0));
        let before = session.safety_review();
        assert!(before.acknowledged);
        assert_eq!(before.acknowledged_version, 0);
        assert_eq!(before.policy_version, SAFETY_POLICY_VERSION);

        // Both the settings page and any direct read use this same accessor.
        let reviewed = session.safety_review();
        assert_eq!(reviewed, before);
        assert_eq!(session.safety_review(), before);

        // Confirming is the only operation that advances the version.
        session.toggle_confirmation();
        session.confirm_safety_gate().unwrap();
        assert_eq!(
            session.safety_review().acknowledged_version,
            SAFETY_POLICY_VERSION
        );
    }

    #[test]
    fn a_corrupt_file_falls_back_to_defaults_with_a_visible_notice() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        std::fs::write(&path, b"{ this is not json").unwrap();
        let outcome = SessionStore::new(&path).load();

        assert_eq!(outcome.status, LoadStatus::Corrupt);
        let session = AppSession::from_snapshot(outcome.session);
        assert_eq!(session.quick_start().sets(), 3);
        assert_eq!(session.quick_start().target_reps(), 10);
        assert_eq!(session.quick_start().rest_seconds(), 60);
        assert_eq!(session.inter_exercise_rest_seconds(), 90);
        assert_eq!(session.demo_mode(), DemoMode::Full);
        assert!(session.auto_countdown());
        assert!(session.companion_window());
        assert_eq!(session.safety_review().acknowledged_version, 0);
        assert!(
            session.needs_onboarding(),
            "a fallback to defaults is a first run again"
        );

        let notice = ConfigNotice::from_status(outcome.status);
        assert!(notice.is_problem());
        assert!(notice.message().unwrap().contains(".corrupt.bak"));
        assert!(!ConfigNotice::from_status(LoadStatus::Loaded).is_problem());
        assert!(!ConfigNotice::from_status(LoadStatus::Missing).is_problem());
    }
}

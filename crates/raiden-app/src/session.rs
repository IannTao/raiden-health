use std::path::PathBuf;

use bevy::prelude::*;
use raiden_domain::{GateError, SafetyGate};
use raiden_exercise::{DemoMode, ExerciseId};
use raiden_store::{SAFETY_POLICY_VERSION, SessionSnapshot, SessionStore};

use crate::quick_start::QuickStart;
use crate::screens::Screen;

/// Bevy resource wrapper around the UI-independent store.
#[derive(Resource)]
pub struct SessionStoreResource(pub SessionStore);

/// Runtime view of everything restored from and written to the local store.
///
/// The gate and the quick-start parameters are edited live; the rest of the v2
/// partitions (camera/voice/avatar/ui and the remaining training switches) are
/// carried through untouched so saving never resets settings this build does
/// not edit yet.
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
        Self {
            gate: SafetyGate::restored(acknowledged),
            quick_start,
            partitions: snapshot,
        }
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

    pub fn quick_start(&self) -> QuickStart {
        self.quick_start
    }

    /// Opening-demonstration strategy restored from `session.json`
    /// (`training.demo_mode`). This build only reads it; the settings centre
    /// (#34) is where the user changes it.
    pub fn demo_mode(&self) -> DemoMode {
        self.partitions.training.demo_mode
    }

    /// Where a workout starts: the demonstration screen, or straight to the
    /// station check when the stored strategy is 自动跳过.
    pub fn workout_entry_screen(&self) -> Screen {
        match self.demo_mode() {
            DemoMode::Full | DemoMode::Brief => Screen::Demonstration,
            DemoMode::Skip => Screen::StationCheck,
        }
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

    /// Remembers the current character for the next launch.
    ///
    /// The cache file name is per run, so it is cleared here; the character
    /// library (#35) owns cache management.
    pub fn remember_avatar(&mut self, selected: Option<PathBuf>) {
        self.partitions.avatar.selected_path = selected.map(|path| path.display().to_string());
        self.partitions.avatar.cached_file = None;
    }

    /// Whether a locked station starts the 3-second countdown automatically.
    /// `false` is the manual-click mode (#26); the settings screen that edits
    /// this switch belongs to #34.
    pub fn auto_countdown(&self) -> bool {
        self.partitions.training.auto_countdown
    }

    /// Mirror the camera preview left-to-right. Defaults to `true` (#26).
    pub fn camera_mirror(&self) -> bool {
        self.partitions.camera.mirror
    }

    /// Default state of the 3D rhythm companion window
    /// (`training.companion_window`, on by default). #27 reads it; the
    /// settings centre (#34) is where the user changes the stored default.
    pub fn companion_window(&self) -> bool {
        self.partitions.training.companion_window
    }

    /// Whether the FPS / latency debug line is shown
    /// (`camera.show_debug_metrics`, off by default). Hidden unless the user
    /// turns it on in the settings centre (#34).
    pub fn show_debug_metrics(&self) -> bool {
        self.partitions.camera.show_debug_metrics
    }

    /// The most recently practiced exercise becomes the quick-start default.
    /// The target is reclamped into that exercise's safe range.
    pub fn remember_last_exercise(&mut self, exercise: ExerciseId) {
        self.quick_start = self.quick_start.with_exercise(exercise);
    }

    pub fn select_exercise(&mut self, exercise: ExerciseId) {
        self.quick_start = self.quick_start.with_exercise(exercise);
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
pub fn initial_screen(session: &AppSession) -> Screen {
    if session.can_start_workout() {
        Screen::Home
    } else {
        Screen::SafetyGate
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
    fn a_restored_acknowledgement_opens_the_home_screen() {
        let session =
            AppSession::from_snapshot(SessionSnapshot::new(true, WorkoutPreferences::default()));
        assert_eq!(initial_screen(&session), Screen::Home);
        assert!(session.can_start_workout());
        assert!(!session.needs_reacknowledgement());
    }

    #[test]
    fn an_acknowledgement_behind_the_policy_requires_the_gate_again() {
        let session = AppSession::from_snapshot(snapshot_with_version(0));
        assert_eq!(initial_screen(&session), Screen::SafetyGate);
        assert!(!session.can_start_workout());
        assert!(session.needs_reacknowledgement());
    }

    #[test]
    fn reacknowledging_records_the_current_version_and_opens_the_home_screen() {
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
        assert_eq!(initial_screen(&session), Screen::Home);

        let restarted = AppSession::from_snapshot(SessionStore::new(&path).load().session);
        assert_eq!(initial_screen(&restarted), Screen::Home);
        assert!(!restarted.needs_reacknowledgement());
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
        assert_eq!(restarted.selected_avatar(), Some(coach));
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
}

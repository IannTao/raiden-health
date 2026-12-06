use bevy::prelude::*;
use raiden_domain::{GateError, SafetyGate, WorkoutPreferences};
use raiden_store::{SessionSnapshot, SessionStore};

use crate::screens::Screen;

/// Bevy resource wrapper around the UI-independent store.
#[derive(Resource)]
pub struct SessionStoreResource(pub SessionStore);

/// Runtime view of everything restored from and written to the local store.
#[derive(Resource)]
pub struct AppSession {
    gate: SafetyGate,
    preferences: WorkoutPreferences,
}

impl AppSession {
    pub fn from_snapshot(snapshot: SessionSnapshot) -> Self {
        Self {
            gate: SafetyGate::restored(snapshot.safety_acknowledged),
            preferences: snapshot.preferences,
        }
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        SessionSnapshot::new(self.gate.is_acknowledged(), self.preferences)
    }

    pub fn gate(&self) -> SafetyGate {
        self.gate
    }

    pub fn preferences(&self) -> WorkoutPreferences {
        self.preferences
    }

    pub fn toggle_confirmation(&mut self) {
        self.gate
            .set_confirmation_checked(!self.gate.is_confirmation_checked());
    }

    pub fn confirm_safety_gate(&mut self) -> Result<(), GateError> {
        self.gate.confirm()
    }

    pub fn adjust_target_reps(&mut self, delta: i16) {
        self.preferences = self.preferences.adjust_target_reps(delta);
    }

    pub fn adjust_rest_seconds(&mut self, delta: i16) {
        self.preferences = self.preferences.adjust_rest_seconds(delta);
    }

    pub fn can_start_workout(&self) -> bool {
        self.gate.can_start_workout()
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
    use tempfile::tempdir;

    #[test]
    fn a_fresh_snapshot_opens_the_safety_gate() {
        let session = AppSession::from_snapshot(SessionSnapshot::default());
        assert_eq!(initial_screen(&session), Screen::SafetyGate);
        assert!(!session.can_start_workout());
    }

    #[test]
    fn a_restored_acknowledgement_opens_the_home_screen() {
        let session =
            AppSession::from_snapshot(SessionSnapshot::new(true, WorkoutPreferences::default()));
        assert_eq!(initial_screen(&session), Screen::Home);
        assert!(session.can_start_workout());
    }

    #[test]
    fn acknowledgement_and_adjusted_preferences_survive_a_restart() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("raiden-health/session.json");

        {
            let store = SessionStore::new(&path);
            let mut session = AppSession::from_snapshot(SessionSnapshot::default());

            session.toggle_confirmation();
            session.confirm_safety_gate().unwrap();
            session.adjust_target_reps(2);
            session.adjust_rest_seconds(30);

            store.save(&session.snapshot()).unwrap();
        }

        let store = SessionStore::new(&path);
        let restarted = AppSession::from_snapshot(store.load().session);

        assert_eq!(initial_screen(&restarted), Screen::Home);
        assert!(restarted.can_start_workout());
        assert_eq!(restarted.preferences().target_reps(), 12);
        assert_eq!(restarted.preferences().rest_seconds(), 90);
    }
}

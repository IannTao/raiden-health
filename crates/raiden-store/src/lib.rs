//! Local-only persistence for raiden-health.
//!
//! The store is deliberately independent of Bevy so that restart behaviour can
//! be tested against a temporary directory without opening a window.

mod backup;
mod custom_exercises;
mod history_store;
mod plans_store;
mod session_store;

pub use backup::{
    BACKUP_APP, BACKUP_SCHEMA_VERSION, BackupError, IMPORT_BACKUP_COUNT, ImportOutcome,
    export_backup,
};
pub use custom_exercises::{
    CUSTOM_EXERCISES_DIR_NAME, CustomExerciseError, CustomExerciseLoadOutcome, CustomExerciseStore,
    LoadedCustomExercise,
};
pub use history_store::HISTORY_SCHEMA_VERSION;
pub use history_store::HistoryLoadOutcome;
pub use plans_store::{PLANS_SCHEMA_VERSION, PlansLoadOutcome};
pub use session_store::{
    AvatarSettings, CORRUPT_BACKUP_COUNT, CachedAvatar, CameraSettings, LoadOutcome, LoadStatus,
    MAX_CACHED_AVATARS, OnboardingSettings, SAFETY_POLICY_VERSION, SCHEMA_VERSION, SafetySettings,
    SessionSnapshot, SessionStore, StoreError, TrainingSettings, UiSettings, VoiceRate,
    VoiceSettings,
};

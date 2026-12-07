use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use raiden_domain::WorkoutPreferences;
use serde::{Deserialize, Serialize};

/// Current on-disk schema version.
///
/// Bump this whenever the meaning of a persisted field changes. Files with an
/// unknown version are ignored instead of guessed at.
pub const SCHEMA_VERSION: u32 = 1;

/// Everything raiden-health currently restores across launches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SessionSnapshot {
    /// Whether the user has passed the safety gate.
    pub safety_acknowledged: bool,
    /// Adjustable per-set reps and rest interval.
    pub preferences: WorkoutPreferences,
}

impl SessionSnapshot {
    /// Creates a snapshot from already-validated domain values.
    pub const fn new(safety_acknowledged: bool, preferences: WorkoutPreferences) -> Self {
        Self {
            safety_acknowledged,
            preferences,
        }
    }
}

/// Result of reading the local session file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadStatus {
    /// A supported file was read successfully.
    Loaded,
    /// No file exists yet; defaults were used.
    Missing,
    /// The file exists but could not be read.
    Unreadable,
    /// The file exists but is not valid JSON or has invalid fields.
    Corrupt,
    /// The file was written by a newer, unknown schema version.
    UnsupportedVersion,
}

/// A snapshot plus the reason it contains those values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadOutcome {
    /// Restored values, or defaults when loading failed.
    pub session: SessionSnapshot,
    /// Why the snapshot is what it is.
    pub status: LoadStatus,
}

/// Errors that can prevent writing the session file.
#[derive(Debug)]
pub enum StoreError {
    /// Directory creation, file write or rename failed.
    Io(io::Error),
    /// The session could not be serialized.
    Encode(serde_json::Error),
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "could not write session file: {error}"),
            Self::Encode(error) => write!(formatter, "could not encode session file: {error}"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Encode(error) => Some(error),
        }
    }
}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(error: serde_json::Error) -> Self {
        Self::Encode(error)
    }
}

/// Versioned JSON storage rooted at an injectable path.
///
/// The UI never chooses the path directly. Production code uses
/// [`SessionStore::open_default`], while tests pass a path inside a temporary
/// directory and rebuild the store to simulate an app restart.
#[derive(Debug, Clone)]
pub struct SessionStore {
    path: PathBuf,
}

impl SessionStore {
    /// Creates a store at an explicit path.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Uses `%APPDATA%\raiden-health\session.json` on Windows, with a
    /// portable fallback for other platforms and unusual environments.
    pub fn open_default() -> Self {
        Self::new(default_session_path())
    }

    /// The file this store reads from and writes to.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Companion file that stores the rolling training history.
    pub fn history_path(&self) -> PathBuf {
        self.path.with_file_name("history.json")
    }

    /// Loads the session, falling back to defaults on every recoverable
    /// failure. This function never panics because of file contents.
    pub fn load(&self) -> LoadOutcome {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return LoadOutcome {
                    session: SessionSnapshot::default(),
                    status: LoadStatus::Missing,
                };
            }
            Err(_) => {
                return LoadOutcome {
                    session: SessionSnapshot::default(),
                    status: LoadStatus::Unreadable,
                };
            }
        };

        let Ok(persisted) = serde_json::from_slice::<PersistedSession>(&bytes) else {
            return LoadOutcome {
                session: SessionSnapshot::default(),
                status: LoadStatus::Corrupt,
            };
        };

        if persisted.version != SCHEMA_VERSION {
            return LoadOutcome {
                session: SessionSnapshot::default(),
                status: LoadStatus::UnsupportedVersion,
            };
        }

        LoadOutcome {
            session: persisted.into_snapshot(),
            status: LoadStatus::Loaded,
        }
    }

    /// Writes the session atomically: a temporary file in the same directory
    /// is flushed and then renamed over the destination.
    pub fn save(&self, session: &SessionSnapshot) -> Result<(), StoreError> {
        let persisted = PersistedSession::from(*session);
        let mut bytes = serde_json::to_vec_pretty(&persisted)?;
        bytes.push(b'\n');

        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }

        let temporary_path = temporary_path_for(&self.path);
        {
            let mut file = fs::File::create(&temporary_path)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }

        if let Err(error) = fs::rename(&temporary_path, &self.path) {
            let _ = fs::remove_file(&temporary_path);
            return Err(StoreError::Io(error));
        }

        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedSession {
    #[serde(default = "current_version")]
    version: u32,
    #[serde(default)]
    safety_acknowledged: bool,
    #[serde(default)]
    preferences: StoredPreferences,
}

impl PersistedSession {
    fn into_snapshot(self) -> SessionSnapshot {
        SessionSnapshot {
            safety_acknowledged: self.safety_acknowledged,
            preferences: WorkoutPreferences::new(
                self.preferences.target_reps,
                self.preferences.rest_seconds,
            ),
        }
    }
}

impl From<SessionSnapshot> for PersistedSession {
    fn from(session: SessionSnapshot) -> Self {
        Self {
            version: SCHEMA_VERSION,
            safety_acknowledged: session.safety_acknowledged,
            preferences: StoredPreferences {
                target_reps: u16::from(session.preferences.target_reps()),
                rest_seconds: session.preferences.rest_seconds(),
            },
        }
    }
}

const fn current_version() -> u32 {
    SCHEMA_VERSION
}

/// Storage representation. Values are wider than the domain types so that a
/// hand-edited or future file can be clamped on load instead of rejected.
#[derive(Debug, Serialize, Deserialize)]
struct StoredPreferences {
    #[serde(default = "default_target_reps")]
    target_reps: u16,
    #[serde(default = "default_rest_seconds")]
    rest_seconds: u16,
}

impl Default for StoredPreferences {
    fn default() -> Self {
        Self {
            target_reps: default_target_reps(),
            rest_seconds: default_rest_seconds(),
        }
    }
}

const fn default_target_reps() -> u16 {
    raiden_domain::TARGET_REPS_DEFAULT as u16
}

const fn default_rest_seconds() -> u16 {
    raiden_domain::REST_SECONDS_DEFAULT
}

pub(crate) fn temporary_path_for(path: &Path) -> PathBuf {
    path.with_extension(format!("json.{}.tmp", std::process::id()))
}

fn default_session_path() -> PathBuf {
    if cfg!(windows) {
        let root = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("LOCALAPPDATA"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        root.join("raiden-health").join("session.json")
    } else {
        let root = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
            .unwrap_or_else(|| PathBuf::from("."));
        root.join("raiden-health").join("session.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_domain::{REST_SECONDS_MAX, TARGET_REPS_MAX};
    use tempfile::tempdir;

    fn stored_acknowledged_snapshot() -> SessionSnapshot {
        SessionSnapshot::new(true, WorkoutPreferences::new(12, REST_SECONDS_MAX))
    }

    #[test]
    fn missing_file_returns_defaults() {
        let directory = tempdir().unwrap();
        let store = SessionStore::new(directory.path().join("session.json"));

        let outcome = store.load();

        assert_eq!(outcome.status, LoadStatus::Missing);
        assert_eq!(outcome.session, SessionSnapshot::default());
        assert!(!outcome.session.safety_acknowledged);
        assert_eq!(outcome.session.preferences.target_reps(), 10);
        assert_eq!(outcome.session.preferences.rest_seconds(), 60);
    }

    #[test]
    fn save_then_load_preserves_acknowledgement_and_adjusted_values() {
        let directory = tempdir().unwrap();
        let store = SessionStore::new(directory.path().join("session.json"));
        let expected = stored_acknowledged_snapshot();

        store.save(&expected).unwrap();
        let outcome = store.load();

        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert_eq!(outcome.session, expected);
    }

    #[test]
    fn rebuilding_the_store_simulates_a_restart_and_keeps_the_values() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("nested").join("session.json");
        let expected = stored_acknowledged_snapshot();

        {
            let store = SessionStore::new(&path);
            store.save(&expected).unwrap();
        }

        let restarted_store = SessionStore::new(&path);
        let outcome = restarted_store.load();

        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert_eq!(outcome.session, expected);
    }

    #[test]
    fn corrupt_json_falls_back_to_defaults_without_panicking() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        fs::write(&path, b"{ this is not json").unwrap();

        let outcome = SessionStore::new(&path).load();

        assert_eq!(outcome.status, LoadStatus::Corrupt);
        assert_eq!(outcome.session, SessionSnapshot::default());
    }

    #[test]
    fn non_utf8_file_falls_back_to_defaults() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        fs::write(&path, [0xff, 0xfe, 0x00, 0x80]).unwrap();

        let outcome = SessionStore::new(&path).load();

        assert_eq!(outcome.status, LoadStatus::Corrupt);
        assert_eq!(outcome.session, SessionSnapshot::default());
    }

    #[test]
    fn unsupported_version_falls_back_to_defaults() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        fs::write(
            &path,
            br#"{"version":999,"safety_acknowledged":true,"preferences":{"target_reps":12,"rest_seconds":90}}"#,
        )
        .unwrap();

        let outcome = SessionStore::new(&path).load();

        assert_eq!(outcome.status, LoadStatus::UnsupportedVersion);
        assert_eq!(outcome.session, SessionSnapshot::default());
    }

    #[test]
    fn out_of_range_values_are_clamped_on_load() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        fs::write(
            &path,
            br#"{"version":1,"safety_acknowledged":true,"preferences":{"target_reps":99,"rest_seconds":5}}"#,
        )
        .unwrap();

        let outcome = SessionStore::new(&path).load();

        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert!(outcome.session.safety_acknowledged);
        assert_eq!(outcome.session.preferences.target_reps(), TARGET_REPS_MAX);
        assert_eq!(outcome.session.preferences.rest_seconds(), 60);
    }

    #[test]
    fn partial_files_use_defaults_for_missing_fields() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        fs::write(&path, br#"{"version":1,"preferences":{"target_reps":11}}"#).unwrap();

        let outcome = SessionStore::new(&path).load();

        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert!(!outcome.session.safety_acknowledged);
        assert_eq!(outcome.session.preferences.target_reps(), 11);
        assert_eq!(outcome.session.preferences.rest_seconds(), 60);
    }

    #[test]
    fn written_file_contains_the_schema_version() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        SessionStore::new(&path)
            .save(&SessionSnapshot::default())
            .unwrap();

        let value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();

        assert_eq!(value["version"], SCHEMA_VERSION);
        assert_eq!(value["safety_acknowledged"], false);
        assert_eq!(value["preferences"]["target_reps"], 10);
        assert_eq!(value["preferences"]["rest_seconds"], 60);
    }

    #[test]
    fn repeated_saves_leave_no_temporary_file() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        let store = SessionStore::new(&path);

        store.save(&SessionSnapshot::default()).unwrap();
        store.save(&stored_acknowledged_snapshot()).unwrap();

        let leftovers: Vec<_> = fs::read_dir(directory.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
            .collect();

        assert!(leftovers.is_empty());
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn unreadable_paths_report_unreadable_instead_of_crashing() {
        let directory = tempdir().unwrap();
        // A directory where a file is expected is a portable way to make the
        // read fail without relying on OS-specific permission rules.
        let path = directory.path().join("session.json");
        fs::create_dir(&path).unwrap();

        let outcome = SessionStore::new(&path).load();

        assert_eq!(outcome.status, LoadStatus::Unreadable);
        assert_eq!(outcome.session, SessionSnapshot::default());
    }
}

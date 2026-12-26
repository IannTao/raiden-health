use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use raiden_domain::WorkoutPreferences;
use raiden_exercise::DemoMode;
use serde::{Deserialize, Serialize};

/// Current on-disk schema version of `session.json` (v2, issue #23).
///
/// Bump this whenever the meaning of a persisted field changes. Files with an
/// unknown version are ignored (and kept as `.corrupt.bak`) instead of
/// guessed at. Version 1 files are migrated on read (see [`SessionStore::load`]).
pub const SCHEMA_VERSION: u32 = 2;

/// Safety-policy version shipped with this build. `safety.policy_version` in
/// the file records the version the file was written under; when a future
/// build publishes a newer policy it stores that newer number here and asks
/// for re-acknowledgement (enforcement lands in #25, this issue only persists
/// the fields).
pub const SAFETY_POLICY_VERSION: u32 = 1;

/// Number of `.corrupt.bak` backups kept per data file (newest first).
pub const CORRUPT_BACKUP_COUNT: usize = 3;

/// Everything raiden-health currently restores across launches, partitioned
/// exactly as written to `session.json` v2.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionSnapshot {
    /// Safety-gate acknowledgement and policy versions.
    pub safety: SafetySettings,
    /// First-run device check marker (#38).
    pub onboarding: OnboardingSettings,
    /// Training defaults and flow switches.
    pub training: TrainingSettings,
    /// Camera device and preview switches.
    pub camera: CameraSettings,
    /// Voice-coach switches and engine selection.
    pub voice: VoiceSettings,
    /// Selected avatar model / cache file.
    pub avatar: AvatarSettings,
    /// Window and readability switches.
    pub ui: UiSettings,
}

impl SessionSnapshot {
    /// Convenience constructor for the currently wired app settings (safety
    /// acknowledgement plus the two training preferences). Unspecified
    /// partitions take their defaults.
    pub fn new(safety_acknowledged: bool, preferences: WorkoutPreferences) -> Self {
        let safety = if safety_acknowledged {
            SafetySettings {
                acknowledged: true,
                acknowledged_version: SAFETY_POLICY_VERSION,
                ..SafetySettings::default()
            }
        } else {
            SafetySettings::default()
        };
        Self {
            safety,
            training: TrainingSettings {
                target_reps: preferences.target_reps(),
                rest_seconds: preferences.rest_seconds(),
                ..TrainingSettings::default()
            },
            ..Self::default()
        }
    }

    pub(crate) fn sanitized(self) -> Self {
        Self {
            safety: self.safety.sanitized(),
            onboarding: self.onboarding,
            training: self.training.sanitized(),
            camera: self.camera.sanitized(),
            voice: self.voice.sanitized(),
            avatar: self.avatar.sanitized(),
            ui: self.ui,
        }
    }
}

/// Safety partition: acknowledgement flag plus policy versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SafetySettings {
    /// Whether the user has passed the safety gate for the acknowledged
    /// policy version. (Persisted as `safety.acknowledged`; the v1 flat field
    /// was `safety_acknowledged`.)
    pub acknowledged: bool,
    /// Policy version this installation publishes.
    pub policy_version: u32,
    /// Policy version the user last acknowledged (`0` = never / pre-v2).
    pub acknowledged_version: u32,
}

impl Default for SafetySettings {
    fn default() -> Self {
        Self {
            acknowledged: false,
            policy_version: SAFETY_POLICY_VERSION,
            acknowledged_version: 0,
        }
    }
}

impl SafetySettings {
    /// `true` when the stored acknowledgement covers the published policy.
    /// A mismatch (`acknowledged_version < policy_version`) forces the safety
    /// gate again; `raiden-app` owns the screen routing (#25).
    pub const fn covers_current_policy(self) -> bool {
        self.acknowledged && self.acknowledged_version >= self.policy_version
    }

    pub(crate) fn sanitized(self) -> Self {
        // The build, not the file, decides which policy is currently
        // published. Keeping an older file's number would silently let a
        // pre-upgrade acknowledgement through.
        Self {
            policy_version: SAFETY_POLICY_VERSION,
            ..self
        }
    }
}

/// Onboarding partition: the first-run device check marker (#38).
///
/// One flag is enough because the wizard is a one-time orientation, not a
/// readiness gate: finishing the three steps and pressing 「稍后跳过」 both mean
/// "do not show this again on the next launch". Only a factory reset writes
/// [`SessionSnapshot::default`], which clears the flag and shows the wizard
/// once more. The wizard never blocks access to the app; the shell is always
/// one click away.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OnboardingSettings {
    /// The user has finished or skipped the first-run device check.
    pub done: bool,
}

impl OnboardingSettings {
    /// A first launch (or a factory reset) has not seen the wizard yet.
    pub const fn is_first_run(self) -> bool {
        !self.done
    }
}

/// Training partition: session defaults and flow switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrainingSettings {
    /// Default sets per exercise (`1..=5`).
    pub sets: u8,
    /// Default target reps per set (clamped to the domain range `8..=12`).
    pub target_reps: u8,
    /// Rest between sets of one exercise (`60..=90` s).
    pub rest_seconds: u16,
    /// Rest between exercises of one training day.
    pub inter_exercise_rest_seconds: u16,
    /// Default opening demonstration strategy.
    pub demo_mode: DemoMode,
    /// Start each set after a 3-second countdown once the station check
    /// locks (manual start when `false`).
    pub auto_countdown: bool,
    /// Show the 3D companion window during a set.
    pub companion_window: bool,
}

impl Default for TrainingSettings {
    fn default() -> Self {
        Self {
            sets: raiden_domain::DEFAULT_SETS,
            target_reps: raiden_domain::TARGET_REPS_DEFAULT,
            rest_seconds: raiden_domain::REST_SECONDS_DEFAULT,
            inter_exercise_rest_seconds: 90,
            demo_mode: DemoMode::Full,
            auto_countdown: true,
            companion_window: true,
        }
    }
}

impl TrainingSettings {
    pub(crate) fn sanitized(self) -> Self {
        // The target/rest pair goes through the domain type so its clamping
        // rules stay the single source of truth.
        let preferences = WorkoutPreferences::new(u16::from(self.target_reps), self.rest_seconds);
        Self {
            sets: self.sets.clamp(1, 5),
            target_reps: preferences.target_reps(),
            rest_seconds: preferences.rest_seconds(),
            inter_exercise_rest_seconds: self.inter_exercise_rest_seconds.clamp(60, 600),
            ..self
        }
    }

    /// The currently wired workout preferences (target reps + rest),
    /// clamped through the domain type.
    pub fn preferences(self) -> WorkoutPreferences {
        WorkoutPreferences::new(u16::from(self.target_reps), self.rest_seconds)
    }
}

/// Camera partition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraSettings {
    /// Selected camera device id, `None` for the system default/first device.
    pub device_id: Option<String>,
    /// Mirror the preview horizontally.
    pub mirror: bool,
    /// Draw detected keypoints over the preview.
    pub show_keypoints: bool,
    /// Draw the station reference frame.
    pub show_reference_frame: bool,
    /// Show the debug performance line.
    pub show_debug_metrics: bool,
}

impl Default for CameraSettings {
    fn default() -> Self {
        Self {
            device_id: None,
            mirror: true,
            show_keypoints: false,
            show_reference_frame: true,
            show_debug_metrics: false,
        }
    }
}

impl CameraSettings {
    pub(crate) fn sanitized(self) -> Self {
        Self {
            device_id: non_empty(self.device_id),
            ..self
        }
    }
}

/// Voice-coach speaking-rate preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VoiceRate {
    /// Slow.
    Slow,
    /// Normal (default).
    #[default]
    Normal,
    /// Fast.
    Fast,
}

impl VoiceRate {
    /// Stable string written to `session.json` (`slow`/`normal`/`fast`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Slow => "slow",
            Self::Normal => "normal",
            Self::Fast => "fast",
        }
    }

    /// Parses the stable string; unknown values return `None`.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "slow" => Some(Self::Slow),
            "normal" => Some(Self::Normal),
            "fast" => Some(Self::Fast),
            _ => None,
        }
    }
}

/// Voice partition.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceSettings {
    /// Global mute.
    pub muted: bool,
    /// Playback volume in `0.0..=1.0`.
    pub volume: f32,
    /// Speaking rate.
    pub rate: VoiceRate,
    /// Speak the opening demonstration lines.
    pub demo_voice: bool,
    /// Speak live correction cues.
    pub live_cue_voice: bool,
    /// Speak milestone rep counts.
    pub rep_count_voice: bool,
    /// Speak rest-countdown reminders.
    pub rest_voice: bool,
    /// Local VITS model directory, `None` for the packaged/default engine.
    pub vits_dir: Option<String>,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            muted: false,
            volume: 0.8,
            rate: VoiceRate::Normal,
            demo_voice: true,
            live_cue_voice: true,
            rep_count_voice: true,
            rest_voice: true,
            vits_dir: None,
        }
    }
}

impl VoiceSettings {
    pub(crate) fn sanitized(self) -> Self {
        Self {
            volume: if self.volume.is_finite() {
                self.volume.clamp(0.0, 1.0)
            } else {
                0.8
            },
            vits_dir: non_empty(self.vits_dir),
            ..self
        }
    }
}

/// Number of previously used local avatars kept in the cache list.
///
/// The list only stores paths and light metadata; model bytes are never
/// persisted here. Oldest entries fall off first.
pub const MAX_CACHED_AVATARS: usize = 12;

/// One previously used local avatar.
///
/// This is a cache *index*, not a copy: `path` points at the user's own file
/// and `size_bytes` is the size observed when it was last used. Nothing here
/// is shipped with the application.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CachedAvatar {
    /// Absolute or user-visible path to the local `.glb` file.
    pub path: String,
    /// Display name (usually the file name).
    pub name: String,
    /// File size observed on the last successful use, for the settings list.
    pub size_bytes: u64,
}

/// Avatar partition. Paths are stored as strings (the app resolves them
/// against the local data directory); empty strings sanitise to `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AvatarSettings {
    /// Currently selected avatar (cache file name/path), if any.
    pub selected_path: Option<String>,
    /// Cached `.glb` file backing the selection, if any.
    pub cached_file: Option<String>,
    /// Most-recently-used local avatars, newest first (#35).
    pub cache: Vec<CachedAvatar>,
}

impl AvatarSettings {
    pub(crate) fn sanitized(self) -> Self {
        Self {
            selected_path: non_empty(self.selected_path),
            cached_file: non_empty(self.cached_file),
            cache: sanitized_cache(self.cache),
        }
    }
}

fn sanitized_cache(entries: Vec<CachedAvatar>) -> Vec<CachedAvatar> {
    let mut seen: Vec<String> = Vec::new();
    let mut sanitized = Vec::new();
    for entry in entries {
        let path = entry.path.trim().to_string();
        if path.is_empty() {
            continue;
        }
        let key = path.to_lowercase();
        if seen.iter().any(|seen| seen == &key) {
            continue;
        }
        seen.push(key);
        let name = if entry.name.trim().is_empty() {
            default_avatar_name(&path)
        } else {
            entry.name.trim().to_string()
        };
        sanitized.push(CachedAvatar {
            path,
            name,
            size_bytes: entry.size_bytes,
        });
        if sanitized.len() >= MAX_CACHED_AVATARS {
            break;
        }
    }
    sanitized
}

fn default_avatar_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

/// UI partition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiSettings {
    /// Start in fullscreen.
    pub fullscreen: bool,
    /// Switch to fullscreen automatically while working out.
    pub fullscreen_on_workout: bool,
    /// Large-text (far-reading) mode.
    pub large_text: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            fullscreen: false,
            fullscreen_on_workout: true,
            large_text: false,
        }
    }
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.and_then(|text| {
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    })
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
    /// The file exists but is not valid JSON or has invalid fields. The
    /// original was moved to `.corrupt.bak` (see [`SessionStore::load`]).
    Corrupt,
    /// The file was written by a newer, unknown schema version.
    UnsupportedVersion,
}

/// A snapshot plus the reason it contains those values.
#[derive(Debug, Clone, PartialEq)]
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
    ///
    /// * v2 files load as written (out-of-range values clamped).
    /// * v1 files migrate in memory: `safety_acknowledged` →
    ///   `safety.acknowledged` with `acknowledged_version = 0`,
    ///   `preferences` → `training`; the next save writes v2. Loading never
    ///   writes back by itself.
    /// * Unparseable files and unknown versions are moved aside to
    ///   `session.json.corrupt.bak` (keeping the newest
    ///   [`CORRUPT_BACKUP_COUNT`] backups) and defaults are returned, so the
    ///   next load reports `Missing` and the next save writes a fresh v2.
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

        let value: serde_json::Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(_) => {
                backup_corrupt_file(&self.path);
                return LoadOutcome {
                    session: SessionSnapshot::default(),
                    status: LoadStatus::Corrupt,
                };
            }
        };

        match value.get("version").and_then(serde_json::Value::as_u64) {
            Some(version) if version == u64::from(SCHEMA_VERSION) => {
                match serde_json::from_value::<PersistedSessionV2>(value) {
                    Ok(persisted) => LoadOutcome {
                        session: persisted.into_snapshot().sanitized(),
                        status: LoadStatus::Loaded,
                    },
                    Err(_) => {
                        backup_corrupt_file(&self.path);
                        LoadOutcome {
                            session: SessionSnapshot::default(),
                            status: LoadStatus::Corrupt,
                        }
                    }
                }
            }
            Some(1) => match serde_json::from_value::<LegacyPersistedSession>(value) {
                Ok(persisted) => LoadOutcome {
                    session: persisted.into_snapshot(),
                    status: LoadStatus::Loaded,
                },
                Err(_) => {
                    backup_corrupt_file(&self.path);
                    LoadOutcome {
                        session: SessionSnapshot::default(),
                        status: LoadStatus::Corrupt,
                    }
                }
            },
            _ => {
                backup_corrupt_file(&self.path);
                LoadOutcome {
                    session: SessionSnapshot::default(),
                    status: LoadStatus::UnsupportedVersion,
                }
            }
        }
    }

    /// Writes the session atomically: a temporary file in the same directory
    /// is flushed and then renamed over the destination.
    pub fn save(&self, session: &SessionSnapshot) -> Result<(), StoreError> {
        write_atomic(&self.path, &session_bytes(session)?)
    }
}

/// Serializes a session snapshot exactly as `session.json` stores it, with
/// the trailing newline the file format uses. Backups embed the same bytes so
/// an import can write them back verbatim (#46).
pub(crate) fn session_bytes(session: &SessionSnapshot) -> Result<Vec<u8>, StoreError> {
    let persisted = PersistedSessionV2::from(session.clone().sanitized());
    let mut bytes = serde_json::to_vec_pretty(&persisted)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// The JSON object a default `session.json` would contain, used by backups
/// when the file does not exist yet (#46).
pub(crate) fn session_value(session: &SessionSnapshot) -> Result<serde_json::Value, StoreError> {
    Ok(serde_json::to_value(PersistedSessionV2::from(
        session.clone().sanitized(),
    ))?)
}

/// Strictly decodes one `session.json` object for the backup importer (#46).
///
/// Unlike [`SessionStore::load`] this never falls back and never writes
/// `.corrupt.bak`: a backup must restore exactly what it claims, so an
/// unsupported version or a malformed field is reported to the caller.
pub(crate) fn decode_session_value(
    value: &serde_json::Value,
) -> Result<SessionSnapshot, SessionDecodeError> {
    match value.get("version").and_then(serde_json::Value::as_u64) {
        Some(version) if version == u64::from(SCHEMA_VERSION) => {}
        Some(version) => return Err(SessionDecodeError::UnsupportedVersion(version)),
        None => return Err(SessionDecodeError::UnsupportedVersion(0)),
    }
    let persisted = serde_json::from_value::<PersistedSessionV2>(value.clone())
        .map_err(|_| SessionDecodeError::Malformed)?;
    Ok(persisted.into_snapshot().sanitized())
}

/// Why a backup's `session` partition cannot be restored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionDecodeError {
    /// The partition's `version` is missing or not the supported one.
    UnsupportedVersion(u64),
    /// The partition does not match the v2 field layout.
    Malformed,
}

/// Writes `bytes` to `path` via a same-directory temporary file + rename, so
/// an interrupted write never leaves a half-written destination file.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let temporary_path = temporary_path_for(path);
    {
        let mut file = fs::File::create(&temporary_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    if let Err(error) = fs::rename(&temporary_path, path) {
        let _ = fs::remove_file(&temporary_path);
        return Err(StoreError::Io(error));
    }
    Ok(())
}

/// Moves an unusable data file aside as `<name>.corrupt.bak`, rotating older
/// backups to `.corrupt.bak.1`, `.corrupt.bak.2` and dropping anything older.
/// Best effort: failures are swallowed so loading can still return defaults.
pub(crate) fn backup_corrupt_file(path: &Path) {
    let newest = corrupt_backup_path(path, 0);
    let middle = corrupt_backup_path(path, 1);
    let oldest = corrupt_backup_path(path, 2);
    let _ = fs::remove_file(&oldest);
    let _ = fs::rename(&middle, &oldest);
    let _ = fs::rename(&newest, &middle);
    let _ = fs::rename(path, &newest);
}

/// `session.json` → `session.json.corrupt.bak` (index 0), `.corrupt.bak.1`
/// (index 1), `.corrupt.bak.2` (index 2).
pub(crate) fn corrupt_backup_path(path: &Path, index: usize) -> PathBuf {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "session.json".to_string());
    let suffix = if index == 0 {
        ".corrupt.bak".to_string()
    } else {
        format!(".corrupt.bak.{index}")
    };
    path.with_file_name(format!("{file_name}{suffix}"))
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct PersistedSessionV2 {
    #[serde(default = "current_version")]
    version: u32,
    #[serde(default)]
    safety: StoredSafety,
    #[serde(default)]
    onboarding: StoredOnboarding,
    #[serde(default)]
    training: StoredTraining,
    #[serde(default)]
    camera: StoredCamera,
    #[serde(default)]
    voice: StoredVoice,
    #[serde(default)]
    avatar: StoredAvatar,
    #[serde(default)]
    ui: StoredUi,
}

impl PersistedSessionV2 {
    pub(crate) fn into_snapshot(self) -> SessionSnapshot {
        SessionSnapshot {
            safety: SafetySettings {
                acknowledged: self.safety.acknowledged,
                policy_version: self.safety.policy_version,
                acknowledged_version: self.safety.acknowledged_version,
            },
            onboarding: OnboardingSettings {
                done: self.onboarding.done,
            },
            training: TrainingSettings {
                sets: self.training.sets,
                target_reps: self.training.target_reps,
                rest_seconds: self.training.rest_seconds,
                inter_exercise_rest_seconds: self.training.inter_exercise_rest_seconds,
                demo_mode: parse_demo_mode(&self.training.demo_mode),
                auto_countdown: self.training.auto_countdown,
                companion_window: self.training.companion_window,
            },
            camera: CameraSettings {
                device_id: self.camera.device_id,
                mirror: self.camera.mirror,
                show_keypoints: self.camera.show_keypoints,
                show_reference_frame: self.camera.show_reference_frame,
                show_debug_metrics: self.camera.show_debug_metrics,
            },
            voice: VoiceSettings {
                muted: self.voice.muted,
                volume: self.voice.volume,
                rate: VoiceRate::parse(&self.voice.rate).unwrap_or_default(),
                demo_voice: self.voice.demo_voice,
                live_cue_voice: self.voice.live_cue_voice,
                rep_count_voice: self.voice.rep_count_voice,
                rest_voice: self.voice.rest_voice,
                vits_dir: self.voice.vits_dir,
            },
            avatar: AvatarSettings {
                selected_path: self.avatar.selected_path,
                cached_file: self.avatar.cached_file,
                cache: self
                    .avatar
                    .cache
                    .into_iter()
                    .map(|entry| CachedAvatar {
                        path: entry.path,
                        name: entry.name,
                        size_bytes: entry.size_bytes,
                    })
                    .collect(),
            },
            ui: UiSettings {
                fullscreen: self.ui.fullscreen,
                fullscreen_on_workout: self.ui.fullscreen_on_workout,
                large_text: self.ui.large_text,
            },
        }
    }
}

impl From<SessionSnapshot> for PersistedSessionV2 {
    fn from(session: SessionSnapshot) -> Self {
        Self {
            version: SCHEMA_VERSION,
            safety: StoredSafety {
                acknowledged: session.safety.acknowledged,
                policy_version: session.safety.policy_version,
                acknowledged_version: session.safety.acknowledged_version,
            },
            onboarding: StoredOnboarding {
                done: session.onboarding.done,
            },
            training: StoredTraining {
                sets: session.training.sets,
                target_reps: session.training.target_reps,
                rest_seconds: session.training.rest_seconds,
                inter_exercise_rest_seconds: session.training.inter_exercise_rest_seconds,
                demo_mode: demo_mode_str(session.training.demo_mode).to_string(),
                auto_countdown: session.training.auto_countdown,
                companion_window: session.training.companion_window,
            },
            camera: StoredCamera {
                device_id: session.camera.device_id,
                mirror: session.camera.mirror,
                show_keypoints: session.camera.show_keypoints,
                show_reference_frame: session.camera.show_reference_frame,
                show_debug_metrics: session.camera.show_debug_metrics,
            },
            voice: StoredVoice {
                muted: session.voice.muted,
                volume: session.voice.volume,
                rate: session.voice.rate.as_str().to_string(),
                demo_voice: session.voice.demo_voice,
                live_cue_voice: session.voice.live_cue_voice,
                rep_count_voice: session.voice.rep_count_voice,
                rest_voice: session.voice.rest_voice,
                vits_dir: session.voice.vits_dir,
            },
            avatar: StoredAvatar {
                selected_path: session.avatar.selected_path,
                cached_file: session.avatar.cached_file,
                cache: session
                    .avatar
                    .cache
                    .into_iter()
                    .map(|entry| StoredCachedAvatar {
                        path: entry.path,
                        name: entry.name,
                        size_bytes: entry.size_bytes,
                    })
                    .collect(),
            },
            ui: StoredUi {
                fullscreen: session.ui.fullscreen,
                fullscreen_on_workout: session.ui.fullscreen_on_workout,
                large_text: session.ui.large_text,
            },
        }
    }
}

fn demo_mode_str(mode: DemoMode) -> &'static str {
    match mode {
        DemoMode::Full => "full",
        DemoMode::Brief => "brief",
        DemoMode::Skip => "skip",
    }
}

fn parse_demo_mode(value: &str) -> DemoMode {
    match value {
        "brief" => DemoMode::Brief,
        "skip" => DemoMode::Skip,
        _ => DemoMode::Full,
    }
}

const fn current_version() -> u32 {
    SCHEMA_VERSION
}

const fn default_policy_version() -> u32 {
    SAFETY_POLICY_VERSION
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredSafety {
    #[serde(default)]
    acknowledged: bool,
    #[serde(default = "default_policy_version")]
    policy_version: u32,
    #[serde(default)]
    acknowledged_version: u32,
}

impl Default for StoredSafety {
    fn default() -> Self {
        Self {
            acknowledged: false,
            policy_version: SAFETY_POLICY_VERSION,
            acknowledged_version: 0,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoredOnboarding {
    #[serde(default)]
    done: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredTraining {
    #[serde(default = "default_sets")]
    sets: u8,
    #[serde(default = "default_target_reps")]
    target_reps: u8,
    #[serde(default = "default_rest_seconds")]
    rest_seconds: u16,
    #[serde(default = "default_inter_exercise_rest")]
    inter_exercise_rest_seconds: u16,
    #[serde(default = "default_demo_mode")]
    demo_mode: String,
    #[serde(default = "default_true")]
    auto_countdown: bool,
    #[serde(default = "default_true")]
    companion_window: bool,
}

impl Default for StoredTraining {
    fn default() -> Self {
        Self {
            sets: default_sets(),
            target_reps: default_target_reps(),
            rest_seconds: default_rest_seconds(),
            inter_exercise_rest_seconds: default_inter_exercise_rest(),
            demo_mode: default_demo_mode(),
            auto_countdown: true,
            companion_window: true,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredCamera {
    #[serde(default)]
    device_id: Option<String>,
    #[serde(default = "default_true")]
    mirror: bool,
    #[serde(default)]
    show_keypoints: bool,
    #[serde(default = "default_true")]
    show_reference_frame: bool,
    #[serde(default)]
    show_debug_metrics: bool,
}

impl Default for StoredCamera {
    fn default() -> Self {
        Self {
            device_id: None,
            mirror: true,
            show_keypoints: false,
            show_reference_frame: true,
            show_debug_metrics: false,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredVoice {
    #[serde(default)]
    muted: bool,
    #[serde(default = "default_volume")]
    volume: f32,
    #[serde(default = "default_voice_rate")]
    rate: String,
    #[serde(default = "default_true")]
    demo_voice: bool,
    #[serde(default = "default_true")]
    live_cue_voice: bool,
    #[serde(default = "default_true")]
    rep_count_voice: bool,
    #[serde(default = "default_true")]
    rest_voice: bool,
    #[serde(default)]
    vits_dir: Option<String>,
}

impl Default for StoredVoice {
    fn default() -> Self {
        Self {
            muted: false,
            volume: default_volume(),
            rate: default_voice_rate(),
            demo_voice: true,
            live_cue_voice: true,
            rep_count_voice: true,
            rest_voice: true,
            vits_dir: None,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoredAvatar {
    #[serde(default)]
    selected_path: Option<String>,
    #[serde(default)]
    cached_file: Option<String>,
    #[serde(default)]
    cache: Vec<StoredCachedAvatar>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoredCachedAvatar {
    #[serde(default)]
    path: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    size_bytes: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredUi {
    #[serde(default)]
    fullscreen: bool,
    #[serde(default = "default_true")]
    fullscreen_on_workout: bool,
    #[serde(default)]
    large_text: bool,
}

impl Default for StoredUi {
    fn default() -> Self {
        Self {
            fullscreen: false,
            fullscreen_on_workout: true,
            large_text: false,
        }
    }
}

const fn default_sets() -> u8 {
    raiden_domain::DEFAULT_SETS
}

const fn default_target_reps() -> u8 {
    raiden_domain::TARGET_REPS_DEFAULT
}

const fn default_rest_seconds() -> u16 {
    raiden_domain::REST_SECONDS_DEFAULT
}

const fn default_inter_exercise_rest() -> u16 {
    90
}

fn default_demo_mode() -> String {
    "full".to_string()
}

const fn default_true() -> bool {
    true
}

const fn default_volume() -> f32 {
    0.8
}

fn default_voice_rate() -> String {
    "normal".to_string()
}

/// Pre-v2 flat layout (`safety_acknowledged` + `preferences`), kept only so
/// `load` can migrate MVP-7 files in memory. Never written.
#[derive(Debug, Deserialize)]
struct LegacyPersistedSession {
    #[serde(default)]
    safety_acknowledged: bool,
    #[serde(default)]
    preferences: StoredPreferences,
}

impl LegacyPersistedSession {
    fn into_snapshot(self) -> SessionSnapshot {
        let preferences =
            WorkoutPreferences::new(self.preferences.target_reps, self.preferences.rest_seconds);
        let mut snapshot = SessionSnapshot::default();
        snapshot.safety.acknowledged = self.safety_acknowledged;
        // v1 recorded no policy version: the migrated user has acknowledged
        // version 0 and therefore re-confirms on the next gated launch (#25).
        snapshot.safety.acknowledged_version = 0;
        snapshot.safety.policy_version = SAFETY_POLICY_VERSION;
        snapshot.training.target_reps = preferences.target_reps();
        snapshot.training.rest_seconds = preferences.rest_seconds();
        snapshot.sanitized()
    }
}

/// Storage representation of the legacy preference pair. Values are wider
/// than the domain types so that a hand-edited file can be clamped on load
/// instead of rejected.
#[derive(Debug, Deserialize)]
struct StoredPreferences {
    #[serde(default = "default_target_reps_wide")]
    target_reps: u16,
    #[serde(default = "default_rest_seconds")]
    rest_seconds: u16,
}

impl Default for StoredPreferences {
    fn default() -> Self {
        Self {
            target_reps: default_target_reps_wide(),
            rest_seconds: default_rest_seconds(),
        }
    }
}

const fn default_target_reps_wide() -> u16 {
    raiden_domain::TARGET_REPS_DEFAULT as u16
}

pub(crate) fn temporary_path_for(path: &Path) -> PathBuf {
    path.with_extension(format!("json.{}.tmp", std::process::id()))
}

pub(crate) fn default_session_path() -> PathBuf {
    default_data_dir().join("session.json")
}

/// Application data directory (`%APPDATA%\raiden-health` on Windows, with a
/// portable fallback used by both `session.json` and custom-exercises).
pub(crate) fn default_data_dir() -> PathBuf {
    if cfg!(windows) {
        let root = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("LOCALAPPDATA"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        root.join("raiden-health")
    } else {
        let root = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
            .unwrap_or_else(|| PathBuf::from("."));
        root.join("raiden-health")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_domain::WorkoutPreferences;
    use tempfile::tempdir;

    fn stored_acknowledged_snapshot() -> SessionSnapshot {
        SessionSnapshot::new(true, WorkoutPreferences::new(12, 90))
    }

    fn rich_snapshot() -> SessionSnapshot {
        SessionSnapshot {
            safety: SafetySettings {
                acknowledged: true,
                policy_version: 1,
                acknowledged_version: 1,
            },
            onboarding: OnboardingSettings { done: true },
            training: TrainingSettings {
                sets: 4,
                target_reps: 11,
                rest_seconds: 75,
                inter_exercise_rest_seconds: 120,
                demo_mode: DemoMode::Brief,
                auto_countdown: false,
                companion_window: false,
            },
            camera: CameraSettings {
                device_id: Some("cam-2".to_string()),
                mirror: false,
                show_keypoints: true,
                show_reference_frame: false,
                show_debug_metrics: true,
            },
            voice: VoiceSettings {
                muted: true,
                volume: 0.5,
                rate: VoiceRate::Slow,
                demo_voice: false,
                live_cue_voice: true,
                rep_count_voice: false,
                rest_voice: true,
                vits_dir: Some("C:\\models\\vits".to_string()),
            },
            avatar: AvatarSettings {
                selected_path: Some("coach.glb".to_string()),
                cached_file: Some("coach.glb".to_string()),
                cache: vec![
                    CachedAvatar {
                        path: "C:\\models\\coach.glb".to_string(),
                        name: "coach.glb".to_string(),
                        size_bytes: 2_048,
                    },
                    CachedAvatar {
                        path: "C:\\models\\trainer.glb".to_string(),
                        name: "trainer.glb".to_string(),
                        size_bytes: 4_096,
                    },
                ],
            },
            ui: UiSettings {
                fullscreen: true,
                fullscreen_on_workout: false,
                large_text: true,
            },
        }
    }

    #[test]
    fn missing_file_returns_partitioned_defaults() {
        let directory = tempdir().unwrap();
        let store = SessionStore::new(directory.path().join("session.json"));

        let outcome = store.load();

        assert_eq!(outcome.status, LoadStatus::Missing);
        assert_eq!(outcome.session, SessionSnapshot::default());
        assert!(!outcome.session.safety.acknowledged);
        assert_eq!(outcome.session.safety.policy_version, SAFETY_POLICY_VERSION);
        assert_eq!(outcome.session.safety.acknowledged_version, 0);
        assert_eq!(outcome.session.training.sets, 3);
        assert_eq!(outcome.session.training.target_reps, 10);
        assert_eq!(outcome.session.training.rest_seconds, 60);
        assert_eq!(outcome.session.training.inter_exercise_rest_seconds, 90);
        assert_eq!(outcome.session.training.demo_mode, DemoMode::Full);
        assert!(outcome.session.camera.mirror);
        assert_eq!(outcome.session.voice.volume, 0.8);
        assert_eq!(outcome.session.voice.rate, VoiceRate::Normal);
        assert!(outcome.session.ui.fullscreen_on_workout);
        assert!(outcome.session.avatar.cache.is_empty());
    }

    #[test]
    fn the_avatar_cache_list_round_trips_and_cleans_hand_edited_entries() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        let store = SessionStore::new(&path);
        let mut expected = SessionSnapshot::new(true, WorkoutPreferences::default());
        expected.avatar.selected_path = Some("C:\\models\\coach.glb".to_string());
        expected.avatar.cache = vec![
            CachedAvatar {
                path: "C:\\models\\coach.glb".to_string(),
                name: "coach.glb".to_string(),
                size_bytes: 2_048,
            },
            CachedAvatar {
                path: "C:\\models\\trainer.glb".to_string(),
                name: "trainer.glb".to_string(),
                size_bytes: 4_096,
            },
        ];
        store.save(&expected).unwrap();
        assert_eq!(store.load().session, expected);

        // A hand-edited file may contain blank paths, duplicates and more
        // entries than the list is allowed to hold.
        let mut entries = vec![
            serde_json::json!({ "path": "  ", "name": "blank", "size_bytes": 1 }),
            serde_json::json!({ "path": "C:\\models\\coach.glb", "name": "coach", "size_bytes": 2 }),
            serde_json::json!({ "path": "c:\\MODELS\\COACH.GLB", "name": "duplicate", "size_bytes": 2 }),
        ];
        for index in 0..(MAX_CACHED_AVATARS + 3) {
            entries.push(serde_json::json!({
                "path": format!("C:\\models\\role-{index}.glb"),
                "name": "",
                "size_bytes": index,
            }));
        }
        fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({
                "version": 2,
                "avatar": { "cache": entries }
            }))
            .unwrap(),
        )
        .unwrap();

        let cache = store.load().session.avatar.cache;
        assert_eq!(cache.len(), MAX_CACHED_AVATARS);
        assert_eq!(cache[0].path, "C:\\models\\coach.glb");
        assert_eq!(cache[0].name, "coach", "the first name wins");
        assert_eq!(
            cache[1].name, "role-0.glb",
            "a missing name falls back to the file name"
        );
        assert!(
            cache
                .iter()
                .all(|entry| !entry.path.trim().is_empty() && entry.name != "duplicate")
        );
    }

    #[test]
    fn save_then_load_preserves_every_partition() {
        let directory = tempdir().unwrap();
        let store = SessionStore::new(directory.path().join("session.json"));
        let expected = rich_snapshot();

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
    fn corrupt_json_falls_back_to_defaults_and_keeps_a_backup() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        fs::write(&path, b"{ this is not json").unwrap();

        let outcome = SessionStore::new(&path).load();

        assert_eq!(outcome.status, LoadStatus::Corrupt);
        assert_eq!(outcome.session, SessionSnapshot::default());
        let backup = directory.path().join("session.json.corrupt.bak");
        assert_eq!(fs::read(&backup).unwrap(), b"{ this is not json");
        assert!(!path.exists(), "the corrupt original is moved aside");
        // Next load sees a missing file, not the same corruption again.
        assert_eq!(SessionStore::new(&path).load().status, LoadStatus::Missing);
    }

    #[test]
    fn non_utf8_file_falls_back_to_defaults() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        fs::write(&path, [0xff, 0xfe, 0x00, 0x80]).unwrap();

        let outcome = SessionStore::new(&path).load();

        assert_eq!(outcome.status, LoadStatus::Corrupt);
        assert_eq!(outcome.session, SessionSnapshot::default());
        assert!(directory.path().join("session.json.corrupt.bak").exists());
    }

    #[test]
    fn unsupported_version_falls_back_to_defaults_and_keeps_a_backup() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        fs::write(&path, br#"{"version":999,"safety":{"acknowledged":true}}"#).unwrap();

        let outcome = SessionStore::new(&path).load();

        assert_eq!(outcome.status, LoadStatus::UnsupportedVersion);
        assert_eq!(outcome.session, SessionSnapshot::default());
        assert!(directory.path().join("session.json.corrupt.bak").exists());
    }

    #[test]
    fn corrupt_backups_rotate_and_keep_only_the_newest_three() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        let store = SessionStore::new(&path);

        for round in 1..=4 {
            fs::write(&path, format!("corrupt-{round}")).unwrap();
            assert_eq!(store.load().status, LoadStatus::Corrupt);
        }

        assert_eq!(
            fs::read_to_string(directory.path().join("session.json.corrupt.bak")).unwrap(),
            "corrupt-4"
        );
        assert_eq!(
            fs::read_to_string(directory.path().join("session.json.corrupt.bak.1")).unwrap(),
            "corrupt-3"
        );
        assert_eq!(
            fs::read_to_string(directory.path().join("session.json.corrupt.bak.2")).unwrap(),
            "corrupt-2"
        );
        assert!(!directory.path().join("session.json.corrupt.bak.3").exists());
    }

    #[test]
    fn v1_files_migrate_in_memory_and_the_next_save_writes_v2() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        fs::write(
            &path,
            br#"{"version":1,"safety_acknowledged":true,"preferences":{"target_reps":12,"rest_seconds":90}}"#,
        )
        .unwrap();
        let store = SessionStore::new(&path);

        let outcome = store.load();

        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert!(outcome.session.safety.acknowledged);
        assert_eq!(outcome.session.safety.policy_version, SAFETY_POLICY_VERSION);
        assert_eq!(
            outcome.session.safety.acknowledged_version, 0,
            "a v1 user has not acknowledged any numbered policy yet"
        );
        assert_eq!(outcome.session.training.target_reps, 12);
        assert_eq!(outcome.session.training.rest_seconds, 90);
        assert_eq!(outcome.session.training.sets, 3);

        store.save(&outcome.session).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(value["version"], 2);
        assert_eq!(value["safety"]["acknowledged"], true);
        assert_eq!(value["safety"]["acknowledged_version"], 0);
        assert_eq!(value["training"]["target_reps"], 12);
        assert!(value.get("safety_acknowledged").is_none());
        assert!(value.get("preferences").is_none());
    }

    #[test]
    fn v1_partial_files_use_defaults_for_missing_fields() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        fs::write(&path, br#"{"version":1,"preferences":{"target_reps":11}}"#).unwrap();

        let outcome = SessionStore::new(&path).load();

        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert!(!outcome.session.safety.acknowledged);
        assert_eq!(outcome.session.training.target_reps, 11);
        assert_eq!(outcome.session.training.rest_seconds, 60);
    }

    #[test]
    fn v2_out_of_range_values_are_clamped_on_load() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        fs::write(
            &path,
            br#"{"version":2,"safety":{"acknowledged":true},"training":{"sets":99,"target_reps":99,"rest_seconds":5,"inter_exercise_rest_seconds":9999,"demo_mode":"bogus"},"voice":{"volume":8.0,"rate":"turbo"}}"#,
        )
        .unwrap();

        let outcome = SessionStore::new(&path).load();

        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert!(outcome.session.safety.acknowledged);
        assert_eq!(outcome.session.safety.policy_version, SAFETY_POLICY_VERSION);
        assert_eq!(outcome.session.training.sets, 5);
        assert_eq!(outcome.session.training.target_reps, 12);
        assert_eq!(outcome.session.training.rest_seconds, 60);
        assert_eq!(outcome.session.training.inter_exercise_rest_seconds, 600);
        assert_eq!(outcome.session.training.demo_mode, DemoMode::Full);
        assert_eq!(outcome.session.voice.volume, 1.0);
        assert_eq!(outcome.session.voice.rate, VoiceRate::Normal);
        assert!(outcome.session.training.auto_countdown);
        assert!(outcome.session.camera.mirror);
    }

    #[test]
    fn v2_partial_files_use_partition_defaults() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        fs::write(&path, br#"{"version":2,"training":{"target_reps":11}}"#).unwrap();

        let outcome = SessionStore::new(&path).load();

        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert_eq!(outcome.session.training.target_reps, 11);
        assert_eq!(outcome.session.training.rest_seconds, 60);
        assert_eq!(outcome.session.training.sets, 3);
        assert!(outcome.session.voice.demo_voice);
        assert!(outcome.session.ui.fullscreen_on_workout);
        assert!(
            outcome.session.onboarding.is_first_run(),
            "a file written before #38 has not seen the device check"
        );
    }

    #[test]
    fn the_onboarding_marker_defaults_to_first_run_and_survives_a_restart() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");

        let fresh = SessionStore::new(&path).load();
        assert_eq!(fresh.status, LoadStatus::Missing);
        assert!(fresh.session.onboarding.is_first_run());

        {
            let store = SessionStore::new(&path);
            let mut session = SessionSnapshot::new(true, WorkoutPreferences::default());
            assert!(session.onboarding.is_first_run());
            session.onboarding.done = true;
            store.save(&session).unwrap();
        }

        let restarted = SessionStore::new(&path).load();
        assert_eq!(restarted.status, LoadStatus::Loaded);
        assert!(restarted.session.onboarding.done);
        assert!(!restarted.session.onboarding.is_first_run());

        // A wrongly typed flag is rejected instead of guessed at, and unknown
        // extra fields next to it are ignored like every other partition.
        fs::write(&path, br#"{"version":2,"onboarding":{"done":"yes"}}"#).unwrap();
        assert_eq!(
            SessionStore::new(&path).load().status,
            LoadStatus::Corrupt,
            "a wrongly typed flag falls back instead of guessing"
        );
        fs::write(&path, br#"{"version":2,"onboarding":{"done":true,"x":1}}"#).unwrap();
        assert!(SessionStore::new(&path).load().session.onboarding.done);
    }

    #[test]
    fn written_file_contains_version_two_partitions() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        SessionStore::new(&path)
            .save(&SessionSnapshot::default())
            .unwrap();

        let value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();

        assert_eq!(value["version"], SCHEMA_VERSION);
        for partition in [
            "safety",
            "onboarding",
            "training",
            "camera",
            "voice",
            "avatar",
            "ui",
        ] {
            assert!(value.get(partition).is_some(), "missing {partition}");
        }
        assert_eq!(value["onboarding"]["done"], false);
        assert_eq!(value["safety"]["acknowledged"], false);
        assert_eq!(value["safety"]["policy_version"], SAFETY_POLICY_VERSION);
        assert_eq!(value["safety"]["acknowledged_version"], 0);
        assert_eq!(value["training"]["target_reps"], 10);
        assert_eq!(value["training"]["demo_mode"], "full");
        assert_eq!(value["voice"]["rate"], "normal");
        assert_eq!(value["avatar"]["cache"], serde_json::json!([]));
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
    fn a_half_written_temporary_file_never_becomes_the_session_file() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        let store = SessionStore::new(&path);
        let good = rich_snapshot();
        store.save(&good).unwrap();
        let good_bytes = fs::read(&path).unwrap();

        // Simulate a crash mid-write: a truncated temp file sits next to the
        // last good file and rename never happens.
        let temporary = temporary_path_for(&path);
        fs::write(&temporary, &good_bytes[..good_bytes.len() / 2]).unwrap();

        let outcome = store.load();
        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert_eq!(outcome.session, good);
        assert_eq!(fs::read(&path).unwrap(), good_bytes);

        // The next successful save reuses/cleans the same temp path.
        store.save(&SessionSnapshot::default()).unwrap();
        assert!(!temporary.exists());
        assert_eq!(store.load().session, SessionSnapshot::default());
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

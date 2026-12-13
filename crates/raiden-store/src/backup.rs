//! Local backup export, replace-style import and data cleanup (#46).
//!
//! The backup is one JSON document holding the three data partitions exactly
//! as the app can restore them:
//!
//! ```text
//! {
//!   "app": "raiden-health",
//!   "schema_version": 1,
//!   "exported_at": "2026-12-13T10:00:00+08:00",
//!   "session": { "version": 2, ... },
//!   "plans":   { "version": 1, ... },
//!   "history": { "version": 2, ... }
//! }
//! ```
//!
//! Import is **replace style, never merge**: the whole document is validated
//! first (app marker, backup schema, each partition's version and full
//! decodability). Only then are the current three files copied to
//! `<file>.<timestamp>.bak` (newest [`IMPORT_BACKUP_COUNT`] kept), and only
//! then are the three files replaced with same-directory temporary files +
//! renames. Any validation failure leaves every existing byte untouched; a
//! write failure rolls the files back from the bytes captured before the
//! first replacement.
//!
//! Backups never carry model bytes or the role cache: `avatar.cached_file`
//! is cleared and `avatar.cache` is emptied when the session partition is
//! exported. The current role path stays because a restore on another
//! machine must be able to detect that the file is missing and fall back to
//! the built-in character (ADR-0011).

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use raiden_history::TrainingHistory;
use raiden_plan::PlanLibrary;
use serde_json::Value;

use crate::history_store::{
    HISTORY_SCHEMA_VERSION, HistoryDecodeError, decode_history_value, history_bytes, history_value,
};
use crate::plans_store::{
    PLANS_SCHEMA_VERSION, PlansDecodeError, decode_plans_value, plans_bytes, plans_value,
};
use crate::session_store::{
    SCHEMA_VERSION, SessionDecodeError, SessionSnapshot, SessionStore, StoreError,
    decode_session_value, session_bytes, session_value, write_atomic,
};

/// Marker written into every backup (`app`).
pub const BACKUP_APP: &str = "raiden-health";
/// Current backup document schema version (`schema_version`).
pub const BACKUP_SCHEMA_VERSION: u32 = 1;
/// Number of timestamped pre-import backups kept per data file (newest first).
pub const IMPORT_BACKUP_COUNT: usize = 3;

/// Everything a successful import restored, plus the copies written first.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportOutcome {
    /// Session restored from the backup.
    pub session: SessionSnapshot,
    /// Plan library and progress restored from the backup.
    pub plans: PlanLibrary,
    /// Training history restored from the backup.
    pub history: TrainingHistory,
    /// Timestamped copies of the three replaced files (newest last), in the
    /// order `session.json`, `plans.json`, `history.json`. Files that did not
    /// exist before the import have no entry.
    pub backups: Vec<PathBuf>,
}

/// Why an export or an import could not be completed.
#[derive(Debug)]
pub enum BackupError {
    /// Serializing or writing a local file failed.
    Io(io::Error),
    /// The chosen file is not valid JSON.
    NotJson,
    /// The chosen file is JSON but not a raiden-health backup.
    WrongApp,
    /// A required top-level field is missing.
    MissingField(&'static str),
    /// The backup was written by a newer/unknown backup schema.
    UnsupportedSchemaVersion(u64),
    /// One partition has an unsupported version.
    UnsupportedPartitionVersion {
        /// `session`, `plans` or `history`.
        partition: &'static str,
        /// Version found in the file (`0` when unreadable/missing).
        found: u64,
        /// Version this build writes.
        supported: u32,
    },
    /// One partition cannot be restored.
    InvalidPartition {
        /// `session`, `plans` or `history`.
        partition: &'static str,
        /// Short Chinese reason, e.g. 「包含无法识别的计划或动作」.
        reason: &'static str,
    },
    /// An existing data file could not be read before the import started.
    LocalFileUnreadable {
        /// Data file name, e.g. `session.json`.
        file: &'static str,
        /// Underlying I/O error.
        error: io::Error,
    },
    /// Copying an existing file to its timestamped backup failed.
    BackupWriteFailed(io::Error),
    /// Replacing the data files failed; the previous files were restored.
    ReplaceRolledBack(io::Error),
}

impl fmt::Display for BackupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "local data I/O failed: {error}"),
            Self::NotJson => write!(formatter, "file is not valid JSON"),
            Self::WrongApp => write!(formatter, "not a raiden-health backup"),
            Self::MissingField(field) => write!(formatter, "missing backup field {field}"),
            Self::UnsupportedSchemaVersion(found) => {
                write!(formatter, "unsupported backup schema {found}")
            }
            Self::UnsupportedPartitionVersion {
                partition,
                found,
                supported,
            } => write!(
                formatter,
                "unsupported {partition} version {found} (supported {supported})"
            ),
            Self::InvalidPartition { partition, reason } => {
                write!(formatter, "invalid {partition} partition: {reason}")
            }
            Self::LocalFileUnreadable { file, error } => {
                write!(formatter, "cannot read {file}: {error}")
            }
            Self::BackupWriteFailed(error) => write!(formatter, "cannot write backup: {error}"),
            Self::ReplaceRolledBack(error) => {
                write!(formatter, "replace failed and was rolled back: {error}")
            }
        }
    }
}

impl std::error::Error for BackupError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error)
            | Self::LocalFileUnreadable { error, .. }
            | Self::BackupWriteFailed(error)
            | Self::ReplaceRolledBack(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for BackupError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<StoreError> for BackupError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Io(error) => Self::Io(error),
            StoreError::Encode(error) => Self::Io(io::Error::other(error)),
        }
    }
}

impl BackupError {
    /// Complete Chinese sentence for the settings page, always stating
    /// whether the existing data was touched.
    pub fn user_message(&self) -> String {
        match self {
            Self::Io(error) => {
                format!("读写本机数据时出错：{error}；现有数据没有改动，可以稍后再试。")
            }
            Self::NotJson => {
                "这个文件不是有效的 JSON，可能选错了文件；现有数据没有改动。".to_string()
            }
            Self::WrongApp => "这个文件不是 raiden-health 的备份；现有数据没有改动。".to_string(),
            Self::MissingField(field) => {
                format!("备份缺少「{field}」，不是完整的 raiden-health 备份；现有数据没有改动。")
            }
            Self::UnsupportedSchemaVersion(found) => format!(
                "备份格式版本是 {found}，当前应用支持 {BACKUP_SCHEMA_VERSION}；现有数据没有改动。升级应用后再导入这份备份。"
            ),
            Self::UnsupportedPartitionVersion {
                partition,
                found,
                supported,
            } => {
                if *found == 0 {
                    format!(
                        "备份里的「{partition}」缺少可识别的版本号，当前应用只支持 {supported}；现有数据没有改动。"
                    )
                } else {
                    format!(
                        "备份里的「{partition}」版本是 {found}，当前应用只支持 {supported}；现有数据没有改动。"
                    )
                }
            }
            Self::InvalidPartition { partition, reason } => {
                format!("备份里的「{partition}」内容无法还原：{reason}；现有数据没有改动。")
            }
            Self::LocalFileUnreadable { file, error } => format!(
                "本机现有的「{file}」这次读不出来（{error}）；为了避免覆盖它还留在原处的数据，导入已取消。"
            ),
            Self::BackupWriteFailed(error) => format!(
                "无法创建导入前的备份文件：{error}；现有数据没有改动，请检查磁盘空间或文件夹权限。"
            ),
            Self::ReplaceRolledBack(error) => format!(
                "替换本机数据时写入失败：{error}；已尝试还原导入前的三份文件，原有备份文件仍保留。"
            ),
        }
    }
}

/// Renders the single-file backup for the current in-memory data.
///
/// `exported_at` is supplied by the app (this crate never reads the clock) in
/// RFC 3339 form. The document is canonical: each partition is re-serialized
/// from the values the app is running with, so an export can always be
/// imported again.
pub fn export_backup(
    session: &SessionSnapshot,
    plans: &PlanLibrary,
    history: &TrainingHistory,
    exported_at: &str,
) -> Result<String, BackupError> {
    let session = without_role_cache(session_value(session)?);
    let document = serde_json::json!({
        "app": BACKUP_APP,
        "schema_version": BACKUP_SCHEMA_VERSION,
        "exported_at": exported_at,
        "session": session,
        "plans": plans_value(plans)?,
        "history": history_value(history)?,
    });
    let mut text = serde_json::to_string_pretty(&document).map_err(io::Error::other)?;
    text.push('\n');
    Ok(text)
}

/// Drops the machine-local role cache from the exported session.
///
/// The cache is an index of files on this machine (`avatar.cache`) plus the
/// per-run copy name (`avatar.cached_file`); neither is data worth restoring
/// elsewhere, and model bytes are never part of any JSON. The selected role
/// path stays so the importer can detect a missing file and fall back.
fn without_role_cache(mut session: Value) -> Value {
    if let Some(avatar) = session.get_mut("avatar").and_then(Value::as_object_mut) {
        avatar.insert("cached_file".to_string(), Value::Null);
        avatar.insert("cache".to_string(), Value::Array(Vec::new()));
    }
    session
}

impl SessionStore {
    /// Validates `bytes` as a whole, backs up the current three files with
    /// `stamp`, then atomically replaces them.
    ///
    /// `stamp` becomes the file-name tag, e.g. `2026-12-13T100000` →
    /// `session.json.2026-12-13T100000.bak`. Only characters that are safe in
    /// a file name are kept.
    pub fn import_backup(&self, bytes: &[u8], stamp: &str) -> Result<ImportOutcome, BackupError> {
        let (session, plans, history) = validate_backup(bytes)?;
        let replacements = Replacements {
            entries: [
                (
                    self.path().to_path_buf(),
                    "session.json",
                    session_bytes(&session)?,
                ),
                (self.plans_path(), "plans.json", plans_bytes(&plans)?),
                (
                    self.history_path(),
                    "history.json",
                    history_bytes(&history)?,
                ),
            ],
        };

        // Capture every original before touching anything, so a failed
        // replacement can always be undone.
        let originals = replacements.capture()?;
        let backups = replacements.back_up(stamp, &originals)?;
        replacements.replace(&originals)?;

        Ok(ImportOutcome {
            session,
            plans,
            history,
            backups,
        })
    }

    /// Clears `history.json` only. Plans and settings are not touched.
    pub fn clear_history(&self) -> Result<(), StoreError> {
        self.save_history(&TrainingHistory::new())
    }

    /// Resets all three files to the values a fresh install would write,
    /// including clearing the persisted role selection.
    pub fn reset_to_factory_defaults(&self) -> Result<(), StoreError> {
        self.save(&SessionSnapshot::default())?;
        self.save_plans(&PlanLibrary::new())?;
        self.save_history(&TrainingHistory::new())
    }
}

/// The three destination files and their new canonical bytes.
struct Replacements {
    entries: [(PathBuf, &'static str, Vec<u8>); 3],
}

impl Replacements {
    /// Reads whatever exists right now; `None` means the file is absent.
    fn capture(&self) -> Result<[Option<Vec<u8>>; 3], BackupError> {
        let mut originals: [Option<Vec<u8>>; 3] = Default::default();
        for (index, (path, file, _)) in self.entries.iter().enumerate() {
            originals[index] = match fs::read(path) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => {
                    return Err(BackupError::LocalFileUnreadable { file, error });
                }
            };
        }
        Ok(originals)
    }

    /// Writes `<file>.<stamp>.bak` copies (newest 3 kept) for every file that
    /// existed before the import.
    fn back_up(
        &self,
        stamp: &str,
        originals: &[Option<Vec<u8>>; 3],
    ) -> Result<Vec<PathBuf>, BackupError> {
        let stamp = safe_stamp(stamp);
        let mut backups = Vec::new();
        for ((path, _, _), original) in self.entries.iter().zip(originals) {
            let Some(bytes) = original else {
                continue;
            };
            let backup = import_backup_path(path, &stamp);
            fs::write(&backup, bytes).map_err(BackupError::BackupWriteFailed)?;
            rotate_import_backups(path).map_err(BackupError::BackupWriteFailed)?;
            backups.push(backup);
        }
        Ok(backups)
    }

    /// Atomically replaces the three files; undoes all of them on failure.
    fn replace(&self, originals: &[Option<Vec<u8>>; 3]) -> Result<(), BackupError> {
        for (path, _, bytes) in &self.entries {
            if let Err(error) = write_atomic(path, bytes) {
                let error = match error {
                    StoreError::Io(error) => error,
                    StoreError::Encode(error) => io::Error::other(error),
                };
                self.roll_back(originals);
                return Err(BackupError::ReplaceRolledBack(error));
            }
        }
        Ok(())
    }

    /// Best-effort restore of the captured bytes. Files that did not exist
    /// before are removed again.
    fn roll_back(&self, originals: &[Option<Vec<u8>>; 3]) {
        for ((path, _, _), original) in self.entries.iter().zip(originals) {
            match original {
                Some(bytes) => {
                    let _ = write_atomic(path, bytes);
                }
                None => {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
}

/// Validates the whole document, returning the three decoded partitions.
fn validate_backup(
    bytes: &[u8],
) -> Result<(SessionSnapshot, PlanLibrary, TrainingHistory), BackupError> {
    let document: Value = serde_json::from_slice(bytes).map_err(|_| BackupError::NotJson)?;
    let object = document.as_object().ok_or(BackupError::NotJson)?;

    match object.get("app") {
        None => return Err(BackupError::MissingField("app")),
        Some(value) if value.as_str() != Some(BACKUP_APP) => return Err(BackupError::WrongApp),
        Some(_) => {}
    }
    let schema_version = object
        .get("schema_version")
        .and_then(Value::as_u64)
        .ok_or(BackupError::MissingField("schema_version"))?;
    if schema_version != u64::from(BACKUP_SCHEMA_VERSION) {
        return Err(BackupError::UnsupportedSchemaVersion(schema_version));
    }
    for field in ["session", "plans", "history"] {
        if object.get(field).is_none() {
            return Err(BackupError::MissingField(field));
        }
    }

    let session_value = object.get("session").expect("checked above");
    if !session_value.is_object() {
        return Err(BackupError::MissingField("session"));
    }
    let session = decode_session_value(session_value).map_err(|error| match error {
        SessionDecodeError::UnsupportedVersion(found) => BackupError::UnsupportedPartitionVersion {
            partition: "session",
            found,
            supported: SCHEMA_VERSION,
        },
        SessionDecodeError::Malformed => BackupError::InvalidPartition {
            partition: "session",
            reason: "字段缺失或类型不符",
        },
    })?;

    let plans_value = object.get("plans").expect("checked above");
    let plans = decode_plans_value(plans_value).map_err(|error| match error {
        PlansDecodeError::UnsupportedVersion(found) => BackupError::UnsupportedPartitionVersion {
            partition: "plans",
            found,
            supported: PLANS_SCHEMA_VERSION,
        },
        PlansDecodeError::Malformed => BackupError::InvalidPartition {
            partition: "plans",
            reason: "不是有效的计划文件结构",
        },
        PlansDecodeError::InvalidPlan => BackupError::InvalidPartition {
            partition: "plans",
            reason: "包含无法识别的计划或动作",
        },
        PlansDecodeError::InvalidProgress => BackupError::InvalidPartition {
            partition: "plans",
            reason: "包含无法对应的计划进度",
        },
    })?;

    let history_value = object.get("history").expect("checked above");
    let history = decode_history_value(history_value).map_err(|error| match error {
        HistoryDecodeError::UnsupportedVersion(found) => BackupError::UnsupportedPartitionVersion {
            partition: "history",
            found,
            supported: HISTORY_SCHEMA_VERSION,
        },
        HistoryDecodeError::Malformed => BackupError::InvalidPartition {
            partition: "history",
            reason: "不是有效的训练记录结构",
        },
        HistoryDecodeError::InvalidRecord => BackupError::InvalidPartition {
            partition: "history",
            reason: "包含无法还原的训练记录",
        },
    })?;

    Ok((session, plans, history))
}

/// `session.json` → `session.json.2026-12-13T100000.bak`.
fn import_backup_path(path: &Path, stamp: &str) -> PathBuf {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "data.json".to_string());
    path.with_file_name(format!("{file_name}.{stamp}.bak"))
}

/// Keeps only the newest [`IMPORT_BACKUP_COUNT`] pre-import backups of one
/// data file. The file just written sorts as the newest.
fn rotate_import_backups(path: &Path) -> io::Result<()> {
    let Some(directory) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    else {
        return Ok(());
    };
    let data_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut names: Vec<String> = fs::read_dir(directory)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .filter(|name| is_import_backup_name(name, &data_name))
        .collect();
    names.sort_unstable();
    names.reverse();
    for name in names.into_iter().skip(IMPORT_BACKUP_COUNT) {
        let _ = fs::remove_file(directory.join(name));
    }
    Ok(())
}

/// Whether `name` is `<data_name>.<15-char stamp>.bak` and not a
/// `.corrupt.bak` / `.corrupt.bak.N` file.
fn is_import_backup_name(name: &str, data_name: &str) -> bool {
    let prefix = format!("{data_name}.");
    let Some(rest) = name.strip_prefix(&prefix) else {
        return false;
    };
    let Some(stamp) = rest.strip_suffix(".bak") else {
        return false;
    };
    stamp.len() == 17
        && stamp
            .chars()
            .enumerate()
            .all(|(index, character)| match index {
                4 | 7 => character == '-',
                10 => character == 'T',
                _ => character.is_ascii_digit(),
            })
}

/// Keeps only characters that are safe inside a file name; never empty.
fn safe_stamp(stamp: &str) -> String {
    let filtered: String = stamp
        .chars()
        .filter(|character| {
            character.is_ascii_digit() || matches!(character, '-' | 'T' | '_' | '.')
        })
        .collect();
    if filtered.is_empty() {
        "backup".to_string()
    } else {
        filtered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_exercise::ExerciseId;
    use raiden_history::{Feel, PlanSnapshot, RecordMode, SetMetrics, TrainingRecord};
    use raiden_plan::{
        AttemptMode, BUILTIN_SQUAT_7D_ID, ExerciseAttempt, Plan, PlanDay, PlanExercise, Schedule,
    };
    use tempfile::tempdir;

    use crate::session_store::{CachedAvatar, VoiceRate};

    fn store_in(directory: &tempfile::TempDir) -> SessionStore {
        SessionStore::new(directory.path().join("session.json"))
    }

    fn rich_session() -> SessionSnapshot {
        let mut session =
            SessionSnapshot::new(true, raiden_domain::WorkoutPreferences::new(11, 75));
        session.onboarding.done = true;
        session.training.sets = 4;
        session.training.demo_mode = raiden_exercise::DemoMode::Brief;
        session.camera.device_id = Some("cam-2".to_string());
        session.voice.rate = VoiceRate::Slow;
        session.voice.vits_dir = Some("C:\\models\\vits".to_string());
        session.avatar.selected_path = Some("C:\\models\\coach.glb".to_string());
        session.avatar.cached_file = Some("run-abc.glb".to_string());
        session.avatar.cache = vec![CachedAvatar {
            path: "C:\\models\\coach.glb".to_string(),
            name: "coach.glb".to_string(),
            size_bytes: 2_048,
        }];
        session.ui.large_text = true;
        session
    }

    fn rich_plans() -> PlanLibrary {
        let mut library = PlanLibrary::new();
        library
            .enable_template(BUILTIN_SQUAT_7D_ID, "user-a")
            .unwrap();
        library
            .record_day_attempt(
                "user-a",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(ExerciseId::GobletSquat, 3)],
            )
            .unwrap();
        library
            .record_day_attempt(
                "user-a",
                1,
                AttemptMode::DemoOnly,
                &[ExerciseAttempt::completed(ExerciseId::GobletSquat, 2)],
            )
            .unwrap();
        let custom = Plan {
            id: "custom-b".to_string(),
            name: "我的双动作".to_string(),
            schedule: Schedule::Sequential,
            repeats: false,
            description_zh: String::new(),
            source_template_id: None,
            days: vec![PlanDay::with_inter_exercise_rest(
                vec![
                    PlanExercise::new(ExerciseId::GobletSquat, 3, 10, 75)
                        .with_weight_note(Some("当前用 4 kg".to_string())),
                    PlanExercise::new(ExerciseId::BicepsCurl, 3, 12, 90),
                ],
                90,
            )],
        };
        library.add_plan(custom).unwrap();
        library
            .record_day_attempt(
                "custom-b",
                0,
                AttemptMode::Assessed,
                &[
                    ExerciseAttempt::completed(ExerciseId::GobletSquat, 2),
                    ExerciseAttempt::skipped(ExerciseId::BicepsCurl),
                ],
            )
            .unwrap();
        library.set_paused("custom-b", true).unwrap();
        library.set_rest_day("user-a", "2026-12-13").unwrap();
        library.activate_plan("user-a").unwrap();
        library
    }

    fn metrics(reps: u8) -> SetMetrics {
        SetMetrics {
            target_reps: 10,
            reps,
            values: [0.8, 0.1, 0.0],
            average_phase_seconds: [1.9, 1.1],
        }
    }

    fn rich_history() -> TrainingHistory {
        let assessed = TrainingRecord::new(
            3,
            1_800_000_000,
            1_800_000_300,
            ExerciseId::GobletSquat,
            Some(PlanSnapshot::new("user-a", "入门稳态", 1)),
            RecordMode::Assessed,
            3,
            vec![metrics(10), metrics(10), metrics(8)],
        )
        .unwrap()
        .with_feel(Some(Feel::Good))
        .with_note(Some("今天用 4 kg".to_string()));
        let demo = TrainingRecord::new(
            4,
            1_800_001_000,
            1_800_001_120,
            ExerciseId::GobletSquat,
            Some(PlanSnapshot::new("user-a", "入门稳态", 2)),
            RecordMode::DemoOnly,
            2,
            vec![metrics(10), metrics(9)],
        )
        .unwrap();
        TrainingHistory::from_records([assessed, demo])
    }

    fn seed(
        store: &SessionStore,
        session: &SessionSnapshot,
        plans: &PlanLibrary,
        history: &TrainingHistory,
    ) {
        store.save(session).unwrap();
        store.save_plans(plans).unwrap();
        store.save_history(history).unwrap();
    }

    /// The session as a restore is expected to come back: sanitized, with the
    /// machine-local role cache removed by the export.
    fn restored_session(session: &SessionSnapshot) -> SessionSnapshot {
        let mut expected = session.clone().sanitized();
        expected.avatar.cached_file = None;
        expected.avatar.cache.clear();
        expected
    }

    fn snapshot_bytes(store: &SessionStore) -> [Vec<u8>; 3] {
        [
            fs::read(store.path()).unwrap(),
            fs::read(store.plans_path()).unwrap(),
            fs::read(store.history_path()).unwrap(),
        ]
    }

    fn document_for(
        session: &SessionSnapshot,
        plans: &PlanLibrary,
        history: &TrainingHistory,
    ) -> Vec<u8> {
        export_backup(session, plans, history, "2026-12-13T10:00:00+08:00")
            .unwrap()
            .into_bytes()
    }

    /// Changes one field of an otherwise valid exported document.
    fn mutate(bytes: &[u8], edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
        let mut value: Value = serde_json::from_slice(bytes).unwrap();
        edit(&mut value);
        serde_json::to_vec(&value).unwrap()
    }

    #[test]
    fn the_export_has_the_app_schema_time_and_three_complete_partitions() {
        let text = export_backup(
            &rich_session(),
            &rich_plans(),
            &rich_history(),
            "2026-12-13T10:00:00+08:00",
        )
        .unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();

        assert_eq!(value["app"], "raiden-health");
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["exported_at"], "2026-12-13T10:00:00+08:00");
        assert_eq!(value["session"]["version"], 2);
        assert_eq!(value["plans"]["version"], 1);
        assert_eq!(value["history"]["version"], 2);
        for partition in [
            "safety",
            "onboarding",
            "training",
            "camera",
            "voice",
            "avatar",
            "ui",
        ] {
            assert!(
                value["session"].get(partition).is_some(),
                "session.{partition} is complete"
            );
        }
        assert_eq!(value["session"]["onboarding"]["done"], true);
        assert_eq!(value["plans"]["active_plan_id"], "user-a");
        assert_eq!(
            value["plans"]["progress"].as_array().unwrap().len(),
            2,
            "progress for both persisted plans"
        );
        assert_eq!(value["history"]["records"].as_array().unwrap().len(), 2);
        assert_eq!(value["history"]["records"][1]["mode"], "demo_only");
        assert_eq!(
            value["history"]["records"][0]["plan"]["plan_name"],
            "入门稳态"
        );
    }

    #[test]
    fn the_export_never_embeds_model_bytes_or_the_role_cache() {
        let session = rich_session();
        let value: Value = serde_json::from_str(
            &export_backup(&session, &rich_plans(), &rich_history(), "now").unwrap(),
        )
        .unwrap();

        assert_eq!(
            value["session"]["avatar"]["selected_path"], "C:\\models\\coach.glb",
            "the current role path is kept so a restore can detect a missing file"
        );
        assert_eq!(
            value["session"]["avatar"]["cached_file"],
            Value::Null,
            "the per-run cache file is machine-local"
        );
        assert_eq!(value["session"]["avatar"]["cache"], serde_json::json!([]));
        assert!(
            !value.to_string().contains("run-abc.glb"),
            "no cache entry or cache file name may be exported"
        );
        assert!(
            !value.to_string().contains("avatar-cache"),
            "the model cache directory is never referenced"
        );
        assert!(
            serde_json::to_vec(&value).unwrap().len() < 64 * 1024,
            "a settings/plans/history backup stays a small JSON document"
        );
    }

    #[test]
    fn an_export_import_round_trip_restores_every_partition_field_by_field() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let session = rich_session();
        let plans = rich_plans();
        let history = rich_history();
        seed(&store, &session, &plans, &history);
        let exported = document_for(&session, &plans, &history);

        // Clear everything, then import the backup.
        store.save(&SessionSnapshot::default()).unwrap();
        store.save_plans(&PlanLibrary::new()).unwrap();
        store.save_history(&TrainingHistory::new()).unwrap();
        assert_eq!(store.load().session, SessionSnapshot::default());

        let outcome = store.import_backup(&exported, "2026-12-13T100500").unwrap();

        assert_eq!(outcome.session, restored_session(&session));
        assert_eq!(outcome.plans, plans);
        assert_eq!(outcome.history, history);
        assert_eq!(store.load().session, restored_session(&session));
        assert_eq!(store.load_plans().library, plans);
        assert_eq!(store.load_history().history, history);
        // Plan progress, not just the plan list, survives.
        let restored = store.load_plans().library;
        let progress = restored.progress_for("user-a").unwrap();
        assert_eq!(progress.next_day_index(), 2);
        assert!(restored.is_rest_day("user-a", "2026-12-13"));
        assert!(restored.progress_for("custom-b").unwrap().paused());
        // demo_only history rows survive with their mode.
        let modes: Vec<RecordMode> = store
            .load_history()
            .history
            .records()
            .map(TrainingRecord::mode)
            .collect();
        assert_eq!(modes, vec![RecordMode::Assessed, RecordMode::DemoOnly]);

        // A fresh export of the restored data equals the original document,
        // except for the export timestamp.
        let re_exported = document_for(&outcome.session, &outcome.plans, &outcome.history);
        let before: Value = serde_json::from_slice(&exported).unwrap();
        let after: Value = serde_json::from_slice(&re_exported).unwrap();
        for partition in ["app", "schema_version", "session", "plans", "history"] {
            assert_eq!(
                before[partition], after[partition],
                "{partition} round-trips"
            );
        }
    }

    #[test]
    fn every_invalid_document_is_rejected_whole_and_existing_bytes_stay_untouched() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let session = rich_session();
        let plans = rich_plans();
        let history = rich_history();
        seed(&store, &session, &plans, &history);
        let before = snapshot_bytes(&store);
        let valid = document_for(&session, &plans, &history);

        let not_json = b"{ this is not json".to_vec();
        let missing_field = mutate(&valid, |value| {
            value.as_object_mut().unwrap().remove("history");
        });
        let wrong_app = mutate(&valid, |value| {
            value["app"] = serde_json::json!("other-app");
        });
        let future_schema = mutate(&valid, |value| {
            value["schema_version"] = serde_json::json!(2);
        });
        let session_version = mutate(&valid, |value| {
            value["session"]["version"] = serde_json::json!(1);
        });
        let plans_version = mutate(&valid, |value| {
            value["plans"]["version"] = serde_json::json!(9);
        });
        let history_version = mutate(&valid, |value| {
            value["history"]["version"] = serde_json::json!(9);
        });
        let broken_session = mutate(&valid, |value| {
            value["session"]["training"]["sets"] = serde_json::json!("three");
        });
        let broken_plan = mutate(&valid, |value| {
            value["plans"]["plans"][0]["days"][0]["exercises"][0]["exercise_id"] =
                serde_json::json!("not_an_exercise");
        });
        let broken_history = mutate(&valid, |value| {
            value["history"]["records"][0]["mode"] = serde_json::json!("bogus");
        });

        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("not json", not_json),
            ("missing field", missing_field),
            ("wrong app", wrong_app),
            ("future schema", future_schema),
            ("session version", session_version),
            ("plans version", plans_version),
            ("history version", history_version),
            ("broken session", broken_session),
            ("broken plan", broken_plan),
            ("broken history", broken_history),
        ];

        for (label, bytes) in cases {
            let error = store
                .import_backup(&bytes, "2026-12-13T100000")
                .expect_err(label);
            assert!(
                error.user_message().contains("现有数据没有改动"),
                "{label}: {}",
                error.user_message()
            );
            assert_eq!(snapshot_bytes(&store), before, "{label} left data alone");
            let leftovers: Vec<_> = fs::read_dir(directory.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().contains(".bak"))
                .collect();
            assert!(
                leftovers.is_empty(),
                "{label} must not create pre-import backups"
            );
        }
    }

    #[test]
    fn the_error_messages_name_the_broken_part_and_the_supported_version() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let valid = document_for(&rich_session(), &rich_plans(), &rich_history());

        let e = store
            .import_backup(
                &mutate(&valid, |value| {
                    value["schema_version"] = serde_json::json!(7);
                }),
                "2026-12-13T100000",
            )
            .unwrap_err();
        assert!(matches!(e, BackupError::UnsupportedSchemaVersion(7)));
        assert!(e.user_message().contains("7"));
        assert!(e.user_message().contains("1"));

        let e = store
            .import_backup(
                &mutate(&valid, |value| {
                    value["plans"]["version"] = serde_json::json!(4);
                }),
                "2026-12-13T100000",
            )
            .unwrap_err();
        assert!(matches!(
            e,
            BackupError::UnsupportedPartitionVersion {
                partition: "plans",
                found: 4,
                supported: 1
            }
        ));
        assert!(e.user_message().contains("「plans」"));

        let e = store
            .import_backup(
                &mutate(&valid, |value| {
                    value["history"]["records"][0]["mode"] = serde_json::json!("bogus");
                }),
                "2026-12-13T100000",
            )
            .unwrap_err();
        assert!(matches!(
            e,
            BackupError::InvalidPartition {
                partition: "history",
                ..
            }
        ));
        assert!(e.user_message().contains("训练记录"));
    }

    #[test]
    fn a_valid_import_backs_up_first_and_keeps_only_the_newest_three() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let session = rich_session();
        let plans = rich_plans();
        let history = rich_history();
        seed(&store, &session, &plans, &history);

        // Export one document, then import it four times. Each import backs up
        // the state it is about to replace.
        let document = document_for(&session, &plans, &history);
        for stamp in [
            "2026-12-10T080000",
            "2026-12-11T080000",
            "2026-12-12T080000",
            "2026-12-13T080000",
        ] {
            let outcome = store.import_backup(&document, stamp).unwrap();
            assert_eq!(outcome.backups.len(), 3, "all three files existed");
            assert_eq!(
                outcome.backups[0].file_name().unwrap().to_string_lossy(),
                format!("session.json.{stamp}.bak")
            );
        }

        let names = |file: &str| -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(directory.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
                .filter(|name| name.starts_with(file) && name.ends_with(".bak"))
                .filter(|name| !name.contains("corrupt"))
                .collect();
            names.sort();
            names
        };
        assert_eq!(
            names("session.json"),
            vec![
                "session.json.2026-12-11T080000.bak".to_string(),
                "session.json.2026-12-12T080000.bak".to_string(),
                "session.json.2026-12-13T080000.bak".to_string(),
            ],
            "only the newest three pre-import backups remain"
        );
        assert_eq!(
            names("plans.json").len(),
            3,
            "plans backups keep the newest three"
        );
        assert_eq!(names("history.json").len(), 3);
    }

    #[test]
    fn corrupt_backups_and_pre_import_backups_are_rotated_independently() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let session = rich_session();
        let plans = rich_plans();
        let history = rich_history();

        // Four corrupt loads leave the newest three .corrupt.bak files.
        for round in 1..=4 {
            fs::write(store.path(), format!("corrupt-{round}")).unwrap();
            assert_eq!(store.load().status, crate::LoadStatus::Corrupt);
        }
        seed(&store, &session, &plans, &history);
        let document = document_for(&session, &plans, &history);
        for stamp in [
            "2026-12-10T080000",
            "2026-12-11T080000",
            "2026-12-12T080000",
            "2026-12-13T080000",
        ] {
            store.import_backup(&document, stamp).unwrap();
        }

        for name in [
            "session.json.corrupt.bak",
            "session.json.corrupt.bak.1",
            "session.json.corrupt.bak.2",
        ] {
            assert!(
                directory.path().join(name).exists(),
                "{name} survives imports"
            );
        }
        assert!(!directory.path().join("session.json.corrupt.bak.3").exists());
        let import_backups = fs::read_dir(directory.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                let name = entry.file_name().to_string_lossy().to_string();
                name.starts_with("session.json.2026") && name.ends_with(".bak")
            })
            .count();
        assert_eq!(
            import_backups, 3,
            "pre-import backups keep the newest three"
        );
        // The corrupt archive was not overwritten by the import backups.
        assert_eq!(
            fs::read_to_string(directory.path().join("session.json.corrupt.bak")).unwrap(),
            "corrupt-4"
        );
    }

    #[test]
    fn a_missing_data_file_is_not_backed_up_and_a_fresh_store_round_trips_defaults() {
        let exported = export_backup(
            &SessionSnapshot::default(),
            &PlanLibrary::new(),
            &TrainingHistory::new(),
            "2026-12-13T10:00:00+08:00",
        )
        .unwrap();

        let target = tempdir().unwrap();
        let store = store_in(&target);
        let outcome = store
            .import_backup(exported.as_bytes(), "2026-12-13T101500")
            .unwrap();

        assert!(
            outcome.backups.is_empty(),
            "nothing existed, so there is nothing to back up"
        );
        assert!(fs::read_dir(target.path()).unwrap().count() == 3);
        assert_eq!(outcome.session, SessionSnapshot::default());
        assert_eq!(outcome.plans, PlanLibrary::new());
        assert_eq!(outcome.history, TrainingHistory::new());
        assert_eq!(store.load().session, SessionSnapshot::default());
    }

    #[test]
    fn clearing_history_leaves_plans_and_settings_bytes_untouched() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        seed(&store, &rich_session(), &rich_plans(), &rich_history());
        let [session_before, plans_before, _] = snapshot_bytes(&store);

        store.clear_history().unwrap();

        assert_eq!(fs::read(store.path()).unwrap(), session_before);
        assert_eq!(fs::read(store.plans_path()).unwrap(), plans_before);
        assert_eq!(store.load_history().history, TrainingHistory::new());
        assert_eq!(store.load_plans().library, rich_plans());
    }

    #[test]
    fn factory_defaults_reset_all_three_files_and_clear_the_selected_role() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        seed(&store, &rich_session(), &rich_plans(), &rich_history());

        store.reset_to_factory_defaults().unwrap();

        let session = store.load().session;
        assert_eq!(session, SessionSnapshot::default());
        assert_eq!(session.avatar.selected_path, None);
        assert!(session.avatar.cache.is_empty());
        assert!(
            session.onboarding.is_first_run(),
            "factory defaults bring the one-time device check back"
        );
        assert!(store.load_plans().library.is_empty());
        assert_eq!(store.load_history().history, TrainingHistory::new());
    }

    #[test]
    fn backup_copy_avoids_absolute_and_medical_wording() {
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方"];
        let errors = [
            BackupError::NotJson,
            BackupError::WrongApp,
            BackupError::MissingField("session"),
            BackupError::UnsupportedSchemaVersion(9),
            BackupError::UnsupportedPartitionVersion {
                partition: "plans",
                found: 4,
                supported: 1,
            },
            BackupError::InvalidPartition {
                partition: "history",
                reason: "包含无法还原的训练记录",
            },
            BackupError::BackupWriteFailed(io::Error::other("disk full")),
            BackupError::ReplaceRolledBack(io::Error::other("denied")),
        ];
        for error in errors {
            let message = error.user_message();
            for word in banned {
                assert!(!message.contains(word), "{message:?} contains {word}");
            }
        }
    }
}

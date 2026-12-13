//! Local backup export/import and data cleanup, app side (#46).
//!
//! `raiden-store` owns the file format, validation and replacement order;
//! this module owns the pieces that need the running app:
//!
//! * the backup document moment (`exported_at`) and the timestamped name of
//!   the pre-import copies, both from the local clock;
//! * applying an import to the in-memory [`AppSession`] and the role fallback
//!   rule (an imported role path that no longer resolves falls back to the
//!   built-in CC0 character with a Chinese notice);
//! * the two destructive actions, which always go through an explicit
//!   second confirmation;
//! * the native file dialogs, on their own threads like the history export.
//!
//! Nothing here opens a window or a device, so the rules are exercised by
//! `cargo test` alone; the settings page only renders them.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use bevy::prelude::*;
use chrono::{DateTime, FixedOffset, NaiveDate, SecondsFormat};
use raiden_avatar::GlbAvatarLoader;
use raiden_history::TrainingHistory;
use raiden_plan::PlanLibrary;
use raiden_store::SessionStore;

use crate::session::AppSession;

/// Copy explaining what a backup contains.
pub const BACKUP_CONTENTS_HINT: &str =
    "备份是一个 JSON 文件，包含设置、运动计划与本地训练记录；不包含 .glb 模型与角色缓存。";
/// Copy under the export button.
pub const EXPORT_HINT: &str = "选择保存位置时会带今天的日期；导出的文件可以再次导入。";
/// Copy under the import button.
pub const IMPORT_HINT: &str = "导入是替换式的：整体校验通过后，先为现有三份数据各留一份带时间戳的备份，再整体替换；任一部分无效都不会改动现有数据。";
/// Retention rule shown next to both actions.
pub const RETENTION_HINT: &str = "导入前备份与 .corrupt.bak 各自只保留最近 3 份。";
/// Default line when no action notice is shown.
pub const DATA_HINT: &str = "数据只保存在这台电脑上；建议在换机或重装前导出一份备份。";
/// Title of the clear-history confirmation.
pub const CLEAR_HISTORY_TITLE: &str = "清空历史记录？";
/// Consequence copy of the clear-history confirmation.
pub const CLEAR_HISTORY_CONSEQUENCE: &str =
    "只会删除全部本地训练记录；运动计划、计划进度与设置都会保留。清空后无法撤销。";
/// Title of the factory-reset confirmation.
pub const FACTORY_RESET_TITLE: &str = "恢复出厂设置？";
/// Consequence copy of the factory-reset confirmation.
pub const FACTORY_RESET_CONSEQUENCE: &str = "会把设置、运动计划与训练记录全部重置为初始状态，并清除已选角色；完成后需要重新确认安全条款。此操作无法撤销。";
/// Copy when the export dialog is dismissed.
pub const EXPORT_CANCELLED: &str = "已取消导出，本机数据没有改动。";
/// Copy when the import dialog is dismissed.
pub const IMPORT_CANCELLED: &str = "已取消导入，本机数据没有改动。";
/// Prefix of the successful export notice.
pub const EXPORT_SAVED_PREFIX: &str = "已导出备份到";
/// Successful import notice.
pub const IMPORT_SUCCEEDED: &str = "已导入备份，设置、计划与训练记录已恢复到备份中的状态；导入前的三份数据已留档为带时间戳的备份。";
/// Successful clear-history notice.
pub const HISTORY_CLEARED: &str = "已清空本地训练记录；运动计划与设置没有改动。";
/// Successful factory-reset notice.
pub const FACTORY_RESET_DONE: &str =
    "已恢复出厂设置：设置、运动计划与训练记录都已重置；请重新确认安全条款。";
/// Opening the data folder succeeded.
pub const FOLDER_OPENED: &str = "已在文件资源管理器中打开本地数据文件夹。";

/// Backup file picked by the import dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedBackup {
    /// File the user chose.
    pub path: PathBuf,
    /// Raw file bytes, validated by the store afterwards.
    pub bytes: Vec<u8>,
}

/// Result delivered from a backup dialog thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupDialogResult {
    /// The backup was written to this path.
    Exported(PathBuf),
    /// The user chose this file for import.
    Picked(PickedBackup),
    /// The save dialog closed without a choice.
    ExportCancelled,
    /// The open dialog closed without a choice.
    ImportCancelled,
    /// The dialog or the file read failed.
    Failed(String),
}

/// Largest backup file the import dialog will read (defensive bound).
pub const MAX_BACKUP_BYTES: u64 = 64 * 1024 * 1024;

/// Default file name for today's backup.
pub fn default_file_name(today: NaiveDate) -> String {
    format!("raiden-backup-{}.json", today.format("%Y-%m-%d"))
}

/// RFC 3339 timestamp written into the backup (`exported_at`).
pub fn exported_at(now: DateTime<FixedOffset>) -> String {
    now.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// Timestamp tag used in `<file>.<stamp>.bak` pre-import copies.
pub fn backup_stamp(now: DateTime<FixedOffset>) -> String {
    now.format("%Y-%m-%dT%H%M%S").to_string()
}

/// Notice produced by one settings action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataNotice {
    /// Warning styling for a rejected or failed action.
    pub warning: bool,
    /// User-facing Chinese message.
    pub text: String,
}

impl DataNotice {
    /// Informational result.
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            warning: false,
            text: text.into(),
        }
    }

    /// Warning result.
    pub fn warning(text: impl Into<String>) -> Self {
        Self {
            warning: true,
            text: text.into(),
        }
    }
}

/// Latest action result for the data group.
#[derive(Resource, Debug, Default)]
pub struct DataNoticeResource(pub Option<DataNotice>);

impl DataNoticeResource {
    /// Shows a result.
    pub fn set(&mut self, notice: DataNotice) {
        self.0 = Some(notice);
    }

    /// Clears the result and falls back to the default hint.
    pub fn clear(&mut self) {
        self.0 = None;
    }
}

/// What a successful restore brought back besides the session.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedData {
    /// Plan library and progress from the backup.
    pub plans: PlanLibrary,
    /// Training history from the backup.
    pub history: TrainingHistory,
    /// Timestamped copies written before the replacement.
    pub backups: Vec<PathBuf>,
    /// Set when the imported role was unusable and the built-in character
    /// was restored instead.
    pub role_fallback: Option<String>,
}

/// Imported backup applied to the running session.
#[derive(Debug, Clone, PartialEq)]
pub struct AppliedImport {
    /// Plan and history resources to install.
    pub data: ImportedData,
    /// Full success notice (includes the role fallback sentence when any).
    pub notice: DataNotice,
}

/// Validates and applies one backup file.
///
/// The store writes the three files first; only then does the running app
/// adopt the restored values. An unusable imported role is cleared and the
/// session is written again so the file agrees with what is on screen.
pub fn apply_import(
    session: &mut AppSession,
    store: &SessionStore,
    bytes: &[u8],
    stamp: &str,
    loader: &GlbAvatarLoader,
) -> Result<AppliedImport, DataNotice> {
    let outcome = store
        .import_backup(bytes, stamp)
        .map_err(|error| DataNotice::warning(error.user_message()))?;
    *session = AppSession::from_snapshot(outcome.session);
    let role_fallback = fallback_unavailable_role(session, loader);
    if role_fallback.is_some() {
        // The running choice changed; persist it so a restart agrees.
        let _ = store.save(&session.snapshot());
    }
    let text = match &role_fallback {
        Some(reason) => format!("{IMPORT_SUCCEEDED} {reason}"),
        None => IMPORT_SUCCEEDED.to_string(),
    };
    Ok(AppliedImport {
        data: ImportedData {
            plans: outcome.plans,
            history: outcome.history,
            backups: outcome.backups,
            role_fallback,
        },
        notice: DataNotice::info(text),
    })
}

/// Clears an imported role whose file no longer validates, returning the
/// Chinese explanation for the settings notice.
///
/// Kept separate from the dialog so the fallback rule is testable without a
/// window or a model file.
pub fn fallback_unavailable_role(
    session: &mut AppSession,
    loader: &GlbAvatarLoader,
) -> Option<String> {
    let path = session.selected_avatar()?;
    let error = match loader.validate_path(&path) {
        Ok(_) => return None,
        Err(error) => error,
    };
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    session.remember_avatar(None);
    Some(format!(
        "导入的示范角色「{name}」在这台电脑上不可用：{} 已自动回退到内置 CC0 默认角色，可在「示范角色」里重新选择。",
        error.user_message()
    ))
}

/// The destructive action waiting for its second confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataConfirm {
    /// Delete every local training record; plans and settings stay.
    ClearHistory,
    /// Reset all three data files and the role selection.
    FactoryReset,
}

impl DataConfirm {
    /// Title of the confirmation card.
    pub const fn title(self) -> &'static str {
        match self {
            Self::ClearHistory => CLEAR_HISTORY_TITLE,
            Self::FactoryReset => FACTORY_RESET_TITLE,
        }
    }

    /// Consequence copy shown under the title.
    pub const fn consequence(self) -> &'static str {
        match self {
            Self::ClearHistory => CLEAR_HISTORY_CONSEQUENCE,
            Self::FactoryReset => FACTORY_RESET_CONSEQUENCE,
        }
    }

    /// Confirmation button label.
    pub const fn confirm_label(self) -> &'static str {
        match self {
            Self::ClearHistory => "确认清空历史",
            Self::FactoryReset => "确认恢复出厂",
        }
    }
}

/// Which destructive action is waiting for confirmation, if any.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DataConfirmState(pub Option<DataConfirm>);

impl DataConfirmState {
    /// Opens the confirmation card for `kind`.
    pub fn request(&mut self, kind: DataConfirm) {
        self.0 = Some(kind);
    }

    /// Closes the confirmation card without writing anything.
    pub fn cancel(&mut self) {
        self.0 = None;
    }
}

/// The cleanup that a confirmed dialog performed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmedData {
    /// `history.json` was emptied.
    HistoryCleared,
    /// All three files were reset to defaults.
    FactoryReset,
}

/// Applies the pending confirmation, if any.
///
/// Without a pending action this writes nothing and returns `Ok(None)`, which
/// is the "cancel" path asserted by the tests. With one, the store performs
/// exactly the documented scope.
pub fn confirm_pending(
    state: &mut DataConfirmState,
    store: &SessionStore,
) -> Result<Option<ConfirmedData>, DataNotice> {
    let Some(kind) = state.0.take() else {
        return Ok(None);
    };
    let result = match kind {
        DataConfirm::ClearHistory => store
            .clear_history()
            .map(|()| ConfirmedData::HistoryCleared),
        DataConfirm::FactoryReset => store
            .reset_to_factory_defaults()
            .map(|()| ConfirmedData::FactoryReset),
    };
    match result {
        Ok(done) => Ok(Some(done)),
        Err(error) => Err(DataNotice::warning(format!(
            "写入本机数据时出错：{error}；没有改动的内容会保持原样，可以稍后再试。"
        ))),
    }
}

/// Opens the folder that holds `session.json`, `plans.json` and
/// `history.json` in the system file manager.
pub fn open_data_directory(directory: &Path) -> Result<(), String> {
    fs::create_dir_all(directory)
        .map_err(|error| format!("无法创建本地数据文件夹「{}」：{error}", directory.display()))?;
    let command = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(command)
        .arg(directory)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("无法打开本地数据文件夹「{}」：{error}", directory.display()))
}

/// Threaded native dialogs for export and import, mirroring the history
/// export and avatar picker.
#[derive(Resource, Default)]
pub struct BackupDialog {
    // `mpsc::Receiver` is `Send` but not `Sync`; Bevy resources must be both.
    receiver: Mutex<Option<Receiver<BackupDialogResult>>>,
}

impl BackupDialog {
    /// Whether a dialog is currently waiting for the user.
    pub fn is_open(&self) -> bool {
        self.receiver
            .lock()
            .map(|receiver| receiver.is_some())
            .unwrap_or(false)
    }

    /// Opens the save dialog with the given default name and contents.
    pub fn open_export(&mut self, default_name: String, contents: String) {
        let Ok(mut slot) = self.receiver.lock() else {
            return;
        };
        if slot.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let selected = rfd::FileDialog::new()
                .set_title("导出本机数据备份")
                .set_file_name(&default_name)
                .add_filter("raiden-health 备份", &["json"])
                .save_file();
            let result = match selected {
                Some(path) => match fs::write(&path, contents) {
                    Ok(()) => BackupDialogResult::Exported(path),
                    Err(error) => BackupDialogResult::Failed(format!(
                        "无法写入「{}」：{error}",
                        path.display()
                    )),
                },
                None => BackupDialogResult::ExportCancelled,
            };
            let _ = sender.send(result);
        });
        *slot = Some(receiver);
    }

    /// Opens the picker and reads the chosen backup file.
    pub fn open_import(&mut self) {
        let Ok(mut slot) = self.receiver.lock() else {
            return;
        };
        if slot.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let selected = rfd::FileDialog::new()
                .set_title("选择 raiden-health 备份文件")
                .add_filter("raiden-health 备份", &["json"])
                .pick_file();
            let result = match selected {
                Some(path) => match read_backup_file(&path) {
                    Ok(bytes) => BackupDialogResult::Picked(PickedBackup { path, bytes }),
                    Err(message) => BackupDialogResult::Failed(message),
                },
                None => BackupDialogResult::ImportCancelled,
            };
            let _ = sender.send(result);
        });
        *slot = Some(receiver);
    }

    /// Returns one finished dialog result, or `None` while waiting.
    pub fn poll(&mut self) -> Option<BackupDialogResult> {
        let Ok(mut slot) = self.receiver.lock() else {
            return None;
        };
        let receiver = slot.as_ref()?;
        match receiver.try_recv() {
            Ok(result) => {
                *slot = None;
                Some(result)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                *slot = None;
                Some(BackupDialogResult::Failed(
                    "备份对话框意外关闭，没有读写任何数据。".to_string(),
                ))
            }
        }
    }
}

/// Reads a chosen backup file, rejecting implausibly large files before
/// allocating them in memory.
fn read_backup_file(path: &Path) -> Result<Vec<u8>, String> {
    let size = fs::metadata(path)
        .map_err(|error| format!("无法读取「{}」：{error}", path.display()))?
        .len();
    if size > MAX_BACKUP_BYTES {
        return Err(format!(
            "「{}」有 {:.1} MB，超过备份文件上限 {} MB；请确认选对了文件。",
            path.display(),
            size as f64 / (1024.0 * 1024.0),
            MAX_BACKUP_BYTES / (1024 * 1024)
        ));
    }
    fs::read(path).map_err(|error| format!("无法读取「{}」：{error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use raiden_exercise::ExerciseId;
    use raiden_history::{RecordMode, SetMetrics, TrainingRecord};
    use raiden_store::SessionSnapshot;
    use tempfile::tempdir;

    fn offset() -> FixedOffset {
        FixedOffset::east_opt(8 * 3600).expect("+08:00")
    }

    fn moment() -> DateTime<FixedOffset> {
        offset()
            .with_ymd_and_hms(2026, 12, 13, 10, 5, 7)
            .single()
            .unwrap()
    }

    fn session_with_role(path: Option<String>) -> AppSession {
        let mut snapshot = SessionSnapshot::new(true, raiden_domain::WorkoutPreferences::default());
        snapshot.avatar.selected_path = path;
        AppSession::from_snapshot(snapshot)
    }

    fn store_in(directory: &tempfile::TempDir) -> SessionStore {
        SessionStore::new(directory.path().join("session.json"))
    }

    #[test]
    fn the_default_backup_name_carries_today_and_is_a_json_file() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
        assert_eq!(default_file_name(today), "raiden-backup-2026-12-13.json");
    }

    #[test]
    fn the_export_stamp_is_rfc3339_and_the_backup_tag_is_file_name_safe() {
        assert_eq!(exported_at(moment()), "2026-12-13T10:05:07+08:00");
        assert_eq!(backup_stamp(moment()), "2026-12-13T100507");
    }

    #[test]
    fn an_import_of_a_default_backup_restores_all_three_resources() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let document = raiden_store::export_backup(
            &SessionSnapshot::default(),
            &PlanLibrary::new(),
            &TrainingHistory::new(),
            &exported_at(moment()),
        )
        .unwrap();
        let mut session = session_with_role(None);

        let applied = apply_import(
            &mut session,
            &store,
            document.as_bytes(),
            &backup_stamp(moment()),
            &GlbAvatarLoader::new(),
        )
        .unwrap();

        assert_eq!(applied.data.plans, PlanLibrary::new());
        assert_eq!(applied.data.history, TrainingHistory::new());
        assert!(applied.data.role_fallback.is_none());
        assert!(!applied.notice.warning);
        assert!(applied.notice.text.contains("已导入备份"));
        assert_eq!(store.load().session, SessionSnapshot::default());
    }

    #[test]
    fn an_invalid_import_returns_a_chinese_reason_and_changes_nothing() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let snapshot = SessionSnapshot::new(true, raiden_domain::WorkoutPreferences::new(10, 60));
        store.save(&snapshot).unwrap();
        store.save_plans(&PlanLibrary::new()).unwrap();
        store.save_history(&TrainingHistory::new()).unwrap();
        let before = fs::read(store.path()).unwrap();
        let mut session = session_with_role(None);

        let notice = apply_import(
            &mut session,
            &store,
            b"{ not json",
            &backup_stamp(moment()),
            &GlbAvatarLoader::new(),
        )
        .unwrap_err();

        assert!(notice.warning);
        assert!(notice.text.contains("不是有效的 JSON"));
        assert!(notice.text.contains("现有数据没有改动"));
        assert_eq!(fs::read(store.path()).unwrap(), before);
    }

    #[test]
    fn an_imported_role_path_that_no_longer_exists_falls_back_to_the_builtin_character() {
        let directory = tempdir().unwrap();
        let missing = directory.path().join("gone.glb");
        let mut snapshot = SessionSnapshot::new(true, raiden_domain::WorkoutPreferences::default());
        snapshot.avatar.selected_path = Some(missing.display().to_string());
        let mut session = AppSession::from_snapshot(snapshot);

        let reason = fallback_unavailable_role(&mut session, &GlbAvatarLoader::new())
            .expect("a missing file must fall back");

        assert!(reason.contains("gone.glb"));
        assert!(reason.contains("内置 CC0 默认角色"));
        assert!(session.selected_avatar().is_none());
    }

    #[test]
    fn a_session_without_a_local_role_needs_no_fallback() {
        let mut session = session_with_role(None);
        assert!(fallback_unavailable_role(&mut session, &GlbAvatarLoader::new()).is_none());
        assert!(session.selected_avatar().is_none());
    }

    fn history_with_one_record() -> TrainingHistory {
        let record = TrainingRecord::new(
            1,
            1_800_000_000,
            1_800_000_300,
            ExerciseId::GobletSquat,
            None,
            RecordMode::Assessed,
            2,
            vec![
                SetMetrics {
                    target_reps: 10,
                    reps: 10,
                    values: [0.8; 3],
                    average_phase_seconds: [1.5, 1.0],
                };
                2
            ],
        )
        .unwrap();
        TrainingHistory::from_records([record])
    }

    #[test]
    fn cancelling_a_confirmation_writes_nothing() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let snapshot = SessionSnapshot::new(true, raiden_domain::WorkoutPreferences::default());
        store.save(&snapshot).unwrap();
        store.save_plans(&PlanLibrary::new()).unwrap();
        store.save_history(&history_with_one_record()).unwrap();
        let before = [
            fs::read(store.path()).unwrap(),
            fs::read(store.plans_path()).unwrap(),
            fs::read(store.history_path()).unwrap(),
        ];

        let mut state = DataConfirmState::default();
        state.request(DataConfirm::ClearHistory);
        state.cancel();
        assert!(state.0.is_none());
        let done = confirm_pending(&mut state, &store).unwrap();
        assert!(done.is_none());
        // An explicit "nothing pending" is the same no-op.
        assert!(confirm_pending(&mut state, &store).unwrap().is_none());

        assert_eq!(
            [
                fs::read(store.path()).unwrap(),
                fs::read(store.plans_path()).unwrap(),
                fs::read(store.history_path()).unwrap(),
            ],
            before,
            "the cancel path never touches the disk"
        );
    }

    #[test]
    fn clearing_history_keeps_plans_and_settings_while_factory_reset_clears_all_three() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let snapshot = SessionSnapshot::new(true, raiden_domain::WorkoutPreferences::default());
        let plans = PlanLibrary::new();
        store.save(&snapshot).unwrap();
        store.save_plans(&plans).unwrap();
        store.save_history(&history_with_one_record()).unwrap();
        let session_bytes = fs::read(store.path()).unwrap();

        let mut state = DataConfirmState::default();
        state.request(DataConfirm::ClearHistory);
        assert_eq!(
            confirm_pending(&mut state, &store).unwrap(),
            Some(ConfirmedData::HistoryCleared)
        );
        assert_eq!(fs::read(store.path()).unwrap(), session_bytes);
        assert!(store.load_history().history.is_empty());

        state.request(DataConfirm::FactoryReset);
        assert_eq!(
            confirm_pending(&mut state, &store).unwrap(),
            Some(ConfirmedData::FactoryReset)
        );
        assert_eq!(store.load().session, SessionSnapshot::default());
        assert!(store.load_plans().library.is_empty());
    }

    #[test]
    fn the_confirmation_copy_states_the_scope_and_that_it_cannot_be_undone() {
        assert!(CLEAR_HISTORY_TITLE.contains("历史"));
        assert!(CLEAR_HISTORY_CONSEQUENCE.contains("训练记录"));
        assert!(CLEAR_HISTORY_CONSEQUENCE.contains("运动计划"));
        assert!(CLEAR_HISTORY_CONSEQUENCE.contains("保留"));
        assert!(CLEAR_HISTORY_CONSEQUENCE.contains("无法撤销"));

        assert!(FACTORY_RESET_TITLE.contains("出厂"));
        for part in ["设置", "运动计划", "训练记录", "角色", "安全条款"] {
            assert!(
                FACTORY_RESET_CONSEQUENCE.contains(part),
                "factory copy must name {part}"
            );
        }
        assert!(FACTORY_RESET_CONSEQUENCE.contains("无法撤销"));
        assert_ne!(
            DataConfirm::ClearHistory.consequence(),
            DataConfirm::FactoryReset.consequence()
        );
    }

    #[test]
    fn data_copy_avoids_absolute_and_medical_wording() {
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方"];
        let texts = [
            BACKUP_CONTENTS_HINT,
            EXPORT_HINT,
            IMPORT_HINT,
            RETENTION_HINT,
            DATA_HINT,
            CLEAR_HISTORY_TITLE,
            CLEAR_HISTORY_CONSEQUENCE,
            FACTORY_RESET_TITLE,
            FACTORY_RESET_CONSEQUENCE,
            EXPORT_CANCELLED,
            IMPORT_CANCELLED,
            EXPORT_SAVED_PREFIX,
            IMPORT_SUCCEEDED,
            HISTORY_CLEARED,
            FACTORY_RESET_DONE,
            FOLDER_OPENED,
            DataConfirm::ClearHistory.confirm_label(),
            DataConfirm::FactoryReset.confirm_label(),
        ];
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains {word}");
            }
        }
    }
}

//! External `.rmotion` import: native picker, strict validation, preview
//! draft state machine and saving into the local custom-exercise library.
//!
//! The pure state machine lives here so every failure mode (version mismatch,
//! missing frames/core bones, NaN/Inf, malformed JSON, blank/long names and
//! duplicate slugs) is covered by window-free unit tests. The Bevy layer only
//! owns the native dialog thread and renders the draft on the shared 3D stage.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use bevy::prelude::Resource;
use raiden_exercise::custom::{
    CUSTOM_NAME_CHARS_MAX, CUSTOM_REPS_MAX, CUSTOM_REPS_MIN, CUSTOM_SETS_MAX, CUSTOM_SETS_MIN,
    CUSTOM_TEMPO_MAX, CUSTOM_TEMPO_MIN,
};
use raiden_exercise::{CustomExercise, ExerciseId, valid_custom_slug};
use raiden_motion::clip::MotionClip as ImportedClip;

use crate::custom_exercises::CustomExercises;

/// Button label on the action list.
pub const IMPORT_BUTTON_LABEL: &str = "导入 .rmotion 动作";
/// Gentle explanation under the action list import button.
pub const IMPORT_HINT: &str = "支持 schema_version: 1 的 .rmotion / .json 动作文件；导入后先在 3D 详情舞台预览，再保存到本机自定义动作库。";
/// Native dialog title.
pub const IMPORT_DIALOG_TITLE: &str = "选择本地 .rmotion 动作文件";
/// Notice shown after a saved import returns to the action list.
pub const IMPORT_SAVED_PREFIX: &str = "已保存到本机自定义动作库";
/// Notice shown when the user abandons an import draft.
pub const IMPORT_CANCELLED_NOTICE: &str = "已放弃这次导入，本机自定义动作库没有变化。";
/// File size ceiling for an imported `.rmotion` file (16 MB).
pub const IMPORT_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// Native file-dialog wrapper running on its own thread, matching the avatar
/// picker. The Bevy loop keeps rendering while Windows shows the dialog.
#[derive(Resource, Default)]
pub struct MotionImportPicker {
    receiver: Mutex<Option<Receiver<Option<PathBuf>>>>,
}

impl MotionImportPicker {
    /// Opens the `.rmotion` / `.json` file picker unless one is already open.
    pub fn open(&mut self) {
        let Ok(mut slot) = self.receiver.lock() else {
            return;
        };
        if slot.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let selected = rfd::FileDialog::new()
                .set_title(IMPORT_DIALOG_TITLE)
                .add_filter("raiden 动作文件", &["rmotion", "json"])
                .pick_file();
            if sender.send(selected).is_err() {
                // The Bevy receiver is already gone; there is no UI to update.
            }
        });
        *slot = Some(receiver);
    }

    /// Polls the dialog thread once.
    pub fn poll(&mut self) -> MotionPickerEvent {
        let Ok(mut slot) = self.receiver.lock() else {
            return MotionPickerEvent::Cancelled;
        };
        let Some(receiver) = slot.as_ref() else {
            return MotionPickerEvent::Idle;
        };
        match receiver.try_recv() {
            Ok(Some(path)) => {
                *slot = None;
                MotionPickerEvent::Picked(path)
            }
            Ok(None) => {
                *slot = None;
                MotionPickerEvent::Cancelled
            }
            Err(TryRecvError::Empty) => MotionPickerEvent::Idle,
            Err(TryRecvError::Disconnected) => {
                *slot = None;
                MotionPickerEvent::Cancelled
            }
        }
    }
}

/// Result of polling the native import dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MotionPickerEvent {
    Idle,
    Picked(PathBuf),
    Cancelled,
}

/// Lifecycle phase of the external import state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImportPhase {
    #[default]
    Idle,
    Previewing,
    Saved,
}

/// User-visible result line on the action list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MotionImportNotice {
    pub text: String,
    pub is_error: bool,
}

/// Editable preview draft opened from a validated external `.rmotion` file.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportDraft {
    /// File name only (never an absolute path in UI copy).
    pub source_name: String,
    /// Validated clip played on the 3D detail stage.
    pub clip: ImportedClip,
    /// Editable display name, defaulting to the file stem.
    pub name_zh: String,
    /// Editable default sets per session (`1..=5`).
    pub default_sets: u8,
    /// Editable default target reps per set (`1..=99`).
    pub default_reps: u8,
    /// Editable left/right mirror flag applied live on the 3D stage.
    pub mirrored: bool,
    /// Last save validation failure kept beside the form.
    pub save_error: Option<String>,
}

/// External import state machine shared by the action list and 3D detail page.
#[derive(Resource, Debug, Clone, Default)]
pub struct MotionImportState {
    phase: ImportPhase,
    draft: Option<ImportDraft>,
    notice: Option<MotionImportNotice>,
    last_saved: Option<ExerciseId>,
}

impl MotionImportState {
    /// Current lifecycle phase.
    #[allow(
        dead_code,
        reason = "phase inspection drives the import state-machine tests and future status copy"
    )]
    pub fn phase(&self) -> ImportPhase {
        self.phase
    }

    /// Current preview draft, if a valid file is staged.
    pub fn draft(&self) -> Option<&ImportDraft> {
        self.draft.as_ref()
    }

    /// Latest user-visible notice.
    pub fn notice(&self) -> Option<&MotionImportNotice> {
        self.notice.as_ref()
    }

    /// Most recently saved custom exercise id.
    #[allow(
        dead_code,
        reason = "saved id inspection is used by import tests and startup smoke diagnostics"
    )]
    pub fn last_saved(&self) -> Option<ExerciseId> {
        self.last_saved
    }

    /// Clears the action-list notice.
    pub fn dismiss_notice(&mut self) {
        self.notice = None;
    }

    /// Shows a new action-list notice (used by the video import flow #99 to
    /// confirm saves or cancelled drafts with the same dismissible banner).
    pub fn show_notice(&mut self, text: impl Into<String>, is_error: bool) {
        self.notice = Some(MotionImportNotice {
            text: text.into(),
            is_error,
        });
    }

    /// Clears stale notices right before opening a new dialog.
    pub fn begin_picking(&mut self) {
        self.notice = None;
    }

    /// Validates `path` and, on success, stages an editable preview draft.
    ///
    /// Any failure leaves the state machine in `Idle`, clears the draft and
    /// reports a clear Chinese reason in both the returned error and notice.
    pub fn open_file(&mut self, path: &Path) -> Result<(), String> {
        let display = display_file_name(path);
        match fs::metadata(path) {
            Ok(metadata) if metadata.len() > IMPORT_MAX_BYTES => {
                let message = format!("无法导入「{display}」：文件过大（超过 16 MB）。");
                self.reject(message.clone());
                return Err(message);
            }
            Ok(_) => {}
            Err(error) => {
                let message = format!("无法读取「{display}」：{error}。");
                self.reject(message.clone());
                return Err(message);
            }
        }
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                let message = format!("无法读取「{display}」：{error}。");
                self.reject(message.clone());
                return Err(message);
            }
        };
        let clip = match ImportedClip::from_json(&text) {
            Ok(clip) => clip,
            Err(error) => {
                let message = format!("无法导入「{display}」：{error}");
                self.reject(message.clone());
                return Err(message);
            }
        };
        let name_zh = default_name_for(path);
        self.phase = ImportPhase::Previewing;
        self.last_saved = None;
        self.notice = None;
        self.draft = Some(ImportDraft {
            source_name: display,
            clip,
            name_zh,
            default_sets: 3,
            default_reps: 12,
            mirrored: false,
            save_error: None,
        });
        Ok(())
    }

    /// Updates the display name in the staged draft.
    pub fn set_name(&mut self, name: impl Into<String>) {
        if let Some(draft) = self.draft.as_mut() {
            draft.name_zh = name.into();
            draft.save_error = None;
        }
    }

    /// Adjusts default sets and clamps into `1..=5`.
    pub fn adjust_sets(&mut self, delta: i16) {
        if let Some(draft) = self.draft.as_mut() {
            let next = (i16::from(draft.default_sets) + delta)
                .clamp(i16::from(CUSTOM_SETS_MIN), i16::from(CUSTOM_SETS_MAX));
            draft.default_sets = next as u8;
            draft.save_error = None;
        }
    }

    /// Sets default sets directly with the same clamp.
    pub fn set_sets(&mut self, sets: u8) {
        if let Some(draft) = self.draft.as_mut() {
            draft.default_sets = sets.clamp(CUSTOM_SETS_MIN, CUSTOM_SETS_MAX);
            draft.save_error = None;
        }
    }

    /// Adjusts default target reps and clamps into `1..=99`.
    pub fn adjust_reps(&mut self, delta: i16) {
        if let Some(draft) = self.draft.as_mut() {
            let next = (i16::from(draft.default_reps) + delta)
                .clamp(i16::from(CUSTOM_REPS_MIN), i16::from(CUSTOM_REPS_MAX));
            draft.default_reps = next as u8;
            draft.save_error = None;
        }
    }

    /// Sets default target reps directly with the same clamp.
    pub fn set_reps(&mut self, reps: u8) {
        if let Some(draft) = self.draft.as_mut() {
            draft.default_reps = reps.clamp(CUSTOM_REPS_MIN, CUSTOM_REPS_MAX);
            draft.save_error = None;
        }
    }

    /// Toggles the default left/right mirror flag.
    pub fn toggle_mirror(&mut self) {
        if let Some(draft) = self.draft.as_mut() {
            draft.mirrored = !draft.mirrored;
            draft.save_error = None;
        }
    }

    /// Sets the mirror flag directly.
    pub fn set_mirrored(&mut self, mirrored: bool) {
        if let Some(draft) = self.draft.as_mut() {
            draft.mirrored = mirrored;
        }
    }

    /// Discards the preview draft and returns to `Idle`.
    pub fn cancel_draft(&mut self) {
        if self.phase == ImportPhase::Previewing {
            self.draft = None;
            self.phase = ImportPhase::Idle;
            self.notice = Some(MotionImportNotice {
                text: IMPORT_CANCELLED_NOTICE.to_string(),
                is_error: false,
            });
        }
    }

    /// Saves the staged draft atomically into the local custom-exercise library.
    ///
    /// The stored clip's `metadata.exercise_id` is rewritten to the new custom
    /// id so restart validation in `raiden-store` accepts the directory.
    pub fn save_draft(
        &mut self,
        library: &mut CustomExercises,
        created_at_unix_seconds: i64,
    ) -> Result<ExerciseId, String> {
        if self.phase != ImportPhase::Previewing {
            let message = "当前没有待保存的动作文件。".to_string();
            self.notice = Some(MotionImportNotice {
                text: message.clone(),
                is_error: true,
            });
            return Err(message);
        }
        let Some(draft) = self.draft.as_ref() else {
            let message = "当前没有待保存的动作文件。".to_string();
            self.notice = Some(MotionImportNotice {
                text: message.clone(),
                is_error: true,
            });
            return Err(message);
        };
        let name = draft.name_zh.clone();
        let id = next_available_id(library, &draft.source_name);
        let tempo_seconds = draft
            .clip
            .cycle_seconds
            .round()
            .clamp(f32::from(CUSTOM_TEMPO_MIN), f32::from(CUSTOM_TEMPO_MAX))
            as u8;
        let metadata = match CustomExercise::new(
            id,
            name.clone(),
            draft.default_sets,
            draft.default_reps,
            tempo_seconds,
            Vec::<String>::new(),
            draft.mirrored,
            created_at_unix_seconds,
        ) {
            Ok(metadata) => metadata,
            Err(reason) => {
                let message = format!("保存前信息校验未通过：{reason}。");
                if let Some(draft) = self.draft.as_mut() {
                    draft.save_error = Some(message.clone());
                }
                self.notice = Some(MotionImportNotice {
                    text: message.clone(),
                    is_error: true,
                });
                return Err(message);
            }
        };
        let mut stored_clip = draft.clip.clone();
        stored_clip
            .metadata
            .insert("exercise_id".to_string(), id.as_str().to_string());
        if let Err(error) = stored_clip.validate() {
            let message = format!("保存前动作文件校验未通过：{error}");
            if let Some(draft) = self.draft.as_mut() {
                draft.save_error = Some(message.clone());
            }
            self.notice = Some(MotionImportNotice {
                text: message.clone(),
                is_error: true,
            });
            return Err(message);
        }
        match library.save(&metadata, &stored_clip) {
            Ok(()) => {
                self.draft = None;
                self.phase = ImportPhase::Saved;
                self.last_saved = Some(id);
                let text = format!(
                    "{IMPORT_SAVED_PREFIX}：{name}。回到动作清单可以继续查看或安排训练日。"
                );
                self.notice = Some(MotionImportNotice {
                    text,
                    is_error: false,
                });
                Ok(id)
            }
            Err(error) => {
                let message = format!("保存到本机自定义动作库未完成：{error}");
                if let Some(draft) = self.draft.as_mut() {
                    draft.save_error = Some(message.clone());
                }
                self.notice = Some(MotionImportNotice {
                    text: message.clone(),
                    is_error: true,
                });
                Err(message)
            }
        }
    }

    fn reject(&mut self, message: String) {
        self.phase = ImportPhase::Idle;
        self.draft = None;
        self.last_saved = None;
        self.notice = Some(MotionImportNotice {
            text: message.clone(),
            is_error: true,
        });
    }
}

fn display_file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "动作文件".to_string())
}

fn default_name_for(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("")
        .trim();
    let spaced: String = stem
        .chars()
        .map(|character| {
            if character == '_' || character == '-' {
                ' '
            } else {
                character
            }
        })
        .collect();
    let collapsed = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = if collapsed.trim().is_empty() {
        "导入的自定义动作".to_string()
    } else {
        collapsed.trim().to_string()
    };
    name.chars().take(CUSTOM_NAME_CHARS_MAX).collect()
}

fn slug_from_source(source_name: &str) -> String {
    let stem = Path::new(source_name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(source_name);
    let mut slug = String::new();
    for character in stem.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('_') {
            slug.push('_');
        }
    }
    let trimmed = slug.trim_matches('_');
    let mut base: String = trimmed.chars().take(40).collect();
    if base.is_empty() {
        base = "imported_motion".to_string();
    }
    base
}

fn next_available_id(library: &CustomExercises, source_name: &str) -> ExerciseId {
    let base = slug_from_source(source_name);
    for suffix in 1..=9999_u32 {
        let candidate = if suffix == 1 {
            base.clone()
        } else {
            let tail = format!("_{suffix}");
            let max_base = 48usize.saturating_sub(tail.len());
            let prefix: String = base.chars().take(max_base).collect();
            format!("{prefix}{tail}")
        };
        if !valid_custom_slug(&candidate) {
            continue;
        }
        if let Some(id) = ExerciseId::custom(&candidate)
            && library.id_available(id)
        {
            return id;
        }
    }
    ExerciseId::custom("imported_motion_fallback").expect("static fallback slug is valid")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use raiden_motion::clip::MotionKeyframe;

    use super::*;

    fn valid_clip_json(exercise_id: &str) -> String {
        let mut metadata = BTreeMap::new();
        metadata.insert("exercise_id".to_string(), exercise_id.to_string());
        metadata.insert("source".to_string(), "synthetic".to_string());
        let mut frames = vec![MotionKeyframe::rest(); 4];
        frames[1].hip_drop = 0.2;
        frames[1].rotations[0] = bevy::prelude::Quat::from_rotation_x(0.15);
        frames[2].hip_drop = 0.3;
        frames[2].rotations[0] = bevy::prelude::Quat::from_rotation_x(0.25);
        frames[3] = frames[0];
        ImportedClip::new(10.0, 0.3, metadata, frames)
            .expect("valid clip")
            .to_json_pretty()
            .expect("serialize clip")
    }

    fn write_import(dir: &Path, name: &str, json: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, json).unwrap();
        path
    }

    #[test]
    fn valid_file_previews_saves_and_survives_restart() {
        let directory = tempfile::tempdir().unwrap();
        let source = write_import(
            directory.path(),
            "Demo_Move.rmotion",
            &valid_clip_json("custom:old_owner"),
        );
        let root = directory.path().join("custom-exercises");
        let mut library = CustomExercises::load_at(&root);
        let mut state = MotionImportState::default();
        assert_eq!(state.phase(), ImportPhase::Idle);

        state.open_file(&source).expect("valid import");
        assert_eq!(state.phase(), ImportPhase::Previewing);
        let draft = state.draft().expect("draft");
        assert_eq!(draft.source_name, "Demo_Move.rmotion");
        assert_eq!(draft.name_zh, "Demo Move");
        assert_eq!((draft.default_sets, draft.default_reps), (3, 12));
        assert!(!draft.mirrored);
        assert_eq!(
            draft.clip.metadata.get("source").map(String::as_str),
            Some("synthetic")
        );

        state.set_name("我的导入动作");
        state.adjust_sets(99);
        state.adjust_reps(4);
        state.toggle_mirror();
        let draft = state.draft().unwrap();
        assert_eq!(draft.name_zh, "我的导入动作");
        assert_eq!(draft.default_sets, 5);
        assert_eq!(draft.default_reps, 16);
        assert!(draft.mirrored);

        let id = state
            .save_draft(&mut library, 1_700_000_000)
            .expect("saved");
        assert_eq!(id.as_str(), "custom:demo_move");
        assert_eq!(state.phase(), ImportPhase::Saved);
        assert!(state.draft().is_none());
        assert_eq!(state.last_saved(), Some(id));
        assert!(state.notice().is_some_and(|notice| !notice.is_error));

        // Fresh resource/store simulates the next app launch.
        let restarted = CustomExercises::load_at(&root);
        assert_eq!(restarted.list().len(), 1);
        let loaded = restarted.get(id).expect("persisted custom exercise");
        assert_eq!(loaded.metadata.name_zh, "我的导入动作");
        assert_eq!(loaded.metadata.default_sets, 5);
        assert_eq!(loaded.metadata.default_reps, 16);
        assert!(loaded.metadata.mirrored);
        assert_eq!(loaded.metadata.tempo_seconds, 1);
        assert_eq!(
            loaded.clip.metadata.get("exercise_id").map(String::as_str),
            Some("custom:demo_move"),
            "stored clip id must be rewritten so restart validation accepts it"
        );
        assert!(restarted.clip_track(id).is_some());

        // A second import with the same file name gets a unique slug.
        let mut second_state = MotionImportState::default();
        second_state.open_file(&source).unwrap();
        let mut restarted_mut = restarted;
        let second_id = second_state
            .save_draft(&mut restarted_mut, 1_700_000_100)
            .expect("second saved");
        assert_eq!(second_id.as_str(), "custom:demo_move_2");
        assert_eq!(CustomExercises::load_at(&root).list().len(), 2);
    }

    #[test]
    fn cancel_returns_to_idle_without_touching_the_library() {
        let directory = tempfile::tempdir().unwrap();
        let source = write_import(
            directory.path(),
            "cancel_move.rmotion",
            &valid_clip_json("x"),
        );
        let mut state = MotionImportState::default();
        state.open_file(&source).unwrap();
        state.set_name("临时");
        state.cancel_draft();
        assert_eq!(state.phase(), ImportPhase::Idle);
        assert!(state.draft().is_none());
        let notice = state.notice().expect("cancel notice");
        assert!(!notice.is_error);
        assert!(notice.text.contains("没有变化"));
        let error = state
            .save_draft(&mut CustomExercises::empty_at("unused"), 0)
            .expect_err("idle state cannot save");
        assert!(error.contains("没有待保存"));
    }

    fn assert_rejected_import(name: &str, json: &str, expected_terms: &[&str]) {
        let directory = tempfile::tempdir().unwrap();
        let source = write_import(directory.path(), name, json);
        let mut state = MotionImportState::default();
        let error = state
            .open_file(&source)
            .expect_err("invalid file must reject");
        assert_eq!(state.phase(), ImportPhase::Idle);
        assert!(state.draft().is_none());
        let notice = state.notice().expect("error notice");
        assert!(notice.is_error);
        assert_eq!(notice.text, error);
        for term in expected_terms {
            assert!(
                error.contains(term),
                "error {error:?} should contain {term:?}"
            );
        }
        for banned in [
            "标准", "错误", "诊断", "治疗", "处方", "医疗", "打分", "评分", "得分", "及格",
        ] {
            assert!(
                !error.contains(banned),
                "{error:?} contains banned {banned}"
            );
        }
    }

    fn mutate_clip_json(mutate: impl FnOnce(&mut serde_json::Value)) -> String {
        let mut value: serde_json::Value =
            serde_json::from_str(&valid_clip_json("x")).expect("valid json");
        mutate(&mut value);
        serde_json::to_string_pretty(&value).expect("json")
    }

    #[test]
    fn version_mismatch_reports_a_clear_chinese_reason() {
        let json = mutate_clip_json(|value| value["schema_version"] = serde_json::json!(2));
        assert_rejected_import(
            "version.rmotion",
            &json,
            &["不支持的 .rmotion 版本", "schema_version=2", "仅支持 1"],
        );
    }

    #[test]
    fn missing_frames_and_core_bones_report_clear_chinese_reasons() {
        let empty = mutate_clip_json(|value| value["keyframes"] = serde_json::json!([]));
        assert_rejected_import("empty.rmotion", &empty, &["关键帧", "为空"]);

        let one = mutate_clip_json(|value| {
            let first = value["keyframes"][0].clone();
            value["keyframes"] = serde_json::json!([first]);
        });
        assert_rejected_import("one.rmotion", &one, &["关键帧过少", "至少需要 2 帧"]);

        let missing_bone = mutate_clip_json(|value| {
            value["keyframes"][0]["rotations"]
                .as_object_mut()
                .unwrap()
                .remove("LeftShin");
        });
        assert_rejected_import(
            "missing_bone.rmotion",
            &missing_bone,
            &["缺少核心骨骼", "LeftShin"],
        );
    }

    #[test]
    fn nan_and_infinite_values_are_rejected_without_panicking() {
        let invalid_fps = mutate_clip_json(|value| value["fps"] = serde_json::json!(0));
        assert_rejected_import("fps.rmotion", &invalid_fps, &["帧率 fps 无效", "0"]);

        let nan_quaternion = mutate_clip_json(|value| {
            value["keyframes"][0]["rotations"]["Hips"] = serde_json::json!([null, 0.0, 0.0, 1.0]);
        });
        assert_rejected_import(
            "nan_quat.rmotion",
            &nan_quaternion,
            &["四元数无效", "有限数值", "单位长度"],
        );

        let inf_root = mutate_clip_json(|value| {
            value["keyframes"][1]["root_xz"] = serde_json::json!([0.0, "Infinity"]);
        });
        assert_rejected_import(
            "inf_root.rmotion",
            &inf_root,
            &["root_xz", "有限数值", "NaN/Inf"],
        );

        let nan_literal = valid_clip_json("x").replace("\"fps\": 10.0", "\"fps\": NaN");
        assert_rejected_import(
            "nan_literal.rmotion",
            &nan_literal,
            &["无法解析 .rmotion 文件", "不是合法 JSON"],
        );
    }

    #[test]
    fn malformed_json_reports_a_clear_chinese_reason() {
        assert_rejected_import(
            "broken.rmotion",
            "{ not valid json",
            &["无法解析 .rmotion 文件", "不是合法 JSON"],
        );
        assert_rejected_import(
            "array.rmotion",
            "[]",
            &[".rmotion 文件格式无效", "顶层必须是 JSON 对象"],
        );
    }

    #[test]
    fn save_rejects_blank_and_overlong_names_without_losing_the_draft() {
        let directory = tempfile::tempdir().unwrap();
        let source = write_import(directory.path(), "name_move.rmotion", &valid_clip_json("x"));
        let root = directory.path().join("custom-exercises");
        let mut library = CustomExercises::load_at(&root);
        let mut state = MotionImportState::default();
        state.open_file(&source).unwrap();

        state.set_name("   ");
        let blank_error = state.save_draft(&mut library, 1).unwrap_err();
        assert!(blank_error.contains("动作名称不能为空"), "{blank_error}");
        assert_eq!(state.phase(), ImportPhase::Previewing);
        assert!(state.draft().is_some());

        state.set_name("字".repeat(80));
        let long_error = state.save_draft(&mut library, 1).unwrap_err();
        assert!(long_error.contains("40"), "{long_error}");
        assert!(
            state
                .draft()
                .and_then(|draft| draft.save_error.as_ref())
                .is_some()
        );
        assert!(library.list().is_empty());
        assert_eq!(library.warnings().len(), 0);
    }

    #[test]
    fn imported_model_is_not_affected_by_removed_old_exercise_id() {
        // Metadata with an unrelated old exercise_id must be rewritten on save;
        // verified above, and an absent exercise_id must not block saving.
        let directory = tempfile::tempdir().unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&valid_clip_json("x")).unwrap();
        value["metadata"] = serde_json::json!({});
        let source = write_import(
            directory.path(),
            "no_id.rmotion",
            &serde_json::to_string_pretty(&value).unwrap(),
        );
        let mut library = CustomExercises::load_at(directory.path().join("custom-exercises"));
        let mut state = MotionImportState::default();
        state.open_file(&source).unwrap();
        let id = state.save_draft(&mut library, 2).unwrap();
        let reloaded = CustomExercises::load_at(directory.path().join("custom-exercises"));
        assert_eq!(reloaded.list().len(), 1);
        assert!(reloaded.contains(id));
    }
}

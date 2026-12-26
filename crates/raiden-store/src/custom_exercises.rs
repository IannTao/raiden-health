//! Local custom-exercise directory store (`custom-exercises\<id>\`).
//!
//! Each exercise owns one directory with exactly two files:
//!
//! * `exercise.json` — versioned metadata (id, Chinese name, default sets and
//!   reps, reference tempo, short Chinese tips, mirror flag and creation time);
//! * `motion.rmotion` — the validated keyframe clip produced by
//!   `raiden-motion`.
//!
//! Saving stages both files in a hidden sibling directory and swaps it into
//! place, so an interrupted write never leaves a half-written exercise. Loading
//! scans the whole root, skips any single damaged directory with a clear
//! Chinese warning, and never lets one bad exercise hide the others or the
//! five built-in actions.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use raiden_exercise::custom::CUSTOM_EXERCISE_SCHEMA_VERSION;
use raiden_exercise::{CustomExercise, ExerciseId, valid_custom_slug};
use raiden_motion::clip::MotionClip;
use serde::{Deserialize, Serialize};

use crate::session_store::{default_data_dir, write_atomic};

/// Directory name under the application data root.
pub const CUSTOM_EXERCISES_DIR_NAME: &str = "custom-exercises";

/// One loaded custom exercise: metadata plus its validated clip.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedCustomExercise {
    /// `exercise.json` metadata.
    pub metadata: CustomExercise,
    /// Validated `motion.rmotion` clip.
    pub clip: MotionClip,
}

/// Result of scanning the custom exercise root once.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CustomExerciseLoadOutcome {
    /// Successfully loaded custom exercises, ordered oldest first then by id.
    pub exercises: Vec<LoadedCustomExercise>,
    /// Clear Chinese warnings for damaged directories that were skipped.
    pub warnings: Vec<String>,
}

/// Why a custom-exercise file operation could not complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CustomExerciseError {
    /// Metadata failed validation.
    InvalidMetadata(String),
    /// The clip or its `.rmotion` serialization is not usable.
    InvalidClip(String),
    /// The requested custom exercise directory does not exist.
    NotFound(ExerciseId),
    /// File-system operation did not complete.
    Io(String),
}

impl std::fmt::Display for CustomExerciseError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidMetadata(reason) => {
                write!(formatter, "自定义动作信息无法使用：{reason}。")
            }
            Self::InvalidClip(reason) => {
                write!(formatter, "动作文件内容无法使用：{reason}。")
            }
            Self::NotFound(id) => {
                write!(formatter, "本机没有找到这个自定义动作（{}）。", id.as_str())
            }
            Self::Io(message) => write!(formatter, "自定义动作文件读写未完成：{message}。"),
        }
    }
}

impl std::error::Error for CustomExerciseError {}

impl From<io::Error> for CustomExerciseError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

/// Directory-backed custom exercise library.
#[derive(Debug, Clone)]
pub struct CustomExerciseStore {
    root: PathBuf,
}

impl CustomExerciseStore {
    /// Creates a store rooted at an explicit `custom-exercises` directory.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Uses `%APPDATA%\raiden-health\custom-exercises` on Windows, with the
    /// same portable fallback as `session.json`.
    pub fn open_default() -> Self {
        Self::new(default_data_dir().join(CUSTOM_EXERCISES_DIR_NAME))
    }

    /// Root directory containing one subdirectory per custom exercise.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Directory of `id`, or `None` for a built-in exercise.
    pub fn dir_for(&self, id: ExerciseId) -> Option<PathBuf> {
        id.custom_slug().map(|slug| self.root.join(slug))
    }

    /// Loads every valid custom exercise. A missing root is simply empty;
    /// each damaged directory is skipped with one Chinese warning.
    pub fn load(&self) -> CustomExerciseLoadOutcome {
        let mut outcome = CustomExerciseLoadOutcome::default();
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return outcome,
            Err(error) => {
                outcome.warnings.push(format!(
                    "无法读取自定义动作目录，已按空列表启动（{error}）。"
                ));
                return outcome;
            }
        };
        let mut directories: Vec<PathBuf> = Vec::new();
        for entry in entries {
            let Ok(entry) = entry else {
                continue;
            };
            let path = entry.path();
            let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
            if !is_dir {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                outcome
                    .warnings
                    .push("有一个自定义动作目录名称无法识别，已跳过。".to_string());
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if !valid_custom_slug(&name) {
                outcome.warnings.push(format!(
                    "自定义动作目录「{name}」的名称不符合本地编号规则，已跳过。"
                ));
                continue;
            }
            directories.push(path);
        }
        directories.sort();
        for directory in directories {
            let slug = directory
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("")
                .to_string();
            match self.load_directory(&slug, &directory) {
                Ok(loaded) => outcome.exercises.push(loaded),
                Err(reason) => outcome
                    .warnings
                    .push(format!("自定义动作「{slug}」已跳过：{reason}。")),
            }
        }
        outcome.exercises.sort_by(|left, right| {
            left.metadata
                .created_at_unix_seconds
                .cmp(&right.metadata.created_at_unix_seconds)
                .then_with(|| left.metadata.id.as_str().cmp(right.metadata.id.as_str()))
        });
        outcome
    }

    /// Saves or replaces one custom exercise atomically. Both files are staged
    /// together before the directory is swapped into place, so a failure leaves
    /// the previous version (or nothing) untouched.
    pub fn save(
        &self,
        metadata: &CustomExercise,
        clip: &MotionClip,
    ) -> Result<(), CustomExerciseError> {
        let metadata = metadata
            .clone()
            .sanitized()
            .map_err(CustomExerciseError::InvalidMetadata)?;
        let slug = validated_slug(&metadata.id)?;
        clip.validate()
            .map_err(|error| CustomExerciseError::InvalidClip(error.to_string()))?;
        let metadata_bytes = metadata_bytes(&metadata)?;
        let clip_json = clip
            .to_json_pretty()
            .map_err(|error| CustomExerciseError::InvalidClip(error.to_string()))?;

        fs::create_dir_all(&self.root)?;
        let staging = self.hidden_sibling(slug, "staging");
        remove_dir_if_exists(&staging)?;
        fs::create_dir(&staging)?;
        let write_result = (|| -> Result<(), CustomExerciseError> {
            write_synced(&staging.join("exercise.json"), &metadata_bytes)?;
            let mut clip_bytes = clip_json.into_bytes();
            clip_bytes.push(b'\n');
            write_synced(&staging.join("motion.rmotion"), &clip_bytes)?;
            Ok(())
        })();
        if let Err(error) = write_result {
            let _ = fs::remove_dir_all(&staging);
            return Err(error);
        }

        let destination = self.root.join(slug);
        let backup = self.hidden_sibling(slug, "backup");
        remove_dir_if_exists(&backup)?;
        let had_existing = destination.exists();
        if had_existing && let Err(error) = fs::rename(&destination, &backup) {
            let _ = fs::remove_dir_all(&staging);
            return Err(error.into());
        }
        if let Err(error) = fs::rename(&staging, &destination) {
            if had_existing {
                let _ = fs::rename(&backup, &destination);
            }
            let _ = fs::remove_dir_all(&staging);
            return Err(error.into());
        }
        if had_existing {
            let _ = fs::remove_dir_all(&backup);
        }
        Ok(())
    }

    /// Replaces only `exercise.json`, leaving `motion.rmotion` untouched.
    pub fn update_metadata(&self, metadata: &CustomExercise) -> Result<(), CustomExerciseError> {
        let metadata = metadata
            .clone()
            .sanitized()
            .map_err(CustomExerciseError::InvalidMetadata)?;
        let slug = validated_slug(&metadata.id)?;
        let directory = self.root.join(slug);
        if !directory.is_dir() {
            return Err(CustomExerciseError::NotFound(metadata.id));
        }
        if !directory.join("motion.rmotion").is_file() {
            return Err(CustomExerciseError::InvalidClip(
                "motion.rmotion 文件不在目录中".to_string(),
            ));
        }
        let bytes = metadata_bytes(&metadata)?;
        write_atomic(&directory.join("exercise.json"), &bytes)
            .map_err(|error| CustomExerciseError::Io(error.to_string()))
    }

    /// Renames one stored custom exercise, keeping its clip and defaults.
    pub fn rename(
        &self,
        id: ExerciseId,
        new_name: impl Into<String>,
    ) -> Result<CustomExercise, CustomExerciseError> {
        let metadata = self.load_metadata(id)?;
        let updated = metadata
            .with_name(new_name)
            .map_err(CustomExerciseError::InvalidMetadata)?;
        self.update_metadata(&updated)?;
        Ok(updated)
    }

    /// Changes the default sets and target reps of one stored custom exercise.
    pub fn update_defaults(
        &self,
        id: ExerciseId,
        default_sets: u8,
        default_reps: u8,
    ) -> Result<CustomExercise, CustomExerciseError> {
        let metadata = self.load_metadata(id)?;
        let updated = metadata
            .with_defaults(default_sets, default_reps)
            .map_err(CustomExerciseError::InvalidMetadata)?;
        self.update_metadata(&updated)?;
        Ok(updated)
    }

    /// Deletes one custom exercise directory. History and plans keep their
    /// stored records and snapshots untouched.
    pub fn delete(&self, id: ExerciseId) -> Result<(), CustomExerciseError> {
        let slug = validated_slug(&id)?;
        let directory = self.root.join(slug);
        if !directory.is_dir() {
            return Err(CustomExerciseError::NotFound(id));
        }
        fs::remove_dir_all(&directory)?;
        Ok(())
    }

    fn load_metadata(&self, id: ExerciseId) -> Result<CustomExercise, CustomExerciseError> {
        let slug = validated_slug(&id)?;
        let directory = self.root.join(slug);
        if !directory.is_dir() {
            return Err(CustomExerciseError::NotFound(id));
        }
        let text = fs::read_to_string(directory.join("exercise.json"))
            .map_err(|error| CustomExerciseError::Io(error.to_string()))?;
        let stored: StoredCustomExercise = serde_json::from_str(&text)
            .map_err(|error| CustomExerciseError::InvalidMetadata(error.to_string()))?;
        metadata_from_stored(stored, slug, id).map_err(CustomExerciseError::InvalidMetadata)
    }

    fn load_directory(&self, slug: &str, directory: &Path) -> Result<LoadedCustomExercise, String> {
        let id = ExerciseId::custom(slug).ok_or_else(|| "动作编号无效".to_string())?;
        let metadata_text =
            fs::read_to_string(directory.join("exercise.json")).map_err(|error| {
                match error.kind() {
                    io::ErrorKind::NotFound => "缺少 exercise.json".to_string(),
                    _ => format!("无法读取 exercise.json（{error}）"),
                }
            })?;
        let stored: StoredCustomExercise = serde_json::from_str(&metadata_text)
            .map_err(|error| format!("exercise.json 内容无法解析（{error}）"))?;
        let metadata = metadata_from_stored(stored, slug, id)?;
        let clip = MotionClip::read_file(directory.join("motion.rmotion"))
            .map_err(|error| format!("motion.rmotion 无法加载（{error}）"))?;
        if let Some(clip_id) = clip.metadata.get("exercise_id")
            && clip_id != id.as_str()
        {
            return Err("motion.rmotion 的动作编号与目录不一致".to_string());
        }
        Ok(LoadedCustomExercise { metadata, clip })
    }

    fn hidden_sibling(&self, slug: &str, tag: &str) -> PathBuf {
        self.root.join(format!(".{tag}-{slug}"))
    }
}

fn validated_slug(id: &ExerciseId) -> Result<&str, CustomExerciseError> {
    id.custom_slug().ok_or_else(|| {
        CustomExerciseError::InvalidMetadata("动作编号不是本地自定义动作".to_string())
    })
}

fn remove_dir_if_exists(path: &Path) -> Result<(), CustomExerciseError> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn write_synced(path: &Path, bytes: &[u8]) -> Result<(), CustomExerciseError> {
    let mut file = fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn metadata_bytes(metadata: &CustomExercise) -> Result<Vec<u8>, CustomExerciseError> {
    let stored = StoredCustomExercise::from(metadata);
    let mut bytes = serde_json::to_vec_pretty(&stored)
        .map_err(|error| CustomExerciseError::InvalidMetadata(error.to_string()))?;
    bytes.push(b'\n');
    Ok(bytes)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredCustomExercise {
    #[serde(default = "current_schema_version")]
    schema_version: u32,
    #[serde(default)]
    id: String,
    #[serde(default)]
    name_zh: String,
    #[serde(default)]
    default_sets: u8,
    #[serde(default)]
    default_reps: u8,
    #[serde(default)]
    tempo_seconds: u8,
    #[serde(default)]
    tips_zh: Vec<String>,
    #[serde(default)]
    mirrored: bool,
    #[serde(default)]
    created_at_unix_seconds: i64,
}

const fn current_schema_version() -> u32 {
    CUSTOM_EXERCISE_SCHEMA_VERSION
}

impl From<&CustomExercise> for StoredCustomExercise {
    fn from(metadata: &CustomExercise) -> Self {
        Self {
            schema_version: CUSTOM_EXERCISE_SCHEMA_VERSION,
            id: metadata.id.as_str().to_string(),
            name_zh: metadata.name_zh.clone(),
            default_sets: metadata.default_sets,
            default_reps: metadata.default_reps,
            tempo_seconds: metadata.tempo_seconds,
            tips_zh: metadata.tips_zh.clone(),
            mirrored: metadata.mirrored,
            created_at_unix_seconds: metadata.created_at_unix_seconds,
        }
    }
}

fn metadata_from_stored(
    stored: StoredCustomExercise,
    slug: &str,
    id: ExerciseId,
) -> Result<CustomExercise, String> {
    if stored.schema_version != CUSTOM_EXERCISE_SCHEMA_VERSION {
        return Err(format!(
            "exercise.json 版本不受支持（schema_version={}）",
            stored.schema_version
        ));
    }
    if stored.id != id.as_str() && stored.id != slug {
        return Err("exercise.json 的动作编号与目录名不一致".to_string());
    }
    CustomExercise::new(
        id,
        stored.name_zh,
        stored.default_sets,
        stored.default_reps,
        stored.tempo_seconds,
        stored.tips_zh,
        stored.mirrored,
        stored.created_at_unix_seconds,
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use raiden_motion::clip::MotionKeyframe;

    use super::*;

    fn clip_with_frames(frames: usize, marker: &str) -> MotionClip {
        let fps = 10.0_f32;
        let keyframes: Vec<MotionKeyframe> = (0..frames).map(|_| MotionKeyframe::rest()).collect();
        let cycle_seconds = (keyframes.len() - 1) as f32 / fps;
        let mut metadata = BTreeMap::new();
        metadata.insert("exercise_id".to_string(), marker.to_string());
        MotionClip::new(fps, cycle_seconds, metadata, keyframes).expect("valid clip")
    }

    fn metadata(slug: &str, name: &str, created: i64) -> CustomExercise {
        CustomExercise::new(
            ExerciseId::custom(slug).expect("valid slug"),
            name,
            3,
            12,
            4,
            ["保持稳定节奏", "动作放慢一些"],
            false,
            created,
        )
        .expect("valid metadata")
    }

    fn stored_clip(slug: &str) -> MotionClip {
        clip_with_frames(3, &format!("custom:{slug}"))
    }

    #[test]
    fn save_then_reload_round_trips_metadata_and_clip() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(CUSTOM_EXERCISES_DIR_NAME);
        let store = CustomExerciseStore::new(&root);
        let exercise = metadata("demo_move", "我的示范动作", 1_700_000_000);
        let clip = stored_clip("demo_move");
        store.save(&exercise, &clip).expect("saved");

        // A fresh store instance simulates an app restart.
        let reloaded = CustomExerciseStore::new(&root).load();
        assert!(reloaded.warnings.is_empty(), "{:?}", reloaded.warnings);
        assert_eq!(reloaded.exercises.len(), 1);
        assert_eq!(reloaded.exercises[0].metadata, exercise);
        assert_eq!(reloaded.exercises[0].clip, clip);
        // The hidden staging/backup directories never leak into the root.
        let names: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["demo_move".to_string()]);
        assert!(root.join("demo_move").join("exercise.json").is_file());
        assert!(root.join("demo_move").join("motion.rmotion").is_file());
    }

    #[test]
    fn replacing_an_existing_exercise_is_atomic_and_keeps_no_staging_leftovers() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(CUSTOM_EXERCISES_DIR_NAME);
        let store = CustomExerciseStore::new(&root);
        let first = metadata("demo_move", "第一版", 1_700_000_000);
        let second = metadata("demo_move", "第二版", 1_700_000_000);
        store.save(&first, &stored_clip("demo_move")).unwrap();
        store.save(&second, &stored_clip("demo_move")).unwrap();
        let reloaded = store.load();
        assert_eq!(reloaded.exercises.len(), 1);
        assert_eq!(reloaded.exercises[0].metadata.name_zh, "第二版");
        assert!(fs::read_dir(&root).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with('.')
        }));
    }

    #[test]
    fn invalid_clip_is_rejected_before_anything_is_written() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(CUSTOM_EXERCISES_DIR_NAME);
        let store = CustomExerciseStore::new(&root);
        let exercise = metadata("demo_move", "无效片段", 1_700_000_000);
        let mut clip = stored_clip("demo_move");
        clip.fps = 0.0;
        let error = store.save(&exercise, &clip).unwrap_err();
        assert!(matches!(error, CustomExerciseError::InvalidClip(_)));
        assert!(!root.join("demo_move").exists());
        assert!(store.load().exercises.is_empty());
    }

    #[test]
    fn restart_load_skips_one_damaged_directory_and_keeps_the_rest() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(CUSTOM_EXERCISES_DIR_NAME);
        let store = CustomExerciseStore::new(&root);
        let good_one = metadata("good_one", "好动作一", 1_700_000_000);
        let good_two = metadata("good_two", "好动作二", 1_700_000_100);
        store.save(&good_one, &stored_clip("good_one")).unwrap();
        store.save(&good_two, &stored_clip("good_two")).unwrap();

        // 1. missing motion.rmotion
        let missing_motion = root.join("missing_motion");
        fs::create_dir_all(&missing_motion).unwrap();
        fs::write(
            missing_motion.join("exercise.json"),
            serde_json::to_vec(&StoredCustomExercise::from(&metadata(
                "missing_motion",
                "缺动作文件",
                1,
            )))
            .unwrap(),
        )
        .unwrap();
        // 2. malformed exercise.json
        let broken_meta = root.join("broken_meta");
        fs::create_dir_all(&broken_meta).unwrap();
        fs::write(broken_meta.join("exercise.json"), b"{ not json").unwrap();
        fs::write(broken_meta.join("motion.rmotion"), b"{}").unwrap();
        // 3. malformed motion.rmotion
        let broken_motion = root.join("broken_motion");
        fs::create_dir_all(&broken_motion).unwrap();
        fs::write(
            broken_motion.join("exercise.json"),
            serde_json::to_vec(&StoredCustomExercise::from(&metadata(
                "broken_motion",
                "坏动作文件",
                2,
            )))
            .unwrap(),
        )
        .unwrap();
        fs::write(broken_motion.join("motion.rmotion"), b"not json").unwrap();
        // 4. id mismatch
        let mismatch = root.join("wrong_dir");
        fs::create_dir_all(&mismatch).unwrap();
        fs::write(
            mismatch.join("exercise.json"),
            serde_json::to_vec(&StoredCustomExercise::from(&metadata(
                "wrong_dir",
                "编号不一致",
                3,
            )))
            .unwrap(),
        )
        .unwrap();
        fs::write(mismatch.join("motion.rmotion"), b"{}").unwrap();
        // Non-directory files and hidden leftovers are ignored silently.
        fs::write(root.join("readme.txt"), b"ignored").unwrap();
        fs::create_dir_all(root.join(".staging-leftover")).unwrap();

        let reloaded = CustomExerciseStore::new(&root).load();
        let names: Vec<&str> = reloaded
            .exercises
            .iter()
            .map(|loaded| loaded.metadata.name_zh.as_str())
            .collect();
        assert_eq!(names, vec!["好动作一", "好动作二"]);
        assert_eq!(reloaded.warnings.len(), 4, "{:?}", reloaded.warnings);
        let all_warnings = reloaded.warnings.join("\n");
        for slug in ["missing_motion", "broken_meta", "broken_motion"] {
            assert!(all_warnings.contains(slug), "{all_warnings}");
        }
        for banned in ["标准", "错误", "诊断", "治疗", "医疗", "评分"] {
            assert!(!all_warnings.contains(banned), "{all_warnings}");
        }
        // The two healthy exercises still load after a further restart.
        let again = store.load();
        assert_eq!(again.exercises.len(), 2);
        assert_eq!(again.warnings.len(), 4);
    }

    #[test]
    fn rename_update_defaults_and_delete_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(CUSTOM_EXERCISES_DIR_NAME);
        let store = CustomExerciseStore::new(&root);
        let exercise = metadata("demo_move", "旧名字", 1_700_000_000);
        store.save(&exercise, &stored_clip("demo_move")).unwrap();

        let renamed = store.rename(exercise.id, "新名字").unwrap();
        assert_eq!(renamed.name_zh, "新名字");
        let defaults = store.update_defaults(exercise.id, 4, 20).unwrap();
        assert_eq!(defaults.default_sets, 4);
        assert_eq!(defaults.default_reps, 20);
        let loaded = store.load();
        assert_eq!(loaded.exercises[0].metadata.name_zh, "新名字");
        assert_eq!(loaded.exercises[0].metadata.default_sets, 4);
        assert_eq!(loaded.exercises[0].metadata.default_reps, 20);
        assert_eq!(loaded.exercises[0].clip, stored_clip("demo_move"));

        store.delete(exercise.id).unwrap();
        assert!(!root.join("demo_move").exists());
        assert!(store.load().exercises.is_empty());
        assert_eq!(
            store.delete(exercise.id).unwrap_err(),
            CustomExerciseError::NotFound(exercise.id)
        );
        // Built-in ids are rejected by every mutating call.
        assert!(matches!(
            store.update_metadata(&CustomExercise {
                id: ExerciseId::GobletSquat,
                name_zh: "深蹲".to_string(),
                default_sets: 3,
                default_reps: 10,
                tempo_seconds: 4,
                tips_zh: Vec::new(),
                mirrored: false,
                created_at_unix_seconds: 0,
            }),
            Err(CustomExerciseError::InvalidMetadata(_))
        ));
        assert!(matches!(
            store.delete(ExerciseId::GobletSquat),
            Err(CustomExerciseError::InvalidMetadata(_))
        ));
    }

    #[test]
    fn custom_exercise_ids_round_trip_through_plans_and_history() {
        use raiden_history::{RecordMode, SetMetrics, TrainingRecord};
        use raiden_plan::{Plan, PlanDay, PlanExercise, PlanLibrary};

        let directory = tempfile::tempdir().unwrap();
        let session_store = crate::SessionStore::new(directory.path().join("session.json"));
        let custom_id = ExerciseId::custom("demo_move").expect("custom id");

        let mut library = PlanLibrary::new();
        library
            .add_plan(
                Plan::new(
                    "mixed",
                    "混合计划",
                    vec![PlanDay::single(PlanExercise::new(custom_id, 3, 12, 60))],
                )
                .expect("valid plan"),
            )
            .unwrap();
        session_store.save_plans(&library).unwrap();
        let loaded_plans =
            crate::SessionStore::new(directory.path().join("session.json")).load_plans();
        assert_eq!(loaded_plans.dropped, 0);
        let day = &loaded_plans.library.plan("mixed").unwrap().days[0];
        assert_eq!(day.exercises[0].exercise_id, custom_id);
        assert_eq!(day.exercises[0].target_reps, 12);

        let record = TrainingRecord::new(
            1,
            1_000,
            1_180,
            custom_id,
            None,
            RecordMode::DemoOnly,
            1,
            vec![SetMetrics {
                target_reps: 12,
                reps: 12,
                values: [0.0; 3],
                average_phase_seconds: [0.0; 2],
            }],
        )
        .expect("custom record");
        let history = raiden_history::TrainingHistory::from_records([record]);
        session_store.save_history(&history).unwrap();
        let loaded_history =
            crate::SessionStore::new(directory.path().join("session.json")).load_history();
        assert_eq!(loaded_history.status, crate::LoadStatus::Loaded);
        assert_eq!(loaded_history.dropped, 0);
        let loaded = loaded_history.history.latest().expect("record");
        assert_eq!(loaded.exercise_id(), custom_id);
        assert_eq!(loaded.mode(), RecordMode::DemoOnly);
        assert_eq!(loaded.sets()[0].reps, 12);
        // Built-in records and specs still parse alongside the custom id.
        assert_eq!(
            ExerciseId::parse("goblet_squat"),
            Some(ExerciseId::GobletSquat)
        );
    }

    #[test]
    fn empty_or_missing_root_loads_empty_without_warnings() {
        let directory = tempfile::tempdir().unwrap();
        let store = CustomExerciseStore::new(directory.path().join("custom-exercises"));
        let outcome = store.load();
        assert!(outcome.exercises.is_empty());
        assert!(outcome.warnings.is_empty());
    }

    #[test]
    fn old_session_plans_and_history_files_without_custom_exercises_still_load() {
        // Built-in compatibility: the companion files remain schema v1/v2 and
        // simply omit the custom-exercises directory entirely.
        let directory = tempfile::tempdir().unwrap();
        let session_store = crate::SessionStore::new(directory.path().join("session.json"));
        let session = session_store.load();
        assert_eq!(session.status, crate::LoadStatus::Missing);
        let plans = session_store.load_plans();
        assert_eq!(plans.status, crate::LoadStatus::Missing);
        let history = session_store.load_history();
        assert_eq!(history.status, crate::LoadStatus::Missing);
        let custom =
            CustomExerciseStore::new(directory.path().join(CUSTOM_EXERCISES_DIR_NAME)).load();
        assert!(custom.exercises.is_empty());
        assert!(custom.warnings.is_empty());
    }
}

//! Persistence for workout plans (schema v1, issue #39).
//!
//! Scheduling and completion rules live in `raiden-plan`;
//! `SessionStore::load_plans` / `save_plans` only translate that pure value
//! to and from `plans.json`, beside `session.json` / `history.json`, with
//! the same atomic-write and fallback rules as the other two files:
//!
//! * writes are atomic (same-directory temporary file + `sync_all` +
//!   rename) via the shared `write_atomic` helper from #23;
//! * a wholly unusable file (not JSON, not a v1 object, `plans` not an
//!   array, malformed `active_plan_id` / `progress`) is moved to
//!   `plans.json.corrupt.bak` (newest 3 kept) and an empty library is
//!   returned;
//! * one invalid plan is dropped (and counted in
//!   [`PlansLoadOutcome::dropped`]) without losing the rest; progress
//!   entries for unknown plans are dropped silently, and a dangling
//!   active id becomes `None`;
//! * out-of-range numbers never panic: they are clamped through the
//!   `raiden-plan` constructors (sets 1–5, reps per exercise safe range,
//!   rest 60–90 s) and progress is sanitized against its owning plan.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;

use raiden_exercise::ExerciseId;
use raiden_plan::{Plan, PlanDay, PlanExercise, PlanLibrary, PlanProgress, Schedule};
use serde::{Deserialize, Serialize};

use crate::session_store::{
    LoadStatus, SessionStore, StoreError, backup_corrupt_file, write_atomic,
};

/// Current on-disk schema version of `plans.json`.
pub const PLANS_SCHEMA_VERSION: u32 = 1;

/// Result of reading `plans.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct PlansLoadOutcome {
    /// Restored library, empty when the file is missing or unusable.
    /// Built-in templates are not part of the file; they stay compile-time
    /// data in `raiden-plan`.
    pub library: PlanLibrary,
    /// Why the library contains what it does.
    pub status: LoadStatus,
    /// Number of persisted plans dropped because they were invalid,
    /// duplicated, or beyond the 20-plan limit. Orphaned progress entries
    /// are not counted here.
    pub dropped: usize,
}

impl SessionStore {
    /// Companion file that stores workout plans and their progress.
    pub fn plans_path(&self) -> std::path::PathBuf {
        self.path().with_file_name("plans.json")
    }

    /// Loads the plan library. Missing, corrupt, unreadable and
    /// unknown-version files all produce an empty library instead of an
    /// error; a single bad plan is dropped and counted.
    pub fn load_plans(&self) -> PlansLoadOutcome {
        let path = self.plans_path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return PlansLoadOutcome {
                    library: PlanLibrary::new(),
                    status: LoadStatus::Missing,
                    dropped: 0,
                };
            }
            Err(_) => {
                return PlansLoadOutcome {
                    library: PlanLibrary::new(),
                    status: LoadStatus::Unreadable,
                    dropped: 0,
                };
            }
        };

        let corrupt = |status: LoadStatus| {
            backup_corrupt_file(&path);
            PlansLoadOutcome {
                library: PlanLibrary::new(),
                status,
                dropped: 0,
            }
        };

        let value: serde_json::Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(_) => return corrupt(LoadStatus::Corrupt),
        };
        match decode_plans_tolerant(&value) {
            Ok(decoded) => PlansLoadOutcome {
                library: decoded.library,
                status: LoadStatus::Loaded,
                dropped: decoded.dropped_plans,
            },
            Err(PlansFileError::UnsupportedVersion(_)) => corrupt(LoadStatus::UnsupportedVersion),
            Err(PlansFileError::Malformed) => corrupt(LoadStatus::Corrupt),
        }
    }

    /// Writes the whole library atomically as schema v1: a temporary file
    /// in the same directory is flushed, synced and renamed over
    /// `plans.json`.
    pub fn save_plans(&self, library: &PlanLibrary) -> Result<(), StoreError> {
        write_atomic(&self.plans_path(), &plans_bytes(library)?)
    }
}

/// Serializes a plan library exactly as `plans.json` stores it, with the
/// trailing newline the file format uses (#46 backups embed these bytes).
pub(crate) fn plans_bytes(library: &PlanLibrary) -> Result<Vec<u8>, StoreError> {
    let persisted = PersistedPlans::from_library(library);
    let mut bytes = serde_json::to_vec_pretty(&persisted)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// The JSON object a default `plans.json` would contain, used by backups when
/// the file does not exist yet (#46).
pub(crate) fn plans_value(library: &PlanLibrary) -> Result<serde_json::Value, StoreError> {
    Ok(serde_json::to_value(PersistedPlans::from_library(library))?)
}

/// Strictly decodes one `plans.json` object for the backup importer (#46).
///
/// [`SessionStore::load_plans`] tolerates one bad plan by dropping it; a
/// backup may not, so any drop or structural problem is reported here.
pub(crate) fn decode_plans_value(
    value: &serde_json::Value,
) -> Result<PlanLibrary, PlansDecodeError> {
    if value.get("version").and_then(serde_json::Value::as_u64)
        != Some(u64::from(PLANS_SCHEMA_VERSION))
    {
        return Err(PlansDecodeError::UnsupportedVersion(
            value
                .get("version")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
        ));
    }
    let decoded = decode_plans_tolerant(value).map_err(|error| match error {
        PlansFileError::UnsupportedVersion(found) => PlansDecodeError::UnsupportedVersion(found),
        PlansFileError::Malformed => PlansDecodeError::Malformed,
    })?;
    if decoded.dropped_plans > 0 {
        return Err(PlansDecodeError::InvalidPlan);
    }
    if decoded.dropped_progress > 0 {
        return Err(PlansDecodeError::InvalidProgress);
    }
    Ok(decoded.library)
}

/// Why a backup's `plans` partition cannot be restored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlansDecodeError {
    /// The partition's `version` is missing or not the supported one.
    UnsupportedVersion(u64),
    /// The partition is not shaped like a v1 plans file.
    Malformed,
    /// One plan is invalid, duplicated or beyond the 20-plan limit.
    InvalidPlan,
    /// One progress entry is invalid or points at no plan in the file.
    InvalidProgress,
}

/// Result of the tolerant read used by [`SessionStore::load_plans`].
struct DecodedPlans {
    library: PlanLibrary,
    dropped_plans: usize,
    dropped_progress: usize,
}

/// Why a `plans.json` object cannot be read at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlansFileError {
    UnsupportedVersion(u64),
    Malformed,
}

/// Shared reader for loading and backup validation: one bad plan or progress
/// row is counted instead of failing the library.
fn decode_plans_tolerant(value: &serde_json::Value) -> Result<DecodedPlans, PlansFileError> {
    if value.get("version").and_then(serde_json::Value::as_u64)
        != Some(u64::from(PLANS_SCHEMA_VERSION))
    {
        let found = value
            .get("version")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        return Err(PlansFileError::UnsupportedVersion(found));
    }
    let Some(raw_plans) = value.get("plans").and_then(serde_json::Value::as_array) else {
        return Err(PlansFileError::Malformed);
    };
    let active_plan_id = match value.get("active_plan_id") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(id)) => Some(id.clone()),
        Some(_) => return Err(PlansFileError::Malformed),
    };
    let raw_progress: &[serde_json::Value] = match value.get("progress") {
        None | Some(serde_json::Value::Null) => &[],
        Some(serde_json::Value::Array(entries)) => entries,
        Some(_) => return Err(PlansFileError::Malformed),
    };

    let mut plans: Vec<Plan> = Vec::new();
    let mut dropped_plans = 0usize;
    for raw in raw_plans {
        let decoded = serde_json::from_value::<PersistedPlan>(raw.clone())
            .ok()
            .and_then(PersistedPlan::into_plan);
        match decoded {
            Some(plan)
                if plans.len() < raiden_plan::MAX_CUSTOM_PLANS
                    && !plans.iter().any(|existing| existing.id == plan.id) =>
            {
                plans.push(plan);
            }
            _ => dropped_plans += 1,
        }
    }

    let mut progress: BTreeMap<String, PlanProgress> = BTreeMap::new();
    let mut dropped_progress = 0usize;
    for raw in raw_progress {
        if let Some((plan_id, entry)) = serde_json::from_value::<PersistedProgress>(raw.clone())
            .ok()
            .and_then(PersistedProgress::into_entry)
            && plans.iter().any(|plan| plan.id == plan_id)
        {
            progress.entry(plan_id).or_insert(entry);
        } else {
            dropped_progress += 1;
        }
    }

    Ok(DecodedPlans {
        library: PlanLibrary::from_parts(plans, active_plan_id, progress),
        dropped_plans,
        dropped_progress,
    })
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedPlans {
    version: u32,
    #[serde(default)]
    plans: Vec<PersistedPlan>,
    #[serde(default)]
    active_plan_id: Option<String>,
    #[serde(default)]
    progress: Vec<PersistedProgress>,
}

impl PersistedPlans {
    fn from_library(library: &PlanLibrary) -> Self {
        Self {
            version: PLANS_SCHEMA_VERSION,
            plans: library
                .plans()
                .iter()
                .map(PersistedPlan::from_plan)
                .collect(),
            active_plan_id: library.active_plan_id().map(str::to_string),
            progress: library
                .progress()
                .iter()
                .map(|(plan_id, progress)| PersistedProgress::from_entry(plan_id, progress))
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedPlan {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default = "default_schedule")]
    schedule: String,
    #[serde(default)]
    repeats: bool,
    #[serde(default)]
    description_zh: String,
    #[serde(default)]
    source_template_id: Option<String>,
    #[serde(default)]
    days: Vec<PersistedDay>,
}

fn default_schedule() -> String {
    Schedule::Sequential.as_str().to_string()
}

impl PersistedPlan {
    fn from_plan(plan: &Plan) -> Self {
        Self {
            id: plan.id.clone(),
            name: plan.name.clone(),
            schedule: plan.schedule.as_str().to_string(),
            repeats: plan.repeats,
            description_zh: plan.description_zh.clone(),
            source_template_id: plan.source_template_id.clone(),
            days: plan.days.iter().map(PersistedDay::from_day).collect(),
        }
    }

    /// Rebuilds the plan through the `raiden-plan` constructors so every
    /// persisted number is clamped by the domain rules. An unknown
    /// exercise id drops the whole plan (the caller counts it).
    fn into_plan(self) -> Option<Plan> {
        let mut days = Vec::with_capacity(self.days.len());
        for day in self.days {
            let mut exercises = Vec::with_capacity(day.exercises.len());
            for slot in day.exercises {
                let exercise_id = ExerciseId::parse(&slot.exercise_id)?;
                exercises.push(
                    PlanExercise::new(
                        exercise_id,
                        u8::try_from(slot.sets).unwrap_or(u8::MAX),
                        u8::try_from(slot.target_reps).unwrap_or(u8::MAX),
                        u16::try_from(slot.rest_seconds).unwrap_or(u16::MAX),
                    )
                    .with_weight_note(slot.weight_note),
                );
            }
            days.push(PlanDay::with_inter_exercise_rest(
                exercises,
                u16::try_from(day.inter_exercise_rest_seconds).unwrap_or(u16::MAX),
            ));
        }
        let plan = Plan {
            id: self.id,
            name: self.name,
            schedule: Schedule::parse(&self.schedule),
            repeats: self.repeats,
            description_zh: self.description_zh,
            source_template_id: self.source_template_id,
            days,
        }
        .sanitized();
        plan.validate().ok()?;
        Some(plan)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedDay {
    #[serde(default = "default_inter_exercise_rest")]
    inter_exercise_rest_seconds: u32,
    #[serde(default)]
    exercises: Vec<PersistedExercise>,
}

fn default_inter_exercise_rest() -> u32 {
    u32::from(raiden_plan::DEFAULT_INTER_EXERCISE_REST_SECONDS)
}

impl PersistedDay {
    fn from_day(day: &PlanDay) -> Self {
        Self {
            inter_exercise_rest_seconds: u32::from(day.inter_exercise_rest_seconds),
            exercises: day
                .exercises
                .iter()
                .map(PersistedExercise::from_slot)
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedExercise {
    #[serde(default)]
    exercise_id: String,
    #[serde(default)]
    sets: u32,
    #[serde(default)]
    target_reps: u32,
    #[serde(default)]
    rest_seconds: u32,
    #[serde(default)]
    weight_note: Option<String>,
}

impl PersistedExercise {
    fn from_slot(slot: &PlanExercise) -> Self {
        Self {
            exercise_id: slot.exercise_id.as_str().to_string(),
            sets: u32::from(slot.sets),
            target_reps: u32::from(slot.target_reps),
            rest_seconds: u32::from(slot.rest_seconds),
            weight_note: slot.weight_note.clone(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedProgress {
    #[serde(default)]
    plan_id: String,
    #[serde(default)]
    next_day_index: u64,
    #[serde(default)]
    completed_days: Vec<u64>,
    #[serde(default)]
    partial_sets: Vec<PersistedPartial>,
    #[serde(default)]
    skipped_exercises: Vec<PersistedSkipped>,
    #[serde(default)]
    paused: bool,
    #[serde(default)]
    rest_date: Option<String>,
    #[serde(default)]
    completed_cycles: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedPartial {
    #[serde(default)]
    day_index: u64,
    #[serde(default)]
    exercise_id: String,
    #[serde(default)]
    completed_sets: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedSkipped {
    #[serde(default)]
    day_index: u64,
    #[serde(default)]
    exercise_id: String,
}

impl PersistedProgress {
    fn from_entry(plan_id: &str, progress: &PlanProgress) -> Self {
        Self {
            plan_id: plan_id.to_string(),
            next_day_index: u64::try_from(progress.next_day_index()).unwrap_or(u64::MAX),
            completed_days: progress
                .completed_days()
                .iter()
                .map(|day| u64::try_from(*day).unwrap_or(u64::MAX))
                .collect(),
            partial_sets: progress
                .partial_sets()
                .iter()
                .map(
                    |((day_index, exercise_id), completed_sets)| PersistedPartial {
                        day_index: u64::try_from(*day_index).unwrap_or(u64::MAX),
                        exercise_id: exercise_id.as_str().to_string(),
                        completed_sets: u32::from(*completed_sets),
                    },
                )
                .collect(),
            skipped_exercises: progress
                .skipped_exercises()
                .iter()
                .flat_map(|(day_index, exercises)| {
                    exercises.iter().map(move |exercise_id| PersistedSkipped {
                        day_index: u64::try_from(*day_index).unwrap_or(u64::MAX),
                        exercise_id: exercise_id.as_str().to_string(),
                    })
                })
                .collect(),
            paused: progress.paused(),
            rest_date: progress.rest_date().map(str::to_string),
            completed_cycles: progress.completed_cycles(),
        }
    }

    /// Rebuilds the progress entry; individual partial/skipped rows with
    /// an unknown exercise or oversized index are dropped, the entry
    /// itself survives. Sanitization against the owning plan happens in
    /// [`PlanLibrary::from_parts`].
    fn into_entry(self) -> Option<(String, PlanProgress)> {
        if self.plan_id.trim().is_empty() {
            return None;
        }
        let to_usize = |value: u64| usize::try_from(value).ok();
        let completed_days: BTreeSet<usize> = self
            .completed_days
            .into_iter()
            .filter_map(to_usize)
            .collect();
        let mut partial_sets: BTreeMap<(usize, ExerciseId), u8> = BTreeMap::new();
        for row in self.partial_sets {
            if let (Some(day_index), Some(exercise_id)) =
                (to_usize(row.day_index), ExerciseId::parse(&row.exercise_id))
            {
                partial_sets.insert(
                    (day_index, exercise_id),
                    u8::try_from(row.completed_sets).unwrap_or(u8::MAX),
                );
            }
        }
        let mut skipped_exercises: BTreeMap<usize, BTreeSet<ExerciseId>> = BTreeMap::new();
        for row in self.skipped_exercises {
            if let (Some(day_index), Some(exercise_id)) =
                (to_usize(row.day_index), ExerciseId::parse(&row.exercise_id))
            {
                skipped_exercises
                    .entry(day_index)
                    .or_default()
                    .insert(exercise_id);
            }
        }
        Some((
            self.plan_id,
            PlanProgress::from_parts(
                to_usize(self.next_day_index).unwrap_or(usize::MAX),
                completed_days,
                partial_sets,
                skipped_exercises,
                self.paused,
                self.rest_date,
                self.completed_cycles,
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_store::temporary_path_for;
    use raiden_exercise::ExerciseId;
    use raiden_history::{PlanSnapshot, RecordMode, SetMetrics, TrainingHistory, TrainingRecord};
    use raiden_plan::{
        AttemptMode, BUILTIN_FULLBODY_CIRCUIT_ID, BUILTIN_SQUAT_7D_ID, ExerciseAttempt,
    };
    use tempfile::tempdir;

    fn store_in(directory: &tempfile::TempDir) -> SessionStore {
        SessionStore::new(directory.path().join("session.json"))
    }

    fn rich_library() -> PlanLibrary {
        let mut library = PlanLibrary::new();
        library
            .enable_template(BUILTIN_SQUAT_7D_ID, "user-a")
            .unwrap();
        library
            .record_day_attempt(
                "user-a",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(ExerciseId::GobletSquat, 2)],
            )
            .unwrap();
        library
            .record_day_attempt(
                "user-a",
                1,
                AttemptMode::DemoOnly,
                &[ExerciseAttempt::completed(ExerciseId::GobletSquat, 1)],
            )
            .unwrap();
        let multi = Plan {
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
        library.add_plan(multi).unwrap();
        library
            .record_day_attempt(
                "custom-b",
                0,
                AttemptMode::Assessed,
                &[
                    ExerciseAttempt::completed(ExerciseId::GobletSquat, 3),
                    ExerciseAttempt::skipped(ExerciseId::BicepsCurl),
                ],
            )
            .unwrap();
        library.set_paused("custom-b", true).unwrap();
        library
            .enable_template(BUILTIN_FULLBODY_CIRCUIT_ID, "circuit")
            .unwrap();
        library
            .record_day_attempt(
                "circuit",
                0,
                AttemptMode::Assessed,
                &[
                    ExerciseAttempt::completed(ExerciseId::GobletSquat, 3),
                    ExerciseAttempt::completed(ExerciseId::StandingPress, 3),
                    ExerciseAttempt::completed(ExerciseId::BicepsCurl, 3),
                ],
            )
            .unwrap();
        library.set_rest_day("circuit", "2026-12-10").unwrap();
        library.activate_plan("user-a").unwrap();
        library
    }

    #[test]
    fn a_missing_plans_file_is_an_empty_library() {
        let directory = tempdir().unwrap();
        let outcome = store_in(&directory).load_plans();
        assert_eq!(outcome.status, LoadStatus::Missing);
        assert!(outcome.library.is_empty());
        assert_eq!(outcome.dropped, 0);
    }

    #[test]
    fn plans_round_trip_and_a_restart_restores_the_same_library() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("nested").join("session.json");
        let expected = rich_library();
        {
            let store = SessionStore::new(&path);
            store.save_plans(&expected).unwrap();
        }
        // Simulated restart: a brand-new store over the same directory.
        let restarted = SessionStore::new(&path);
        let outcome = restarted.load_plans();
        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert_eq!(outcome.dropped, 0);
        assert_eq!(outcome.library, expected);
        assert_eq!(outcome.library.active_plan_id(), Some("user-a"));
        let progress_a = outcome.library.progress_for("user-a").unwrap();
        assert_eq!(progress_a.next_day_index(), 1);
        assert_eq!(
            progress_a.partial_completed_sets(1, ExerciseId::GobletSquat),
            1,
            "partial sets survive the restart for resuming"
        );
        let progress_b = outcome.library.progress_for("custom-b").unwrap();
        assert!(progress_b.paused());
        assert!(progress_b.is_skipped(0, ExerciseId::BicepsCurl));
        let circuit = outcome.library.progress_for("circuit").unwrap();
        assert_eq!(circuit.completed_cycles(), 1);
        assert_eq!(circuit.next_day_index(), 0);
        // The rest date is persisted but only matches its own date.
        assert!(outcome.library.is_rest_day("circuit", "2026-12-10"));
        assert!(!outcome.library.is_rest_day("circuit", "2026-12-11"));
    }

    #[test]
    fn written_file_is_version_one_and_lives_beside_session_and_history() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        assert_eq!(store.plans_path(), directory.path().join("plans.json"));
        assert_eq!(
            store.plans_path().parent(),
            store.history_path().parent(),
            "plans.json sits in the same directory as session.json/history.json"
        );
        store.save_plans(&rich_library()).unwrap();
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(store.plans_path()).unwrap()).unwrap();
        assert_eq!(value["version"], PLANS_SCHEMA_VERSION);
        assert_eq!(value["version"], 1);
        assert_eq!(value["active_plan_id"], "user-a");
        assert!(value["plans"].as_array().is_some());
        assert!(value["progress"].as_array().is_some());
        // Built-in templates themselves are never persisted.
        let ids: Vec<&str> = value["plans"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|plan| plan["id"].as_str())
            .collect();
        assert!(!ids.contains(&BUILTIN_SQUAT_7D_ID));
        assert!(ids.contains(&"user-a"));
    }

    #[test]
    fn saving_an_empty_library_writes_a_versioned_empty_file() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        store.save_plans(&PlanLibrary::new()).unwrap();
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(store.plans_path()).unwrap()).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["plans"], serde_json::json!([]));
        assert_eq!(value["active_plan_id"], serde_json::Value::Null);
        assert_eq!(store.load_plans().library, PlanLibrary::new());
    }

    #[test]
    fn corrupt_json_falls_back_to_an_empty_library_and_keeps_a_backup() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        fs::write(store.plans_path(), b"{ not json").unwrap();
        let outcome = store.load_plans();
        assert_eq!(outcome.status, LoadStatus::Corrupt);
        assert!(outcome.library.is_empty());
        assert!(directory.path().join("plans.json.corrupt.bak").exists());
        assert!(!store.plans_path().exists());
        assert_eq!(store.load_plans().status, LoadStatus::Missing);
    }

    #[test]
    fn unknown_versions_fall_back_to_an_empty_library_and_keep_a_backup() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        fs::write(store.plans_path(), br#"{"version":999,"plans":[]}"#).unwrap();
        let outcome = store.load_plans();
        assert_eq!(outcome.status, LoadStatus::UnsupportedVersion);
        assert!(outcome.library.is_empty());
        assert!(directory.path().join("plans.json.corrupt.bak").exists());
    }

    #[test]
    fn corruptions_rotate_and_keep_only_the_newest_three_backups() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        for round in 1..=4 {
            fs::write(store.plans_path(), format!("corrupt-{round}")).unwrap();
            assert_eq!(store.load_plans().status, LoadStatus::Corrupt);
        }
        assert_eq!(
            fs::read_to_string(directory.path().join("plans.json.corrupt.bak")).unwrap(),
            "corrupt-4"
        );
        assert_eq!(
            fs::read_to_string(directory.path().join("plans.json.corrupt.bak.1")).unwrap(),
            "corrupt-3"
        );
        assert_eq!(
            fs::read_to_string(directory.path().join("plans.json.corrupt.bak.2")).unwrap(),
            "corrupt-2"
        );
        assert!(!directory.path().join("plans.json.corrupt.bak.3").exists());
    }

    #[test]
    fn one_bad_plan_is_dropped_and_the_rest_survive_clamped() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        fs::write(
            store.plans_path(),
            r#"{
              "version": 1,
              "active_plan_id": "bad-exercise",
              "plans": [
                {"id":"good","name":"好计划","schedule":"sequential","repeats":false,
                 "days":[{"inter_exercise_rest_seconds":90,"exercises":[
                   {"exercise_id":"goblet_squat","sets":99,"target_reps":1,"rest_seconds":5,"weight_note":" 4 kg "}]}]},
                {"id":"bad-exercise","name":"坏动作","schedule":"sequential","repeats":false,
                 "days":[{"inter_exercise_rest_seconds":90,"exercises":[
                   {"exercise_id":"not_an_exercise","sets":3,"target_reps":10,"rest_seconds":60}]}]},
                {"id":"no-days","name":"没有训练日","schedule":"sequential","repeats":false,"days":[]},
                {"id":"good","name":"重复编号","schedule":"sequential","repeats":false,
                 "days":[{"inter_exercise_rest_seconds":90,"exercises":[
                   {"exercise_id":"goblet_squat","sets":3,"target_reps":10,"rest_seconds":60}]}]},
                {"id":"clamped","name":"越界计划","schedule":"bogus-mode","repeats":false,
                 "days":[{"inter_exercise_rest_seconds":99999,"exercises":[
                   {"exercise_id":"biceps_curl","sets":0,"target_reps":99,"rest_seconds":120}]}]}
              ],
              "progress": [
                {"plan_id":"good","next_day_index":99,"completed_days":[7],
                 "partial_sets":[{"day_index":0,"exercise_id":"goblet_squat","completed_sets":99}],
                 "skipped_exercises":[],"paused":false,"rest_date":"2026-12-10","completed_cycles":4},
                {"plan_id":"bad-exercise","next_day_index":0,"completed_days":[],
                 "partial_sets":[],"skipped_exercises":[],"paused":true,"rest_date":null,"completed_cycles":0}
              ]
            }"#,
        )
        .unwrap();

        let outcome = store.load_plans();
        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert_eq!(
            outcome.dropped, 3,
            "bad exercise, no-days and duplicate plans dropped"
        );
        let ids: Vec<&str> = outcome
            .library
            .plans()
            .iter()
            .map(|plan| plan.id.as_str())
            .collect();
        assert_eq!(ids, vec!["good", "clamped"]);
        assert_eq!(
            outcome.library.active_plan_id(),
            None,
            "an active id pointing at a dropped plan is cleared"
        );
        let good = outcome.library.plan("good").unwrap();
        let slot = &good.days[0].exercises[0];
        assert_eq!((slot.sets, slot.target_reps, slot.rest_seconds), (5, 8, 60));
        assert_eq!(slot.weight_note.as_deref(), Some("4 kg"));
        let clamped = outcome.library.plan("clamped").unwrap();
        let slot = &clamped.days[0].exercises[0];
        assert_eq!(
            (slot.sets, slot.target_reps, slot.rest_seconds),
            (1, 15, 90)
        );
        assert_eq!(
            clamped.schedule,
            Schedule::Sequential,
            "unknown mode falls back"
        );
        assert_eq!(clamped.days[0].inter_exercise_rest_seconds, 600);
        let progress = outcome.library.progress_for("good").unwrap();
        assert_eq!(progress.next_day_index(), 0, "bogus pointer recomputed");
        assert_eq!(progress.completed_count(), 0, "out-of-range day dropped");
        assert_eq!(
            progress.partial_completed_sets(0, ExerciseId::GobletSquat),
            5,
            "partial sets capped at the clamped target"
        );
        assert_eq!(
            progress.completed_cycles(),
            0,
            "non-repeating plans hold no cycles"
        );
        assert!(outcome.library.progress_for("bad-exercise").is_none());
    }

    #[test]
    fn progress_for_a_missing_plan_does_not_block_loading() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        fs::write(
            store.plans_path(),
            br#"{"version":1,"active_plan_id":null,"plans":[],"progress":[{"plan_id":"ghost","next_day_index":0,"completed_days":[],"partial_sets":[],"skipped_exercises":[],"paused":false,"rest_date":null,"completed_cycles":0}]}"#,
        )
        .unwrap();
        let outcome = store.load_plans();
        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert!(outcome.library.is_empty());
        assert!(outcome.library.progress().is_empty());
    }

    #[test]
    fn repeated_saves_leave_no_temporary_file() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let mut library = rich_library();
        store.save_plans(&library).unwrap();
        library.delete_plan("custom-b").unwrap();
        store.save_plans(&library).unwrap();
        let leftovers: Vec<_> = fs::read_dir(directory.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn a_half_written_temporary_file_never_becomes_the_plans_file() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let library = rich_library();
        store.save_plans(&library).unwrap();
        let good_bytes = fs::read(store.plans_path()).unwrap();

        let temporary = temporary_path_for(&store.plans_path());
        fs::write(&temporary, &good_bytes[..good_bytes.len() / 2]).unwrap();

        let outcome = store.load_plans();
        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert_eq!(outcome.library, library);
        assert_eq!(fs::read(store.plans_path()).unwrap(), good_bytes);

        store.save_plans(&library).unwrap();
        assert!(!temporary.exists());
    }

    #[test]
    fn deleting_a_plan_never_deletes_local_training_records() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let mut library = rich_library();
        // A history record trained under custom-b carries its snapshot.
        let snapshot = library.plan("custom-b").unwrap().snapshot(0).unwrap();
        let mut history = TrainingHistory::new();
        let group = history.next_session_group();
        let stored_snapshot = PlanSnapshot::new(
            snapshot.plan_id.clone(),
            snapshot.plan_name.clone(),
            snapshot.day_index,
        );
        let record = TrainingRecord::new(
            group,
            100,
            200,
            ExerciseId::GobletSquat,
            Some(stored_snapshot),
            RecordMode::Assessed,
            3,
            vec![SetMetrics {
                target_reps: 10,
                reps: 10,
                values: [0.8, 0.1, 0.0],
                average_phase_seconds: [1.9, 1.1],
            }],
        )
        .unwrap();
        assert!(history.push(record));
        store.save_history(&history).unwrap();
        let history_bytes_before = fs::read(store.history_path()).unwrap();

        store.save_plans(&library).unwrap();
        library.delete_plan("custom-b").unwrap();
        library.switch_plan("user-a").unwrap();
        store.save_plans(&library).unwrap();

        assert_eq!(
            fs::read(store.history_path()).unwrap(),
            history_bytes_before,
            "plan deletion/switching does not touch history.json"
        );
        let outcome = store.load_history();
        assert_eq!(outcome.history, history);
        let loaded = outcome.history.latest().unwrap();
        assert_eq!(
            loaded.plan(),
            Some(&PlanSnapshot::new("custom-b", "我的双动作", 0)),
            "history still shows the snapshot after the plan is deleted"
        );
        assert!(store.load_plans().library.plan("custom-b").is_none());
    }
}

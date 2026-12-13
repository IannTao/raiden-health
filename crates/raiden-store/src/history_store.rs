//! Persistence for the local training history (schema v2, issue #23).
//!
//! Growth, grouping and trend rules live in `raiden-history`.
//! `SessionStore::load_history` / `save_history` only translate that pure
//! value to and from `history.json`, with the same atomic-write and fallback
//! rules as `session.json`:
//!
//! * v2 is written on every save; there is no record cap and no eviction.
//! * v1 (MVP-7) files migrate on read — see [`migrate_v1_record`] — and the
//!   next save writes v2.
//! * One corrupt record is dropped (and counted in
//!   [`HistoryLoadOutcome::dropped`]) without losing the rest. A wholly
//!   unusable file is moved to `history.json.corrupt.bak` (newest 3 kept)
//!   and an empty history is returned.

use std::fs;
use std::io;

use raiden_exercise::ExerciseId;
use raiden_history::{Feel, PlanSnapshot, RecordMode, SetMetrics, TrainingHistory, TrainingRecord};
use serde::{Deserialize, Serialize};

use crate::session_store::{
    LoadStatus, SessionStore, StoreError, backup_corrupt_file, write_atomic,
};

/// Current on-disk schema version of `history.json`.
pub const HISTORY_SCHEMA_VERSION: u32 = 2;

/// v1 (MVP-7) schema version, still readable for migration.
const HISTORY_V1_SCHEMA_VERSION: u64 = 1;

/// Result of reading the local training history.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryLoadOutcome {
    /// Restored history, empty when the file is missing or unusable.
    pub history: TrainingHistory,
    /// Why the history contains what it does.
    pub status: LoadStatus,
    /// Number of persisted records dropped because they were invalid.
    pub dropped: usize,
}

impl SessionStore {
    /// Loads the training history. Missing, corrupt, unreadable and
    /// unknown-version files all produce an empty history instead of an
    /// error; a single bad record is dropped and counted.
    pub fn load_history(&self) -> HistoryLoadOutcome {
        let path = self.history_path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return HistoryLoadOutcome {
                    history: TrainingHistory::new(),
                    status: LoadStatus::Missing,
                    dropped: 0,
                };
            }
            Err(_) => {
                return HistoryLoadOutcome {
                    history: TrainingHistory::new(),
                    status: LoadStatus::Unreadable,
                    dropped: 0,
                };
            }
        };

        let value: serde_json::Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(_) => {
                backup_corrupt_file(&path);
                return HistoryLoadOutcome {
                    history: TrainingHistory::new(),
                    status: LoadStatus::Corrupt,
                    dropped: 0,
                };
            }
        };

        let Some(records) = value.get("records").and_then(serde_json::Value::as_array) else {
            backup_corrupt_file(&path);
            return HistoryLoadOutcome {
                history: TrainingHistory::new(),
                status: LoadStatus::Corrupt,
                dropped: 0,
            };
        };

        match decode_history_records(&value, records) {
            Ok((history, dropped)) => HistoryLoadOutcome {
                history,
                status: LoadStatus::Loaded,
                dropped,
            },
            Err(_) => {
                backup_corrupt_file(&path);
                HistoryLoadOutcome {
                    history: TrainingHistory::new(),
                    status: LoadStatus::UnsupportedVersion,
                    dropped: 0,
                }
            }
        }
    }

    /// Writes the whole history atomically as schema v2: a temporary file in
    /// the same directory is flushed and then renamed over `history.json`.
    pub fn save_history(&self, history: &TrainingHistory) -> Result<(), StoreError> {
        write_atomic(&self.history_path(), &history_bytes(history)?)
    }
}

/// Serializes a history exactly as `history.json` stores it, with the
/// trailing newline the file format uses (#46 backups embed these bytes).
pub(crate) fn history_bytes(history: &TrainingHistory) -> Result<Vec<u8>, StoreError> {
    let persisted = PersistedHistory {
        version: HISTORY_SCHEMA_VERSION,
        records: history.records().map(PersistedRecordV2::from).collect(),
    };
    let mut bytes = serde_json::to_vec_pretty(&persisted)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// The JSON object a default `history.json` would contain, used by backups
/// when the file does not exist yet (#46).
pub(crate) fn history_value(history: &TrainingHistory) -> Result<serde_json::Value, StoreError> {
    Ok(serde_json::to_value(PersistedHistory {
        version: HISTORY_SCHEMA_VERSION,
        records: history.records().map(PersistedRecordV2::from).collect(),
    })?)
}

/// Strictly decodes one `history.json` object for the backup importer (#46).
///
/// [`SessionStore::load_history`] drops bad records and migrates v1 files; a
/// backup must restore exactly, so only current v2 files with zero dropped
/// records are accepted.
pub(crate) fn decode_history_value(
    value: &serde_json::Value,
) -> Result<TrainingHistory, HistoryDecodeError> {
    if value.get("version").and_then(serde_json::Value::as_u64)
        != Some(u64::from(HISTORY_SCHEMA_VERSION))
    {
        let found = value
            .get("version")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        return Err(HistoryDecodeError::UnsupportedVersion(found));
    }
    let Some(records) = value.get("records").and_then(serde_json::Value::as_array) else {
        return Err(HistoryDecodeError::Malformed);
    };
    match decode_history_records(value, records) {
        Ok((history, 0)) => Ok(history),
        Ok(_) => Err(HistoryDecodeError::InvalidRecord),
        Err(_) => Err(HistoryDecodeError::Malformed),
    }
}

/// Why a backup's `history` partition cannot be restored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HistoryDecodeError {
    /// The partition's `version` is missing or not the supported one.
    UnsupportedVersion(u64),
    /// The partition is not shaped like a history file.
    Malformed,
    /// At least one record cannot be rebuilt.
    InvalidRecord,
}

/// Reads `records` according to the file's version. Only `Loaded` semantics
/// are expressed here; the caller decides what to do with the drop count.
fn decode_history_records(
    value: &serde_json::Value,
    records: &[serde_json::Value],
) -> Result<(TrainingHistory, usize), ()> {
    match value.get("version").and_then(serde_json::Value::as_u64) {
        Some(version) if version == u64::from(HISTORY_SCHEMA_VERSION) => {
            let mut kept = Vec::with_capacity(records.len());
            let mut dropped = 0usize;
            for raw in records {
                // Clone per record so one bad record cannot fail the
                // whole file: it is dropped and counted instead.
                match serde_json::from_value::<PersistedRecordV2>(raw.clone())
                    .ok()
                    .and_then(PersistedRecordV2::into_record)
                {
                    Some(record) => kept.push(record),
                    None => dropped += 1,
                }
            }
            Ok((TrainingHistory::from_records(kept), dropped))
        }
        Some(version) if version == HISTORY_V1_SCHEMA_VERSION => Ok(migrate_v1_records(records)),
        _ => Err(()),
    }
}

/// Migrates v1 records: validates each one independently, sorts the valid
/// ones by `finished_at` (stable for equal timestamps, preserving file
/// order), then assigns `session_group` 1, 2, 3, … in that order.
fn migrate_v1_records(records: &[serde_json::Value]) -> (TrainingHistory, usize) {
    let mut valid: Vec<MigratedV1> = Vec::with_capacity(records.len());
    let mut dropped = 0usize;
    for (index, raw) in records.iter().enumerate() {
        match serde_json::from_value::<PersistedRecordV1>(raw.clone())
            .ok()
            .and_then(|record| record.into_migrated())
        {
            Some(mut migrated) => {
                migrated.original_index = index;
                valid.push(migrated);
            }
            None => dropped += 1,
        }
    }
    valid.sort_by_key(|migrated| (migrated.finished_at, migrated.original_index));

    let mut kept = Vec::with_capacity(valid.len());
    for (position, migrated) in valid.into_iter().enumerate() {
        let session_group = position as u64 + 1;
        let record = TrainingRecord::new(
            session_group,
            migrated.finished_at,
            migrated.finished_at,
            ExerciseId::GobletSquat,
            None,
            RecordMode::Assessed,
            migrated.total_sets,
            migrated.sets,
        );
        match record {
            Some(record) => kept.push(record),
            None => dropped += 1,
        }
    }
    (TrainingHistory::from_records(kept), dropped)
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedHistory {
    version: u32,
    records: Vec<PersistedRecordV2>,
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedRecordV2 {
    #[serde(default)]
    session_group: u64,
    #[serde(default)]
    started_at_unix_seconds: i64,
    #[serde(default)]
    finished_at_unix_seconds: i64,
    #[serde(default)]
    exercise_id: String,
    #[serde(default)]
    plan: Option<StoredPlan>,
    #[serde(default = "default_mode")]
    mode: String,
    #[serde(default)]
    completed_sets: u32,
    #[serde(default = "default_total_sets")]
    total_sets: u32,
    #[serde(default)]
    sets: Vec<PersistedSet>,
    #[serde(default)]
    feel: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

fn default_mode() -> String {
    "assessed".to_string()
}

impl PersistedRecordV2 {
    fn into_record(self) -> Option<TrainingRecord> {
        let exercise_id = ExerciseId::parse(&self.exercise_id)?;
        let mode = RecordMode::parse(&self.mode)?;
        let feel = match self.feel.as_deref() {
            None => None,
            Some(value) => Some(Feel::parse(value)?),
        };
        let plan = self
            .plan
            .map(|stored| PlanSnapshot::new(stored.plan_id, stored.plan_name, stored.day_index));
        // Trust the smaller claim: never keep more sets than the persisted
        // completed count, the total, or the sets actually present.
        let total_sets = self.total_sets.clamp(1, 12);
        let limit = usize::try_from(self.completed_sets.min(total_sets)).unwrap_or(usize::MAX);
        if limit == 0 {
            return None;
        }
        let sets: Vec<SetMetrics> = self
            .sets
            .into_iter()
            .take(limit)
            .map(SetMetrics::from)
            .collect();
        let record = TrainingRecord::new(
            self.session_group,
            self.started_at_unix_seconds,
            self.finished_at_unix_seconds,
            exercise_id,
            plan,
            mode,
            total_sets.min(u8::MAX as u32) as u8,
            sets,
        )?;
        Some(record.with_feel(feel).with_note(self.note))
    }
}

impl From<&TrainingRecord> for PersistedRecordV2 {
    fn from(record: &TrainingRecord) -> Self {
        Self {
            session_group: record.session_group(),
            started_at_unix_seconds: record.started_at_unix_seconds(),
            finished_at_unix_seconds: record.finished_at_unix_seconds(),
            exercise_id: record.exercise_id().as_str().to_string(),
            plan: record.plan().map(|plan| StoredPlan {
                plan_id: plan.plan_id.clone(),
                plan_name: plan.plan_name.clone(),
                day_index: plan.day_index,
            }),
            mode: record.mode().as_str().to_string(),
            completed_sets: u32::from(record.completed_sets()),
            total_sets: u32::from(record.total_sets()),
            sets: record.sets().iter().map(PersistedSet::from).collect(),
            feel: record.feel().map(|feel| feel.as_str().to_string()),
            note: record.note().map(str::to_string),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredPlan {
    plan_id: String,
    #[serde(default)]
    plan_name: String,
    #[serde(default)]
    day_index: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedSet {
    #[serde(default = "default_target_reps")]
    target_reps: u32,
    #[serde(default)]
    reps: u32,
    #[serde(default)]
    values: [f32; 3],
    #[serde(default)]
    average_phase_seconds: [f32; 2],
}

impl From<&SetMetrics> for PersistedSet {
    fn from(metrics: &SetMetrics) -> Self {
        Self {
            target_reps: u32::from(metrics.target_reps),
            reps: u32::from(metrics.reps),
            values: metrics.values,
            average_phase_seconds: metrics.average_phase_seconds,
        }
    }
}

impl From<PersistedSet> for SetMetrics {
    fn from(metrics: PersistedSet) -> Self {
        Self {
            target_reps: metrics.target_reps.clamp(1, 99).min(u8::MAX as u32) as u8,
            reps: metrics.reps.min(u8::MAX as u32) as u8,
            values: metrics.values,
            average_phase_seconds: metrics.average_phase_seconds,
        }
        .sanitized()
    }
}

/// One validated v1 record awaiting its migrated `session_group`.
struct MigratedV1 {
    original_index: usize,
    finished_at: i64,
    total_sets: u8,
    sets: Vec<SetMetrics>,
}

#[derive(Debug, Deserialize)]
struct PersistedRecordV1 {
    #[serde(default)]
    finished_at_unix_seconds: i64,
    #[serde(default)]
    completed_sets: u32,
    #[serde(default = "default_total_sets")]
    total_sets: u32,
    #[serde(default = "default_target_reps")]
    target_reps: u32,
    #[serde(default)]
    sets: Vec<PersistedSetV1>,
}

impl PersistedRecordV1 {
    fn into_migrated(self) -> Option<MigratedV1> {
        let total_sets = self.total_sets.clamp(1, 12);
        let limit = usize::try_from(self.completed_sets.min(total_sets)).unwrap_or(usize::MAX);
        if limit == 0 {
            return None;
        }
        let target_reps = self.target_reps.clamp(1, 99).min(u8::MAX as u32) as u8;
        let sets: Vec<SetMetrics> = self
            .sets
            .into_iter()
            .take(limit)
            .map(|set| {
                SetMetrics {
                    target_reps,
                    reps: set.reps.min(u8::MAX as u32) as u8,
                    values: [
                        set.depth_sufficient,
                        set.knee_inward_tendency,
                        set.fast_descent,
                    ],
                    average_phase_seconds: [
                        set.average_descent_seconds,
                        set.average_ascent_seconds,
                    ],
                }
                .sanitized()
            })
            .collect();
        if sets.is_empty() {
            return None;
        }
        Some(MigratedV1 {
            original_index: 0,
            finished_at: self.finished_at_unix_seconds,
            total_sets: total_sets.min(u8::MAX as u32) as u8,
            sets,
        })
    }
}

#[derive(Debug, Deserialize)]
struct PersistedSetV1 {
    #[serde(default)]
    reps: u32,
    #[serde(default)]
    depth_sufficient: f32,
    #[serde(default)]
    knee_inward_tendency: f32,
    #[serde(default)]
    fast_descent: f32,
    #[serde(default)]
    average_descent_seconds: f32,
    #[serde(default)]
    average_ascent_seconds: f32,
}

const fn default_total_sets() -> u32 {
    raiden_domain::DEFAULT_SETS as u32
}

const fn default_target_reps() -> u32 {
    raiden_domain::TARGET_REPS_DEFAULT as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_store::temporary_path_for;
    use raiden_history::RecordMode;
    use tempfile::tempdir;

    fn goblet_spec() -> &'static raiden_exercise::ExerciseSpec {
        raiden_exercise::ExerciseId::GobletSquat.spec()
    }

    fn metrics(index: i64) -> SetMetrics {
        SetMetrics {
            target_reps: 10,
            reps: 10,
            values: [0.4 + index as f32 * 0.01, 0.20, 0.10],
            average_phase_seconds: [1.9, 1.1],
        }
    }

    fn record(timestamp: i64) -> TrainingRecord {
        TrainingRecord::new(
            u64::try_from(timestamp).unwrap_or(0) + 1,
            timestamp,
            timestamp,
            ExerciseId::GobletSquat,
            None,
            RecordMode::Assessed,
            3,
            vec![
                metrics(timestamp),
                metrics(timestamp + 1),
                metrics(timestamp + 2),
            ],
        )
        .unwrap()
    }

    fn store_in(directory: &tempfile::TempDir) -> SessionStore {
        SessionStore::new(directory.path().join("session.json"))
    }

    #[test]
    fn a_missing_history_file_is_an_empty_history() {
        let directory = tempdir().unwrap();
        let outcome = store_in(&directory).load_history();
        assert_eq!(outcome.status, LoadStatus::Missing);
        assert!(outcome.history.is_empty());
        assert_eq!(outcome.dropped, 0);
    }

    #[test]
    fn writing_past_thirty_fifty_and_a_hundred_records_keeps_everything() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let mut history = TrainingHistory::new();

        for timestamp in 0..100 {
            assert!(history.push(record(timestamp)));
            store.save_history(&history).unwrap();
            if [31, 50, 100].contains(&(timestamp + 1)) {
                let outcome = store.load_history();
                assert_eq!(outcome.status, LoadStatus::Loaded);
                assert_eq!(outcome.history.len(), (timestamp + 1) as usize);
                assert_eq!(outcome.dropped, 0);
            }
        }

        let outcome = store.load_history();
        assert_eq!(
            outcome
                .history
                .records()
                .next()
                .unwrap()
                .finished_at_unix_seconds(),
            0,
            "no record is evicted at any count"
        );
        assert_eq!(
            outcome.history.latest().unwrap().finished_at_unix_seconds(),
            99
        );
    }

    #[test]
    fn a_restart_restores_records_and_the_same_trend() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("nested").join("session.json");

        let expected = {
            let store = SessionStore::new(&path);
            let mut history = TrainingHistory::new();
            for timestamp in 0..30 {
                assert!(history.push(record(timestamp)));
            }
            store.save_history(&history).unwrap();
            history
        };

        let restarted = SessionStore::new(&path).load_history();
        assert_eq!(restarted.status, LoadStatus::Loaded);
        assert_eq!(restarted.history, expected);
        assert_eq!(
            restarted.history.summary(goblet_spec()),
            expected.summary(goblet_spec())
        );
        assert_eq!(
            restarted.history.summary(goblet_spec()).trends.trends[0].arrow(),
            "↑"
        );
    }

    #[test]
    fn corrupt_json_falls_back_to_an_empty_history_and_keeps_a_backup() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        fs::write(store.history_path(), b"{ not json").unwrap();
        let outcome = store.load_history();
        assert_eq!(outcome.status, LoadStatus::Corrupt);
        assert!(outcome.history.is_empty());
        assert!(directory.path().join("history.json.corrupt.bak").exists());
        assert!(!store.history_path().exists());
        assert_eq!(store.load_history().status, LoadStatus::Missing);
    }

    #[test]
    fn unknown_versions_fall_back_to_an_empty_history_and_keep_a_backup() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        fs::write(
            store.history_path(),
            br#"{"version":999,"records":[{"finished_at_unix_seconds":1,"completed_sets":1,"sets":[{}]}]}"#,
        )
        .unwrap();
        let outcome = store.load_history();
        assert_eq!(outcome.status, LoadStatus::UnsupportedVersion);
        assert!(outcome.history.is_empty());
        assert!(directory.path().join("history.json.corrupt.bak").exists());
    }

    /// The v1 fixture was generated by the pre-#23 `save_history` code at
    /// `ff84c14` (see PR description): records are in file order
    /// 1700000100, 1699999000, 1700000200 with distinct targets/metrics.
    #[test]
    fn the_real_v1_fixture_migrates_by_time_and_the_next_save_writes_v2() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        fs::write(
            store.history_path(),
            include_str!("../tests/fixtures/history-v1.json"),
        )
        .unwrap();

        let outcome = store.load_history();

        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert_eq!(outcome.dropped, 0);
        assert_eq!(outcome.history.len(), 3);
        let records: Vec<_> = outcome.history.records().collect();
        // Groups follow finished_at order, not file order.
        assert_eq!(records[0].finished_at_unix_seconds(), 1_699_999_000);
        assert_eq!(records[0].session_group(), 1);
        assert_eq!(records[0].started_at_unix_seconds(), 1_699_999_000);
        assert_eq!(records[0].exercise_id(), ExerciseId::GobletSquat);
        assert_eq!(records[0].mode(), RecordMode::Assessed);
        assert_eq!(records[0].plan(), None);
        assert_eq!(records[0].feel(), None);
        assert_eq!(records[0].note(), None);
        assert_eq!(records[0].completed_sets(), 2);
        assert_eq!(records[0].total_sets(), 3);
        assert_eq!(records[0].sets()[0].target_reps, 8);
        assert_eq!(records[0].sets()[0].reps, 8);
        assert_eq!(records[0].sets()[0].values, [0.5, 0.4, 0.3]);
        assert_eq!(records[0].sets()[0].average_phase_seconds, [1.6, 0.9]);

        assert_eq!(records[1].finished_at_unix_seconds(), 1_700_000_100);
        assert_eq!(records[1].session_group(), 2);
        assert_eq!(records[1].completed_sets(), 3);
        assert_eq!(records[1].sets()[2].target_reps, 10);
        assert_eq!(records[1].sets()[2].values, [0.9, 0.0, 0.2]);

        assert_eq!(records[2].finished_at_unix_seconds(), 1_700_000_200);
        assert_eq!(records[2].session_group(), 3);
        assert_eq!(records[2].completed_sets(), 1);
        assert_eq!(records[2].sets()[0].target_reps, 12);

        assert_eq!(outcome.history.next_session_group(), 4);

        // The next normal save writes v2.
        store.save_history(&outcome.history).unwrap();
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(store.history_path()).unwrap()).unwrap();
        assert_eq!(value["version"], 2);
        let saved = value["records"].as_array().unwrap();
        assert_eq!(saved.len(), 3);
        assert_eq!(saved[0]["exercise_id"], "goblet_squat");
        assert_eq!(saved[0]["mode"], "assessed");
        assert_eq!(saved[0]["session_group"], 1);
        assert_eq!(saved[0]["started_at_unix_seconds"], 1_699_999_000);
        assert_eq!(saved[0]["plan"], serde_json::Value::Null);
        assert_eq!(saved[0]["feel"], serde_json::Value::Null);
        assert_eq!(saved[0]["note"], serde_json::Value::Null);
        assert_eq!(saved[0]["sets"][0]["target_reps"], 8);
        assert_eq!(
            saved[0]["sets"][0]["depth_sufficient"],
            serde_json::Value::Null
        );

        let reloaded = store.load_history();
        assert_eq!(reloaded.history, outcome.history);
        assert_eq!(reloaded.dropped, 0);
    }

    #[test]
    fn v1_zero_set_and_incomplete_records_are_dropped_on_migration() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        fs::write(
            store.history_path(),
            br#"{
              "version": 1,
              "records": [
                {"finished_at_unix_seconds": 1, "completed_sets": 0, "total_sets": 3, "target_reps": 10, "sets": []},
                {"finished_at_unix_seconds": 2, "completed_sets": 2, "total_sets": 3, "target_reps": 10, "sets": [{"reps": 10}]},
                {"finished_at_unix_seconds": 3, "completed_sets": 3, "total_sets": 3, "target_reps": 10, "sets": []}
              ]
            }"#,
        )
        .unwrap();
        let outcome = store.load_history();
        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert_eq!(outcome.history.len(), 1);
        assert_eq!(outcome.dropped, 2);
        let record = outcome.history.latest().unwrap();
        assert_eq!(record.completed_sets(), 1);
        assert_eq!(
            record.session_group(),
            1,
            "groups are contiguous over valid records"
        );
        assert_eq!(record.sets().len(), 1);
    }

    #[test]
    fn one_corrupt_v2_record_is_dropped_and_the_rest_survive() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        fs::write(
            store.history_path(),
            br#"{
              "version": 2,
              "records": [
                {"session_group":5,"started_at_unix_seconds":9,"finished_at_unix_seconds":10,"exercise_id":"goblet_squat","plan":null,"mode":"assessed","completed_sets":1,"total_sets":3,"sets":[{"target_reps":10,"reps":9,"values":[0.8,0.1,0.0],"average_phase_seconds":[1.9,1.1]}],"feel":"good","note":"4 kg"},
                {"session_group":6,"started_at_unix_seconds":19,"finished_at_unix_seconds":20,"exercise_id":"not_an_exercise","mode":"assessed","completed_sets":1,"total_sets":3,"sets":[{"target_reps":10,"reps":9,"values":[0.8,0.1,0.0],"average_phase_seconds":[1.9,1.1]}]},
                {"session_group":7,"started_at_unix_seconds":29,"finished_at_unix_seconds":30,"exercise_id":"biceps_curl","mode":"assessed","completed_sets":"three","total_sets":3,"sets":[{"target_reps":10,"reps":9,"values":[0.8,0.1,0.0],"average_phase_seconds":[1.9,1.1]}]},
                {"session_group":5,"started_at_unix_seconds":39,"finished_at_unix_seconds":40,"exercise_id":"goblet_squat","plan":{"plan_id":"p1","plan_name":"\u5165\u95e8\u8ba1\u5212","day_index":2},"mode":"demo_only","completed_sets":1,"total_sets":3,"sets":[{"target_reps":12,"reps":5,"values":[0.0,0.0,0.0],"average_phase_seconds":[0.0,0.0]}],"feel":null,"note":null}
              ]
            }"#,
        )
        .unwrap();

        let outcome = store.load_history();

        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert_eq!(outcome.dropped, 2);
        assert_eq!(outcome.history.len(), 2);
        let first = outcome.history.records().next().unwrap();
        assert_eq!(first.session_group(), 5);
        assert_eq!(first.feel(), Some(Feel::Good));
        assert_eq!(first.note(), Some("4 kg"));
        let second = outcome.history.latest().unwrap();
        assert_eq!(
            second.session_group(),
            5,
            "a duplicate session_group is legal and kept"
        );
        assert_eq!(second.mode(), RecordMode::DemoOnly);
        assert_eq!(second.exercise_id(), ExerciseId::GobletSquat);
        assert_eq!(
            second.plan(),
            Some(&PlanSnapshot::new("p1", "入门计划", 2)),
            "day_index round-trips as the stored zero-based value"
        );
    }

    #[test]
    fn v2_records_with_zero_group_or_zero_sets_are_dropped() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        fs::write(
            store.history_path(),
            br#"{
              "version": 2,
              "records": [
                {"session_group":0,"started_at_unix_seconds":1,"finished_at_unix_seconds":1,"exercise_id":"goblet_squat","mode":"assessed","completed_sets":1,"total_sets":3,"sets":[{"target_reps":10,"reps":1,"values":[0.0,0.0,0.0],"average_phase_seconds":[1.0,1.0]}]},
                {"session_group":1,"started_at_unix_seconds":2,"finished_at_unix_seconds":2,"exercise_id":"goblet_squat","mode":"assessed","completed_sets":0,"total_sets":3,"sets":[]}
              ]
            }"#,
        )
        .unwrap();

        let outcome = store.load_history();

        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert_eq!(outcome.history.len(), 0);
        assert_eq!(outcome.dropped, 2);
    }

    #[test]
    fn v2_round_trip_preserves_plan_mode_feel_note_and_per_set_targets() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let record = TrainingRecord::new(
            9,
            100,
            500,
            ExerciseId::StandingPress,
            Some(PlanSnapshot::new("plan-weekly", "日常巩固", 4)),
            RecordMode::DemoOnly,
            5,
            vec![
                SetMetrics {
                    target_reps: 8,
                    reps: 8,
                    values: [0.0; 3],
                    average_phase_seconds: [0.0; 2],
                },
                SetMetrics {
                    target_reps: 12,
                    reps: 6,
                    values: [0.0; 3],
                    average_phase_seconds: [0.0; 2],
                },
            ],
        )
        .unwrap()
        .with_feel(Some(Feel::Hard))
        .with_note(Some("换了轻一点的哑铃".to_string()));
        let mut history = TrainingHistory::new();
        history.push(record);
        store.save_history(&history).unwrap();

        let outcome = store.load_history();
        assert_eq!(outcome.dropped, 0);
        assert_eq!(outcome.history, history);
        let loaded = outcome.history.latest().unwrap();
        assert_eq!(loaded.sets()[0].target_reps, 8);
        assert_eq!(loaded.sets()[1].target_reps, 12);

        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(store.history_path()).unwrap()).unwrap();
        assert_eq!(value["records"][0]["mode"], "demo_only");
        assert_eq!(value["records"][0]["feel"], "hard");
        assert_eq!(value["records"][0]["plan"]["day_index"], 4);
    }

    #[test]
    fn out_of_range_v2_fields_are_clamped_instead_of_panicking() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        fs::write(
            store.history_path(),
            br#"{
              "version": 2,
              "records": [{
                "session_group": 3,
                "started_at_unix_seconds": 6,
                "finished_at_unix_seconds": 7,
                "exercise_id": "goblet_squat",
                "mode": "assessed",
                "completed_sets": 9,
                "total_sets": 3,
                "sets": [
                  {"target_reps": 200, "reps": 9, "values": [8.0, -3.0, 2.0],
                   "average_phase_seconds": [9999.0, 0.5]}
                ]
              }]
            }"#,
        )
        .unwrap();
        let outcome = store.load_history();
        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert_eq!(outcome.dropped, 0);
        let record = outcome.history.latest().unwrap();
        assert_eq!(record.completed_sets(), 1);
        assert_eq!(record.total_sets(), 3);
        assert_eq!(record.target_reps(), 99);
        let set = record.sets()[0];
        assert_eq!(set.values, [1.0, 0.0, 1.0]);
        assert_eq!(set.average_phase_seconds[0], 600.0);
    }

    #[test]
    fn saving_a_history_with_no_records_writes_a_versioned_empty_v2_file() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        store.save_history(&TrainingHistory::new()).unwrap();
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(store.history_path()).unwrap()).unwrap();
        assert_eq!(value["version"], HISTORY_SCHEMA_VERSION);
        assert_eq!(value["records"], serde_json::json!([]));
        assert_eq!(store.load_history().history.len(), 0);
    }

    #[test]
    fn repeated_saves_leave_no_temporary_file() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let mut history = TrainingHistory::new();
        history.push(record(1));
        store.save_history(&history).unwrap();
        history.push(record(2));
        store.save_history(&history).unwrap();

        let leftovers: Vec<_> = fs::read_dir(directory.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn a_half_written_temporary_file_never_becomes_the_history_file() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let mut history = TrainingHistory::new();
        history.push(record(1));
        history.push(record(2));
        store.save_history(&history).unwrap();
        let good_bytes = fs::read(store.history_path()).unwrap();

        let temporary = temporary_path_for(&store.history_path());
        fs::write(&temporary, &good_bytes[..good_bytes.len() / 2]).unwrap();

        let outcome = store.load_history();
        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert_eq!(outcome.history, history);
        assert_eq!(fs::read(store.history_path()).unwrap(), good_bytes);

        store.save_history(&history).unwrap();
        assert!(!temporary.exists());
    }

    #[test]
    fn history_and_session_files_live_side_by_side() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        assert_eq!(store.history_path(), directory.path().join("history.json"));
        assert_ne!(store.history_path(), store.path());
    }
}

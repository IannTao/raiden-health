//! Persistence for the rolling local training history.
//!
//! The 30-record ring, eviction and trend rules live in `raiden-history`.
//! `SessionStore::load_history` / `save_history` only translate that pure value
//! to and from `history.json`, with the same atomic-write and fallback rules as
//! `session.json`.

use std::fs;
use std::io::{self, Write};

use raiden_history::{SetMetrics, TrainingHistory, TrainingRecord};
use serde::{Deserialize, Serialize};

use crate::session_store::{LoadStatus, SessionStore, StoreError, temporary_path_for};

/// Current on-disk schema version of `history.json`.
pub const HISTORY_SCHEMA_VERSION: u32 = 1;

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
    /// Loads the rolling training history. Missing, corrupt, unreadable and
    /// unknown-version files all produce an empty history instead of an error.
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

        let Ok(persisted) = serde_json::from_slice::<PersistedHistory>(&bytes) else {
            return HistoryLoadOutcome {
                history: TrainingHistory::new(),
                status: LoadStatus::Corrupt,
                dropped: 0,
            };
        };
        if persisted.version != HISTORY_SCHEMA_VERSION {
            return HistoryLoadOutcome {
                history: TrainingHistory::new(),
                status: LoadStatus::UnsupportedVersion,
                dropped: 0,
            };
        }

        let mut records = Vec::with_capacity(persisted.records.len());
        let mut dropped = 0usize;
        for record in persisted.records {
            match record.into_record() {
                Some(record) => records.push(record),
                None => dropped += 1,
            }
        }
        HistoryLoadOutcome {
            history: TrainingHistory::from_records(records),
            status: LoadStatus::Loaded,
            dropped,
        }
    }

    /// Writes the history atomically: a temporary file in the same directory is
    /// flushed and then renamed over `history.json`.
    pub fn save_history(&self, history: &TrainingHistory) -> Result<(), StoreError> {
        let persisted = PersistedHistory {
            version: HISTORY_SCHEMA_VERSION,
            records: history.records().map(PersistedRecord::from).collect(),
        };
        let mut bytes = serde_json::to_vec_pretty(&persisted)?;
        bytes.push(b'\n');

        let path = self.history_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temporary_path = temporary_path_for(&path);
        {
            let mut file = fs::File::create(&temporary_path)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        if let Err(error) = fs::rename(&temporary_path, &path) {
            let _ = fs::remove_file(&temporary_path);
            return Err(StoreError::Io(error));
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedHistory {
    #[serde(default = "current_version")]
    version: u32,
    #[serde(default)]
    records: Vec<PersistedRecord>,
}

const fn current_version() -> u32 {
    HISTORY_SCHEMA_VERSION
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedRecord {
    #[serde(default)]
    finished_at_unix_seconds: i64,
    #[serde(default)]
    completed_sets: u8,
    #[serde(default = "default_total_sets")]
    total_sets: u8,
    #[serde(default = "default_target_reps")]
    target_reps: u8,
    #[serde(default)]
    sets: Vec<PersistedSetMetrics>,
}

impl PersistedRecord {
    fn into_record(self) -> Option<TrainingRecord> {
        let sets: Vec<SetMetrics> = self.sets.into_iter().map(SetMetrics::from).collect();
        TrainingRecord::new(
            self.finished_at_unix_seconds,
            self.completed_sets,
            self.total_sets,
            self.target_reps,
            sets,
        )
    }
}

impl From<&TrainingRecord> for PersistedRecord {
    fn from(record: &TrainingRecord) -> Self {
        Self {
            finished_at_unix_seconds: record.finished_at_unix_seconds(),
            completed_sets: record.completed_sets(),
            total_sets: record.total_sets(),
            target_reps: record.target_reps(),
            sets: record
                .sets()
                .iter()
                .map(PersistedSetMetrics::from)
                .collect(),
        }
    }
}

const fn default_total_sets() -> u8 {
    raiden_domain::DEFAULT_SETS
}

const fn default_target_reps() -> u8 {
    raiden_domain::TARGET_REPS_DEFAULT
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedSetMetrics {
    #[serde(default)]
    reps: u8,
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

// The v1 on-disk field names are unchanged in #22 (the v2 schema is #23):
// they map positionally onto the generic metric values of the goblet squat
// (depth-sufficient, knee-inward tendency, fast-descent) and its two mean
// phase seconds.
impl From<&SetMetrics> for PersistedSetMetrics {
    fn from(metrics: &SetMetrics) -> Self {
        Self {
            reps: metrics.reps,
            depth_sufficient: metrics.values[0],
            knee_inward_tendency: metrics.values[1],
            fast_descent: metrics.values[2],
            average_descent_seconds: metrics.average_phase_seconds[0],
            average_ascent_seconds: metrics.average_phase_seconds[1],
        }
    }
}

impl From<PersistedSetMetrics> for SetMetrics {
    fn from(metrics: PersistedSetMetrics) -> Self {
        Self {
            reps: metrics.reps,
            values: [
                metrics.depth_sufficient,
                metrics.knee_inward_tendency,
                metrics.fast_descent,
            ],
            average_phase_seconds: [
                metrics.average_descent_seconds,
                metrics.average_ascent_seconds,
            ],
        }
        .sanitized()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_history::HISTORY_CAPACITY;
    use tempfile::tempdir;

    fn goblet_spec() -> &'static raiden_exercise::ExerciseSpec {
        raiden_exercise::ExerciseId::GobletSquat.spec()
    }

    fn metrics(index: i64) -> SetMetrics {
        SetMetrics {
            reps: 10,
            values: [0.4 + index as f32 * 0.01, 0.20, 0.10],
            average_phase_seconds: [1.9, 1.1],
        }
    }

    fn record(timestamp: i64) -> TrainingRecord {
        TrainingRecord::new(
            timestamp,
            3,
            3,
            10,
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
    fn writing_thirty_one_records_keeps_the_newest_thirty() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        let mut history = TrainingHistory::new();

        for timestamp in 0..31 {
            assert!(history.push(record(timestamp)));
            store.save_history(&history).unwrap();
        }

        let outcome = store.load_history();
        assert_eq!(outcome.status, LoadStatus::Loaded);
        assert_eq!(outcome.history.len(), HISTORY_CAPACITY);
        assert_eq!(
            outcome
                .history
                .records()
                .next()
                .unwrap()
                .finished_at_unix_seconds(),
            1
        );
        assert_eq!(
            outcome.history.latest().unwrap().finished_at_unix_seconds(),
            30
        );
        assert_eq!(outcome.dropped, 0);
    }

    #[test]
    fn a_restart_restores_all_thirty_records_and_the_same_trend() {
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
            restarted.history.summary(goblet_spec()).trends,
            expected.summary(goblet_spec()).trends
        );
        assert_eq!(
            restarted.history.summary(goblet_spec()).trends.trends[0].arrow(),
            "↑"
        );
    }

    #[test]
    fn corrupt_json_falls_back_to_an_empty_history() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        fs::write(store.history_path(), b"{ not json").unwrap();
        let outcome = store.load_history();
        assert_eq!(outcome.status, LoadStatus::Corrupt);
        assert!(outcome.history.is_empty());
    }

    #[test]
    fn unknown_versions_fall_back_to_an_empty_history() {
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
    }

    #[test]
    fn zero_set_and_incomplete_records_are_dropped_on_load() {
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
        assert_eq!(record.sets().len(), 1);
    }

    #[test]
    fn out_of_range_fields_are_clamped_instead_of_panicking() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        fs::write(
            store.history_path(),
            br#"{
              "version": 1,
              "records": [{
                "finished_at_unix_seconds": 7,
                "completed_sets": 9,
                "total_sets": 3,
                "target_reps": 200,
                "sets": [
                  {"reps": 9, "depth_sufficient": 8.0, "knee_inward_tendency": -3.0,
                   "fast_descent": 2.0, "average_descent_seconds": 9999.0,
                   "average_ascent_seconds": 0.5}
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
    fn saving_a_history_with_no_records_writes_a_versioned_empty_file() {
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
    fn history_and_session_files_live_side_by_side() {
        let directory = tempdir().unwrap();
        let store = store_in(&directory);
        assert_eq!(store.history_path(), directory.path().join("history.json"));
        assert_ne!(store.history_path(), store.path());
    }
}

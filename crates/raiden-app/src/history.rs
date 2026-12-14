//! Wall-clock metadata and the Bevy resource that mirrors the local training
//! history.
//!
//! Gameplay never reads the system clock; it is used only to stamp a finished
//! session and to render dates on the summary and home screens. The
//! unbounded record store and trend rules live in `raiden-history`.

use std::time::{SystemTime, UNIX_EPOCH};

use bevy::prelude::*;
use chrono::{DateTime, FixedOffset, Local, TimeZone};
use raiden_exercise::ExerciseId;
use raiden_history::{RecordMode, TrainingHistory, TrainingRecord};
use raiden_store::SessionStore;

use crate::session::SessionStoreResource;

/// In-memory copy of the local history, loaded once at startup and updated
/// after every finished session.
#[derive(Resource, Debug, Default)]
pub struct TrainingHistoryResource(pub TrainingHistory);

/// Whether the latest session was written to `history.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryWrite {
    Saved,
    Failed,
}

impl HistoryWrite {
    pub const fn message(self) -> &'static str {
        match self {
            Self::Saved => "已保存到本机",
            Self::Failed => "本次记录未能写入磁盘，仅当前运行可见",
        }
    }

    pub const fn is_failure(self) -> bool {
        matches!(self, Self::Failed)
    }
}

/// One exercise row of the training-day summary (#45).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaySummaryRow {
    /// Exercise of the slot.
    pub exercise_id: ExerciseId,
    /// Sets finished in this session.
    pub completed_sets: u8,
    /// Target sets of the slot.
    pub target_sets: u8,
    /// Assessed or companion mode.
    pub mode: RecordMode,
    /// The user explicitly skipped the exercise.
    pub skipped: bool,
}

impl DaySummaryRow {
    /// 「2/3 组」.
    pub fn sets_label(&self) -> String {
        format!("{}/{} 组", self.completed_sets, self.target_sets)
    }

    /// Whether this slot reached its target.
    pub fn target_reached(&self) -> bool {
        !self.skipped && self.completed_sets >= self.target_sets
    }
}

/// Plan progress shown on the training-day summary: 「今日计划已完成」 or the
/// remaining progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayPlanProgress {
    /// Plan display name.
    pub plan_name: String,
    /// Zero-based day index that was trained.
    pub day_index: usize,
    /// Training days in the current cycle.
    pub total_days: usize,
    /// Whether the pure plan layer counts the day as completed.
    pub day_completed: bool,
    /// Whether this attempt newly completed the day (补练不重复).
    pub newly_completed: bool,
    /// Whether a non-repeating plan is now finished.
    pub finished: bool,
    /// Next pointer after the attempt.
    pub next_day_index: usize,
    /// Completed days of the current cycle.
    pub completed_days: usize,
    /// Completed cycles of a repeating plan.
    pub completed_cycles: u32,
}

impl DayPlanProgress {
    /// Remaining training days of the current cycle.
    pub fn remaining_days(&self) -> usize {
        self.total_days.saturating_sub(self.completed_days)
    }
}

/// The finished session(s) currently shown on the summary screen. One training
/// day with several exercises produces one record and one [`DaySummaryRow`]
/// per exercise, all sharing `session_group`.
#[derive(Resource, Debug, Default)]
pub struct SummaryState {
    /// Records written for this training day, in exercise order.
    pub records: Vec<TrainingRecord>,
    /// Latest local write result (feel/note edits update it).
    pub write: Option<HistoryWrite>,
    /// Every exercise of the day, including skipped / never-attempted slots.
    pub rows: Vec<DaySummaryRow>,
    /// Plan progress of the day, when it ran under a plan.
    pub plan: Option<DayPlanProgress>,
}

impl SummaryState {
    /// First record of the day, used by the single-exercise metric cards and
    /// by the feel buttons.
    pub fn primary(&self) -> Option<&TrainingRecord> {
        self.records.first()
    }

    /// Whether the day had more than one exercise.
    pub fn is_multi_exercise(&self) -> bool {
        self.rows.len() > 1
    }

    /// Sum of finished sets across the day (skipped / unattempted slots count
    /// zero, their targets still count in [`Self::total_sets`]).
    pub fn completed_sets(&self) -> u32 {
        if self.rows.is_empty() {
            self.records
                .iter()
                .map(|record| u32::from(record.completed_sets()))
                .sum()
        } else {
            self.rows
                .iter()
                .map(|row| u32::from(row.completed_sets))
                .sum()
        }
    }

    /// Sum of target sets across the day.
    pub fn total_sets(&self) -> u32 {
        if self.rows.is_empty() {
            self.records
                .iter()
                .map(|record| u32::from(record.total_sets()))
                .sum()
        } else {
            self.rows.iter().map(|row| u32::from(row.target_sets)).sum()
        }
    }

    /// Sum of counted reps across the day.
    pub fn total_reps(&self) -> u32 {
        self.records.iter().map(TrainingRecord::total_reps).sum()
    }

    /// Clears everything for the next day.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Seconds since the Unix epoch, clamped at zero.
pub fn now_unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0)
}

/// Formats a timestamp in the machine's local timezone.
pub fn format_local_timestamp(unix_seconds: i64) -> String {
    Local
        .timestamp_opt(unix_seconds, 0)
        .single()
        .map(|time| format_datetime(&time.fixed_offset()))
        .unwrap_or_else(|| "时间未知".to_string())
}

fn format_datetime(time: &DateTime<FixedOffset>) -> String {
    time.format("%Y-%m-%d %H:%M").to_string()
}

/// One line for the home-screen history list.
/// Appends a record and writes the whole history atomically.
pub fn save_record(
    history: &mut TrainingHistory,
    store: &SessionStoreResource,
    record: TrainingRecord,
) -> HistoryWrite {
    let pushed = history.push(record);
    debug_assert!(pushed, "the caller must only pass records with >= 1 set");
    persist_history(history, store)
}

/// Replaces the stored copy of the just-finished record after its one-tap feel
/// or note was edited, then writes the whole history atomically so the change
/// survives a restart.
pub fn update_record(
    history: &mut TrainingHistory,
    store: &SessionStoreResource,
    record: &TrainingRecord,
) -> HistoryWrite {
    let replaced = history.replace(record.clone());
    debug_assert!(
        replaced,
        "the summary page only edits the record it just wrote"
    );
    persist_history(history, store)
}

/// Writes the whole history atomically after an edit, delete or other local
/// mutation made on the history page.
pub fn persist_history(history: &TrainingHistory, store: &SessionStoreResource) -> HistoryWrite {
    match store.0.save_history(history) {
        Ok(()) => HistoryWrite::Saved,
        Err(error) => {
            warn!("无法保存本地训练记录：{error}");
            HistoryWrite::Failed
        }
    }
}

/// Loads the history at startup, logging why it is empty when it could not be
/// restored. Never fails the app.
pub fn load_history(store: &SessionStore) -> TrainingHistory {
    let path = store.history_path().display().to_string();
    let outcome = store.load_history();
    match outcome.status {
        raiden_store::LoadStatus::Loaded => {
            info!("已恢复本地训练记录：{path}（{} 条）", outcome.history.len());
            if outcome.dropped > 0 {
                warn!("忽略了 {} 条无效的本地训练记录", outcome.dropped);
            }
        }
        raiden_store::LoadStatus::Missing => info!("未找到本地训练记录，从空白历史开始"),
        raiden_store::LoadStatus::Unreadable => {
            warn!("本地训练记录无法读取，已从空白历史开始：{path}")
        }
        raiden_store::LoadStatus::Corrupt => {
            warn!("本地训练记录损坏，已从空白历史开始：{path}")
        }
        raiden_store::LoadStatus::UnsupportedVersion => {
            warn!("本地训练记录版本过新，已从空白历史开始：{path}")
        }
    }
    outcome.history
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_exercise::ExerciseId;
    use raiden_history::{RecordMode, SetMetrics};
    use tempfile::tempdir;

    fn record(timestamp: i64, completed_sets: u8) -> TrainingRecord {
        let metrics = SetMetrics {
            target_reps: 10,
            reps: 10,
            values: [0.8, 0.1, 0.0],
            average_phase_seconds: [1.9, 1.1],
        };
        TrainingRecord::new(
            1,
            timestamp,
            timestamp,
            ExerciseId::GobletSquat,
            None,
            RecordMode::Assessed,
            3,
            std::iter::repeat_n(metrics, usize::from(completed_sets)).collect(),
        )
        .unwrap()
    }

    #[test]
    fn timestamps_use_a_stable_chinese_friendly_shape() {
        let timestamp = chrono::DateTime::parse_from_rfc3339("2026-12-07T14:35:00+08:00").unwrap();
        assert_eq!(format_datetime(&timestamp), "2026-12-07 14:35");
        let local = format_local_timestamp(1_800_000_000);
        assert_eq!(local.len(), 16);
        assert!(local.contains('-') && local.contains(':'));
    }

    #[test]
    fn a_record_is_written_and_survives_a_restart() {
        let directory = tempdir().unwrap();
        let store = SessionStoreResource(SessionStore::new(directory.path().join("session.json")));
        let mut history = TrainingHistory::new();

        assert_eq!(
            save_record(&mut history, &store, record(10, 2)),
            HistoryWrite::Saved
        );
        let restarted = load_history(&store.0);

        assert_eq!(restarted.len(), 1);
        assert_eq!(restarted.latest().unwrap().sets_label(), "2/3 组");
    }

    #[test]
    fn a_demo_only_record_round_trips_with_no_metrics() {
        let directory = tempdir().unwrap();
        let store = SessionStoreResource(SessionStore::new(directory.path().join("session.json")));
        let mut history = TrainingHistory::new();
        let demo = TrainingRecord::new(
            1,
            100,
            220,
            ExerciseId::GobletSquat,
            None,
            RecordMode::DemoOnly,
            2,
            vec![
                SetMetrics {
                    target_reps: 10,
                    reps: 8,
                    values: [0.0; 3],
                    average_phase_seconds: [0.0; 2],
                },
                SetMetrics {
                    target_reps: 10,
                    reps: 10,
                    values: [0.0; 3],
                    average_phase_seconds: [0.0; 2],
                },
            ],
        )
        .unwrap();
        assert_eq!(save_record(&mut history, &store, demo), HistoryWrite::Saved);

        let restarted = load_history(&store.0);
        let stored = restarted.latest().unwrap();
        assert_eq!(stored.mode(), RecordMode::DemoOnly);
        assert_eq!(stored.completed_sets(), 2);
        assert_eq!(stored.total_reps(), 18);
        assert_eq!(stored.duration_seconds(), 120);
        assert!(
            stored
                .sets()
                .iter()
                .all(|set| set.values == [0.0; 3] && set.average_phase_seconds == [0.0; 2])
        );
        let summary = restarted.summary(ExerciseId::GobletSquat.spec());
        assert_eq!(summary.sessions, 1, "a companion practice still counts");
        assert_eq!(summary.trend_sessions, 0, "it never feeds the trend");
        assert_eq!(
            restarted
                .exercise_trend(ExerciseId::GobletSquat.spec())
                .demo_only_sessions,
            1
        );
    }

    #[test]
    fn a_feel_and_note_edit_survives_a_restart() {
        let directory = tempdir().unwrap();
        let store = SessionStoreResource(SessionStore::new(directory.path().join("session.json")));
        let mut history = TrainingHistory::new();
        let mut original = record(10, 2);
        save_record(&mut history, &store, original.clone());

        original.set_feel(Some(raiden_history::Feel::Hard));
        original.set_note(Some("今天 6 kg".to_string()));
        assert_eq!(
            update_record(&mut history, &store, &original),
            HistoryWrite::Saved
        );

        let restarted = load_history(&store.0);
        let stored = restarted.latest().unwrap();
        assert_eq!(stored.feel(), Some(raiden_history::Feel::Hard));
        assert_eq!(stored.note(), Some("今天 6 kg"));
        assert_eq!(restarted.len(), 1, "editing must not append a record");
    }

    #[test]
    fn a_first_set_abort_never_creates_a_record() {
        assert!(
            TrainingRecord::new(
                1,
                10,
                10,
                ExerciseId::GobletSquat,
                None,
                RecordMode::Assessed,
                3,
                Vec::new(),
            )
            .is_none()
        );
    }

    #[test]
    fn deleting_one_record_survives_a_restart_and_keeps_the_rest() {
        let directory = tempdir().unwrap();
        let store = SessionStoreResource(SessionStore::new(directory.path().join("session.json")));
        let mut history = TrainingHistory::new();
        save_record(&mut history, &store, record(10, 2));
        save_record(&mut history, &store, record(20, 3));

        let key = history.latest().unwrap().key();
        assert!(history.remove(key));
        assert_eq!(persist_history(&history, &store), HistoryWrite::Saved);

        let restarted = load_history(&store.0);
        assert_eq!(restarted.len(), 1);
        assert_eq!(restarted.latest().unwrap().finished_at_unix_seconds(), 10);
        assert_eq!(
            restarted
                .summary(raiden_exercise::ExerciseId::GobletSquat.spec())
                .completed_sets,
            2,
            "statistics recompute from the remaining records"
        );
    }

    #[test]
    fn deleting_the_current_filter_only_removes_matching_records() {
        let directory = tempdir().unwrap();
        let store = SessionStoreResource(SessionStore::new(directory.path().join("session.json")));
        let mut history = TrainingHistory::new();
        save_record(&mut history, &store, record(10, 2));
        let mut curl = TrainingRecord::new(
            2,
            20,
            20,
            ExerciseId::BicepsCurl,
            None,
            RecordMode::Assessed,
            1,
            vec![SetMetrics {
                target_reps: 10,
                reps: 10,
                values: [0.8, 0.1, 0.0],
                average_phase_seconds: [1.9, 1.1],
            }],
        )
        .unwrap();
        curl.set_note(Some("保留这条".to_string()));
        save_record(&mut history, &store, curl);
        save_record(&mut history, &store, record(30, 3));

        let removed =
            history.remove_where(|record| record.exercise_id() == ExerciseId::GobletSquat);
        assert_eq!(removed, 2);
        assert_eq!(persist_history(&history, &store), HistoryWrite::Saved);

        let restarted = load_history(&store.0);
        assert_eq!(restarted.len(), 1);
        let kept = restarted.latest().unwrap();
        assert_eq!(kept.exercise_id(), ExerciseId::BicepsCurl);
        assert_eq!(kept.note(), Some("保留这条"));
    }
}

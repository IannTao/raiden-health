//! Wall-clock metadata and the Bevy resource that mirrors the rolling training
//! history.
//!
//! Gameplay never reads the system clock; it is used only to stamp a finished
//! session and to render dates on the summary and home screens. The 30-record
//! ring and trend rules live in `raiden-history`.

use std::time::{SystemTime, UNIX_EPOCH};

use bevy::prelude::*;
use chrono::{DateTime, FixedOffset, Local, TimeZone};
use raiden_history::{TrainingHistory, TrainingRecord};
use raiden_store::SessionStore;

use crate::session::SessionStoreResource;

/// In-memory copy of the rolling history, loaded once at startup and updated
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
            Self::Saved => "已保存到本机 · 最近 30 次滚动保留",
            Self::Failed => "本次记录未能写入磁盘，仅当前运行可见",
        }
    }

    pub const fn is_failure(self) -> bool {
        matches!(self, Self::Failed)
    }
}

/// The finished session currently shown on the summary screen.
#[derive(Resource, Debug, Default)]
pub struct SummaryState {
    pub record: Option<TrainingRecord>,
    pub write: Option<HistoryWrite>,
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
pub fn format_record_line(record: &TrainingRecord) -> String {
    let aggregate = record.aggregate();
    format!(
        "{} · {} · 共 {} 次 · 深度充分 {:.0}% · 内扣倾向 {:.0}% · 下放 {:.1} 秒",
        format_local_timestamp(record.finished_at_unix_seconds()),
        record.sets_label(),
        record.total_reps(),
        aggregate.depth_sufficient * 100.0,
        aggregate.knee_inward_tendency * 100.0,
        aggregate.average_descent_seconds
    )
}

/// Appends a record and writes the whole window atomically.
pub fn save_record(
    history: &mut TrainingHistory,
    store: &SessionStoreResource,
    record: TrainingRecord,
) -> HistoryWrite {
    let pushed = history.push(record);
    debug_assert!(pushed, "the caller must only pass records with >= 1 set");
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
    use raiden_history::SetMetrics;
    use tempfile::tempdir;

    fn record(timestamp: i64, completed_sets: u8) -> TrainingRecord {
        let metrics = SetMetrics {
            reps: 10,
            depth_sufficient: 0.8,
            knee_inward_tendency: 0.1,
            fast_descent: 0.0,
            average_descent_seconds: 1.9,
            average_ascent_seconds: 1.1,
        };
        TrainingRecord::new(
            timestamp,
            completed_sets,
            3,
            10,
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
    fn the_record_line_contains_the_set_label_and_three_metrics() {
        let line = format_record_line(&record(1_800_000_000, 2));
        assert!(line.contains("2/3 组"));
        assert!(line.contains("深度充分 80%"));
        assert!(line.contains("内扣倾向 10%"));
        assert!(line.contains("下放 1.9 秒"));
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
    fn a_first_set_abort_never_creates_a_record() {
        assert!(TrainingRecord::new(10, 0, 3, 10, Vec::new()).is_none());
    }
}

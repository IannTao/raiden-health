//! CSV/JSON export of the currently filtered history (issue #33).
//!
//! The rows come from the same [`filtered_records`](crate::history_view::filtered_records)
//! result the page renders, so "what I see" and "what I export" can never drift
//! apart. Formatting is pure and tested in a temporary directory; the native
//! save dialog (rfd) runs on its own thread like the avatar picker.
//!
//! `demo_only` records carry no posture metrics. The export marks their mode
//! and leaves every metric field empty (`null` in JSON) instead of writing the
//! stored zero placeholders as if they were measured values.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use bevy::prelude::*;
use chrono::{FixedOffset, NaiveDate};
use raiden_exercise::ExerciseId;
use raiden_history::{RecordMode, TrainingRecord};

use crate::history_view::{HistoryFilter, TimeRange, feel_label, format_timestamp, mode_label};

/// Copy explaining what an export contains.
pub const EXPORT_HINT: &str =
    "导出只包含当前筛选结果；无识别伴练记录会标注模式，姿态指标留空，不会编造数值。";
/// Prefix of the success notice; the chosen path is appended.
pub const EXPORT_SAVED_PREFIX: &str = "已导出到";
/// Notice when the user closes the save dialog without choosing a file.
pub const EXPORT_CANCELLED: &str = "已取消导出，筛选结果仍保留在应用中。";

/// CSV header, in the same order every row is written.
pub const CSV_HEADER: [&str; 19] = [
    "记录时间",
    "动作",
    "动作ID",
    "模式",
    "计划",
    "训练日",
    "完成组数",
    "目标组数",
    "有效次数",
    "完成次数",
    "训练时长(秒)",
    "体感",
    "备注",
    "指标一名称",
    "指标一数值(%)",
    "指标二名称",
    "指标二数值(%)",
    "指标三名称",
    "指标三数值(%)",
];

/// Format offered by the export buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// Comma-separated rows, one per stored practice.
    Csv,
    /// Pretty-printed JSON array with per-set details.
    Json,
}

impl ExportFormat {
    /// Every format in display order.
    pub const ALL: [Self; 2] = [Self::Csv, Self::Json];

    /// Chinese button label.
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Csv => "导出 CSV",
            Self::Json => "导出 JSON",
        }
    }

    /// File extension without the dot.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Json => "json",
        }
    }

    /// Native dialog filter name.
    pub const fn filter_name(self) -> &'static str {
        match self {
            Self::Csv => "CSV 表格",
            Self::Json => "JSON 数据",
        }
    }
}

/// Slug used in the default file name for the active time scope.
fn range_slug(filter: &HistoryFilter) -> String {
    if let Some(day) = filter.day {
        return day.format("%Y-%m-%d").to_string();
    }
    match filter.range {
        TimeRange::Last7 => "last7".to_string(),
        TimeRange::Last30 => "last30".to_string(),
        TimeRange::Last90 => "last90".to_string(),
        TimeRange::All => "all".to_string(),
    }
}

/// Default file name: today's date plus the active filter scope.
pub fn default_file_name(format: ExportFormat, today: NaiveDate, filter: &HistoryFilter) -> String {
    let exercise = filter.exercise.map_or_else(
        || "all".to_string(),
        |exercise| exercise.as_str().to_string(),
    );
    format!(
        "raiden-history-{}-{}-{}.{}",
        today.format("%Y-%m-%d"),
        range_slug(filter),
        exercise,
        format.extension()
    )
}

/// Renders the filtered records as CSV (UTF-8 with a BOM for spreadsheet
/// apps). Metric values are percentages with one decimal; `demo_only` rows
/// leave the three metric values empty.
#[allow(
    dead_code,
    reason = "built-in-only CSV export retained as the pure public API covered by tests"
)]
pub fn export_csv(records: &[&TrainingRecord], offset: FixedOffset) -> String {
    export_csv_inner(records, offset, None)
}

/// CSV export with resolved display names for local custom exercises.
#[allow(
    dead_code,
    reason = "named CSV entry point kept for direct callers and future export UI"
)]
pub fn export_csv_with_names(
    records: &[&TrainingRecord],
    offset: FixedOffset,
    names: &std::collections::BTreeMap<ExerciseId, String>,
) -> String {
    export_csv_inner(records, offset, Some(names))
}

fn export_csv_inner(
    records: &[&TrainingRecord],
    offset: FixedOffset,
    names: Option<&std::collections::BTreeMap<ExerciseId, String>>,
) -> String {
    let mut output = String::new();
    output.push('\u{feff}');
    output.push_str(&join_csv_row(CSV_HEADER.iter().copied()));
    output.push('\n');
    for record in records {
        let aggregate = record.aggregate();
        let spec = record.exercise_id().spec();
        let assessed = record.mode() == RecordMode::Assessed;
        let mut row: Vec<String> = vec![
            format_timestamp(record.finished_at_unix_seconds(), offset),
            exercise_name(record, names),
            record.exercise_id().as_str().to_string(),
            mode_label(record.mode()).to_string(),
            record
                .plan()
                .map_or_else(String::new, |plan| plan.plan_name.clone()),
            record.plan().map_or_else(String::new, |plan| {
                format!("第 {} 天", plan.day_index.saturating_add(1))
            }),
            record.completed_sets().to_string(),
            record.total_sets().to_string(),
            if assessed {
                record.total_reps().to_string()
            } else {
                String::new()
            },
            if assessed {
                String::new()
            } else {
                record.total_reps().to_string()
            },
            record.duration_seconds().to_string(),
            record
                .feel()
                .map_or("", |feel| feel_label(Some(feel)))
                .to_string(),
            record.note().unwrap_or("").to_string(),
        ];
        for (index, metric) in spec.metrics.iter().enumerate() {
            row.push(metric.name.to_string());
            row.push(if assessed {
                format!("{:.1}", aggregate.values[index] * 100.0)
            } else {
                String::new()
            });
        }
        output.push_str(&join_csv_row(row.iter().map(String::as_str)));
        output.push('\n');
    }
    output
}

fn join_csv_row<'a>(cells: impl Iterator<Item = &'a str>) -> String {
    cells.map(escape_csv_cell).collect::<Vec<_>>().join(",")
}

fn escape_csv_cell(cell: &str) -> String {
    if cell.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell.to_string()
    }
}

/// Renders the filtered records as JSON. Each record carries its per-set
/// metrics; `demo_only` records use `null` for every metric instead of the
/// stored zero placeholders.
#[allow(
    dead_code,
    reason = "built-in-only JSON export retained as the pure public API covered by tests"
)]
pub fn export_json(
    records: &[&TrainingRecord],
    offset: FixedOffset,
    generated_at_unix_seconds: i64,
) -> String {
    export_json_inner(records, offset, generated_at_unix_seconds, None)
}

fn export_json_inner(
    records: &[&TrainingRecord],
    offset: FixedOffset,
    generated_at_unix_seconds: i64,
    names: Option<&std::collections::BTreeMap<ExerciseId, String>>,
) -> String {
    let rows: Vec<serde_json::Value> = records
        .iter()
        .map(|record| record_json(record, offset, names))
        .collect();
    let document = serde_json::json!({
        "app": "raiden-health",
        "export_schema": 1,
        "exported_at": format_timestamp(generated_at_unix_seconds, offset),
        "record_count": rows.len(),
        "records": rows,
    });
    let mut text = serde_json::to_string_pretty(&document).unwrap_or_else(|_| "{}".to_string());
    text.push('\n');
    text
}

fn exercise_name(
    record: &TrainingRecord,
    names: Option<&std::collections::BTreeMap<ExerciseId, String>>,
) -> String {
    names
        .and_then(|names| names.get(&record.exercise_id()))
        .cloned()
        .unwrap_or_else(|| record.exercise_id().spec().name_zh.to_string())
}

fn record_json(
    record: &TrainingRecord,
    offset: FixedOffset,
    names: Option<&std::collections::BTreeMap<ExerciseId, String>>,
) -> serde_json::Value {
    let spec = record.exercise_id().spec();
    let assessed = record.mode() == RecordMode::Assessed;
    let sets: Vec<serde_json::Value> = record
        .sets()
        .iter()
        .enumerate()
        .map(|(index, set)| {
            let metrics = if assessed {
                serde_json::Value::Object(
                    spec.metrics
                        .iter()
                        .enumerate()
                        .map(|(metric_index, metric)| {
                            (
                                metric.name.to_string(),
                                serde_json::json!(
                                    (set.values[metric_index] * 1000.0).round() / 10.0
                                ),
                            )
                        })
                        .collect(),
                )
            } else {
                serde_json::Value::Null
            };
            serde_json::json!({
                "set": index + 1,
                "target_reps": set.target_reps,
                "reps": set.reps,
                "metrics": metrics,
                "metric_unit": if assessed { Some("%") } else { None },
                "average_phase_seconds": if assessed {
                    Some(set.average_phase_seconds)
                } else {
                    None
                },
            })
        })
        .collect();

    serde_json::json!({
        "date_time": format_timestamp(record.finished_at_unix_seconds(), offset),
        "started_at_unix_seconds": record.started_at_unix_seconds(),
        "finished_at_unix_seconds": record.finished_at_unix_seconds(),
        "exercise": exercise_name(record, names),
        "exercise_id": record.exercise_id().as_str(),
        "mode": record.mode().as_str(),
        "mode_label": mode_label(record.mode()),
        "plan": record.plan().map(|plan| serde_json::json!({
            "name": plan.plan_name,
            "day": plan.day_index.saturating_add(1),
        })),
        "completed_sets": record.completed_sets(),
        "total_sets": record.total_sets(),
        "effective_reps": if assessed { Some(record.total_reps()) } else { None },
        "completed_reps": if assessed { None } else { Some(record.total_reps()) },
        "duration_seconds": record.duration_seconds(),
        "feel": record.feel().map(|feel| feel.as_str()),
        "feel_label": record.feel().map(|feel| feel_label(Some(feel))),
        "note": record.note(),
        "sets": sets,
    })
}

/// Renders one format; `generated_at_unix_seconds` only stamps JSON.
#[allow(
    dead_code,
    reason = "built-in-only export entry point retained for compatibility tests"
)]
pub fn export_contents(
    format: ExportFormat,
    records: &[&TrainingRecord],
    offset: FixedOffset,
    generated_at_unix_seconds: i64,
) -> String {
    export_contents_inner(format, records, offset, generated_at_unix_seconds, None)
}

/// Renders one export format with resolved display names for custom actions.
pub fn export_contents_with_names(
    format: ExportFormat,
    records: &[&TrainingRecord],
    offset: FixedOffset,
    generated_at_unix_seconds: i64,
    names: &std::collections::BTreeMap<ExerciseId, String>,
) -> String {
    export_contents_inner(
        format,
        records,
        offset,
        generated_at_unix_seconds,
        Some(names),
    )
}

fn export_contents_inner(
    format: ExportFormat,
    records: &[&TrainingRecord],
    offset: FixedOffset,
    generated_at_unix_seconds: i64,
    names: Option<&std::collections::BTreeMap<ExerciseId, String>>,
) -> String {
    match format {
        ExportFormat::Csv => export_csv_inner(records, offset, names),
        ExportFormat::Json => export_json_inner(records, offset, generated_at_unix_seconds, names),
    }
}

/// Writes `contents` to the chosen path. The error is a complete Chinese
/// sentence so the page can show it without a second lookup table.
pub fn write_export(path: &Path, contents: &str) -> Result<(), String> {
    fs::write(path, contents).map_err(|error| format!("无法写入「{}」：{error}", path.display()))
}

/// Result delivered from the save-dialog thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportDialogResult {
    /// The file was written to this path.
    Saved(PathBuf),
    /// The dialog closed without a path.
    Cancelled,
    /// The chosen path could not be written.
    Failed(String),
}

/// Poll result for the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportPoll {
    /// The dialog is still open.
    Idle,
    /// One finished dialog result.
    Finished(ExportDialogResult),
}

/// Threaded native save dialog, mirroring `avatar::picker::AvatarPicker`.
#[derive(Resource, Default)]
pub struct HistoryExportDialog {
    // `mpsc::Receiver` is `Send` but not `Sync`; Bevy resources must be both.
    receiver: Mutex<Option<Receiver<ExportDialogResult>>>,
}

impl HistoryExportDialog {
    /// Opens the save dialog with the given default name and file contents.
    pub fn open(&mut self, format: ExportFormat, default_name: String, contents: String) {
        let Ok(mut slot) = self.receiver.lock() else {
            return;
        };
        if slot.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let selected = rfd::FileDialog::new()
                .set_title("导出当前筛选的训练记录")
                .set_file_name(&default_name)
                .add_filter(format.filter_name(), &[format.extension()])
                .save_file();
            let result = match selected {
                Some(path) => match write_export(&path, &contents) {
                    Ok(()) => ExportDialogResult::Saved(path),
                    Err(message) => ExportDialogResult::Failed(message),
                },
                None => ExportDialogResult::Cancelled,
            };
            let _ = sender.send(result);
        });
        *slot = Some(receiver);
    }

    /// Returns one finished result, or [`ExportPoll::Idle`] while waiting.
    pub fn poll(&mut self) -> ExportPoll {
        let Ok(mut slot) = self.receiver.lock() else {
            return ExportPoll::Idle;
        };
        let Some(receiver) = slot.as_ref() else {
            return ExportPoll::Idle;
        };
        match receiver.try_recv() {
            Ok(result) => {
                *slot = None;
                ExportPoll::Finished(result)
            }
            Err(TryRecvError::Empty) => ExportPoll::Idle,
            Err(TryRecvError::Disconnected) => {
                *slot = None;
                ExportPoll::Finished(ExportDialogResult::Failed(
                    "导出对话框意外关闭，没有写入文件。".to_string(),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use raiden_exercise::ExerciseId;
    use raiden_history::{Feel, PlanSnapshot, SetMetrics, TrainingHistory};
    use std::collections::BTreeSet;
    use tempfile::tempdir;

    use crate::history_view::filtered_records;

    fn offset() -> FixedOffset {
        FixedOffset::east_opt(8 * 3600).expect("+08:00")
    }

    fn date(value: &str) -> NaiveDate {
        NaiveDate::parse_from_str(value, "%Y-%m-%d").expect("date")
    }

    fn unix(day: &str, hour: u32, minute: u32) -> i64 {
        let naive = date(day).and_hms_opt(hour, minute, 0).expect("valid time");
        offset()
            .from_local_datetime(&naive)
            .single()
            .expect("local time")
            .timestamp()
    }

    fn metrics(values: [f32; 3], reps: u8) -> SetMetrics {
        SetMetrics {
            target_reps: 10,
            reps,
            values,
            average_phase_seconds: [2.0, 1.2],
        }
    }

    fn assessed_record(
        group: u64,
        timestamp: i64,
        exercise: ExerciseId,
        plan: Option<PlanSnapshot>,
    ) -> TrainingRecord {
        TrainingRecord::new(
            group,
            timestamp,
            timestamp + 600,
            exercise,
            plan,
            RecordMode::Assessed,
            3,
            vec![
                metrics([0.6, 0.2, 0.1], 10),
                metrics([0.7, 0.1, 0.1], 10),
                metrics([0.8, 0.0, 0.0], 8),
            ],
        )
        .expect("record")
        .with_feel(Some(Feel::Good))
        .with_note(Some("今天用 4 kg".to_string()))
    }

    fn demo_record(group: u64, timestamp: i64) -> TrainingRecord {
        // Deliberately non-zero values: a demo-only export must still leave
        // every metric empty, proving the mode excludes them.
        TrainingRecord::new(
            group,
            timestamp,
            timestamp + 300,
            ExerciseId::GobletSquat,
            None,
            RecordMode::DemoOnly,
            2,
            vec![metrics([0.9, 0.8, 0.7], 12), metrics([0.9, 0.8, 0.7], 10)],
        )
        .expect("record")
    }

    fn history(records: impl IntoIterator<Item = TrainingRecord>) -> TrainingHistory {
        TrainingHistory::from_records(records)
    }

    #[test]
    fn the_default_file_name_carries_the_date_range_and_exercise() {
        let today = date("2026-12-10");
        let filter = HistoryFilter {
            range: TimeRange::Last30,
            exercise: Some(ExerciseId::GobletSquat),
            day: None,
        };
        assert_eq!(
            default_file_name(ExportFormat::Csv, today, &filter),
            "raiden-history-2026-12-10-last30-goblet_squat.csv"
        );
        assert_eq!(
            default_file_name(ExportFormat::Json, today, &filter),
            "raiden-history-2026-12-10-last30-goblet_squat.json"
        );
        let day_filter = HistoryFilter {
            range: TimeRange::Last90,
            exercise: None,
            day: Some(date("2026-12-09")),
        };
        assert_eq!(
            default_file_name(ExportFormat::Csv, today, &day_filter),
            "raiden-history-2026-12-10-2026-12-09-all.csv"
        );
    }

    #[test]
    fn csv_contains_exactly_the_filtered_records() {
        let in_range = assessed_record(
            1,
            unix("2026-12-10", 9, 0),
            ExerciseId::GobletSquat,
            Some(PlanSnapshot::new("p1", "入门稳态", 1)),
        );
        let out_of_range =
            assessed_record(2, unix("2026-10-01", 9, 0), ExerciseId::GobletSquat, None);
        let history = history([in_range, out_of_range]);
        let filter = HistoryFilter {
            range: TimeRange::Last30,
            exercise: Some(ExerciseId::GobletSquat),
            day: None,
        };
        let filtered = filtered_records(&history, &filter, date("2026-12-10"), offset());
        assert_eq!(filtered.len(), 1, "the October record is out of range");

        let csv = export_csv(&filtered, offset());
        let body = csv.strip_prefix('\u{feff}').expect("BOM");
        let lines: Vec<&str> = body.lines().collect();
        assert_eq!(lines.len(), 2, "header plus exactly one filtered row");
        assert_eq!(lines[0].split(',').count(), CSV_HEADER.len());
        assert!(lines[1].starts_with("2026-12-10 09:10,哑铃高脚杯深蹲,goblet_squat,姿态评估,入门稳态,第 2 天,3,3,28,,600,刚刚好,今天用 4 kg,"), "{}", lines[1]);
        assert!(
            lines[1].ends_with(",下蹲深度,70.0,膝盖方向,10.0,下 / 上节奏,6.7"),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn json_contains_exactly_the_filtered_records_with_per_set_metrics() {
        let in_range = assessed_record(1, unix("2026-12-10", 9, 0), ExerciseId::BicepsCurl, None);
        let out_of_range =
            assessed_record(2, unix("2026-10-01", 9, 0), ExerciseId::BicepsCurl, None);
        let history = history([in_range, out_of_range]);
        let filter = HistoryFilter {
            range: TimeRange::Last7,
            exercise: Some(ExerciseId::BicepsCurl),
            day: None,
        };
        let filtered = filtered_records(&history, &filter, date("2026-12-10"), offset());
        let json = export_json(&filtered, offset(), unix("2026-12-10", 21, 30));
        let value: serde_json::Value = serde_json::from_str(&json).expect("valid json");

        assert_eq!(value["record_count"], 1);
        assert_eq!(value["exported_at"], "2026-12-10 21:30");
        assert_eq!(value["records"].as_array().unwrap().len(), 1);
        let record = &value["records"][0];
        assert_eq!(record["exercise_id"], "biceps_curl");
        assert_eq!(record["mode"], "assessed");
        assert_eq!(record["effective_reps"], 28);
        assert_eq!(record["completed_reps"], serde_json::Value::Null);
        assert_eq!(record["sets"].as_array().unwrap().len(), 3);
        assert_eq!(record["sets"][0]["metrics"]["幅度完整度"], 60.0);
        assert_eq!(record["sets"][0]["metric_unit"], "%");
    }

    #[test]
    fn demo_only_exports_leave_pose_metrics_empty_in_both_formats() {
        let demo = demo_record(1, unix("2026-12-10", 9, 0));
        let history = history([demo]);
        let filter = HistoryFilter::default();
        let filtered = filtered_records(&history, &filter, date("2026-12-10"), offset());
        assert_eq!(filtered.len(), 1);

        let csv = export_csv(&filtered, offset());
        let row = csv
            .strip_prefix('\u{feff}')
            .unwrap()
            .lines()
            .nth(1)
            .expect("one data row");
        assert!(row.contains("无识别伴练"), "{row}");
        assert!(
            row.ends_with(",下蹲深度,,膝盖方向,,下 / 上节奏,"),
            "demo-only metrics must stay empty: {row}"
        );
        let cells: Vec<&str> = row.split(',').collect();
        assert_eq!(cells[8], "", "no effective reps");
        assert_eq!(cells[9], "22", "completion reps are still real");

        let json = export_json(&filtered, offset(), unix("2026-12-10", 9, 30));
        let value: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        let record = &value["records"][0];
        assert_eq!(record["mode"], "demo_only");
        assert_eq!(record["mode_label"], "无识别伴练");
        assert_eq!(record["effective_reps"], serde_json::Value::Null);
        assert_eq!(record["completed_reps"], 22);
        for set in record["sets"].as_array().unwrap() {
            assert_eq!(set["metrics"], serde_json::Value::Null);
            assert_eq!(set["metric_unit"], serde_json::Value::Null);
            assert_eq!(set["average_phase_seconds"], serde_json::Value::Null);
        }
    }

    #[test]
    fn csv_quotes_notes_with_commas_and_quotes() {
        let record = assessed_record(1, unix("2026-12-10", 9, 0), ExerciseId::GobletSquat, None)
            .with_note(Some("重量 4 kg, 感觉\"很稳\"".to_string()));
        let history = history([record]);
        let filtered = filtered_records(
            &history,
            &HistoryFilter::default(),
            date("2026-12-10"),
            offset(),
        );
        let csv = export_csv(&filtered, offset());
        assert!(
            csv.contains(",\"重量 4 kg, 感觉\"\"很稳\"\"\""),
            "notes must round-trip through standard CSV quoting"
        );
    }

    #[test]
    fn an_export_written_to_a_temporary_directory_reads_back_unchanged() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("export.csv");
        let record = assessed_record(1, unix("2026-12-10", 9, 0), ExerciseId::GobletSquat, None);
        let history = history([record]);
        let filtered = filtered_records(
            &history,
            &HistoryFilter::default(),
            date("2026-12-10"),
            offset(),
        );
        let csv = export_csv(&filtered, offset());

        write_export(&path, &csv).expect("write succeeds");
        assert_eq!(fs::read_to_string(&path).unwrap(), csv);
    }

    #[test]
    fn a_write_failure_returns_a_clear_chinese_message() {
        let directory = tempdir().unwrap();
        let missing = directory.path().join("missing").join("export.json");
        let message = write_export(&missing, "{}").expect_err("directory does not exist");
        assert!(message.starts_with("无法写入"), "{message}");
        assert!(message.contains("export.json"), "{message}");
    }

    #[test]
    fn export_copy_avoids_absolute_and_medical_wording() {
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方"];
        let texts = [
            EXPORT_HINT.to_string(),
            EXPORT_SAVED_PREFIX.to_string(),
            EXPORT_CANCELLED.to_string(),
            ExportFormat::Csv.label_zh().to_string(),
            ExportFormat::Json.label_zh().to_string(),
        ];
        let unique: BTreeSet<&str> = texts.iter().map(String::as_str).collect();
        assert_eq!(unique.len(), texts.len());
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains {word}");
            }
        }
    }
}

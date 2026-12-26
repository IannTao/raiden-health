//! Pure home-page summaries: this week's rhythm and the latest-exercise
//! trend.
//!
//! Both functions take the current local date (or a fixed offset) as an
//! argument so tests never read the system clock and can step across a week
//! boundary deterministically. Everything else is derived from the local
//! history, which is already grouped by `session_group`.

use std::collections::BTreeSet;
use std::path::Path;

use chrono::{Datelike, Duration as ChronoDuration, FixedOffset, NaiveDate, TimeZone, Timelike};
use raiden_exercise::ExerciseId;
use raiden_history::{HistorySummary, RecordMode, TrainingHistory};

/// Monday-to-Sunday view of the current week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WeeklyRhythm {
    /// Completion dot per weekday, Monday first.
    pub days: [bool; 7],
    /// Distinct `session_group`s with at least one record this week. A
    /// multi-exercise training day counts once.
    pub sessions: usize,
    /// Records that contributed this week.
    pub records: usize,
    /// Completed sets across those records.
    pub completed_sets: u32,
    /// Effective reps across those records.
    pub total_reps: u32,
}

/// Aggregates records whose local finished date falls in the Monday–Sunday
/// week containing `today`.
pub fn weekly_rhythm(
    history: &TrainingHistory,
    today: NaiveDate,
    offset: FixedOffset,
) -> WeeklyRhythm {
    let week_start = monday_of(today);
    let week_end = week_start + ChronoDuration::days(7);
    let mut rhythm = WeeklyRhythm::default();
    let mut groups = BTreeSet::new();

    for record in history.records() {
        let Some(date) = local_date(record.finished_at_unix_seconds(), offset) else {
            continue;
        };
        if date < week_start || date >= week_end {
            continue;
        }
        let index = usize::try_from((date - week_start).num_days()).unwrap_or(6);
        if let Some(dot) = rhythm.days.get_mut(index) {
            *dot = true;
        }
        groups.insert(record.session_group());
        rhythm.records += 1;
        rhythm.completed_sets += u32::from(record.completed_sets());
        if record.mode() == RecordMode::Assessed {
            // The home card calls this 「累计有效次数」. `demo_only` stores
            // completed reps, not effective reps, so it never adds here; the
            // session, duration and set volume still count as training.
            rhythm.total_reps += record.total_reps();
        }
    }
    rhythm.sessions = groups.len();
    rhythm
}

/// Current local date, offset and hour, read only by the app layer.
pub fn local_now() -> (NaiveDate, FixedOffset, u32) {
    let now = chrono::Local::now();
    (now.date_naive(), *now.offset(), now.hour())
}

/// Current local date and offset, read only by the app layer.
pub fn local_today() -> (NaiveDate, FixedOffset) {
    let (today, offset, _) = local_now();
    (today, offset)
}

/// Time-of-day greeting for the home header. Pure so the tests can step
/// through a day without reading the clock.
pub const fn greeting(hour: u32) -> &'static str {
    match hour {
        0..=4 => "夜深了",
        5..=11 => "早上好",
        12..=17 => "下午好",
        _ => "晚上好",
    }
}

/// Local date label, e.g. `12月11日 · 周五`.
pub fn date_label(date: NaiveDate) -> String {
    let weekday = match date.weekday().number_from_monday() {
        1 => "周一",
        2 => "周二",
        3 => "周三",
        4 => "周四",
        5 => "周五",
        6 => "周六",
        _ => "周日",
    };
    format!("{}月{}日 · {weekday}", date.month(), date.day())
}

/// Display name of the current demonstration character. A chosen `.glb` is
/// shown by its file stem; the built-in CC0 character is named explicitly.
pub fn avatar_display_name(selected: Option<&Path>) -> String {
    selected
        .and_then(Path::file_stem)
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.trim().is_empty())
        .map_or_else(|| "内置 CC0 示范角色".to_string(), ToString::to_string)
}

/// Converts a unix timestamp into the machine-independent local date used by
/// the weekly aggregation.
pub fn local_date(unix_seconds: i64, offset: FixedOffset) -> Option<NaiveDate> {
    offset
        .timestamp_opt(unix_seconds, 0)
        .single()
        .map(|time| time.date_naive())
}

/// Gentle encouragement with no streak or penalty language.
pub fn encouragement(rhythm: &WeeklyRhythm) -> &'static str {
    match rhythm.sessions {
        0 => "这周还没有开始也没关系，想练的时候从一次轻松的练习开始就好。",
        1..=2 => "这周已经动起来了，按自己的节奏继续就好。",
        _ => "这周练得很稳定，也记得给自己留出恢复的时间。",
    }
}

/// Trend data for the exercise of the newest record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecentTrend {
    /// Total records in the local history.
    pub records: usize,
    /// Exercise of the newest record.
    pub exercise: ExerciseId,
    /// Whole-history totals plus that exercise's trend-window averages.
    pub summary: HistorySummary,
}

/// Returns the latest exercise and its trend summary, or `None` when the
/// history is empty. The exercise comes from the newest record only; the
/// averages and trend directions never mix exercises.
pub fn recent_trend(history: &TrainingHistory) -> Option<RecentTrend> {
    let exercise = history.latest()?.exercise_id();
    Some(RecentTrend {
        records: history.len(),
        exercise,
        summary: history.summary_for(exercise, exercise.spec()),
    })
}

/// Card heading that names the exercise the trend belongs to.
#[allow(
    dead_code,
    reason = "pure built-in-only trend heading retained for home_data tests"
)]
pub fn trend_title(trend: &RecentTrend) -> String {
    trend_title_for(trend, trend.exercise.spec().name_zh)
}

/// Card heading when the caller resolves a custom action's own name.
pub fn trend_title_for(trend: &RecentTrend, exercise_name: &str) -> String {
    format!(
        "最近一次动作 · {exercise_name} · 最近 {} 次评估",
        trend.summary.trend_sessions
    )
}

/// One line with the three metric averages for the latest exercise.
#[allow(
    dead_code,
    reason = "pure built-in-only trend averages retained for home_data tests"
)]
pub fn trend_averages_line(trend: &RecentTrend) -> String {
    trend_averages_line_for(trend, trend.exercise.spec().name_zh)
}

/// One line with the three metric averages using a resolved display name.
pub fn trend_averages_line_for(trend: &RecentTrend, exercise_name: &str) -> String {
    if trend.summary.trend_sessions == 0 {
        return format!("{exercise_name} · 暂无姿态评估记录");
    }
    let spec = trend.exercise.spec();
    let values = trend.summary.averages.values;
    format!(
        "{} {} {:.0}% · {} {:.0}% · {} {:.0}%",
        exercise_name,
        spec.metrics[0].name,
        values[0] * 100.0,
        spec.metrics[1].name,
        values[1] * 100.0,
        spec.metrics[2].name,
        values[2] * 100.0
    )
}

/// Three trend sentences for the latest exercise.
pub fn trend_lines(trend: &RecentTrend) -> [String; 3] {
    let spec = trend.exercise.spec();
    [
        trend.summary.trends.text_for(spec, 0),
        trend.summary.trends.text_for(spec, 1),
        trend.summary.trends.text_for(spec, 2),
    ]
}

fn monday_of(today: NaiveDate) -> NaiveDate {
    today - ChronoDuration::days(i64::from(today.weekday().num_days_from_monday()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_exercise::ExerciseId;
    use raiden_history::{RecordMode, SetMetrics, TrainingRecord};

    fn offset() -> FixedOffset {
        FixedOffset::east_opt(8 * 3600).expect("+08:00")
    }

    fn unix(date: &str, hour: u32, minute: u32) -> i64 {
        let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").expect("date");
        let time = date.and_hms_opt(hour, minute, 0).expect("time");
        offset()
            .from_local_datetime(&time)
            .single()
            .expect("local time")
            .timestamp()
    }

    fn record(
        group: u64,
        timestamp: i64,
        exercise: ExerciseId,
        depth: f32,
        reps: u8,
    ) -> TrainingRecord {
        TrainingRecord::new(
            group,
            timestamp,
            timestamp,
            exercise,
            None,
            RecordMode::Assessed,
            3,
            vec![SetMetrics {
                target_reps: 10,
                reps,
                values: [depth, 0.2, 0.1],
                average_phase_seconds: [2.0, 1.2],
            }],
        )
        .expect("one completed set")
    }

    fn week_history() -> TrainingHistory {
        TrainingHistory::from_records([
            // Previous Sunday: outside the Monday–Sunday week.
            record(
                1,
                unix("2026-12-06", 21, 0),
                ExerciseId::GobletSquat,
                0.4,
                8,
            ),
            // Monday: group 2.
            record(
                2,
                unix("2026-12-07", 9, 0),
                ExerciseId::GobletSquat,
                0.6,
                10,
            ),
            // Wednesday: same training day, second exercise: still one session.
            record(2, unix("2026-12-09", 9, 0), ExerciseId::BicepsCurl, 0.7, 10),
            // Thursday: group 3.
            record(
                3,
                unix("2026-12-10", 9, 0),
                ExerciseId::GobletSquat,
                0.8,
                12,
            ),
            // Next Monday: outside the week.
            record(
                4,
                unix("2026-12-14", 9, 0),
                ExerciseId::GobletSquat,
                0.9,
                12,
            ),
        ])
    }

    #[test]
    fn the_week_runs_monday_to_sunday_and_uses_the_injected_date() {
        let history = week_history();
        let today = NaiveDate::parse_from_str("2026-12-10", "%Y-%m-%d").unwrap();
        let rhythm = weekly_rhythm(&history, today, offset());

        assert_eq!(rhythm.days, [true, false, true, true, false, false, false]);
        assert_eq!(rhythm.sessions, 2, "distinct training days, not records");
        assert_eq!(rhythm.records, 3);
        assert_eq!(rhythm.completed_sets, 3);
        assert_eq!(rhythm.total_reps, 32);
    }

    #[test]
    fn a_demo_only_record_counts_training_but_not_effective_reps() {
        let timestamp = unix("2026-12-09", 9, 0);
        let demo = TrainingRecord::new(
            9,
            timestamp,
            timestamp,
            ExerciseId::GobletSquat,
            None,
            RecordMode::DemoOnly,
            3,
            vec![SetMetrics {
                target_reps: 10,
                reps: 12,
                values: [0.0; 3],
                average_phase_seconds: [0.0; 2],
            }],
        )
        .expect("one completed companion set");
        let assessed = record(
            10,
            unix("2026-12-09", 10, 0),
            ExerciseId::GobletSquat,
            0.7,
            9,
        );
        let history = TrainingHistory::from_records([demo, assessed]);
        let today = NaiveDate::parse_from_str("2026-12-10", "%Y-%m-%d").unwrap();
        let rhythm = weekly_rhythm(&history, today, offset());

        assert_eq!(rhythm.sessions, 2, "the companion practice counts");
        assert_eq!(rhythm.records, 2);
        assert_eq!(rhythm.completed_sets, 2);
        assert_eq!(
            rhythm.total_reps, 9,
            "only assessed effective reps feed the home counter"
        );
    }

    #[test]
    fn a_record_exactly_one_week_later_is_not_counted() {
        let history = week_history();
        let next_week = NaiveDate::parse_from_str("2026-12-14", "%Y-%m-%d").unwrap();
        let rhythm = weekly_rhythm(&history, next_week, offset());
        assert_eq!(rhythm.records, 1);
        assert_eq!(rhythm.sessions, 1);
        assert_eq!(
            rhythm.days,
            [true, false, false, false, false, false, false]
        );
    }

    #[test]
    fn sessions_stay_separate_from_sets_and_reps() {
        let history = week_history();
        let today = NaiveDate::parse_from_str("2026-12-10", "%Y-%m-%d").unwrap();
        let rhythm = weekly_rhythm(&history, today, offset());
        assert_eq!(rhythm.sessions, 2);
        assert_eq!(rhythm.completed_sets, 3);
        assert_eq!(rhythm.total_reps, 32);
        assert_ne!(
            rhythm.sessions as u32, rhythm.completed_sets,
            "the session count is reported separately"
        );
    }

    #[test]
    fn encouragement_is_gentle_in_every_state() {
        let mut rhythm = WeeklyRhythm::default();
        let empty = encouragement(&rhythm);
        rhythm.sessions = 1;
        let some = encouragement(&rhythm);
        rhythm.sessions = 4;
        let steady = encouragement(&rhythm);
        for text in [empty, some, steady] {
            for banned in ["断签", "惩罚", "连续", "落后", "标准", "错误", "不达标"]
            {
                assert!(!text.contains(banned), "{text:?} contains {banned}");
            }
        }
    }

    #[test]
    fn an_empty_history_has_no_trend_card() {
        assert!(recent_trend(&TrainingHistory::new()).is_none());
    }

    #[test]
    fn the_trend_only_uses_the_newest_exercise_and_labels_it() {
        let history = TrainingHistory::from_records([
            record(
                1,
                unix("2026-12-07", 9, 0),
                ExerciseId::GobletSquat,
                0.1,
                10,
            ),
            record(2, unix("2026-12-08", 9, 0), ExerciseId::BicepsCurl, 0.9, 10),
            record(3, unix("2026-12-09", 9, 0), ExerciseId::BicepsCurl, 0.7, 10),
        ]);
        let trend = recent_trend(&history).expect("records exist");

        assert_eq!(trend.exercise, ExerciseId::BicepsCurl);
        assert_eq!(trend.records, 3);
        assert_eq!(trend.summary.trend_sessions, 2);
        assert!(trend_title(&trend).contains("哑铃弯举"));
        assert!(trend_averages_line(&trend).contains("哑铃弯举"));
        assert!(
            (trend.summary.averages.values[0] - 0.8).abs() < f32::EPSILON,
            "only biceps curl records feed the average"
        );
        assert_eq!(
            trend.summary.sessions, 3,
            "record count stays whole-history"
        );
    }

    #[test]
    fn trend_copy_avoids_absolute_and_medical_wording() {
        let history = TrainingHistory::from_records([record(
            1,
            unix("2026-12-07", 9, 0),
            ExerciseId::GobletSquat,
            0.8,
            10,
        )]);
        let trend = recent_trend(&history).expect("one record");
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方"];
        let mut texts = vec![trend_title(&trend), trend_averages_line(&trend)];
        texts.extend(trend_lines(&trend));
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains {word}");
            }
        }
    }

    #[test]
    fn the_greeting_follows_the_hour_without_reading_a_clock() {
        assert_eq!(greeting(2), "夜深了");
        assert_eq!(greeting(5), "早上好");
        assert_eq!(greeting(11), "早上好");
        assert_eq!(greeting(12), "下午好");
        assert_eq!(greeting(17), "下午好");
        assert_eq!(greeting(18), "晚上好");
        assert_eq!(greeting(23), "晚上好");
    }

    #[test]
    fn the_date_label_is_local_and_readable() {
        let date = NaiveDate::parse_from_str("2026-12-11", "%Y-%m-%d").unwrap();
        assert_eq!(date_label(date), "12月11日 · 周五");
    }

    #[test]
    fn the_header_names_the_current_demonstration_character() {
        assert_eq!(avatar_display_name(None), "内置 CC0 示范角色");
        let custom = Path::new("C:\\models\\coach.glb");
        assert_eq!(avatar_display_name(Some(custom)), "coach");
        let blank = Path::new("");
        assert_eq!(avatar_display_name(Some(blank)), "内置 CC0 示范角色");
    }
}

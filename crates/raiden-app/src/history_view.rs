//! Pure view model for the history review page (#32).
//!
//! Time ranges, exercise filters, the five summary statistics, plan-day
//! progress, the month calendar and pagination are all decided here so the
//! page can be tested without a window, a clock or a GPU. The Bevy screen in
//! `screens/history.rs` only renders the values produced by this module and
//! forwards clicks back into [`HistoryFilter`].
//!
//! Two rules are deliberately explicit:
//!
//! * "today" and the local UTC offset are always injected, never read from the
//!   system clock here, so every boundary is deterministic in tests.
//! * `demo_only` records count as training sessions, completed sets and
//!   duration, but never contribute effective reps or quality statistics
//!   (the #23 rule: trends exclude them, totals keep them).
//!
//! Planning data is unbounded, so the timeline is paged by `session_group`
//! (one training day), never rendered in full.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Duration as ChronoDuration, FixedOffset, NaiveDate, TimeZone};
use raiden_exercise::{ExerciseId, ExerciseSpec};
use raiden_history::{
    ExerciseTrend, Feel, PlanSnapshot, RecordMode, SetMetrics, TREND_EPSILON, TrainingHistory,
    TrainingRecord, session_advice,
};

use crate::home_data::local_date;

/// Maximum `session_group`s rendered on one timeline page.
pub const PAGE_SESSION_GROUPS: usize = 50;

/// Calendar intensity level for a plain day without records.
pub const INTENSITY_NONE: u8 = 0;
/// Calendar intensity level for days with a single training session.
pub const INTENSITY_LIGHT: u8 = 1;
/// Calendar intensity level for days with two training sessions.
pub const INTENSITY_MEDIUM: u8 = 2;
/// Calendar intensity level for days with three or more sessions.
pub const INTENSITY_STRONG: u8 = 3;

/// Copy shown when the local history is completely empty.
pub const EMPTY_HISTORY_COPY: &str = "还没有训练记录。完成至少 1 组后，记录会自动保存在这里。";
/// Copy shown when the current filter matched nothing.
pub const EMPTY_FILTER_COPY: &str =
    "当前筛选范围内没有记录，可以切换时间范围、动作，或点选其他日期。";
/// Explanation of the `demo_only` rule under the summary board.
pub const DEMO_ONLY_NOTE: &str = "无识别伴练记录计入会话、组数与时长，不计入有效次数。";
/// Explanation that plan-day progress ignores the time filter.
pub const PLAN_PROGRESS_HINT: &str = "按全部记录里的计划快照汇总，不随时间筛选变化。";
/// Explanation of the calendar dots.
pub const CALENDAR_HINT: &str = "点选日期只看当天；圆点深浅表示当天训练会话数。";
/// Denominator of the group completion rate, spelled out for the user.
pub const COMPLETION_HINT: &str = "组完成率 = 累计完成组数 ÷ 累计目标组数。";

/// Time window offered by the history page. The default is the last 30 days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimeRange {
    /// Today and the six previous local days.
    Last7,
    /// Today and the twenty-nine previous local days.
    #[default]
    Last30,
    /// Today and the eighty-nine previous local days.
    Last90,
    /// Every stored record.
    All,
}

impl TimeRange {
    /// Every range in display order.
    pub const ALL: [Self; 4] = [Self::Last7, Self::Last30, Self::Last90, Self::All];

    /// Chinese button label.
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Last7 => "近 7 天",
            Self::Last30 => "近 30 天",
            Self::Last90 => "近 90 天",
            Self::All => "全部",
        }
    }

    /// Number of calendar days the window covers, `None` for all history.
    pub const fn days(self) -> Option<i64> {
        match self {
            Self::Last7 => Some(7),
            Self::Last30 => Some(30),
            Self::Last90 => Some(90),
            Self::All => None,
        }
    }

    /// First local day included by this window, `None` for all history.
    /// A "last 7 days" window is today plus the six days before it.
    pub fn start_date(self, today: NaiveDate) -> Option<NaiveDate> {
        self.days()
            .map(|days| today - ChronoDuration::days(days - 1))
    }

    /// Whether a local date falls inside the window ending at `today`.
    pub fn includes(self, date: NaiveDate, today: NaiveDate) -> bool {
        self.start_date(today).is_none_or(|start| date >= start)
    }
}

/// One time range plus one optional exercise and/or one calendar day.
///
/// A selected calendar day replaces the time window (it is a deliberate
/// "show me exactly this day" action); choosing a new time range clears it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HistoryFilter {
    /// Selected time window; ignored while `day` is set.
    pub range: TimeRange,
    /// `None` means every exercise.
    pub exercise: Option<ExerciseId>,
    /// Calendar day selected by clicking a cell.
    pub day: Option<NaiveDate>,
}

impl HistoryFilter {
    /// Selects a time range and leaves the "only this day" mode.
    pub fn select_range(&mut self, range: TimeRange) {
        self.range = range;
        self.day = None;
    }

    /// Selects an exercise, or clears the exercise filter with `None`.
    pub fn select_exercise(&mut self, exercise: Option<ExerciseId>) {
        self.exercise = exercise;
    }

    /// Toggles the calendar day: clicking the selected day clears it.
    pub fn toggle_day(&mut self, day: NaiveDate) {
        self.day = if self.day == Some(day) {
            None
        } else {
            Some(day)
        };
    }

    /// Human-readable description of this filter.
    #[allow(
        dead_code,
        reason = "pure filter label kept for built-in-only callers and view tests"
    )]
    pub fn label_zh(&self) -> String {
        filter_label(self)
    }

    /// Whether a record passes this filter.
    pub fn matches(&self, record: &TrainingRecord, today: NaiveDate, offset: FixedOffset) -> bool {
        if let Some(exercise) = self.exercise
            && record.exercise_id() != exercise
        {
            return false;
        }
        let Some(date) = local_date(record.finished_at_unix_seconds(), offset) else {
            return false;
        };
        match self.day {
            Some(day) => date == day,
            None => self.range.includes(date, today),
        }
    }
}

/// Human-readable description of the active filter, shown above the summary.
#[allow(
    dead_code,
    reason = "pure built-in-only filter label retained for history_view tests"
)]
pub fn filter_label(filter: &HistoryFilter) -> String {
    filter_label_with(filter, |exercise| exercise.spec().name_zh.to_string())
}

/// Filter description with resolved display names for local custom actions.
pub fn filter_label_with(filter: &HistoryFilter, name_of: impl Fn(ExerciseId) -> String) -> String {
    let exercise = filter
        .exercise
        .map_or_else(|| "全部动作".to_string(), name_of);
    match filter.day {
        Some(day) => format!("{} · {exercise}", day.format("%Y-%m-%d")),
        None => format!("{} · {exercise}", filter.range.label_zh()),
    }
}

/// Records matching `filter`, oldest first (the same order as the history).
pub fn filtered_records<'a>(
    history: &'a TrainingHistory,
    filter: &HistoryFilter,
    today: NaiveDate,
    offset: FixedOffset,
) -> Vec<&'a TrainingRecord> {
    history
        .records()
        .filter(|record| filter.matches(record, today, offset))
        .collect()
}

/// The five summary statistics of the filtered window.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SummaryStats {
    /// Distinct `session_group`s (a multi-exercise training day counts once).
    pub sessions: usize,
    /// Completed sets across the filtered records.
    pub completed_sets: u32,
    /// Target sets across the filtered records; the denominator of the group
    /// completion rate.
    pub target_sets: u32,
    /// Effective reps of `assessed` records only. `demo_only` completions are
    /// not effective reps and are deliberately excluded.
    pub effective_reps: u32,
    /// Summed wall-clock duration of the filtered records, in seconds.
    pub training_seconds: i64,
}

impl SummaryStats {
    /// Σ completed sets ÷ Σ target sets, or `None` when nothing was targeted.
    pub fn completion_rate(&self) -> Option<f32> {
        if self.target_sets == 0 {
            return None;
        }
        Some(self.completed_sets as f32 / self.target_sets as f32)
    }

    /// `组完成率` label (`—` when there is no target to divide by).
    pub fn completion_rate_label(&self) -> String {
        self.completion_rate()
            .map(|rate| format!("{:.0}%", rate * 100.0))
            .unwrap_or_else(|| "—".to_string())
    }

    /// `累计训练时长` label.
    pub fn duration_label(&self) -> String {
        format_duration(self.training_seconds)
    }
}

/// Aggregates the five summary statistics from already-filtered records.
pub fn summarize(records: &[&TrainingRecord]) -> SummaryStats {
    let mut groups = BTreeSet::new();
    let mut stats = SummaryStats::default();
    for record in records {
        groups.insert(record.session_group());
        stats.completed_sets = stats
            .completed_sets
            .saturating_add(u32::from(record.completed_sets()));
        stats.target_sets = stats
            .target_sets
            .saturating_add(u32::from(record.total_sets()));
        if record.mode() == RecordMode::Assessed {
            stats.effective_reps = stats.effective_reps.saturating_add(record.total_reps());
        }
        stats.training_seconds = stats
            .training_seconds
            .saturating_add(record.duration_seconds());
    }
    stats.sessions = groups.len();
    stats
}

/// Formats seconds as `40 秒` / `12 分钟` / `1 小时 5 分钟`.
pub fn format_duration(seconds: i64) -> String {
    let seconds = seconds.max(0);
    if seconds < 60 {
        return format!("{seconds} 秒");
    }
    if seconds < 3600 {
        return format!("{} 分钟", seconds / 60);
    }
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    if minutes == 0 {
        format!("{hours} 小时")
    } else {
        format!("{hours} 小时 {minutes} 分钟")
    }
}

/// Formats a unix timestamp in the injected local offset (`2026-12-10 09:05`).
pub fn format_timestamp(unix_seconds: i64, offset: FixedOffset) -> String {
    offset
        .timestamp_opt(unix_seconds, 0)
        .single()
        .map(|time| time.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "时间未知".to_string())
}

/// One plan's training-day progress, always computed from every record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanDayProgress {
    /// Plan id from the record snapshot.
    pub plan_id: String,
    /// Plan name from the newest snapshot of that plan.
    pub plan_name: String,
    /// Distinct training days with at least one record.
    pub completed_days: usize,
    /// Total training days of the plan, when `plans.json` still has it.
    pub total_days: Option<usize>,
    /// Newest record timestamp under this plan, used for ordering.
    pub latest_finished_at: i64,
}

impl PlanDayProgress {
    /// `已完成 X / Y 个训练日`, or `已记录 X 个训练日` when the plan is gone.
    pub fn label_zh(&self) -> String {
        match self.total_days {
            Some(total) => format!(
                "已完成 {} / {} 个训练日",
                self.completed_days.min(total),
                total
            ),
            None => format!("已记录 {} 个训练日", self.completed_days),
        }
    }

    /// Completion ratio in `0.0..=1.0`, or `None` without a plan definition.
    pub fn ratio(&self) -> Option<f32> {
        let total = self.total_days?;
        if total == 0 {
            return None;
        }
        Some((self.completed_days.min(total) as f32) / (total as f32))
    }
}

/// Plan training-day progress from record snapshots only.
///
/// `plan_day_totals` maps plan ids to the number of training days in the plan
/// definition (`plans.json`, read by the app layer). A plan that was deleted
/// after training still shows its recorded days, just without a denominator.
/// Time filters and exercise filters never enter this function.
pub fn plan_day_progress(
    history: &TrainingHistory,
    plan_day_totals: &BTreeMap<String, usize>,
) -> Vec<PlanDayProgress> {
    struct Accumulator {
        plan_name: String,
        latest_finished_at: i64,
        days: BTreeSet<u32>,
    }

    let mut by_plan: BTreeMap<String, Accumulator> = BTreeMap::new();
    for record in history.records() {
        let Some(plan) = record.plan() else {
            continue;
        };
        let confidence_time = record.finished_at_unix_seconds();
        let entry = by_plan
            .entry(plan.plan_id.clone())
            .or_insert_with(|| Accumulator {
                plan_name: plan.plan_name.clone(),
                latest_finished_at: confidence_time,
                days: BTreeSet::new(),
            });
        if confidence_time >= entry.latest_finished_at {
            entry.latest_finished_at = confidence_time;
            if !plan.plan_name.trim().is_empty() {
                entry.plan_name.clone_from(&plan.plan_name);
            }
        }
        entry.days.insert(plan.day_index);
    }

    let mut progress: Vec<PlanDayProgress> = by_plan
        .into_iter()
        .map(|(plan_id, accumulator)| {
            let total_days = plan_day_totals.get(&plan_id).copied();
            let completed_days = match total_days {
                Some(total) => accumulator
                    .days
                    .iter()
                    .filter(|day| usize::try_from(**day).is_ok_and(|day| day < total))
                    .count(),
                None => accumulator.days.len(),
            };
            PlanDayProgress {
                plan_id,
                plan_name: if accumulator.plan_name.trim().is_empty() {
                    "训练计划".to_string()
                } else {
                    accumulator.plan_name
                },
                completed_days,
                total_days,
                latest_finished_at: accumulator.latest_finished_at,
            }
        })
        .collect();
    progress.sort_by(|left, right| {
        right
            .latest_finished_at
            .cmp(&left.latest_finished_at)
            .then_with(|| left.plan_id.cmp(&right.plan_id))
    });
    progress
}

/// One month in the local calendar, used by the month switcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct YearMonth {
    /// Gregorian year.
    pub year: i32,
    /// Month in `1..=12`.
    pub month: u32,
}

impl YearMonth {
    /// Builds a month, rolling out-of-range months into the neighbouring year.
    #[cfg(test)]
    pub fn new(year: i32, month: u32) -> Self {
        Self::from_index(i64::from(year) * 12 + i64::from(month) - 1)
    }

    /// The month containing `date`.
    pub fn of(date: NaiveDate) -> Self {
        Self {
            year: date.year(),
            month: date.month(),
        }
    }

    /// Moves `delta` months forward (or backward when negative).
    pub fn shift(self, delta: i32) -> Self {
        let index = i64::from(self.year) * 12 + i64::from(self.month) - 1 + i64::from(delta);
        Self::from_index(index)
    }

    /// The first day of the month.
    pub fn first_day(self) -> NaiveDate {
        NaiveDate::from_ymd_opt(self.year, self.month, 1).expect("a valid calendar month")
    }

    /// Number of days in the month.
    pub fn days_in_month(self) -> u32 {
        let next = self.shift(1).first_day();
        u32::try_from((next - self.first_day()).num_days()).unwrap_or(30)
    }

    /// Empty calendar cells before day 1 in a Monday-first grid.
    pub fn leading_blanks(self) -> u32 {
        self.first_day().weekday().num_days_from_monday()
    }

    /// `2026 年 12 月`.
    pub fn label_zh(self) -> String {
        format!("{} 年 {} 月", self.year, self.month)
    }

    fn from_index(index: i64) -> Self {
        let year = index.div_euclid(12);
        let month = index.rem_euclid(12) + 1;
        Self {
            year: i32::try_from(year).unwrap_or(0),
            month: u32::try_from(month).unwrap_or(1),
        }
    }
}

/// One day cell of the month calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarDay {
    /// Local date.
    pub date: NaiveDate,
    /// Distinct training sessions on that day.
    pub sessions: usize,
    /// Dot intensity from [`INTENSITY_NONE`] to [`INTENSITY_STRONG`].
    pub level: u8,
}

/// One month of calendar cells plus the month it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthCalendar {
    /// Month these cells belong to.
    pub month: YearMonth,
    /// One cell per day of the month, in order.
    pub days: Vec<CalendarDay>,
}

impl MonthCalendar {
    /// Total sessions across the month.
    pub fn total_sessions(&self) -> usize {
        self.days.iter().map(|day| day.sessions).sum()
    }

    /// The cell for one date, if it is in this month.
    #[cfg(test)]
    pub fn day(&self, date: NaiveDate) -> Option<CalendarDay> {
        self.days.iter().copied().find(|day| day.date == date)
    }
}

/// Maps a day's session count to its dot intensity.
pub const fn intensity_level(sessions: usize) -> u8 {
    match sessions {
        0 => INTENSITY_NONE,
        1 => INTENSITY_LIGHT,
        2 => INTENSITY_MEDIUM,
        _ => INTENSITY_STRONG,
    }
}

/// Counts distinct sessions per local day for one month.
///
/// The calendar deliberately ignores the time window (so neighbouring months
/// stay browsable) but honours the exercise filter.
pub fn month_calendar(
    history: &TrainingHistory,
    month: YearMonth,
    exercise: Option<ExerciseId>,
    offset: FixedOffset,
) -> MonthCalendar {
    let mut sessions: BTreeMap<NaiveDate, BTreeSet<u64>> = BTreeMap::new();
    for record in history.records() {
        if let Some(exercise) = exercise
            && record.exercise_id() != exercise
        {
            continue;
        }
        let Some(date) = local_date(record.finished_at_unix_seconds(), offset) else {
            continue;
        };
        if YearMonth::of(date) != month {
            continue;
        }
        sessions
            .entry(date)
            .or_default()
            .insert(record.session_group());
    }

    let mut days = Vec::with_capacity(usize::try_from(month.days_in_month()).unwrap_or(31));
    for day in 1..=month.days_in_month() {
        let date = NaiveDate::from_ymd_opt(month.year, month.month, day).expect("a valid day");
        let count = sessions.get(&date).map_or(0, BTreeSet::len);
        days.push(CalendarDay {
            date,
            sessions: count,
            level: intensity_level(count),
        });
    }
    MonthCalendar { month, days }
}

/// One training day on the timeline, with every exercise practiced that day.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionGroupView<'a> {
    /// Shared `session_group` of the records.
    pub session_group: u64,
    /// Earliest record start.
    pub started_at_unix_seconds: i64,
    /// Latest record finish.
    pub finished_at_unix_seconds: i64,
    /// Plan snapshot, shared by the group.
    pub plan: Option<&'a PlanSnapshot>,
    /// Records of that training day, oldest first.
    pub records: Vec<&'a TrainingRecord>,
}

impl SessionGroupView<'_> {
    /// `2/3 组 · 有效 20 次` style line for a single record.
    pub fn record_sets_label(record: &TrainingRecord) -> String {
        let reps = match record.mode() {
            RecordMode::Assessed => format!("有效 {} 次", record.total_reps()),
            RecordMode::DemoOnly => format!("完成 {} 次", record.total_reps()),
        };
        format!("{} · {reps}", record.sets_label())
    }

    /// Plan tag (`计划名 · 第 2 天`), when the day ran under a plan.
    pub fn plan_label(&self) -> Option<String> {
        self.plan.map(plan_label)
    }

    /// Folded one-line summary: `3 个动作 · 共 7 组`. A single-exercise day
    /// still shows one action, so the card reads the same in both shapes.
    pub fn folded_label(&self) -> String {
        let sets: u32 = self
            .records
            .iter()
            .map(|record| u32::from(record.completed_sets()))
            .sum();
        format!("{} 个动作 · 共 {sets} 组", self.records.len())
    }
}

/// `计划名 · 第 2 天` tag for a plan snapshot (day index is stored zero-based).
pub fn plan_label(plan: &PlanSnapshot) -> String {
    let name = if plan.plan_name.trim().is_empty() {
        "训练计划"
    } else {
        plan.plan_name.as_str()
    };
    format!("{name} · 第 {} 天", plan.day_index.saturating_add(1))
}

/// One page of the reverse-chronological timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordPage<'a> {
    /// Zero-based page index after clamping.
    pub page: usize,
    /// Total number of pages (at least 1, even when empty).
    pub page_count: usize,
    /// Distinct training days in the filtered set.
    pub total_groups: usize,
    /// Records in the filtered set.
    pub total_records: usize,
    groups: Vec<SessionGroupView<'a>>,
}

impl<'a> RecordPage<'a> {
    /// The session groups rendered on this page, newest first.
    pub fn groups(&self) -> &[SessionGroupView<'a>] {
        &self.groups
    }

    /// Number of records on this page (the only cards the screen spawns).
    pub fn rendered_records(&self) -> usize {
        self.groups.iter().map(|group| group.records.len()).sum()
    }

    /// Whether this is the first/last page, for disabled-state styling.
    pub fn has_previous(&self) -> bool {
        self.page > 0
    }

    /// See [`Self::has_previous`].
    pub fn has_next(&self) -> bool {
        self.page + 1 < self.page_count
    }
}

/// Builds one timeline page, paged by `session_group` so an unbounded history
/// still spawns at most [`PAGE_SESSION_GROUPS`] training-day cards.
pub fn page_records<'a>(
    records: &[&'a TrainingRecord],
    page: usize,
    groups_per_page: usize,
) -> RecordPage<'a> {
    let groups_per_page = groups_per_page.max(1);
    let mut by_group: BTreeMap<u64, Vec<&'a TrainingRecord>> = BTreeMap::new();
    for record in records {
        by_group
            .entry(record.session_group())
            .or_default()
            .push(record);
    }
    let total_groups = by_group.len();
    let total_records = records.len();
    let page_count = total_groups.div_ceil(groups_per_page).max(1);
    let page = page.min(page_count - 1);

    let mut ordered: Vec<(u64, Vec<&'a TrainingRecord>)> = by_group.into_iter().collect();
    ordered.sort_by(|(left_group, left_records), (right_group, right_records)| {
        let left_finished = left_records
            .iter()
            .map(|record| record.finished_at_unix_seconds())
            .max()
            .unwrap_or(i64::MIN);
        let right_finished = right_records
            .iter()
            .map(|record| record.finished_at_unix_seconds())
            .max()
            .unwrap_or(i64::MIN);
        right_finished
            .cmp(&left_finished)
            .then_with(|| right_group.cmp(left_group))
    });

    let groups = ordered
        .into_iter()
        .skip(page * groups_per_page)
        .take(groups_per_page)
        .map(|(session_group, mut records)| {
            records.sort_by_key(|record| {
                (
                    record.started_at_unix_seconds(),
                    record.finished_at_unix_seconds(),
                )
            });
            let started_at_unix_seconds = records
                .iter()
                .map(|record| record.started_at_unix_seconds())
                .min()
                .unwrap_or(0);
            let finished_at_unix_seconds = records
                .iter()
                .map(|record| record.finished_at_unix_seconds())
                .max()
                .unwrap_or(0);
            let plan = records.iter().find_map(|record| record.plan());
            SessionGroupView {
                session_group,
                started_at_unix_seconds,
                finished_at_unix_seconds,
                plan,
                records,
            }
        })
        .collect();

    RecordPage {
        page,
        page_count,
        total_groups,
        total_records,
        groups,
    }
}

/// Chinese label for the one-tap feel.
pub const fn feel_label(feel: Option<Feel>) -> &'static str {
    match feel {
        Some(Feel::Easy) => "较轻松",
        Some(Feel::Good) => "刚刚好",
        Some(Feel::Hard) => "略吃力",
        None => "未标记体感",
    }
}

/// Chinese mode badge shown on every history card.
pub const fn mode_label(mode: RecordMode) -> &'static str {
    match mode {
        RecordMode::Assessed => "姿态评估",
        RecordMode::DemoOnly => "无识别伴练",
    }
}

/// Copy shown in the trend card before a single exercise is selected.
pub const TREND_SELECT_HINT: &str = "选择一个动作后，这里会展示它最近 30 次练习的三项指标变化。";
/// Copy shown when the selected exercise has no assessed practice yet.
pub const TREND_NO_ASSESSED_COPY: &str =
    "这个动作还没有带姿态评估的记录；完成一次带摄像头的练习后，这里会出现趋势。";
/// Copy shown when the selected exercise only has `demo_only` practice.
pub const TREND_DEMO_ONLY_COPY: &str =
    "这个动作目前只有无识别伴练记录；带上摄像头练一次，就能看到三项指标的变化。";
/// Footer explanation of the trend window and its exclusions.
pub const TREND_WINDOW_HINT: &str = "趋势只看同一个动作最近 30 次姿态评估；窗口按练习次数计，不随时间筛选变化；无识别伴练记录不参与，也不跨动作比较。";
/// Explanation attached to a `demo_only` drill-down.
pub const RECORD_DEMO_ONLY_NOTE: &str =
    "无识别伴练记录只统计完成组数与次数，不包含姿态指标，也不参与趋势。";
/// Initial hint of the record inspector.
pub const RECORD_SELECT_HINT: &str =
    "点开任意一条训练记录，这里会展示逐组指标、本次练习内的趋势，以及体感与备注编辑。";
/// Copy above the per-record delete action.
pub const RECORD_DELETE_HINT: &str = "删除只影响本机记录，删除后统计与趋势会立即按剩余记录重算。";
/// Title of the second-confirmation card.
pub const DELETE_CONFIRM_TITLE: &str = "请再确认一次";
/// Reminder under the confirmation message.
pub const DELETE_CONFIRM_HINT: &str = "记录只保存在本机，删除后不会上传或找回。";
/// Confirmation copy for one record.
pub const DELETE_SINGLE_MESSAGE: &str = "这条记录会从本机历史中移除，无法恢复。";
/// Confirmation copy for a filtered batch, with its frozen count.
pub fn delete_filtered_message(count: usize) -> String {
    format!("当前筛选范围内的 {count} 条记录会从本机历史中移除，无法恢复。")
}
/// Success copy after a delete.
pub fn delete_done(count: usize) -> String {
    format!("已删除 {count} 条记录，统计与趋势已按剩余记录更新。")
}
/// Copy when a delete was applied in memory but the disk write failed.
pub fn delete_write_failed(count: usize) -> String {
    format!("已从当前页面移除 {count} 条记录，但没能写入磁盘；重新打开应用后可能恢复原状。")
}
/// Copy when the confirmed record no longer exists.
pub const DELETE_MISSING: &str = "没有找到要删除的记录，页面已按最新记录刷新。";
/// The record selected in the inspector disappeared (for example, deleted).
pub const RECORD_MISSING: &str = "这条记录已经不在历史里，可能刚被删除。";
/// Success copy after a feel edit.
pub const FEEL_SAVED: &str = "体感已更新，并保存到本机。";
/// Copy when a feel edit could not be written to disk.
pub const FEEL_WRITE_FAILED: &str = "体感已更新，但没能写入磁盘；重启后会丢失。";
/// Success copy after a note edit.
pub const NOTE_SAVED: &str = "备注已保存到本机。";
/// Copy when a note edit could not be written to disk.
pub const NOTE_WRITE_FAILED: &str = "备注没能写入磁盘，请稍后再试。";
/// Default hint under the note editor.
pub const NOTE_HINT: &str = "编辑备注会自动保存到本机";
/// Copy when an edit targets a record that is no longer present.
pub const EDIT_RECORD_MISSING: &str = "没能找到这条记录，请重新打开历史页。";
/// Prefix of an export failure notice.
pub const EXPORT_FAILED_PREFIX: &str = "导出没有完成：";

/// Empty-state copy for the trend card, or `None` when there is data.
pub fn trend_empty_copy(trend: &ExerciseTrend) -> Option<&'static str> {
    if trend.has_points() {
        None
    } else if trend.demo_only_sessions > 0 {
        Some(TREND_DEMO_ONLY_COPY)
    } else {
        Some(TREND_NO_ASSESSED_COPY)
    }
}

/// Percent label for one stored ratio (`0.7` → `70%`).
pub fn percent_label(value: f32) -> String {
    format!("{:.0}%", value * 100.0)
}

/// One set row of the record drill-down.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordSetView {
    /// One-based set number.
    pub set_number: usize,
    /// Target reps captured for this set.
    pub target_reps: u8,
    /// Counted reps of this set.
    pub reps: u8,
    /// Whether posture metrics exist for this set (`false` for `demo_only`).
    pub has_metrics: bool,
    /// `下蹲深度 70% · 膝盖方向 10% · 下 / 上节奏 10%`, empty without metrics.
    pub metrics_label: String,
    /// One gentle line derived from this set and the previous one.
    pub advice: String,
}

/// Everything the record inspector renders for one stored practice.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordDetailView {
    /// Exercise display name.
    pub exercise_name: String,
    /// Whether the practice ran with pose assessment.
    pub has_metrics: bool,
    /// Per-set rows, oldest set first.
    pub sets: Vec<RecordSetView>,
    /// Within-practice trend lines (empty for `demo_only`).
    pub metric_trend_lines: Vec<String>,
    /// Gentle closing advice for this practice.
    pub session_advice: String,
    /// `demo_only` explanation, `None` for assessed practices.
    pub demo_note: Option<&'static str>,
}

/// Builds the drill-down for one record. Metrics and trend phrases always come
/// from the record's own `ExerciseSpec`, so the panel never compares across
/// exercises; `demo_only` records get counts and a mode explanation instead of
/// invented posture values.
#[allow(
    dead_code,
    reason = "pure drill-down entry point retained for built-in-only view tests"
)]
pub fn record_detail(record: &TrainingRecord) -> RecordDetailView {
    let name = record.exercise_id().spec().name_zh.to_string();
    record_detail_for(record, name)
}

/// Same drill-down with a caller-resolved display name (local custom actions).
pub fn record_detail_for(record: &TrainingRecord, exercise_name: String) -> RecordDetailView {
    let spec = record.exercise_id().spec();
    let has_metrics = record.mode() == RecordMode::Assessed;
    let sets = record
        .sets()
        .iter()
        .enumerate()
        .map(|(index, set)| {
            let previous = index
                .checked_sub(1)
                .and_then(|previous| record.sets().get(previous));
            RecordSetView {
                set_number: index + 1,
                target_reps: set.target_reps,
                reps: set.reps,
                has_metrics,
                metrics_label: if has_metrics {
                    spec.metrics
                        .iter()
                        .enumerate()
                        .map(|(metric_index, metric)| {
                            format!(
                                "{} {}",
                                metric.name,
                                percent_label(set.values[metric_index])
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(" · ")
                } else {
                    String::new()
                },
                advice: if has_metrics {
                    set_advice(previous, set, spec)
                } else {
                    "这组只记录完成次数。".to_string()
                },
            }
        })
        .collect();
    let metric_trend_lines = if has_metrics {
        let trend = record.trend(spec);
        (0..spec.metrics.len())
            .map(|index| trend.text_for(spec, index))
            .collect()
    } else {
        Vec::new()
    };
    let session_advice = if has_metrics {
        session_advice(record.completed_sets(), record.total_sets())
    } else {
        format!(
            "这次完成了 {} / {} 组，无识别伴练同样算作一次训练。下次在有摄像头的位置练习，就能看到三项姿态指标。",
            record.completed_sets(),
            record.total_sets()
        )
    };
    RecordDetailView {
        exercise_name,
        has_metrics,
        sets,
        metric_trend_lines,
        session_advice,
        demo_note: (!has_metrics).then_some(RECORD_DEMO_ONLY_NOTE),
    }
}

/// One gentle line for a set, using the metric that moved most since the
/// previous set. A change inside [`TREND_EPSILON`] is described as "差不多"
/// instead of being called a failure; there is no pass line or score.
fn set_advice(previous: Option<&SetMetrics>, current: &SetMetrics, spec: &ExerciseSpec) -> String {
    let Some(previous) = previous else {
        return "第 1 组作为这次的参照，后面几组会在这里做对比。".to_string();
    };
    let mut notable: Option<(usize, f32)> = None;
    for (index, metric) in spec.metrics.iter().enumerate() {
        let raw = current.values[index] - previous.values[index];
        let helpful = if metric.direction.higher_is_better() {
            raw
        } else {
            -raw
        };
        if notable.is_none_or(|(_, best)| helpful.abs() > best.abs()) {
            notable = Some((index, helpful));
        }
    }
    let Some((index, delta)) = notable else {
        return "和上一组差不多，保持现在的节奏就好。".to_string();
    };
    let name = spec.metrics[index].name;
    if delta >= TREND_EPSILON {
        format!("{name}比上一组更顺一些，保持这个节奏就好。")
    } else if delta <= -TREND_EPSILON {
        format!("{name}比上一组略有波动，下一组按自己的节奏来就好。")
    } else {
        "和上一组差不多，保持现在的节奏就好。".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_history::{PlanSnapshot, RecordMode, SetMetrics};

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

    fn metrics(reps: u8) -> SetMetrics {
        SetMetrics {
            target_reps: 10,
            reps,
            values: [0.7, 0.1, 0.1],
            average_phase_seconds: [2.0, 1.2],
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "test helper mirrors the positional v2 record fields"
    )]
    fn record(
        group: u64,
        day: &str,
        hour: u32,
        exercise: ExerciseId,
        mode: RecordMode,
        total_sets: u8,
        completed: u8,
        reps: u8,
        plan: Option<PlanSnapshot>,
        duration_seconds: i64,
    ) -> TrainingRecord {
        let finished = unix(day, hour, 0) + duration_seconds;
        TrainingRecord::new(
            group,
            unix(day, hour, 0),
            finished,
            exercise,
            plan,
            mode,
            total_sets,
            (0..completed).map(|_| metrics(reps)).collect(),
        )
        .expect("at least one set")
    }

    fn simple(group: u64, day: &str, hour: u32, exercise: ExerciseId) -> TrainingRecord {
        record(
            group,
            day,
            hour,
            exercise,
            RecordMode::Assessed,
            3,
            3,
            10,
            None,
            600,
        )
    }

    #[test]
    fn every_time_window_includes_its_first_day_and_excludes_the_day_before() {
        let today = date("2026-12-10");
        for (range, first_day) in [
            (TimeRange::Last7, date("2026-12-04")),
            (TimeRange::Last30, date("2026-11-11")),
            (TimeRange::Last90, date("2026-09-12")),
        ] {
            assert!(range.includes(first_day, today), "{range:?}");
            assert!(
                !range.includes(first_day - ChronoDuration::days(1), today),
                "{range:?} must not include the day before its window"
            );
            assert!(range.includes(today, today));
        }
        assert!(TimeRange::All.includes(date("2000-01-01"), today));
        assert_eq!(HistoryFilter::default().range, TimeRange::Last30);
    }

    #[test]
    fn the_window_uses_the_injected_today_and_local_boundary() {
        let today = date("2026-12-10");
        let history = TrainingHistory::from_records([
            // The first included instant of the 7-day window.
            record(
                1,
                "2026-12-04",
                0,
                ExerciseId::GobletSquat,
                RecordMode::Assessed,
                3,
                3,
                10,
                None,
                600,
            ),
            // 23:59 the day before is outside.
            record(
                2,
                "2026-12-03",
                23,
                ExerciseId::GobletSquat,
                RecordMode::Assessed,
                3,
                3,
                10,
                None,
                600,
            ),
            simple(3, "2026-12-10", 9, ExerciseId::GobletSquat),
        ]);
        let filter = HistoryFilter {
            range: TimeRange::Last7,
            ..Default::default()
        };
        let filtered = filtered_records(&history, &filter, today, offset());
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].session_group(), 1);
        assert_eq!(filtered[1].session_group(), 3);
    }

    #[test]
    fn changing_the_time_range_clears_a_selected_day() {
        let mut filter = HistoryFilter::default();
        filter.toggle_day(date("2026-12-10"));
        assert!(filter.day.is_some());
        filter.select_range(TimeRange::Last90);
        assert!(filter.day.is_none());
    }

    #[test]
    fn exercise_and_time_filters_combine() {
        let today = date("2026-12-10");
        let history = TrainingHistory::from_records([
            simple(1, "2026-12-09", 9, ExerciseId::GobletSquat),
            simple(2, "2026-12-09", 10, ExerciseId::BicepsCurl),
            simple(3, "2026-11-01", 9, ExerciseId::BicepsCurl),
            simple(4, "2026-12-10", 9, ExerciseId::LateralRaise),
        ]);
        let filter = HistoryFilter {
            range: TimeRange::Last7,
            exercise: Some(ExerciseId::BicepsCurl),
            day: None,
        };
        let filtered = filtered_records(&history, &filter, today, offset());
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].session_group(), 2);

        let all_time = HistoryFilter {
            range: TimeRange::All,
            exercise: Some(ExerciseId::BicepsCurl),
            day: None,
        };
        assert_eq!(
            filtered_records(&history, &all_time, today, offset()).len(),
            2
        );
    }

    #[test]
    fn a_selected_calendar_day_replaces_the_time_window_but_keeps_the_exercise() {
        let today = date("2026-12-10");
        let history = TrainingHistory::from_records([
            simple(1, "2026-12-10", 8, ExerciseId::GobletSquat),
            simple(2, "2026-12-10", 9, ExerciseId::BicepsCurl),
            simple(3, "2026-12-10", 10, ExerciseId::GobletSquat),
            simple(4, "2026-12-09", 9, ExerciseId::GobletSquat),
        ]);
        let filter = HistoryFilter {
            range: TimeRange::Last30,
            exercise: Some(ExerciseId::GobletSquat),
            day: Some(date("2026-12-10")),
        };
        let filtered = filtered_records(&history, &filter, today, offset());
        assert_eq!(filtered.len(), 2, "only goblet squats on the chosen day");
        assert!(filter.label_zh().contains("2026-12-10"));
        assert!(filter.label_zh().contains("哑铃高脚杯深蹲"));
    }

    #[test]
    fn summary_counts_sessions_sets_reps_duration_and_the_group_rate() {
        let history = TrainingHistory::from_records([
            record(
                1,
                "2026-12-10",
                9,
                ExerciseId::GobletSquat,
                RecordMode::Assessed,
                3,
                2,
                10,
                None,
                600,
            ),
            record(
                2,
                "2026-12-10",
                10,
                ExerciseId::BicepsCurl,
                RecordMode::Assessed,
                3,
                3,
                10,
                None,
                900,
            ),
            record(
                3,
                "2026-12-09",
                9,
                ExerciseId::GobletSquat,
                RecordMode::DemoOnly,
                3,
                3,
                12,
                None,
                300,
            ),
        ]);
        let filtered = filtered_records(
            &history,
            &HistoryFilter {
                range: TimeRange::All,
                ..Default::default()
            },
            date("2026-12-10"),
            offset(),
        );
        let stats = summarize(&filtered);

        assert_eq!(stats.sessions, 3);
        assert_eq!(stats.completed_sets, 8);
        assert_eq!(stats.target_sets, 9);
        assert_eq!(
            stats.effective_reps, 50,
            "2x10 assessed plus 3x10 assessed; demo_only's 36 never counts"
        );
        assert_eq!(stats.training_seconds, 1800);
        assert_eq!(stats.duration_label(), "30 分钟");
        assert!((stats.completion_rate().unwrap() - 8.0 / 9.0).abs() < 1e-6);
        assert_eq!(stats.completion_rate_label(), "89%");
    }

    #[test]
    fn one_training_day_with_two_exercises_counts_as_one_session() {
        let history = TrainingHistory::from_records([
            simple(7, "2026-12-10", 9, ExerciseId::GobletSquat),
            simple(7, "2026-12-10", 9, ExerciseId::BicepsCurl),
        ]);
        let filtered = filtered_records(
            &history,
            &HistoryFilter::default(),
            date("2026-12-10"),
            offset(),
        );
        let stats = summarize(&filtered);
        assert_eq!(stats.sessions, 1);
        assert_eq!(stats.completed_sets, 6);
        assert_eq!(stats.target_sets, 6);
        assert_eq!(stats.completion_rate_label(), "100%");
    }

    #[test]
    fn demo_only_is_excluded_from_effective_reps_but_not_from_totals() {
        let history = TrainingHistory::from_records([record(
            1,
            "2026-12-10",
            9,
            ExerciseId::GobletSquat,
            RecordMode::DemoOnly,
            3,
            2,
            12,
            None,
            420,
        )]);
        let stats = summarize(&filtered_records(
            &history,
            &HistoryFilter::default(),
            date("2026-12-10"),
            offset(),
        ));
        assert_eq!(stats.sessions, 1);
        assert_eq!(stats.completed_sets, 2);
        assert_eq!(stats.target_sets, 3);
        assert_eq!(stats.effective_reps, 0);
        assert_eq!(stats.training_seconds, 420);
        assert_eq!(stats.completion_rate_label(), "67%");
    }

    #[test]
    fn an_empty_summary_has_no_invented_rate_and_zero_duration() {
        let stats = summarize(&[]);
        assert_eq!(stats.sessions, 0);
        assert!(stats.completion_rate().is_none());
        assert_eq!(stats.completion_rate_label(), "—");
        assert_eq!(stats.duration_label(), "0 秒");
    }

    #[test]
    fn duration_labels_stay_readable_at_each_scale() {
        assert_eq!(format_duration(0), "0 秒");
        assert_eq!(format_duration(59), "59 秒");
        assert_eq!(format_duration(60), "1 分钟");
        assert_eq!(format_duration(3599), "59 分钟");
        assert_eq!(format_duration(3600), "1 小时");
        assert_eq!(format_duration(5460), "1 小时 31 分钟");
    }

    #[test]
    fn plan_progress_uses_all_records_and_ignores_the_time_filter() {
        let plan_a = |day| Some(PlanSnapshot::new("plan_a", "入门稳态", day));
        let plan_b = || Some(PlanSnapshot::new("plan_b", "全身循环", 0));
        let history = TrainingHistory::from_records([
            record(
                1,
                "2026-01-01",
                9,
                ExerciseId::GobletSquat,
                RecordMode::Assessed,
                3,
                3,
                10,
                plan_a(0),
                600,
            ),
            // Second exercise of the same plan day: still one completed day.
            record(
                1,
                "2026-01-01",
                9,
                ExerciseId::BicepsCurl,
                RecordMode::Assessed,
                3,
                3,
                10,
                plan_a(0),
                600,
            ),
            record(
                2,
                "2026-02-01",
                9,
                ExerciseId::GobletSquat,
                RecordMode::Assessed,
                3,
                3,
                10,
                plan_a(1),
                600,
            ),
            record(
                3,
                "2026-12-10",
                9,
                ExerciseId::GobletSquat,
                RecordMode::Assessed,
                3,
                3,
                10,
                plan_b(),
                600,
            ),
        ]);
        let mut totals = BTreeMap::new();
        totals.insert("plan_a".to_string(), 4usize);
        totals.insert("plan_b".to_string(), 3usize);
        let progress = plan_day_progress(&history, &totals);

        assert_eq!(progress.len(), 2);
        assert_eq!(progress[0].plan_id, "plan_b", "newest plan first");
        assert_eq!(progress[0].label_zh(), "已完成 1 / 3 个训练日");
        let plan_a_progress = progress
            .iter()
            .find(|entry| entry.plan_id == "plan_a")
            .expect("plan A");
        assert_eq!(plan_a_progress.completed_days, 2);
        assert_eq!(plan_a_progress.label_zh(), "已完成 2 / 4 个训练日");
        assert!((plan_a_progress.ratio().unwrap() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_deleted_plan_keeps_its_recorded_days_without_a_denominator() {
        let history = TrainingHistory::from_records([record(
            1,
            "2026-12-10",
            9,
            ExerciseId::GobletSquat,
            RecordMode::Assessed,
            3,
            3,
            10,
            Some(PlanSnapshot::new("gone", "已删除的计划", 2)),
            600,
        )]);
        let progress = plan_day_progress(&history, &BTreeMap::new());
        assert_eq!(progress.len(), 1);
        assert_eq!(progress[0].total_days, None);
        assert_eq!(progress[0].label_zh(), "已记录 1 个训练日");
        assert!(progress[0].ratio().is_none());
    }

    #[test]
    fn plan_day_indexes_above_the_plan_definition_do_not_inflate_progress() {
        let history = TrainingHistory::from_records([record(
            1,
            "2026-12-10",
            9,
            ExerciseId::GobletSquat,
            RecordMode::Assessed,
            3,
            3,
            10,
            Some(PlanSnapshot::new("short", "短计划", 9)),
            600,
        )]);
        let mut totals = BTreeMap::new();
        totals.insert("short".to_string(), 3usize);
        let progress = plan_day_progress(&history, &totals);
        assert_eq!(progress[0].completed_days, 0);
        assert_eq!(progress[0].label_zh(), "已完成 0 / 3 个训练日");
    }

    #[test]
    fn records_without_a_plan_snapshot_never_create_plan_progress() {
        let history =
            TrainingHistory::from_records([simple(1, "2026-12-10", 9, ExerciseId::GobletSquat)]);
        assert!(plan_day_progress(&history, &BTreeMap::new()).is_empty());
    }

    #[test]
    fn the_calendar_stops_at_the_month_boundary() {
        let history = TrainingHistory::from_records([
            simple(1, "2026-12-31", 9, ExerciseId::GobletSquat),
            simple(2, "2027-01-01", 9, ExerciseId::GobletSquat),
            simple(3, "2026-11-30", 9, ExerciseId::GobletSquat),
        ]);
        let december = month_calendar(&history, YearMonth::new(2026, 12), None, offset());
        assert_eq!(december.days.len(), 31);
        assert_eq!(december.day(date("2026-12-31")).unwrap().sessions, 1);
        assert_eq!(december.day(date("2027-01-01")), None);
        assert_eq!(december.total_sessions(), 1);

        let january = month_calendar(&history, YearMonth::new(2027, 1), None, offset());
        assert_eq!(january.days.len(), 31);
        assert_eq!(january.day(date("2027-01-01")).unwrap().sessions, 1);
        assert_eq!(january.total_sessions(), 1);

        let november = month_calendar(&history, YearMonth::new(2026, 11), None, offset());
        assert_eq!(november.days.len(), 30);
        assert_eq!(november.total_sessions(), 1);
    }

    #[test]
    fn the_calendar_counts_sessions_per_day_with_a_gentle_intensity_scale() {
        let history = TrainingHistory::from_records([
            // Two exercises of the same training day: one session.
            simple(1, "2026-12-01", 9, ExerciseId::GobletSquat),
            simple(1, "2026-12-01", 9, ExerciseId::BicepsCurl),
            // Two distinct sessions on the same day.
            simple(2, "2026-12-02", 9, ExerciseId::GobletSquat),
            simple(3, "2026-12-02", 18, ExerciseId::GobletSquat),
            // Three sessions.
            simple(4, "2026-12-03", 8, ExerciseId::GobletSquat),
            simple(5, "2026-12-03", 12, ExerciseId::GobletSquat),
            simple(6, "2026-12-03", 18, ExerciseId::GobletSquat),
        ]);
        let calendar = month_calendar(&history, YearMonth::new(2026, 12), None, offset());
        assert_eq!(calendar.day(date("2026-12-01")).unwrap().sessions, 1);
        assert_eq!(
            calendar.day(date("2026-12-01")).unwrap().level,
            INTENSITY_LIGHT
        );
        assert_eq!(calendar.day(date("2026-12-02")).unwrap().sessions, 2);
        assert_eq!(
            calendar.day(date("2026-12-02")).unwrap().level,
            INTENSITY_MEDIUM
        );
        assert_eq!(calendar.day(date("2026-12-03")).unwrap().sessions, 3);
        assert_eq!(
            calendar.day(date("2026-12-03")).unwrap().level,
            INTENSITY_STRONG
        );
        assert_eq!(calendar.day(date("2026-12-04")).unwrap().sessions, 0);
        assert_eq!(
            calendar.day(date("2026-12-04")).unwrap().level,
            INTENSITY_NONE
        );
        assert_eq!(intensity_level(7), INTENSITY_STRONG);
    }

    #[test]
    fn the_calendar_honours_the_exercise_filter_only() {
        let history = TrainingHistory::from_records([
            simple(1, "2026-12-01", 9, ExerciseId::GobletSquat),
            simple(2, "2026-12-01", 10, ExerciseId::BicepsCurl),
        ]);
        let all = month_calendar(&history, YearMonth::new(2026, 12), None, offset());
        assert_eq!(all.day(date("2026-12-01")).unwrap().sessions, 2);
        let curls = month_calendar(
            &history,
            YearMonth::new(2026, 12),
            Some(ExerciseId::BicepsCurl),
            offset(),
        );
        assert_eq!(curls.day(date("2026-12-01")).unwrap().sessions, 1);
    }

    #[test]
    fn months_shift_across_year_boundaries_and_know_their_grid_offset() {
        assert_eq!(YearMonth::new(2026, 12).shift(1), YearMonth::new(2027, 1));
        assert_eq!(YearMonth::new(2027, 1).shift(-1), YearMonth::new(2026, 12));
        assert_eq!(YearMonth::new(2026, 13), YearMonth::new(2027, 1));
        assert_eq!(YearMonth::new(2026, 12).label_zh(), "2026 年 12 月");

        let leap = YearMonth::new(2028, 2);
        assert_eq!(leap.days_in_month(), 29);
        // 2026-12-01 is a Tuesday, so a Monday-first grid has one blank.
        assert_eq!(YearMonth::new(2026, 12).leading_blanks(), 1);
        assert_eq!(YearMonth::of(date("2026-12-10")), YearMonth::new(2026, 12));
    }

    #[test]
    fn clicking_a_calendar_day_toggles_it_and_filters_that_day() {
        let mut filter = HistoryFilter::default();
        let day = date("2026-12-10");
        filter.toggle_day(day);
        assert_eq!(filter.day, Some(day));
        filter.toggle_day(day);
        assert_eq!(filter.day, None, "clicking the same day clears it");
    }

    #[test]
    fn a_thousand_records_build_a_single_page_of_fifty_training_days() {
        let records: Vec<TrainingRecord> = (1..=1000)
            .map(|index| {
                let timestamp = unix("2026-01-01", 9, 0) + i64::try_from(index).unwrap() * 60;
                TrainingRecord::new(
                    index,
                    timestamp,
                    timestamp + 600,
                    ExerciseId::GobletSquat,
                    None,
                    RecordMode::Assessed,
                    3,
                    vec![metrics(10), metrics(10), metrics(10)],
                )
                .expect("one record")
            })
            .collect();
        let history = TrainingHistory::from_records(records);
        let filtered = filtered_records(
            &history,
            &HistoryFilter {
                range: TimeRange::All,
                ..Default::default()
            },
            date("2026-12-10"),
            offset(),
        );
        assert_eq!(filtered.len(), 1000, "unbounded history keeps every record");

        let first = page_records(&filtered, 0, PAGE_SESSION_GROUPS);
        assert_eq!(first.total_groups, 1000);
        assert_eq!(first.total_records, 1000);
        assert_eq!(first.page_count, 20);
        assert_eq!(first.groups().len(), PAGE_SESSION_GROUPS);
        assert_eq!(first.rendered_records(), PAGE_SESSION_GROUPS);
        assert_eq!(first.groups()[0].session_group, 1000, "newest first");
        assert!(!first.has_previous());
        assert!(first.has_next());

        let last = page_records(&filtered, 19, PAGE_SESSION_GROUPS);
        assert_eq!(last.page, 19);
        assert_eq!(last.groups().len(), 50);
        assert!(last.has_previous());
        assert!(!last.has_next());

        let clamped = page_records(&filtered, 999, PAGE_SESSION_GROUPS);
        assert_eq!(clamped.page, 19, "an out-of-range page clamps to the last");
    }

    #[test]
    fn paging_is_by_training_day_not_by_record_and_keeps_multi_exercise_days_together() {
        let mut records = Vec::new();
        for group in 1..=500u64 {
            let timestamp = unix("2026-01-01", 9, 0) + i64::try_from(group).unwrap() * 3600;
            for exercise in [ExerciseId::GobletSquat, ExerciseId::BicepsCurl] {
                records.push(
                    TrainingRecord::new(
                        group,
                        timestamp,
                        timestamp + 300,
                        exercise,
                        None,
                        RecordMode::Assessed,
                        1,
                        vec![metrics(10)],
                    )
                    .expect("record"),
                );
            }
        }
        let history = TrainingHistory::from_records(records);
        let filtered = filtered_records(
            &history,
            &HistoryFilter {
                range: TimeRange::All,
                ..Default::default()
            },
            date("2026-12-10"),
            offset(),
        );
        let page = page_records(&filtered, 0, PAGE_SESSION_GROUPS);
        assert_eq!(page.total_groups, 500);
        assert_eq!(page.total_records, 1000);
        assert_eq!(page.page_count, 10);
        assert_eq!(page.groups().len(), PAGE_SESSION_GROUPS);
        assert_eq!(page.rendered_records(), 100);
        assert!(
            page.groups().iter().all(|group| group.records.len() == 2),
            "both exercises of one training day share the same page"
        );
    }

    #[test]
    fn the_last_partial_page_and_an_empty_page_are_both_safe() {
        let records: Vec<TrainingRecord> = (1..=1005u64)
            .map(|group| {
                let timestamp = unix("2026-01-01", 9, 0) + i64::try_from(group).unwrap() * 60;
                TrainingRecord::new(
                    group,
                    timestamp,
                    timestamp + 60,
                    ExerciseId::GobletSquat,
                    None,
                    RecordMode::Assessed,
                    1,
                    vec![metrics(10)],
                )
                .expect("record")
            })
            .collect();
        let history = TrainingHistory::from_records(records);
        let filtered = filtered_records(
            &history,
            &HistoryFilter {
                range: TimeRange::All,
                ..Default::default()
            },
            date("2026-12-10"),
            offset(),
        );
        let last = page_records(&filtered, 20, PAGE_SESSION_GROUPS);
        assert_eq!(last.page_count, 21);
        assert_eq!(last.groups().len(), 5);

        let empty = page_records(&[], 3, PAGE_SESSION_GROUPS);
        assert_eq!(empty.page, 0);
        assert_eq!(empty.page_count, 1);
        assert_eq!(empty.total_groups, 0);
        assert!(empty.groups().is_empty());
        assert!(!empty.has_next());
    }

    #[test]
    fn a_multi_exercise_day_keeps_its_plan_tag_and_orders_actions_by_start() {
        let plan = PlanSnapshot::new("plan", "入门稳态", 1);
        let history = TrainingHistory::from_records([
            record(
                5,
                "2026-12-10",
                10,
                ExerciseId::BicepsCurl,
                RecordMode::Assessed,
                2,
                2,
                10,
                Some(plan.clone()),
                600,
            ),
            record(
                5,
                "2026-12-10",
                9,
                ExerciseId::GobletSquat,
                RecordMode::Assessed,
                3,
                2,
                10,
                Some(plan),
                600,
            ),
        ]);
        let filtered = filtered_records(
            &history,
            &HistoryFilter::default(),
            date("2026-12-10"),
            offset(),
        );
        let page = page_records(&filtered, 0, PAGE_SESSION_GROUPS);
        let group = &page.groups()[0];
        assert_eq!(group.session_group, 5);
        assert_eq!(group.records.len(), 2);
        assert_eq!(group.records[0].exercise_id(), ExerciseId::GobletSquat);
        assert_eq!(group.records[1].exercise_id(), ExerciseId::BicepsCurl);
        assert_eq!(group.plan_label().unwrap(), "入门稳态 · 第 2 天");
        assert_eq!(
            SessionGroupView::record_sets_label(group.records[0]),
            "2/3 组 · 有效 20 次"
        );
        // #45 folding: the group reads as one training day and counts once.
        assert_eq!(group.folded_label(), "2 个动作 · 共 4 组");
        assert_eq!(page.total_groups, 1);
        assert_eq!(page.total_records, 2);
        let stats = summarize(&filtered);
        assert_eq!(stats.sessions, 1, "会话数按组计一次");
    }

    #[test]
    fn a_demo_only_card_uses_completed_not_effective_reps() {
        let record = record(
            1,
            "2026-12-10",
            9,
            ExerciseId::GobletSquat,
            RecordMode::DemoOnly,
            3,
            2,
            12,
            None,
            600,
        );
        assert_eq!(
            SessionGroupView::record_sets_label(&record),
            "2/3 组 · 完成 24 次"
        );
        assert_eq!(mode_label(RecordMode::Assessed), "姿态评估");
        assert_eq!(mode_label(RecordMode::DemoOnly), "无识别伴练");
    }

    #[test]
    fn timestamps_are_rendered_in_the_injected_offset() {
        let timestamp = unix("2026-12-10", 9, 5);
        assert_eq!(format_timestamp(timestamp, offset()), "2026-12-10 09:05");
        assert_eq!(feel_label(None), "未标记体感");
        assert_eq!(feel_label(Some(Feel::Hard)), "略吃力");
    }

    #[test]
    fn custom_names_flow_through_the_filter_and_record_detail() {
        let id = ExerciseId::custom("demo_move").unwrap();
        let custom_record = record(
            1,
            "2026-12-10",
            9,
            id,
            RecordMode::DemoOnly,
            3,
            2,
            12,
            None,
            300,
        );
        let detail = record_detail_for(&custom_record, "我的示范动作".to_string());
        assert_eq!(detail.exercise_name, "我的示范动作");
        assert!(!detail.has_metrics);
        assert!(detail.demo_note.is_some());
        assert!(detail.sets.iter().all(|set| !set.has_metrics));
        let filter = HistoryFilter {
            range: TimeRange::Last30,
            exercise: Some(id),
            day: None,
        };
        let label = filter_label_with(&filter, |exercise| {
            if exercise == id {
                "我的示范动作".to_string()
            } else {
                exercise.spec().name_zh.to_string()
            }
        });
        assert!(label.contains("我的示范动作"), "{label}");
        // The built-in-only helpers remain unchanged.
        let builtin_record = record(
            2,
            "2026-12-10",
            10,
            ExerciseId::GobletSquat,
            RecordMode::Assessed,
            3,
            3,
            10,
            None,
            300,
        );
        assert_eq!(
            record_detail(&builtin_record).exercise_name,
            "哑铃高脚杯深蹲"
        );
    }

    #[test]
    fn the_trend_empty_state_distinguishes_no_data_from_demo_only() {
        let spec = ExerciseId::GobletSquat.spec();
        let empty = TrainingHistory::new().exercise_trend(spec);
        assert_eq!(trend_empty_copy(&empty), Some(TREND_NO_ASSESSED_COPY));

        let mut demo_history = TrainingHistory::new();
        demo_history.push(record(
            1,
            "2026-12-10",
            9,
            ExerciseId::GobletSquat,
            RecordMode::DemoOnly,
            3,
            2,
            10,
            None,
            600,
        ));
        let demo_trend = demo_history.exercise_trend(spec);
        assert_eq!(trend_empty_copy(&demo_trend), Some(TREND_DEMO_ONLY_COPY));
        assert_eq!(demo_trend.demo_only_sessions, 1);

        let assessed_history =
            TrainingHistory::from_records([simple(2, "2026-12-09", 9, ExerciseId::GobletSquat)]);
        assert_eq!(
            trend_empty_copy(&assessed_history.exercise_trend(spec)),
            None
        );
        assert_eq!(percent_label(0.7), "70%");
        assert_eq!(percent_label(0.0), "0%");
    }

    fn detailed_record(
        exercise: ExerciseId,
        mode: RecordMode,
        sets: Vec<SetMetrics>,
    ) -> TrainingRecord {
        TrainingRecord::new(
            1,
            unix("2026-12-10", 9, 0),
            unix("2026-12-10", 9, 0) + 600,
            exercise,
            None,
            mode,
            3,
            sets,
        )
        .expect("at least one set")
    }

    fn goblet_set(depth: f32, knee: f32, fast: f32) -> SetMetrics {
        SetMetrics {
            target_reps: 10,
            reps: 10,
            values: [depth, knee, fast],
            average_phase_seconds: [2.0, 1.2],
        }
    }

    #[test]
    fn the_record_detail_lists_each_set_and_matches_the_session_trend() {
        let record = detailed_record(
            ExerciseId::GobletSquat,
            RecordMode::Assessed,
            vec![
                goblet_set(0.4, 0.5, 0.5),
                goblet_set(0.6, 0.3, 0.3),
                goblet_set(0.9, 0.0, 0.0),
            ],
        );
        let detail = record_detail(&record);

        assert!(detail.has_metrics);
        assert_eq!(detail.exercise_name, "哑铃高脚杯深蹲");
        assert_eq!(detail.sets.len(), 3);
        assert_eq!(detail.sets[0].set_number, 1);
        assert_eq!(detail.sets[0].target_reps, 10);
        assert_eq!(detail.sets[0].reps, 10);
        assert_eq!(
            detail.sets[0].metrics_label,
            "下蹲深度 40% · 膝盖方向 50% · 下 / 上节奏 50%"
        );
        assert!(detail.sets[0].advice.contains("第 1 组"));
        assert!(
            detail.sets[1].advice.starts_with("下蹲深度") && detail.sets[1].advice.contains("更顺"),
            "{}",
            detail.sets[1].advice
        );
        assert_eq!(
            detail.metric_trend_lines,
            vec![
                "下蹲深度：逐步更充分 ↑".to_string(),
                "膝盖方向：向内靠拢的倾向在减少 ↑".to_string(),
                "下 / 上节奏：下放偏快的情况在减少 ↑".to_string(),
            ]
        );
        assert_eq!(detail.session_advice, raiden_history::session_advice(3, 3));
        assert_eq!(detail.demo_note, None);
    }

    #[test]
    fn a_nearly_unchanged_set_is_described_as_the_same_rhythm() {
        let record = detailed_record(
            ExerciseId::GobletSquat,
            RecordMode::Assessed,
            vec![
                goblet_set(0.70, 0.20, 0.20),
                goblet_set(0.701, 0.199, 0.199),
            ],
        );
        let detail = record_detail(&record);
        assert_eq!(
            detail.sets[1].advice,
            "和上一组差不多，保持现在的节奏就好。"
        );
        assert!(
            detail
                .metric_trend_lines
                .iter()
                .all(|line| line.contains("整体比较稳定")),
            "{:?}",
            detail.metric_trend_lines
        );
    }

    #[test]
    fn a_single_set_drill_down_says_there_is_not_enough_to_compare() {
        let record = detailed_record(
            ExerciseId::GobletSquat,
            RecordMode::Assessed,
            vec![goblet_set(0.8, 0.0, 0.0)],
        );
        let detail = record_detail(&record);
        assert_eq!(detail.sets.len(), 1);
        assert!(
            detail
                .metric_trend_lines
                .iter()
                .all(|line| line.contains("数据还少") || line.contains("组数还少")),
            "{:?}",
            detail.metric_trend_lines
        );
    }

    #[test]
    fn a_demo_only_drill_down_has_no_invented_metrics() {
        let record = detailed_record(
            ExerciseId::GobletSquat,
            RecordMode::DemoOnly,
            vec![goblet_set(0.9, 0.8, 0.7), goblet_set(0.9, 0.8, 0.7)],
        );
        let detail = record_detail(&record);

        assert!(!detail.has_metrics);
        assert!(detail.metric_trend_lines.is_empty());
        assert_eq!(detail.demo_note, Some(RECORD_DEMO_ONLY_NOTE));
        assert!(
            detail
                .sets
                .iter()
                .all(|set| !set.has_metrics && set.metrics_label.is_empty())
        );
        assert!(detail.session_advice.contains("无识别伴练"));
    }

    #[test]
    fn page_copy_avoids_absolute_medical_and_streak_wording() {
        let banned = [
            "标准",
            "错误",
            "不达标",
            "诊断",
            "治疗",
            "处方",
            "断签",
            "惩罚",
            "落后",
        ];
        let mut texts = vec![
            EMPTY_HISTORY_COPY.to_string(),
            EMPTY_FILTER_COPY.to_string(),
            DEMO_ONLY_NOTE.to_string(),
            PLAN_PROGRESS_HINT.to_string(),
            CALENDAR_HINT.to_string(),
            COMPLETION_HINT.to_string(),
            TREND_SELECT_HINT.to_string(),
            TREND_NO_ASSESSED_COPY.to_string(),
            TREND_DEMO_ONLY_COPY.to_string(),
            TREND_WINDOW_HINT.to_string(),
            RECORD_DEMO_ONLY_NOTE.to_string(),
            RECORD_SELECT_HINT.to_string(),
            RECORD_DELETE_HINT.to_string(),
            DELETE_CONFIRM_TITLE.to_string(),
            DELETE_CONFIRM_HINT.to_string(),
            DELETE_SINGLE_MESSAGE.to_string(),
            delete_filtered_message(3),
            delete_done(3),
            delete_write_failed(3),
            DELETE_MISSING.to_string(),
            RECORD_MISSING.to_string(),
            FEEL_SAVED.to_string(),
            FEEL_WRITE_FAILED.to_string(),
            NOTE_SAVED.to_string(),
            NOTE_WRITE_FAILED.to_string(),
            NOTE_HINT.to_string(),
            EDIT_RECORD_MISSING.to_string(),
            EXPORT_FAILED_PREFIX.to_string(),
            format_duration(42),
            format_duration(600),
            format_duration(5400),
            feel_label(None).to_string(),
            mode_label(RecordMode::Assessed).to_string(),
            mode_label(RecordMode::DemoOnly).to_string(),
            plan_label(&PlanSnapshot::new("p", "入门稳态", 0)),
        ];
        texts.extend(TimeRange::ALL.map(|range| range.label_zh().to_string()));
        let detail = record_detail(&detailed_record(
            ExerciseId::GobletSquat,
            RecordMode::Assessed,
            vec![goblet_set(0.4, 0.5, 0.5), goblet_set(0.6, 0.3, 0.3)],
        ));
        texts.extend(detail.metric_trend_lines);
        texts.push(detail.session_advice);
        texts.extend(detail.sets.into_iter().map(|set| set.advice));
        texts.push(RECORD_DEMO_ONLY_NOTE.to_string());
        let filter = HistoryFilter {
            range: TimeRange::Last7,
            exercise: Some(ExerciseId::GobletSquat),
            day: Some(date("2026-12-10")),
        };
        texts.push(filter_label(&filter));
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains {word}");
            }
        }
    }
}

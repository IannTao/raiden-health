//! Pure rolling training history and three-metric trend rules.
//!
//! This crate has no UI, file-system, clock or Bevy dependency: callers pass a
//! finished-at timestamp in Unix seconds and the per-set metrics they already
//! computed. `raiden-store` only serializes [`TrainingHistory`]; the 30-record
//! ring contract, eviction rule and trend aggregation all live here so they can
//! be tested without a window or a temporary directory.
//!
//! Issue #22 up-move: this crate no longer depends on `raiden-squat`. It
//! consumes the generic `raiden_exercise::SetSummary` (exactly three metric
//! values in [`ExerciseSpec::metrics`](raiden_exercise::ExerciseSpec::metrics)
//! order) and reads each metric's helpful direction from the exercise spec,
//! so trends are data-driven instead of hard-coded squat fields. The goblet
//! squat keeps its exact pre-refactor values and wording: depth-sufficient
//! ratio (higher is better), knee-inward tendency ratio and fast-descent
//! ratio (both lower is better), plus mean lowering/raising seconds.
//!
//! Trends compare the mean of the older half of a series with the mean of the
//! newer half. A difference smaller than [`TREND_EPSILON`] is reported as
//! stable so ordinary frame-to-frame noise never turns into a "trend".
//!
//! Scope note: the 30-record ring and the v1 `history.json` field names are
//! unchanged in #22; cancelling the cap and the v2 schema are issue #23.

use raiden_exercise::{ExerciseSpec, SetSummary};

/// Maximum number of records kept on disk and in memory.
pub const HISTORY_CAPACITY: usize = 30;

/// Ratio change smaller than this is reported as stable.
pub const TREND_EPSILON: f32 = 0.05;

/// Metrics captured for one finished set, in generic exercise form.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SetMetrics {
    /// Counted effective reps.
    pub reps: u8,
    /// Exactly three headline metric values in
    /// [`ExerciseSpec::metrics`](raiden_exercise::ExerciseSpec::metrics)
    /// order. For the goblet squat these are the depth-sufficient ratio,
    /// knee-inward tendency ratio and fast-descent ratio, each in
    /// `0.0..=1.0`; helpful direction comes from the spec, not from here.
    pub values: [f32; 3],
    /// Mean phase durations in seconds: `[lowering, raising]` for the
    /// goblet squat (see `raiden_exercise::SetSummary`).
    pub average_phase_seconds: [f32; 2],
}

impl SetMetrics {
    /// Derives the stored metrics from a generic analyzer summary without
    /// changing any decision.
    pub fn from_summary(summary: &SetSummary) -> Self {
        Self {
            reps: summary.reps,
            values: summary.metrics.map(|metric| metric.value),
            average_phase_seconds: summary.average_phase_seconds,
        }
        .sanitized()
    }

    /// Clamps hand-edited or corrupted values into the documented ranges.
    pub fn sanitized(self) -> Self {
        Self {
            reps: self.reps.min(99),
            values: self.values.map(clamp_ratio),
            average_phase_seconds: self.average_phase_seconds.map(clamp_seconds),
        }
    }

    fn blend(self, other: Self) -> Self {
        let mut values = [0.0f32; 3];
        for index in 0..3 {
            values[index] = self.values[index] + other.values[index];
        }
        let mut phases = [0.0f32; 2];
        for index in 0..2 {
            phases[index] = self.average_phase_seconds[index] + other.average_phase_seconds[index];
        }
        Self {
            reps: self.reps.saturating_add(other.reps),
            values,
            average_phase_seconds: phases,
        }
    }

    fn divided_by(self, count: f32) -> Self {
        Self {
            reps: self.reps,
            values: self.values.map(|value| value / count),
            average_phase_seconds: self.average_phase_seconds.map(|value| value / count),
        }
        .sanitized()
    }
}

/// One finished training session.
#[derive(Debug, Clone, PartialEq)]
pub struct TrainingRecord {
    finished_at_unix_seconds: i64,
    completed_sets: u8,
    total_sets: u8,
    target_reps: u8,
    sets: Vec<SetMetrics>,
}

impl TrainingRecord {
    /// Builds a record, or `None` when no set was completed. Fewer than
    /// `completed_sets` metric entries are ignored so a malformed file can
    /// never claim more sets than it has data for.
    pub fn new(
        finished_at_unix_seconds: i64,
        completed_sets: u8,
        total_sets: u8,
        target_reps: u8,
        sets: Vec<SetMetrics>,
    ) -> Option<Self> {
        let total_sets = total_sets.clamp(1, 12);
        let completed_sets = completed_sets.min(total_sets).min(sets.len() as u8);
        if completed_sets == 0 {
            return None;
        }
        Some(Self {
            finished_at_unix_seconds,
            completed_sets,
            total_sets,
            target_reps: target_reps.clamp(1, 99),
            sets: sets
                .into_iter()
                .take(usize::from(completed_sets))
                .map(SetMetrics::sanitized)
                .collect(),
        })
    }

    /// Builds a record from the analyzer summaries of one session.
    pub fn from_summaries(
        finished_at_unix_seconds: i64,
        total_sets: u8,
        target_reps: u8,
        summaries: &[SetSummary],
    ) -> Option<Self> {
        let sets = summaries.iter().map(SetMetrics::from_summary).collect();
        Self::new(
            finished_at_unix_seconds,
            summaries.len().min(u8::MAX as usize) as u8,
            total_sets,
            target_reps,
            sets,
        )
    }

    /// Unix timestamp of the moment the summary page was produced.
    pub fn finished_at_unix_seconds(&self) -> i64 {
        self.finished_at_unix_seconds
    }

    /// Sets that were actually finished.
    pub fn completed_sets(&self) -> u8 {
        self.completed_sets
    }

    /// Target set count for that session (normally 3).
    pub fn total_sets(&self) -> u8 {
        self.total_sets
    }

    /// Target reps per set for that session.
    pub fn target_reps(&self) -> u8 {
        self.target_reps
    }

    /// Per-set metrics, in set order.
    pub fn sets(&self) -> &[SetMetrics] {
        &self.sets
    }

    /// One equal-weight point for this session, used by the history trend.
    pub fn aggregate(&self) -> SetMetrics {
        let mut sum = SetMetrics::default();
        for set in &self.sets {
            sum = sum.blend(*set);
        }
        sum.divided_by(self.sets.len().max(1) as f32)
    }

    /// Trend across this session's sets, with helpful directions read from
    /// `spec` (the goblet squat spec in the current single-exercise flow).
    pub fn trend(&self, spec: &ExerciseSpec) -> TrendReport {
        let series: Vec<SetMetrics> = self.sets.clone();
        TrendReport::from_sets(&series, spec)
    }

    /// Total counted effective reps across the session.
    pub fn total_reps(&self) -> u32 {
        self.sets.iter().map(|set| u32::from(set.reps)).sum()
    }

    /// The `2/3 组` label shared by the summary page and history rows.
    pub fn sets_label(&self) -> String {
        format!("{}/{} 组", self.completed_sets, self.total_sets)
    }
}

/// A rolling window of the most recent [`HISTORY_CAPACITY`] sessions.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrainingHistory {
    records: VecDeque<TrainingRecord>,
}

use std::collections::VecDeque;

impl TrainingHistory {
    /// Empty history.
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuilds a history from persisted records. Records are ordered by their
    /// finished-at timestamp and only the newest [`HISTORY_CAPACITY`] survive.
    pub fn from_records(records: impl IntoIterator<Item = TrainingRecord>) -> Self {
        let mut records: Vec<_> = records
            .into_iter()
            .filter(|record| record.completed_sets() > 0)
            .collect();
        records.sort_by_key(TrainingRecord::finished_at_unix_seconds);
        let mut history = Self::new();
        for record in records {
            history.push(record);
        }
        history
    }

    /// Appends a record and evicts the oldest when the window is full.
    ///
    /// A record with zero completed sets is rejected and returns `false`; this
    /// is the single guard that keeps a first-set abort out of the trend.
    pub fn push(&mut self, record: TrainingRecord) -> bool {
        if record.completed_sets() == 0 {
            return false;
        }
        while self.records.len() >= HISTORY_CAPACITY {
            self.records.pop_front();
        }
        self.records.push_back(record);
        true
    }

    /// Oldest-to-newest records.
    pub fn records(&self) -> impl DoubleEndedIterator<Item = &TrainingRecord> + ExactSizeIterator {
        self.records.iter()
    }

    /// Newest first, as shown on the home screen.
    pub fn newest_first(&self) -> impl Iterator<Item = &TrainingRecord> {
        self.records.iter().rev()
    }

    /// Most recent record.
    pub fn latest(&self) -> Option<&TrainingRecord> {
        self.records.back()
    }

    /// Number of stored sessions (`0..=HISTORY_CAPACITY`).
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether nothing has been stored yet.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Aggregate averages and trends over the whole window, with helpful
    /// directions read from `spec`.
    pub fn summary(&self, spec: &ExerciseSpec) -> HistorySummary {
        let aggregates: Vec<SetMetrics> =
            self.records.iter().map(TrainingRecord::aggregate).collect();
        let mut totals = SetMetrics::default();
        for aggregate in &aggregates {
            totals = totals.blend(*aggregate);
        }
        let count = aggregates.len().max(1);
        let averages = totals.divided_by(count as f32);
        HistorySummary {
            sessions: self.records.len(),
            completed_sets: self
                .records
                .iter()
                .map(|record| u32::from(record.completed_sets()))
                .sum(),
            averages,
            trends: TrendReport::from_aggregates(&aggregates, spec),
        }
    }
}

/// Averages and trend directions for the rolling window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HistorySummary {
    /// Number of sessions included.
    pub sessions: usize,
    /// Total completed sets across those sessions.
    pub completed_sets: u32,
    /// Equal-weight session averages.
    pub averages: SetMetrics,
    /// Direction of each of the three metrics across the window.
    pub trends: TrendReport,
}

/// Direction of one metric.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Trend {
    /// Fewer than two points, so no comparison is possible.
    #[default]
    Insufficient,
    /// Moving in the helpful direction.
    Improving,
    /// Change is inside the noise threshold.
    Stable,
    /// Moving away from the helpful direction.
    Slipping,
}

impl Trend {
    /// Short arrow used next to a metric label.
    pub const fn arrow(self) -> &'static str {
        match self {
            Self::Insufficient => "–",
            Self::Improving => "↑",
            Self::Stable => "→",
            Self::Slipping => "↓",
        }
    }
}

/// Directions of the three tracked metrics, in
/// [`ExerciseSpec::metrics`](raiden_exercise::ExerciseSpec::metrics) order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrendReport {
    pub trends: [Trend; 3],
}

impl TrendReport {
    /// Direction per metric, with the helpful direction of each metric read
    /// from `spec` — flipping a direction in the spec flips the verdict,
    /// which is what makes the trend generic instead of squat-shaped.
    pub fn from_sets(sets: &[SetMetrics], spec: &ExerciseSpec) -> Self {
        let mut trends = [Trend::Insufficient; 3];
        for (index, metric) in spec.metrics.iter().enumerate() {
            let series: Vec<f32> = sets.iter().map(|set| set.values[index]).collect();
            trends[index] = direction(&series, metric.direction.higher_is_better());
        }
        Self { trends }
    }

    /// Direction per session across the rolling history window.
    pub fn from_aggregates(aggregates: &[SetMetrics], spec: &ExerciseSpec) -> Self {
        Self::from_sets(aggregates, spec)
    }

    /// One short Chinese line for metric `index` of `spec`:
    /// `"{metric name}：{spec trend phrase}"`. For the goblet squat this
    /// reproduces the exact pre-refactor lines.
    pub fn text_for(self, spec: &ExerciseSpec, index: usize) -> String {
        let metric = &spec.metrics[index];
        let suffix = match self.trends[index] {
            Trend::Insufficient => metric.trend.insufficient,
            Trend::Improving => metric.trend.improving,
            Trend::Stable => metric.trend.stable,
            Trend::Slipping => metric.trend.slipping,
        };
        format!("{}：{}", metric.name, suffix)
    }

    /// Goblet-squat depth line. Kept so existing goblet screens/tests keep
    /// their exact wording; generic callers should use
    /// [`Self::text_for`] with the exercise spec.
    pub fn depth_text(self) -> String {
        self.text_for(&raiden_exercise::GOBLET_SQUAT_SPEC, 0)
    }

    /// Goblet-squat knee-direction line (see [`Self::depth_text`]).
    pub fn knee_text(self) -> String {
        self.text_for(&raiden_exercise::GOBLET_SQUAT_SPEC, 1)
    }

    /// Goblet-squat tempo line (see [`Self::depth_text`]).
    pub fn tempo_text(self) -> String {
        self.text_for(&raiden_exercise::GOBLET_SQUAT_SPEC, 2)
    }
}

/// Short gentle advice shown under the three trend lines.
pub fn session_advice(completed_sets: u8, total_sets: u8) -> String {
    if completed_sets >= total_sets {
        format!(
            "这次完成了全部 {total_sets} 组，保持了完整练习。下次训练前留一点恢复时间，按自己的状态继续就好。"
        )
    } else {
        format!(
            "这次完成了 {completed_sets} / {total_sets} 组，已经是有效的练习。下次可以从当前节奏继续，不必勉强补完。"
        )
    }
}

/// One-line history summary used by the home entry.
pub fn history_entry_line(summary: &HistorySummary) -> String {
    if summary.sessions == 0 {
        return "还没有训练记录；完成至少 1 组后会自动保存在这里。".to_string();
    }
    format!(
        "最近 {} 次 · 下蹲比较充分 {:.0}% · 膝盖向内靠拢倾向 {:.0}% · 下放偏快 {:.0}%",
        summary.sessions,
        summary.averages.values[0] * 100.0,
        summary.averages.values[1] * 100.0,
        summary.averages.values[2] * 100.0
    )
}

fn direction(series: &[f32], higher_is_better: bool) -> Trend {
    if series.len() < 2 {
        return Trend::Insufficient;
    }
    let split = series.len() / 2;
    let older = mean(&series[..split]);
    let newer = mean(&series[split..]);
    let delta = if higher_is_better {
        newer - older
    } else {
        older - newer
    };
    if delta >= TREND_EPSILON {
        Trend::Improving
    } else if delta <= -TREND_EPSILON {
        Trend::Slipping
    } else {
        Trend::Stable
    }
}

fn mean(values: &[f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f32>() / values.len() as f32
}

fn clamp_ratio(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn clamp_seconds(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 600.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_exercise::{ExerciseId, MetricValue, SetEndReason};

    fn spec() -> &'static ExerciseSpec {
        ExerciseId::GobletSquat.spec()
    }

    fn metrics(depth: f32, knee: f32, fast: f32, descent: f32, ascent: f32) -> SetMetrics {
        SetMetrics {
            reps: 10,
            values: [depth, knee, fast],
            average_phase_seconds: [descent, ascent],
        }
    }

    fn record(timestamp: i64) -> TrainingRecord {
        TrainingRecord::new(
            timestamp,
            3,
            3,
            10,
            vec![
                metrics(0.6, 0.2, 0.1, 2.0, 1.2),
                metrics(0.7, 0.1, 0.1, 2.0, 1.2),
                metrics(0.8, 0.0, 0.0, 2.1, 1.2),
            ],
        )
        .unwrap()
    }

    fn summary(depth: f32, tendency: u8, fast: u8) -> SetSummary {
        SetSummary {
            exercise_id: ExerciseId::GobletSquat,
            reps: 10,
            target_reps: 10,
            reason: SetEndReason::TargetReached,
            attempts: 10,
            metrics: [
                MetricValue { value: depth },
                MetricValue {
                    value: f32::from(tendency) / 10.0,
                },
                MetricValue {
                    value: f32::from(fast) / 10.0,
                },
            ],
            average_phase_seconds: [1.8, 1.1],
            advice: [String::new(), String::new(), String::new()],
        }
    }

    #[test]
    fn set_metrics_are_derived_from_a_summary() {
        let metrics = SetMetrics::from_summary(&summary(0.8, 2, 3));
        assert_eq!(metrics.reps, 10);
        assert!((metrics.values[0] - 0.8).abs() < 1e-6);
        assert!((metrics.values[1] - 0.2).abs() < 1e-6);
        assert!((metrics.values[2] - 0.3).abs() < 1e-6);
        assert!((metrics.average_phase_seconds[0] - 1.8).abs() < 1e-6);
        assert!((metrics.average_phase_seconds[1] - 1.1).abs() < 1e-6);
    }

    #[test]
    fn zero_set_records_are_never_stored() {
        assert!(TrainingRecord::new(1, 0, 3, 10, Vec::new()).is_none());
        let history = TrainingHistory::new();
        assert_eq!(history.summary(spec()).sessions, 0);
        assert_eq!(history.len(), 0);
    }

    #[test]
    fn a_single_completed_set_is_stored_with_its_label() {
        let record = TrainingRecord::from_summaries(100, 3, 10, &[summary(0.6, 1, 2)]).unwrap();
        assert_eq!(record.sets_label(), "1/3 组");
        assert_eq!(record.total_reps(), 10);
        let mut history = TrainingHistory::new();
        assert!(history.push(record));
        assert_eq!(history.len(), 1);
        assert_eq!(history.latest().unwrap().sets_label(), "1/3 组");
    }

    #[test]
    fn the_ring_keeps_only_the_newest_thirty_records() {
        let mut history = TrainingHistory::new();
        for timestamp in 0..31 {
            assert!(history.push(record(timestamp)));
        }
        assert_eq!(history.len(), HISTORY_CAPACITY);
        assert_eq!(
            history.records().next().unwrap().finished_at_unix_seconds(),
            1,
            "the oldest record must be evicted first"
        );
        assert_eq!(history.latest().unwrap().finished_at_unix_seconds(), 30);
    }

    #[test]
    fn rebuilding_from_more_than_thirty_records_keeps_the_newest() {
        let records: Vec<_> = (0..31).map(record).collect();
        let history = TrainingHistory::from_records(records);
        assert_eq!(history.len(), 30);
        assert_eq!(
            history.records().next().unwrap().finished_at_unix_seconds(),
            1
        );
        assert_eq!(history.latest().unwrap().finished_at_unix_seconds(), 30);
    }

    #[test]
    fn records_are_ordered_by_timestamp_even_when_input_is_shuffled() {
        let history = TrainingHistory::from_records(vec![record(3), record(1), record(2)]);
        let timestamps: Vec<_> = history
            .records()
            .map(TrainingRecord::finished_at_unix_seconds)
            .collect();
        assert_eq!(timestamps, vec![1, 2, 3]);
    }

    #[test]
    fn session_trends_compare_the_older_and_newer_halves() {
        let record = TrainingRecord::new(
            1,
            3,
            3,
            10,
            vec![
                metrics(0.4, 0.5, 0.5, 1.0, 1.0),
                metrics(0.6, 0.3, 0.3, 1.4, 1.2),
                metrics(0.9, 0.0, 0.0, 2.0, 1.2),
            ],
        )
        .unwrap();
        assert_eq!(
            record.trend(spec()),
            TrendReport {
                trends: [Trend::Improving, Trend::Improving, Trend::Improving],
            }
        );
        assert_eq!(record.trend(spec()).depth_text(), "下蹲深度：逐步更充分 ↑");
        assert_eq!(
            record.trend(spec()).knee_text(),
            "膝盖方向：向内靠拢的倾向在减少 ↑"
        );
        assert_eq!(
            record.trend(spec()).tempo_text(),
            "下 / 上节奏：下放偏快的情况在减少 ↑"
        );
    }

    #[test]
    fn small_changes_are_reported_as_stable() {
        let record = TrainingRecord::new(
            1,
            2,
            3,
            10,
            vec![
                metrics(0.70, 0.20, 0.20, 2.0, 1.2),
                metrics(0.72, 0.19, 0.19, 2.0, 1.2),
            ],
        )
        .unwrap();
        assert_eq!(
            record.trend(spec()),
            TrendReport {
                trends: [Trend::Stable, Trend::Stable, Trend::Stable],
            }
        );
    }

    #[test]
    fn a_single_set_has_no_trend() {
        let record = TrainingRecord::from_summaries(1, 3, 10, &[summary(0.8, 0, 0)]).unwrap();
        assert_eq!(
            record.trend(spec()),
            TrendReport {
                trends: [
                    Trend::Insufficient,
                    Trend::Insufficient,
                    Trend::Insufficient
                ],
            }
        );
    }

    #[test]
    fn history_averages_and_trends_use_one_point_per_session() {
        let mut history = TrainingHistory::new();
        for (timestamp, depth, knee, fast) in
            [(1, 0.4, 0.5, 0.5), (2, 0.6, 0.3, 0.3), (3, 0.9, 0.0, 0.0)]
        {
            history.push(
                TrainingRecord::new(
                    timestamp,
                    3,
                    3,
                    10,
                    vec![
                        metrics(depth, knee, fast, 1.0, 1.0),
                        metrics(depth, knee, fast, 1.0, 1.0),
                        metrics(depth, knee, fast, 1.0, 1.0),
                    ],
                )
                .unwrap(),
            );
        }
        let summary = history.summary(spec());
        assert_eq!(summary.sessions, 3);
        assert_eq!(summary.completed_sets, 9);
        assert!((summary.averages.values[0] - 0.633_333_3).abs() < 1e-5);
        assert_eq!(
            summary.trends,
            TrendReport {
                trends: [Trend::Improving, Trend::Improving, Trend::Improving],
            }
        );
    }

    #[test]
    fn lost_or_unnamed_sets_are_ignored_in_the_record() {
        // Four summaries but only two claimed sets: the record trusts the
        // smaller number instead of inventing data.
        let record = TrainingRecord::from_summaries(
            5,
            3,
            10,
            &[summary(0.6, 0, 0), summary(0.7, 0, 0), summary(0.8, 0, 0)],
        )
        .unwrap();
        assert_eq!(record.completed_sets(), 3);
        let malformed =
            TrainingRecord::new(1, 3, 3, 10, vec![metrics(0.6, 0.0, 0.0, 1.0, 1.0)]).unwrap();
        assert_eq!(malformed.completed_sets(), 1);
    }

    #[test]
    fn corrupted_metric_values_are_clamped() {
        let metrics = SetMetrics {
            reps: 200,
            values: [f32::NAN, 2.0, -1.0],
            average_phase_seconds: [f32::INFINITY, -5.0],
        }
        .sanitized();
        assert_eq!(metrics.reps, 99);
        assert_eq!(metrics.values, [0.0, 1.0, 0.0]);
        assert_eq!(metrics.average_phase_seconds, [0.0, 0.0]);
    }

    #[test]
    fn every_public_sentence_avoids_absolute_and_medical_wording() {
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方"];
        let report = TrendReport {
            trends: [Trend::Slipping, Trend::Slipping, Trend::Slipping],
        };
        let texts = [
            report.depth_text(),
            report.knee_text(),
            report.tempo_text(),
            session_advice(1, 3),
            session_advice(3, 3),
            history_entry_line(&TrainingHistory::new().summary(spec())),
            history_entry_line(&TrainingHistory::from_records([record(1)]).summary(spec())),
        ];
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains banned word {word}");
            }
        }
    }

    #[test]
    fn a_thirty_record_window_recomputes_the_same_trend() {
        let records: Vec<_> = (0..30)
            .map(|index| {
                TrainingRecord::new(
                    1_000 + index,
                    3,
                    3,
                    10,
                    vec![
                        metrics(0.4 + index as f32 * 0.01, 0.4, 0.3, 1.8, 1.1),
                        metrics(0.5 + index as f32 * 0.01, 0.3, 0.2, 1.9, 1.1),
                    ],
                )
                .unwrap()
            })
            .collect();
        let first = TrainingHistory::from_records(records.clone());
        let second = TrainingHistory::from_records(first.records().cloned());
        assert_eq!(first, second);
        assert_eq!(first.summary(spec()), second.summary(spec()));
        assert_eq!(first.summary(spec()).trends.trends[0], Trend::Improving);
    }

    #[test]
    fn trend_direction_comes_from_the_spec_not_from_field_names() {
        // Same rising series: helpful under the goblet direction (higher is
        // better), harmful if a spec ever declared the metric lower-better.
        // This is the generic-consumption proof for #22.
        let sets = [
            metrics(0.4, 0.5, 0.5, 1.0, 1.0),
            metrics(0.9, 0.0, 0.0, 2.0, 1.2),
        ];
        let goblet = TrendReport::from_sets(&sets, spec());
        assert_eq!(goblet.trends[0], Trend::Improving);

        let mut flipped = *spec();
        flipped.metrics[0].direction = raiden_exercise::MetricDirection::LowerIsBetter;
        flipped.metrics[0].name = "下蹲深度（方向翻转示例）";
        let flipped_report = TrendReport::from_sets(&sets, &flipped);
        assert_eq!(flipped_report.trends[0], Trend::Slipping);
        assert!(
            flipped_report
                .text_for(&flipped, 0)
                .starts_with("下蹲深度（方向翻转示例）：")
        );
        // The built-in goblet spec is untouched by the flipped copy.
        assert_eq!(spec().metrics[0].name, "下蹲深度");
    }
}

//! Pure rolling training history and three-metric trend rules.
//!
//! This crate has no UI, file-system, clock or Bevy dependency: callers pass a
//! finished-at timestamp in Unix seconds and the per-set metrics they already
//! computed. `raiden-store` only serializes [`TrainingHistory`]; the 30-record
//! ring contract, eviction rule and trend aggregation all live here so they can
//! be tested without a window or a temporary directory.
//!
//! Three metrics are tracked across sets and sessions:
//!
//! 1. **下蹲深度** — fraction of counted reps whose depth was sufficient
//!    (`SetSummary::depth::sufficient_ratio`). Higher is better.
//! 2. **膝盖内扣** — fraction of counted reps with a knee-inward tendency.
//!    Lower is better.
//! 3. **下 / 上节奏** — fraction of counted reps whose descent was faster than
//!    1.2 s, plus the average descent/ascent seconds. Lower is better for the
//!    fast fraction.
//!
//! Trends compare the mean of the older half of a series with the mean of the
//! newer half. A difference smaller than [`TREND_EPSILON`] is reported as
//! stable so ordinary frame-to-frame noise never turns into a "trend".

use raiden_squat::SetSummary;

/// Maximum number of records kept on disk and in memory.
pub const HISTORY_CAPACITY: usize = 30;

/// Ratio change smaller than this is reported as stable.
pub const TREND_EPSILON: f32 = 0.05;

/// Metrics captured for one finished set.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SetMetrics {
    /// Counted effective reps.
    pub reps: u8,
    /// `sufficient / reps` in `0.0..=1.0`. Higher is better.
    pub depth_sufficient: f32,
    /// `tendency_reps / reps` in `0.0..=1.0`. Lower is better.
    pub knee_inward_tendency: f32,
    /// `fast_descent_reps / reps` in `0.0..=1.0`. Lower is better.
    pub fast_descent: f32,
    /// Mean lowering time, in seconds.
    pub average_descent_seconds: f32,
    /// Mean standing-up time, in seconds.
    pub average_ascent_seconds: f32,
}

impl SetMetrics {
    /// Derives the stored metrics from an analyzer summary without changing
    /// any decision.
    pub fn from_summary(summary: &SetSummary) -> Self {
        let ratio = |part: u8| {
            if summary.reps == 0 {
                0.0
            } else {
                f32::from(part) / f32::from(summary.reps)
            }
        };
        Self {
            reps: summary.reps,
            depth_sufficient: summary.depth.sufficient_ratio,
            knee_inward_tendency: ratio(summary.valgus.tendency_reps),
            fast_descent: ratio(summary.tempo.fast_descent_reps),
            average_descent_seconds: summary.tempo.average_descent.as_secs_f32(),
            average_ascent_seconds: summary.tempo.average_ascent.as_secs_f32(),
        }
        .sanitized()
    }

    /// Clamps hand-edited or corrupted values into the documented ranges.
    pub fn sanitized(self) -> Self {
        Self {
            reps: self.reps.min(99),
            depth_sufficient: clamp_ratio(self.depth_sufficient),
            knee_inward_tendency: clamp_ratio(self.knee_inward_tendency),
            fast_descent: clamp_ratio(self.fast_descent),
            average_descent_seconds: clamp_seconds(self.average_descent_seconds),
            average_ascent_seconds: clamp_seconds(self.average_ascent_seconds),
        }
    }

    fn blend(self, other: Self) -> Self {
        Self {
            reps: self.reps.saturating_add(other.reps),
            depth_sufficient: self.depth_sufficient + other.depth_sufficient,
            knee_inward_tendency: self.knee_inward_tendency + other.knee_inward_tendency,
            fast_descent: self.fast_descent + other.fast_descent,
            average_descent_seconds: self.average_descent_seconds + other.average_descent_seconds,
            average_ascent_seconds: self.average_ascent_seconds + other.average_ascent_seconds,
        }
    }

    fn divided_by(self, count: f32) -> Self {
        Self {
            reps: self.reps,
            depth_sufficient: self.depth_sufficient / count,
            knee_inward_tendency: self.knee_inward_tendency / count,
            fast_descent: self.fast_descent / count,
            average_descent_seconds: self.average_descent_seconds / count,
            average_ascent_seconds: self.average_ascent_seconds / count,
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

    /// Trend across this session's sets.
    pub fn trend(&self) -> TrendReport {
        let series: Vec<SetMetrics> = self.sets.clone();
        TrendReport::from_sets(&series)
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

    /// Aggregate averages and trends over the whole window.
    pub fn summary(&self) -> HistorySummary {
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
            trends: TrendReport::from_aggregates(&aggregates),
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

/// Directions of the three tracked metrics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrendReport {
    pub depth: Trend,
    pub knee: Trend,
    pub tempo: Trend,
}

impl TrendReport {
    /// Direction per set inside one session.
    pub fn from_sets(sets: &[SetMetrics]) -> Self {
        let depth: Vec<f32> = sets.iter().map(|set| set.depth_sufficient).collect();
        let knee: Vec<f32> = sets.iter().map(|set| set.knee_inward_tendency).collect();
        let tempo: Vec<f32> = sets.iter().map(|set| set.fast_descent).collect();
        Self {
            depth: direction(&depth, true),
            knee: direction(&knee, false),
            tempo: direction(&tempo, false),
        }
    }

    /// Direction per session across the rolling history window.
    pub fn from_aggregates(aggregates: &[SetMetrics]) -> Self {
        Self::from_sets(aggregates)
    }

    /// One short Chinese line for the depth metric.
    pub const fn depth_text(self) -> &'static str {
        match self.depth {
            Trend::Insufficient => "下蹲深度：组数还少，暂时看不出变化 –",
            Trend::Improving => "下蹲深度：逐步更充分 ↑",
            Trend::Stable => "下蹲深度：整体比较稳定 →",
            Trend::Slipping => "下蹲深度：略有回落，下次可以多留意 ↓",
        }
    }

    /// One short Chinese line for the knee-direction metric.
    pub const fn knee_text(self) -> &'static str {
        match self.knee {
            Trend::Insufficient => "膝盖方向：数据还少，暂时看不出变化 –",
            Trend::Improving => "膝盖方向：向内靠拢的倾向在减少 ↑",
            Trend::Stable => "膝盖方向：整体比较稳定 →",
            Trend::Slipping => "膝盖方向：向内靠拢的倾向略有增加，可以多留意 ↓",
        }
    }

    /// One short Chinese line for the tempo metric.
    pub const fn tempo_text(self) -> &'static str {
        match self.tempo {
            Trend::Insufficient => "下 / 上节奏：数据还少，暂时看不出变化 –",
            Trend::Improving => "下 / 上节奏：下放偏快的情况在减少 ↑",
            Trend::Stable => "下 / 上节奏：整体比较稳定 →",
            Trend::Slipping => "下 / 上节奏：下放偏快的情况略有增加，可以试着放慢 ↓",
        }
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
        summary.averages.depth_sufficient * 100.0,
        summary.averages.knee_inward_tendency * 100.0,
        summary.averages.fast_descent * 100.0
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
    use raiden_squat::{DepthSummary, SetEndReason, SetSummary, TempoSummary, ValgusSummary};

    fn metrics(depth: f32, knee: f32, fast: f32, descent: f32, ascent: f32) -> SetMetrics {
        SetMetrics {
            reps: 10,
            depth_sufficient: depth,
            knee_inward_tendency: knee,
            fast_descent: fast,
            average_descent_seconds: descent,
            average_ascent_seconds: ascent,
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
            reps: 10,
            target_reps: 10,
            reason: SetEndReason::TargetReached,
            depth: DepthSummary {
                reps: 10,
                sufficient: (depth * 10.0) as u8,
                partial: 0,
                shallow: 0,
                sufficient_ratio: depth,
            },
            valgus: ValgusSummary {
                reps: 10,
                tendency_reps: tendency,
                baseline_ratio: 0.85,
            },
            tempo: TempoSummary {
                reps: 10,
                fast_descent_reps: fast,
                average_descent: std::time::Duration::from_millis(1_800),
                average_ascent: std::time::Duration::from_millis(1_100),
            },
            advice: [String::new(), String::new(), String::new()],
        }
    }

    #[test]
    fn set_metrics_are_derived_from_a_summary() {
        let metrics = SetMetrics::from_summary(&summary(0.8, 2, 3));
        assert_eq!(metrics.reps, 10);
        assert!((metrics.depth_sufficient - 0.8).abs() < 1e-6);
        assert!((metrics.knee_inward_tendency - 0.2).abs() < 1e-6);
        assert!((metrics.fast_descent - 0.3).abs() < 1e-6);
        assert!((metrics.average_descent_seconds - 1.8).abs() < 1e-6);
        assert!((metrics.average_ascent_seconds - 1.1).abs() < 1e-6);
    }

    #[test]
    fn zero_set_records_are_never_stored() {
        assert!(TrainingRecord::new(1, 0, 3, 10, Vec::new()).is_none());
        let history = TrainingHistory::new();
        assert_eq!(history.summary().sessions, 0);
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
            record.trend(),
            TrendReport {
                depth: Trend::Improving,
                knee: Trend::Improving,
                tempo: Trend::Improving,
            }
        );
        assert_eq!(record.trend().depth_text(), "下蹲深度：逐步更充分 ↑");
        assert_eq!(
            record.trend().knee_text(),
            "膝盖方向：向内靠拢的倾向在减少 ↑"
        );
        assert_eq!(
            record.trend().tempo_text(),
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
            record.trend(),
            TrendReport {
                depth: Trend::Stable,
                knee: Trend::Stable,
                tempo: Trend::Stable,
            }
        );
    }

    #[test]
    fn a_single_set_has_no_trend() {
        let record = TrainingRecord::from_summaries(1, 3, 10, &[summary(0.8, 0, 0)]).unwrap();
        assert_eq!(
            record.trend(),
            TrendReport {
                depth: Trend::Insufficient,
                knee: Trend::Insufficient,
                tempo: Trend::Insufficient,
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
        let summary = history.summary();
        assert_eq!(summary.sessions, 3);
        assert_eq!(summary.completed_sets, 9);
        assert!((summary.averages.depth_sufficient - 0.633_333_3).abs() < 1e-5);
        assert_eq!(
            summary.trends,
            TrendReport {
                depth: Trend::Improving,
                knee: Trend::Improving,
                tempo: Trend::Improving,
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
            depth_sufficient: f32::NAN,
            knee_inward_tendency: 2.0,
            fast_descent: -1.0,
            average_descent_seconds: f32::INFINITY,
            average_ascent_seconds: -5.0,
        }
        .sanitized();
        assert_eq!(metrics.reps, 99);
        assert_eq!(metrics.depth_sufficient, 0.0);
        assert_eq!(metrics.knee_inward_tendency, 1.0);
        assert_eq!(metrics.fast_descent, 0.0);
        assert_eq!(metrics.average_descent_seconds, 0.0);
        assert_eq!(metrics.average_ascent_seconds, 0.0);
    }

    #[test]
    fn every_public_sentence_avoids_absolute_and_medical_wording() {
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方"];
        let report = TrendReport {
            depth: Trend::Slipping,
            knee: Trend::Slipping,
            tempo: Trend::Slipping,
        };
        let texts = [
            report.depth_text().to_string(),
            report.knee_text().to_string(),
            report.tempo_text().to_string(),
            session_advice(1, 3),
            session_advice(3, 3),
            history_entry_line(&TrainingHistory::new().summary()),
            history_entry_line(&TrainingHistory::from_records([record(1)]).summary()),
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
        assert_eq!(first.summary(), second.summary());
        assert_eq!(first.summary().trends.depth, Trend::Improving);
    }
}

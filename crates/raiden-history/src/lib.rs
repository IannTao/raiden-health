//! Pure training history and three-metric trend rules (schema v2, issue #23).
//!
//! This crate has no UI, file-system, clock or Bevy dependency: callers pass
//! timestamps in Unix seconds and the per-set metrics they already computed.
//! `raiden-store` only serializes [`TrainingHistory`]; capacity, grouping and
//! trend aggregation live here so they can be tested without a window or a
//! temporary directory.
//!
//! The v2 record carries the exercise it belongs to and a caller-allocated
//! `session_group`: every record of one training day shares the group, so the
//! caller (the app/flow layer, issue #45) allocates it once via
//! [`TrainingHistory::next_session_group`] and passes the same value for each
//! exercise of that day. [`TrainingHistory::push`] never rewrites it.
//!
//! There is no capacity and no automatic eviction: records are kept until the
//! user deletes them (issue #32/#33 UI). Trend/average quality statistics look
//! only at the newest [`TREND_WINDOW_SESSIONS`] `assessed` records of the
//! requested exercise, while the totals in [`HistorySummary`] count every
//! record (including `demo_only`), whose sessions still count as training.

use raiden_exercise::{ExerciseId, ExerciseSpec, SetSummary};

/// Ratio change smaller than this is reported as stable.
pub const TREND_EPSILON: f32 = 0.05;

/// Number of newest `assessed` sessions of one exercise that feed its trend
/// and averages. This is a display window only, never a storage cap.
pub const TREND_WINDOW_SESSIONS: usize = 30;

/// Metrics captured for one finished set, in generic exercise form.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SetMetrics {
    /// Per-set target reps captured when the set ran (rest screens may
    /// adjust the next set, so the record stores each set's own target).
    pub target_reps: u8,
    /// Counted effective reps (completed reps in `demo_only` mode).
    pub reps: u8,
    /// Exactly three headline metric values in
    /// [`ExerciseSpec::metrics`](raiden_exercise::ExerciseSpec::metrics)
    /// order. For the goblet squat these are the depth-sufficient ratio,
    /// knee-inward tendency ratio and fast-descent ratio, each in
    /// `0.0..=1.0`; helpful direction comes from the spec, not from here.
    /// `demo_only` sets store three zeros and are excluded by `mode`.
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
            target_reps: summary.target_reps,
            reps: summary.reps,
            values: summary.metrics.map(|metric| metric.value),
            average_phase_seconds: summary.average_phase_seconds,
        }
        .sanitized()
    }

    /// Clamps hand-edited or corrupted values into the documented ranges.
    pub fn sanitized(self) -> Self {
        Self {
            target_reps: self.target_reps.clamp(1, 99),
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
            // An aggregate has no single target; keep the first set's so
            // `divided_by`/`sanitized` never invents a zero target.
            target_reps: self.target_reps,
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
            ..self
        }
        .sanitized()
    }
}

/// Whether the session ran with pose assessment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecordMode {
    /// Pose assessment ran; metrics are meaningful and feed trends.
    #[default]
    Assessed,
    /// No-camera companion mode; only counts/durations are meaningful and
    /// the record never enters trend or quality averages.
    DemoOnly,
}

impl RecordMode {
    /// Stable string written to `history.json` (`assessed` / `demo_only`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Assessed => "assessed",
            Self::DemoOnly => "demo_only",
        }
    }

    /// Parses the stable string. Unknown values return `None` so a corrupt
    /// persisted record can be dropped instead of guessed at.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "assessed" => Some(Self::Assessed),
            "demo_only" => Some(Self::DemoOnly),
            _ => None,
        }
    }
}

/// One-tap post-session feel (`easy` / `good` / `hard`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feel {
    /// 较轻松.
    Easy,
    /// 刚刚好.
    Good,
    /// 略吃力.
    Hard,
}

impl Feel {
    /// Stable string written to `history.json`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Easy => "easy",
            Self::Good => "good",
            Self::Hard => "hard",
        }
    }

    /// Parses the stable string; unknown values return `None`.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "easy" => Some(Self::Easy),
            "good" => Some(Self::Good),
            "hard" => Some(Self::Hard),
            _ => None,
        }
    }
}

/// Snapshot of the plan a record was trained under. Kept verbatim so history
/// still renders after the plan is renamed or deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanSnapshot {
    /// Stable plan identifier chosen by the plan layer (`String` until
    /// `raiden-plan` lands in #39).
    pub plan_id: String,
    /// Plan display name at training time.
    pub plan_name: String,
    /// Zero-based training-day index (`0` is the first day); UI shows it
    /// one-based.
    pub day_index: u32,
}

impl PlanSnapshot {
    /// Creates a snapshot. `day_index` is zero-based (see the field docs).
    pub fn new(plan_id: impl Into<String>, plan_name: impl Into<String>, day_index: u32) -> Self {
        Self {
            plan_id: plan_id.into(),
            plan_name: plan_name.into(),
            day_index,
        }
    }
}

/// Stable identity of one stored practice (session group, exercise and finish
/// time), used by the history page to select, edit and delete one record
/// without holding a borrow of the whole history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RecordKey {
    session_group: u64,
    exercise_id: ExerciseId,
    finished_at_unix_seconds: i64,
}

impl RecordKey {
    /// Builds a key from its persisted identity fields.
    pub const fn new(
        session_group: u64,
        exercise_id: ExerciseId,
        finished_at_unix_seconds: i64,
    ) -> Self {
        Self {
            session_group,
            exercise_id,
            finished_at_unix_seconds,
        }
    }

    /// Shared `session_group` of the training day.
    pub const fn session_group(self) -> u64 {
        self.session_group
    }

    /// Exercise this practice belongs to.
    pub const fn exercise_id(self) -> ExerciseId {
        self.exercise_id
    }

    /// Unix timestamp of the summary that finished the practice.
    pub const fn finished_at_unix_seconds(self) -> i64 {
        self.finished_at_unix_seconds
    }
}

/// One finished exercise practice (one record per exercise per training day).
///
/// `completed_sets` is derived from `sets.len()` so the persisted count can
/// never claim more sets than the record has data for.
#[derive(Debug, Clone, PartialEq)]
pub struct TrainingRecord {
    session_group: u64,
    started_at_unix_seconds: i64,
    finished_at_unix_seconds: i64,
    exercise_id: ExerciseId,
    plan: Option<PlanSnapshot>,
    mode: RecordMode,
    total_sets: u8,
    sets: Vec<SetMetrics>,
    feel: Option<Feel>,
    note: Option<String>,
}

impl TrainingRecord {
    /// Builds a record, or `None` when no set was completed, the group is
    /// zero, or the plan snapshot has an empty `plan_id`. Extra sets beyond
    /// `total_sets` are truncated rather than trusted.
    #[allow(
        clippy::too_many_arguments,
        reason = "positional record fields mirror the persisted v2 schema"
    )]
    pub fn new(
        session_group: u64,
        started_at_unix_seconds: i64,
        finished_at_unix_seconds: i64,
        exercise_id: ExerciseId,
        plan: Option<PlanSnapshot>,
        mode: RecordMode,
        total_sets: u8,
        sets: Vec<SetMetrics>,
    ) -> Option<Self> {
        if session_group == 0 {
            return None;
        }
        let plan = match plan {
            Some(mut snapshot) => {
                snapshot.plan_id = snapshot.plan_id.trim().to_string();
                snapshot.plan_name = snapshot.plan_name.trim().to_string();
                if snapshot.plan_id.is_empty() {
                    return None;
                }
                Some(snapshot)
            }
            None => None,
        };
        let total_sets = total_sets.clamp(1, 12);
        let sets: Vec<SetMetrics> = sets
            .into_iter()
            .take(usize::from(total_sets))
            .map(SetMetrics::sanitized)
            .collect();
        if sets.is_empty() {
            return None;
        }
        Some(Self {
            session_group,
            started_at_unix_seconds,
            finished_at_unix_seconds,
            exercise_id,
            plan,
            mode,
            total_sets,
            sets,
            feel: None,
            note: None,
        })
    }

    /// Builds an `assessed` or `demo_only` record from analyzer summaries.
    /// All summaries must belong to one exercise; mixed exercises return
    /// `None` instead of producing a record no trend may consume.
    pub fn from_summaries(
        session_group: u64,
        started_at_unix_seconds: i64,
        finished_at_unix_seconds: i64,
        plan: Option<PlanSnapshot>,
        mode: RecordMode,
        total_sets: u8,
        summaries: &[SetSummary],
    ) -> Option<Self> {
        let first = summaries.first()?;
        if summaries
            .iter()
            .any(|summary| summary.exercise_id != first.exercise_id)
        {
            return None;
        }
        let sets = summaries
            .iter()
            .map(|summary| match mode {
                RecordMode::Assessed => SetMetrics::from_summary(summary),
                RecordMode::DemoOnly => SetMetrics {
                    target_reps: summary.target_reps,
                    reps: summary.reps,
                    values: [0.0; 3],
                    average_phase_seconds: [0.0; 2],
                }
                .sanitized(),
            })
            .collect();
        Self::new(
            session_group,
            started_at_unix_seconds,
            finished_at_unix_seconds,
            first.exercise_id,
            plan,
            mode,
            total_sets,
            sets,
        )
    }

    /// Sets the one-tap feel and returns `self` for chaining.
    pub fn with_feel(mut self, feel: Option<Feel>) -> Self {
        self.feel = feel;
        self
    }

    /// Sets the optional free-text note and returns `self`. Blank notes are
    /// stored as `None`.
    pub fn with_note(mut self, note: Option<String>) -> Self {
        self.note = normalize_note(note);
        self
    }

    /// Replaces the feel (history-page editing, issue #32).
    pub fn set_feel(&mut self, feel: Option<Feel>) {
        self.feel = feel;
    }

    /// Replaces the note (history-page editing, issue #32). Blank notes are
    /// stored as `None`.
    pub fn set_note(&mut self, note: Option<String>) {
        self.note = normalize_note(note);
    }

    /// Stable identity of this record (see [`RecordKey`]).
    pub fn key(&self) -> RecordKey {
        RecordKey::new(
            self.session_group,
            self.exercise_id,
            self.finished_at_unix_seconds,
        )
    }

    /// Caller-allocated group shared by every exercise of one training day.
    pub fn session_group(&self) -> u64 {
        self.session_group
    }

    /// Unix timestamp when the practice started (supplied by the app).
    pub fn started_at_unix_seconds(&self) -> i64 {
        self.started_at_unix_seconds
    }

    /// Unix timestamp of the moment the summary page was produced.
    pub fn finished_at_unix_seconds(&self) -> i64 {
        self.finished_at_unix_seconds
    }

    /// Exercise this practice belongs to.
    pub fn exercise_id(&self) -> ExerciseId {
        self.exercise_id
    }

    /// Plan snapshot at training time, if the practice ran under a plan.
    pub fn plan(&self) -> Option<&PlanSnapshot> {
        self.plan.as_ref()
    }

    /// Whether pose assessment ran for this practice.
    pub fn mode(&self) -> RecordMode {
        self.mode
    }

    /// Sets that were actually finished (equal to `sets().len()`).
    pub fn completed_sets(&self) -> u8 {
        self.sets.len().min(u8::MAX as usize) as u8
    }

    /// Target set count for that practice (normally 3).
    pub fn total_sets(&self) -> u8 {
        self.total_sets
    }

    /// First set's target reps, kept for existing single-target labels such
    /// as the summary screen's "目标 X 次/组". Prefer per-set
    /// `sets()[i].target_reps` for anything exact.
    pub fn target_reps(&self) -> u8 {
        self.sets.first().map_or(0, |set| set.target_reps)
    }

    /// Per-set metrics, in set order.
    pub fn sets(&self) -> &[SetMetrics] {
        &self.sets
    }

    /// One-tap feel, when the user marked one.
    pub fn feel(&self) -> Option<Feel> {
        self.feel
    }

    /// Optional free-text note.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// One equal-weight point for this practice, used by the history trend.
    pub fn aggregate(&self) -> SetMetrics {
        let mut sum = SetMetrics::default();
        for set in &self.sets {
            sum = sum.blend(*set);
        }
        sum.divided_by(self.sets.len().max(1) as f32)
    }

    /// Trend across this practice's sets, with helpful directions read from
    /// `spec`. `demo_only` records and cross-exercise specs have no trend.
    pub fn trend(&self, spec: &ExerciseSpec) -> TrendReport {
        if self.mode != RecordMode::Assessed || self.exercise_id != spec.id {
            return TrendReport::default();
        }
        TrendReport::from_sets(&self.sets, spec)
    }

    /// Total counted reps across the practice (effective reps when
    /// assessed, completed reps when `demo_only`).
    pub fn total_reps(&self) -> u32 {
        self.sets.iter().map(|set| u32::from(set.reps)).sum()
    }

    /// Wall-clock duration of the practice in seconds, clamped at zero so a
    /// corrupted finish-before-start stamp never produces a negative total.
    pub fn duration_seconds(&self) -> i64 {
        self.finished_at_unix_seconds
            .saturating_sub(self.started_at_unix_seconds)
            .max(0)
    }

    /// The `2/3 组` label shared by the summary page and history rows.
    pub fn sets_label(&self) -> String {
        format!("{}/{} 组", self.completed_sets(), self.total_sets)
    }
}

fn normalize_note(note: Option<String>) -> Option<String> {
    note.and_then(|text| {
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    })
}

/// All local training records. Unbounded: nothing is evicted automatically.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrainingHistory {
    records: Vec<TrainingRecord>,
}

impl TrainingHistory {
    /// Empty history.
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuilds a history from persisted records, ordered by finished-at
    /// timestamp (stable for equal timestamps). Every record is kept.
    pub fn from_records(records: impl IntoIterator<Item = TrainingRecord>) -> Self {
        let mut records: Vec<_> = records
            .into_iter()
            .filter(|record| record.completed_sets() > 0 && record.session_group() > 0)
            .collect();
        records.sort_by_key(TrainingRecord::finished_at_unix_seconds);
        let mut history = Self::new();
        for record in records {
            history.push(record);
        }
        history
    }

    /// Appends a record without altering its `session_group`. A record with
    /// zero completed sets or a zero group is rejected and returns `false`;
    /// this keeps a first-set abort and ungrouped data out of the history
    /// without silently inventing a group the caller did not allocate.
    pub fn push(&mut self, record: TrainingRecord) -> bool {
        if record.completed_sets() == 0 || record.session_group() == 0 {
            return false;
        }
        self.records.push(record);
        true
    }

    /// Replaces the stored record with the same identity (session group,
    /// exercise and finish time) and returns whether it was found.
    ///
    /// The summary page uses this after the one-tap feel or note edit: the
    /// record was just pushed, so the whole history only needs one in-place
    /// update followed by the normal atomic save. Matching the newest such
    /// record keeps the same exercise trained twice in one session honest.
    pub fn replace(&mut self, record: TrainingRecord) -> bool {
        if record.completed_sets() == 0 || record.session_group() == 0 {
            return false;
        }
        let found = self
            .records
            .iter()
            .rposition(|existing| existing.key() == record.key());
        if let Some(index) = found {
            self.records[index] = record;
            return true;
        }
        false
    }

    /// Finds the stored record with `key`, preferring the newest match (the
    /// same rule [`Self::replace`] uses).
    pub fn find(&self, key: RecordKey) -> Option<&TrainingRecord> {
        self.records.iter().rev().find(|record| record.key() == key)
    }

    /// Removes the stored record with `key` (newest match) and returns whether
    /// it was found. The remaining order is unchanged.
    pub fn remove(&mut self, key: RecordKey) -> bool {
        let found = self.records.iter().rposition(|record| record.key() == key);
        if let Some(index) = found {
            self.records.remove(index);
            return true;
        }
        false
    }

    /// Removes every record for which `matches` returns `true` and returns how
    /// many were removed. Used by the history page's "delete the current
    /// filter" action; statistics and trends recompute from the remaining
    /// records with no index to rebuild.
    pub fn remove_where(&mut self, mut matches: impl FnMut(&TrainingRecord) -> bool) -> usize {
        let before = self.records.len();
        self.records.retain(|record| !matches(record));
        before - self.records.len()
    }

    /// Next caller-allocated `session_group`: one more than the largest
    /// group present, or `1` for an empty history. The app/flow layer takes
    /// this once at the start of a training day and reuses it for every
    /// exercise record of that day (issues #23/#45).
    pub fn next_session_group(&self) -> u64 {
        self.records
            .iter()
            .map(TrainingRecord::session_group)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    /// Oldest-to-newest records.
    pub fn records(&self) -> impl DoubleEndedIterator<Item = &TrainingRecord> + ExactSizeIterator {
        self.records.iter()
    }

    /// How many completed practices (动作练习) of `exercise_id` are stored.
    ///
    /// This is the exercise-list 「累计完成次数」: one record per exercise run,
    /// both `assessed` and `demo_only` included, matching the #23 rule that a
    /// demo-only run still counts as training. Records are only written with
    /// at least one completed set, so opening a card never inflates the count.
    pub fn completed_runs(&self, exercise_id: ExerciseId) -> usize {
        self.records
            .iter()
            .filter(|record| record.exercise_id() == exercise_id)
            .count()
    }

    /// Newest first, as shown on the home screen.
    pub fn newest_first(&self) -> impl Iterator<Item = &TrainingRecord> {
        self.records.iter().rev()
    }

    /// Most recent record.
    pub fn latest(&self) -> Option<&TrainingRecord> {
        self.records.last()
    }

    /// Number of stored practices. Unbounded.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether nothing has been stored yet.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Totals over every record plus trend/averages for `spec`.
    ///
    /// `sessions`, `completed_sets` and `total_reps` count all records
    /// (every exercise, both modes). `averages` and `trends` use only the
    /// newest [`TREND_WINDOW_SESSIONS`] `assessed` records of `spec`'s
    /// exercise; `demo_only` and other exercises never enter them.
    pub fn summary(&self, spec: &ExerciseSpec) -> HistorySummary {
        self.summary_for(spec.id, spec)
    }

    /// Same totals as [`Self::summary`], with the trend series resolved by an
    /// explicit exercise id (needed for custom exercises whose runtime
    /// metadata template has no compile-time id).
    pub fn summary_for(&self, exercise_id: ExerciseId, spec: &ExerciseSpec) -> HistorySummary {
        let trend = self.exercise_trend_for(exercise_id, spec);
        HistorySummary {
            sessions: self.records.len(),
            completed_sets: self
                .records
                .iter()
                .map(|record| u32::from(record.completed_sets()))
                .sum(),
            total_reps: self.records.iter().map(TrainingRecord::total_reps).sum(),
            trend_sessions: trend.assessed_sessions,
            averages: trend.averages,
            trends: trend.trends,
        }
    }

    /// Trend series for one exercise: the newest [`TREND_WINDOW_SESSIONS`]
    /// `assessed` practices of `spec`, oldest first, with one equal-weight
    /// point per practice. Other exercises and `demo_only` never enter the
    /// series (ADR-0008): the history page can only compare one action with
    /// itself, and no-camera practices carry no posture metrics.
    pub fn exercise_trend(&self, spec: &ExerciseSpec) -> ExerciseTrend {
        self.exercise_trend_for(spec.id, spec)
    }

    /// Trend series for an explicit exercise id with the metric metadata from
    /// `spec`. Local custom actions use this so their `demo_only` practices
    /// are counted against their real id even without a compile-time spec.
    pub fn exercise_trend_for(
        &self,
        exercise_id: ExerciseId,
        spec: &ExerciseSpec,
    ) -> ExerciseTrend {
        let eligible: Vec<&TrainingRecord> = self
            .records
            .iter()
            .rev()
            .filter(|record| {
                record.exercise_id() == exercise_id && record.mode() == RecordMode::Assessed
            })
            .take(TREND_WINDOW_SESSIONS)
            .collect();
        let aggregates: Vec<SetMetrics> = eligible
            .iter()
            .rev()
            .map(|record| record.aggregate())
            .collect();
        let points: Vec<TrendPoint> = eligible
            .iter()
            .rev()
            .zip(aggregates.iter())
            .map(|(record, aggregate)| TrendPoint {
                finished_at_unix_seconds: record.finished_at_unix_seconds(),
                values: aggregate.values,
                average_phase_seconds: aggregate.average_phase_seconds,
                total_reps: record.total_reps(),
            })
            .collect();

        let mut totals = SetMetrics::default();
        for aggregate in &aggregates {
            totals = totals.blend(*aggregate);
        }
        let averages = totals.divided_by(aggregates.len().max(1) as f32);
        let demo_only_sessions = self
            .records
            .iter()
            .filter(|record| {
                record.exercise_id() == exercise_id && record.mode() == RecordMode::DemoOnly
            })
            .count();
        ExerciseTrend {
            exercise_id,
            assessed_sessions: points.len(),
            demo_only_sessions,
            points,
            averages,
            trends: TrendReport::from_aggregates(&aggregates, spec),
        }
    }
}

/// Averages and trend directions for one exercise, plus whole-history totals.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HistorySummary {
    /// Number of stored practices in total (all exercises, both modes).
    pub sessions: usize,
    /// Total completed sets across all records.
    pub completed_sets: u32,
    /// Total counted reps across all records (`demo_only` completions
    /// included).
    pub total_reps: u32,
    /// Practices that fed `averages`/`trends` (newest assessed records of
    /// the requested exercise, at most [`TREND_WINDOW_SESSIONS`]).
    pub trend_sessions: usize,
    /// Equal-weight averages over the trend-window practices.
    pub averages: SetMetrics,
    /// Direction of each of the three metrics across the trend window.
    pub trends: TrendReport,
}

/// One practice's equal-weight point in an exercise's trend series.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TrendPoint {
    /// Finish timestamp of the practice, used for the chart's order labels.
    pub finished_at_unix_seconds: i64,
    /// Three metric ratios in [`ExerciseSpec::metrics`] order.
    pub values: [f32; 3],
    /// Mean phase seconds carried alongside the metrics.
    pub average_phase_seconds: [f32; 2],
    /// Counted reps of that practice (effective reps when assessed).
    pub total_reps: u32,
}

/// One exercise's per-practice trend series (history page, issue #33).
///
/// The series contains only `assessed` practices of this one exercise, so the
/// page never compares different actions and never turns a `demo_only`
/// practice into a posture metric.
#[derive(Debug, Clone, PartialEq)]
pub struct ExerciseTrend {
    /// Exercise every point belongs to.
    pub exercise_id: ExerciseId,
    /// Practices that fed the series, at most [`TREND_WINDOW_SESSIONS`].
    pub assessed_sessions: usize,
    /// `demo_only` practices of the same exercise that are deliberately
    /// excluded from the series (shown as context, never plotted).
    pub demo_only_sessions: usize,
    /// Oldest-to-newest points, one per assessed practice.
    pub points: Vec<TrendPoint>,
    /// Equal-weight averages over the series.
    pub averages: SetMetrics,
    /// Direction of each of the three metrics across the series.
    pub trends: TrendReport,
}

impl ExerciseTrend {
    /// Whether at least one assessed practice exists.
    pub fn has_points(&self) -> bool {
        !self.points.is_empty()
    }

    /// The newest point of the series.
    pub fn latest(&self) -> Option<&TrendPoint> {
        self.points.last()
    }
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

    /// Direction per practice across the trend window.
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

/// One-line history summary used by the home entry. The percentages are the
/// trend-window averages of the goblet squat; without any assessed goblet
/// record they are omitted instead of shown as invented zeros.
pub fn history_entry_line(summary: &HistorySummary) -> String {
    if summary.sessions == 0 {
        return "还没有训练记录；完成至少 1 组后会自动保存在这里。".to_string();
    }
    if summary.trend_sessions == 0 {
        return format!("最近 {} 次 · 暂无姿态评估记录", summary.sessions);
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
    use raiden_exercise::{MetricValue, SetEndReason};

    fn spec() -> &'static ExerciseSpec {
        ExerciseId::GobletSquat.spec()
    }

    fn metrics(depth: f32, knee: f32, fast: f32, descent: f32, ascent: f32) -> SetMetrics {
        SetMetrics {
            target_reps: 10,
            reps: 10,
            values: [depth, knee, fast],
            average_phase_seconds: [descent, ascent],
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
                metrics(0.6, 0.2, 0.1, 2.0, 1.2),
                metrics(0.7, 0.1, 0.1, 2.0, 1.2),
                metrics(0.8, 0.0, 0.0, 2.1, 1.2),
            ],
        )
        .unwrap()
    }

    fn one_set_record(
        group: u64,
        timestamp: i64,
        exercise_id: ExerciseId,
        mode: RecordMode,
        depth: f32,
    ) -> TrainingRecord {
        TrainingRecord::new(
            group,
            timestamp,
            timestamp,
            exercise_id,
            None,
            mode,
            1,
            vec![SetMetrics {
                target_reps: 10,
                reps: 10,
                values: [depth, 0.0, 0.0],
                average_phase_seconds: [1.0, 1.0],
            }],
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
        assert_eq!(metrics.target_reps, 10);
        assert_eq!(metrics.reps, 10);
        assert!((metrics.values[0] - 0.8).abs() < 1e-6);
        assert!((metrics.values[1] - 0.2).abs() < 1e-6);
        assert!((metrics.average_phase_seconds[0] - 1.8).abs() < 1e-6);
    }

    #[test]
    fn zero_set_and_zero_group_records_are_never_stored() {
        assert!(
            TrainingRecord::new(
                1,
                1,
                1,
                ExerciseId::GobletSquat,
                None,
                RecordMode::Assessed,
                3,
                Vec::new(),
            )
            .is_none()
        );
        assert!(
            TrainingRecord::new(
                0,
                1,
                1,
                ExerciseId::GobletSquat,
                None,
                RecordMode::Assessed,
                3,
                vec![metrics(0.5, 0.0, 0.0, 1.0, 1.0)],
            )
            .is_none()
        );
        let history = TrainingHistory::new();
        assert_eq!(history.summary(spec()).sessions, 0);
        assert_eq!(history.len(), 0);
    }

    #[test]
    fn a_single_completed_set_is_stored_with_its_label() {
        let record = TrainingRecord::from_summaries(
            7,
            90,
            100,
            None,
            RecordMode::Assessed,
            3,
            &[summary(0.6, 1, 2)],
        )
        .unwrap();
        assert_eq!(record.session_group(), 7);
        assert_eq!(record.started_at_unix_seconds(), 90);
        assert_eq!(record.sets_label(), "1/3 组");
        assert_eq!(record.total_reps(), 10);
        let mut history = TrainingHistory::new();
        assert!(history.push(record));
        assert_eq!(history.len(), 1);
        assert_eq!(history.latest().unwrap().sets_label(), "1/3 组");
    }

    #[test]
    fn practice_duration_is_clamped_at_zero() {
        let record = TrainingRecord::from_summaries(
            7,
            90,
            700,
            None,
            RecordMode::Assessed,
            3,
            &[summary(0.6, 1, 2)],
        )
        .unwrap();
        assert_eq!(record.duration_seconds(), 610);
        let inverted = TrainingRecord::new(
            8,
            700,
            90,
            ExerciseId::GobletSquat,
            None,
            RecordMode::Assessed,
            1,
            vec![metrics(0.6, 0.1, 0.1, 1.0, 1.0)],
        )
        .unwrap();
        assert_eq!(inverted.duration_seconds(), 0);
    }

    #[test]
    fn history_is_unbounded_and_never_evicts() {
        let mut history = TrainingHistory::new();
        for timestamp in 0..100 {
            assert!(history.push(record(timestamp)));
        }
        assert_eq!(history.len(), 100);
        assert_eq!(
            history.records().next().unwrap().finished_at_unix_seconds(),
            0,
            "the oldest record must survive past any former cap"
        );
        assert_eq!(history.latest().unwrap().finished_at_unix_seconds(), 99);
    }

    #[test]
    fn rebuilding_from_more_than_thirty_records_keeps_everything() {
        let records: Vec<_> = (0..51).map(record).collect();
        let history = TrainingHistory::from_records(records);
        assert_eq!(history.len(), 51);
        assert_eq!(
            history.records().next().unwrap().finished_at_unix_seconds(),
            0
        );
        assert_eq!(history.latest().unwrap().finished_at_unix_seconds(), 50);
    }

    #[test]
    fn next_session_group_is_max_plus_one_and_push_never_rewrites_it() {
        let mut history = TrainingHistory::new();
        assert_eq!(history.next_session_group(), 1);
        // Duplicate groups are legal (one training day, several exercises).
        assert!(history.push(one_set_record(
            5,
            1,
            ExerciseId::GobletSquat,
            RecordMode::Assessed,
            0.5
        )));
        assert!(history.push(one_set_record(
            5,
            2,
            ExerciseId::BicepsCurl,
            RecordMode::Assessed,
            0.5
        )));
        assert!(history.push(one_set_record(
            9,
            3,
            ExerciseId::GobletSquat,
            RecordMode::Assessed,
            0.5
        )));
        let groups: Vec<u64> = history
            .records()
            .map(TrainingRecord::session_group)
            .collect();
        assert_eq!(groups, vec![5, 5, 9]);
        assert_eq!(history.next_session_group(), 10);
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
            1,
            1,
            ExerciseId::GobletSquat,
            None,
            RecordMode::Assessed,
            3,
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
        // A cross-exercise spec must not produce a trend for this record.
        assert_eq!(
            record.trend(ExerciseId::BicepsCurl.spec()),
            TrendReport::default()
        );
    }

    #[test]
    fn small_changes_are_reported_as_stable() {
        let record = TrainingRecord::new(
            1,
            1,
            1,
            ExerciseId::GobletSquat,
            None,
            RecordMode::Assessed,
            3,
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
        let record = TrainingRecord::from_summaries(
            1,
            1,
            1,
            None,
            RecordMode::Assessed,
            3,
            &[summary(0.8, 0, 0)],
        )
        .unwrap();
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
                    u64::try_from(timestamp).unwrap(),
                    timestamp,
                    timestamp,
                    ExerciseId::GobletSquat,
                    None,
                    RecordMode::Assessed,
                    3,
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
        assert_eq!(summary.trend_sessions, 3);
        assert!((summary.averages.values[0] - 0.633_333_3).abs() < 1e-5);
        assert_eq!(
            summary.trends,
            TrendReport {
                trends: [Trend::Improving, Trend::Improving, Trend::Improving],
            }
        );
    }

    #[test]
    fn demo_only_counts_in_totals_but_never_in_trends_or_averages() {
        let mut history = TrainingHistory::new();
        history.push(one_set_record(
            1,
            1,
            ExerciseId::GobletSquat,
            RecordMode::Assessed,
            0.4,
        ));
        history.push(one_set_record(
            2,
            2,
            ExerciseId::GobletSquat,
            RecordMode::Assessed,
            0.9,
        ));
        let demo = one_set_record(3, 3, ExerciseId::GobletSquat, RecordMode::DemoOnly, 0.0);
        assert_eq!(demo.trend(spec()), TrendReport::default());
        history.push(demo);

        let summary = history.summary(spec());
        assert_eq!(summary.sessions, 3, "demo_only still counts as training");
        assert_eq!(summary.completed_sets, 3);
        assert_eq!(summary.total_reps, 30);
        assert_eq!(summary.trend_sessions, 2);
        assert!((summary.averages.values[0] - 0.65).abs() < 1e-6);
        assert_eq!(summary.trends.trends[0], Trend::Improving);
    }

    #[test]
    fn completed_runs_are_summed_per_exercise_and_include_demo_only() {
        let mut history = TrainingHistory::new();
        history.push(one_set_record(
            1,
            1,
            ExerciseId::GobletSquat,
            RecordMode::Assessed,
            0.4,
        ));
        history.push(one_set_record(
            2,
            2,
            ExerciseId::GobletSquat,
            RecordMode::DemoOnly,
            0.0,
        ));
        history.push(one_set_record(
            3,
            3,
            ExerciseId::BicepsCurl,
            RecordMode::Assessed,
            0.6,
        ));

        assert_eq!(history.completed_runs(ExerciseId::GobletSquat), 2);
        assert_eq!(history.completed_runs(ExerciseId::BicepsCurl), 1);
        assert_eq!(history.completed_runs(ExerciseId::LateralRaise), 0);
        assert_eq!(
            TrainingHistory::new().completed_runs(ExerciseId::GobletSquat),
            0
        );
    }

    #[test]
    fn trends_use_only_the_newest_thirty_assessed_of_the_same_exercise() {
        let mut history = TrainingHistory::new();
        // Oldest goblet record would drag the mean down if it were included.
        history.push(one_set_record(
            1,
            1,
            ExerciseId::GobletSquat,
            RecordMode::Assessed,
            0.0,
        ));
        for index in 2..=31 {
            history.push(one_set_record(
                u64::try_from(index).unwrap(),
                i64::from(index),
                ExerciseId::GobletSquat,
                RecordMode::Assessed,
                1.0,
            ));
        }
        // Later records of another exercise must not leak into goblet stats.
        history.push(one_set_record(
            32,
            32,
            ExerciseId::BicepsCurl,
            RecordMode::Assessed,
            0.0,
        ));

        let summary = history.summary(spec());
        assert_eq!(summary.sessions, 32);
        assert_eq!(summary.trend_sessions, TREND_WINDOW_SESSIONS);
        assert_eq!(summary.averages.values[0], 1.0);
    }

    #[test]
    fn the_trend_series_has_one_oldest_first_point_per_assessed_practice() {
        let mut history = TrainingHistory::new();
        for (timestamp, depth) in [(1, 0.4), (2, 0.6), (3, 0.9)] {
            history.push(one_set_record(
                u64::try_from(timestamp).unwrap(),
                timestamp,
                ExerciseId::GobletSquat,
                RecordMode::Assessed,
                depth,
            ));
        }

        let trend = history.exercise_trend(spec());
        assert_eq!(trend.exercise_id, ExerciseId::GobletSquat);
        assert_eq!(trend.assessed_sessions, 3);
        assert_eq!(trend.points.len(), 3);
        assert_eq!(
            trend
                .points
                .iter()
                .map(|point| point.finished_at_unix_seconds)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert!((trend.points[0].values[0] - 0.4).abs() < 1e-6);
        assert!((trend.points[2].values[0] - 0.9).abs() < 1e-6);
        assert_eq!(trend.latest().unwrap().total_reps, 10);
        assert_eq!(trend.trends.trends[0], Trend::Improving);
        assert_eq!(
            trend.averages.values[0],
            (0.4 + 0.6 + 0.9) / 3.0,
            "each practice is one equal-weight point"
        );
    }

    #[test]
    fn the_trend_series_excludes_demo_only_and_other_exercises() {
        let mut history = TrainingHistory::new();
        // Fifty assessed goblet practices; only the newest 30 belong.
        for index in 0..50i64 {
            history.push(one_set_record(
                u64::try_from(index).unwrap() + 1,
                index,
                ExerciseId::GobletSquat,
                RecordMode::Assessed,
                0.5,
            ));
        }
        // A newer demo_only goblet practice and another exercise must not plot.
        history.push(one_set_record(
            51,
            100,
            ExerciseId::GobletSquat,
            RecordMode::DemoOnly,
            0.0,
        ));
        history.push(one_set_record(
            52,
            101,
            ExerciseId::BicepsCurl,
            RecordMode::Assessed,
            0.0,
        ));

        let trend = history.exercise_trend(spec());
        assert_eq!(trend.assessed_sessions, TREND_WINDOW_SESSIONS);
        assert_eq!(trend.points.len(), TREND_WINDOW_SESSIONS);
        assert_eq!(
            trend.points.last().unwrap().finished_at_unix_seconds,
            49,
            "the newest 30 assessed goblet practices end at timestamp 49"
        );
        assert_eq!(trend.demo_only_sessions, 1);
        assert!(trend.points.iter().all(|point| point.values[0] == 0.5));
    }

    #[test]
    fn five_percentage_points_is_the_improving_and_slipping_boundary() {
        let trend_with = |depth_pair: [f32; 2]| {
            let mut history = TrainingHistory::new();
            for (index, depth) in depth_pair.into_iter().enumerate() {
                history.push(one_set_record(
                    u64::try_from(index).unwrap() + 1,
                    i64::try_from(index).unwrap(),
                    ExerciseId::GobletSquat,
                    RecordMode::Assessed,
                    depth,
                ));
            }
            history.exercise_trend(spec())
        };

        assert_eq!(
            trend_with([0.25, 0.30]).trends.trends[0],
            Trend::Improving,
            "exactly +5 percentage points counts as improving"
        );
        assert_eq!(
            trend_with([0.25, 0.299]).trends.trends[0],
            Trend::Stable,
            "just under 5 percentage points is stable, not a judgement"
        );
        assert_eq!(
            trend_with([0.30, 0.25]).trends.trends[0],
            Trend::Slipping,
            "exactly -5 percentage points counts as slipping"
        );
    }

    #[test]
    fn an_exercise_without_assessed_practices_has_an_empty_trend_series() {
        let mut history = TrainingHistory::new();
        history.push(one_set_record(
            1,
            1,
            ExerciseId::GobletSquat,
            RecordMode::DemoOnly,
            0.0,
        ));
        let trend = history.exercise_trend(spec());
        assert!(!trend.has_points());
        assert_eq!(trend.assessed_sessions, 0);
        assert_eq!(trend.demo_only_sessions, 1);
        assert_eq!(trend.trends, TrendReport::default());
        assert_eq!(trend.averages.values, [0.0; 3]);
        assert_eq!(trend.averages.average_phase_seconds, [0.0; 2]);
    }

    #[test]
    fn a_record_key_finds_and_removes_exactly_that_practice() {
        let mut history = TrainingHistory::new();
        for timestamp in 1..=3 {
            history.push(record(timestamp));
        }
        let key = history.latest().unwrap().key();
        assert_eq!(history.find(key).map(TrainingRecord::key), Some(key));
        assert!(history.remove(key));
        assert!(!history.remove(key));
        assert_eq!(history.len(), 2);
        assert_eq!(
            history
                .records()
                .map(|stored| stored.finished_at_unix_seconds())
                .collect::<Vec<_>>(),
            vec![1, 2]
        );
    }

    #[test]
    fn remove_where_deletes_only_matching_records_and_keeps_order() {
        let mut history = TrainingHistory::new();
        history.push(one_set_record(
            1,
            1,
            ExerciseId::GobletSquat,
            RecordMode::Assessed,
            0.5,
        ));
        history.push(one_set_record(
            2,
            2,
            ExerciseId::GobletSquat,
            RecordMode::DemoOnly,
            0.0,
        ));
        history.push(one_set_record(
            3,
            3,
            ExerciseId::BicepsCurl,
            RecordMode::Assessed,
            0.5,
        ));

        assert_eq!(
            history.remove_where(|stored| stored.mode() == RecordMode::DemoOnly),
            1
        );
        assert_eq!(history.len(), 2);
        assert_eq!(
            history
                .records()
                .map(TrainingRecord::session_group)
                .collect::<Vec<_>>(),
            vec![1, 3]
        );
        assert_eq!(history.remove_where(|_| false), 0);
    }

    #[test]
    fn plan_feel_and_note_are_stored_verbatim() {
        let plan = PlanSnapshot::new("plan-7day", "7 天入门", 0);
        let record = TrainingRecord::new(
            4,
            10,
            20,
            ExerciseId::GobletSquat,
            Some(plan.clone()),
            RecordMode::Assessed,
            3,
            vec![metrics(0.8, 0.0, 0.0, 1.0, 1.0)],
        )
        .unwrap()
        .with_feel(Some(Feel::Good))
        .with_note(Some("  今天 4 kg  ".to_string()));
        assert_eq!(record.plan(), Some(&plan));
        assert_eq!(
            record.plan().unwrap().day_index,
            0,
            "day_index is zero-based"
        );
        assert_eq!(record.feel(), Some(Feel::Good));
        assert_eq!(record.note(), Some("今天 4 kg"));

        let mut blank = record.clone();
        blank.set_note(Some("   ".to_string()));
        assert_eq!(blank.note(), None);
        blank.set_feel(Some(Feel::Hard));
        assert_eq!(blank.feel(), Some(Feel::Hard));

        for (value, mode) in [
            ("assessed", RecordMode::Assessed),
            ("demo_only", RecordMode::DemoOnly),
        ] {
            assert_eq!(RecordMode::parse(value), Some(mode));
            assert_eq!(mode.as_str(), value);
        }
        assert_eq!(RecordMode::parse("unknown"), None);
        for (value, feel) in [
            ("easy", Feel::Easy),
            ("good", Feel::Good),
            ("hard", Feel::Hard),
        ] {
            assert_eq!(Feel::parse(value), Some(feel));
            assert_eq!(feel.as_str(), value);
        }
        assert_eq!(Feel::parse("meh"), None);
    }

    #[test]
    fn a_feel_and_note_edit_replaces_the_matching_record_in_place() {
        let mut history = TrainingHistory::new();
        let first = record(10).with_note(Some("4 kg".to_string()));
        let same_second = record(2_000).with_feel(Some(Feel::Good));
        history.push(first.clone());
        history.push(same_second.clone());

        let mut edited = same_second;
        edited.set_feel(Some(Feel::Hard));
        edited.set_note(Some("今天 6 kg".to_string()));
        assert!(history.replace(edited.clone()));

        assert_eq!(history.len(), 2, "replace never appends");
        assert_eq!(history.records().next(), Some(&first));
        let stored = history.latest().unwrap();
        assert_eq!(stored.feel(), Some(Feel::Hard));
        assert_eq!(stored.note(), Some("今天 6 kg"));

        // Same exercise and group but a different finish time is a different
        // practice, so nothing matches and the original stays untouched.
        let missing = record(3_000);
        assert!(!history.replace(missing));
        assert_eq!(history.len(), 2);
    }

    #[test]
    fn mixed_exercise_summaries_do_not_build_a_record() {
        let mut other = summary(0.8, 0, 0);
        other.exercise_id = ExerciseId::BicepsCurl;
        assert!(
            TrainingRecord::from_summaries(
                1,
                1,
                1,
                None,
                RecordMode::Assessed,
                3,
                &[summary(0.8, 0, 0), other],
            )
            .is_none()
        );
    }

    #[test]
    fn lost_or_unnamed_sets_are_ignored_in_the_record() {
        // Three summaries but the record trusts the sets it actually has.
        let record = TrainingRecord::from_summaries(
            5,
            5,
            5,
            None,
            RecordMode::Assessed,
            3,
            &[summary(0.6, 0, 0), summary(0.7, 0, 0), summary(0.8, 0, 0)],
        )
        .unwrap();
        assert_eq!(record.completed_sets(), 3);
        let malformed = TrainingRecord::new(
            1,
            1,
            1,
            ExerciseId::GobletSquat,
            None,
            RecordMode::Assessed,
            3,
            vec![metrics(0.6, 0.0, 0.0, 1.0, 1.0)],
        )
        .unwrap();
        assert_eq!(malformed.completed_sets(), 1);
    }

    #[test]
    fn corrupted_metric_values_are_clamped() {
        let metrics = SetMetrics {
            target_reps: 0,
            reps: 200,
            values: [f32::NAN, 2.0, -1.0],
            average_phase_seconds: [f32::INFINITY, -5.0],
        }
        .sanitized();
        assert_eq!(metrics.target_reps, 1);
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
                    u64::try_from(index).unwrap() + 1,
                    1_000 + index,
                    1_000 + index,
                    ExerciseId::GobletSquat,
                    None,
                    RecordMode::Assessed,
                    3,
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

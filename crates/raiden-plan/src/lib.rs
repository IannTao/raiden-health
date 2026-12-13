//! Pure workout-plan model, sequential scheduling and training-day
//! completion rules (issue #39, ADR-0010).
//!
//! This crate has no Bevy, file-system or system-clock dependency: the
//! caller injects the local date as a `YYYY-MM-DD` string and every plan id.
//! Only `raiden-exercise` metadata (safe rep ranges, defaults) is read, so
//! the same input sequence always produces the same output and every rule
//! can be tested headlessly.
//!
//! Model in one paragraph: a [`Plan`] is a list of [`PlanDay`]s; each day
//! holds one or more [`PlanExercise`]s (sets 1–5, target reps clamped to the
//! exercise's safe range, rest 60–90 s, an optional free-text weight note).
//! A [`PlanLibrary`] stores at most [`MAX_CUSTOM_PLANS`] user plans (built-in
//! template copies included; the templates themselves are compile-time data
//! and are never stored), exactly one active plan at a time, and one
//! independent [`PlanProgress`] per plan id. Scheduling is sequential only:
//! `next_day_index` always points at the first day not yet completed, so a
//! missed day simply waits (漏练顺延) and no calendar is ever consulted.
//! The weekday [`Schedule`] variant exists as a reserved field for V1.1;
//! V1.0 implements sequential scheduling only.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use raiden_exercise::ExerciseId;

/// Maximum number of user plans (custom plans plus template copies).
pub const MAX_CUSTOM_PLANS: usize = 20;
/// Minimum sets per exercise in a plan day.
pub const MIN_SETS: u8 = 1;
/// Maximum sets per exercise in a plan day.
pub const MAX_SETS: u8 = 5;
/// Minimum rest between sets of one exercise, in seconds.
pub const MIN_REST_SECONDS: u16 = 60;
/// Maximum rest between sets of one exercise, in seconds.
pub const MAX_REST_SECONDS: u16 = 90;
/// Default rest between two exercises of one training day, in seconds.
pub const DEFAULT_INTER_EXERCISE_REST_SECONDS: u16 = 90;
/// Minimum persisted inter-exercise rest, in seconds (matches the
/// `session.json` clamping range from #23).
pub const MIN_INTER_EXERCISE_REST_SECONDS: u16 = 60;
/// Maximum persisted inter-exercise rest, in seconds.
pub const MAX_INTER_EXERCISE_REST_SECONDS: u16 = 600;
/// Maximum exercises in one training day (ADR-0010: 1..=5).
pub const MAX_EXERCISES_PER_DAY: usize = 5;

/// Stable id of the built-in 7-day goblet-squat starter template.
pub const BUILTIN_SQUAT_7D_ID: &str = "builtin_squat_7d";
/// Stable id of the built-in lower-body weekly template.
pub const BUILTIN_LOWER_WEEKLY_ID: &str = "builtin_lower_weekly";
/// Stable id of the built-in full-body circuit template.
pub const BUILTIN_FULLBODY_CIRCUIT_ID: &str = "builtin_fullbody_circuit";

/// Why a plan operation was refused. Every variant renders a clear Chinese
/// message; exceeding the custom-plan limit is an explicit error, never a
/// silent failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    /// The user already holds [`MAX_CUSTOM_PLANS`] plans.
    LimitExceeded,
    /// A plan with this id already exists in the library.
    DuplicateId(String),
    /// No plan with this id exists.
    NotFound(String),
    /// The plan id is empty after trimming.
    EmptyId,
    /// The plan name is empty after trimming.
    EmptyName,
    /// The plan has no training days.
    NoDays,
    /// A training day has no exercises (zero-based day index).
    EmptyDay { day_index: usize },
    /// A training day has more than [`MAX_EXERCISES_PER_DAY`] exercises.
    TooManyExercises { day_index: usize },
    /// The same exercise appears twice in one training day.
    DuplicateExercise {
        day_index: usize,
        exercise_id: ExerciseId,
    },
    /// The day index is past the end of the plan.
    DayOutOfRange { day_index: usize },
    /// The attempt names an exercise that is not part of the training day.
    ExerciseNotInDay {
        day_index: usize,
        exercise_id: ExerciseId,
    },
    /// The same exercise is reported twice in one attempt.
    DuplicateAttempt { exercise_id: ExerciseId },
    /// The edited plan carries a different id than the plan being edited.
    IdMismatch,
    /// A date string is not a valid `YYYY-MM-DD` local date.
    InvalidDate(String),
    /// Attempts cannot be recorded while the plan is paused.
    PlanPaused,
    /// No built-in template has this id.
    UnknownTemplate(String),
}

impl fmt::Display for PlanError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LimitExceeded => write!(
                formatter,
                "自定义运动计划已达到上限 {MAX_CUSTOM_PLANS} 个，无法继续新建；请先删除一个计划后再试。"
            ),
            Self::DuplicateId(id) => {
                write!(
                    formatter,
                    "已存在相同编号的运动计划「{id}」，请换一个编号后再试。"
                )
            }
            Self::NotFound(id) => write!(formatter, "找不到编号为「{id}」的运动计划。"),
            Self::EmptyId => write!(formatter, "计划编号不能为空。"),
            Self::EmptyName => write!(formatter, "计划名称不能为空。"),
            Self::NoDays => write!(formatter, "计划至少需要一个训练日。"),
            Self::EmptyDay { day_index } => {
                write!(formatter, "第 {} 训练日至少需要一个动作。", day_index + 1)
            }
            Self::TooManyExercises { day_index } => write!(
                formatter,
                "第 {} 训练日最多只能添加 {MAX_EXERCISES_PER_DAY} 个动作。",
                day_index + 1
            ),
            Self::DuplicateExercise {
                day_index,
                exercise_id,
            } => write!(
                formatter,
                "第 {} 训练日不能重复添加同一动作「{}」。",
                day_index + 1,
                exercise_id.spec().name_zh
            ),
            Self::DayOutOfRange { day_index } => {
                write!(formatter, "第 {} 训练日不存在。", day_index + 1)
            }
            Self::ExerciseNotInDay {
                day_index,
                exercise_id,
            } => write!(
                formatter,
                "第 {} 训练日里没有动作「{}」，无法记录这次练习。",
                day_index + 1,
                exercise_id.spec().name_zh
            ),
            Self::DuplicateAttempt { exercise_id } => write!(
                formatter,
                "动作「{}」在同一次记录里出现了两次，请合并后再提交。",
                exercise_id.spec().name_zh
            ),
            Self::IdMismatch => {
                write!(
                    formatter,
                    "保存的计划编号与正在编辑的计划不一致，本次修改没有生效。"
                )
            }
            Self::InvalidDate(value) => write!(
                formatter,
                "日期「{value}」格式不正确，应为 YYYY-MM-DD，例如 2026-12-10。"
            ),
            Self::PlanPaused => {
                write!(formatter, "计划当前已暂停，恢复后再记录训练结果。")
            }
            Self::UnknownTemplate(id) => {
                write!(formatter, "找不到编号为「{id}」的内置计划模板。")
            }
        }
    }
}

impl std::error::Error for PlanError {}

/// Scheduling mode of a plan. `WeekdayMask` is reserved for V1.1 (ADR-0010):
/// the field is persisted so a future schema can honour it, but V1.0
/// scheduling is always sequential and never consults a calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Schedule {
    /// 按序打卡：始终练下一个未完成的训练日，漏练顺延。
    #[default]
    Sequential,
    /// 预留的星期绑定模式；V1.0 不实现，按顺序打卡的一致语义处理。
    WeekdayMask,
}

impl Schedule {
    /// Stable string persisted in `plans.json`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sequential => "sequential",
            Self::WeekdayMask => "weekday_mask",
        }
    }

    /// Parses the stable string; unknown values fall back to sequential,
    /// matching the store-wide "clamp, do not crash" loading philosophy.
    pub fn parse(value: &str) -> Self {
        match value {
            "weekday_mask" => Self::WeekdayMask,
            _ => Self::Sequential,
        }
    }

    /// Whether this build actually schedules by the mode.
    pub const fn is_implemented(self) -> bool {
        matches!(self, Self::Sequential)
    }
}

/// One exercise slot inside a training day.
///
/// Values are clamped on construction and on [`Self::sanitized`]: sets to
/// 1–5, target reps into the exercise's safe range from its
/// [`ExerciseSpec`](raiden_exercise::ExerciseSpec), rest to 60–90 s. The
/// weight note is a plain record text (for example 「当前用 4 kg」); the app
/// never computes or recommends a weight from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanExercise {
    /// Exercise shown in this slot.
    pub exercise_id: ExerciseId,
    /// Target sets in this slot (1–5).
    pub sets: u8,
    /// Target effective reps per set, clamped to the safe range.
    pub target_reps: u8,
    /// Rest between sets of this exercise (60–90 s).
    pub rest_seconds: u16,
    /// Optional personal dumbbell-weight note; pure record text.
    pub weight_note: Option<String>,
}

impl PlanExercise {
    /// Builds a slot, clamping every numeric field into its valid range.
    pub fn new(exercise_id: ExerciseId, sets: u8, target_reps: u8, rest_seconds: u16) -> Self {
        Self {
            exercise_id,
            sets,
            target_reps,
            rest_seconds,
            weight_note: None,
        }
        .sanitized()
    }

    /// Sets the free-text weight note and returns `self` for chaining.
    /// Blank notes are stored as `None`.
    pub fn with_weight_note(mut self, note: Option<String>) -> Self {
        self.weight_note = normalize_note(note);
        self
    }

    /// Clamps all fields into their documented ranges.
    pub fn sanitized(self) -> Self {
        Self {
            sets: self.sets.clamp(MIN_SETS, MAX_SETS),
            target_reps: self.exercise_id.spec().rep_range.clamp(self.target_reps),
            rest_seconds: self.rest_seconds.clamp(MIN_REST_SECONDS, MAX_REST_SECONDS),
            weight_note: normalize_note(self.weight_note),
            ..self
        }
    }
}

/// One training day: an ordered list of exercise slots plus the rest
/// between consecutive exercises of the day (default 90 s).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanDay {
    /// Exercise slots in this day, in training order (1–5 when valid).
    pub exercises: Vec<PlanExercise>,
    /// Rest between exercises of this day (60–600 s when sanitized).
    pub inter_exercise_rest_seconds: u16,
}

impl PlanDay {
    /// Builds a day from exercise slots with the default 90 s
    /// inter-exercise rest; slots are sanitized individually.
    pub fn new(exercises: Vec<PlanExercise>) -> Self {
        Self {
            exercises,
            inter_exercise_rest_seconds: DEFAULT_INTER_EXERCISE_REST_SECONDS,
        }
        .sanitized()
    }

    /// Builds a day with an explicit inter-exercise rest.
    pub fn with_inter_exercise_rest(
        exercises: Vec<PlanExercise>,
        inter_exercise_rest_seconds: u16,
    ) -> Self {
        Self {
            exercises,
            inter_exercise_rest_seconds,
        }
        .sanitized()
    }

    /// Builds a single-exercise day.
    pub fn single(exercise: PlanExercise) -> Self {
        Self::new(vec![exercise])
    }

    /// Clamps the inter-exercise rest and sanitizes every slot.
    pub fn sanitized(self) -> Self {
        Self {
            exercises: self
                .exercises
                .into_iter()
                .map(PlanExercise::sanitized)
                .collect(),
            inter_exercise_rest_seconds: self.inter_exercise_rest_seconds.clamp(
                MIN_INTER_EXERCISE_REST_SECONDS,
                MAX_INTER_EXERCISE_REST_SECONDS,
            ),
        }
    }

    /// The slot for `exercise_id`, if this day contains it.
    pub fn exercise(&self, exercise_id: ExerciseId) -> Option<&PlanExercise> {
        self.exercises
            .iter()
            .find(|slot| slot.exercise_id == exercise_id)
    }
}

/// A workout plan: a finite or repeating sequence of training days.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Stable caller-chosen identifier (`String`, aligned with the `plan_id`
    /// snapshot in `history.json` v2 from #23).
    pub id: String,
    /// Display name, trimmed.
    pub name: String,
    /// Scheduling mode; sequential in V1.0 (see [`Schedule`]).
    pub schedule: Schedule,
    /// Repeating plan: completing the last day rolls back to day 0 and
    /// counts one finished cycle instead of finishing the plan.
    pub repeats: bool,
    /// One-line rhythm hint shown next to the plan (for built-in templates
    /// this carries the suggested cadence; sequential scheduling never
    /// enforces it).
    pub description_zh: String,
    /// Built-in template id this plan was copied from, if any.
    pub source_template_id: Option<String>,
    /// Training days in order (at least one when valid).
    pub days: Vec<PlanDay>,
}

impl Plan {
    /// Builds and validates a sequential, non-repeating plan.
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        days: Vec<PlanDay>,
    ) -> Result<Self, PlanError> {
        let plan = Self {
            id: id.into(),
            name: name.into(),
            schedule: Schedule::Sequential,
            repeats: false,
            description_zh: String::new(),
            source_template_id: None,
            days,
        }
        .sanitized();
        plan.validate()?;
        Ok(plan)
    }

    /// Marks the plan as repeating (cycle rolls back to the first day).
    pub fn with_repeats(mut self, repeats: bool) -> Self {
        self.repeats = repeats;
        self
    }

    /// Sets the one-line rhythm/description text and returns `self`.
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description_zh = description.into().trim().to_string();
        self
    }

    /// Trims identifiers and sanitizes every day.
    pub fn sanitized(self) -> Self {
        Self {
            id: self.id.trim().to_string(),
            name: self.name.trim().to_string(),
            description_zh: self.description_zh.trim().to_string(),
            source_template_id: normalize_note(self.source_template_id),
            days: self.days.into_iter().map(PlanDay::sanitized).collect(),
            ..self
        }
    }

    /// Structural validation with explicit Chinese errors. Numeric ranges
    /// are handled by clamping in [`Self::sanitized`], so they never fail.
    pub fn validate(&self) -> Result<(), PlanError> {
        if self.id.trim().is_empty() {
            return Err(PlanError::EmptyId);
        }
        if self.name.trim().is_empty() {
            return Err(PlanError::EmptyName);
        }
        if self.days.is_empty() {
            return Err(PlanError::NoDays);
        }
        for (day_index, day) in self.days.iter().enumerate() {
            if day.exercises.is_empty() {
                return Err(PlanError::EmptyDay { day_index });
            }
            if day.exercises.len() > MAX_EXERCISES_PER_DAY {
                return Err(PlanError::TooManyExercises { day_index });
            }
            let mut seen: Vec<ExerciseId> = Vec::with_capacity(day.exercises.len());
            for slot in &day.exercises {
                if seen.contains(&slot.exercise_id) {
                    return Err(PlanError::DuplicateExercise {
                        day_index,
                        exercise_id: slot.exercise_id,
                    });
                }
                seen.push(slot.exercise_id);
            }
        }
        Ok(())
    }

    /// Snapshot for a history record trained under this plan. The returned
    /// `plan_id` is the plan's own `String` id, so history keeps rendering
    /// the snapshot verbatim after the plan is edited or deleted.
    pub fn snapshot(&self, day_index: usize) -> Option<PlanSnapshot> {
        self.days.get(day_index)?;
        Some(PlanSnapshot {
            plan_id: self.id.clone(),
            plan_name: self.name.clone(),
            day_index: u32::try_from(day_index).unwrap_or(u32::MAX),
        })
    }
}

/// Plan snapshot written into a training record (mirrors the `plan` field
/// of `history.json` v2, whose `plan_id` is a plain `String`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanSnapshot {
    /// Plan id at training time.
    pub plan_id: String,
    /// Plan display name at training time.
    pub plan_name: String,
    /// Zero-based training-day index (`0` is the first day).
    pub day_index: u32,
}

/// Progress of one plan. Stored per plan id inside [`PlanLibrary`], so
/// switching the active plan never discards another plan's progress.
///
/// `next_day_index` is derived state: it always points at the first day
/// that is not in `completed_days`, or at `days.len()` (one past the last
/// day) for a finished non-repeating plan. It is recomputed after every
/// mutation and on load, which keeps it consistent by construction.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlanProgress {
    next_day_index: usize,
    completed_days: BTreeSet<usize>,
    partial_sets: BTreeMap<(usize, ExerciseId), u8>,
    skipped_exercises: BTreeMap<usize, BTreeSet<ExerciseId>>,
    paused: bool,
    rest_date: Option<String>,
    completed_cycles: u32,
}

impl PlanProgress {
    /// Empty progress: first day next, nothing completed, not paused.
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds progress from persisted parts. Values are kept as given
    /// except an invalid `rest_date`, which is dropped to `None`; callers
    /// that know the owning plan should follow with
    /// [`Self::sanitized_for`].
    #[allow(
        clippy::too_many_arguments,
        reason = "positional fields mirror the persisted plans.json v1 progress entry"
    )]
    pub fn from_parts(
        next_day_index: usize,
        completed_days: BTreeSet<usize>,
        partial_sets: BTreeMap<(usize, ExerciseId), u8>,
        skipped_exercises: BTreeMap<usize, BTreeSet<ExerciseId>>,
        paused: bool,
        rest_date: Option<String>,
        completed_cycles: u32,
    ) -> Self {
        Self {
            next_day_index,
            completed_days,
            partial_sets,
            skipped_exercises,
            paused,
            rest_date: rest_date.filter(|value| is_valid_local_date(value)),
            completed_cycles,
        }
    }

    /// Drops progress pieces that no longer fit `plan` (day past the end,
    /// exercise no longer in that day, partial sets above the new target)
    /// and recomputes `next_day_index`. For a repeating plan whose days are
    /// all complete this performs the same roll-over as a recorded
    /// completion: one more cycle counted, per-day state cleared.
    pub fn sanitized_for(mut self, plan: &Plan) -> Self {
        self.rest_date = self.rest_date.filter(|value| is_valid_local_date(value));
        if !plan.repeats {
            self.completed_cycles = 0;
        }
        self.completed_days.retain(|day| *day < plan.days.len());
        self.partial_sets
            .retain(|(day_index, exercise_id), completed| {
                let Some(day) = plan.days.get(*day_index) else {
                    return false;
                };
                let Some(slot) = day.exercise(*exercise_id) else {
                    return false;
                };
                *completed = (*completed).min(slot.sets);
                *completed > 0
            });
        self.skipped_exercises.retain(|day_index, exercises| {
            let Some(day) = plan.days.get(*day_index) else {
                return false;
            };
            exercises.retain(|exercise_id| day.exercise(*exercise_id).is_some());
            !exercises.is_empty()
        });
        // An exercise with its full target done is not also skipped.
        let reached: Vec<(usize, ExerciseId)> = self
            .partial_sets
            .iter()
            .filter(|((day_index, exercise_id), completed)| {
                plan.days
                    .get(*day_index)
                    .and_then(|day| day.exercise(*exercise_id))
                    .is_some_and(|slot| **completed >= slot.sets)
            })
            .map(|(key, _)| *key)
            .collect();
        for (day_index, exercise_id) in reached {
            if let Some(skipped) = self.skipped_exercises.get_mut(&day_index) {
                skipped.remove(&exercise_id);
            }
        }
        self.skipped_exercises
            .retain(|_, exercises| !exercises.is_empty());

        if plan.repeats && !plan.days.is_empty() && self.completed_days.len() == plan.days.len() {
            self.completed_cycles = self.completed_cycles.saturating_add(1);
            self.completed_days.clear();
            self.partial_sets.clear();
            self.skipped_exercises.clear();
        }
        self.next_day_index = recomputed_next_day(&self, plan);
        self
    }

    /// Index of the next day to train; `days.len()` when a non-repeating
    /// plan is finished.
    pub fn next_day_index(&self) -> usize {
        self.next_day_index
    }

    /// Zero-based day indexes completed in the current cycle.
    pub fn completed_days(&self) -> &BTreeSet<usize> {
        &self.completed_days
    }

    /// Days completed in the current cycle (`days.len()` once finished).
    pub fn completed_count(&self) -> usize {
        self.completed_days.len()
    }

    /// Cumulative completed sets per `(day_index, exercise)` for days not
    /// yet completed; kept so a partial day can be resumed.
    pub fn partial_sets(&self) -> &BTreeMap<(usize, ExerciseId), u8> {
        &self.partial_sets
    }

    /// Completed sets recorded so far for one exercise of one day.
    pub fn partial_completed_sets(&self, day_index: usize, exercise_id: ExerciseId) -> u8 {
        self.partial_sets
            .get(&(day_index, exercise_id))
            .copied()
            .unwrap_or(0)
    }

    /// Exercises explicitly skipped per day; retained after the day
    /// completes so the day card can still show 「已跳过」.
    pub fn skipped_exercises(&self) -> &BTreeMap<usize, BTreeSet<ExerciseId>> {
        &self.skipped_exercises
    }

    /// Whether this exercise is recorded as skipped on this day.
    pub fn is_skipped(&self, day_index: usize, exercise_id: ExerciseId) -> bool {
        self.skipped_exercises
            .get(&day_index)
            .is_some_and(|set| set.contains(&exercise_id))
    }

    /// Whether the plan is explicitly paused.
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// The stored rest-day date string, if any. It is only in effect when
    /// it equals the caller-injected today (see
    /// [`PlanLibrary::is_rest_day`]).
    pub fn rest_date(&self) -> Option<&str> {
        self.rest_date.as_deref()
    }

    /// Finished cycles of a repeating plan.
    pub fn completed_cycles(&self) -> u32 {
        self.completed_cycles
    }
}

fn recomputed_next_day(progress: &PlanProgress, plan: &Plan) -> usize {
    let first_incomplete =
        (0..plan.days.len()).find(|day_index| !progress.completed_days.contains(day_index));
    match first_incomplete {
        Some(day_index) => day_index,
        None => {
            if plan.repeats {
                // A repeating plan rolls over instead of ending; callers
                // clear the completed set at roll-over, so reaching this
                // arm means the first day of the next cycle is next.
                0
            } else {
                plan.days.len()
            }
        }
    }
}

/// How a training attempt ran. The day-completion verdict is identical for
/// both modes — `demo_only` (无识别伴练) sets count toward completion exactly
/// like assessed sets; the mode only matters for the caller's history
/// record (badge and trend exclusion).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptMode {
    /// Pose assessment ran.
    Assessed,
    /// 无识别伴练：用户手动确认完成本组。
    DemoOnly,
}

/// One exercise's outcome inside a recorded day attempt.
///
/// `completed_sets` is the cumulative number of sets completed for this
/// exercise on this day across resumed (续练) sessions, as aggregated by
/// the flow layer — not just the sets of the latest sub-session. A skipped
/// exercise records no sets: `skipped` wins over any set count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExerciseAttempt {
    /// Exercise that was attempted.
    pub exercise_id: ExerciseId,
    /// Cumulative completed sets for this day (ignored when `skipped`).
    pub completed_sets: u8,
    /// The user explicitly skipped this exercise today.
    pub skipped: bool,
}

impl ExerciseAttempt {
    /// Reports `completed_sets` cumulative sets done, not skipped.
    pub fn completed(exercise_id: ExerciseId, completed_sets: u8) -> Self {
        Self {
            exercise_id,
            completed_sets,
            skipped: false,
        }
    }

    /// Reports the exercise as explicitly skipped (no sets recorded).
    pub fn skipped(exercise_id: ExerciseId) -> Self {
        Self {
            exercise_id,
            completed_sets: 0,
            skipped: true,
        }
    }
}

/// Result of recording one day attempt through
/// [`PlanLibrary::record_day_attempt`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayAttemptResult {
    /// Day that was attempted (zero-based).
    pub day_index: usize,
    /// Mode the attempt ran in (echoed for history badging).
    pub mode: AttemptMode,
    /// Whether the day counts as completed after this attempt. Replaying
    /// an already completed day also reports `true`.
    pub day_completed: bool,
    /// Whether this attempt newly counted the day (replays and repeat
    /// completions within one cycle report `false`).
    pub newly_completed: bool,
    /// Whether a non-repeating plan is now finished.
    pub finished: bool,
    /// Completed cycles of a repeating plan after this attempt.
    pub completed_cycles: u32,
    /// Next day index after this attempt (`days.len()` when finished).
    pub next_day_index: usize,
    /// Attempts that should produce a history record: not skipped and at
    /// least one completed set (0 组不产生历史记录).
    pub recordable: Vec<ExerciseAttempt>,
}

/// Per-day card state for the plan page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayStatus {
    /// Already completed in the current cycle.
    Completed,
    /// The next day to train (今日待练).
    Next,
    /// Still waiting behind the next day.
    Upcoming,
}

/// Plan-page card state of one training day (ADR-0010 lists four labels:
/// 已完成 / 今日待练 / 后续 / 已跳过).
///
/// `Skipped` is a derived, display-only state: every exercise of the day was
/// explicitly skipped and the day is therefore still incomplete. Scheduling is
/// untouched — the pointer still waits on that day, so the card can still be
/// started/补练. `Completed` wins over `Skipped` because a completed day keeps
/// its skipped-exercise markers only as a badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayCardStatus {
    /// Already completed in the current cycle.
    Completed,
    /// The next day to train (今日待练).
    Next,
    /// Still waiting behind the next day.
    Upcoming,
    /// Every exercise was explicitly skipped; the day is not completed.
    Skipped,
}

/// Per-exercise state inside a day, for plan-page cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExerciseStatus {
    /// Nothing recorded yet.
    Pending,
    /// Some sets done, target not reached; can be resumed.
    Partial {
        /// Cumulative completed sets so far.
        completed_sets: u8,
        /// Target sets for this slot.
        target_sets: u8,
    },
    /// Target sets reached.
    TargetReached,
    /// Explicitly skipped.
    Skipped,
}

/// What the home card shows for the active plan on an injected today.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TodayState<'a> {
    /// No plan is active.
    NoActivePlan,
    /// Today was set as a rest day: hide the task card, change nothing.
    RestDay,
    /// The active plan is paused.
    Paused,
    /// A non-repeating plan has every day completed.
    Finished,
    /// The next training day is ready to start.
    TrainingDay {
        /// Zero-based index of the next day.
        day_index: usize,
        /// The day itself.
        day: &'a PlanDay,
    },
}

/// The user-plan library plus per-plan progress and the single active plan.
///
/// Invariants enforced by every mutating method: at most
/// [`MAX_CUSTOM_PLANS`] plans, unique ids, at most one active plan, and
/// progress that always fits its owning plan.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlanLibrary {
    plans: Vec<Plan>,
    progress: BTreeMap<String, PlanProgress>,
    active_plan_id: Option<String>,
}

impl PlanLibrary {
    /// Empty library: no plans, no active plan.
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuilds a library from already-validated parts (the persistence
    /// layer's loading path). Plans are sanitized, validated, capped at
    /// [`MAX_CUSTOM_PLANS`] with first-wins id de-duplication, progress
    /// entries for unknown plans are dropped, and a dangling active id
    /// becomes `None`.
    pub fn from_parts(
        plans: Vec<Plan>,
        active_plan_id: Option<String>,
        progress: BTreeMap<String, PlanProgress>,
    ) -> Self {
        let mut library = Self::default();
        for plan in plans {
            if library.plans.len() >= MAX_CUSTOM_PLANS {
                break;
            }
            let plan = plan.sanitized();
            if plan.validate().is_err()
                || library.plans.iter().any(|existing| existing.id == plan.id)
            {
                continue;
            }
            library.plans.push(plan);
        }
        for plan in &library.plans {
            let entry = progress
                .get(&plan.id)
                .cloned()
                .unwrap_or_default()
                .sanitized_for(plan);
            library.progress.insert(plan.id.clone(), entry);
        }
        library.active_plan_id =
            active_plan_id.filter(|id| library.plans.iter().any(|plan| &plan.id == id));
        library
    }

    /// All user plans in insertion order (templates are not included).
    pub fn plans(&self) -> &[Plan] {
        &self.plans
    }

    /// Number of user plans.
    pub fn len(&self) -> usize {
        self.plans.len()
    }

    /// Whether there are no user plans.
    pub fn is_empty(&self) -> bool {
        self.plans.is_empty()
    }

    /// One plan by id.
    pub fn plan(&self, plan_id: &str) -> Option<&Plan> {
        self.plans.iter().find(|plan| plan.id == plan_id)
    }

    /// Id of the single active plan, if any.
    pub fn active_plan_id(&self) -> Option<&str> {
        self.active_plan_id.as_deref()
    }

    /// The single active plan, if any.
    pub fn active_plan(&self) -> Option<&Plan> {
        self.active_plan_id.as_deref().and_then(|id| self.plan(id))
    }

    /// Progress of one plan, if the plan exists.
    pub fn progress_for(&self, plan_id: &str) -> Option<&PlanProgress> {
        self.plan(plan_id)?;
        self.progress.get(plan_id)
    }

    /// All per-plan progress entries, keyed by plan id (sorted).
    pub fn progress(&self) -> &BTreeMap<String, PlanProgress> {
        &self.progress
    }

    fn progress_mut(&mut self, plan_id: &str) -> Result<&mut PlanProgress, PlanError> {
        if self.plan(plan_id).is_none() {
            return Err(PlanError::NotFound(plan_id.to_string()));
        }
        Ok(self.progress.entry(plan_id.to_string()).or_default())
    }

    fn ensure_progress(&mut self, plan_id: &str) {
        self.progress.entry(plan_id.to_string()).or_default();
    }

    /// Adds a user plan. Fails with a named Chinese error when the plan is
    /// structurally invalid, its id is taken, or the
    /// [`MAX_CUSTOM_PLANS`] limit is already reached.
    pub fn add_plan(&mut self, plan: Plan) -> Result<&Plan, PlanError> {
        let plan = plan.sanitized();
        plan.validate()?;
        if self.plans.iter().any(|existing| existing.id == plan.id) {
            return Err(PlanError::DuplicateId(plan.id.clone()));
        }
        if self.plans.len() >= MAX_CUSTOM_PLANS {
            return Err(PlanError::LimitExceeded);
        }
        self.plans.push(plan);
        let index = self.plans.len() - 1;
        let id = self.plans[index].id.clone();
        self.ensure_progress(&id);
        Ok(&self.plans[index])
    }

    /// Creates a sequential custom plan and adds it to the library.
    pub fn create_plan(
        &mut self,
        id: impl Into<String>,
        name: impl Into<String>,
        days: Vec<PlanDay>,
    ) -> Result<&Plan, PlanError> {
        self.add_plan(Plan::new(id, name, days)?)
    }

    /// Replaces a plan's definition (same id). Its progress is kept and
    /// sanitized against the new shape; the active selection is unchanged.
    /// Training history is never touched by plan edits.
    pub fn update_plan(&mut self, plan_id: &str, updated: Plan) -> Result<&Plan, PlanError> {
        let index = self
            .plans
            .iter()
            .position(|plan| plan.id == plan_id)
            .ok_or_else(|| PlanError::NotFound(plan_id.to_string()))?;
        let updated = updated.sanitized();
        if updated.id != plan_id {
            return Err(PlanError::IdMismatch);
        }
        updated.validate()?;
        let sanitized_progress = self
            .progress_for(plan_id)
            .cloned()
            .unwrap_or_default()
            .sanitized_for(&updated);
        self.plans[index] = updated;
        self.progress
            .insert(plan_id.to_string(), sanitized_progress);
        Ok(&self.plans[index])
    }

    /// Copies a plan under a new id (name gains a 「副本」 suffix) with
    /// fresh progress. The copy is not activated and counts toward the
    /// limit like any user plan.
    pub fn copy_plan(
        &mut self,
        source_id: &str,
        new_id: impl Into<String>,
    ) -> Result<&Plan, PlanError> {
        let mut copy = self
            .plan(source_id)
            .cloned()
            .ok_or_else(|| PlanError::NotFound(source_id.to_string()))?;
        copy.id = new_id.into();
        copy.name = format!("{}（副本）", copy.name);
        self.add_plan(copy)
    }

    /// Deletes a plan and its progress. Deleting the active plan clears
    /// the active selection. Local training history is not touched: its
    /// records keep their plan snapshots and remain displayable.
    pub fn delete_plan(&mut self, plan_id: &str) -> Result<Plan, PlanError> {
        let index = self
            .plans
            .iter()
            .position(|plan| plan.id == plan_id)
            .ok_or_else(|| PlanError::NotFound(plan_id.to_string()))?;
        let removed = self.plans.remove(index);
        self.progress.remove(plan_id);
        if self.active_plan_id.as_deref() == Some(plan_id) {
            self.active_plan_id = None;
        }
        Ok(removed)
    }

    /// Activates a plan, replacing any previously active one (同一时刻最多
    /// 一个激活计划）. The previous plan's progress is retained verbatim.
    pub fn activate_plan(&mut self, plan_id: &str) -> Result<&Plan, PlanError> {
        let index = self
            .plans
            .iter()
            .position(|plan| plan.id == plan_id)
            .ok_or_else(|| PlanError::NotFound(plan_id.to_string()))?;
        self.active_plan_id = Some(plan_id.to_string());
        self.ensure_progress(plan_id);
        Ok(&self.plans[index])
    }

    /// Switches the active plan; identical to [`Self::activate_plan`].
    pub fn switch_plan(&mut self, plan_id: &str) -> Result<&Plan, PlanError> {
        self.activate_plan(plan_id)
    }

    /// Adds a copy of a built-in template under a caller-chosen id and
    /// activates it. The template itself is never stored or counted; the
    /// copy counts toward [`MAX_CUSTOM_PLANS`], and later edits of the copy
    /// do not affect the template. Progress is keyed by the copy's id,
    /// which the caller chooses once and the store persists, so a restart
    /// can never orphan it.
    pub fn enable_template(
        &mut self,
        template_id: &str,
        new_plan_id: impl Into<String>,
    ) -> Result<&Plan, PlanError> {
        let plan = instantiate_template(template_id, new_plan_id)?;
        let copy_id = plan.id.clone();
        self.add_plan(plan)?;
        self.activate_plan(&copy_id)
    }

    /// Pauses or resumes a plan. Resuming leaves `next_day_index` exactly
    /// where it was: the user returns to the same training day.
    pub fn set_paused(&mut self, plan_id: &str, paused: bool) -> Result<(), PlanError> {
        self.progress_mut(plan_id)?.paused = paused;
        Ok(())
    }

    /// Sets 「今日设为休息日」 for the injected local date. This changes no
    /// scheduling state at all — only the stored date string — and is only
    /// honoured while it equals the caller's today.
    pub fn set_rest_day(&mut self, plan_id: &str, today: &str) -> Result<(), PlanError> {
        if !is_valid_local_date(today) {
            return Err(PlanError::InvalidDate(today.to_string()));
        }
        self.progress_mut(plan_id)?.rest_date = Some(today.to_string());
        Ok(())
    }

    /// Whether `today` (caller-injected `YYYY-MM-DD`) is this plan's rest
    /// day. A stored rest date stops matching as soon as the injected date
    /// moves on, so a rest day can never become a permanent state.
    pub fn is_rest_day(&self, plan_id: &str, today: &str) -> bool {
        self.progress_for(plan_id)
            .and_then(|progress| progress.rest_date())
            .is_some_and(|rest_date| rest_date == today)
    }

    /// Clears a stored rest date that is no longer the injected today.
    /// Returns whether anything was cleared.
    pub fn clear_rest_date_if_not_today(&mut self, plan_id: &str, today: &str) -> bool {
        let Some(progress) = self.progress.get_mut(plan_id) else {
            return false;
        };
        match &progress.rest_date {
            Some(date) if date != today => {
                progress.rest_date = None;
                true
            }
            _ => false,
        }
    }

    /// Resets a plan's progress: completed days, partial sets, skipped
    /// exercises and cycle counts are cleared and the next day returns to
    /// the first day. The paused flag and any rest date are retained.
    pub fn reset_progress(&mut self, plan_id: &str) -> Result<(), PlanError> {
        let progress = self.progress_mut(plan_id)?;
        let paused = progress.paused;
        let rest_date = progress.rest_date.clone();
        *progress = PlanProgress {
            paused,
            rest_date,
            ..PlanProgress::default()
        };
        Ok(())
    }

    /// The plan's next training day, if any remains in this cycle.
    pub fn next_day(&self, plan_id: &str) -> Option<(usize, &PlanDay)> {
        let plan = self.plan(plan_id)?;
        let progress = self.progress_for(plan_id)?;
        if is_finished(plan, progress) {
            return None;
        }
        let day_index = progress.next_day_index();
        plan.days.get(day_index).map(|day| (day_index, day))
    }

    /// Whether a non-repeating plan has every day completed. Repeating
    /// plans never finish.
    pub fn is_finished(&self, plan_id: &str) -> bool {
        self.plan(plan_id).is_some_and(|plan| {
            self.progress_for(plan_id)
                .is_some_and(|progress| is_finished(plan, progress))
        })
    }

    /// Card state of one day of one plan.
    pub fn day_status(&self, plan_id: &str, day_index: usize) -> Option<DayStatus> {
        let plan = self.plan(plan_id)?;
        plan.days.get(day_index)?;
        let progress = self.progress_for(plan_id)?;
        if progress.completed_days().contains(&day_index) {
            Some(DayStatus::Completed)
        } else if progress.next_day_index() == day_index && !is_finished(plan, progress) {
            Some(DayStatus::Next)
        } else {
            Some(DayStatus::Upcoming)
        }
    }

    /// Display-only four-state card status of one day, including 「已跳过」.
    /// This never changes scheduling: an all-skipped day is still the next
    /// day until it is completed or the plan is reset.
    pub fn day_card_status(&self, plan_id: &str, day_index: usize) -> Option<DayCardStatus> {
        let plan = self.plan(plan_id)?;
        let day = plan.days.get(day_index)?;
        let progress = self.progress_for(plan_id)?;
        if progress.completed_days().contains(&day_index) {
            return Some(DayCardStatus::Completed);
        }
        if !day.exercises.is_empty()
            && day
                .exercises
                .iter()
                .all(|slot| progress.is_skipped(day_index, slot.exercise_id))
        {
            return Some(DayCardStatus::Skipped);
        }
        if progress.next_day_index() == day_index && !is_finished(plan, progress) {
            Some(DayCardStatus::Next)
        } else {
            Some(DayCardStatus::Upcoming)
        }
    }

    /// State of one exercise slot inside a day.
    pub fn exercise_status(
        &self,
        plan_id: &str,
        day_index: usize,
        exercise_id: ExerciseId,
    ) -> Option<ExerciseStatus> {
        let plan = self.plan(plan_id)?;
        let slot = plan.days.get(day_index)?.exercise(exercise_id)?;
        let progress = self.progress_for(plan_id)?;
        if progress.is_skipped(day_index, exercise_id) {
            return Some(ExerciseStatus::Skipped);
        }
        if progress.completed_days().contains(&day_index) {
            return Some(ExerciseStatus::TargetReached);
        }
        let completed = progress.partial_completed_sets(day_index, exercise_id);
        if completed >= slot.sets {
            Some(ExerciseStatus::TargetReached)
        } else if completed > 0 {
            Some(ExerciseStatus::Partial {
                completed_sets: completed,
                target_sets: slot.sets,
            })
        } else {
            Some(ExerciseStatus::Pending)
        }
    }

    /// Home-card state of the active plan for the injected today. A rest
    /// day hides the task for that date only; a paused plan stays paused;
    /// neither moves `next_day_index`.
    pub fn today_state(&self, today: &str) -> TodayState<'_> {
        let Some(plan) = self.active_plan() else {
            return TodayState::NoActivePlan;
        };
        let plan_id = plan.id.clone();
        let Some(progress) = self.progress_for(&plan_id) else {
            return TodayState::NoActivePlan;
        };
        if progress.rest_date() == Some(today) {
            return TodayState::RestDay;
        }
        if progress.paused() {
            return TodayState::Paused;
        }
        if is_finished(plan, progress) {
            return TodayState::Finished;
        }
        match plan.days.get(progress.next_day_index()) {
            Some(day) => TodayState::TrainingDay {
                day_index: progress.next_day_index(),
                day,
            },
            None => TodayState::Finished,
        }
    }

    /// Records the outcome of training one day and updates progress.
    ///
    /// Completion rule (ADR-0010): the day completes when at least one
    /// exercise reached its target sets and every non-skipped exercise
    /// reached its target. Skipped exercises record no sets. An exercise
    /// omitted from `attempts` keeps its previously recorded partial sets
    /// (or lack of them, which blocks completion). Recording a partial
    /// attempt keeps the cumulative partial sets so the day can be resumed;
    /// replaying an already completed day writes history through the
    /// caller's `recordable` list but never counts the day twice. For a
    /// repeating plan, completing the last day of a cycle counts one cycle
    /// and rolls back to the first day.
    ///
    /// # Errors
    /// Unknown plan or day, an exercise that is not part of the day,
    /// duplicate attempt entries, or a paused plan.
    pub fn record_day_attempt(
        &mut self,
        plan_id: &str,
        day_index: usize,
        mode: AttemptMode,
        attempts: &[ExerciseAttempt],
    ) -> Result<DayAttemptResult, PlanError> {
        let plan = self
            .plan(plan_id)
            .cloned()
            .ok_or_else(|| PlanError::NotFound(plan_id.to_string()))?;
        let day = plan
            .days
            .get(day_index)
            .ok_or(PlanError::DayOutOfRange { day_index })?
            .clone();
        if self.progress_for(plan_id).is_some_and(PlanProgress::paused) {
            return Err(PlanError::PlanPaused);
        }
        // Validate the whole attempt before mutating anything.
        let mut seen: Vec<ExerciseId> = Vec::with_capacity(attempts.len());
        for attempt in attempts {
            if seen.contains(&attempt.exercise_id) {
                return Err(PlanError::DuplicateAttempt {
                    exercise_id: attempt.exercise_id,
                });
            }
            seen.push(attempt.exercise_id);
            if day.exercise(attempt.exercise_id).is_none() {
                return Err(PlanError::ExerciseNotInDay {
                    day_index,
                    exercise_id: attempt.exercise_id,
                });
            }
        }

        let progress = self.progress_mut(plan_id)?;
        let was_completed = progress.completed_days.contains(&day_index);
        for slot in &day.exercises {
            let attempt = attempts
                .iter()
                .find(|attempt| attempt.exercise_id == slot.exercise_id);
            match attempt {
                Some(attempt) if attempt.skipped => {
                    progress
                        .skipped_exercises
                        .entry(day_index)
                        .or_default()
                        .insert(slot.exercise_id);
                    progress.partial_sets.remove(&(day_index, slot.exercise_id));
                }
                Some(attempt) => {
                    if let Some(skipped) = progress.skipped_exercises.get_mut(&day_index) {
                        skipped.remove(&slot.exercise_id);
                    }
                    if attempt.completed_sets > 0 {
                        progress.partial_sets.insert(
                            (day_index, slot.exercise_id),
                            attempt.completed_sets.min(slot.sets),
                        );
                    } else {
                        progress.partial_sets.remove(&(day_index, slot.exercise_id));
                    }
                }
                None => {}
            }
        }
        progress
            .skipped_exercises
            .retain(|_, exercises| !exercises.is_empty());

        let completed_now = day_is_completed(&day, progress, day_index);
        let mut newly_completed = false;
        if completed_now {
            // Partial sets of a completed day are consumed; the skipped
            // record is retained so the day card can show 「已跳过」.
            progress
                .partial_sets
                .retain(|(day_of, _), _| *day_of != day_index);
            if !was_completed {
                newly_completed = true;
                progress.completed_days.insert(day_index);
                if plan.repeats && progress.completed_days.len() == plan.days.len() {
                    progress.completed_cycles = progress.completed_cycles.saturating_add(1);
                    progress.completed_days.clear();
                    progress.partial_sets.clear();
                    progress.skipped_exercises.clear();
                }
            }
        }
        progress.next_day_index = recomputed_next_day(progress, &plan);
        let finished = is_finished(&plan, progress);
        Ok(DayAttemptResult {
            day_index,
            mode,
            day_completed: completed_now,
            newly_completed,
            finished,
            completed_cycles: progress.completed_cycles,
            next_day_index: progress.next_day_index,
            recordable: attempts
                .iter()
                .copied()
                .filter(|attempt| !attempt.skipped && attempt.completed_sets > 0)
                .collect(),
        })
    }
}

/// Day-completion verdict: a day already in the completed set stays
/// completed (a partial replay cannot un-complete it); otherwise at least
/// one exercise reached its target and every exercise either reached its
/// target or was explicitly skipped.
pub fn day_is_completed(day: &PlanDay, progress: &PlanProgress, day_index: usize) -> bool {
    if progress.completed_days().contains(&day_index) {
        return true;
    }
    let mut any_reached = false;
    for slot in &day.exercises {
        if progress.is_skipped(day_index, slot.exercise_id) {
            continue;
        }
        if progress.partial_completed_sets(day_index, slot.exercise_id) >= slot.sets {
            any_reached = true;
        } else {
            return false;
        }
    }
    any_reached
}

/// Whether every day of a non-repeating plan is completed.
pub fn is_finished(plan: &Plan, progress: &PlanProgress) -> bool {
    !plan.repeats && !plan.days.is_empty() && progress.completed_days().len() == plan.days.len()
}

/// All three built-in templates, in display order. Zero configuration:
/// enable any of them as-is through [`PlanLibrary::enable_template`].
pub fn builtin_templates() -> Vec<Plan> {
    vec![
        builtin_squat_7d(),
        builtin_lower_weekly(),
        builtin_fullbody_circuit(),
    ]
}

/// One built-in template by its stable id.
pub fn builtin_template(template_id: &str) -> Option<Plan> {
    match template_id {
        BUILTIN_SQUAT_7D_ID => Some(builtin_squat_7d()),
        BUILTIN_LOWER_WEEKLY_ID => Some(builtin_lower_weekly()),
        BUILTIN_FULLBODY_CIRCUIT_ID => Some(builtin_fullbody_circuit()),
        _ => None,
    }
}

/// Copies a built-in template under a new caller-chosen id. Editing the
/// copy never affects the template.
pub fn instantiate_template(
    template_id: &str,
    new_plan_id: impl Into<String>,
) -> Result<Plan, PlanError> {
    let new_plan_id = new_plan_id.into();
    if new_plan_id.trim().is_empty() {
        return Err(PlanError::EmptyId);
    }
    let mut plan = builtin_template(template_id)
        .ok_or_else(|| PlanError::UnknownTemplate(template_id.to_string()))?;
    plan.id = new_plan_id.trim().to_string();
    plan.source_template_id = Some(template_id.to_string());
    Ok(plan)
}

fn builtin_squat_7d() -> Plan {
    // 7 天高脚杯深蹲入门：4 个训练日，从 2 组×8 次渐进到 3 组×10 次。
    // 「隔日 1 练」只是建议节奏文案，按序打卡不绑星期。
    let squat = |sets: u8, target_reps: u8| {
        PlanDay::single(PlanExercise::new(
            ExerciseId::GobletSquat,
            sets,
            target_reps,
            60,
        ))
    };
    Plan {
        id: BUILTIN_SQUAT_7D_ID.to_string(),
        name: "7 天高脚杯深蹲入门计划".to_string(),
        schedule: Schedule::Sequential,
        repeats: false,
        description_zh:
            "建议隔日练一次，也可以按自己的节奏顺延；从 2 组×8 次开始，逐步到 3 组×10 次。"
                .to_string(),
        source_template_id: None,
        days: vec![squat(2, 8), squat(2, 10), squat(3, 8), squat(3, 10)],
    }
    .sanitized()
}

fn builtin_lower_weekly() -> Plan {
    // 日常下肢巩固周计划：3 个训练日循环，固定 3 组×10 次（安全范围
    // 8–12 内偏保守），可自行进阶到 10–12 次。
    let squat = PlanExercise::new(ExerciseId::GobletSquat, 3, 10, 60);
    let lunge = PlanExercise::new(ExerciseId::ReverseLunge, 3, 10, 60);
    Plan {
        id: BUILTIN_LOWER_WEEKLY_ID.to_string(),
        name: "日常下肢巩固周计划".to_string(),
        schedule: Schedule::Sequential,
        repeats: false,
        description_zh:
            "每周练 3 次的节奏建议（按序完成，不绑定星期）；固定 3 组×10 次，可进阶到 10–12 次。"
                .to_string(),
        source_template_id: None,
        days: vec![
            PlanDay::single(squat.clone()),
            PlanDay::single(lunge.clone()),
            PlanDay::with_inter_exercise_rest(vec![squat, lunge], 90),
        ],
    }
    .sanitized()
}

fn builtin_fullbody_circuit() -> Plan {
    // 基础全身哑铃 3 动作循环：1 个训练日含深蹲+推举+弯举，动作间休息
    // 90 秒；循环计划，完成一轮后回到第一天并累加循环次数。
    Plan {
        id: BUILTIN_FULLBODY_CIRCUIT_ID.to_string(),
        name: "基础全身哑铃循环计划".to_string(),
        schedule: Schedule::Sequential,
        repeats: true,
        description_zh:
            "一个训练日内依次完成深蹲、推举、弯举，动作间休息 90 秒；完成一轮后从第一天重新开始。"
                .to_string(),
        source_template_id: None,
        days: vec![PlanDay::with_inter_exercise_rest(
            vec![
                PlanExercise::new(ExerciseId::GobletSquat, 3, 10, 60),
                PlanExercise::new(ExerciseId::StandingPress, 3, 10, 60),
                PlanExercise::new(ExerciseId::BicepsCurl, 3, 10, 60),
            ],
            90,
        )],
    }
    .sanitized()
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

/// Validates a caller-injected local date string (`YYYY-MM-DD`) with pure
/// calendar arithmetic — no system clock, no date library. February has 29
/// days in leap years.
pub fn is_valid_local_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let digits = |range: std::ops::Range<usize>| -> Option<u32> {
        let mut result: u32 = 0;
        for &byte in &bytes[range] {
            if !byte.is_ascii_digit() {
                return None;
            }
            result = result * 10 + u32::from(byte - b'0');
        }
        Some(result)
    };
    let (Some(year), Some(month), Some(day)) = (digits(0..4), digits(5..7), digits(8..10)) else {
        return false;
    };
    if year == 0 || !(1..=12).contains(&month) {
        return false;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        _ => 28,
    };
    (1..=days_in_month).contains(&day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_exercise::ExerciseId::{
        BicepsCurl, GobletSquat, LateralRaise, ReverseLunge, StandingPress,
    };

    fn exercise(sets: u8, target_reps: u8, rest_seconds: u16) -> PlanExercise {
        PlanExercise::new(GobletSquat, sets, target_reps, rest_seconds)
    }

    fn day(exercise_id: ExerciseId, sets: u8, target_reps: u8) -> PlanDay {
        PlanDay::single(PlanExercise::new(exercise_id, sets, target_reps, 60))
    }

    fn simple_plan(id: &str, days: Vec<PlanDay>) -> Plan {
        Plan::new(id, format!("计划-{id}"), days).unwrap()
    }

    fn library_with(plan: Plan) -> PlanLibrary {
        let mut library = PlanLibrary::new();
        library.add_plan(plan).unwrap();
        library
    }

    #[test]
    fn exercise_slots_clamp_sets_reps_and_rest_at_both_ends() {
        let low = PlanExercise::new(GobletSquat, 0, 2, 10);
        assert_eq!((low.sets, low.target_reps, low.rest_seconds), (1, 8, 60));
        let high = PlanExercise::new(GobletSquat, 6, 30, 200);
        assert_eq!(
            (high.sets, high.target_reps, high.rest_seconds),
            (5, 12, 90)
        );
        // Boundary values pass through unchanged.
        let edge = PlanExercise::new(GobletSquat, 5, 12, 90);
        assert_eq!(
            (edge.sets, edge.target_reps, edge.rest_seconds),
            (5, 12, 90)
        );
        let edge = PlanExercise::new(GobletSquat, 1, 8, 60);
        assert_eq!((edge.sets, edge.target_reps, edge.rest_seconds), (1, 8, 60));
        // Each exercise clamps to its own safe range.
        assert_eq!(PlanExercise::new(BicepsCurl, 3, 99, 60).target_reps, 15);
        assert_eq!(PlanExercise::new(BicepsCurl, 3, 1, 60).target_reps, 8);
        assert_eq!(PlanExercise::new(LateralRaise, 3, 1, 60).target_reps, 10);
        assert_eq!(PlanExercise::new(LateralRaise, 3, 99, 60).target_reps, 15);
        assert_eq!(PlanExercise::new(StandingPress, 3, 99, 60).target_reps, 12);
    }

    #[test]
    fn weight_note_is_plain_trimmed_text() {
        let noted = exercise(3, 10, 60).with_weight_note(Some("  当前用 4 kg  ".to_string()));
        assert_eq!(noted.weight_note.as_deref(), Some("当前用 4 kg"));
        let blank = exercise(3, 10, 60).with_weight_note(Some("   ".to_string()));
        assert_eq!(blank.weight_note, None);
        let none = exercise(3, 10, 60).with_weight_note(None);
        assert_eq!(none.weight_note, None);
    }

    #[test]
    fn template_a_progresses_two_by_eight_to_three_by_ten() {
        let template = builtin_template(BUILTIN_SQUAT_7D_ID).unwrap();
        assert_eq!(template.id, "builtin_squat_7d");
        assert!(!template.repeats);
        assert_eq!(template.days.len(), 4);
        let shape: Vec<(u8, u8)> = template
            .days
            .iter()
            .map(|day| {
                assert_eq!(day.exercises.len(), 1);
                (day.exercises[0].sets, day.exercises[0].target_reps)
            })
            .collect();
        assert_eq!(shape, vec![(2, 8), (2, 10), (3, 8), (3, 10)]);
        assert!(
            template
                .days
                .iter()
                .all(|day| day.exercises[0].exercise_id == GobletSquat)
        );
        assert!(
            template
                .days
                .iter()
                .all(|day| day.exercises[0].rest_seconds == 60)
        );
        assert!(template.description_zh.contains("隔日"));
    }

    #[test]
    fn template_b_is_three_lower_body_days_at_three_by_ten() {
        let template = builtin_template(BUILTIN_LOWER_WEEKLY_ID).unwrap();
        assert_eq!(template.id, "builtin_lower_weekly");
        assert_eq!(template.days.len(), 3);
        let ids: Vec<Vec<ExerciseId>> = template
            .days
            .iter()
            .map(|day| day.exercises.iter().map(|slot| slot.exercise_id).collect())
            .collect();
        assert_eq!(
            ids,
            vec![
                vec![GobletSquat],
                vec![ReverseLunge],
                vec![GobletSquat, ReverseLunge]
            ]
        );
        assert!(template.days.iter().all(|day| {
            day.exercises
                .iter()
                .all(|slot| slot.sets == 3 && slot.target_reps == 10)
        }));
        assert_eq!(template.days[2].inter_exercise_rest_seconds, 90);
        assert!(template.description_zh.contains("可进阶到 10–12 次"));
    }

    #[test]
    fn template_c_is_one_repeating_full_body_day_with_ninety_second_rests() {
        let template = builtin_template(BUILTIN_FULLBODY_CIRCUIT_ID).unwrap();
        assert_eq!(template.id, "builtin_fullbody_circuit");
        assert!(template.repeats, "template C is a looping plan");
        assert_eq!(template.days.len(), 1);
        let day = &template.days[0];
        let ids: Vec<ExerciseId> = day.exercises.iter().map(|slot| slot.exercise_id).collect();
        assert_eq!(ids, vec![GobletSquat, StandingPress, BicepsCurl]);
        assert!(
            day.exercises
                .iter()
                .all(|slot| slot.sets == 3 && slot.target_reps == 10 && slot.rest_seconds == 60)
        );
        assert_eq!(day.inter_exercise_rest_seconds, 90);
    }

    #[test]
    fn templates_are_zero_config_valid_and_deterministic() {
        let first = builtin_templates();
        let second = builtin_templates();
        assert_eq!(first, second, "same input, same templates");
        assert_eq!(first.len(), 3);
        for template in &first {
            assert!(template.validate().is_ok());
            assert_eq!(template.schedule, Schedule::Sequential);
            assert!(template.schedule.is_implemented());
        }
        assert_eq!(
            first
                .iter()
                .map(|plan| plan.id.as_str())
                .collect::<Vec<_>>(),
            vec![
                BUILTIN_SQUAT_7D_ID,
                BUILTIN_LOWER_WEEKLY_ID,
                BUILTIN_FULLBODY_CIRCUIT_ID
            ]
        );
    }

    #[test]
    fn instantiating_a_template_copies_it_without_touching_the_template() {
        let mut copy = instantiate_template(BUILTIN_SQUAT_7D_ID, "my-start").unwrap();
        assert_eq!(copy.id, "my-start");
        assert_eq!(
            copy.source_template_id.as_deref(),
            Some(BUILTIN_SQUAT_7D_ID)
        );
        copy.days[0].exercises[0].sets = 5;
        copy.name = "改过的副本".to_string();
        let fresh = builtin_template(BUILTIN_SQUAT_7D_ID).unwrap();
        assert_eq!(fresh.days[0].exercises[0].sets, 2);
        assert_ne!(fresh.name, "改过的副本");
        assert!(instantiate_template("nope", "x").is_err());
        assert_eq!(
            instantiate_template(BUILTIN_SQUAT_7D_ID, "  ").unwrap_err(),
            PlanError::EmptyId
        );
    }

    #[test]
    fn structural_problems_return_named_chinese_errors() {
        assert_eq!(
            Plan::new("p", "  ", vec![day(GobletSquat, 3, 10)]).unwrap_err(),
            PlanError::EmptyName
        );
        assert_eq!(Plan::new("p", "名", vec![]).unwrap_err(), PlanError::NoDays);
        assert_eq!(
            Plan::new("p", "名", vec![PlanDay::new(vec![])]).unwrap_err(),
            PlanError::EmptyDay { day_index: 0 }
        );
        let six: Vec<PlanExercise> = ExerciseId::ALL
            .iter()
            .chain(ExerciseId::ALL.iter())
            .take(6)
            .map(|id| PlanExercise::new(*id, 3, 10, 60))
            .collect();
        // Six slots also duplicate, but the size error fires first.
        assert_eq!(
            Plan::new("p", "名", vec![PlanDay::new(six)]).unwrap_err(),
            PlanError::TooManyExercises { day_index: 0 }
        );
        assert_eq!(
            Plan::new(
                "p",
                "名",
                vec![PlanDay::new(vec![exercise(3, 10, 60), exercise(2, 8, 60)])]
            )
            .unwrap_err(),
            PlanError::DuplicateExercise {
                day_index: 0,
                exercise_id: GobletSquat
            }
        );
        let message = Plan::new("p", " ", vec![]).unwrap_err().to_string();
        assert!(message.contains("不能为空"), "{message}");
    }

    #[test]
    fn custom_plan_limit_twenty_returns_an_explicit_chinese_error() {
        let mut library = PlanLibrary::new();
        for index in 0..MAX_CUSTOM_PLANS {
            library
                .add_plan(simple_plan(
                    &format!("custom-{index}"),
                    vec![day(GobletSquat, 3, 10)],
                ))
                .unwrap();
        }
        assert_eq!(library.len(), 20);
        let error = library
            .add_plan(simple_plan("custom-20", vec![day(GobletSquat, 3, 10)]))
            .unwrap_err();
        assert_eq!(error, PlanError::LimitExceeded);
        assert!(error.to_string().contains("上限 20 个"), "{error}");
        // Copies and template copies hit the same limit.
        assert_eq!(
            library.copy_plan("custom-0", "copy-x").unwrap_err(),
            PlanError::LimitExceeded
        );
        assert_eq!(
            library
                .enable_template(BUILTIN_SQUAT_7D_ID, "tpl-x")
                .unwrap_err(),
            PlanError::LimitExceeded
        );
        // Updating an existing plan still works at the limit.
        let edited = simple_plan("custom-0", vec![day(GobletSquat, 2, 8)]);
        library.update_plan("custom-0", edited).unwrap();
        assert_eq!(library.len(), 20);
    }

    #[test]
    fn duplicate_ids_and_missing_plans_are_named_errors() {
        let mut library = library_with(simple_plan("p1", vec![day(GobletSquat, 3, 10)]));
        assert_eq!(
            library
                .add_plan(simple_plan("p1", vec![day(GobletSquat, 3, 10)]))
                .unwrap_err(),
            PlanError::DuplicateId("p1".to_string())
        );
        assert_eq!(
            library.activate_plan("ghost").unwrap_err(),
            PlanError::NotFound("ghost".to_string())
        );
        assert_eq!(
            library.delete_plan("ghost").unwrap_err(),
            PlanError::NotFound("ghost".to_string())
        );
    }

    #[test]
    fn sequential_completion_advances_the_next_day_pointer() {
        let mut library = library_with(simple_plan(
            "seq",
            vec![
                day(GobletSquat, 2, 8),
                day(ReverseLunge, 3, 10),
                day(BicepsCurl, 3, 10),
            ],
        ));
        library.activate_plan("seq").unwrap();
        assert_eq!(library.day_status("seq", 0), Some(DayStatus::Next));

        let first = library
            .record_day_attempt(
                "seq",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(GobletSquat, 2)],
            )
            .unwrap();
        assert!(first.day_completed && first.newly_completed);
        assert_eq!(first.next_day_index, 1);
        assert_eq!(library.day_status("seq", 0), Some(DayStatus::Completed));
        assert_eq!(library.day_status("seq", 1), Some(DayStatus::Next));
        assert_eq!(library.day_status("seq", 2), Some(DayStatus::Upcoming));

        // 漏练顺延：calendar dates never move the pointer on their own.
        assert!(!library.is_rest_day("seq", "2030-01-01"));
        assert_eq!(library.progress_for("seq").unwrap().next_day_index(), 1);

        library
            .record_day_attempt(
                "seq",
                1,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(ReverseLunge, 3)],
            )
            .unwrap();
        let last = library
            .record_day_attempt(
                "seq",
                2,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(BicepsCurl, 3)],
            )
            .unwrap();
        assert!(last.finished);
        assert_eq!(
            last.next_day_index, 3,
            "finished pointer is one past the end"
        );
        assert!(library.is_finished("seq"));
        assert_eq!(library.next_day("seq"), None);
        assert_eq!(library.progress_for("seq").unwrap().completed_count(), 3);
    }

    #[test]
    fn completing_a_later_day_first_keeps_the_pointer_on_the_first_open_day() {
        let mut library = library_with(simple_plan(
            "order",
            vec![day(GobletSquat, 1, 8), day(ReverseLunge, 1, 8)],
        ));
        // 补练任意训练日：day 2 first.
        let result = library
            .record_day_attempt(
                "order",
                1,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(ReverseLunge, 1)],
            )
            .unwrap();
        assert!(result.newly_completed);
        assert_eq!(result.next_day_index, 0, "day 1 is still the next day");
        assert_eq!(library.day_status("order", 1), Some(DayStatus::Completed));
        assert_eq!(library.day_status("order", 0), Some(DayStatus::Next));
    }

    #[test]
    fn replaying_a_completed_day_does_not_count_it_twice() {
        let mut library = library_with(simple_plan(
            "replay",
            vec![day(GobletSquat, 2, 8), day(GobletSquat, 2, 8)],
        ));
        let first = library
            .record_day_attempt(
                "replay",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(GobletSquat, 2)],
            )
            .unwrap();
        assert!(first.newly_completed);
        let replay = library
            .record_day_attempt(
                "replay",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(GobletSquat, 2)],
            )
            .unwrap();
        assert!(replay.day_completed);
        assert!(!replay.newly_completed, "补练只写历史，不重复增加进度");
        assert_eq!(replay.recordable.len(), 1, "replay still produces history");
        assert_eq!(library.progress_for("replay").unwrap().completed_count(), 1);
        assert_eq!(replay.next_day_index, 1);
        // A partial replay cannot un-complete the day or leave stale
        // partial sets behind for it.
        let partial_replay = library
            .record_day_attempt(
                "replay",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(GobletSquat, 1)],
            )
            .unwrap();
        assert!(partial_replay.day_completed);
        assert!(!partial_replay.newly_completed);
        assert_eq!(library.progress_for("replay").unwrap().completed_count(), 1);
        assert_eq!(
            library
                .progress_for("replay")
                .unwrap()
                .partial_completed_sets(0, GobletSquat),
            0
        );
    }

    #[test]
    fn day_completion_needs_every_unskipped_exercise_at_target() {
        let multi = PlanDay::with_inter_exercise_rest(
            vec![
                PlanExercise::new(GobletSquat, 3, 10, 60),
                PlanExercise::new(BicepsCurl, 2, 10, 60),
            ],
            90,
        );
        let mut library = library_with(simple_plan("multi", vec![multi]));
        // Squat done, curl one set short: partial, resumable.
        let partial = library
            .record_day_attempt(
                "multi",
                0,
                AttemptMode::Assessed,
                &[
                    ExerciseAttempt::completed(GobletSquat, 3),
                    ExerciseAttempt::completed(BicepsCurl, 1),
                ],
            )
            .unwrap();
        assert!(!partial.day_completed);
        assert_eq!(partial.next_day_index, 0);
        let progress = library.progress_for("multi").unwrap();
        assert_eq!(progress.partial_completed_sets(0, BicepsCurl), 1);
        assert_eq!(progress.completed_count(), 0);
        assert_eq!(
            library.exercise_status("multi", 0, BicepsCurl),
            Some(ExerciseStatus::Partial {
                completed_sets: 1,
                target_sets: 2
            })
        );
        // 续练：cumulative curl sets reach the target → day completes.
        let resumed = library
            .record_day_attempt(
                "multi",
                0,
                AttemptMode::Assessed,
                &[
                    ExerciseAttempt::completed(GobletSquat, 3),
                    ExerciseAttempt::completed(BicepsCurl, 2),
                ],
            )
            .unwrap();
        assert!(resumed.day_completed && resumed.newly_completed);
        assert_eq!(
            library.exercise_status("multi", 0, BicepsCurl),
            Some(ExerciseStatus::TargetReached),
            "a completed day reports its non-skipped exercises as reached"
        );
    }

    #[test]
    fn skipped_exercises_are_recorded_without_sets_and_do_not_block_completion() {
        let multi = PlanDay::with_inter_exercise_rest(
            vec![
                PlanExercise::new(GobletSquat, 3, 10, 60),
                PlanExercise::new(BicepsCurl, 3, 10, 60),
            ],
            90,
        );
        let mut library = library_with(simple_plan("skip", vec![multi]));
        let result = library
            .record_day_attempt(
                "skip",
                0,
                AttemptMode::DemoOnly,
                &[
                    ExerciseAttempt::completed(GobletSquat, 3),
                    // Even a stray set count must be ignored for a skip.
                    ExerciseAttempt {
                        exercise_id: BicepsCurl,
                        completed_sets: 3,
                        skipped: true,
                    },
                ],
            )
            .unwrap();
        assert!(result.day_completed && result.newly_completed);
        assert_eq!(
            result.recordable.len(),
            1,
            "skipped exercise writes no history"
        );
        assert_eq!(result.recordable[0].exercise_id, GobletSquat);
        let progress = library.progress_for("skip").unwrap();
        assert!(progress.is_skipped(0, BicepsCurl));
        assert_eq!(progress.partial_completed_sets(0, BicepsCurl), 0);
        assert_eq!(
            library.exercise_status("skip", 0, BicepsCurl),
            Some(ExerciseStatus::Skipped)
        );
    }

    #[test]
    fn zero_sets_and_all_skipped_never_complete_or_write_history() {
        let multi = PlanDay::new(vec![
            PlanExercise::new(GobletSquat, 3, 10, 60),
            PlanExercise::new(BicepsCurl, 3, 10, 60),
        ]);
        let mut library = library_with(simple_plan("zero", vec![multi]));
        let zero = library
            .record_day_attempt(
                "zero",
                0,
                AttemptMode::Assessed,
                &[
                    ExerciseAttempt::completed(GobletSquat, 0),
                    ExerciseAttempt::completed(BicepsCurl, 0),
                ],
            )
            .unwrap();
        assert!(!zero.day_completed);
        assert!(zero.recordable.is_empty(), "0 组不产生历史记录");
        assert_eq!(
            library.progress_for("zero").unwrap().partial_sets().len(),
            0
        );

        let all_skipped = library
            .record_day_attempt(
                "zero",
                0,
                AttemptMode::Assessed,
                &[
                    ExerciseAttempt::skipped(GobletSquat),
                    ExerciseAttempt::skipped(BicepsCurl),
                ],
            )
            .unwrap();
        assert!(!all_skipped.day_completed, "整日全部跳过不算完成");
        assert!(all_skipped.recordable.is_empty());
        assert_eq!(library.progress_for("zero").unwrap().completed_count(), 0);
    }

    #[test]
    fn an_omitted_exercise_blocks_completion_until_reported() {
        let multi = PlanDay::new(vec![
            PlanExercise::new(GobletSquat, 1, 10, 60),
            PlanExercise::new(BicepsCurl, 1, 10, 60),
        ]);
        let mut library = library_with(simple_plan("omit", vec![multi]));
        let result = library
            .record_day_attempt(
                "omit",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(GobletSquat, 1)],
            )
            .unwrap();
        assert!(
            !result.day_completed,
            "omitted curl has zero sets, not a skip"
        );
    }

    #[test]
    fn demo_only_sets_count_toward_completion_exactly_like_assessed() {
        let mut library = library_with(simple_plan("demo", vec![day(GobletSquat, 2, 8)]));
        let result = library
            .record_day_attempt(
                "demo",
                0,
                AttemptMode::DemoOnly,
                &[ExerciseAttempt::completed(GobletSquat, 2)],
            )
            .unwrap();
        assert!(result.day_completed && result.newly_completed);
        assert_eq!(result.mode, AttemptMode::DemoOnly);
        assert!(library.is_finished("demo"));
    }

    #[test]
    fn attempts_are_validated_before_any_mutation() {
        let mut library = library_with(simple_plan("valid", vec![day(GobletSquat, 3, 10)]));
        let before = library.clone();
        assert_eq!(
            library
                .record_day_attempt(
                    "valid",
                    0,
                    AttemptMode::Assessed,
                    &[ExerciseAttempt::completed(BicepsCurl, 3)],
                )
                .unwrap_err(),
            PlanError::ExerciseNotInDay {
                day_index: 0,
                exercise_id: BicepsCurl
            }
        );
        assert_eq!(
            library
                .record_day_attempt(
                    "valid",
                    0,
                    AttemptMode::Assessed,
                    &[
                        ExerciseAttempt::completed(GobletSquat, 1),
                        ExerciseAttempt::completed(GobletSquat, 2),
                    ],
                )
                .unwrap_err(),
            PlanError::DuplicateAttempt {
                exercise_id: GobletSquat
            }
        );
        assert_eq!(
            library
                .record_day_attempt("valid", 9, AttemptMode::Assessed, &[])
                .unwrap_err(),
            PlanError::DayOutOfRange { day_index: 9 }
        );
        assert_eq!(library, before, "rejected attempts mutate nothing");
    }

    #[test]
    fn rest_day_changes_no_progress_and_expires_with_the_date() {
        let mut library = library_with(simple_plan(
            "rest",
            vec![day(GobletSquat, 2, 8), day(GobletSquat, 2, 8)],
        ));
        library.activate_plan("rest").unwrap();
        library
            .record_day_attempt(
                "rest",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(GobletSquat, 1)],
            )
            .unwrap();
        let before = library.progress_for("rest").unwrap().clone();
        library.set_rest_day("rest", "2026-12-10").unwrap();
        let after = library.progress_for("rest").unwrap().clone();
        assert_eq!(after.next_day_index(), before.next_day_index());
        assert_eq!(after.completed_days(), before.completed_days());
        assert_eq!(after.partial_sets(), before.partial_sets());
        assert_eq!(after.skipped_exercises(), before.skipped_exercises());
        assert_eq!(after.paused(), before.paused());
        assert_eq!(after.completed_cycles(), before.completed_cycles());
        assert!(library.is_rest_day("rest", "2026-12-10"));
        assert_eq!(library.today_state("2026-12-10"), TodayState::RestDay);
        // The next injected date is automatically not a rest day again.
        assert!(!library.is_rest_day("rest", "2026-12-11"));
        assert!(matches!(
            library.today_state("2026-12-11"),
            TodayState::TrainingDay { day_index: 0, .. }
        ));
        assert!(library.clear_rest_date_if_not_today("rest", "2026-12-11"));
        assert_eq!(library.progress_for("rest").unwrap().rest_date(), None);
        // Invalid dates are refused with the expected format named.
        let error = library.set_rest_day("rest", "2026-13-40").unwrap_err();
        assert!(matches!(error, PlanError::InvalidDate(_)));
        assert!(error.to_string().contains("YYYY-MM-DD"), "{error}");
        assert!(library.set_rest_day("rest", "2026/12/10").is_err());
        assert!(library.set_rest_day("rest", "10-12-2026").is_err());
    }

    #[test]
    fn local_date_validation_handles_leap_years_without_a_clock() {
        assert!(is_valid_local_date("2026-12-10"));
        assert!(is_valid_local_date("2024-02-29"));
        assert!(!is_valid_local_date("2026-02-29"));
        assert!(!is_valid_local_date("1900-02-29"));
        assert!(is_valid_local_date("2000-02-29"));
        assert!(!is_valid_local_date("0000-01-01"));
        assert!(!is_valid_local_date("2026-04-31"));
        assert!(!is_valid_local_date("2026-1-01"));
        assert!(!is_valid_local_date(""));
    }

    #[test]
    fn pause_is_explicit_and_resume_stays_on_the_same_day() {
        let mut library = library_with(simple_plan(
            "pause",
            vec![day(GobletSquat, 2, 8), day(GobletSquat, 2, 8)],
        ));
        library.activate_plan("pause").unwrap();
        library
            .record_day_attempt(
                "pause",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(GobletSquat, 2)],
            )
            .unwrap();
        library.set_paused("pause", true).unwrap();
        assert_eq!(library.today_state("2026-12-10"), TodayState::Paused);
        assert_eq!(
            library
                .record_day_attempt(
                    "pause",
                    1,
                    AttemptMode::Assessed,
                    &[ExerciseAttempt::completed(GobletSquat, 2)],
                )
                .unwrap_err(),
            PlanError::PlanPaused
        );
        library.set_paused("pause", false).unwrap();
        assert_eq!(library.progress_for("pause").unwrap().next_day_index(), 1);
        assert!(matches!(
            library.today_state("2026-12-10"),
            TodayState::TrainingDay { day_index: 1, .. }
        ));
    }

    #[test]
    fn reset_clears_progress_but_keeps_the_paused_flag() {
        let mut library = library_with(simple_plan(
            "reset",
            vec![day(GobletSquat, 1, 8), day(GobletSquat, 1, 8)],
        ));
        library
            .record_day_attempt(
                "reset",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(GobletSquat, 1)],
            )
            .unwrap();
        library.set_paused("reset", true).unwrap();
        library.reset_progress("reset").unwrap();
        let progress = library.progress_for("reset").unwrap();
        assert_eq!(progress.next_day_index(), 0);
        assert_eq!(progress.completed_count(), 0);
        assert!(progress.paused(), "ADR-0010: reset keeps paused");
    }

    #[test]
    fn only_one_plan_is_active_and_switching_keeps_each_progress() {
        let mut library = PlanLibrary::new();
        library
            .add_plan(simple_plan(
                "a",
                vec![day(GobletSquat, 1, 8), day(GobletSquat, 1, 8)],
            ))
            .unwrap();
        library
            .add_plan(simple_plan("b", vec![day(BicepsCurl, 1, 8)]))
            .unwrap();
        library.activate_plan("a").unwrap();
        library
            .record_day_attempt(
                "a",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(GobletSquat, 1)],
            )
            .unwrap();
        library.switch_plan("b").unwrap();
        assert_eq!(library.active_plan_id(), Some("b"));
        assert_eq!(library.progress_for("a").unwrap().next_day_index(), 1);
        library.switch_plan("a").unwrap();
        assert_eq!(library.active_plan_id(), Some("a"));
        assert_eq!(library.progress_for("a").unwrap().next_day_index(), 1);
        assert_eq!(library.progress_for("b").unwrap().next_day_index(), 0);
    }

    #[test]
    fn deleting_the_active_plan_clears_activation_but_not_other_plans() {
        let mut library = PlanLibrary::new();
        library
            .add_plan(simple_plan("keep", vec![day(GobletSquat, 1, 8)]))
            .unwrap();
        library
            .add_plan(simple_plan("drop", vec![day(GobletSquat, 1, 8)]))
            .unwrap();
        library.activate_plan("drop").unwrap();
        let removed = library.delete_plan("drop").unwrap();
        assert_eq!(removed.id, "drop");
        assert_eq!(library.active_plan_id(), None);
        assert!(library.plan("drop").is_none());
        assert!(library.progress_for("drop").is_none());
        assert!(library.plan("keep").is_some());
    }

    #[test]
    fn copying_a_plan_gives_it_fresh_progress_and_a_copy_name() {
        let mut library = library_with(simple_plan("src", vec![day(GobletSquat, 1, 8)]));
        library
            .record_day_attempt(
                "src",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(GobletSquat, 1)],
            )
            .unwrap();
        let copy = library.copy_plan("src", "src-copy").unwrap().clone();
        assert_eq!(copy.name, "计划-src（副本）");
        assert_eq!(copy.days, library.plan("src").unwrap().days);
        assert_eq!(
            library.progress_for("src-copy").unwrap().completed_count(),
            0
        );
        assert_eq!(library.progress_for("src").unwrap().completed_count(), 1);
        assert_eq!(library.active_plan_id(), None, "a copy is not activated");
    }

    #[test]
    fn editing_a_plan_sanitizes_its_progress_against_the_new_shape() {
        let mut library = library_with(simple_plan(
            "edit",
            vec![day(GobletSquat, 3, 10), day(BicepsCurl, 3, 10)],
        ));
        library
            .record_day_attempt(
                "edit",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(GobletSquat, 1)],
            )
            .unwrap();
        library
            .record_day_attempt(
                "edit",
                1,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(BicepsCurl, 3)],
            )
            .unwrap();
        // Shrink to one day whose slot now targets 1 set: the day-2
        // completion is dropped, the partial squat set is kept (capped at
        // the new target), and the day is not retroactively completed —
        // completion is only counted when an attempt is recorded.
        // A mismatched id is refused.
        assert_eq!(
            library
                .update_plan("edit", simple_plan("other", vec![day(GobletSquat, 1, 8)]))
                .unwrap_err(),
            PlanError::IdMismatch
        );
        library
            .update_plan("edit", simple_plan("edit", vec![day(GobletSquat, 1, 8)]))
            .unwrap();
        let progress = library.progress_for("edit").unwrap();
        assert_eq!(progress.completed_count(), 0, "day 2 completion dropped");
        assert!(!library.is_finished("edit"));
        assert_eq!(progress.next_day_index(), 0);
        assert_eq!(progress.partial_completed_sets(0, GobletSquat), 1);
    }

    #[test]
    fn repeating_plan_cycles_back_to_day_zero_and_counts_cycles() {
        let mut library = PlanLibrary::new();
        library
            .enable_template(BUILTIN_FULLBODY_CIRCUIT_ID, "circuit")
            .unwrap();
        assert_eq!(library.active_plan_id(), Some("circuit"));
        let full = [
            ExerciseAttempt::completed(GobletSquat, 3),
            ExerciseAttempt::completed(StandingPress, 3),
            ExerciseAttempt::completed(BicepsCurl, 3),
        ];
        let first = library
            .record_day_attempt("circuit", 0, AttemptMode::Assessed, &full)
            .unwrap();
        assert!(first.day_completed && first.newly_completed);
        assert!(!first.finished, "a cycle plan never reports finished");
        assert_eq!(first.completed_cycles, 1);
        assert_eq!(first.next_day_index, 0);
        let progress = library.progress_for("circuit").unwrap();
        assert_eq!(progress.completed_count(), 0, "new cycle starts clean");
        assert_eq!(progress.completed_cycles(), 1);
        // A second identical loop counts a second cycle.
        let second = library
            .record_day_attempt("circuit", 0, AttemptMode::DemoOnly, &full)
            .unwrap();
        assert_eq!(second.completed_cycles, 2);
        assert_eq!(second.next_day_index, 0);
    }

    #[test]
    fn repeating_a_completed_day_mid_cycle_does_not_count_another_cycle() {
        let plan = simple_plan(
            "loop2",
            vec![day(GobletSquat, 1, 8), day(GobletSquat, 1, 8)],
        )
        .with_repeats(true);
        let mut library = library_with(plan);
        let attempt = [ExerciseAttempt::completed(GobletSquat, 1)];
        library
            .record_day_attempt("loop2", 0, AttemptMode::Assessed, &attempt)
            .unwrap();
        let replay = library
            .record_day_attempt("loop2", 0, AttemptMode::Assessed, &attempt)
            .unwrap();
        assert!(!replay.newly_completed);
        assert_eq!(replay.completed_cycles, 0);
        let last = library
            .record_day_attempt("loop2", 1, AttemptMode::Assessed, &attempt)
            .unwrap();
        assert_eq!(last.completed_cycles, 1);
        assert_eq!(last.next_day_index, 0);
    }

    #[test]
    fn enable_template_activates_the_copy_and_progress_is_keyed_by_the_copy_id() {
        let mut library = PlanLibrary::new();
        let plan = library
            .enable_template(BUILTIN_SQUAT_7D_ID, "user-squat")
            .unwrap()
            .clone();
        assert_eq!(plan.id, "user-squat");
        assert_eq!(
            plan.source_template_id.as_deref(),
            Some(BUILTIN_SQUAT_7D_ID)
        );
        assert_eq!(library.active_plan_id(), Some("user-squat"));
        assert_eq!(library.len(), 1, "the template itself is not stored");
        assert!(library.plan(BUILTIN_SQUAT_7D_ID).is_none());
        // The builder survives a rebuild under the same caller id (the
        // story the store restart test tells from disk).
        let rebuilt = PlanLibrary::from_parts(
            library.plans().to_vec(),
            library.active_plan_id().map(str::to_string),
            library.progress().clone(),
        );
        assert_eq!(rebuilt, library);
    }

    #[test]
    fn snapshot_uses_the_plans_string_id_and_zero_based_day() {
        let plan = simple_plan(
            "snap",
            vec![day(GobletSquat, 3, 10), day(BicepsCurl, 3, 10)],
        );
        let snapshot = plan.snapshot(1).unwrap();
        assert_eq!(snapshot.plan_id, "snap");
        assert_eq!(snapshot.plan_name, plan.name);
        assert_eq!(snapshot.day_index, 1);
        assert!(plan.snapshot(2).is_none());
    }

    #[test]
    fn the_same_input_sequence_reproduces_the_same_library() {
        let build = || {
            let mut library = PlanLibrary::new();
            library
                .enable_template(BUILTIN_LOWER_WEEKLY_ID, "lower")
                .unwrap();
            library
                .record_day_attempt(
                    "lower",
                    0,
                    AttemptMode::Assessed,
                    &[ExerciseAttempt::completed(GobletSquat, 3)],
                )
                .unwrap();
            library.set_rest_day("lower", "2026-12-10").unwrap();
            library
        };
        assert_eq!(build(), build(), "no clock, no randomness inside the crate");
    }

    #[test]
    fn day_cards_show_completed_next_upcoming_and_skipped() {
        let mut library = library_with(simple_plan(
            "cards",
            vec![
                day(GobletSquat, 2, 8),
                day(GobletSquat, 2, 10),
                day(BicepsCurl, 2, 10),
                day(BicepsCurl, 3, 10),
            ],
        ));
        library.activate_plan("cards").unwrap();
        assert_eq!(
            library.day_card_status("cards", 0),
            Some(DayCardStatus::Next)
        );
        assert_eq!(
            library.day_card_status("cards", 1),
            Some(DayCardStatus::Upcoming)
        );

        library
            .record_day_attempt(
                "cards",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(GobletSquat, 2)],
            )
            .unwrap();
        assert_eq!(
            library.day_card_status("cards", 0),
            Some(DayCardStatus::Completed)
        );
        assert_eq!(
            library.day_card_status("cards", 1),
            Some(DayCardStatus::Next)
        );
        assert_eq!(
            library.day_card_status("cards", 3),
            Some(DayCardStatus::Upcoming)
        );

        // 全部动作显式跳过：卡片显示「已跳过」，但不推进指针，也仍可补练。
        library
            .record_day_attempt(
                "cards",
                1,
                AttemptMode::Assessed,
                &[ExerciseAttempt::skipped(GobletSquat)],
            )
            .unwrap();
        assert_eq!(
            library.day_card_status("cards", 1),
            Some(DayCardStatus::Skipped)
        );
        assert_eq!(library.progress_for("cards").unwrap().next_day_index(), 1);
        assert_eq!(library.day_status("cards", 1), Some(DayStatus::Next));
        assert!(library.day_card_status("cards", 9).is_none());
    }
}

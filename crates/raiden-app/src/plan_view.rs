//! Pure view helpers for the workout-plan page and the home 「今日训练」 card
//! (issue #44).
//!
//! Scheduling, completion and the single active plan live in `raiden-plan`;
//! this module only turns a plan library into the labels, availability rules
//! and duration estimates the screens render. Every function takes the
//! caller-injected `YYYY-MM-DD` today string, so the home dual state can be
//! tested without reading the system clock.

use chrono::NaiveDate;
use raiden_exercise::ExerciseId;
use raiden_plan::{
    DayCardStatus, MAX_SETS, MIN_REST_SECONDS, MIN_SETS, Plan, PlanDay, PlanExercise, PlanLibrary,
    TodayState,
};

use crate::timing::{DEFAULT_REP_CYCLE_SECONDS, TimingBreakdown, session_estimate};

/// Copy shown when no plan is active.
pub const NO_ACTIVE_PLAN_COPY: &str =
    "还没有启用运动计划。挑一套内置模板一键启用，或者新建一套自己的安排。";
/// One-line hint above the built-in templates.
pub const TEMPLATE_HINT: &str =
    "模板已经配好组数、次数与休息，启用后可以再编辑；同一时刻只会有一个当前计划。";
/// Heading of the user-plan section.
pub const CUSTOM_PLANS_TITLE: &str = "我的自定义计划";
/// Hint under the custom-plan heading.
pub const CUSTOM_PLANS_HINT: &str =
    "可以新建、编辑、复制或删除；上限 20 个，删除计划不会删除本地训练记录。";
/// Hint shown when an all-skipped day is still the pointer day.
pub const SKIPPED_DAY_HINT: &str =
    "这一天的动作都被跳过了，所以还没有算完成；想练时仍然可以直接补练。";
/// Multi-exercise days run end to end since #45; this hint only appears when a
/// day references an exercise whose analyzer is still missing.
pub const EXERCISE_NOT_READY: &str = "这个动作的跟练分析器还在准备中，稍后版本会开放。";
/// Home card alternative to the plan day.
pub const SWITCH_TO_QUICK_START: &str = "改为快速单动作";
/// Home card way back from the quick-start override.
pub const BACK_TO_TODAY_PLAN: &str = "回到今日训练";
/// Quick-start override hint.
pub const QUICK_OVERRIDE_HINT: &str =
    "今天先按快速单动作练习；计划指针不会变化，下次打开仍从同一训练日继续。";
/// Rest-day hint on the home page.
pub const REST_DAY_HINT: &str =
    "今天是休息日，任务卡先收起来；计划指针保持不变，明天仍从同一训练日继续。";
/// Paused-plan hint on the home page.
pub const PAUSED_HINT: &str = "当前计划已暂停。想恢复时，到运动计划页点一下「恢复计划」。";
/// Finished-plan hint on the home page.
pub const FINISHED_HINT: &str = "这套计划已经全部完成，可以回到运动计划页换一套或重置进度。";
/// Rest-day button label on the plan page.
pub const REST_DAY_BUTTON: &str = "今天设为休息日";
/// Rest-day result notice.
pub const REST_DAY_SET_NOTICE: &str =
    "已把今天设为休息日：今天首页不再显示任务卡，计划指针没有变化。";
/// Delete confirmation for a plan.
pub const DELETE_CONFIRM_TITLE: &str = "确定删除这个计划吗？";
/// Delete confirmation explanation.
pub const DELETE_CONFIRM_HINT: &str =
    "只删除计划本身与它的进度；已经生成的本地训练记录会全部保留，仍可看到当时属于哪个计划。";
/// Reset confirmation.
pub const RESET_CONFIRM_TITLE: &str = "确定把计划进度重置到第 1 天吗？";
/// Reset confirmation explanation.
pub const RESET_CONFIRM_HINT: &str =
    "只清空计划的完成与跳过进度，不会删除本地训练记录；暂停状态会保留。";

/// Card state of one day, including the display-only 「已跳过」 label.
pub const fn day_status_label(status: DayCardStatus) -> &'static str {
    match status {
        DayCardStatus::Completed => "已完成",
        DayCardStatus::Next => "今日待练",
        DayCardStatus::Upcoming => "后续",
        DayCardStatus::Skipped => "已跳过",
    }
}

/// `YYYY-MM-DD` string of the injected local date.
pub fn today_string(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

/// 「已完成 X / Y 个训练日」.
pub fn progress_label(completed: usize, total: usize) -> String {
    format!("已完成 {completed} / {total} 个训练日")
}

/// Progress bar fill in `0..=1`; an empty plan renders an empty bar.
pub fn progress_ratio(completed: usize, total: usize) -> f32 {
    if total == 0 {
        0.0
    } else {
        (completed as f32 / total as f32).clamp(0.0, 1.0)
    }
}

/// 「第 X 训练日」.
pub fn day_title(day_index: usize) -> String {
    format!("第 {} 训练日", day_index + 1)
}

/// 「3 组 × 10 次」.
pub fn exercise_line(slot: &PlanExercise) -> String {
    format!("{} 组 × {} 次", slot.sets, slot.target_reps)
}

/// 「组间休息 60 秒」.
pub fn rest_line(slot: &PlanExercise) -> String {
    format!("组间休息 {} 秒", slot.rest_seconds)
}

/// Optional user-entered dumbbell note, e.g. 「当前用 4 kg」.
pub fn weight_note_label(slot: &PlanExercise) -> Option<String> {
    slot.weight_note
        .as_ref()
        .map(|note| format!("个人重量备注：{note}"))
}

/// 「3 个训练日 · 共 4 个动作」.
pub fn plan_shape_label(plan: &Plan) -> String {
    let exercises: usize = plan.days.iter().map(|day| day.exercises.len()).sum();
    format!("{} 个训练日 · 共 {exercises} 个动作", plan.days.len())
}

/// Why a training day cannot be started on this build, if it cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayStartBlock {
    /// One exercise of the day has no analyzer yet.
    ExerciseUnavailable(ExerciseId),
    /// A plan slot references a local custom action that is no longer on disk.
    CustomUnavailable(ExerciseId),
}

/// Whether this build can run the day end to end. Multi-exercise days are
/// supported since #45: every exercise is chained through the day flow.
pub fn day_start_block(day: &PlanDay) -> Option<DayStartBlock> {
    day.exercises
        .iter()
        .find(|slot| !slot.exercise_id.spec().has_analyzer)
        .map(|slot| DayStartBlock::ExerciseUnavailable(slot.exercise_id))
}

/// Custom-aware day start check used by the app: built-in exercises need their
/// analyzer, custom exercises need to exist in the local custom library.
pub fn day_start_block_with(
    day: &PlanDay,
    available: impl Fn(ExerciseId) -> bool,
) -> Option<DayStartBlock> {
    day.exercises.iter().find_map(|slot| {
        let id = slot.exercise_id;
        if id.is_custom() {
            (!available(id)).then_some(DayStartBlock::CustomUnavailable(id))
        } else {
            (!available(id)).then_some(DayStartBlock::ExerciseUnavailable(id))
        }
    })
}

/// Gentle reason shown on a disabled start button.
pub const fn day_start_hint(block: DayStartBlock) -> &'static str {
    match block {
        DayStartBlock::ExerciseUnavailable(_) => EXERCISE_NOT_READY,
        DayStartBlock::CustomUnavailable(_) => CUSTOM_EXERCISE_NOT_READY,
    }
}

/// Hint shown when a plan references a deleted custom exercise.
pub const CUSTOM_EXERCISE_NOT_READY: &str =
    "这个自定义动作已经不在本机，请编辑计划移除它，或重新导入后再练。";

/// Start-button label for a day card.
pub const fn day_start_label(status: DayCardStatus) -> &'static str {
    match status {
        DayCardStatus::Next => "开始今日训练",
        DayCardStatus::Completed | DayCardStatus::Upcoming | DayCardStatus::Skipped => "补练这一天",
    }
}

/// Deterministic estimate for one training day.
///
/// Each exercise contributes the same model as the quick-start card (one
/// opening demonstration, `sets × reps` at the shared cadence, between-set
/// rests and station checks); a multi-exercise day additionally adds its
/// inter-exercise rest. Multi-exercise days are not startable yet, but the
/// estimate is still shown so the parked template rows stay informative.
pub fn plan_day_estimate(day: &PlanDay) -> TimingBreakdown {
    let mut total = TimingBreakdown {
        demonstration: 0.0,
        sets: 0.0,
        rests: 0.0,
        stations: 0.0,
    };
    for slot in &day.exercises {
        let estimate = session_estimate(
            DEFAULT_REP_CYCLE_SECONDS,
            slot.sets,
            slot.target_reps,
            slot.rest_seconds,
        );
        total.demonstration += estimate.demonstration;
        total.sets += estimate.sets;
        total.rests += estimate.rests;
        total.stations += estimate.stations;
    }
    let gaps = day.exercises.len().saturating_sub(1);
    total.rests += f32::from(day.inter_exercise_rest_seconds) * gaps as f32;
    total
}

/// 「预估约 5:32」.
pub fn estimate_label(day: &PlanDay) -> String {
    format!("预估约 {}", plan_day_estimate(day).clock_label())
}

/// Home-page decision for the active plan on an injected today.
#[derive(Debug, Clone, PartialEq)]
pub enum HomePlanState {
    /// No active plan: show the quick-start card.
    NoActivePlan,
    /// Today is a rest day: hide the task card, keep the pointer.
    RestDay {
        /// Active plan name, for the gentle notice.
        plan_name: String,
    },
    /// The active plan is paused.
    Paused {
        /// Active plan name, for the gentle notice.
        plan_name: String,
    },
    /// Every day of the active plan is completed.
    Finished {
        /// Active plan name, for the gentle notice.
        plan_name: String,
    },
    /// The next training day is shown as today's task card.
    TrainingDay {
        /// Plan id used for the launch context.
        plan_id: String,
        /// Plan name shown on the card.
        plan_name: String,
        /// Zero-based day index.
        day_index: usize,
        /// The day itself (cloned so the card owns its data).
        day: PlanDay,
    },
}

/// Decides the home dual state without reading the clock.
pub fn home_plan_state(library: &PlanLibrary, today: &str) -> HomePlanState {
    let plan_name = library
        .active_plan()
        .map(|plan| plan.name.clone())
        .unwrap_or_default();
    match library.today_state(today) {
        TodayState::NoActivePlan => HomePlanState::NoActivePlan,
        TodayState::RestDay => HomePlanState::RestDay { plan_name },
        TodayState::Paused => HomePlanState::Paused { plan_name },
        TodayState::Finished => HomePlanState::Finished { plan_name },
        TodayState::TrainingDay { day_index, day } => HomePlanState::TrainingDay {
            plan_id: library.active_plan_id().unwrap_or_default().to_string(),
            plan_name,
            day_index,
            day: day.clone(),
        },
    }
}

/// First unused `plan_N` id. Template copies and custom plans share the same
/// 20-plan budget, so the minted id must be unique across the whole library.
pub fn mint_plan_id(library: &PlanLibrary) -> String {
    let mut index = 1usize;
    loop {
        let candidate = format!("plan_{index}");
        if library.plan(&candidate).is_none() {
            return candidate;
        }
        index += 1;
    }
}

/// A new one-day, one-exercise custom plan (goblet squat 3 × 10, 60 s rest).
pub fn default_custom_plan(id: impl Into<String>) -> Plan {
    Plan::new(
        id,
        "我的训练计划",
        vec![PlanDay::single(PlanExercise::new(
            ExerciseId::GobletSquat,
            3,
            10,
            60,
        ))],
    )
    .expect("the default custom plan is valid by construction")
}

/// Moves one slot's sets by `delta`, clamped to 1–5.
pub fn adjust_slot_sets(slot: &PlanExercise, delta: i16) -> PlanExercise {
    let next =
        (i32::from(slot.sets) + i32::from(delta)).clamp(i32::from(MIN_SETS), i32::from(MAX_SETS));
    PlanExercise::new(
        slot.exercise_id,
        u8::try_from(next).unwrap_or(slot.sets),
        slot.target_reps,
        slot.rest_seconds,
    )
    .with_weight_note(slot.weight_note.clone())
}

/// Moves one slot's target reps by `delta`, clamped to its safe range.
pub fn adjust_slot_reps(slot: &PlanExercise, delta: i16) -> PlanExercise {
    let range = slot.exercise_id.spec().rep_range;
    let next = (i32::from(slot.target_reps) + i32::from(delta))
        .clamp(i32::from(range.min), i32::from(range.max));
    PlanExercise::new(
        slot.exercise_id,
        slot.sets,
        u8::try_from(next).unwrap_or(slot.target_reps),
        slot.rest_seconds,
    )
    .with_weight_note(slot.weight_note.clone())
}

/// Moves one slot's between-set rest by `delta` seconds, clamped to 60–90.
pub fn adjust_slot_rest(slot: &PlanExercise, delta: i16) -> PlanExercise {
    let next =
        (i32::from(slot.rest_seconds) + i32::from(delta)).clamp(i32::from(MIN_REST_SECONDS), 90);
    PlanExercise::new(
        slot.exercise_id,
        slot.sets,
        slot.target_reps,
        u16::try_from(next).unwrap_or(slot.rest_seconds),
    )
    .with_weight_note(slot.weight_note.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_plan::{
        AttemptMode, BUILTIN_FULLBODY_CIRCUIT_ID, BUILTIN_SQUAT_7D_ID, ExerciseAttempt, PlanLibrary,
    };

    fn date(value: &str) -> NaiveDate {
        NaiveDate::parse_from_str(value, "%Y-%m-%d").unwrap()
    }

    fn squat_day(sets: u8, reps: u8, rest: u16) -> PlanDay {
        PlanDay::single(PlanExercise::new(ExerciseId::GobletSquat, sets, reps, rest))
    }

    fn active_squat_library(id: &str) -> PlanLibrary {
        let mut library = PlanLibrary::new();
        library
            .add_plan(Plan::new(id, "我的深蹲", vec![squat_day(2, 8, 60)]).unwrap())
            .unwrap();
        library.activate_plan(id).unwrap();
        library
    }

    #[test]
    fn progress_copy_and_ratio_follow_the_completed_days() {
        assert_eq!(progress_label(0, 4), "已完成 0 / 4 个训练日");
        assert_eq!(progress_label(3, 12), "已完成 3 / 12 个训练日");
        assert_eq!(progress_ratio(0, 4), 0.0);
        assert_eq!(progress_ratio(2, 4), 0.5);
        assert_eq!(progress_ratio(5, 4), 1.0);
        assert_eq!(progress_ratio(0, 0), 0.0);
    }

    #[test]
    fn the_four_day_labels_are_the_accepted_chinese_words() {
        assert_eq!(day_status_label(DayCardStatus::Completed), "已完成");
        assert_eq!(day_status_label(DayCardStatus::Next), "今日待练");
        assert_eq!(day_status_label(DayCardStatus::Upcoming), "后续");
        assert_eq!(day_status_label(DayCardStatus::Skipped), "已跳过");
        assert_eq!(day_title(0), "第 1 训练日");
        assert_eq!(day_status_label(DayCardStatus::Next), "今日待练");
        assert_eq!(day_start_label(DayCardStatus::Next), "开始今日训练");
        assert_eq!(day_start_label(DayCardStatus::Completed), "补练这一天");
    }

    #[test]
    fn exercise_lines_include_sets_reps_rest_and_the_weight_note() {
        let slot = PlanExercise::new(ExerciseId::GobletSquat, 3, 10, 75)
            .with_weight_note(Some("当前用 4 kg".to_string()));
        assert_eq!(exercise_line(&slot), "3 组 × 10 次");
        assert_eq!(rest_line(&slot), "组间休息 75 秒");
        assert_eq!(
            weight_note_label(&slot).as_deref(),
            Some("个人重量备注：当前用 4 kg")
        );
        assert_eq!(
            weight_note_label(&PlanExercise::new(ExerciseId::GobletSquat, 3, 10, 60)),
            None
        );
    }

    #[test]
    fn the_plan_shape_counts_days_and_exercises() {
        let plan = Plan::new(
            "shape",
            "形状",
            vec![
                squat_day(2, 8, 60),
                PlanDay::with_inter_exercise_rest(
                    vec![
                        PlanExercise::new(ExerciseId::GobletSquat, 3, 10, 60),
                        PlanExercise::new(ExerciseId::BicepsCurl, 3, 10, 60),
                    ],
                    90,
                ),
            ],
        )
        .unwrap();
        assert_eq!(plan_shape_label(&plan), "2 个训练日 · 共 3 个动作");
    }

    #[test]
    fn only_single_exercise_days_with_an_analyzer_are_startable() {
        assert_eq!(day_start_block(&squat_day(3, 10, 60)), None);
        assert_eq!(
            day_start_block(&PlanDay::single(PlanExercise::new(
                ExerciseId::BicepsCurl,
                3,
                10,
                60
            ))),
            None,
            "#40 makes a single-exercise curl day startable"
        );
        assert_eq!(
            day_start_block(&PlanDay::single(PlanExercise::new(
                ExerciseId::ReverseLunge,
                3,
                10,
                60
            ))),
            None,
            "#43 makes a single-exercise lunge day startable"
        );
        assert_eq!(
            day_start_block(&PlanDay::single(PlanExercise::new(
                ExerciseId::LateralRaise,
                3,
                12,
                60
            ))),
            None,
            "#41 makes a single-exercise lateral-raise day startable"
        );
        let multi = PlanDay::new(vec![
            PlanExercise::new(ExerciseId::GobletSquat, 3, 10, 60),
            PlanExercise::new(ExerciseId::BicepsCurl, 3, 10, 60),
        ]);
        assert_eq!(
            day_start_block(&multi),
            None,
            "#45 runs multi-exercise days end to end"
        );
        assert!(EXERCISE_NOT_READY.contains("分析器还在准备中"));
    }

    #[test]
    fn a_deleted_custom_exercise_blocks_the_day_with_a_clear_hint() {
        let custom_id = ExerciseId::custom("demo_move").expect("custom id");
        let day = PlanDay::single(PlanExercise::new(custom_id, 3, 12, 60));
        assert_eq!(
            day_start_block_with(&day, |_| false),
            Some(DayStartBlock::CustomUnavailable(custom_id))
        );
        assert!(day_start_hint(DayStartBlock::CustomUnavailable(custom_id)).contains("不在本机"));
        assert_eq!(day_start_block_with(&day, |id| id == custom_id), None);
        // Built-in availability is unchanged.
        let goblet = PlanDay::single(PlanExercise::new(ExerciseId::GobletSquat, 3, 10, 60));
        assert_eq!(day_start_block(&goblet), None);
    }

    #[test]
    fn the_single_day_estimate_matches_the_quick_start_model() {
        let day = squat_day(3, 10, 60);
        assert_eq!(
            plan_day_estimate(&day),
            session_estimate(DEFAULT_REP_CYCLE_SECONDS, 3, 10, 60)
        );
        assert_eq!(
            estimate_label(&day),
            format!(
                "预估约 {}",
                session_estimate(DEFAULT_REP_CYCLE_SECONDS, 3, 10, 60).clock_label()
            )
        );

        let longer = squat_day(4, 12, 90);
        assert!(plan_day_estimate(&longer).total() > plan_day_estimate(&day).total());
    }

    #[test]
    fn a_multi_exercise_day_adds_the_inter_exercise_rest() {
        let single = squat_day(3, 10, 60);
        let multi = PlanDay::with_inter_exercise_rest(
            vec![
                PlanExercise::new(ExerciseId::GobletSquat, 3, 10, 60),
                PlanExercise::new(ExerciseId::BicepsCurl, 3, 10, 60),
            ],
            90,
        );
        let one = plan_day_estimate(&single).rests;
        let two = plan_day_estimate(&multi).rests;
        assert!((two - (one * 2.0 + 90.0)).abs() < 0.01);
    }

    #[test]
    fn home_state_is_decided_from_the_injected_today_string() {
        let mut library = active_squat_library("home");
        let today = today_string(date("2026-12-11"));

        match home_plan_state(&library, &today) {
            HomePlanState::TrainingDay {
                plan_name,
                day_index,
                day,
                ..
            } => {
                assert_eq!(plan_name, "我的深蹲");
                assert_eq!(day_index, 0);
                assert_eq!(day.exercises.len(), 1);
            }
            other => panic!("expected today's training day, got {other:?}"),
        }

        library.set_rest_day("home", &today).unwrap();
        assert_eq!(
            home_plan_state(&library, &today),
            HomePlanState::RestDay {
                plan_name: "我的深蹲".to_string()
            }
        );
        // A rest day only hides today's card: the pointer never moves.
        assert_eq!(library.progress_for("home").unwrap().next_day_index(), 0);
        // Tomorrow is a training day again without any fix-up write.
        assert!(matches!(
            home_plan_state(&library, &today_string(date("2026-12-12"))),
            HomePlanState::TrainingDay { .. }
        ));

        // A stale rest date is cleared when the injected today moves on, so a
        // paused plan is reported as paused rather than a rest day.
        assert!(library.clear_rest_date_if_not_today("home", "2026-12-12"));
        library.set_paused("home", true).unwrap();
        assert!(matches!(
            home_plan_state(&library, &today),
            HomePlanState::Paused { .. }
        ));
        library.set_paused("home", false).unwrap();

        library
            .record_day_attempt(
                "home",
                0,
                AttemptMode::Assessed,
                &[ExerciseAttempt::completed(ExerciseId::GobletSquat, 2)],
            )
            .unwrap();
        assert!(matches!(
            home_plan_state(&library, &today),
            HomePlanState::Finished { .. }
        ));
    }

    #[test]
    fn no_active_plan_keeps_the_quick_start_state() {
        assert_eq!(
            home_plan_state(&PlanLibrary::new(), "2026-12-11"),
            HomePlanState::NoActivePlan
        );
    }

    #[test]
    fn minted_ids_never_collide_with_template_copies() {
        let mut library = PlanLibrary::new();
        library
            .enable_template(BUILTIN_SQUAT_7D_ID, "plan_1")
            .unwrap();
        assert_eq!(mint_plan_id(&library), "plan_2");
        library
            .enable_template(BUILTIN_FULLBODY_CIRCUIT_ID, "plan_2")
            .unwrap();
        assert_eq!(mint_plan_id(&library), "plan_3");
    }

    #[test]
    fn default_custom_plan_is_ready_to_edit_and_valid() {
        let plan = default_custom_plan("draft");
        assert_eq!(plan.id, "draft");
        assert_eq!(plan.name, "我的训练计划");
        assert_eq!(plan.days.len(), 1);
        let slot = &plan.days[0].exercises[0];
        assert_eq!(
            (
                slot.exercise_id,
                slot.sets,
                slot.target_reps,
                slot.rest_seconds
            ),
            (ExerciseId::GobletSquat, 3, 10, 60)
        );
        plan.validate().unwrap();
    }

    #[test]
    fn editor_steppers_clamp_every_field() {
        let slot = PlanExercise::new(ExerciseId::GobletSquat, 3, 10, 60)
            .with_weight_note(Some("4 kg".to_string()));
        assert_eq!(adjust_slot_sets(&slot, i16::MAX).sets, 5);
        assert_eq!(adjust_slot_sets(&slot, i16::MIN).sets, 1);
        assert_eq!(adjust_slot_reps(&slot, i16::MAX).target_reps, 12);
        assert_eq!(adjust_slot_reps(&slot, i16::MIN).target_reps, 8);
        assert_eq!(adjust_slot_rest(&slot, i16::MAX).rest_seconds, 90);
        assert_eq!(adjust_slot_rest(&slot, i16::MIN).rest_seconds, 60);
        let curl = PlanExercise::new(ExerciseId::BicepsCurl, 3, 10, 60);
        assert_eq!(adjust_slot_reps(&curl, i16::MAX).target_reps, 15);
        assert_eq!(adjust_slot_reps(&curl, i16::MIN).target_reps, 8);
        let lateral = PlanExercise::new(ExerciseId::LateralRaise, 3, 12, 60);
        assert_eq!(adjust_slot_reps(&lateral, i16::MAX).target_reps, 15);
        assert_eq!(adjust_slot_reps(&lateral, i16::MIN).target_reps, 10);
        assert_eq!(
            adjust_slot_sets(&slot, 1).weight_note.as_deref(),
            Some("4 kg"),
            "steppers keep the personal weight note"
        );
    }

    #[test]
    fn visible_copy_avoids_absolute_medical_and_punitive_wording() {
        let banned = [
            "标准",
            "错误",
            "不达标",
            "诊断",
            "治疗",
            "处方",
            "打卡",
            "断签",
        ];
        let texts = [
            NO_ACTIVE_PLAN_COPY,
            TEMPLATE_HINT,
            CUSTOM_PLANS_TITLE,
            CUSTOM_PLANS_HINT,
            SKIPPED_DAY_HINT,
            EXERCISE_NOT_READY,
            CUSTOM_EXERCISE_NOT_READY,
            SWITCH_TO_QUICK_START,
            BACK_TO_TODAY_PLAN,
            QUICK_OVERRIDE_HINT,
            REST_DAY_HINT,
            PAUSED_HINT,
            FINISHED_HINT,
            REST_DAY_BUTTON,
            REST_DAY_SET_NOTICE,
            DELETE_CONFIRM_TITLE,
            DELETE_CONFIRM_HINT,
            RESET_CONFIRM_TITLE,
            RESET_CONFIRM_HINT,
        ];
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains {word}");
            }
            assert!(!text.trim().is_empty());
        }
    }
}

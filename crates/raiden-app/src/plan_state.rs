//! Runtime plan library resource and the plan → training-record wiring (#44,
//! #45).
//!
//! `raiden-plan` stays pure and `raiden-store` only translates files; this
//! module owns the loaded [`PlanLibrary`] for the running app, persists it
//! after every mutation, and applies a finished training day back to the plan
//! pointer. All rules remain in `raiden-plan`; this file is the thin app seam.
//!
//! A training day may hold several exercises (#45). The day flow reports one
//! [`DayExerciseOutcome`] per slot; the recording helper adds each slot's
//! baseline partial sets (from earlier, resumed sessions) and lets the pure
//! plan layer decide completion, skipping, replay counting and the pointer.

use bevy::prelude::*;
use raiden_history::{PlanSnapshot, RecordMode};
use raiden_plan::{
    AttemptMode, DayAttemptResult, ExerciseAttempt, PlanDay, PlanError, PlanLibrary,
};
use raiden_store::{LoadStatus, SessionStore};

use crate::session::SessionStoreResource;

/// The loaded plan library, the single source of truth for plans and progress.
#[derive(Resource, Debug, Default)]
pub struct PlanLibraryResource(pub PlanLibrary);

/// Context queued by the plan page or the home plan card for the next workout.
///
/// It carries the whole training day (#45), so one launch can chain several
/// exercises and write one record each with the same `session_group`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanLaunch {
    /// Plan id at training time.
    pub plan_id: String,
    /// Plan display name at training time.
    pub plan_name: String,
    /// Zero-based training-day index.
    pub day_index: usize,
    /// The training day itself: slots, sets and the inter-exercise rest.
    pub day: PlanDay,
}

impl PlanLaunch {
    /// Builds the launch context for one training day.
    pub fn new(
        plan_id: impl Into<String>,
        plan_name: impl Into<String>,
        day_index: usize,
        day: PlanDay,
    ) -> Self {
        Self {
            plan_id: plan_id.into(),
            plan_name: plan_name.into(),
            day_index,
            day,
        }
    }

    /// Snapshot stored in the history record so it survives plan edits/deletes.
    pub fn snapshot(&self) -> PlanSnapshot {
        PlanSnapshot::new(
            self.plan_id.clone(),
            self.plan_name.clone(),
            u32::try_from(self.day_index).unwrap_or(u32::MAX),
        )
    }

    /// First exercise of the day, used by the workout entry fallbacks.
    pub fn first_exercise(&self) -> Option<raiden_exercise::ExerciseId> {
        self.day.exercises.first().map(|slot| slot.exercise_id)
    }
}

/// Loads the plan library at startup, logging why it is empty when it could
/// not be restored. Never fails the app (the store keeps `.corrupt.bak`).
pub fn load_plans(store: &SessionStore) -> PlanLibrary {
    let path = store.plans_path().display().to_string();
    let outcome = store.load_plans();
    match outcome.status {
        LoadStatus::Loaded => {
            info!("已恢复运动计划：{path}（{} 个计划）", outcome.library.len());
            if outcome.dropped > 0 {
                warn!("忽略了 {} 个无效的本地运动计划", outcome.dropped);
            }
        }
        LoadStatus::Missing => info!("未找到本地运动计划，从空计划库开始"),
        LoadStatus::Unreadable => warn!("本地运动计划无法读取，已从空计划库开始：{path}"),
        LoadStatus::Corrupt => {
            warn!("本地运动计划损坏，已从空计划库开始并留档 .corrupt.bak：{path}")
        }
        LoadStatus::UnsupportedVersion => {
            warn!("本地运动计划版本过新，已从空计划库开始：{path}")
        }
    }
    outcome.library
}

/// Writes the whole library atomically. Returns whether the write succeeded;
/// a failure only affects persistence, never the in-memory plan state.
pub fn persist_plans(library: &PlanLibrary, store: &SessionStoreResource) -> bool {
    match store.0.save_plans(library) {
        Ok(()) => true,
        Err(error) => {
            warn!("无法保存本地运动计划：{error}");
            false
        }
    }
}

/// Maps the history-facing record mode onto the plan-facing attempt mode.
const fn attempt_mode(mode: RecordMode) -> AttemptMode {
    match mode {
        RecordMode::Assessed => AttemptMode::Assessed,
        RecordMode::DemoOnly => AttemptMode::DemoOnly,
    }
}

/// Clears stored rest dates that no longer match the injected today, so a rest
/// day can never become permanent. Returns whether anything changed.
pub fn clear_stale_rest_dates(library: &mut PlanLibrary, today: &str) -> bool {
    let ids: Vec<String> = library.plans().iter().map(|plan| plan.id.clone()).collect();
    let mut changed = false;
    for id in ids {
        changed |= library.clear_rest_date_if_not_today(&id, today);
    }
    changed
}

/// Sets each slot already accumulated before this session starts (续练).
///
/// The day flow only knows this session's sets; the plan layer stores the
/// cumulative value. Capturing the baseline once at the start keeps repeated
/// per-exercise writes in the same day idempotent.
pub fn day_baseline(library: &PlanLibrary, launch: &PlanLaunch) -> Vec<u8> {
    let progress = library.progress_for(&launch.plan_id);
    launch
        .day
        .exercises
        .iter()
        .map(|slot| {
            progress.map_or(0, |progress| {
                progress.partial_completed_sets(launch.day_index, slot.exercise_id)
            })
        })
        .collect()
}

/// Applies the day flow's per-exercise outcomes to the plan pointer.
///
/// `completed_sets` is this session's count; `baseline` (from
/// [`day_baseline`]) carries resumed-session sets. Skipped exercises report a
/// skip and no sets; exercises never attempted are not in `outcomes` and keep
/// their stored partial sets, which blocks day completion exactly as
/// ADR-0010 requires. Replaying an already completed day still returns its
/// recordable list but never counts the day twice.
pub fn record_day_outcomes(
    library: &mut PlanLibrary,
    launch: &PlanLaunch,
    baseline: &[u8],
    outcomes: &[raiden_flow::DayExerciseOutcome],
) -> Result<DayAttemptResult, PlanError> {
    let attempts: Vec<ExerciseAttempt> = outcomes
        .iter()
        .map(|outcome| {
            if outcome.skipped {
                return ExerciseAttempt::skipped(outcome.exercise_id);
            }
            let prior = baseline.get(outcome.index).copied().unwrap_or(0);
            let cumulative = prior.saturating_add(outcome.completed_sets);
            ExerciseAttempt::completed(outcome.exercise_id, cumulative)
        })
        .collect();
    let mode = if outcomes
        .iter()
        .any(|outcome| outcome.mode == RecordMode::Assessed)
    {
        attempt_mode(RecordMode::Assessed)
    } else {
        attempt_mode(RecordMode::DemoOnly)
    };
    library.record_day_attempt(&launch.plan_id, launch.day_index, mode, &attempts)
}

/// Single-exercise convenience wrapper used by the tests: records
/// `completed_sets` for the first slot of the day on top of its stored
/// baseline.
#[cfg(test)]
fn record_plan_attempt(
    library: &mut PlanLibrary,
    launch: &PlanLaunch,
    completed_sets: u8,
    mode: RecordMode,
) -> Result<DayAttemptResult, PlanError> {
    let baseline = day_baseline(library, launch);
    let Some(slot) = launch.day.exercises.first() else {
        return Err(PlanError::DayOutOfRange {
            day_index: launch.day_index,
        });
    };
    let outcomes = [raiden_flow::DayExerciseOutcome {
        index: 0,
        exercise_id: slot.exercise_id,
        target_sets: slot.sets,
        completed_sets,
        mode,
        skipped: false,
        recorded: completed_sets > 0,
        target_reached: completed_sets >= slot.sets,
    }];
    record_day_outcomes(library, launch, &baseline, &outcomes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quick_start::QuickStart;
    use crate::workout::WorkoutState;
    use raiden_exercise::ExerciseId;
    use raiden_history::{SetMetrics, TrainingHistory, TrainingRecord};
    use raiden_plan::{
        BUILTIN_FULLBODY_CIRCUIT_ID, BUILTIN_SQUAT_7D_ID, DayCardStatus, DayStatus, Plan,
        PlanExercise,
    };
    use tempfile::tempdir;

    fn squat_plan(id: &str) -> Plan {
        Plan::new(
            id,
            "我的深蹲",
            vec![PlanDay::single(PlanExercise::new(
                ExerciseId::GobletSquat,
                2,
                8,
                60,
            ))],
        )
        .unwrap()
    }

    fn launch(plan_id: &str) -> PlanLaunch {
        PlanLaunch::new(
            plan_id,
            "我的深蹲",
            0,
            PlanDay::single(PlanExercise::new(ExerciseId::GobletSquat, 2, 8, 60)),
        )
    }

    fn circuit_launch(plan_id: &str) -> PlanLaunch {
        PlanLaunch::new(
            plan_id,
            "全身循环",
            0,
            PlanDay::with_inter_exercise_rest(
                vec![
                    PlanExercise::new(ExerciseId::GobletSquat, 1, 10, 60),
                    PlanExercise::new(ExerciseId::StandingPress, 1, 10, 60),
                    PlanExercise::new(ExerciseId::BicepsCurl, 1, 10, 60),
                ],
                90,
            ),
        )
    }

    fn record(finished_at: i64) -> TrainingRecord {
        TrainingRecord::new(
            1,
            finished_at,
            finished_at,
            ExerciseId::GobletSquat,
            None,
            RecordMode::Assessed,
            2,
            vec![
                SetMetrics {
                    target_reps: 8,
                    reps: 8,
                    values: [0.8, 0.1, 0.0],
                    average_phase_seconds: [1.9, 1.1],
                };
                2
            ],
        )
        .unwrap()
    }

    #[test]
    fn enabling_a_template_activates_it_and_starts_at_the_first_day() {
        let mut library = PlanLibrary::new();
        let plan = library
            .enable_template(BUILTIN_SQUAT_7D_ID, "plan_1")
            .unwrap()
            .clone();
        assert_eq!(plan.days.len(), 4);
        assert_eq!(library.active_plan_id(), Some("plan_1"));
        let progress = library.progress_for("plan_1").unwrap();
        assert_eq!(progress.next_day_index(), 0);
        assert_eq!(progress.completed_count(), 0);
        assert_eq!(library.day_status("plan_1", 0), Some(DayStatus::Next));
    }

    #[test]
    fn custom_plan_crud_hits_the_twenty_plan_limit_with_chinese_copy() {
        let mut library = PlanLibrary::new();
        for index in 0..raiden_plan::MAX_CUSTOM_PLANS {
            library
                .add_plan(squat_plan(&format!("plan_{}", index + 1)))
                .unwrap();
        }
        assert_eq!(library.len(), 20);
        let error = library.add_plan(squat_plan("plan_21")).unwrap_err();
        assert_eq!(error, PlanError::LimitExceeded);
        assert!(error.to_string().contains("上限 20 个"), "{error}");

        library.update_plan("plan_1", squat_plan("plan_1")).unwrap();
        assert_eq!(
            library.copy_plan("plan_1", "plan_21").unwrap_err(),
            PlanError::LimitExceeded
        );

        library.delete_plan("plan_2").unwrap();
        let copy = library.copy_plan("plan_1", "plan_21").unwrap().clone();
        assert_eq!(copy.name, "我的深蹲（副本）");
        assert_eq!(library.len(), 20);
        library.delete_plan("plan_21").unwrap();
        assert_eq!(library.len(), 19);
    }

    #[test]
    fn replaying_a_completed_day_keeps_the_count_and_the_recordable_attempt() {
        let mut library = PlanLibrary::new();
        library.add_plan(squat_plan("replay")).unwrap();
        let first =
            record_plan_attempt(&mut library, &launch("replay"), 2, RecordMode::Assessed).unwrap();
        assert!(first.day_completed && first.newly_completed);
        assert_eq!(first.recordable.len(), 1);

        let replay =
            record_plan_attempt(&mut library, &launch("replay"), 2, RecordMode::Assessed).unwrap();
        assert!(replay.day_completed, "the day stays completed");
        assert!(!replay.newly_completed, "补练不重复计数");
        assert_eq!(replay.recordable.len(), 1, "history still gets a record");
        assert_eq!(library.progress_for("replay").unwrap().completed_count(), 1);
    }

    #[test]
    fn a_partial_day_accumulates_sets_across_sessions() {
        let mut library = PlanLibrary::new();
        library
            .add_plan(
                Plan::new(
                    "resume",
                    "续练",
                    vec![PlanDay::single(PlanExercise::new(
                        ExerciseId::GobletSquat,
                        3,
                        10,
                        60,
                    ))],
                )
                .unwrap(),
            )
            .unwrap();
        let first =
            record_plan_attempt(&mut library, &launch("resume"), 1, RecordMode::Assessed).unwrap();
        assert!(!first.day_completed);
        assert_eq!(library.progress_for("resume").unwrap().next_day_index(), 0);

        let second =
            record_plan_attempt(&mut library, &launch("resume"), 2, RecordMode::Assessed).unwrap();
        assert!(second.day_completed, "1 + 2 sets reach the 3-set target");
        assert_eq!(library.progress_for("resume").unwrap().next_day_index(), 1);
    }

    #[test]
    fn a_multi_exercise_day_needs_every_non_skipped_slot_and_skips_are_recorded() {
        let mut library = PlanLibrary::new();
        let plan = Plan::new("circuit", "全身循环", vec![circuit_launch("circuit").day]).unwrap();
        library.add_plan(plan).unwrap();
        let launch = circuit_launch("circuit");
        let baseline = day_baseline(&library, &launch);
        let outcomes = [
            raiden_flow::DayExerciseOutcome {
                index: 0,
                exercise_id: ExerciseId::GobletSquat,
                target_sets: 1,
                completed_sets: 1,
                mode: RecordMode::Assessed,
                skipped: false,
                recorded: true,
                target_reached: true,
            },
            raiden_flow::DayExerciseOutcome {
                index: 1,
                exercise_id: ExerciseId::StandingPress,
                target_sets: 1,
                completed_sets: 0,
                mode: RecordMode::Assessed,
                skipped: true,
                recorded: false,
                target_reached: false,
            },
            raiden_flow::DayExerciseOutcome {
                index: 2,
                exercise_id: ExerciseId::BicepsCurl,
                target_sets: 1,
                completed_sets: 1,
                mode: RecordMode::Assessed,
                skipped: false,
                recorded: true,
                target_reached: true,
            },
        ];
        let result = record_day_outcomes(&mut library, &launch, &baseline, &outcomes).unwrap();
        assert!(result.day_completed, "skipped slot does not block the day");
        assert!(result.newly_completed);
        assert_eq!(result.recordable.len(), 2);
        assert_eq!(result.next_day_index, 1);
        assert_eq!(
            library.exercise_status("circuit", 0, ExerciseId::StandingPress),
            Some(raiden_plan::ExerciseStatus::Skipped)
        );
    }

    #[test]
    fn an_unattempted_slot_and_a_partial_slot_block_completion() {
        let day = PlanDay::new(vec![
            PlanExercise::new(ExerciseId::GobletSquat, 1, 10, 60),
            PlanExercise::new(ExerciseId::StandingPress, 3, 10, 60),
            PlanExercise::new(ExerciseId::BicepsCurl, 1, 10, 60),
        ]);
        let launch = PlanLaunch::new("partial", "部分完成", 0, day.clone());
        let mut library = PlanLibrary::new();
        library
            .add_plan(Plan::new("partial", "部分完成", vec![day]).unwrap())
            .unwrap();
        let baseline = day_baseline(&library, &launch);
        // Squat reached its target, press finished partially, curl not reached.
        let outcomes = [
            raiden_flow::DayExerciseOutcome {
                index: 0,
                exercise_id: ExerciseId::GobletSquat,
                target_sets: 1,
                completed_sets: 1,
                mode: RecordMode::Assessed,
                skipped: false,
                recorded: true,
                target_reached: true,
            },
            raiden_flow::DayExerciseOutcome {
                index: 1,
                exercise_id: ExerciseId::StandingPress,
                target_sets: 3,
                completed_sets: 1,
                mode: RecordMode::Assessed,
                skipped: false,
                recorded: true,
                target_reached: false,
            },
        ];
        let result = record_day_outcomes(&mut library, &launch, &baseline, &outcomes).unwrap();
        assert!(!result.day_completed);
        assert!(!result.newly_completed);
        assert_eq!(result.recordable.len(), 2);
        assert_eq!(library.progress_for("partial").unwrap().next_day_index(), 0);
        assert_eq!(
            library.exercise_status("partial", 0, ExerciseId::GobletSquat),
            Some(raiden_plan::ExerciseStatus::TargetReached)
        );
        assert!(matches!(
            library.exercise_status("partial", 0, ExerciseId::StandingPress),
            Some(raiden_plan::ExerciseStatus::Partial { .. })
        ));
        assert_eq!(
            library.exercise_status("partial", 0, ExerciseId::BicepsCurl),
            Some(raiden_plan::ExerciseStatus::Pending)
        );
    }

    #[test]
    fn repeated_writes_in_one_day_use_the_baseline_instead_of_double_counting() {
        let mut library = PlanLibrary::new();
        library
            .add_plan(
                Plan::new(
                    "twice",
                    "两次写入",
                    vec![PlanDay::single(PlanExercise::new(
                        ExerciseId::GobletSquat,
                        3,
                        10,
                        60,
                    ))],
                )
                .unwrap(),
            )
            .unwrap();
        let launch = launch("twice");
        // Yesterday's resumed session left one finished set.
        record_plan_attempt(&mut library, &launch, 1, RecordMode::Assessed).unwrap();
        let baseline = day_baseline(&library, &launch);
        assert_eq!(baseline, vec![1]);

        let outcomes = [raiden_flow::DayExerciseOutcome {
            index: 0,
            exercise_id: ExerciseId::GobletSquat,
            target_sets: 3,
            completed_sets: 1,
            mode: RecordMode::Assessed,
            skipped: false,
            recorded: true,
            target_reached: false,
        }];
        record_day_outcomes(&mut library, &launch, &baseline, &outcomes).unwrap();
        record_day_outcomes(&mut library, &launch, &baseline, &outcomes).unwrap();
        let progress = library.progress_for("twice").unwrap();
        assert_eq!(
            progress.partial_completed_sets(0, ExerciseId::GobletSquat),
            2,
            "baseline 1 + this session 1, written twice without double counting"
        );
    }

    #[test]
    fn the_full_body_circuit_template_is_a_multi_exercise_day() {
        let mut library = PlanLibrary::new();
        let plan = library
            .enable_template(BUILTIN_FULLBODY_CIRCUIT_ID, "circuit")
            .unwrap()
            .clone();
        assert_eq!(plan.days.len(), 1);
        assert_eq!(plan.days[0].exercises.len(), 3);
        assert_eq!(plan.days[0].inter_exercise_rest_seconds, 90);
    }

    #[test]
    fn rest_pause_resume_reset_and_switch_leave_history_alone() {
        let directory = tempdir().unwrap();
        let store = SessionStore::new(directory.path().join("session.json"));
        let store = SessionStoreResource(store);
        let mut history = TrainingHistory::new();
        history.push(record(100));
        store.0.save_history(&history).unwrap();
        let history_bytes = std::fs::read(store.0.history_path()).unwrap();

        let mut library = PlanLibraryResource(PlanLibrary::new());
        library.0.add_plan(squat_plan("a")).unwrap();
        library.0.add_plan(squat_plan("b")).unwrap();
        library.0.activate_plan("a").unwrap();
        library.0.set_rest_day("a", "2026-12-11").unwrap();

        assert_eq!(library.0.progress_for("a").unwrap().next_day_index(), 0);
        assert!(library.0.is_rest_day("a", "2026-12-11"));
        assert!(!library.0.is_rest_day("a", "2026-12-12"));
        assert!(library.0.clear_rest_date_if_not_today("a", "2026-12-12"));

        library.0.set_paused("a", true).unwrap();
        assert!(matches!(
            library.0.today_state("2026-12-11"),
            raiden_plan::TodayState::Paused
        ));
        library.0.set_paused("a", false).unwrap();
        assert_eq!(library.0.progress_for("a").unwrap().next_day_index(), 0);

        record_plan_attempt(&mut library.0, &launch("a"), 2, RecordMode::Assessed).unwrap();
        assert_eq!(library.0.progress_for("a").unwrap().next_day_index(), 1);
        library.0.reset_progress("a").unwrap();
        assert_eq!(library.0.progress_for("a").unwrap().next_day_index(), 0);
        assert!(!library.0.progress_for("a").unwrap().paused());

        library.0.switch_plan("b").unwrap();
        library.0.delete_plan("a").unwrap();
        assert_eq!(library.0.active_plan_id(), Some("b"));
        assert!(library.0.plan("a").is_none());
        persist_plans(&library.0, &store);
        assert_eq!(
            std::fs::read(store.0.history_path()).unwrap(),
            history_bytes
        );

        let reloaded = store.0.load_history().history;
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded.latest().unwrap().finished_at_unix_seconds(), 100);
    }

    #[test]
    fn a_finished_single_exercise_day_advances_the_pointer_and_keeps_a_snapshot() {
        let mut library = PlanLibrary::new();
        library
            .add_plan(
                Plan::new(
                    "flow",
                    "单动作计划",
                    vec![PlanDay::single(PlanExercise::new(
                        ExerciseId::GobletSquat,
                        3,
                        10,
                        60,
                    ))],
                )
                .unwrap(),
            )
            .unwrap();
        let plan_launch = PlanLaunch::new(
            "flow",
            "单动作计划",
            0,
            PlanDay::single(PlanExercise::new(ExerciseId::GobletSquat, 3, 10, 60)),
        );

        let mut state = WorkoutState::default();
        state.begin_quick_start_in_mode(
            QuickStart::new(ExerciseId::GobletSquat, 3, 10, 60),
            false,
            RecordMode::Assessed,
        );
        state.set_plan_launch(plan_launch.clone());
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        state.end_set().unwrap();
        for _ in 1..3 {
            state.skip_rest();
            state.mark_station_ready();
            state.start_set();
            state.end_set().unwrap();
        }
        let record = state
            .training_record(1, 1_000, 1_200)
            .expect("three finished sets produce a record");
        assert_eq!(
            record.plan(),
            Some(&PlanSnapshot::new("flow", "单动作计划", 0))
        );
        assert_eq!(record.completed_sets(), 3);

        let result = record_plan_attempt(
            &mut library,
            &plan_launch,
            record.completed_sets(),
            record.mode(),
        )
        .unwrap();
        assert!(result.newly_completed);
        assert_eq!(result.next_day_index, 1);
        assert!(library.is_finished("flow"));
        assert_eq!(
            library.day_card_status("flow", 0),
            Some(DayCardStatus::Completed)
        );
    }

    #[test]
    fn stale_rest_dates_are_cleared_when_the_day_moves_on() {
        let mut library = PlanLibrary::new();
        library.add_plan(squat_plan("rest")).unwrap();
        library.set_rest_day("rest", "2026-12-11").unwrap();
        assert!(!clear_stale_rest_dates(&mut library, "2026-12-11"));
        assert!(library.is_rest_day("rest", "2026-12-11"));
        assert!(clear_stale_rest_dates(&mut library, "2026-12-12"));
        assert!(!library.is_rest_day("rest", "2026-12-12"));
        assert_eq!(library.progress_for("rest").unwrap().next_day_index(), 0);
    }

    #[test]
    fn a_launch_snapshot_survives_plan_deletion() {
        let mut library = PlanLibrary::new();
        library.add_plan(squat_plan("gone")).unwrap();
        let snapshot = launch("gone").snapshot();
        library.delete_plan("gone").unwrap();
        assert_eq!(snapshot.plan_id, "gone");
        assert_eq!(snapshot.plan_name, "我的深蹲");
    }
}

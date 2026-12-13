//! Runtime plan library resource and the plan → training-record wiring (#44).
//!
//! `raiden-plan` stays pure and `raiden-store` only translates files; this
//! module owns the loaded [`PlanLibrary`] for the running app, persists it
//! after every mutation, and applies a finished single-exercise training day
//! back to the plan pointer. All rules remain in `raiden-plan`; this file is
//! the thin app seam.

use bevy::prelude::*;
use raiden_exercise::ExerciseId;
use raiden_history::{PlanSnapshot, RecordMode};
use raiden_plan::{AttemptMode, DayAttemptResult, ExerciseAttempt, PlanError, PlanLibrary};
use raiden_store::{LoadStatus, SessionStore};

use crate::session::SessionStoreResource;

/// The loaded plan library, the single source of truth for plans and progress.
#[derive(Resource, Debug, Default)]
pub struct PlanLibraryResource(pub PlanLibrary);

/// Context queued by the plan page or the home plan card for the next workout.
///
/// A training day is still exactly one exercise on this build (multi-exercise
/// days are parked for #45), so the launch carries the exercise and day the
/// flow must write back after the record is saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanLaunch {
    /// Plan id at training time.
    pub plan_id: String,
    /// Plan display name at training time.
    pub plan_name: String,
    /// Zero-based training-day index.
    pub day_index: usize,
    /// Exercise of the single slot.
    pub exercise_id: ExerciseId,
}

impl PlanLaunch {
    /// Snapshot stored in the history record so it survives plan edits/deletes.
    pub fn snapshot(&self) -> PlanSnapshot {
        PlanSnapshot::new(
            self.plan_id.clone(),
            self.plan_name.clone(),
            u32::try_from(self.day_index).unwrap_or(u32::MAX),
        )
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
pub const fn attempt_mode(mode: RecordMode) -> AttemptMode {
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

/// Applies one finished training day to the plan pointer.
///
/// `completed_sets` is the number of sets finished in this session. It is
/// added to the cumulative partial sets already recorded for the day, because
/// a resumed (续练) day must aggregate across sessions. A replay of an already
/// completed day still reports its recordable attempt but never counts the day
/// twice (the domain rule handles that).
pub fn record_plan_attempt(
    library: &mut PlanLibrary,
    launch: &PlanLaunch,
    completed_sets: u8,
    mode: RecordMode,
) -> Result<DayAttemptResult, PlanError> {
    let prior = library.progress_for(&launch.plan_id).map_or(0, |progress| {
        progress.partial_completed_sets(launch.day_index, launch.exercise_id)
    });
    let cumulative = prior.saturating_add(completed_sets);
    library.record_day_attempt(
        &launch.plan_id,
        launch.day_index,
        attempt_mode(mode),
        &[ExerciseAttempt::completed(launch.exercise_id, cumulative)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quick_start::QuickStart;
    use crate::workout::WorkoutState;
    use raiden_history::{SetMetrics, TrainingHistory, TrainingRecord};
    use raiden_plan::{BUILTIN_SQUAT_7D_ID, DayCardStatus, DayStatus, Plan, PlanDay, PlanExercise};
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
        PlanLaunch {
            plan_id: plan_id.to_string(),
            plan_name: "我的深蹲".to_string(),
            day_index: 0,
            exercise_id: ExerciseId::GobletSquat,
        }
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

        // Edit and copy still work at the limit; copy is refused like create.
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

        // A rest day changes nothing about the pointer.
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

        // Switching and deleting never touch history.json.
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
        let plan_launch = launch("flow");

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
            Some(&PlanSnapshot::new("flow", "我的深蹲", 0))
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

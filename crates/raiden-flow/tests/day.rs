//! Event-sequence tests for the multi-exercise training day (#45): sequential
//! chaining, the 90-second inter-exercise rest, skip / partial completion and
//! the day summary. Every rule is driven with synthetic timestamps only.

use std::time::Duration;

use raiden_exercise::{ExerciseId, MetricValue, SetEndReason, SetSummary};
use raiden_flow::{
    DEFAULT_INTER_EXERCISE_REST_SECONDS, DayConfig, DayExercise, DayFlow, FlowEvent, FlowPrompt,
    SaveStatus, Stage,
};
use raiden_history::RecordMode;

fn at(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

fn summary(exercise: ExerciseId, reps: u8, target_reps: u8) -> SetSummary {
    SetSummary {
        exercise_id: exercise,
        reps,
        target_reps,
        reason: SetEndReason::TargetReached,
        attempts: u32::from(reps),
        metrics: [
            MetricValue { value: 0.8 },
            MetricValue { value: 0.1 },
            MetricValue { value: 0.0 },
        ],
        average_phase_seconds: [1.9, 1.1],
        advice: ["好".to_string(), "稳".to_string(), "匀".to_string()],
    }
}

fn squat(sets: u8) -> DayExercise {
    DayExercise::new(ExerciseId::GobletSquat, sets, 10, 60)
}

fn press(sets: u8) -> DayExercise {
    DayExercise::new(ExerciseId::StandingPress, sets, 10, 60)
}

fn curl(sets: u8) -> DayExercise {
    DayExercise::new(ExerciseId::BicepsCurl, sets, 10, 60)
}

fn three_exercise_day() -> DayFlow {
    DayFlow::new(DayConfig::new(vec![squat(2), press(2), curl(2)]))
}

/// Plays one exercise from its demonstration to the save gate. A pending
/// inter-exercise rest is ended early first, so the helper states exactly what
/// the user does when the page countdown is skipped.
fn finish_exercise(day: &mut DayFlow, sets: u8, reps: u8) {
    if day.stage() == Stage::InterExerciseRest {
        day.handle(at(0), FlowEvent::RestSkipped);
    }
    day.handle(at(0), FlowEvent::DemonstrationFinished);
    assert_eq!(day.stage(), Stage::StationCheck);
    for _ in 0..sets {
        day.handle(at(0), FlowEvent::StationLocked);
        assert_eq!(day.stage(), Stage::Training);
        day.handle(
            at(1_000),
            FlowEvent::SetFinished(summary(day.current_exercise(), reps, 10)),
        );
        if day.stage() == Stage::Rest {
            day.handle(at(1_000), FlowEvent::RestSkipped);
            assert_eq!(day.stage(), Stage::StationCheck);
        }
    }
    assert_eq!(
        day.stage(),
        Stage::AwaitingSave,
        "every target set lands on the save gate"
    );
}

fn save_record(day: &mut DayFlow) -> raiden_flow::PendingRecord {
    let record = day.pending_record().expect("record at the save gate");
    assert_eq!(day.save_status(), SaveStatus::Pending);
    day.handle(at(0), FlowEvent::RecordSaved);
    assert_eq!(day.save_status(), SaveStatus::Saved);
    record
}

#[test]
fn an_exercise_chains_into_the_ninety_second_rest_and_then_the_next_demo() {
    let mut day = three_exercise_day();
    assert_eq!(day.inter_exercise_rest_seconds(), 90);
    assert_eq!(
        DEFAULT_INTER_EXERCISE_REST_SECONDS,
        day.inter_exercise_rest_seconds()
    );
    assert_eq!(day.stage(), Stage::Demonstration);
    assert_eq!(day.current_exercise(), ExerciseId::GobletSquat);

    finish_exercise(&mut day, 2, 10);
    let first = save_record(&mut day);
    assert_eq!(first.exercise_id, ExerciseId::GobletSquat);
    assert_eq!(first.sets.len(), 2);

    assert_eq!(day.stage(), Stage::InterExerciseRest);
    assert_eq!(day.inter_rest_remaining_seconds(), 90);
    assert_eq!(day.next_exercise(), Some(ExerciseId::StandingPress));
    assert!(day.is_inter_resting());

    // +15 s and early start both work.
    day.handle(at(0), FlowEvent::RestExtended);
    assert_eq!(day.inter_rest_remaining_seconds(), 105);
    day.handle(at(0), FlowEvent::RestSkipped);
    assert_eq!(day.stage(), Stage::Demonstration);
    assert_eq!(day.current_exercise(), ExerciseId::StandingPress);
    assert_eq!(day.exercise_index(), 1);

    // The next exercise starts with its own opening demonstration.
    finish_exercise(&mut day, 2, 10);
    let second = save_record(&mut day);
    assert_eq!(second.exercise_id, ExerciseId::StandingPress);

    // Countdown to the last exercise.
    let prompts = day.handle(at(0), FlowEvent::RestTick(Duration::from_secs(90)));
    assert_eq!(day.stage(), Stage::Demonstration);
    assert_eq!(day.current_exercise(), ExerciseId::BicepsCurl);
    assert!(prompts.contains(&FlowPrompt::InterExerciseRestFinished {
        index: 2,
        exercise_id: ExerciseId::BicepsCurl,
    }));

    finish_exercise(&mut day, 2, 10);
    let third = save_record(&mut day);
    assert_eq!(third.exercise_id, ExerciseId::BicepsCurl);
    assert_eq!(day.stage(), Stage::Summary);
    assert!(day.target_reached(), "all three exercises reached 2 sets");
    assert_eq!(day.total_completed_sets(), 6);
}

#[test]
fn the_inter_rest_announces_its_ten_and_five_second_tails_once() {
    let mut day = three_exercise_day();
    finish_exercise(&mut day, 2, 10);
    save_record(&mut day);
    assert_eq!(day.stage(), Stage::InterExerciseRest);

    let prompts = day.handle(at(0), FlowEvent::RestTick(Duration::from_secs(80)));
    assert!(prompts.contains(&FlowPrompt::InterRestTenSeconds));
    assert_eq!(day.inter_rest_remaining_seconds(), 10);

    let prompts = day.handle(at(0), FlowEvent::RestTick(Duration::from_secs(5)));
    assert!(prompts.contains(&FlowPrompt::InterRestFiveSeconds));
    let prompts = day.handle(at(0), FlowEvent::RestTick(Duration::from_secs(4)));
    assert!(
        !prompts.contains(&FlowPrompt::InterRestTenSeconds)
            && !prompts.contains(&FlowPrompt::InterRestFiveSeconds),
        "each reminder plays once per rest: {prompts:?}"
    );
    assert_eq!(day.inter_rest_remaining_seconds(), 1);
    let prompts = day.handle(at(0), FlowEvent::RestTick(Duration::from_secs(1)));
    assert!(prompts.contains(&FlowPrompt::InterExerciseRestFinished {
        index: 1,
        exercise_id: ExerciseId::StandingPress,
    }));
    assert_eq!(day.stage(), Stage::Demonstration);
}

#[test]
fn out_of_order_events_are_rejected() {
    let mut day = three_exercise_day();
    // Nothing happens before the demonstration ends.
    assert!(
        day.handle(at(0), FlowEvent::RestTick(Duration::from_secs(30)))
            .is_empty()
    );
    assert_eq!(day.stage(), Stage::Demonstration);
    assert!(day.handle(at(0), FlowEvent::StationLocked).is_empty());
    assert_eq!(day.stage(), Stage::Demonstration);
    assert!(day.handle(at(0), FlowEvent::RecordSaved).is_empty());
    assert_eq!(day.stage(), Stage::Demonstration);
    assert!(day.pending_record().is_none());

    day.handle(at(0), FlowEvent::DemonstrationFinished);
    day.handle(at(0), FlowEvent::SkipExercise);
    // Skipping a 0-set exercise starts the next one without an inter rest.
    assert_eq!(day.stage(), Stage::Demonstration);
    assert_eq!(day.current_exercise(), ExerciseId::StandingPress);
    assert!(day.is_skipped(0));
    assert_eq!(day.completed_sets_at(0), 0);

    finish_exercise(&mut day, 2, 10);
    save_record(&mut day);
    assert_eq!(day.stage(), Stage::InterExerciseRest);
    // Training events and station events never leak into the inter rest.
    assert!(day.handle(at(0), FlowEvent::StationLocked).is_empty());
    assert_eq!(day.stage(), Stage::InterExerciseRest);

    finish_exercise(&mut day, 2, 10);
    save_record(&mut day);
    assert_eq!(day.stage(), Stage::Summary);
    // The summary ignores further workout events.
    assert!(day.handle(at(0), FlowEvent::SkipExercise).is_empty());
    assert!(day.handle(at(0), FlowEvent::RestSkipped).is_empty());
    assert_eq!(day.stage(), Stage::Summary);
}

#[test]
fn skipping_an_exercise_writes_no_record_and_still_completes_the_day() {
    let mut day = three_exercise_day();
    day.handle(at(0), FlowEvent::DemonstrationFinished);
    let prompts = day.handle(at(0), FlowEvent::SkipExercise);
    assert!(prompts.contains(&FlowPrompt::ExerciseSkipped {
        exercise_id: ExerciseId::GobletSquat,
    }));
    assert!(day.pending_record().is_none(), "0 组跳过不写历史");

    finish_exercise(&mut day, 2, 10);
    assert_eq!(
        day.pending_record().expect("press record").exercise_id,
        ExerciseId::StandingPress
    );
    save_record(&mut day);
    finish_exercise(&mut day, 2, 10);
    save_record(&mut day);

    assert_eq!(day.stage(), Stage::Summary);
    let outcomes = day.outcomes();
    assert!(outcomes[0].skipped && !outcomes[0].recorded);
    assert!(outcomes[1].recorded && outcomes[1].target_reached);
    assert!(outcomes[2].recorded && outcomes[2].target_reached);
    assert!(
        day.target_reached(),
        "every non-skipped exercise reached its target"
    );
}

#[test]
fn a_partially_finished_exercise_keeps_its_finished_sets() {
    let mut day = DayFlow::new(DayConfig::new(vec![squat(3), press(2)]));
    day.handle(at(0), FlowEvent::DemonstrationFinished);
    day.handle(at(0), FlowEvent::StationLocked);
    day.handle(
        at(1_000),
        FlowEvent::SetFinished(summary(ExerciseId::GobletSquat, 10, 10)),
    );
    assert_eq!(day.stage(), Stage::Rest);
    day.handle(at(1_000), FlowEvent::RestSkipped);

    // "跳过这个动作" after one finished set: partial record, next exercise.
    day.handle(at(1_000), FlowEvent::SkipExercise);
    let partial = day.pending_record().expect("partial record");
    assert_eq!(partial.sets.len(), 1);
    save_record(&mut day);
    let outcomes = day.outcomes();
    assert!(!outcomes[0].skipped, "a partial exercise is not a skip");
    assert!(outcomes[0].recorded);
    assert!(!outcomes[0].target_reached);
    assert_eq!(outcomes[0].completed_sets, 1);
    assert!(!day.target_reached());

    // Finishing the remaining exercise does not rescue the day.
    finish_exercise(&mut day, 2, 10);
    save_record(&mut day);
    assert_eq!(day.stage(), Stage::Summary);
    assert!(!day.target_reached());
}

#[test]
fn ending_the_day_early_goes_straight_to_the_summary() {
    let mut day = three_exercise_day();
    finish_exercise(&mut day, 2, 10);
    save_record(&mut day);
    assert_eq!(day.stage(), Stage::InterExerciseRest);

    // Esc during the inter-exercise rest ends the day, not the app.
    day.handle(at(0), FlowEvent::EndSession);
    assert_eq!(day.stage(), Stage::Summary);
    let outcomes = day.outcomes();
    assert!(outcomes[0].recorded && outcomes[0].target_reached);
    assert!(!outcomes[1].recorded && !outcomes[1].skipped);
    assert!(!outcomes[2].recorded && !outcomes[2].skipped);
    assert!(
        !day.target_reached(),
        "remaining exercises block completion"
    );
}

#[test]
fn ending_with_one_finished_set_still_saves_then_summarises() {
    let mut day = three_exercise_day();
    day.handle(at(0), FlowEvent::DemonstrationFinished);
    day.handle(at(0), FlowEvent::StationLocked);
    day.handle(
        at(1_000),
        FlowEvent::SetFinished(summary(ExerciseId::GobletSquat, 10, 10)),
    );
    assert_eq!(day.stage(), Stage::Rest);

    // Esc while resting between sets: the finished set must still be saved.
    day.handle(at(1_000), FlowEvent::EndSession);
    assert_eq!(day.stage(), Stage::AwaitingSave);
    let record = save_record(&mut day);
    assert_eq!(record.sets.len(), 1);
    assert_eq!(day.stage(), Stage::Summary);
    assert_eq!(day.save_status(), SaveStatus::Saved);
}

#[test]
fn a_day_without_a_single_set_ends_without_a_record() {
    for mut day in [
        three_exercise_day(),
        DayFlow::new(DayConfig::new(vec![squat(2)])),
    ] {
        day.handle(at(0), FlowEvent::DemonstrationFinished);
        assert!(day.pending_record().is_none());
        day.handle(at(0), FlowEvent::EndSession);
        assert_eq!(day.stage(), Stage::Ended);
        assert!(day.pending_record().is_none());
        assert_eq!(day.save_status(), SaveStatus::NotRequested);
        assert!(day.outcomes().iter().all(|outcome| !outcome.recorded));
    }
}

#[test]
fn demo_only_sets_count_toward_day_completion() {
    let mut day = DayFlow::new(DayConfig::new(vec![
        DayExercise::new(ExerciseId::GobletSquat, 1, 10, 60).in_mode(RecordMode::DemoOnly),
        curl(1),
    ]));
    // No station check in companion mode: the manual set starts right away.
    day.handle(at(0), FlowEvent::DemonstrationFinished);
    assert_eq!(day.stage(), Stage::Training);
    for _ in 0..10 {
        day.handle(at(0), FlowEvent::ManualRepCompleted);
    }
    day.handle(at(0), FlowEvent::ManualSetFinished);
    assert_eq!(day.stage(), Stage::AwaitingSave);
    let record = save_record(&mut day);
    assert_eq!(record.mode, RecordMode::DemoOnly);

    finish_exercise(&mut day, 1, 10);
    save_record(&mut day);
    assert_eq!(day.stage(), Stage::Summary);
    assert!(day.target_reached());
    assert_eq!(day.outcomes()[0].mode, RecordMode::DemoOnly);
}

#[test]
fn the_next_exercise_can_be_skipped_during_the_inter_rest() {
    let mut day = three_exercise_day();
    finish_exercise(&mut day, 2, 10);
    save_record(&mut day);
    assert_eq!(day.stage(), Stage::InterExerciseRest);

    let prompts = day.handle(at(0), FlowEvent::SkipExercise);
    assert!(prompts.contains(&FlowPrompt::ExerciseSkipped {
        exercise_id: ExerciseId::StandingPress,
    }));
    assert_eq!(day.stage(), Stage::Demonstration);
    assert_eq!(day.current_exercise(), ExerciseId::BicepsCurl);
    assert!(day.is_skipped(1));

    finish_exercise(&mut day, 2, 10);
    save_record(&mut day);
    assert_eq!(day.stage(), Stage::Summary);
    assert!(day.target_reached());
}

#[test]
fn an_error_writing_one_record_still_moves_on_and_marks_the_day() {
    let mut day = three_exercise_day();
    finish_exercise(&mut day, 2, 10);
    let _ = day.pending_record().expect("record");
    day.handle(at(0), FlowEvent::RecordSaveFailed);
    assert_eq!(day.save_status(), SaveStatus::Failed);
    assert_eq!(day.stage(), Stage::InterExerciseRest);
}

#[test]
fn the_day_summary_accepts_one_feel_and_note_for_the_whole_day() {
    let mut day = DayFlow::new(DayConfig::new(vec![curl(1)]));
    finish_exercise(&mut day, 1, 12);
    save_record(&mut day);
    assert_eq!(day.stage(), Stage::Summary);

    let prompts = day.handle(at(0), FlowEvent::FeelSelected(raiden_history::Feel::Good));
    assert!(matches!(
        prompts.as_slice(),
        [FlowPrompt::SummaryEdited {
            feel: Some(raiden_history::Feel::Good),
            note: None
        }]
    ));
    day.handle(at(0), FlowEvent::NoteEdited("今天用 4 kg".to_string()));
    assert_eq!(day.feel(), Some(raiden_history::Feel::Good));
    assert_eq!(day.note(), Some("今天用 4 kg"));
}

#[test]
fn switching_to_the_companion_mode_keeps_the_rest_of_the_day_demo_only() {
    let mut day = three_exercise_day();
    day.handle(at(0), FlowEvent::DemonstrationFinished);
    day.handle(at(0), FlowEvent::SwitchToDemoOnly);
    assert_eq!(day.stage(), Stage::Training, "companion counting starts");
    assert_eq!(day.outcomes()[0].mode, RecordMode::DemoOnly);
    assert_eq!(day.outcomes()[1].mode, RecordMode::DemoOnly);
    assert_eq!(day.outcomes()[2].mode, RecordMode::DemoOnly);

    for _ in 0..10 {
        day.handle(at(0), FlowEvent::ManualRepCompleted);
    }
    day.handle(at(0), FlowEvent::ManualSetFinished);
    assert_eq!(day.stage(), Stage::Rest);
    day.handle(at(0), FlowEvent::RestSkipped);
    assert_eq!(day.stage(), Stage::Training, "companion counting restarts");
    for _ in 0..10 {
        day.handle(at(0), FlowEvent::ManualRepCompleted);
    }
    day.handle(at(0), FlowEvent::ManualSetFinished);
    save_record(&mut day);
    // The next exercise starts directly in companion mode: its demonstration
    // is followed by counting, never by a station check.
    assert_eq!(day.stage(), Stage::InterExerciseRest);
    day.handle(at(0), FlowEvent::RestSkipped);
    assert_eq!(day.stage(), Stage::Demonstration);
    assert_eq!(day.current_exercise(), ExerciseId::StandingPress);
    assert!(day.is_demo_only());
    day.handle(at(0), FlowEvent::DemonstrationFinished);
    assert_eq!(day.stage(), Stage::Training);
}

#[test]
fn construction_clamps_the_inter_exercise_rest_and_an_empty_day_ends() {
    let day = DayFlow::new(DayConfig::new(vec![squat(2)]).with_inter_exercise_rest(1));
    assert_eq!(day.inter_exercise_rest_seconds(), 30);
    let day = DayFlow::new(DayConfig::new(vec![squat(2)]).with_inter_exercise_rest(9_999));
    assert_eq!(day.inter_exercise_rest_seconds(), 600);

    let day = DayFlow::new(DayConfig::new(Vec::new()));
    assert_eq!(day.stage(), Stage::Ended);
    assert!(day.is_terminal());
    assert!(day.pending_record().is_none());
}

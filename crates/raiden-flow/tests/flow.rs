//! Event-sequence tests for the pure workout flow: normal progression, pause
//! and resume, early set end, redo set, zero-set exit, the save gate (success
//! and failure), the summary feel/note edits, the optional countdown and
//! deterministic replay.

use std::time::Duration;

use raiden_exercise::{ExerciseId, MetricValue, SetEndReason, SetSummary};
use raiden_flow::{FlowConfig, FlowEvent, FlowMachine, FlowPrompt, SaveStatus, Stage};
use raiden_history::{Feel, RecordMode};

fn at(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

fn summary(reps: u8, reason: SetEndReason) -> SetSummary {
    summary_with_target(reps, 10, reason)
}

fn summary_with_target(reps: u8, target_reps: u8, reason: SetEndReason) -> SetSummary {
    SetSummary {
        exercise_id: ExerciseId::GobletSquat,
        reps,
        target_reps,
        reason,
        attempts: u32::from(reps),
        metrics: [
            MetricValue { value: 0.8 },
            MetricValue { value: 0.1 },
            MetricValue { value: 0.0 },
        ],
        average_phase_seconds: [1.9, 1.1],
        advice: [
            "下蹲比较充分。".to_string(),
            "膝盖方向稳定。".to_string(),
            "节奏平稳。".to_string(),
        ],
    }
}

fn assert_stage(flow: &FlowMachine, stage: Stage) {
    assert_eq!(flow.stage(), stage, "unexpected stage");
}

fn start_training(flow: &mut FlowMachine) {
    flow.handle(at(0), FlowEvent::DemonstrationFinished);
    assert_stage(flow, Stage::StationCheck);
    flow.handle(at(0), FlowEvent::StationLocked);
    assert_stage(flow, Stage::Training);
}

#[test]
fn a_full_three_set_session_rests_twice_then_awaits_the_save() {
    let mut flow = FlowMachine::new(FlowConfig::new(3, 10, 60));
    assert_stage(&flow, Stage::Demonstration);
    assert_eq!(flow.current_set(), 1);

    let prompts = flow.handle(at(0), FlowEvent::DemonstrationFinished);
    assert_stage(&flow, Stage::StationCheck);
    assert_eq!(prompts, vec![FlowPrompt::DemonstrationFinished]);

    let prompts = flow.handle(at(0), FlowEvent::StationLocked);
    assert_stage(&flow, Stage::Training);
    assert_eq!(
        prompts,
        vec![FlowPrompt::TrainingStarted {
            set: 1,
            target_reps: 10
        }]
    );

    for _ in 0..10 {
        flow.handle(at(1_000), FlowEvent::RepCompleted);
    }
    assert_eq!(flow.current_reps(), 10);

    let prompts = flow.handle(
        at(20_000),
        FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
    );
    assert_stage(&flow, Stage::Rest);
    assert_eq!(flow.completed_sets(), 1);
    assert_eq!(flow.current_set(), 1);
    assert_eq!(flow.rest_remaining_seconds(), 60);
    assert_eq!(
        prompts,
        vec![
            FlowPrompt::SetFinished {
                set: 1,
                reps: 10,
                target_reps: 10,
                reason: SetEndReason::TargetReached,
            },
            FlowPrompt::RestStarted { seconds: 60 },
        ]
    );

    let prompts = flow.handle(at(70_000), FlowEvent::RestTick(Duration::from_secs(50)));
    assert_eq!(flow.rest_remaining_seconds(), 10);
    assert_eq!(prompts, vec![FlowPrompt::RestTenSeconds]);

    let prompts = flow.handle(at(75_000), FlowEvent::RestTick(Duration::from_secs(5)));
    assert_eq!(flow.rest_remaining_seconds(), 5);
    assert_eq!(prompts, vec![FlowPrompt::RestFiveSeconds]);

    let prompts = flow.handle(at(80_000), FlowEvent::RestTick(Duration::from_secs(5)));
    assert_stage(&flow, Stage::StationCheck);
    assert_eq!(flow.rest_remaining_seconds(), 0);
    assert_eq!(flow.current_set(), 2);
    assert_eq!(prompts, vec![FlowPrompt::RestFinished]);

    flow.handle(at(80_000), FlowEvent::StationLocked);
    assert_stage(&flow, Stage::Training);
    assert_eq!(flow.current_set(), 2);
    assert_eq!(flow.current_reps(), 0, "a new set starts from zero");
    flow.handle(
        at(90_000),
        FlowEvent::SetFinished(summary(8, SetEndReason::Manual)),
    );
    assert_stage(&flow, Stage::Rest);
    assert_eq!(flow.completed_sets(), 2);

    let prompts = flow.handle(at(95_000), FlowEvent::RestSkipped);
    assert_stage(&flow, Stage::StationCheck);
    assert_eq!(prompts, vec![FlowPrompt::RestSkipped]);

    flow.handle(at(95_000), FlowEvent::StationLocked);
    let prompts = flow.handle(
        at(120_000),
        FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
    );
    assert_stage(&flow, Stage::AwaitingSave);
    assert_eq!(flow.save_status(), SaveStatus::Pending);
    assert_eq!(flow.completed_sets(), 3);
    assert_eq!(flow.current_set(), 3);
    assert_eq!(prompts.last(), Some(&FlowPrompt::RecordReady));
    assert!(flow.is_awaiting_save());

    let record = flow.pending_record().expect("three finished sets");
    assert_eq!(record.sets.len(), 3);
    assert_eq!(record.total_sets, 3);
    assert_eq!(record.exercise_id, ExerciseId::GobletSquat);
    assert_eq!(record.mode, RecordMode::Assessed);

    let prompts = flow.handle(at(120_000), FlowEvent::RecordSaved);
    assert_stage(&flow, Stage::Summary);
    assert!(flow.is_terminal());
    assert_eq!(flow.save_status(), SaveStatus::Saved);
    assert_eq!(prompts, vec![FlowPrompt::RecordSaved]);
    assert!(
        flow.pending_record().is_some(),
        "the written record stays available"
    );
}

#[test]
fn pausing_freezes_counting_and_the_rest_countdown_until_resume() {
    let mut flow = FlowMachine::new(FlowConfig::new(3, 10, 60));
    start_training(&mut flow);

    for _ in 0..3 {
        flow.handle(at(1_000), FlowEvent::RepCompleted);
    }
    assert_eq!(flow.current_reps(), 3);

    let prompts = flow.handle(at(5_000), FlowEvent::Pause);
    assert_eq!(prompts, vec![FlowPrompt::Paused]);
    assert!(flow.is_paused());

    // Counting, ending the set and a second pause are all frozen.
    assert!(flow.handle(at(6_000), FlowEvent::RepCompleted).is_empty());
    assert!(flow.handle(at(6_500), FlowEvent::Pause).is_empty());
    assert!(
        flow.handle(
            at(7_000),
            FlowEvent::SetFinished(summary(3, SetEndReason::Manual))
        )
        .is_empty()
    );
    assert_stage(&flow, Stage::Training);
    assert_eq!(flow.completed_sets(), 0);
    assert_eq!(flow.current_reps(), 3, "completed reps are kept");

    let prompts = flow.handle(at(8_000), FlowEvent::Resume);
    assert_eq!(
        prompts,
        vec![FlowPrompt::Resumed {
            paused_for: Duration::from_secs(3)
        }]
    );
    assert!(!flow.is_paused());
    flow.handle(
        at(9_000),
        FlowEvent::SetFinished(summary(3, SetEndReason::Manual)),
    );
    assert_stage(&flow, Stage::Rest);

    flow.handle(at(10_000), FlowEvent::Pause);
    assert_eq!(
        flow.handle(at(80_000), FlowEvent::RestTick(Duration::from_secs(120))),
        Vec::<FlowPrompt>::new()
    );
    assert_stage(&flow, Stage::Rest);
    assert_eq!(flow.rest_remaining_seconds(), 60);
    assert!(
        flow.handle(at(81_000), FlowEvent::CountdownTick(Duration::from_secs(1)))
            .is_empty()
    );

    flow.handle(at(82_000), FlowEvent::Resume);
    flow.handle(at(82_000), FlowEvent::RestTick(Duration::from_secs(59)));
    assert_eq!(flow.rest_remaining_seconds(), 1);
    flow.handle(at(83_000), FlowEvent::RestTick(Duration::from_secs(1)));
    assert_stage(&flow, Stage::StationCheck);
}

#[test]
fn ending_a_set_early_still_counts_it_and_starts_the_rest() {
    let mut flow = FlowMachine::new(FlowConfig::new(3, 10, 60));
    start_training(&mut flow);
    flow.handle(at(100), FlowEvent::RepCompleted);
    let prompts = flow.handle(
        at(2_000),
        FlowEvent::SetFinished(summary(4, SetEndReason::Manual)),
    );
    assert_stage(&flow, Stage::Rest);
    assert_eq!(flow.completed_sets(), 1);
    assert_eq!(flow.rest_seconds(), 60);
    assert_eq!(
        prompts[0],
        FlowPrompt::SetFinished {
            set: 1,
            reps: 4,
            target_reps: 10,
            reason: SetEndReason::Manual,
        }
    );
    // The finished set's reps are the record, not the HUD counter of a live set.
    assert_eq!(flow.current_reps(), 4);
    assert!(
        flow.handle(at(3_000), FlowEvent::RepCompleted).is_empty(),
        "reps outside training are ignored"
    );
}

#[test]
fn redoing_a_set_discards_its_reps_and_keeps_the_set_number() {
    let mut flow = FlowMachine::new(FlowConfig::new(3, 10, 60));
    start_training(&mut flow);
    for _ in 0..4 {
        flow.handle(at(1_000), FlowEvent::RepCompleted);
    }
    assert_eq!(flow.current_reps(), 4);

    flow.handle(at(2_000), FlowEvent::Pause);
    let prompts = flow.handle(at(3_000), FlowEvent::RedoSet);
    assert_stage(&flow, Stage::StationCheck);
    assert!(!flow.is_paused());
    assert_eq!(flow.completed_sets(), 0);
    assert_eq!(flow.current_reps(), 0, "the unfinished set is cleared");
    assert_eq!(flow.current_set(), 1, "the set number does not advance");
    assert_eq!(prompts, vec![FlowPrompt::SetDiscarded { set: 1 }]);

    flow.handle(at(4_000), FlowEvent::StationLocked);
    flow.handle(at(5_000), FlowEvent::RepCompleted);
    flow.handle(
        at(60_000),
        FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
    );
    assert_eq!(flow.completed_sets(), 1);

    // Redoing the second set keeps the first one and the set number.
    flow.handle(at(61_000), FlowEvent::RestSkipped);
    flow.handle(at(62_000), FlowEvent::StationLocked);
    assert_eq!(flow.current_set(), 2);
    for _ in 0..2 {
        flow.handle(at(63_000), FlowEvent::RepCompleted);
    }
    let prompts = flow.handle(at(64_000), FlowEvent::RedoSet);
    assert_stage(&flow, Stage::StationCheck);
    assert_eq!(flow.completed_sets(), 1, "the finished set is kept");
    assert_eq!(flow.current_reps(), 0);
    assert_eq!(flow.current_set(), 2);
    assert_eq!(prompts, vec![FlowPrompt::SetDiscarded { set: 2 }]);
}

#[test]
fn leaving_before_the_first_set_ends_without_a_record() {
    let mut flow = FlowMachine::new(FlowConfig::new(3, 10, 60));
    flow.handle(at(0), FlowEvent::DemonstrationSkipped);
    assert_stage(&flow, Stage::StationCheck);
    let prompts = flow.handle(at(10_000), FlowEvent::EndSession);
    assert_stage(&flow, Stage::Ended);
    assert!(flow.is_terminal());
    assert_eq!(flow.completed_sets(), 0);
    assert_eq!(flow.save_status(), SaveStatus::NotRequested);
    assert!(flow.pending_record().is_none());
    assert_eq!(prompts, vec![FlowPrompt::SessionDiscarded]);
}

#[test]
fn leaving_after_one_set_waits_for_the_save_then_reaches_the_summary() {
    let mut flow = FlowMachine::new(FlowConfig::new(3, 10, 60));
    start_training(&mut flow);
    flow.handle(
        at(20_000),
        FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
    );
    assert_stage(&flow, Stage::Rest);

    let prompts = flow.handle(at(25_000), FlowEvent::EndSession);
    assert_stage(&flow, Stage::AwaitingSave);
    assert_eq!(flow.save_status(), SaveStatus::Pending);
    assert_eq!(prompts, vec![FlowPrompt::RecordReady]);
    assert_eq!(
        flow.pending_record().expect("one set").sets.len(),
        1,
        "the write gate exposes the record"
    );

    flow.handle(at(25_000), FlowEvent::RecordSaved);
    assert_stage(&flow, Stage::Summary);
    assert_eq!(flow.save_status(), SaveStatus::Saved);
}

#[test]
fn a_failed_write_still_reaches_the_summary_with_a_visible_failure() {
    let mut flow = FlowMachine::new(FlowConfig::new(3, 10, 60));
    start_training(&mut flow);
    flow.handle(
        at(20_000),
        FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
    );
    flow.handle(at(25_000), FlowEvent::EndSession);
    assert_stage(&flow, Stage::AwaitingSave);

    let prompts = flow.handle(at(26_000), FlowEvent::RecordSaveFailed);
    assert_stage(&flow, Stage::Summary);
    assert_eq!(flow.save_status(), SaveStatus::Failed);
    assert_eq!(prompts, vec![FlowPrompt::RecordSaveFailed]);
    assert!(
        flow.pending_record().is_some(),
        "the in-memory record stays visible for this run"
    );
}

#[test]
fn feel_and_note_events_update_the_record_the_summary_owns() {
    let mut flow = FlowMachine::new(FlowConfig::new(3, 10, 60));
    start_training(&mut flow);
    flow.handle(
        at(20_000),
        FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
    );
    flow.handle(at(25_000), FlowEvent::EndSession);
    flow.handle(at(25_000), FlowEvent::RecordSaved);
    assert_stage(&flow, Stage::Summary);

    let prompts = flow.handle(at(30_000), FlowEvent::FeelSelected(Feel::Hard));
    assert_eq!(flow.feel(), Some(Feel::Hard));
    assert_eq!(
        prompts,
        vec![FlowPrompt::SummaryEdited {
            feel: Some(Feel::Hard),
            note: None,
        }]
    );

    let prompts = flow.handle(at(31_000), FlowEvent::NoteEdited(" 今天 6 kg ".to_string()));
    assert_eq!(flow.note(), Some("今天 6 kg"));
    assert_eq!(
        prompts,
        vec![FlowPrompt::SummaryEdited {
            feel: Some(Feel::Hard),
            note: Some("今天 6 kg".to_string()),
        }]
    );

    flow.handle(at(32_000), FlowEvent::NoteEdited("   ".to_string()));
    assert_eq!(flow.note(), None, "an all-blank note clears the field");
    assert_eq!(flow.feel(), Some(Feel::Hard), "feel is independent");

    let record = flow.pending_record().expect("written record");
    let persisted = record
        .to_training_record(7, 100, 200, None)
        .expect("record converts");
    assert_eq!(persisted.completed_sets(), 1);
    assert_eq!(persisted.session_group(), 7);
}

#[test]
fn a_configured_countdown_ticks_cancels_and_pauses() {
    let mut flow = FlowMachine::new(FlowConfig::new(1, 10, 60).with_countdown(at(3_000)));
    flow.handle(at(0), FlowEvent::DemonstrationFinished);

    let prompts = flow.handle(at(1_000), FlowEvent::StationLocked);
    assert_stage(&flow, Stage::Countdown);
    assert_eq!(flow.countdown_remaining(), at(3_000));
    assert_eq!(prompts, vec![FlowPrompt::CountdownStarted { seconds: 3 }]);

    let prompts = flow.handle(at(2_000), FlowEvent::CountdownTick(at(1_000)));
    assert_eq!(flow.countdown_remaining(), at(2_000));
    assert_eq!(
        prompts,
        vec![FlowPrompt::CountdownSecond {
            remaining_seconds: 2
        }]
    );

    flow.handle(at(2_500), FlowEvent::Pause);
    flow.handle(at(4_500), FlowEvent::CountdownTick(at(1_000)));
    assert_eq!(
        flow.countdown_remaining(),
        at(2_000),
        "a paused countdown does not move"
    );
    flow.handle(at(4_500), FlowEvent::Resume);

    flow.handle(at(5_000), FlowEvent::CountdownTick(at(1_000)));
    let prompts = flow.handle(at(6_000), FlowEvent::CountdownTick(at(1_000)));
    assert_stage(&flow, Stage::Training);
    assert_eq!(
        prompts,
        vec![FlowPrompt::TrainingStarted {
            set: 1,
            target_reps: 10
        }]
    );

    // An out-of-frame event during the countdown cancels back to the station.
    let mut flow = FlowMachine::new(FlowConfig::new(1, 10, 60).with_countdown(at(3_000)));
    flow.handle(at(0), FlowEvent::DemonstrationFinished);
    flow.handle(at(0), FlowEvent::StationLocked);
    let prompts = flow.handle(at(500), FlowEvent::StationLost);
    assert_stage(&flow, Stage::StationCheck);
    assert_eq!(prompts, vec![FlowPrompt::CountdownCancelled]);
}

#[test]
fn the_three_second_countdown_counts_down_and_starts_training() {
    let mut flow = FlowMachine::new(FlowConfig::new(1, 10, 60).with_auto_countdown());
    flow.handle(at(0), FlowEvent::DemonstrationFinished);
    let prompts = flow.handle(at(1_500), FlowEvent::StationLocked);
    assert_stage(&flow, Stage::Countdown);
    assert_eq!(prompts, vec![FlowPrompt::CountdownStarted { seconds: 3 }]);

    assert_eq!(
        flow.handle(at(2_500), FlowEvent::CountdownTick(at(1_000))),
        vec![FlowPrompt::CountdownSecond {
            remaining_seconds: 2
        }]
    );
    assert_eq!(
        flow.handle(at(3_500), FlowEvent::CountdownTick(at(1_000))),
        vec![FlowPrompt::CountdownSecond {
            remaining_seconds: 1
        }]
    );
    let prompts = flow.handle(at(4_500), FlowEvent::CountdownTick(at(1_000)));
    assert_stage(&flow, Stage::Training);
    assert_eq!(
        prompts,
        vec![FlowPrompt::TrainingStarted {
            set: 1,
            target_reps: 10
        }]
    );
    assert_eq!(flow.completed_sets(), 0);
}

#[test]
fn cancelling_the_countdown_requires_a_fresh_lock_and_full_countdown() {
    let mut flow = FlowMachine::new(FlowConfig::new(1, 10, 60).with_auto_countdown());
    flow.handle(at(0), FlowEvent::DemonstrationFinished);
    flow.handle(at(1_500), FlowEvent::StationLocked);
    flow.handle(at(2_500), FlowEvent::CountdownTick(at(1_000)));

    // Space or an out-of-frame event cancels; the partial countdown is gone.
    assert_eq!(
        flow.handle(at(2_600), FlowEvent::CountdownCancelled),
        vec![FlowPrompt::CountdownCancelled]
    );
    assert_stage(&flow, Stage::StationCheck);
    assert_eq!(flow.countdown_remaining(), Duration::ZERO);

    // A new lock does not resume at 2 seconds: the whole countdown restarts.
    let prompts = flow.handle(at(5_000), FlowEvent::StationLocked);
    assert_stage(&flow, Stage::Countdown);
    assert_eq!(flow.countdown_remaining(), at(3_000));
    assert_eq!(prompts, vec![FlowPrompt::CountdownStarted { seconds: 3 }]);
    for second in [1, 2, 3] {
        flow.handle(
            at(5_000 + second * 1_000),
            FlowEvent::CountdownTick(at(1_000)),
        );
    }
    assert_stage(&flow, Stage::Training);
}

#[test]
fn the_same_event_sequence_is_deterministic() {
    let run = || {
        let mut flow = FlowMachine::new(FlowConfig::new(2, 10, 60));
        let mut prompts = Vec::new();
        flow.handle(at(0), FlowEvent::DemonstrationFinished);
        flow.handle(at(0), FlowEvent::StationLocked);
        for _ in 0..10 {
            prompts.extend(flow.handle(at(1_000), FlowEvent::RepCompleted));
            prompts.extend(flow.handle(at(1_100), FlowEvent::RepCompleted));
        }
        prompts.extend(flow.handle(
            at(20_000),
            FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
        ));
        prompts.extend(flow.handle(at(21_000), FlowEvent::RestExtended));
        prompts.extend(flow.handle(at(30_000), FlowEvent::RestTick(at(30_000))));
        prompts.extend(flow.handle(at(31_000), FlowEvent::StationLocked));
        prompts.extend(flow.handle(at(31_000), FlowEvent::RepCompleted));
        prompts.extend(flow.handle(at(32_000), FlowEvent::Pause));
        prompts.extend(flow.handle(at(35_000), FlowEvent::Resume));
        prompts.extend(flow.handle(
            at(40_000),
            FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
        ));
        prompts.extend(flow.handle(at(40_000), FlowEvent::RecordSaveFailed));
        (
            flow.stage(),
            flow.completed_sets(),
            flow.current_reps(),
            flow.rest_remaining_seconds(),
            flow.save_status(),
            flow.pending_record().map(|record| record.sets.len()),
            prompts,
        )
    };

    assert_eq!(
        run(),
        run(),
        "the same event sequence must replay identically"
    );
}

#[test]
fn demo_only_is_an_entry_point_and_records_no_assessed_metrics() {
    let mut flow = FlowMachine::new(
        FlowConfig::new(1, 10, 60)
            .with_exercise(ExerciseId::GobletSquat)
            .demo_only(),
    );
    // The companion skips the station check and starts the set directly.
    let prompts = flow.handle(at(0), FlowEvent::DemonstrationFinished);
    assert_stage(&flow, Stage::Training);
    assert_eq!(
        prompts.last(),
        Some(&FlowPrompt::TrainingStarted {
            set: 1,
            target_reps: 10
        })
    );
    for _ in 0..10 {
        flow.handle(at(1_000), FlowEvent::ManualRepCompleted);
    }
    assert_eq!(flow.current_reps(), 10);
    flow.handle(at(60_000), FlowEvent::ManualSetFinished);
    flow.handle(at(60_000), FlowEvent::RecordSaved);

    let record = flow.pending_record().expect("companion-mode record");
    assert_eq!(record.mode, RecordMode::DemoOnly);
    let persisted = record
        .to_training_record(1, 0, 60, None)
        .expect("record converts");
    assert_eq!(persisted.mode(), RecordMode::DemoOnly);
    assert_eq!(persisted.total_reps(), 10);
    assert_eq!(
        persisted.sets()[0].values,
        [0.0; 3],
        "companion mode stores no assessed metric"
    );
}

#[test]
fn a_demo_only_practice_with_zero_sets_never_writes_a_record() {
    let mut flow = FlowMachine::new(FlowConfig::new(3, 10, 60).demo_only());
    flow.handle(at(0), FlowEvent::DemonstrationFinished);
    assert_stage(&flow, Stage::Training);
    let prompts = flow.handle(at(10_000), FlowEvent::EndSession);
    assert_stage(&flow, Stage::Ended);
    assert!(flow.pending_record().is_none());
    assert_eq!(prompts, vec![FlowPrompt::SessionDiscarded]);
}

#[test]
fn switching_to_demo_only_mid_session_keeps_finished_sets_and_manual_taps() {
    let mut flow = FlowMachine::new(FlowConfig::new(3, 10, 60));
    start_training(&mut flow);
    // First set is assessed and completed.
    for _ in 0..10 {
        flow.handle(at(1_000), FlowEvent::RepCompleted);
    }
    flow.handle(
        at(20_000),
        FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
    );
    assert_stage(&flow, Stage::Rest);
    assert_eq!(flow.completed_sets(), 1);

    // The camera disconnects while resting; the user continues without it.
    let prompts = flow.handle(at(21_000), FlowEvent::SwitchToDemoOnly);
    assert_eq!(prompts, vec![FlowPrompt::DemoOnlyEnabled]);
    assert_eq!(flow.mode(), RecordMode::DemoOnly);
    assert_eq!(flow.completed_sets(), 1, "finished sets are kept");

    // Rest finishes: the companion starts the second set at once.
    let prompts = flow.handle(at(22_000), FlowEvent::RestTick(Duration::from_secs(60)));
    assert_eq!(
        prompts,
        vec![
            FlowPrompt::RestFinished,
            FlowPrompt::TrainingStarted {
                set: 2,
                target_reps: 10
            }
        ]
    );
    assert_stage(&flow, Stage::Training);
    for _ in 0..8 {
        flow.handle(at(23_000), FlowEvent::ManualRepCompleted);
    }
    flow.handle(at(30_000), FlowEvent::ManualSetFinished);
    assert_stage(&flow, Stage::Rest);
    flow.handle(at(31_000), FlowEvent::EndSession);
    assert_stage(&flow, Stage::AwaitingSave);

    let record = flow.pending_record().expect("two finished sets");
    assert_eq!(record.mode, RecordMode::DemoOnly);
    assert_eq!(record.sets.len(), 2);
    let persisted = record
        .to_training_record(1, 0, 60, None)
        .expect("record converts");
    assert_eq!(persisted.completed_sets(), 2);
    assert_eq!(persisted.total_reps(), 18);
    assert!(
        persisted.sets().iter().all(|set| set.values == [0.0; 3]),
        "a switched practice never keeps posture metrics"
    );
}

#[test]
fn switching_to_demo_only_from_the_station_starts_the_first_set() {
    let mut flow = FlowMachine::new(FlowConfig::new(2, 10, 60));
    flow.handle(at(0), FlowEvent::DemonstrationFinished);
    assert_stage(&flow, Stage::StationCheck);
    let prompts = flow.handle(at(1_000), FlowEvent::SwitchToDemoOnly);
    assert_eq!(
        prompts,
        vec![
            FlowPrompt::DemoOnlyEnabled,
            FlowPrompt::TrainingStarted {
                set: 1,
                target_reps: 10
            }
        ]
    );
    assert_stage(&flow, Stage::Training);
    assert_eq!(flow.mode(), RecordMode::DemoOnly);
}

#[test]
fn switching_mid_set_keeps_the_counted_reps_and_continues_manually() {
    let mut flow = FlowMachine::new(FlowConfig::new(2, 10, 60));
    start_training(&mut flow);
    for _ in 0..4 {
        flow.handle(at(1_000), FlowEvent::RepCompleted);
    }
    assert_eq!(flow.current_reps(), 4);

    let prompts = flow.handle(at(2_000), FlowEvent::SwitchToDemoOnly);
    assert_eq!(prompts, vec![FlowPrompt::DemoOnlyEnabled]);
    assert_stage(&flow, Stage::Training);
    assert_eq!(flow.current_reps(), 4, "in-progress counted reps survive");
    assert_eq!(flow.completed_sets(), 0);

    flow.handle(at(3_000), FlowEvent::ManualRepCompleted);
    assert_eq!(flow.current_reps(), 5);
    flow.handle(at(4_000), FlowEvent::ManualSetFinished);
    assert_stage(&flow, Stage::Rest);
    let record = flow.pending_record();
    assert!(record.is_none(), "rest has no saved record yet");
    flow.handle(at(5_000), FlowEvent::EndSession);
    let persisted = flow
        .pending_record()
        .expect("one finished set")
        .to_training_record(1, 0, 60, None)
        .expect("record converts");
    assert_eq!(persisted.mode(), RecordMode::DemoOnly);
    assert_eq!(persisted.sets()[0].reps, 5);
    assert_eq!(persisted.sets()[0].values, [0.0; 3]);
}

#[test]
fn a_manual_companion_set_records_completed_reps_without_metrics() {
    let mut flow = FlowMachine::new(
        FlowConfig::new(1, 10, 60)
            .with_exercise(ExerciseId::BicepsCurl)
            .demo_only(),
    );
    flow.handle(at(0), FlowEvent::DemonstrationSkipped);
    for _ in 0..7 {
        flow.handle(at(1_000), FlowEvent::ManualRepCompleted);
    }
    flow.handle(at(9_000), FlowEvent::ManualSetFinished);
    assert_stage(&flow, Stage::AwaitingSave);
    let record = flow.pending_record().expect("one manual set");
    let persisted = record
        .to_training_record(1, 0, 60, None)
        .expect("record converts");
    assert_eq!(persisted.exercise_id(), ExerciseId::BicepsCurl);
    assert_eq!(persisted.mode(), RecordMode::DemoOnly);
    assert_eq!(persisted.sets()[0].reps, 7);
    assert_eq!(persisted.sets()[0].target_reps, 10);
    assert_eq!(persisted.sets()[0].values, [0.0; 3]);
    assert_eq!(persisted.sets()[0].average_phase_seconds, [0.0; 2]);
}

#[test]
fn events_outside_their_stage_are_ignored() {
    let mut flow = FlowMachine::new(FlowConfig::new(3, 10, 60));
    assert!(flow.handle(at(0), FlowEvent::Pause).is_empty());
    assert!(!flow.is_paused());
    assert!(
        flow.handle(
            at(0),
            FlowEvent::SetFinished(summary(10, SetEndReason::Manual))
        )
        .is_empty()
    );
    assert_eq!(flow.completed_sets(), 0);
    assert!(flow.handle(at(0), FlowEvent::RestSkipped).is_empty());
    assert_stage(&flow, Stage::Demonstration);
    assert!(flow.handle(at(0), FlowEvent::StationLocked).is_empty());
    assert_stage(&flow, Stage::Demonstration);
    assert!(
        flow.handle(at(0), FlowEvent::RestTick(at(60_000)))
            .is_empty()
    );
    assert_stage(&flow, Stage::Demonstration);
    assert!(flow.handle(at(0), FlowEvent::RecordSaved).is_empty());
    assert_stage(&flow, Stage::Demonstration);
}

fn milestones(prompts: &[FlowPrompt]) -> Vec<u8> {
    prompts
        .iter()
        .filter_map(|prompt| match prompt {
            FlowPrompt::RepMilestone { reps, .. } => Some(*reps),
            _ => None,
        })
        .collect()
}

fn rest_tick(flow: &mut FlowMachine, seconds: u64) -> Vec<FlowPrompt> {
    flow.handle(at(0), FlowEvent::RestTick(Duration::from_secs(seconds)))
}

#[test]
fn a_ten_rep_set_only_speaks_at_three_five_eight_and_the_last_two() {
    let mut flow = FlowMachine::new(FlowConfig::new(1, 10, 60));
    start_training(&mut flow);

    let mut spoken = Vec::new();
    for _ in 0..10 {
        spoken.extend(milestones(&flow.handle(at(1_000), FlowEvent::RepCompleted)));
    }
    assert_eq!(
        spoken,
        vec![3, 5, 8, 9, 10],
        "the product spec speaks 3/5/8 plus the last two reps, not every rep"
    );
}

#[test]
fn the_last_two_milestones_are_derived_from_the_configured_target() {
    let mut flow = FlowMachine::new(FlowConfig::new(1, 12, 60));
    start_training(&mut flow);

    let mut spoken = Vec::new();
    for _ in 0..12 {
        spoken.extend(milestones(&flow.handle(at(1_000), FlowEvent::RepCompleted)));
    }
    assert_eq!(spoken, vec![3, 5, 8, 11, 12]);
}

#[test]
fn reps_outside_training_never_produce_a_milestone() {
    let mut flow = FlowMachine::new(FlowConfig::new(1, 10, 60));
    flow.handle(at(0), FlowEvent::DemonstrationFinished);
    for _ in 0..10 {
        assert!(flow.handle(at(0), FlowEvent::RepCompleted).is_empty());
    }
}

#[test]
fn rest_reminders_fire_once_at_ten_and_five_seconds() {
    let mut flow = FlowMachine::new(FlowConfig::new(2, 10, 60));
    start_training(&mut flow);
    flow.handle(
        at(20_000),
        FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
    );

    assert_eq!(rest_tick(&mut flow, 50), vec![FlowPrompt::RestTenSeconds]);
    assert!(
        rest_tick(&mut flow, 1).is_empty(),
        "re-entering the ten-second range must not repeat the reminder"
    );
    assert_eq!(rest_tick(&mut flow, 4), vec![FlowPrompt::RestFiveSeconds]);
    assert!(
        rest_tick(&mut flow, 4).is_empty(),
        "the five-second reminder is spoken once"
    );
    assert_eq!(rest_tick(&mut flow, 1), vec![FlowPrompt::RestFinished]);
}

#[test]
fn one_tick_that_crosses_both_thresholds_speaks_only_the_five_second_line() {
    let mut flow = FlowMachine::new(FlowConfig::new(2, 10, 60));
    start_training(&mut flow);
    flow.handle(
        at(20_000),
        FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
    );

    assert_eq!(
        rest_tick(&mut flow, 56),
        vec![FlowPrompt::RestFiveSeconds],
        "the arbiter allows one sentence; the more urgent line wins"
    );
    assert!(
        rest_tick(&mut flow, 1).is_empty(),
        "the skipped ten-second line must not arrive late"
    );
}

#[test]
fn pausing_freezes_rest_reminders_without_repeating_them() {
    let mut flow = FlowMachine::new(FlowConfig::new(2, 10, 60));
    start_training(&mut flow);
    flow.handle(
        at(20_000),
        FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
    );

    assert_eq!(rest_tick(&mut flow, 50), vec![FlowPrompt::RestTenSeconds]);
    flow.handle(at(21_000), FlowEvent::Pause);
    assert!(
        rest_tick(&mut flow, 120).is_empty(),
        "a paused rest timer does not move and cannot remind"
    );
    assert_eq!(flow.rest_remaining_seconds(), 10);
    flow.handle(at(22_000), FlowEvent::Resume);
    assert!(
        rest_tick(&mut flow, 1).is_empty(),
        "resuming below the threshold must not repeat the ten-second line"
    );
    assert_eq!(rest_tick(&mut flow, 4), vec![FlowPrompt::RestFiveSeconds]);
}

#[test]
fn extending_rest_resets_the_reminder_thresholds_for_the_new_countdown() {
    let mut flow = FlowMachine::new(FlowConfig::new(2, 10, 60));
    start_training(&mut flow);
    flow.handle(
        at(20_000),
        FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
    );

    assert_eq!(rest_tick(&mut flow, 50), vec![FlowPrompt::RestTenSeconds]);
    assert_eq!(
        flow.handle(at(21_000), FlowEvent::RestExtended),
        vec![FlowPrompt::RestExtended {
            remaining_seconds: 25
        }]
    );
    assert!(
        rest_tick(&mut flow, 1).is_empty(),
        "above the thresholds nothing is spoken"
    );
    assert_eq!(
        rest_tick(&mut flow, 14),
        vec![FlowPrompt::RestTenSeconds],
        "+15 seconds created a genuinely new ten-second crossing"
    );
    assert_eq!(rest_tick(&mut flow, 5), vec![FlowPrompt::RestFiveSeconds]);
}

#[test]
fn adjusting_the_next_target_only_changes_that_one_upcoming_set() {
    let mut flow = FlowMachine::new(FlowConfig::new(3, 10, 60));
    assert_eq!(flow.target_reps(), 10);
    start_training(&mut flow);
    flow.handle(
        at(20_000),
        FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
    );

    let prompts = flow.handle(at(21_000), FlowEvent::NextTargetAdjusted(12));
    assert_eq!(
        prompts,
        vec![FlowPrompt::NextTargetAdjusted {
            set: 2,
            target_reps: 12
        }]
    );
    assert_eq!(flow.target_reps(), 12);
    assert_eq!(
        flow.summaries()[0].target_reps,
        10,
        "the finished set's record is never rewritten"
    );

    flow.handle(at(22_000), FlowEvent::RestSkipped);
    let prompts = flow.handle(at(23_000), FlowEvent::StationLocked);
    assert_eq!(
        prompts,
        vec![FlowPrompt::TrainingStarted {
            set: 2,
            target_reps: 12
        }]
    );
    assert_eq!(
        milestones(&flow.handle(at(24_000), FlowEvent::RepCompleted)),
        Vec::<u8>::new(),
        "the fixed milestones still start at three reps"
    );
    flow.handle(
        at(40_000),
        FlowEvent::SetFinished(summary_with_target(12, 12, SetEndReason::TargetReached)),
    );
    assert_eq!(
        flow.target_reps(),
        10,
        "the override covers exactly one set, then the configured target returns"
    );

    flow.handle(at(41_000), FlowEvent::RestSkipped);
    let prompts = flow.handle(at(42_000), FlowEvent::StationLocked);
    assert_eq!(
        prompts,
        vec![FlowPrompt::TrainingStarted {
            set: 3,
            target_reps: 10
        }]
    );
    flow.handle(
        at(60_000),
        FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
    );
    let record = flow.pending_record().expect("three sets");
    assert_eq!(
        record
            .sets
            .iter()
            .map(|set| set.target_reps)
            .collect::<Vec<_>>(),
        vec![10, 12, 10]
    );
}

#[test]
fn the_next_target_adjustment_is_clamped_and_rest_only() {
    let mut flow = FlowMachine::new(FlowConfig::new(2, 10, 60));
    start_training(&mut flow);
    assert!(
        flow.handle(at(1_000), FlowEvent::NextTargetAdjusted(12))
            .is_empty(),
        "outside rest the stepper has no effect"
    );
    assert_eq!(flow.target_reps(), 10);

    flow.handle(
        at(20_000),
        FlowEvent::SetFinished(summary(10, SetEndReason::TargetReached)),
    );
    flow.handle(at(21_000), FlowEvent::NextTargetAdjusted(0));
    assert_eq!(flow.target_reps(), 1);
    flow.handle(at(22_000), FlowEvent::NextTargetAdjusted(200));
    assert_eq!(flow.target_reps(), 99);
}

#[test]
fn a_single_set_practice_finishes_after_that_set() {
    let mut flow = FlowMachine::new(FlowConfig::new(1, 8, 90));
    start_training(&mut flow);
    flow.handle(
        at(30_000),
        FlowEvent::SetFinished(summary(8, SetEndReason::TargetReached)),
    );
    assert_stage(&flow, Stage::AwaitingSave);
    assert_eq!(flow.completed_sets(), 1);
    assert_eq!(
        flow.rest_remaining_seconds(),
        0,
        "no rest after the last set"
    );
}

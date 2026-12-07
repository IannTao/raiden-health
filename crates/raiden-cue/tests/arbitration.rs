//! Dense synthetic-input tests for the live-cue decision matrix.
//!
//! Every test drives explicit millisecond timestamps, so no test depends on the
//! system clock, a render rate or a window.

use std::time::Duration;

use raiden_cue::{
    CueDecision, CueDisplay, CueDropReason, CueObservation, IssueFlags, LiveCueArbitrator,
    LiveCueConfig, LiveIssue,
};

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn show_issue(decision: CueDecision) -> Option<LiveIssue> {
    match decision {
        CueDecision::Show { cue, .. } => Some(cue.issue),
        _ => None,
    }
}

#[test]
fn simultaneous_issues_use_the_documented_priority_order() {
    let cases = [
        (
            vec![
                LiveIssue::ShallowDepth,
                LiveIssue::KneeInward,
                LiveIssue::DescentTooFast,
                LiveIssue::FullBodyLost,
            ],
            LiveIssue::FullBodyLost,
        ),
        (
            vec![
                LiveIssue::ShallowDepth,
                LiveIssue::KneeInward,
                LiveIssue::DescentTooFast,
            ],
            LiveIssue::DescentTooFast,
        ),
        (
            vec![LiveIssue::ShallowDepth, LiveIssue::KneeInward],
            LiveIssue::KneeInward,
        ),
        (vec![LiveIssue::ShallowDepth], LiveIssue::ShallowDepth),
    ];

    for (index, (detected, expected)) in cases.into_iter().enumerate() {
        let mut arbitrator = LiveCueArbitrator::default();
        let decision = arbitrator
            .observe(CueObservation::new(ms(index as u64 * 10_000), 0).with_issues(detected));
        assert_eq!(show_issue(decision), Some(expected));
    }
}

#[test]
fn every_pair_of_issues_has_a_deterministic_winner() {
    for first in LiveIssue::ALL {
        for second in LiveIssue::ALL {
            let mut arbitrator = LiveCueArbitrator::default();
            let decision = arbitrator
                .observe(CueObservation::new(Duration::ZERO, 0).with_issues([first, second]));
            let expected = if first.priority() <= second.priority() {
                first
            } else {
                second
            };
            assert_eq!(show_issue(decision), Some(expected));
        }
    }
}

#[test]
fn a_visible_cue_blocks_every_new_cue_even_at_higher_priority() {
    let mut arbitrator = LiveCueArbitrator::default();
    let first = arbitrator
        .observe(CueObservation::new(Duration::ZERO, 0).with_issues([LiveIssue::ShallowDepth]));
    assert_eq!(show_issue(first), Some(LiveIssue::ShallowDepth));

    let second = arbitrator.observe(
        CueObservation::new(ms(100), 1)
            .with_issues([LiveIssue::FullBodyLost])
            .with_visible(true),
    );
    assert_eq!(second, CueDecision::Dropped(CueDropReason::CueVisible));
}

#[test]
fn one_cycle_can_only_spend_one_cue() {
    let mut arbitrator = LiveCueArbitrator::default();
    assert!(matches!(
        arbitrator
            .observe(CueObservation::new(Duration::ZERO, 7).with_issues([LiveIssue::KneeInward])),
        CueDecision::Show { .. }
    ));

    // Long after the cooldown, the same cycle must still be silent.
    assert_eq!(
        arbitrator
            .observe(CueObservation::new(ms(60_000), 7).with_issues([LiveIssue::DescentTooFast])),
        CueDecision::Dropped(CueDropReason::CycleAlreadyUsed)
    );
}

#[test]
fn cooldown_boundary_is_five_seconds() {
    let mut arbitrator = LiveCueArbitrator::default();
    assert!(matches!(
        arbitrator
            .observe(CueObservation::new(Duration::ZERO, 0).with_issues([LiveIssue::ShallowDepth])),
        CueDecision::Show { .. }
    ));

    assert_eq!(
        arbitrator
            .observe(CueObservation::new(ms(4_999), 1).with_issues([LiveIssue::ShallowDepth])),
        CueDecision::CoolingDown { remaining: ms(1) }
    );

    assert_eq!(
        show_issue(
            arbitrator
                .observe(CueObservation::new(ms(5_000), 1).with_issues([LiveIssue::ShallowDepth]))
        ),
        Some(LiveIssue::ShallowDepth)
    );
}

#[test]
fn consecutive_frames_never_stack_more_than_one_cue() {
    let mut arbitrator = LiveCueArbitrator::default();
    let mut display = CueDisplay::new(ms(4_000));
    let mut shows = Vec::new();

    // 60 frames at 33 ms with every issue present the whole time.
    for frame in 0..60u64 {
        let timestamp = ms(frame * 33);
        let visible = display.is_visible(timestamp);
        let decision = arbitrator.observe(
            CueObservation::new(timestamp, 0)
                .with_issues(LiveIssue::ALL)
                .with_visible(visible),
        );
        if matches!(decision, CueDecision::Show { .. }) {
            shows.push(timestamp);
        }
        display.apply(timestamp, decision);
        assert!(
            !(visible && matches!(decision, CueDecision::Show { .. })),
            "a second cue appeared while one was visible at {timestamp:?}"
        );
    }

    assert_eq!(shows, vec![Duration::ZERO]);
}

#[test]
fn muting_silences_speech_without_changing_display_cycle_or_cooldown_accounting() {
    let mut muted = LiveCueArbitrator::default();
    let muted_decision = muted.observe(
        CueObservation::new(ms(10_000), 0)
            .with_issues([LiveIssue::KneeInward])
            .with_muted(true),
    );
    assert_eq!(
        muted_decision,
        CueDecision::Show {
            cue: raiden_cue::LiveCue::for_issue(LiveIssue::KneeInward),
            speak: false,
        }
    );

    // Muting does not reset the per-cycle budget.
    assert_eq!(
        muted.observe(
            CueObservation::new(ms(10_100), 0)
                .with_issues([LiveIssue::KneeInward])
                .with_muted(true)
        ),
        CueDecision::Dropped(CueDropReason::CycleAlreadyUsed)
    );

    // Muting does not reset the cooldown either.
    assert_eq!(
        muted.observe(
            CueObservation::new(ms(10_500), 1)
                .with_issues([LiveIssue::KneeInward])
                .with_muted(true)
        ),
        CueDecision::CoolingDown {
            remaining: ms(4_500)
        }
    );

    let unmuted = muted.observe(
        CueObservation::new(ms(15_000), 1)
            .with_issues([LiveIssue::KneeInward])
            .with_muted(false),
    );
    assert_eq!(
        show_issue(unmuted),
        Some(LiveIssue::KneeInward),
        "after cooldown a fresh cue may speak again"
    );
    assert!(matches!(unmuted, CueDecision::Show { speak: true, .. }));
}

#[test]
fn an_empty_frame_is_idle_and_consumes_nothing() {
    let mut arbitrator = LiveCueArbitrator::default();
    assert_eq!(
        arbitrator.observe(CueObservation::new(Duration::ZERO, 0)),
        CueDecision::Idle
    );
    let decision = arbitrator
        .observe(CueObservation::new(Duration::ZERO, 0).with_issues([LiveIssue::ShallowDepth]));
    assert!(matches!(decision, CueDecision::Show { .. }));
}

#[test]
fn a_new_cycle_waits_for_cooldown_but_not_for_the_display_hold() {
    let mut arbitrator = LiveCueArbitrator::default();
    assert!(matches!(
        arbitrator
            .observe(CueObservation::new(Duration::ZERO, 0).with_issues([LiveIssue::ShallowDepth])),
        CueDecision::Show { .. }
    ));

    // Display hold ends at 4 s, cooldown at 5 s.
    assert_eq!(
        arbitrator
            .observe(CueObservation::new(ms(4_500), 1).with_issues([LiveIssue::ShallowDepth])),
        CueDecision::CoolingDown { remaining: ms(500) }
    );
    assert_eq!(
        show_issue(
            arbitrator
                .observe(CueObservation::new(ms(5_000), 1).with_issues([LiveIssue::ShallowDepth]))
        ),
        Some(LiveIssue::ShallowDepth)
    );
}

#[test]
fn non_monotonic_time_resets_temporal_state() {
    let mut arbitrator = LiveCueArbitrator::default();
    assert!(matches!(
        arbitrator.observe(CueObservation::new(ms(10_000), 3).with_issues([LiveIssue::KneeInward])),
        CueDecision::Show { .. }
    ));
    assert_eq!(
        arbitrator.observe(CueObservation::new(ms(10_100), 3).with_issues([LiveIssue::KneeInward])),
        CueDecision::Dropped(CueDropReason::CycleAlreadyUsed)
    );

    // Rewind (new replay timeline): the same cycle may fire again.
    assert_eq!(
        show_issue(
            arbitrator.observe(
                CueObservation::new(Duration::ZERO, 3).with_issues([LiveIssue::KneeInward])
            )
        ),
        Some(LiveIssue::KneeInward)
    );
}

#[test]
fn a_long_dense_sequence_never_violates_the_contract() {
    let mut arbitrator = LiveCueArbitrator::new(LiveCueConfig::default());
    let mut display = CueDisplay::new(LiveCueConfig::default().display_hold);
    let mut last_show: Option<Duration> = None;
    let mut used_cycles = Vec::new();
    let mut shows = 0u32;

    for frame in 0..2_000u64 {
        let timestamp = ms(frame * 33);
        let cycle = (frame / 18) as u32;
        let pattern = frame % 7;
        let detected: &[LiveIssue] = match pattern {
            0 => &[LiveIssue::FullBodyLost, LiveIssue::KneeInward],
            1 => &[LiveIssue::DescentTooFast],
            2 => &[LiveIssue::KneeInward, LiveIssue::ShallowDepth],
            3 => &[LiveIssue::ShallowDepth],
            4 => &[LiveIssue::FullBodyLost],
            5 => &[LiveIssue::KneeInward],
            _ => &[],
        };
        let visible = display.is_visible(timestamp);
        let decision = arbitrator.observe(
            CueObservation::new(timestamp, cycle)
                .with_issues(detected.iter().copied())
                .with_visible(visible)
                .with_muted(frame % 11 == 0),
        );

        if let CueDecision::Show { cue, .. } = decision {
            if let Some(previous) = last_show {
                assert!(
                    timestamp.saturating_sub(previous) >= ms(5_000),
                    "cue at {timestamp:?} came less than 5 s after {previous:?}"
                );
            }
            assert!(
                !used_cycles.contains(&cycle),
                "cycle {cycle} produced more than one cue"
            );
            assert_eq!(some_issue(cue.issue, detected), Some(cue.issue));
            used_cycles.push(cycle);
            last_show = Some(timestamp);
            shows += 1;
        }
        display.apply(timestamp, decision);
    }

    assert!(shows >= 5, "the dense sequence should produce several cues");
    assert_eq!(arbitrator.shown_count(), u64::from(shows));
}

fn some_issue(issue: LiveIssue, detected: &[LiveIssue]) -> Option<LiveIssue> {
    let flags: IssueFlags = detected.iter().copied().collect();
    flags.contains(issue).then_some(issue)
}

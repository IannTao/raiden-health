//! Deterministic keypoint-sequence tests for the squat analyzer.
//!
//! The helper pose is a front-on, fully visible COCO-17 body. `depth` moves the
//! hips toward the knees; `valgus` moves the knees toward the midline. Every
//! test feeds explicit millisecond timestamps, so no test uses wall-clock time.

use std::time::Duration;

use raiden_pose::{Keypoint, KeypointKind, Pose};
use raiden_squat::{
    DEFAULT_TARGET_REPS, SetEndReason, SquatAnalyzer, SquatConfig, SquatEvent, SquatPhase,
};

const FRAME_MS: u64 = 33;

fn base_pose(depth: f32, valgus: f32) -> Pose {
    let mut keypoints = [Keypoint::missing(); 17];
    let set = |keypoints: &mut [Keypoint; 17], kind: KeypointKind, x: f32, y: f32| {
        keypoints[kind.coco_index()] = Keypoint::new(x, y, 0.95);
    };
    // Standing hip-to-knee span is 0.24, so depth 1.0 puts the hip at knee
    // height. Standing knee width / ankle width is 0.16 / 0.18 = 0.889.
    let hip_y = 0.46 + depth.clamp(-0.2, 1.2) * 0.24;
    let knee_half = 0.08 * (1.0 - valgus.clamp(0.0, 0.8));
    set(&mut keypoints, KeypointKind::LeftShoulder, 0.44, 0.20);
    set(&mut keypoints, KeypointKind::RightShoulder, 0.56, 0.20);
    set(&mut keypoints, KeypointKind::LeftElbow, 0.40, 0.34);
    set(&mut keypoints, KeypointKind::RightElbow, 0.60, 0.34);
    set(&mut keypoints, KeypointKind::LeftWrist, 0.42, 0.42);
    set(&mut keypoints, KeypointKind::RightWrist, 0.58, 0.42);
    set(&mut keypoints, KeypointKind::LeftHip, 0.44, hip_y);
    set(&mut keypoints, KeypointKind::RightHip, 0.56, hip_y);
    set(
        &mut keypoints,
        KeypointKind::LeftKnee,
        0.5 - knee_half,
        0.70,
    );
    set(
        &mut keypoints,
        KeypointKind::RightKnee,
        0.5 + knee_half,
        0.70,
    );
    set(&mut keypoints, KeypointKind::LeftAnkle, 0.41, 0.92);
    set(&mut keypoints, KeypointKind::RightAnkle, 0.59, 0.92);
    Pose::new(keypoints)
}

fn standing() -> Pose {
    base_pose(0.0, 0.0)
}

struct Clock {
    now: u64,
}

impl Clock {
    fn new() -> Self {
        Self { now: 0 }
    }

    fn frame(
        &mut self,
        pose: Option<&Pose>,
        events: &mut Vec<SquatEvent>,
        analyzer: &mut SquatAnalyzer,
    ) {
        events.extend(analyzer.update(Duration::from_millis(self.now), pose));
        self.now += FRAME_MS;
    }

    fn hold(
        &mut self,
        pose: Option<&Pose>,
        milliseconds: u64,
        events: &mut Vec<SquatEvent>,
        analyzer: &mut SquatAnalyzer,
    ) {
        let frames = milliseconds.div_ceil(FRAME_MS);
        for _ in 0..frames {
            self.frame(pose, events, analyzer);
        }
    }
}

fn feed_rep(
    analyzer: &mut SquatAnalyzer,
    clock: &mut Clock,
    events: &mut Vec<SquatEvent>,
    depth: f32,
    valgus: f32,
    descent_ms: u64,
    ascent_ms: u64,
) {
    clock.hold(Some(&standing()), 400, events, analyzer);
    let descent_frames = (descent_ms / FRAME_MS).max(1);
    for step in 1..=descent_frames {
        let fraction = step as f32 / descent_frames as f32;
        clock.frame(
            Some(&base_pose(depth * fraction, valgus * fraction)),
            events,
            analyzer,
        );
    }
    clock.hold(Some(&base_pose(depth, valgus)), 100, events, analyzer);
    let ascent_frames = (ascent_ms / FRAME_MS).max(1);
    for step in (0..=ascent_frames).rev() {
        let fraction = step as f32 / ascent_frames as f32;
        clock.frame(
            Some(&base_pose(depth * fraction, valgus * fraction)),
            events,
            analyzer,
        );
    }
    clock.hold(Some(&standing()), 400, events, analyzer);
}

fn count_reps(events: &[SquatEvent]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, SquatEvent::Rep(_)))
        .count()
}

fn count_pauses(events: &[SquatEvent]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, SquatEvent::Paused { .. }))
        .count()
}

fn summary(events: &[SquatEvent]) -> Option<&raiden_squat::SquatSetSummary> {
    events.iter().find_map(|event| match event {
        SquatEvent::SetEnded(summary) => Some(summary),
        _ => None,
    })
}

fn assert_gentle(advice: &[String; 3]) {
    for line in advice {
        assert!(!line.contains("标准"), "absolute wording: {line}");
        assert!(!line.contains("错误"), "absolute wording: {line}");
        assert!(!line.contains("不达标"), "absolute wording: {line}");
        assert!(!line.contains("医疗"), "medical wording: {line}");
        assert!(!line.contains("诊断"), "medical wording: {line}");
        assert!(!line.contains("治疗"), "medical wording: {line}");
    }
}

#[test]
fn normal_ten_reps_auto_end_the_set() {
    let mut analyzer = SquatAnalyzer::default();
    let mut clock = Clock::new();
    let mut events = Vec::new();
    for _ in 0..10 {
        feed_rep(
            &mut analyzer,
            &mut clock,
            &mut events,
            0.85,
            0.0,
            1_500,
            1_500,
        );
    }

    assert_eq!(count_reps(&events), 10);
    let summary = summary(&events).expect("target must end the set");
    assert_eq!(summary.reason, SetEndReason::TargetReached);
    assert_eq!(summary.reps, 10);
    assert_eq!(summary.target_reps, DEFAULT_TARGET_REPS);
    assert_eq!(summary.depth.sufficient, 10);
    assert_eq!(summary.valgus.tendency_reps, 0);
    assert_eq!(summary.tempo.fast_descent_reps, 0);
    assert_gentle(&summary.advice);

    // A rep after the set ended must not be counted.
    feed_rep(
        &mut analyzer,
        &mut clock,
        &mut events,
        0.85,
        0.0,
        1_500,
        1_500,
    );
    assert_eq!(count_reps(&events), 10);
    assert_eq!(analyzer.reps().len(), 10);
}

#[test]
fn too_shallow_attempts_are_not_counted() {
    let mut analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(8));
    let mut clock = Clock::new();
    let mut events = Vec::new();

    for _ in 0..3 {
        feed_rep(&mut analyzer, &mut clock, &mut events, 0.20, 0.0, 900, 900);
    }
    assert_eq!(count_reps(&events), 0);
    assert_eq!(analyzer.shallow_attempts(), 3);

    feed_rep(
        &mut analyzer,
        &mut clock,
        &mut events,
        0.85,
        0.0,
        1_500,
        1_500,
    );
    assert_eq!(count_reps(&events), 1);
    assert_eq!(analyzer.snapshot().phase, SquatPhase::Standing);
}

#[test]
fn shallow_but_counted_reps_produce_a_shallow_depth_advice() {
    let mut analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(8));
    let mut clock = Clock::new();
    let mut events = Vec::new();
    for _ in 0..8 {
        feed_rep(
            &mut analyzer,
            &mut clock,
            &mut events,
            0.35,
            0.0,
            1_500,
            1_500,
        );
    }
    let summary = summary(&events).expect("8 reps must end the set");
    assert_eq!(summary.reps, 8);
    assert_eq!(summary.depth.sufficient, 0);
    assert_eq!(summary.depth.shallow, 8);
    assert_eq!(summary.depth.sufficient_ratio, 0.0);
    assert!(summary.advice[0].contains("略浅"), "{}", summary.advice[0]);
    assert_gentle(&summary.advice);
}

#[test]
fn knee_inward_reps_are_counted_in_the_valgus_advice() {
    let mut analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(8));
    let mut clock = Clock::new();
    let mut events = Vec::new();
    for rep in 0..8 {
        let valgus = if rep < 3 { 0.30 } else { 0.0 };
        feed_rep(
            &mut analyzer,
            &mut clock,
            &mut events,
            0.85,
            valgus,
            1_500,
            1_500,
        );
    }
    let summary = summary(&events).expect("8 reps must end the set");
    assert_eq!(summary.valgus.tendency_reps, 3);
    assert!(
        summary.advice[1].contains("向内靠拢"),
        "{}",
        summary.advice[1]
    );
    assert_gentle(&summary.advice);
}

#[test]
fn fast_descent_is_reported_without_judging_the_rep() {
    let mut analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(8));
    let mut clock = Clock::new();
    let mut events = Vec::new();
    for _ in 0..8 {
        feed_rep(
            &mut analyzer,
            &mut clock,
            &mut events,
            0.85,
            0.0,
            800,
            1_500,
        );
    }
    let summary = summary(&events).expect("8 reps must end the set");
    assert_eq!(summary.reps, 8);
    assert_eq!(summary.tempo.fast_descent_reps, 8);
    assert!(summary.advice[2].contains("偏快"), "{}", summary.advice[2]);
    assert_gentle(&summary.advice);
}

#[test]
fn loss_over_two_seconds_pauses_once_and_discards_the_partial_rep() {
    let mut analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(8));
    let mut clock = Clock::new();
    let mut events = Vec::new();

    clock.hold(Some(&standing()), 400, &mut events, &mut analyzer);
    // Descend halfway, then lose every required keypoint for 2.1 seconds.
    for step in 1..=20 {
        let fraction = step as f32 / 20.0;
        clock.frame(
            Some(&base_pose(0.85 * fraction, 0.0)),
            &mut events,
            &mut analyzer,
        );
    }
    clock.hold(None, 2_100, &mut events, &mut analyzer);
    clock.hold(Some(&standing()), 800, &mut events, &mut analyzer);

    assert_eq!(count_pauses(&events), 1);
    assert_eq!(count_reps(&events), 0);
    let paused = events
        .iter()
        .find_map(|event| match event {
            SquatEvent::Paused { guidance, .. } => Some(guidance),
            _ => None,
        })
        .expect("pause guidance");
    assert!(paused.contains("计数已暂停"));
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, SquatEvent::Resumed))
            .count(),
        1
    );

    // A complete rep after recovery is counted normally.
    feed_rep(
        &mut analyzer,
        &mut clock,
        &mut events,
        0.85,
        0.0,
        1_500,
        1_500,
    );
    assert_eq!(count_reps(&events), 1);
}

#[test]
fn loss_under_two_seconds_does_not_pause() {
    let mut analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(8));
    let mut clock = Clock::new();
    let mut events = Vec::new();
    feed_rep(
        &mut analyzer,
        &mut clock,
        &mut events,
        0.85,
        0.0,
        1_500,
        1_500,
    );
    clock.hold(None, 1_900, &mut events, &mut analyzer);
    clock.hold(Some(&standing()), 800, &mut events, &mut analyzer);
    feed_rep(
        &mut analyzer,
        &mut clock,
        &mut events,
        0.85,
        0.0,
        1_500,
        1_500,
    );

    assert_eq!(count_pauses(&events), 0);
    assert_eq!(count_reps(&events), 2);
}

#[test]
fn a_six_second_loss_still_emits_only_one_guidance_line() {
    let mut analyzer = SquatAnalyzer::default();
    let mut clock = Clock::new();
    let mut events = Vec::new();
    clock.hold(Some(&standing()), 400, &mut events, &mut analyzer);
    clock.hold(None, 6_000, &mut events, &mut analyzer);
    assert_eq!(count_pauses(&events), 1);
}

#[test]
fn a_single_missing_frame_does_not_break_a_rep() {
    let mut analyzer = SquatAnalyzer::default();
    let mut clock = Clock::new();
    let mut events = Vec::new();
    clock.hold(Some(&standing()), 400, &mut events, &mut analyzer);
    for step in 1..=20 {
        let fraction = step as f32 / 20.0;
        clock.frame(
            Some(&base_pose(0.85 * fraction, 0.0)),
            &mut events,
            &mut analyzer,
        );
        if step == 10 {
            clock.frame(None, &mut events, &mut analyzer);
        }
    }
    for step in (0..=20).rev() {
        let fraction = step as f32 / 20.0;
        clock.frame(
            Some(&base_pose(0.85 * fraction, 0.0)),
            &mut events,
            &mut analyzer,
        );
    }
    clock.hold(Some(&standing()), 400, &mut events, &mut analyzer);
    assert_eq!(count_pauses(&events), 0);
    assert_eq!(count_reps(&events), 1);
}

#[test]
fn manual_end_keeps_the_reps_so_far() {
    let mut analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(10));
    let mut clock = Clock::new();
    let mut events = Vec::new();
    for _ in 0..3 {
        feed_rep(
            &mut analyzer,
            &mut clock,
            &mut events,
            0.85,
            0.0,
            1_500,
            1_500,
        );
    }
    let summary = analyzer.end_set();
    assert_eq!(summary.reason, SetEndReason::Manual);
    assert_eq!(summary.reps, 3);
    assert_eq!(summary.target_reps, 10);
    assert_gentle(&summary.advice);
    assert!(analyzer.is_ended());

    // Ending twice returns the same immutable summary.
    let again = analyzer.end_set();
    assert_eq!(again, summary);
    feed_rep(
        &mut analyzer,
        &mut clock,
        &mut events,
        0.85,
        0.0,
        1_500,
        1_500,
    );
    assert_eq!(analyzer.reps().len(), 3);
}

#[test]
fn target_is_clamped_to_the_product_range() {
    let analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(2));
    assert_eq!(analyzer.target_reps(), 8);
    let analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(30));
    assert_eq!(analyzer.target_reps(), 12);
}

#[test]
fn the_same_sequence_produces_the_same_events() {
    fn run() -> (Vec<SquatEvent>, raiden_squat::SquatSetSummary) {
        let mut analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(8));
        let mut clock = Clock::new();
        let mut events = Vec::new();
        for rep in 0..8 {
            let valgus = if rep % 3 == 0 { 0.25 } else { 0.0 };
            let descent = if rep % 2 == 0 { 800 } else { 1_800 };
            feed_rep(
                &mut analyzer,
                &mut clock,
                &mut events,
                0.85,
                valgus,
                descent,
                1_500,
            );
        }
        let summary = analyzer.end_set();
        (events, summary)
    }
    let first = run();
    let second = run();
    assert_eq!(first, second);
}

#[test]
fn every_finished_cycle_emits_an_attempt_before_the_rep() {
    let mut analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(8));
    let mut clock = Clock::new();
    let mut events = Vec::new();
    feed_rep(
        &mut analyzer,
        &mut clock,
        &mut events,
        0.85,
        0.0,
        800,
        1_500,
    );

    let attempt = events
        .iter()
        .find_map(|event| match event {
            SquatEvent::Attempt(attempt) => Some(attempt.clone()),
            _ => None,
        })
        .expect("a finished cycle must emit an attempt");
    assert_eq!(attempt.index, 1);
    assert!(attempt.counted);
    assert!(attempt.fast_descent);
    assert!(!attempt.knee_inward);
    assert!(!attempt.depth_insufficient);
    assert_eq!(analyzer.attempts(), 1);

    let attempt_position = events
        .iter()
        .position(|event| matches!(event, SquatEvent::Attempt(_)))
        .unwrap();
    let rep_position = events
        .iter()
        .position(|event| matches!(event, SquatEvent::Rep(_)))
        .unwrap();
    assert!(attempt_position < rep_position);
}

#[test]
fn a_shallow_cycle_emits_an_uncounted_attempt_with_flags() {
    let mut analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(8));
    let mut clock = Clock::new();
    let mut events = Vec::new();
    feed_rep(&mut analyzer, &mut clock, &mut events, 0.20, 0.0, 900, 900);

    assert_eq!(count_reps(&events), 0);
    let attempt = events
        .iter()
        .find_map(|event| match event {
            SquatEvent::Attempt(attempt) => Some(attempt.clone()),
            _ => None,
        })
        .expect("a shallow cycle still emits an attempt");
    assert!(!attempt.counted);
    assert!(attempt.depth_insufficient);
    assert_eq!(analyzer.shallow_attempts(), 1);
    assert_eq!(analyzer.attempts(), 1);
}

#[test]
fn knee_inward_is_flagged_per_attempt() {
    let mut analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(8));
    let mut clock = Clock::new();
    let mut events = Vec::new();
    feed_rep(
        &mut analyzer,
        &mut clock,
        &mut events,
        0.85,
        0.30,
        1_500,
        1_500,
    );

    let attempt = events
        .iter()
        .find_map(|event| match event {
            SquatEvent::Attempt(attempt) => Some(attempt),
            _ => None,
        })
        .expect("attempt");
    assert!(attempt.knee_inward, "ratio={}", attempt.knee_ankle_ratio);
}

#[test]
fn interrupt_keeps_counted_reps_and_discards_the_partial_cycle() {
    let mut analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(8));
    let mut clock = Clock::new();
    let mut events = Vec::new();
    feed_rep(
        &mut analyzer,
        &mut clock,
        &mut events,
        0.85,
        0.0,
        1_500,
        1_500,
    );
    assert_eq!(analyzer.reps().len(), 1);

    // Descend halfway, then pause for a long wall-clock gap.
    for step in 1..=10 {
        let fraction = step as f32 / 10.0;
        clock.frame(
            Some(&base_pose(0.85 * fraction, 0.0)),
            &mut events,
            &mut analyzer,
        );
    }
    analyzer.interrupt();
    clock.hold(Some(&standing()), 5_000, &mut events, &mut analyzer);

    assert_eq!(analyzer.reps().len(), 1, "counted reps must survive");
    assert_eq!(analyzer.attempts(), 1, "the partial cycle was discarded");

    feed_rep(
        &mut analyzer,
        &mut clock,
        &mut events,
        0.85,
        0.0,
        1_500,
        1_500,
    );
    assert_eq!(analyzer.reps().len(), 2);
}

#[test]
fn generic_interface_counts_and_summarises_like_the_detailed_form() {
    use raiden_exercise::{ExerciseEvent, ExerciseId};

    fn run_generic() -> (Vec<ExerciseEvent>, raiden_exercise::SetSummary) {
        let mut analyzer = raiden_squat::create_analyzer(
            ExerciseId::GobletSquat,
            SquatConfig::default().with_target_reps(8),
        )
        .expect("goblet squat has an analyzer");
        assert_eq!(analyzer.exercise_id(), ExerciseId::GobletSquat);
        let mut events = Vec::new();
        let mut now_ms = 0u64;
        let mut frame = |pose: &Pose, events: &mut Vec<ExerciseEvent>| {
            events.extend(analyzer.push_frame(Duration::from_millis(now_ms), Some(pose)));
            now_ms += FRAME_MS;
        };
        for _ in 0..8 {
            for _ in 0..12 {
                frame(&standing(), &mut events);
            }
            for step in 1..=45 {
                frame(&base_pose(0.85 * step as f32 / 45.0, 0.0), &mut events);
            }
            for _ in 0..3 {
                frame(&base_pose(0.85, 0.0), &mut events);
            }
            for step in (0..=45).rev() {
                frame(&base_pose(0.85 * step as f32 / 45.0, 0.0), &mut events);
            }
            for _ in 0..12 {
                frame(&standing(), &mut events);
            }
        }
        let summary = analyzer.finish_set();
        (events, summary)
    }

    let (events, generic) = run_generic();
    let reps = events
        .iter()
        .filter(|event| matches!(event, ExerciseEvent::Rep(_)))
        .count();
    assert_eq!(reps, 8);
    assert_eq!(generic.exercise_id, ExerciseId::GobletSquat);
    assert_eq!(generic.reps, 8);
    assert_eq!(generic.target_reps, 8);
    assert_eq!(generic.attempts, 8);
    assert_eq!(generic.metrics.len(), 3);
    assert!((generic.metrics[0].value - 1.0).abs() < 1e-6);
    assert_eq!(generic.metrics[1].value, 0.0);
    assert_eq!(generic.metrics[2].value, 0.0);
    assert_gentle(&generic.advice);

    // The same deterministic input through the generic interface is stable.
    let (second_events, second) = run_generic();
    assert_eq!(events, second_events);
    assert_eq!(generic, second);
}

#[test]
fn other_exercises_return_no_analyzer_here_instead_of_panicking() {
    use raiden_exercise::ExerciseId;

    for id in [
        ExerciseId::ReverseLunge,
        ExerciseId::StandingPress,
        ExerciseId::BicepsCurl,
        ExerciseId::LateralRaise,
    ] {
        assert!(
            raiden_squat::create_analyzer(id, SquatConfig::default()).is_none(),
            "{} is implemented in raiden-exercise, not raiden-squat",
            id.as_str()
        );
    }
    assert!(
        raiden_squat::create_analyzer(ExerciseId::GobletSquat, SquatConfig::default()).is_some()
    );
}

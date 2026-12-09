//! Deterministic end-to-end duration check for the default session.
//!
//! Running the real five-minute GUI on every change is noisy, so the budget is
//! computed from real timestamps: the committed `standard` benchmark is replayed
//! through the same `SquatAnalyzer` the app uses, which gives the exact duration
//! of ten effective reps at the bundled rep cadence. The demonstration, rest and
//! station-check parts are fixed product constants. The result must land inside
//! the 4.5–6 minute acceptance window; `docs/validation/mvp-7` records the
//! measured GUI run and the error sources.

use std::path::Path;
use std::time::Duration;

use raiden_app::timing::{
    DEMONSTRATION_SECONDS, MAX_SESSION_SECONDS, MIN_SESSION_SECONDS, REST_SECONDS, SETS,
    TARGET_REPS, TimingBreakdown, default_session_estimate,
};
use raiden_exercise::{ExerciseEvent, ExerciseId};
use raiden_pose::{Keypoint, Pose};
use raiden_squat::SquatConfig;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct KeypointDump {
    frames: Vec<KeypointFrame>,
}

#[derive(Debug, Deserialize)]
struct KeypointFrame {
    timestamp_ms: u64,
    keypoints: Vec<DumpKeypoint>,
}

#[derive(Debug, Deserialize)]
struct DumpKeypoint {
    x: f32,
    y: f32,
    confidence: f32,
}

fn pose_from(keypoints: &[DumpKeypoint]) -> Option<Pose> {
    if keypoints.len() != 17 {
        return None;
    }
    let mut values = [Keypoint::missing(); 17];
    for (slot, keypoint) in values.iter_mut().zip(keypoints) {
        *slot = Keypoint::new(keypoint.x, keypoint.y, keypoint.confidence);
    }
    Some(Pose::new(values))
}

#[test]
fn the_default_session_lands_inside_the_acceptance_window() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dump: KeypointDump = serde_json::from_slice(
        &std::fs::read(root.join("benchmarks/squat/standard.keypoints.json"))
            .expect("read standard keypoints"),
    )
    .expect("parse standard keypoints");

    let mut analyzer = raiden_squat::create_analyzer(
        ExerciseId::GobletSquat,
        SquatConfig::default().with_target_reps(TARGET_REPS),
    )
    .expect("goblet squat analyzer");
    let mut first_timestamp = None;
    let mut ended_at = None;
    let mut reps = 0u32;

    for frame in &dump.frames {
        let timestamp = Duration::from_millis(frame.timestamp_ms);
        first_timestamp.get_or_insert(timestamp);
        let pose = pose_from(&frame.keypoints);
        for event in analyzer.push_frame(timestamp, pose.as_ref()) {
            if matches!(event, ExerciseEvent::SetEnded(_)) {
                ended_at = Some(timestamp);
            }
            if matches!(event, ExerciseEvent::Rep(_)) {
                reps += 1;
            }
        }
    }

    assert_eq!(
        reps,
        u32::from(TARGET_REPS),
        "the standard benchmark must count 10 reps"
    );
    let ended_at = ended_at.expect("the set must end at the target");
    let first_timestamp = first_timestamp.expect("frames exist");
    let set_seconds = (ended_at - first_timestamp).as_secs_f32();
    let rep_seconds = set_seconds / f32::from(TARGET_REPS);

    let estimate = default_session_estimate(rep_seconds);
    let expected = TimingBreakdown {
        demonstration: DEMONSTRATION_SECONDS,
        sets: set_seconds * f32::from(SETS),
        rests: f32::from(REST_SECONDS) * 2.0,
        stations: raiden_app::timing::STATION_SECONDS * f32::from(SETS),
    };
    println!("standard set: {set_seconds:.2}s for 10 reps ({rep_seconds:.3}s/rep)");
    println!("default-session model: {estimate}");

    assert!(
        (2.0..=8.0).contains(&rep_seconds),
        "replayed rep cadence looks implausible: {rep_seconds:.3}s"
    );
    assert_eq!(estimate, expected);
    assert!(
        estimate.is_within_acceptance()
            && (MIN_SESSION_SECONDS..=MAX_SESSION_SECONDS).contains(&estimate.total()),
        "default session leaves the 270–360s window: {estimate}"
    );
    assert!(
        (300.0..=360.0).contains(&estimate.total()),
        "the owner report should quote a realistic five-minute baseline: {estimate}"
    );
}

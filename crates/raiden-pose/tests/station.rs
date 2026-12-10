use std::time::Duration;

use raiden_pose::keypoint::{Keypoint, KeypointKind, Pose};
use raiden_pose::station::{
    StationCheck, StationConfig, StationIssue, StationState, synthetic_pose,
};

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

#[test]
fn exactly_one_and_a_half_seconds_unlocks() {
    let mut check = StationCheck::default();
    let pose = synthetic_pose(0.0);
    assert!(!check.update(ms(0), Some(&pose)).is_ready());
    assert!(!check.update(ms(1_499), Some(&pose)).is_ready());
    let snapshot = check.update(ms(1_500), Some(&pose));
    assert!(snapshot.is_ready(), "{snapshot:?}");
    assert_eq!(snapshot.progress, 1.0);
    assert!(matches!(snapshot.state, StationState::Ready { .. }));
}

#[test]
fn one_point_four_seconds_does_not_unlock() {
    let mut check = StationCheck::default();
    let pose = synthetic_pose(0.0);
    for timestamp in [0, 200, 700, 1_200, 1_400] {
        let snapshot = check.update(ms(timestamp), Some(&pose));
        assert!(!snapshot.is_ready(), "unlocked at {timestamp} ms");
        assert!(matches!(snapshot.state, StationState::Holding { .. }));
    }
    assert!((check.update(ms(1_400), Some(&pose)).progress - 14.0 / 15.0).abs() < 0.01);
}

#[test]
fn one_missing_frame_resets_the_timer() {
    let mut check = StationCheck::default();
    let pose = synthetic_pose(0.0);
    assert!(!check.update(ms(0), Some(&pose)).is_ready());
    assert!(!check.update(ms(500), Some(&pose)).is_ready());
    assert!(!check.update(ms(600), Some(&pose)).is_ready());

    let dropped = check.update(ms(700), None);
    assert!(!dropped.is_ready());
    assert!(matches!(
        dropped.state,
        StationState::Waiting(StationIssue::NoPerson)
    ));
    assert_eq!(dropped.progress, 0.0);
    assert_eq!(dropped.visible_required, 0);

    // The earlier 0.6 s no longer counts: another 1.4 s is not enough.
    assert!(!check.update(ms(800), Some(&pose)).is_ready());
    assert!(!check.update(ms(2_199), Some(&pose)).is_ready());
    // 1.4 s after the restart (800 + 1500 = 2300 ms) is still locked.
    assert!(!check.update(ms(2_299), Some(&pose)).is_ready());
    assert!(check.update(ms(2_300), Some(&pose)).is_ready());
}

#[test]
fn missing_knee_or_ankle_never_counts() {
    for kind in [KeypointKind::LeftKnee, KeypointKind::RightAnkle] {
        let mut pose = synthetic_pose(0.0);
        pose.set(kind, Keypoint::new(0.5, 0.8, 0.05));
        let mut check = StationCheck::default();
        let snapshot = check.update(ms(0), Some(&pose));
        assert!(!snapshot.is_ready());
        assert_eq!(snapshot.visible_required, 7);
        assert!(matches!(
            snapshot.state,
            StationState::Waiting(StationIssue::MissingKeypoints(ref missing))
                if missing == &vec![kind]
        ));
        // Even a long hold cannot unlock while the keypoint is missing.
        let snapshot = check.update(ms(5_000), Some(&pose));
        assert!(!snapshot.is_ready());
    }
}

#[test]
fn side_on_view_is_rejected_and_front_oblique_is_accepted() {
    let config = StationConfig::default();
    let mut check = StationCheck::new(config);
    let side_on = synthetic_pose(70.0);
    let snapshot = check.update(ms(0), Some(&side_on));
    assert!(matches!(
        snapshot.state,
        StationState::Waiting(StationIssue::SideOn { .. })
    ));

    let mut check = StationCheck::new(config);
    let oblique = synthetic_pose(40.0);
    assert!(!check.update(ms(0), Some(&oblique)).is_ready());
    assert!(check.update(ms(1_500), Some(&oblique)).is_ready());
    assert!(check.is_ready());
}

#[test]
fn frontal_view_reports_near_zero_yaw() {
    let pose = synthetic_pose(0.0);
    let mut check = StationCheck::default();
    let snapshot = check.update(ms(0), Some(&pose));
    assert!(snapshot.yaw_degrees.unwrap_or(90.0) < 1.0);
    assert!(matches!(snapshot.state, StationState::Holding { .. }));
}

#[test]
fn too_far_and_out_of_frame_are_reported_without_unlocking() {
    let mut far = synthetic_pose(0.0);
    for kind in [
        KeypointKind::LeftShoulder,
        KeypointKind::RightShoulder,
        KeypointKind::LeftHip,
        KeypointKind::RightHip,
        KeypointKind::LeftKnee,
        KeypointKind::RightKnee,
        KeypointKind::LeftAnkle,
        KeypointKind::RightAnkle,
    ] {
        let mut keypoint = far.get(kind);
        keypoint.y = 0.40 + (keypoint.y - 0.22) * 0.3;
        far.set(kind, keypoint);
    }
    let mut check = StationCheck::default();
    assert!(matches!(
        check.update(ms(0), Some(&far)).state,
        StationState::Waiting(StationIssue::TooFar)
    ));

    let mut clipped = synthetic_pose(0.0);
    clipped.set(KeypointKind::RightAnkle, Keypoint::new(1.0, 0.92, 0.9));
    let mut check = StationCheck::default();
    assert!(matches!(
        check.update(ms(0), Some(&clipped)).state,
        StationState::Waiting(StationIssue::OutOfFrame)
    ));
}

#[test]
fn ready_state_relocks_when_the_person_leaves() {
    let mut check = StationCheck::default();
    let pose = synthetic_pose(0.0);
    assert!(!check.update(ms(0), Some(&pose)).is_ready());
    assert!(check.update(ms(1_500), Some(&pose)).is_ready());
    let snapshot = check.update(ms(1_600), None);
    assert!(!snapshot.is_ready());
    assert_eq!(snapshot.progress, 0.0);
}

#[test]
fn reset_discards_the_hold_and_requires_the_full_hold_again() {
    let mut check = StationCheck::default();
    let pose = synthetic_pose(0.0);
    assert!(!check.update(ms(0), Some(&pose)).is_ready());
    assert!(check.update(ms(1_500), Some(&pose)).is_ready());

    // Cancelling the countdown calls reset: the body is still in frame, but
    // the stored 1.5 seconds no longer count.
    check.reset();
    assert!(!check.update(ms(2_000), Some(&pose)).is_ready());
    assert!(!check.update(ms(3_499), Some(&pose)).is_ready());
    assert!(check.update(ms(3_500), Some(&pose)).is_ready());
}

#[test]
fn non_monotonic_timestamps_restart_rather_than_reusing_stale_time() {
    let mut check = StationCheck::default();
    let pose = synthetic_pose(0.0);
    assert!(!check.update(ms(1_000), Some(&pose)).is_ready());
    assert!(!check.update(ms(500), Some(&pose)).is_ready());
    assert!(!check.update(ms(1_999), Some(&pose)).is_ready());
    assert!(check.update(ms(2_000), Some(&pose)).is_ready());
}

#[test]
fn default_hold_is_one_and_a_half_seconds() {
    assert_eq!(StationConfig::default().hold, Duration::from_millis(1_500));
}

#[test]
fn a_pose_with_one_missing_arm_still_unlocks_because_arms_are_not_required() {
    let mut pose: Pose = synthetic_pose(0.0);
    pose.set(KeypointKind::LeftWrist, Keypoint::missing());
    let mut check = StationCheck::default();
    assert!(!check.update(ms(0), Some(&pose)).is_ready());
    assert!(check.update(ms(1_500), Some(&pose)).is_ready());
}

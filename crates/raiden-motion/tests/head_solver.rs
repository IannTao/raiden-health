use glam::{Quat, Vec3};
use raiden_avatar::{BoneRole, CORE_BONES};
use raiden_motion::geometry::{
    absolute_rotations, core_index, is_valid_rotation, rotation_angle_between, slerp,
};
use raiden_motion::pose3d::{KEYPOINT_COUNT, Pose3dFrame, coco};
use raiden_motion::solver::{NEUTRAL_ANKLE_TO_TOE_PITCH_RAD, SolverConfig, solve_sequence};

const HIPS_Y: f32 = 0.88;
const SHOULDER_HALF: f32 = 0.18;

/// Neutral head landmark offsets from the head origin (ear midpoint sits above
/// the head origin, eyes above/forward of the ears, nose slightly below and
/// further forward).
fn head_landmarks() -> [Vec3; 5] {
    let ear_mid = Vec3::new(0.0, 0.16, 0.0);
    [
        ear_mid + Vec3::new(0.0, -0.013, 0.119), // nose
        ear_mid + Vec3::new(0.032, 0.030, 0.087),
        ear_mid + Vec3::new(-0.032, 0.030, 0.087),
        ear_mid + Vec3::new(0.075, 0.0, 0.0),
        ear_mid + Vec3::new(-0.075, 0.0, 0.0),
    ]
}

fn standing_frame(timestamp: f64, head_relative: Quat) -> Pose3dFrame {
    let mut positions = [Vec3::ZERO; KEYPOINT_COUNT];
    let hip_center = Vec3::new(0.0, HIPS_Y, 0.0);
    let spine = hip_center + Vec3::new(0.0, 0.12, 0.0);
    let chest = spine + Vec3::new(0.0, 0.16, 0.0);
    let shoulder_center = chest + Vec3::new(0.0, 0.10, 0.0);
    let head_origin = chest + Vec3::new(0.0, 0.22, 0.0);

    let left_shoulder = shoulder_center + Vec3::new(SHOULDER_HALF, 0.0, 0.0);
    let right_shoulder = shoulder_center + Vec3::new(-SHOULDER_HALF, 0.0, 0.0);
    let left_elbow = left_shoulder + Vec3::new(0.0, -0.28, 0.0);
    let right_elbow = right_shoulder + Vec3::new(0.0, -0.28, 0.0);
    let left_wrist = left_elbow + Vec3::new(0.0, -0.25, 0.0);
    let right_wrist = right_elbow + Vec3::new(0.0, -0.25, 0.0);
    let left_hip = hip_center + Vec3::new(0.10, 0.0, 0.0);
    let right_hip = hip_center + Vec3::new(-0.10, 0.0, 0.0);
    let left_knee = left_hip + Vec3::new(0.0, -0.40, 0.0);
    let right_knee = right_hip + Vec3::new(0.0, -0.40, 0.0);
    let left_ankle = left_knee + Vec3::new(0.0, -0.40, 0.0);
    let right_ankle = right_knee + Vec3::new(0.0, -0.40, 0.0);

    positions[coco::LEFT_SHOULDER] = left_shoulder;
    positions[coco::RIGHT_SHOULDER] = right_shoulder;
    positions[coco::LEFT_ELBOW] = left_elbow;
    positions[coco::RIGHT_ELBOW] = right_elbow;
    positions[coco::LEFT_WRIST] = left_wrist;
    positions[coco::RIGHT_WRIST] = right_wrist;
    positions[coco::LEFT_HIP] = left_hip;
    positions[coco::RIGHT_HIP] = right_hip;
    positions[coco::LEFT_KNEE] = left_knee;
    positions[coco::RIGHT_KNEE] = right_knee;
    positions[coco::LEFT_ANKLE] = left_ankle;
    positions[coco::RIGHT_ANKLE] = right_ankle;

    let landmarks = head_landmarks();
    let face_indices = [
        coco::NOSE,
        coco::LEFT_EYE,
        coco::RIGHT_EYE,
        coco::LEFT_EAR,
        coco::RIGHT_EAR,
    ];
    for (slot, local) in face_indices.into_iter().zip(landmarks) {
        positions[slot] = head_origin + head_relative * local;
    }
    let confidences = [1.0_f32; KEYPOINT_COUNT];
    let rest_foot = Vec3::new(
        0.0,
        -NEUTRAL_ANKLE_TO_TOE_PITCH_RAD.sin(),
        NEUTRAL_ANKLE_TO_TOE_PITCH_RAD.cos(),
    ) * 0.14;
    Pose3dFrame::from_coco17(timestamp, positions, confidences)
        .with_toes(left_ankle + rest_foot, right_ankle + rest_foot)
}

fn sequence_of(frames: Vec<Pose3dFrame>) -> raiden_motion::Pose3dSequence {
    raiden_motion::Pose3dSequence::new(30.0, frames).expect("sequence")
}

fn head_pitch_degrees(rotation: Quat) -> f32 {
    let up = rotation * Vec3::Y;
    up.z.atan2(up.y).to_degrees()
}

fn solve_single(frame: Pose3dFrame) -> (raiden_motion::solver::SolvedSequence, f32, f32) {
    let solved = solve_sequence(&[frame], &SolverConfig::default()).expect("solve");
    let absolute = absolute_rotations(&solved.poses[0].rotations);
    let head = head_pitch_degrees(absolute[core_index(BoneRole::Head)]);
    let neck = head_pitch_degrees(absolute[core_index(BoneRole::Neck)]);
    (solved, head, neck)
}

#[test]
fn front_standing_nose_forward_does_not_bow_head() {
    let frame = standing_frame(0.0, Quat::IDENTITY);
    // Sanity check that this fixture reproduces the original failure mode:
    // nose in front of the head origin would have produced a large forward bow.
    let shoulder_center =
        (frame.positions[coco::LEFT_SHOULDER] + frame.positions[coco::RIGHT_SHOULDER]) * 0.5;
    let head_origin = shoulder_center + Vec3::new(0.0, 0.12, 0.0);
    let raw_nose = frame.positions[coco::NOSE] - head_origin;
    let raw_pitch = raw_nose.z.atan2(raw_nose.y).to_degrees();
    assert!(
        raw_pitch > 25.0,
        "fixture nose forward offset should be realistic, raw pitch={raw_pitch:.1}"
    );

    let (solved, head_pitch, neck_pitch) = solve_single(frame);
    assert!(
        head_pitch.abs() < 8.0,
        "front-facing head should stay upright, got {head_pitch:.2} deg"
    );
    assert!(
        neck_pitch.abs() < 8.0,
        "front-facing neck should stay upright, got {neck_pitch:.2} deg"
    );
    assert_eq!(solved.report.clamped_heads, 0);
    assert_eq!(solved.report.head_fallback_frames, 0);
    for role in CORE_BONES {
        let rotation = solved.poses[0].rotations[core_index(role)];
        assert!(is_valid_rotation(rotation), "{role:?} must be finite unit");
    }
}

#[test]
fn overhead_nose_depth_noise_is_safely_limited() {
    let config = SolverConfig::default();
    let max_pitch = config.max_head_pitch_rad.to_degrees();

    // 1) Valid face landmarks (especially ears/eyes) with a corrupted low nose:
    // the eyes disagree with the nose and the solver falls back safely near 0.
    let mut corrupted_nose = standing_frame(0.0, Quat::IDENTITY);
    corrupted_nose.positions[coco::NOSE] = Vec3::new(0.0, 1.10, 0.55);
    corrupted_nose.confidences[coco::NOSE] = 0.05;
    let (_, head_pitch, _) = solve_single(corrupted_nose);
    assert!(
        head_pitch.abs() < 8.0,
        "corrupted low-confidence nose must not bow head, got {head_pitch:.2} deg"
    );

    // 2) Face landmarks occluded/low-confidence: fall back to neutral upright.
    let mut occluded = standing_frame(0.0, Quat::IDENTITY);
    occluded.positions[coco::NOSE] = Vec3::new(0.0, 1.05, 0.55);
    for joint in [
        coco::NOSE,
        coco::LEFT_EYE,
        coco::RIGHT_EYE,
        coco::LEFT_EAR,
        coco::RIGHT_EAR,
    ] {
        occluded.confidences[joint] = 0.05;
    }
    let (solved, head_pitch, _) = solve_single(occluded);
    assert!(
        head_pitch.abs() < 8.0,
        "occluded face should fall back to neutral, got {head_pitch:.2} deg"
    );
    assert_eq!(solved.report.head_fallback_frames, 1);

    // 3) Placeholder/head-only landmarks with a severe downward nose spike:
    // clamped to the anatomical limit instead of burying the face in the chest.
    let mut placeholder = standing_frame(0.0, Quat::IDENTITY);
    let head_origin = Vec3::new(0.0, HIPS_Y + 0.12 + 0.16 + 0.10 + 0.12, 0.0);
    let spike = head_origin + Vec3::new(0.0, 0.12, 0.33);
    for joint in [
        coco::NOSE,
        coco::LEFT_EYE,
        coco::RIGHT_EYE,
        coco::LEFT_EAR,
        coco::RIGHT_EAR,
    ] {
        placeholder.positions[joint] = spike;
        placeholder.confidences[joint] = 1.0;
    }
    let (solved, head_pitch, neck_pitch) = solve_single(placeholder);
    assert!(
        head_pitch <= max_pitch + 0.1 && head_pitch < 45.0,
        "head pitch must be clamped, got {head_pitch:.2} deg (limit {max_pitch:.2})"
    );
    assert!(
        neck_pitch.abs() <= max_pitch * config.neck_rotation_share + 0.1,
        "neck receives only its share of the clamped rotation, got {neck_pitch:.2}"
    );
    assert_eq!(solved.report.clamped_heads, 1);
}

#[test]
fn explicit_head_turn_and_tilt_are_recovered_and_limited() {
    let config = SolverConfig::default();
    let share = config.neck_rotation_share;
    let head_relative = Quat::from_rotation_y(15.0_f32.to_radians())
        * Quat::from_rotation_z(-10.0_f32.to_radians());
    let frames = (0..2)
        .map(|index| standing_frame(index as f64 / 30.0, head_relative))
        .collect();
    let sequence = sequence_of(frames);
    let solved = solve_sequence(&sequence.frames, &config).expect("solve turn/tilt");
    assert_eq!(solved.report.clamped_heads, 0);
    assert_eq!(solved.report.head_fallback_frames, 0);
    for pose in &solved.poses {
        let absolute = absolute_rotations(&pose.rotations);
        let expected_neck = slerp(Quat::IDENTITY, head_relative, share);
        let expected_head_local = expected_neck.conjugate() * head_relative;
        assert!(
            rotation_angle_between(absolute[core_index(BoneRole::Head)], head_relative)
                .to_degrees()
                < 0.5
        );
        assert!(
            rotation_angle_between(absolute[core_index(BoneRole::Neck)], expected_neck)
                .to_degrees()
                < 0.5
        );
        assert!(
            rotation_angle_between(
                pose.rotations[core_index(BoneRole::Head)],
                expected_head_local
            )
            .to_degrees()
                < 0.5
        );
    }

    // A large yaw is anatomically clamped while remaining finite/unit.
    let extreme_yaw = Quat::from_rotation_y(80.0_f32.to_radians());
    let (solved, _, _) = solve_single(standing_frame(0.0, extreme_yaw));
    assert_eq!(solved.report.clamped_heads, 1);
    let absolute = absolute_rotations(&solved.poses[0].rotations);
    let chest_inv = absolute[core_index(BoneRole::Chest)].conjugate();
    let relative = chest_inv * absolute[core_index(BoneRole::Head)];
    let (_, yaw, _) = {
        let x_axis = relative * Vec3::X;
        let y_axis = relative * Vec3::Y;
        let z_axis = relative * Vec3::Z;
        (
            (-z_axis.y).clamp(-1.0, 1.0).asin(),
            z_axis.x.atan2(z_axis.z),
            x_axis.y.atan2(y_axis.y),
        )
    };
    assert!(
        yaw.abs().to_degrees() <= config.max_head_yaw_rad.to_degrees() + 0.1,
        "yaw should be clamped to the anatomical limit, got {} deg",
        yaw.to_degrees()
    );
    for rotation in solved.poses[0].rotations {
        assert!(is_valid_rotation(rotation));
    }
}

#[test]
fn explicit_head_flexion_is_split_between_neck_and_head() {
    let config = SolverConfig::default();
    let share = config.neck_rotation_share;
    for angle_deg in [20.0_f32, -20.0_f32] {
        let angle = angle_deg.to_radians();
        let head_relative = Quat::from_rotation_x(angle);
        let frames = (0..3)
            .map(|index| standing_frame(index as f64 / 30.0, head_relative))
            .collect();
        let sequence = sequence_of(frames);
        let solved = solve_sequence(&sequence.frames, &config).expect("solve");
        assert_eq!(solved.report.clamped_heads, 0);
        assert_eq!(solved.report.head_fallback_frames, 0);
        for pose in &solved.poses {
            let local_neck = pose.rotations[core_index(BoneRole::Neck)];
            let local_head = pose.rotations[core_index(BoneRole::Head)];
            for role in CORE_BONES {
                assert!(is_valid_rotation(pose.rotations[core_index(role)]));
            }
            let expected_neck = Quat::from_rotation_x(angle * share);
            let expected_head = Quat::from_rotation_x(angle * (1.0 - share));
            assert!(
                rotation_angle_between(local_neck, expected_neck).to_degrees() < 0.5,
                "neck should carry {:.0}% of the rotation",
                share * 100.0
            );
            assert!(
                rotation_angle_between(local_head, expected_head).to_degrees() < 0.5,
                "head local should carry the remaining {:.0}%",
                (1.0 - share) * 100.0
            );
            let absolute = absolute_rotations(&pose.rotations);
            let head_abs_pitch = head_pitch_degrees(absolute[core_index(BoneRole::Head)]);
            let neck_abs_pitch = head_pitch_degrees(absolute[core_index(BoneRole::Neck)]);
            assert!(
                (head_abs_pitch - angle_deg).abs() < 0.5,
                "head absolute pitch {head_abs_pitch:.2} should match {angle_deg:.2}"
            );
            assert!(
                (neck_abs_pitch - angle_deg * share).abs() < 0.5,
                "neck absolute pitch {neck_abs_pitch:.2} should share the same sign"
            );
            assert!(
                head_abs_pitch.signum() == neck_abs_pitch.signum()
                    && local_head.to_scaled_axis().x.signum()
                        == local_neck.to_scaled_axis().x.signum(),
                "neck and head must rotate in the same direction for flexion/extension"
            );
        }
    }
}

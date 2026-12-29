use glam::{Quat, Vec3};
use raiden_avatar::{BoneRole, CORE_BONES};
use raiden_motion::geometry::{absolute_rotations, core_index, rotation_angle_between};
use raiden_motion::pose3d::{KEYPOINT_COUNT, Pose3dFrame, coco};
use raiden_motion::solver::{NEUTRAL_ANKLE_TO_TOE_PITCH_RAD, SolverConfig, solve_sequence};

const HIPS_Y: f32 = 0.88;
const SHOULDER_HALF: f32 = 0.18;
const LEFT_ANKLE: Vec3 = Vec3::new(0.10, 0.08, 0.0);
const RIGHT_ANKLE: Vec3 = Vec3::new(-0.10, 0.08, 0.0);

fn standing_frame_with_toes(timestamp: f64, left_toe: Vec3, right_toe: Vec3) -> Pose3dFrame {
    let mut positions = [Vec3::ZERO; KEYPOINT_COUNT];
    let hip_center = Vec3::new(0.0, HIPS_Y, 0.0);
    let spine = hip_center + Vec3::new(0.0, 0.12, 0.0);
    let chest = spine + Vec3::new(0.0, 0.16, 0.0);
    let shoulder_center = chest + Vec3::new(0.0, 0.10, 0.0);
    let head_center = chest + Vec3::new(0.0, 0.22, 0.0);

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

    positions[coco::NOSE] = head_center + Vec3::new(0.0, 0.0, 0.02);
    positions[coco::LEFT_EYE] = head_center + Vec3::new(0.03, 0.03, 0.09);
    positions[coco::RIGHT_EYE] = head_center + Vec3::new(-0.03, 0.03, 0.09);
    positions[coco::LEFT_EAR] = head_center + Vec3::new(0.07, 0.0, 0.0);
    positions[coco::RIGHT_EAR] = head_center + Vec3::new(-0.07, 0.0, 0.0);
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
    positions[coco::LEFT_ANKLE] = LEFT_ANKLE;
    positions[coco::RIGHT_ANKLE] = RIGHT_ANKLE;
    Pose3dFrame::from_coco17(timestamp, positions, [1.0; KEYPOINT_COUNT])
        .with_toes(left_toe, right_toe)
}

fn natural_toe(ankle: Vec3) -> Vec3 {
    ankle
        + Vec3::new(
            0.0,
            -NEUTRAL_ANKLE_TO_TOE_PITCH_RAD.sin(),
            NEUTRAL_ANKLE_TO_TOE_PITCH_RAD.cos(),
        ) * 0.14
}

fn foot_pitch_degrees(rotation: Quat) -> f32 {
    let direction = rotation * Vec3::Z;
    (-direction.y).atan2(direction.z).to_degrees()
}

#[test]
fn natural_standing_foot_pitch_is_removed_from_ankle_rotation() {
    let frame = standing_frame_with_toes(0.0, natural_toe(LEFT_ANKLE), natural_toe(RIGHT_ANKLE));
    let solved = solve_sequence(&[frame], &SolverConfig::default()).expect("solve standing");
    assert_eq!(solved.report.frames_without_toes, 0);
    assert_eq!(solved.report.clamped_ankles, 0);
    let absolute = absolute_rotations(&solved.poses[0].rotations);
    for role in [BoneRole::LeftFoot, BoneRole::RightFoot] {
        let rotation = absolute[core_index(role)];
        let error = rotation_angle_between(rotation, Quat::IDENTITY).to_degrees();
        assert!(
            error < 1.0,
            "{role:?} standing rest foot should be neutral, got {error:.2}°"
        );
        assert!(foot_pitch_degrees(rotation).abs() < 1.0);
    }
}

#[test]
fn horizontal_toe_vector_reads_as_dorsiflexion_not_plantarflexion() {
    let left_toe = LEFT_ANKLE + Vec3::new(0.0, 0.0, 0.14);
    let right_toe = RIGHT_ANKLE + Vec3::new(0.0, 0.0, 0.14);
    let frame = standing_frame_with_toes(0.0, left_toe, right_toe);
    let solved = solve_sequence(&[frame], &SolverConfig::default()).expect("solve");
    assert_eq!(solved.report.clamped_ankles, 0);
    let absolute = absolute_rotations(&solved.poses[0].rotations);
    for role in [BoneRole::LeftFoot, BoneRole::RightFoot] {
        let pitch = foot_pitch_degrees(absolute[core_index(role)]);
        let expected = -NEUTRAL_ANKLE_TO_TOE_PITCH_RAD.to_degrees();
        assert!(
            (pitch - expected).abs() < 1.0,
            "{role:?} flat toe should read {expected:.1}° dorsiflexion, got {pitch:.1}°"
        );
    }
}

#[test]
fn extreme_toe_depth_noise_is_clamped_to_anatomical_ankle_limits() {
    let config = SolverConfig::default();
    let max_plantar = config.max_ankle_plantarflexion_rad.to_degrees();
    let max_dorsi = config.max_ankle_dorsiflexion_rad.to_degrees();

    // Toe straight down (pointe-like depth spike) clamps to plantarflexion limit.
    let downward = LEFT_ANKLE + Vec3::new(0.0, -0.14, 0.0);
    let frame = standing_frame_with_toes(0.0, downward, downward + Vec3::new(0.2, 0.0, 0.0));
    let solved = solve_sequence(&[frame], &config).expect("solve downward");
    assert_eq!(solved.report.clamped_ankles, 1);
    let absolute = absolute_rotations(&solved.poses[0].rotations);
    let pitch = foot_pitch_degrees(absolute[core_index(BoneRole::LeftFoot)]);
    assert!(
        pitch <= max_plantar + 1.0 && pitch > max_plantar - 5.0,
        "plantarflexion should clamp near {max_plantar:.1}°, got {pitch:.1}°"
    );

    // Toe straight up clamps to dorsiflexion limit instead of flipping backward.
    let upward = LEFT_ANKLE + Vec3::new(0.0, 0.14, 0.0);
    let frame = standing_frame_with_toes(0.0, upward, upward + Vec3::new(0.2, 0.0, 0.0));
    let solved = solve_sequence(&[frame], &config).expect("solve upward");
    assert_eq!(solved.report.clamped_ankles, 1);
    let absolute = absolute_rotations(&solved.poses[0].rotations);
    let pitch = foot_pitch_degrees(absolute[core_index(BoneRole::LeftFoot)]);
    assert!(
        pitch >= -max_dorsi - 1.0 && pitch < -max_dorsi + 5.0,
        "dorsiflexion should clamp near -{max_dorsi:.1}°, got {pitch:.1}°"
    );
    for role in CORE_BONES {
        assert!(
            solved.poses[0].rotations[core_index(role)].is_finite(),
            "{role:?} stays finite"
        );
    }
}

#[test]
fn implausible_toe_distance_falls_back_to_grounded_identity_foot() {
    let far_toe = LEFT_ANKLE + Vec3::new(0.0, -0.05, 1.5);
    let frame = standing_frame_with_toes(0.0, far_toe, natural_toe(RIGHT_ANKLE));
    let solved = solve_sequence(&[frame], &SolverConfig::default()).expect("solve fallback");
    assert_eq!(solved.report.frames_without_toes, 1);
    let absolute = absolute_rotations(&solved.poses[0].rotations);
    assert!(foot_pitch_degrees(absolute[core_index(BoneRole::LeftFoot)]).abs() < 0.5);
}

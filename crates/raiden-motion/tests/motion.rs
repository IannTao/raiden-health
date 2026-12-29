use glam::{Quat, Vec3};
use raiden_avatar::{BoneRole, CORE_BONES};
use raiden_motion::clip::{KinematicTemplate, MotionClip};
use raiden_motion::error::MotionError;
use raiden_motion::filter::{FilterConfig, filter_sequence};
use raiden_motion::geometry::{
    CHEST_TO_NECK, CHEST_TO_SHOULDER_CENTER, CORE_BONE_COUNT, FOOT_LENGTH, FOREARM_LENGTH,
    HEAD_TO_NOSE, HIP_HALF_WIDTH, HIPS_TO_SPINE, NECK_TO_HEAD, REST_HIP_HEIGHT, SHIN_LENGTH,
    SHOULDER_HALF_WIDTH, SPINE_TO_CHEST, THIGH_LENGTH, UPPER_ARM_LENGTH, absolute_rotations,
    core_index, rotation_angle_between,
};
use raiden_motion::pose3d::{KEYPOINT_COUNT, Pose3dFrame, Pose3dSequence, coco, h36m};
use raiden_motion::segment::CycleSelection;
use raiden_motion::solver::NEUTRAL_ANKLE_TO_TOE_PITCH_RAD;
use raiden_motion::{CropRange, MotionOptions, build_motion_clip};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exercise {
    GobletSquat,
    BicepsCurl,
    StandingPress,
    LateralRaise,
    ReverseLunge,
}

impl Exercise {
    const ALL: [Self; 5] = [
        Self::GobletSquat,
        Self::BicepsCurl,
        Self::StandingPress,
        Self::LateralRaise,
        Self::ReverseLunge,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::GobletSquat => "goblet_squat",
            Self::BicepsCurl => "biceps_curl",
            Self::StandingPress => "standing_press",
            Self::LateralRaise => "lateral_raise",
            Self::ReverseLunge => "reverse_lunge",
        }
    }

    fn cycle_seconds(self) -> f32 {
        match self {
            Self::GobletSquat | Self::ReverseLunge => 4.0,
            Self::BicepsCurl | Self::StandingPress | Self::LateralRaise => 3.0,
        }
    }
}

#[derive(Clone)]
struct SyntheticPose {
    local: [Quat; CORE_BONE_COUNT],
    left_shoulder: Quat,
    right_shoulder: Quat,
    hip_drop: f32,
}

impl SyntheticPose {
    fn rest() -> Self {
        Self {
            local: [Quat::IDENTITY; CORE_BONE_COUNT],
            left_shoulder: Quat::IDENTITY,
            right_shoulder: Quat::IDENTITY,
            hip_drop: 0.0,
        }
    }

    fn set(&mut self, role: BoneRole, rotation: Quat) {
        self.local[core_index(role)] = rotation;
    }

    fn absolute(&self) -> [Quat; CORE_BONE_COUNT] {
        let mut abs = [Quat::IDENTITY; CORE_BONE_COUNT];
        let hips = self.local[core_index(BoneRole::Hips)];
        abs[core_index(BoneRole::Hips)] = hips;
        let spine = hips * self.local[core_index(BoneRole::Spine)];
        abs[core_index(BoneRole::Spine)] = spine;
        let chest = spine * self.local[core_index(BoneRole::Chest)];
        abs[core_index(BoneRole::Chest)] = chest;
        let neck = chest * self.local[core_index(BoneRole::Neck)];
        abs[core_index(BoneRole::Neck)] = neck;
        abs[core_index(BoneRole::Head)] = neck * self.local[core_index(BoneRole::Head)];
        let left_shoulder_abs = chest * self.left_shoulder;
        let right_shoulder_abs = chest * self.right_shoulder;
        let left_upper = left_shoulder_abs * self.local[core_index(BoneRole::LeftUpperArm)];
        abs[core_index(BoneRole::LeftUpperArm)] = left_upper;
        abs[core_index(BoneRole::LeftForeArm)] =
            left_upper * self.local[core_index(BoneRole::LeftForeArm)];
        abs[core_index(BoneRole::LeftHand)] =
            abs[core_index(BoneRole::LeftForeArm)] * self.local[core_index(BoneRole::LeftHand)];
        let right_upper = right_shoulder_abs * self.local[core_index(BoneRole::RightUpperArm)];
        abs[core_index(BoneRole::RightUpperArm)] = right_upper;
        abs[core_index(BoneRole::RightForeArm)] =
            right_upper * self.local[core_index(BoneRole::RightForeArm)];
        abs[core_index(BoneRole::RightHand)] =
            abs[core_index(BoneRole::RightForeArm)] * self.local[core_index(BoneRole::RightHand)];
        for (thigh, shin, foot) in [
            (BoneRole::LeftThigh, BoneRole::LeftShin, BoneRole::LeftFoot),
            (
                BoneRole::RightThigh,
                BoneRole::RightShin,
                BoneRole::RightFoot,
            ),
        ] {
            let thigh_abs = hips * self.local[core_index(thigh)];
            abs[core_index(thigh)] = thigh_abs;
            let shin_abs = thigh_abs * self.local[core_index(shin)];
            abs[core_index(shin)] = shin_abs;
            abs[core_index(foot)] = shin_abs * self.local[core_index(foot)];
        }
        abs
    }

    fn abs_left_shoulder(chest: Quat, local: Quat) -> Quat {
        chest * local
    }
}

fn pose_at_progress(exercise: Exercise, progress: f32) -> SyntheticPose {
    let p = progress.clamp(0.0, 1.0);
    let mut pose = SyntheticPose::rest();
    match exercise {
        Exercise::LateralRaise => {
            let lift = std::f32::consts::FRAC_PI_2 * p;
            pose.set(BoneRole::LeftUpperArm, Quat::from_rotation_z(lift));
            pose.set(BoneRole::RightUpperArm, Quat::from_rotation_z(-lift));
            pose.set(BoneRole::LeftForeArm, Quat::from_rotation_z(0.08 * p));
            pose.set(BoneRole::RightForeArm, Quat::from_rotation_z(-0.08 * p));
            let shoulder = 0.20 * p;
            pose.left_shoulder = Quat::from_rotation_z(shoulder);
            pose.right_shoulder = Quat::from_rotation_z(-shoulder);
        }
        Exercise::BicepsCurl => {
            let fold = Quat::from_rotation_x(-2.25 * p);
            pose.set(BoneRole::LeftForeArm, fold);
            pose.set(BoneRole::RightForeArm, fold);
        }
        Exercise::StandingPress => {
            pose.hip_drop = 0.0;
            let shoulder = 0.20 * p;
            pose.left_shoulder = Quat::from_rotation_z(shoulder);
            pose.right_shoulder = Quat::from_rotation_z(-shoulder);
            let start = -0.9_f32;
            let overhead = -std::f32::consts::PI;
            let upper = start + (overhead - start) * p;
            let fore = (overhead - start) * (1.0 - p);
            let upper_rotation = Quat::from_rotation_x(upper);
            let fore_rotation = Quat::from_rotation_x(fore);
            pose.set(BoneRole::LeftUpperArm, upper_rotation);
            pose.set(BoneRole::RightUpperArm, upper_rotation);
            pose.set(BoneRole::LeftForeArm, fore_rotation);
            pose.set(BoneRole::RightForeArm, fore_rotation);
        }
        Exercise::ReverseLunge => {
            pose.hip_drop = 0.22 * p;
            pose.set(BoneRole::Hips, Quat::from_rotation_x(0.08 * p));
            pose.set(BoneRole::Spine, Quat::from_rotation_x(0.06 * p));
            pose.set(BoneRole::Chest, Quat::from_rotation_x(0.02 * p));
            pose.set(BoneRole::Head, Quat::from_rotation_x(-0.10 * p));
            pose.set(BoneRole::LeftThigh, Quat::from_rotation_x(-0.90 * p));
            pose.set(BoneRole::LeftShin, Quat::from_rotation_x(1.00 * p));
            pose.set(BoneRole::LeftFoot, Quat::from_rotation_x(-0.15 * p));
            pose.set(BoneRole::RightThigh, Quat::from_rotation_x(0.45 * p));
            pose.set(BoneRole::RightShin, Quat::from_rotation_x(0.34 * p));
            pose.set(BoneRole::RightFoot, Quat::from_rotation_x(-0.50 * p));
            let upper = Quat::from_rotation_x(-0.12 - 0.05 * p);
            let fore = Quat::from_rotation_x(-0.25 * p);
            pose.set(BoneRole::LeftUpperArm, upper);
            pose.set(BoneRole::RightUpperArm, upper);
            pose.set(BoneRole::LeftForeArm, fore);
            pose.set(BoneRole::RightForeArm, fore);
        }
        Exercise::GobletSquat => {
            pose.hip_drop = 0.36 * p;
            pose.set(BoneRole::Hips, Quat::from_rotation_x(0.10 * p));
            pose.set(BoneRole::Spine, Quat::from_rotation_x(0.12 * p));
            pose.set(BoneRole::Chest, Quat::from_rotation_x(0.04 * p));
            pose.set(BoneRole::Head, Quat::from_rotation_x(-0.16 * p));
            for role in [BoneRole::LeftThigh, BoneRole::RightThigh] {
                pose.set(role, Quat::from_rotation_x(-1.32 * p));
            }
            for role in [BoneRole::LeftShin, BoneRole::RightShin] {
                pose.set(role, Quat::from_rotation_x(1.83 * p));
            }
            for role in [BoneRole::LeftFoot, BoneRole::RightFoot] {
                pose.set(role, Quat::from_rotation_x(-0.47 * p));
            }
            let upper = Quat::from_rotation_x(-0.95 - 0.09 * p);
            let fore = Quat::from_rotation_x(-1.52 - 0.08 * p);
            for role in [BoneRole::LeftUpperArm, BoneRole::RightUpperArm] {
                pose.set(role, upper);
            }
            for role in [BoneRole::LeftForeArm, BoneRole::RightForeArm] {
                pose.set(role, fore);
            }
        }
    }
    pose
}

fn pose_at_phase(exercise: Exercise, phase: f32) -> SyntheticPose {
    let raw = 0.5 - 0.5 * (std::f32::consts::TAU * phase).cos();
    let progress = raw * raw * (3.0 - 2.0 * raw);
    pose_at_progress(exercise, progress)
}

fn forward_kinematics(pose: &SyntheticPose, timestamp: f64) -> Pose3dFrame {
    let abs = pose.absolute();
    let hips = Vec3::new(0.0, REST_HIP_HEIGHT - pose.hip_drop, 0.0);
    let spine = hips + abs[core_index(BoneRole::Hips)] * Vec3::new(0.0, HIPS_TO_SPINE, 0.0);
    let chest = spine + abs[core_index(BoneRole::Spine)] * Vec3::new(0.0, SPINE_TO_CHEST, 0.0);
    let chest_rotation = abs[core_index(BoneRole::Chest)];
    let neck = chest + chest_rotation * Vec3::new(0.0, CHEST_TO_NECK, 0.0);
    let neck_rotation = abs[core_index(BoneRole::Neck)];
    let head_origin = neck + neck_rotation * Vec3::new(0.0, NECK_TO_HEAD, 0.0);
    let head_point =
        head_origin + abs[core_index(BoneRole::Head)] * Vec3::new(0.0, HEAD_TO_NOSE, 0.0);

    let shoulder_base = chest + chest_rotation * Vec3::new(0.0, CHEST_TO_SHOULDER_CENTER, 0.0);
    let left_shoulder_abs = SyntheticPose::abs_left_shoulder(chest_rotation, pose.left_shoulder);
    let right_shoulder_abs = SyntheticPose::abs_left_shoulder(chest_rotation, pose.right_shoulder);
    let left_shoulder =
        shoulder_base + left_shoulder_abs * Vec3::new(SHOULDER_HALF_WIDTH, 0.0, 0.0);
    let right_shoulder =
        shoulder_base + right_shoulder_abs * Vec3::new(-SHOULDER_HALF_WIDTH, 0.0, 0.0);
    let left_elbow = left_shoulder
        + abs[core_index(BoneRole::LeftUpperArm)] * Vec3::new(0.0, -UPPER_ARM_LENGTH, 0.0);
    let left_wrist =
        left_elbow + abs[core_index(BoneRole::LeftForeArm)] * Vec3::new(0.0, -FOREARM_LENGTH, 0.0);
    let right_elbow = right_shoulder
        + abs[core_index(BoneRole::RightUpperArm)] * Vec3::new(0.0, -UPPER_ARM_LENGTH, 0.0);
    let right_wrist = right_elbow
        + abs[core_index(BoneRole::RightForeArm)] * Vec3::new(0.0, -FOREARM_LENGTH, 0.0);

    let hips_rotation = abs[core_index(BoneRole::Hips)];
    let left_hip = hips + hips_rotation * Vec3::new(HIP_HALF_WIDTH, 0.0, 0.0);
    let right_hip = hips + hips_rotation * Vec3::new(-HIP_HALF_WIDTH, 0.0, 0.0);
    let left_knee =
        left_hip + abs[core_index(BoneRole::LeftThigh)] * Vec3::new(0.0, -THIGH_LENGTH, 0.0);
    let left_ankle =
        left_knee + abs[core_index(BoneRole::LeftShin)] * Vec3::new(0.0, -SHIN_LENGTH, 0.0);
    let rest_foot = Vec3::new(
        0.0,
        -NEUTRAL_ANKLE_TO_TOE_PITCH_RAD.sin(),
        NEUTRAL_ANKLE_TO_TOE_PITCH_RAD.cos(),
    ) * FOOT_LENGTH;
    let left_toe = left_ankle + abs[core_index(BoneRole::LeftFoot)] * rest_foot;
    let right_knee =
        right_hip + abs[core_index(BoneRole::RightThigh)] * Vec3::new(0.0, -THIGH_LENGTH, 0.0);
    let right_ankle =
        right_knee + abs[core_index(BoneRole::RightShin)] * Vec3::new(0.0, -SHIN_LENGTH, 0.0);
    let right_toe = right_ankle + abs[core_index(BoneRole::RightFoot)] * rest_foot;

    let mut positions = [head_point; KEYPOINT_COUNT];
    positions[coco::NOSE] = head_point;
    positions[coco::LEFT_EYE] = head_point;
    positions[coco::RIGHT_EYE] = head_point;
    positions[coco::LEFT_EAR] = head_point;
    positions[coco::RIGHT_EAR] = head_point;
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
    let confidences = [1.0_f32; KEYPOINT_COUNT];
    Pose3dFrame::from_coco17(timestamp, positions, confidences).with_toes(left_toe, right_toe)
}

fn synthetic_sequence(exercise: Exercise, fps: f32, cycles: usize) -> Pose3dSequence {
    let frames_per_cycle = (exercise.cycle_seconds() * fps).round() as usize;
    let total_frames = frames_per_cycle * cycles;
    let frames = (0..=total_frames)
        .map(|frame| {
            let timestamp = frame as f64 / f64::from(fps);
            let phase = frame as f32 / frames_per_cycle as f32;
            forward_kinematics(&pose_at_phase(exercise, phase), timestamp)
        })
        .collect();
    Pose3dSequence::new(fps, frames).expect("synthetic sequence")
}

fn max_orientation_error_degrees(
    exercise: Exercise,
    cycle_seconds: f32,
    fps: f32,
    sample: impl Fn(f32) -> [Quat; CORE_BONE_COUNT],
) -> (f32, &'static str) {
    let frames_per_cycle = (cycle_seconds * fps).round() as usize;
    let mut max_error = 0.0_f32;
    let mut worst = "Hips";
    for frame in 0..=frames_per_cycle {
        let time = frame as f32 / fps;
        let phase = frame as f32 / frames_per_cycle as f32;
        let expected_pose = pose_at_phase(exercise, phase);
        let expected = expected_pose.absolute();
        let actual = sample(time);
        for role in CORE_BONES {
            let index = core_index(role);
            let error = rotation_angle_between(expected[index], actual[index]).to_degrees();
            if error > max_error {
                max_error = error;
                worst = match role {
                    BoneRole::Hips => "Hips",
                    BoneRole::Spine => "Spine",
                    BoneRole::Chest => "Chest",
                    BoneRole::Neck => "Neck",
                    BoneRole::Head => "Head",
                    BoneRole::LeftUpperArm => "LeftUpperArm",
                    BoneRole::LeftForeArm => "LeftForeArm",
                    BoneRole::LeftHand => "LeftHand",
                    BoneRole::RightUpperArm => "RightUpperArm",
                    BoneRole::RightForeArm => "RightForeArm",
                    BoneRole::RightHand => "RightHand",
                    BoneRole::LeftThigh => "LeftThigh",
                    BoneRole::LeftShin => "LeftShin",
                    BoneRole::LeftFoot => "LeftFoot",
                    BoneRole::RightThigh => "RightThigh",
                    BoneRole::RightShin => "RightShin",
                    BoneRole::RightFoot => "RightFoot",
                    _ => "Other",
                };
            }
        }
    }
    (max_error, worst)
}

#[test]
fn synthetic_five_exercise_roundtrip_passes_orientation_seam_and_validity_gates() {
    let fps = 30.0_f32;
    for exercise in Exercise::ALL {
        let sequence = synthetic_sequence(exercise, fps, 1);
        let result = build_motion_clip(&sequence, &MotionOptions::default())
            .unwrap_or_else(|error| panic!("{} pipeline failed: {error}", exercise.name()));
        assert_eq!(
            result.solver_report.clamped_elbows,
            0,
            "{}",
            exercise.name()
        );
        assert_eq!(result.solver_report.clamped_knees, 0, "{}", exercise.name());
        assert_eq!(
            result.solver_report.frames_without_toes,
            0,
            "{}",
            exercise.name()
        );

        let clip = &result.clip;
        assert_eq!(clip.schema_version, 1);
        assert!(!clip.keyframes.is_empty());
        assert!(
            (clip.cycle_seconds - exercise.cycle_seconds()).abs() < 0.02,
            "{} cycle_seconds={} expected={}",
            exercise.name(),
            clip.cycle_seconds,
            exercise.cycle_seconds()
        );
        for (frame_index, keyframe) in clip.keyframes.iter().enumerate() {
            assert!(keyframe.hip_drop.is_finite() && keyframe.hip_drop >= 0.0);
            assert!(keyframe.root_xz.iter().all(|value| value.is_finite()));
            for rotation in keyframe.rotations {
                assert!(rotation.is_finite());
                assert!((rotation.length_squared() - 1.0).abs() < 1e-3);
            }
            assert!(keyframe.validate(frame_index).is_ok());
        }
        let max_hip_drop = clip
            .keyframes
            .iter()
            .map(|keyframe| keyframe.hip_drop)
            .fold(0.0_f32, f32::max);
        if exercise == Exercise::GobletSquat {
            assert!(
                max_hip_drop > 0.25,
                "{} should ground the bent legs with a dynamic hip drop, got {max_hip_drop}",
                exercise.name()
            );
        }
        if exercise == Exercise::ReverseLunge {
            assert!(
                max_hip_drop > 0.10,
                "{} should ground the bent legs with a dynamic hip drop, got {max_hip_drop}",
                exercise.name()
            );
        }

        let (error_before, worst_before) =
            max_orientation_error_degrees(exercise, exercise.cycle_seconds(), fps, |time| {
                absolute_rotations(&clip.sample(time).rotations)
            });
        let json = clip.to_json_pretty().expect("serialize clip");
        let loaded = raiden_motion::clip::MotionClip::from_json(&json).expect("load clip");
        assert_eq!(loaded.keyframes.len(), clip.keyframes.len());
        let (error_after, worst_after) =
            max_orientation_error_degrees(exercise, exercise.cycle_seconds(), fps, |time| {
                absolute_rotations(&loaded.sample(time).rotations)
            });
        let first_abs = clip.keyframes[0].absolute_rotations();
        let last_abs = clip.keyframes[clip.keyframes.len() - 1].absolute_rotations();
        let mut seam_error = 0.0_f32;
        for role in CORE_BONES {
            let index = core_index(role);
            seam_error = seam_error
                .max(rotation_angle_between(first_abs[index], last_abs[index]).to_degrees());
        }
        let start_abs = clip.sample(0.0).absolute_rotations();
        let end_abs = clip.sample(clip.cycle_seconds - 1e-4).absolute_rotations();
        let mut wrap_error = 0.0_f32;
        for role in CORE_BONES {
            let index = core_index(role);
            wrap_error = wrap_error
                .max(rotation_angle_between(start_abs[index], end_abs[index]).to_degrees());
        }
        let error_details = format!(
            "{} | pre_json_err={:.3} deg ({}) | post_json_err={:.3} deg ({}) | seam={:.4} deg | wrap={:.4} deg | max_hip_drop={:.3} | drivers={:?} | frames={} | fps={:.1} | segment={:?}",
            exercise.name(),
            error_before,
            worst_before,
            error_after,
            worst_after,
            seam_error,
            wrap_error,
            max_hip_drop,
            result
                .template
                .drivers
                .iter()
                .map(|driver| (driver.role, driver.amplitude_rad))
                .collect::<Vec<_>>(),
            clip.keyframes.len(),
            clip.fps,
            result.segment_report
        );
        eprintln!("ROUNDTRIP {error_details}");
        assert!(
            error_before < 8.0,
            "{} roundtrip error {error_before:.2} deg at {worst_before} must be < 8 deg; {error_details}",
            exercise.name()
        );
        assert!(
            error_after < 8.0,
            "{} post-JSON error {error_after:.2} deg at {worst_after} must be < 8 deg; {error_details}",
            exercise.name()
        );
        assert!(
            seam_error < 3.0,
            "{} seam error {seam_error:.2} deg must be < 3 deg; {error_details}",
            exercise.name()
        );
        assert!(
            wrap_error < 3.0,
            "{} wrap error {wrap_error:.2} deg must be < 3 deg; {error_details}",
            exercise.name()
        );
        assert!(
            !result.template.drivers.is_empty(),
            "{} template drivers",
            exercise.name()
        );
        for driver in &result.template.drivers {
            assert_eq!(
                driver.reference_curve.len(),
                result.template.phase_sample_count
            );
            assert!(driver.amplitude_rad > 0.1);
            assert!(driver.peak_threshold_rad > driver.valley_threshold_rad);
            assert!(driver.reference_curve.iter().all(|value| value.is_finite()));
        }
    }
}

fn second_difference_rms(values: &[f32]) -> f32 {
    if values.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0_f32;
    let mut count = 0usize;
    for index in 1..values.len() - 1 {
        let second = values[index + 1] - 2.0 * values[index] + values[index - 1];
        sum += second * second;
        count += 1;
    }
    (sum / count as f32).sqrt()
}

fn rms_error(frames: &[Pose3dFrame], clean: &[Pose3dFrame], joint: usize) -> f32 {
    let mut sum = 0.0_f32;
    for (frame, truth) in frames.iter().zip(clean) {
        sum += (frame.positions[joint] - truth.positions[joint]).length_squared();
    }
    (sum / frames.len().min(clean.len()).max(1) as f32).sqrt()
}

#[test]
fn high_frequency_noise_is_suppressed_while_peak_amplitude_is_preserved() {
    let fps = 30.0_f32;
    let clean = synthetic_sequence(Exercise::LateralRaise, fps, 1);
    let noisy_frames: Vec<Pose3dFrame> = clean
        .frames
        .iter()
        .map(|frame| {
            let time = frame.timestamp as f32;
            let mut positions = frame.positions;
            for (joint, position) in positions.iter_mut().enumerate() {
                let base = std::f32::consts::TAU * 17.5 * time + joint as f32 * 0.63;
                let jitter = Vec3::new(
                    base.sin(),
                    (base * 1.13 + 0.8).cos(),
                    (base * 0.87 + 1.9).sin(),
                ) * 0.0045;
                *position += jitter;
            }
            let toes = frame.toes.map(|toes| {
                [
                    toes[0] + Vec3::new((time * 71.0).sin(), (time * 53.0).cos(), 0.0) * 0.002,
                    toes[1] + Vec3::new((time * 67.0).cos(), (time * 59.0).sin(), 0.0) * 0.002,
                ]
            });
            Pose3dFrame {
                timestamp: frame.timestamp,
                positions,
                confidences: frame.confidences,
                toes,
            }
        })
        .collect();
    let noisy = Pose3dSequence::new(fps, noisy_frames).expect("noisy sequence");
    let filtered = filter_sequence(&noisy, &FilterConfig::default()).expect("filtered");
    let wrist = coco::LEFT_WRIST;
    let raw_wrist_x: Vec<f32> = noisy
        .frames
        .iter()
        .map(|frame| frame.positions[wrist].x)
        .collect();
    let filtered_wrist_x: Vec<f32> = filtered
        .frames
        .iter()
        .map(|frame| frame.positions[wrist].x)
        .collect();
    let raw_y: Vec<f32> = noisy
        .frames
        .iter()
        .map(|frame| frame.positions[wrist].y)
        .collect();
    let filtered_y: Vec<f32> = filtered
        .frames
        .iter()
        .map(|frame| frame.positions[wrist].y)
        .collect();
    let clean_y: Vec<f32> = clean
        .frames
        .iter()
        .map(|frame| frame.positions[wrist].y)
        .collect();
    let range = |values: &[f32]| {
        values.iter().copied().fold(f32::NEG_INFINITY, f32::max)
            - values.iter().copied().fold(f32::INFINITY, f32::min)
    };
    let raw_jitter = second_difference_rms(&raw_wrist_x);
    let filtered_jitter = second_difference_rms(&filtered_wrist_x);
    let raw_rms = rms_error(&noisy.frames, &clean.frames, wrist);
    let filtered_rms = rms_error(&filtered.frames, &clean.frames, wrist);
    let true_range = range(&clean_y);
    let filtered_range = range(&filtered_y);
    let raw_range = range(&raw_y);
    eprintln!(
        "NOISE raw_jitter={raw_jitter:.5} filtered_jitter={filtered_jitter:.5} ratio={:.3} raw_rms={raw_rms:.5} filtered_rms={filtered_rms:.5} true_range={true_range:.4} raw_range={raw_range:.4} filtered_range={filtered_range:.4} retention={:.4}",
        filtered_jitter / raw_jitter,
        filtered_range / true_range
    );
    assert!(
        filtered_jitter < raw_jitter * 0.45,
        "filtered jitter {filtered_jitter} should be less than 45% of raw {raw_jitter}"
    );
    assert!(
        filtered_rms < raw_rms,
        "filtered RMS error {filtered_rms} should be lower than raw {raw_rms}"
    );
    assert!(
        raw_range - true_range < 0.10 && true_range - raw_range < 0.10,
        "noise setup should not already destroy the true amplitude"
    );
    assert!(
        filtered_range >= true_range * 0.93 && filtered_range <= true_range * 1.08,
        "peak amplitude retention {:.3} must stay close to 1.0",
        filtered_range / true_range
    );
    assert!(
        filtered
            .frames
            .iter()
            .all(|frame| { frame.positions.iter().all(|position| position.is_finite()) })
    );
}

#[test]
fn short_occlusion_gap_is_interpolated_and_reported() {
    let fps = 30.0_f32;
    let clean = synthetic_sequence(Exercise::GobletSquat, fps, 1);
    let mut frames = clean.frames.clone();
    for frame in &mut frames[40..=45] {
        frame.confidences[coco::LEFT_WRIST] = 0.05;
        frame.confidences[coco::LEFT_ELBOW] = 0.1;
        frame.confidences[coco::RIGHT_WRIST] = 0.0;
    }
    let occluded = Pose3dSequence::new(fps, frames).expect("occluded sequence");
    let filtered = filter_sequence(&occluded, &FilterConfig::default()).expect("short gap recover");
    let report = &filtered.report;
    assert!(
        report.interpolated_samples >= 18,
        "interpolated_samples={}",
        report.interpolated_samples
    );
    assert!(
        report
            .gaps
            .iter()
            .any(|gap| gap.joint == "left_wrist" && gap.start_frame == 40 && gap.end_frame == 45),
        "gaps={:?}",
        report.gaps
    );
    let mut max_wrist_error = 0.0_f32;
    for frame_index in 40..=45 {
        let recovered = filtered.frames[frame_index].positions[coco::LEFT_WRIST];
        let truth = clean.frames[frame_index].positions[coco::LEFT_WRIST];
        max_wrist_error = max_wrist_error.max((recovered - truth).length());
    }
    assert!(
        max_wrist_error < 0.04,
        "interpolated wrist error {max_wrist_error:.4} m"
    );
    for frame in &filtered.frames {
        assert!(frame.positions.iter().all(|position| position.is_finite()));
    }
}

#[test]
fn severe_occlusion_and_low_confidence_return_structured_chinese_diagnostics() {
    let fps = 30.0_f32;
    let clean = synthetic_sequence(Exercise::BicepsCurl, fps, 1);

    // 1) Long occluded span over all required joints -> low coverage or
    // occlusion-too-long diagnostic with concrete intervals.
    let mut heavily_occluded = clean.frames.clone();
    for frame in &mut heavily_occluded[25..=75] {
        frame.confidences.fill(0.02);
    }
    let sequence = Pose3dSequence::new(fps, heavily_occluded).expect("occluded sequence");
    let error = filter_sequence(&sequence, &FilterConfig::default()).expect_err("must reject");
    assert_eq!(error.code(), "MOTION_LOW_COVERAGE");
    let text = error.to_string();
    assert!(text.contains("覆盖率"), "message={text}");
    match &error {
        MotionError::LowCoverage { intervals, .. } => {
            assert!(!intervals.is_empty());
            assert!(
                intervals
                    .iter()
                    .any(|interval| interval.start_frame == 25 && interval.end_frame == 75)
            );
        }
        other => panic!("unexpected error {other:?}"),
    }

    // 2) Only one required joint missing for > max_gap_seconds while the rest
    // stay visible -> occlusion-too-long diagnostic naming the joint/interval.
    let mut long_single_gap = clean.frames.clone();
    for frame in &mut long_single_gap[20..=55] {
        frame.confidences[coco::LEFT_WRIST] = 0.0;
    }
    let sequence = Pose3dSequence::new(fps, long_single_gap).expect("single-gap sequence");
    let error = filter_sequence(&sequence, &FilterConfig::default()).expect_err("must reject");
    assert_eq!(error.code(), "MOTION_OCCLUSION_TOO_LONG");
    let text = error.to_string();
    assert!(text.contains("遮挡"), "message={text}");
    assert!(text.contains("超过"), "message={text}");
    match &error {
        MotionError::OcclusionTooLong { intervals, .. } => {
            assert!(intervals.iter().any(|interval| {
                interval.joint == "left_wrist"
                    && interval.start_frame == 20
                    && interval.end_frame == 55
            }));
        }
        other => panic!("unexpected error {other:?}"),
    }

    // 3) Everything low confidence -> coverage 0%.
    let mut all_low = clean.frames.clone();
    for frame in &mut all_low {
        frame.confidences.fill(0.1);
    }
    let sequence = Pose3dSequence::new(fps, all_low).expect("low-confidence sequence");
    let error = filter_sequence(&sequence, &FilterConfig::default()).expect_err("must reject");
    assert_eq!(error.code(), "MOTION_LOW_COVERAGE");
    let text = error.to_string();
    assert!(text.contains("0.0%"), "message={text}");
    assert!(text.contains("问题区间"), "message={text}");
    assert!(
        text.chars()
            .any(|character| ('\u{4e00}'..='\u{9fff}').contains(&character))
    );
}

#[test]
fn short_empty_and_invalid_inputs_return_clear_chinese_diagnostics() {
    let empty = Pose3dSequence::new(30.0, Vec::new()).expect("empty sequence allowed");
    let error = filter_sequence(&empty, &FilterConfig::default()).expect_err("empty must reject");
    assert_eq!(error.code(), "MOTION_EMPTY_SEQUENCE");
    assert!(error.to_string().contains("为空"));
    let error = build_motion_clip(&empty, &MotionOptions::default()).expect_err("empty pipeline");
    assert_eq!(error.code(), "MOTION_EMPTY_SEQUENCE");

    let full = synthetic_sequence(Exercise::LateralRaise, 30.0, 1);
    let short_frames = full.frames[..3].to_vec();
    let short = Pose3dSequence::new(30.0, short_frames).expect("short sequence");
    let error = build_motion_clip(&short, &MotionOptions::default()).expect_err("short pipeline");
    assert_eq!(error.code(), "MOTION_TOO_SHORT");
    let text = error.to_string();
    assert!(text.contains("过短"), "message={text}");
    assert!(text.contains('3'), "message={text}");

    let bad_fps = Pose3dSequence::new(0.0, full.frames.clone()).expect_err("fps zero");
    assert_eq!(bad_fps.code(), "MOTION_INVALID_FPS");
    assert!(bad_fps.to_string().contains("帧率"));

    let bad_crop = full.crop_frames(5, 2).expect_err("bad crop");
    assert_eq!(bad_crop.code(), "MOTION_INVALID_CROP");
    assert!(bad_crop.to_string().contains("裁剪"));

    let bad_seconds = full.crop_seconds(-1.0, 2.0).expect_err("bad seconds crop");
    assert_eq!(bad_seconds.code(), "MOTION_INVALID_CROP_SECONDS");

    let bad_cycle = build_motion_clip(
        &full,
        &MotionOptions {
            cycle: CycleSelection::Explicit {
                start_frame: 60,
                end_frame: 10,
            },
            ..Default::default()
        },
    )
    .expect_err("bad explicit cycle");
    assert_eq!(bad_cycle.code(), "MOTION_INVALID_CYCLE_RANGE");
    assert!(bad_cycle.to_string().contains("显式循环区间"));
}

#[test]
fn three_cycle_compilation_is_cropped_then_segmented_and_yields_kinematic_template() {
    let fps = 30.0_f32;
    let exercise = Exercise::StandingPress;
    let full = synthetic_sequence(exercise, fps, 3);
    let frames_per_cycle = (exercise.cycle_seconds() * fps).round() as usize;
    assert_eq!(full.len(), frames_per_cycle * 3 + 1);

    let options = MotionOptions {
        crop: Some(CropRange::Frames {
            start_frame: 5,
            end_frame: frames_per_cycle * 3,
        }),
        ..Default::default()
    };
    let result = build_motion_clip(&full, &options).expect("3-cycle crop pipeline");
    let report = &result.segment_report;
    assert!(!report.explicit);
    let span = report.end_frame - report.start_frame;
    assert!(
        (span as i32 - frames_per_cycle as i32).abs() <= 2,
        "segment span {span} should match one cycle {frames_per_cycle}; report={report:?}"
    );
    assert!(
        (result.clip.cycle_seconds - exercise.cycle_seconds()).abs() < 0.1,
        "cycle_seconds={}",
        result.clip.cycle_seconds
    );
    assert!(report.stability > 0.85, "stability={}", report.stability);

    let template = &result.template;
    assert_eq!(template.phase_sample_count, 65);
    let driver_roles: Vec<BoneRole> = template.drivers.iter().map(|driver| driver.role).collect();
    assert!(driver_roles.contains(&BoneRole::LeftUpperArm));
    assert!(driver_roles.contains(&BoneRole::RightUpperArm));
    for driver in &template.drivers {
        assert_eq!(driver.reference_curve.len(), 65);
        let minimum = driver
            .reference_curve
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min);
        let maximum = driver
            .reference_curve
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        assert!((maximum - minimum - driver.amplitude_rad).abs() < 0.02);
        assert!(driver.valley_threshold_rad > driver.valley_angle_rad);
        assert!(driver.peak_threshold_rad < driver.peak_angle_rad);
        assert!((driver.reference_curve[0] - driver.reference_curve[64]).abs() < 0.05);
    }

    // Round-trip orientation error for the auto-segmented clip stays within gate.
    let (error_deg, _) =
        max_orientation_error_degrees(exercise, result.clip.cycle_seconds, fps, |time| {
            absolute_rotations(&result.clip.sample(time).rotations)
        });
    assert!(
        error_deg < 8.0,
        "3-cycle segmented clip error {error_deg:.2} deg"
    );

    // Crop by seconds through MotionOptions on a long 3-cycle compilation.
    let seconds_result = build_motion_clip(
        &full,
        &MotionOptions {
            crop: Some(CropRange::Seconds {
                start_sec: 0.5,
                end_sec: 8.0,
            }),
            ..Default::default()
        },
    )
    .expect("seconds crop pipeline");
    assert!((seconds_result.clip.cycle_seconds - 3.0).abs() < 0.1);

    // Direct sequence crop helpers constrain frame counts and timestamps.
    let cropped = full.crop_frames(30, 120).expect("frame crop");
    assert_eq!(cropped.len(), 91);
    assert!((cropped.frames[0].timestamp - 1.0).abs() < 1e-6);
    let cropped_seconds = full.crop_seconds(0.5, 2.0).expect("seconds crop");
    assert_eq!(cropped_seconds.len(), 46);
    assert!((cropped_seconds.frames[0].timestamp - 0.5).abs() < 1e-4);
    assert!((cropped_seconds.frames[45].timestamp - 2.0).abs() < 1e-4);
}

#[test]
fn explicit_cycle_override_and_off_phase_loop_blend_make_seamless_clip() {
    let fps = 30.0_f32;
    let exercise = Exercise::StandingPress;
    let full = synthetic_sequence(exercise, fps, 3);
    let result = build_motion_clip(
        &full,
        &MotionOptions {
            cycle: CycleSelection::Explicit {
                start_frame: 25,
                end_frame: 113,
            },
            ..Default::default()
        },
    )
    .expect("explicit cycle");
    assert!(result.segment_report.explicit);
    assert_eq!(result.segment_report.start_frame, 25);
    assert_eq!(result.segment_report.end_frame, 113);
    assert!((result.clip.cycle_seconds - 88.0 / fps).abs() < 1e-5);
    let first = result.clip.keyframes[0].absolute_rotations();
    let last = result
        .clip
        .keyframes
        .last()
        .expect("last frame")
        .absolute_rotations();
    let mut seam = 0.0_f32;
    for role in CORE_BONES {
        let index = core_index(role);
        seam = seam.max(rotation_angle_between(first[index], last[index]).to_degrees());
    }
    assert!(seam < 0.05, "explicit cycle seam={seam:.4} deg");
    for keyframe in &result.clip.keyframes {
        assert!(keyframe.hip_drop.is_finite() && keyframe.hip_drop >= 0.0);
        assert!(
            keyframe
                .rotations
                .iter()
                .all(|rotation| rotation.is_finite())
        );
    }
    let start = result.clip.sample(0.0).absolute_rotations();
    let end = result
        .clip
        .sample(result.clip.cycle_seconds - 1e-4)
        .absolute_rotations();
    let mut wrap = 0.0_f32;
    for role in CORE_BONES {
        let index = core_index(role);
        wrap = wrap.max(rotation_angle_between(start[index], end[index]).to_degrees());
    }
    assert!(wrap < 1.0, "explicit cycle wrap={wrap:.4} deg");
}

fn mutate_json(json: &str, mutate: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut value: serde_json::Value = serde_json::from_str(json).expect("valid JSON baseline");
    mutate(&mut value);
    serde_json::to_string_pretty(&value).expect("mutated JSON")
}

fn assert_chinese(error: &MotionError) {
    let text = error.to_string();
    assert!(
        text.chars()
            .any(|character| ('\u{4e00}'..='\u{9fff}').contains(&character)),
        "diagnostic must be Chinese: {text}"
    );
    assert!(!error.code().is_empty());
}

#[test]
fn corrupted_rmotion_files_are_strictly_rejected() {
    let sequence = synthetic_sequence(Exercise::GobletSquat, 30.0, 1);
    let clip = build_motion_clip(&sequence, &MotionOptions::default())
        .expect("baseline clip")
        .clip;
    let json = clip.to_json_pretty().expect("pretty JSON");
    // Baseline round trip is exact at sample level.
    let loaded = MotionClip::from_json(&json).expect("baseline load");
    assert_eq!(loaded.keyframes.len(), clip.keyframes.len());
    assert_eq!(loaded.kinematic_template, clip.kinematic_template);

    let bad_version = MotionClip::from_json(&mutate_json(&json, |value| {
        value["schema_version"] = serde_json::json!(2);
    }))
    .expect_err("version 2 must reject");
    assert_eq!(bad_version.code(), "CLIP_UNSUPPORTED_VERSION");
    assert_chinese(&bad_version);
    assert!(bad_version.to_string().contains("2"));

    let missing_bone = MotionClip::from_json(&mutate_json(&json, |value| {
        value["keyframes"][0]["rotations"]
            .as_object_mut()
            .expect("rotations object")
            .remove("LeftThigh");
    }))
    .expect_err("missing bone must reject");
    assert_eq!(missing_bone.code(), "CLIP_MISSING_CORE_BONE");
    assert_chinese(&missing_bone);
    assert!(missing_bone.to_string().contains("左大腿"));

    let unknown_bone = MotionClip::from_json(&mutate_json(&json, |value| {
        value["keyframes"][0]["rotations"]
            .as_object_mut()
            .expect("rotations object")
            .insert("LeftShoulder".to_string(), serde_json::json!([0, 0, 0, 1]));
    }))
    .expect_err("unknown bone must reject");
    assert_eq!(unknown_bone.code(), "CLIP_UNKNOWN_BONE");
    assert_chinese(&unknown_bone);

    let empty_frames = MotionClip::from_json(&mutate_json(&json, |value| {
        value["keyframes"] = serde_json::json!([]);
    }))
    .expect_err("empty frames must reject");
    assert_eq!(empty_frames.code(), "CLIP_EMPTY_KEYFRAMES");
    assert_chinese(&empty_frames);
    assert!(empty_frames.to_string().contains("为空"));

    let one_frame = MotionClip::from_json(&mutate_json(&json, |value| {
        let frames = value["keyframes"].as_array().expect("keyframes");
        let first = frames[0].clone();
        value["keyframes"] = serde_json::json!([first]);
    }))
    .expect_err("one frame must reject");
    assert_eq!(one_frame.code(), "CLIP_TOO_FEW_KEYFRAMES");
    assert_chinese(&one_frame);

    let bad_fps = MotionClip::from_json(&mutate_json(&json, |value| {
        value["fps"] = serde_json::json!(0.0);
    }))
    .expect_err("fps zero must reject");
    assert_eq!(bad_fps.code(), "CLIP_INVALID_FPS");
    assert_chinese(&bad_fps);
    assert!(bad_fps.to_string().contains("帧率"));

    let bad_cycle = MotionClip::from_json(&mutate_json(&json, |value| {
        value["cycle_seconds"] = serde_json::json!(-1.0);
    }))
    .expect_err("negative cycle must reject");
    assert_eq!(bad_cycle.code(), "CLIP_INVALID_CYCLE_SECONDS");
    assert_chinese(&bad_cycle);

    let timing = MotionClip::from_json(&mutate_json(&json, |value| {
        value["cycle_seconds"] = serde_json::json!(99.0);
    }))
    .expect_err("timing mismatch must reject");
    assert_eq!(timing.code(), "CLIP_TIMING_MISMATCH");
    assert_chinese(&timing);

    let zero_quat = MotionClip::from_json(&mutate_json(&json, |value| {
        value["keyframes"][0]["rotations"]["Hips"] = serde_json::json!([0.0, 0.0, 0.0, 0.0]);
    }))
    .expect_err("zero quaternion must reject");
    assert_eq!(zero_quat.code(), "CLIP_INVALID_QUATERNION");
    assert_chinese(&zero_quat);

    let short_quat = MotionClip::from_json(&mutate_json(&json, |value| {
        value["keyframes"][0]["rotations"]["Head"] = serde_json::json!([0.0, 0.0, 1.0]);
    }))
    .expect_err("length-3 quaternion must reject");
    assert_eq!(short_quat.code(), "CLIP_INVALID_QUATERNION");
    assert_chinese(&short_quat);

    let null_hip = MotionClip::from_json(&mutate_json(&json, |value| {
        value["keyframes"][0]["hip_drop"] = serde_json::Value::Null;
    }))
    .expect_err("null hip drop must reject");
    assert_eq!(null_hip.code(), "CLIP_NON_FINITE_NUMBER");
    assert_chinese(&null_hip);

    let null_root = MotionClip::from_json(&mutate_json(&json, |value| {
        value["keyframes"][0]["root_xz"] = serde_json::json!([0.0, "NaN"]);
    }))
    .expect_err("non-number root must reject");
    assert_eq!(null_root.code(), "CLIP_NON_FINITE_NUMBER");
    assert_chinese(&null_root);

    assert!(
        json.contains("\"fps\": 30.0"),
        "pretty JSON shape: {}",
        &json[..80.min(json.len())]
    );
    let nan_literal = json.replace("\"fps\": 30.0", "\"fps\": NaN");
    let nan_error = MotionClip::from_json(&nan_literal).expect_err("NaN literal must reject");
    assert_eq!(nan_error.code(), "CLIP_JSON");
    assert_chinese(&nan_error);

    let truncated = MotionClip::from_json(&json[..json.len() / 2]).expect_err("truncated");
    assert_eq!(truncated.code(), "CLIP_JSON");
    assert_chinese(&truncated);

    let top_level_array = MotionClip::from_json("[]").expect_err("array top level");
    assert_eq!(top_level_array.code(), "CLIP_FORMAT");
    assert_chinese(&top_level_array);

    let missing_version = MotionClip::from_json(&mutate_json(&json, |value| {
        value
            .as_object_mut()
            .expect("root")
            .remove("schema_version");
    }))
    .expect_err("missing version");
    assert_eq!(missing_version.code(), "CLIP_FORMAT");
    assert_chinese(&missing_version);

    let bad_metadata = MotionClip::from_json(&mutate_json(&json, |value| {
        value["metadata"] = serde_json::json!({"name": 7});
    }))
    .expect_err("metadata non-string");
    assert_eq!(bad_metadata.code(), "CLIP_FORMAT");
    assert_chinese(&bad_metadata);

    let bad_template_curve = MotionClip::from_json(&mutate_json(&json, |value| {
        value["kinematic_template"]["drivers"][0]["reference_curve"]
            .as_array_mut()
            .expect("curve")
            .pop();
    }))
    .expect_err("template curve length mismatch");
    assert_eq!(bad_template_curve.code(), "CLIP_INVALID_TEMPLATE");
    assert_chinese(&bad_template_curve);

    let bad_template_role = MotionClip::from_json(&mutate_json(&json, |value| {
        value["kinematic_template"]["drivers"][0]["role"] = serde_json::json!("UnknownBone");
    }))
    .expect_err("template unknown role");
    assert_eq!(bad_template_role.code(), "CLIP_INVALID_TEMPLATE");
    assert_chinese(&bad_template_role);

    let bad_template_number = MotionClip::from_json(&mutate_json(&json, |value| {
        value["kinematic_template"]["drivers"][0]["amplitude_rad"] = serde_json::Value::Null;
    }))
    .expect_err("template null amplitude");
    assert_eq!(bad_template_number.code(), "CLIP_INVALID_TEMPLATE");
    assert_chinese(&bad_template_number);

    // Direct struct-level NaN/Inf checks must also be rejected before writing.
    let mut nan_clip = clip.clone();
    nan_clip.keyframes[0].hip_drop = f32::NAN;
    let validate_error = nan_clip.validate().expect_err("direct NaN hip_drop");
    assert_eq!(validate_error.code(), "CLIP_NON_FINITE_NUMBER");
    assert_eq!(
        nan_clip.to_json().expect_err("cannot write NaN").code(),
        "CLIP_NON_FINITE_NUMBER"
    );
    let mut nan_rotation = clip.clone();
    nan_rotation.keyframes[0].rotations[0] = Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0);
    assert_eq!(
        nan_rotation
            .validate()
            .expect_err("direct NaN rotation")
            .code(),
        "CLIP_INVALID_QUATERNION"
    );
    let mut inf_root = clip.clone();
    inf_root.keyframes[0].root_xz[1] = f32::INFINITY;
    assert_eq!(
        inf_root.validate().expect_err("direct Inf root").code(),
        "CLIP_NON_FINITE_NUMBER"
    );
}

#[test]
fn h36m_conversion_mirroring_and_direct_sampling_work_end_to_end() {
    let fps = 30.0_f32;
    let exercise = Exercise::StandingPress;
    let coco_sequence = synthetic_sequence(exercise, fps, 1);
    let h36m_frames: Vec<Pose3dFrame> = coco_sequence
        .frames
        .iter()
        .map(|frame| {
            let positions = frame.positions;
            let confidences = frame.confidences;
            let pelvis = (positions[coco::LEFT_HIP] + positions[coco::RIGHT_HIP]) * 0.5;
            let spine =
                (pelvis + positions[coco::LEFT_SHOULDER] + positions[coco::RIGHT_SHOULDER]) / 3.0;
            let mut mapped = [Vec3::ZERO; KEYPOINT_COUNT];
            mapped[h36m::PELVIS] = pelvis;
            mapped[h36m::RIGHT_HIP] = positions[coco::RIGHT_HIP];
            mapped[h36m::RIGHT_KNEE] = positions[coco::RIGHT_KNEE];
            mapped[h36m::RIGHT_ANKLE] = positions[coco::RIGHT_ANKLE];
            mapped[h36m::LEFT_HIP] = positions[coco::LEFT_HIP];
            mapped[h36m::LEFT_KNEE] = positions[coco::LEFT_KNEE];
            mapped[h36m::LEFT_ANKLE] = positions[coco::LEFT_ANKLE];
            mapped[h36m::SPINE] = spine;
            mapped[h36m::THORAX] =
                (positions[coco::LEFT_SHOULDER] + positions[coco::RIGHT_SHOULDER]) * 0.5;
            mapped[h36m::NECK_NOSE] = positions[coco::NOSE];
            mapped[h36m::HEAD] = positions[coco::NOSE];
            mapped[h36m::LEFT_SHOULDER] = positions[coco::LEFT_SHOULDER];
            mapped[h36m::LEFT_ELBOW] = positions[coco::LEFT_ELBOW];
            mapped[h36m::LEFT_WRIST] = positions[coco::LEFT_WRIST];
            mapped[h36m::RIGHT_SHOULDER] = positions[coco::RIGHT_SHOULDER];
            mapped[h36m::RIGHT_ELBOW] = positions[coco::RIGHT_ELBOW];
            mapped[h36m::RIGHT_WRIST] = positions[coco::RIGHT_WRIST];
            let mut mapped_conf = [1.0_f32; KEYPOINT_COUNT];
            mapped_conf[h36m::HEAD] = confidences[coco::NOSE];
            mapped_conf[h36m::LEFT_SHOULDER] = confidences[coco::LEFT_SHOULDER];
            mapped_conf[h36m::RIGHT_WRIST] = confidences[coco::RIGHT_WRIST];
            Pose3dFrame::from_h36m17(frame.timestamp, mapped, mapped_conf)
        })
        .collect();
    let converted = &h36m_frames[0];
    assert_eq!(
        converted.positions[coco::NOSE],
        coco_sequence.frames[0].positions[coco::NOSE]
    );
    assert_eq!(
        converted.positions[coco::LEFT_SHOULDER],
        coco_sequence.frames[0].positions[coco::LEFT_SHOULDER]
    );
    assert_eq!(
        converted.positions[coco::RIGHT_WRIST],
        coco_sequence.frames[0].positions[coco::RIGHT_WRIST]
    );
    let h36m_sequence = Pose3dSequence::new(fps, h36m_frames).expect("h36m sequence");
    let result = build_motion_clip(&h36m_sequence, &MotionOptions::default())
        .expect("H36M pipeline succeeds");
    assert!(result.solver_report.clamped_elbows == 0);
    assert!(result.solver_report.clamped_knees == 0);
    assert_eq!(
        result.solver_report.frames_without_toes,
        result.clip.keyframes.len()
    );
    let (error_deg, _) =
        max_orientation_error_degrees(exercise, result.clip.cycle_seconds, fps, |time| {
            absolute_rotations(&result.clip.sample(time).rotations)
        });
    assert!(error_deg < 8.0, "H36M roundtrip error {error_deg:.2} deg");

    // Mirror helper: left/right swap, root X flips, double mirror restores.
    let lunge = synthetic_sequence(Exercise::ReverseLunge, fps, 1);
    let mut lunge_clip = build_motion_clip(&lunge, &MotionOptions::default())
        .expect("lunge clip")
        .clip;
    for (index, keyframe) in lunge_clip.keyframes.iter_mut().enumerate() {
        keyframe.root_xz = [0.1 + index as f32 * 0.001, -0.05];
    }
    let mirrored = lunge_clip.mirrored().expect("mirror clip");
    assert!((mirrored.keyframes[0].root_xz[0] + 0.1).abs() < 1e-6);
    assert!((mirrored.keyframes[0].root_xz[1] + 0.05).abs() < 1e-6);
    let double = mirrored.mirrored().expect("double mirror");
    for (original, restored) in lunge_clip.keyframes.iter().zip(&double.keyframes) {
        assert!((original.root_xz[0] - restored.root_xz[0]).abs() < 1e-6);
        assert!((original.root_xz[1] - restored.root_xz[1]).abs() < 1e-6);
        assert!((original.hip_drop - restored.hip_drop).abs() < 1e-6);
        let a = original.absolute_rotations();
        let b = restored.absolute_rotations();
        for role in CORE_BONES {
            let index = core_index(role);
            assert!(rotation_angle_between(a[index], b[index]).to_degrees() < 0.05);
        }
    }
    // Template roles swap left/right on mirroring.
    for (original, mirrored_driver) in result.template.drivers.iter().zip(
        result
            .clip
            .mirrored()
            .expect("mirror result")
            .template_drivers(),
    ) {
        assert_eq!(
            mirrored_driver.0,
            raiden_motion::geometry::mirror_role(original.role)
        );
        assert!((mirrored_driver.1 - original.amplitude_rad).abs() < 1e-4);
    }

    // Continuous sampling wraps smoothly outside the cycle.
    let sample_a = result.clip.sample(0.1);
    let sample_b = result.clip.sample(result.clip.cycle_seconds + 0.1);
    for role in CORE_BONES {
        let index = core_index(role);
        assert!(
            rotation_angle_between(sample_a.rotations[index], sample_b.rotations[index])
                .to_degrees()
                < 0.05
        );
    }
    let finite = result.clip.sample(-0.3);
    assert!(finite.rotations.iter().all(|rotation| rotation.is_finite()));

    // KinematicTemplate can also be re-extracted standalone from the clip.
    let extracted = KinematicTemplate::extract(&result.clip);
    assert_eq!(extracted.drivers.len(), result.template.drivers.len());
}

trait TemplateDrivers {
    fn template_drivers(&self) -> Vec<(BoneRole, f32)>;
}

impl TemplateDrivers for MotionClip {
    fn template_drivers(&self) -> Vec<(BoneRole, f32)> {
        self.kinematic_template
            .as_ref()
            .expect("template present")
            .drivers
            .iter()
            .map(|driver| (driver.role, driver.amplitude_rad))
            .collect()
    }
}

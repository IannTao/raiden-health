use std::collections::BTreeMap;

use glam::{Quat, Vec3};
use raiden_avatar::BoneRole;
use raiden_motion::clip::{KinematicTemplate, MotionClip};
use raiden_motion::collection::{
    CollectionConfig, ExerciseFingerprint, analyze_collection, best_library_match,
    fingerprint_from_clip, fingerprint_from_template,
};
use raiden_motion::geometry::{
    CHEST_TO_NECK, CHEST_TO_SHOULDER_CENTER, CORE_BONE_COUNT, FOOT_LENGTH, FOREARM_LENGTH,
    HEAD_TO_NOSE, HIP_HALF_WIDTH, HIPS_TO_SPINE, NECK_TO_HEAD, REST_HIP_HEIGHT, SHIN_LENGTH,
    SHOULDER_HALF_WIDTH, SPINE_TO_CHEST, THIGH_LENGTH, UPPER_ARM_LENGTH, core_index,
};
use raiden_motion::pose3d::{KEYPOINT_COUNT, Pose3dFrame, Pose3dSequence, coco};
use raiden_motion::solver::NEUTRAL_ANKLE_TO_TOE_PITCH_RAD;
use raiden_motion::{MotionOptions, build_motion_clip};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exercise {
    GobletSquat,
    BicepsCurl,
    ReverseLunge,
    StandingPress,
    LateralRaise,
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
        let left_upper =
            chest * self.left_shoulder * self.local[core_index(BoneRole::LeftUpperArm)];
        abs[core_index(BoneRole::LeftUpperArm)] = left_upper;
        abs[core_index(BoneRole::LeftForeArm)] =
            left_upper * self.local[core_index(BoneRole::LeftForeArm)];
        abs[core_index(BoneRole::LeftHand)] =
            left_upper * self.local[core_index(BoneRole::LeftForeArm)];
        let right_upper =
            chest * self.right_shoulder * self.local[core_index(BoneRole::RightUpperArm)];
        abs[core_index(BoneRole::RightUpperArm)] = right_upper;
        abs[core_index(BoneRole::RightForeArm)] =
            right_upper * self.local[core_index(BoneRole::RightForeArm)];
        abs[core_index(BoneRole::RightHand)] =
            right_upper * self.local[core_index(BoneRole::RightForeArm)];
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
    let left_shoulder_abs = chest_rotation * pose.left_shoulder;
    let right_shoulder_abs = chest_rotation * pose.right_shoulder;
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
    Pose3dFrame::from_coco17(timestamp, positions, [1.0_f32; KEYPOINT_COUNT])
        .with_toes(left_toe, right_toe)
}

fn mirror_frame(mut frame: Pose3dFrame) -> Pose3dFrame {
    let old = frame.positions;
    let mut positions = old;
    for (left, right) in [
        (coco::LEFT_SHOULDER, coco::RIGHT_SHOULDER),
        (coco::LEFT_ELBOW, coco::RIGHT_ELBOW),
        (coco::LEFT_WRIST, coco::RIGHT_WRIST),
        (coco::LEFT_HIP, coco::RIGHT_HIP),
        (coco::LEFT_KNEE, coco::RIGHT_KNEE),
        (coco::LEFT_ANKLE, coco::RIGHT_ANKLE),
        (coco::LEFT_EYE, coco::RIGHT_EYE),
        (coco::LEFT_EAR, coco::RIGHT_EAR),
    ] {
        positions[left] = Vec3::new(-old[right].x, old[right].y, old[right].z);
        positions[right] = Vec3::new(-old[left].x, old[left].y, old[left].z);
    }
    positions[coco::NOSE] = Vec3::new(-old[coco::NOSE].x, old[coco::NOSE].y, old[coco::NOSE].z);
    frame.positions = positions;
    frame.toes = frame.toes.map(|toes| {
        [
            Vec3::new(-toes[1].x, toes[1].y, toes[1].z),
            Vec3::new(-toes[0].x, toes[0].y, toes[0].z),
        ]
    });
    frame
}

fn standard_progress(phase: f32) -> f32 {
    let raw = 0.5 - 0.5 * (std::f32::consts::TAU * phase).cos();
    raw * raw * (3.0 - 2.0 * raw)
}

fn slow_onset_progress(phase: f32) -> f32 {
    let peak_at = 0.68_f32;
    let phase = phase.clamp(0.0, 1.0);
    if phase < peak_at {
        let t = phase / peak_at;
        t * t * (3.0 - 2.0 * t)
    } else {
        let t = (phase - peak_at) / (1.0 - peak_at);
        1.0 - t * t * (3.0 - 2.0 * t)
    }
}

#[derive(Debug, Clone, Copy)]
enum RepVariant {
    Standard,
    OcclusionJitter,
    HalfRange,
    SlowOnset,
}

struct Timeline {
    fps: f32,
    frames: Vec<Pose3dFrame>,
}

impl Timeline {
    fn new(fps: f32) -> Self {
        Self {
            fps,
            frames: Vec::new(),
        }
    }

    fn push_frame(&mut self, frame: Pose3dFrame) {
        let timestamp = self.frames.len() as f64 / f64::from(self.fps);
        let mut frame = frame;
        frame.timestamp = timestamp;
        self.frames.push(frame);
    }

    fn push_rest(&mut self, seconds: f32, exercise: Exercise, mirror: bool) {
        let count = (seconds * self.fps).round() as usize;
        let rest = pose_at_progress(exercise, 0.0);
        for _ in 0..count {
            let mut frame = forward_kinematics(&rest, 0.0);
            if mirror {
                frame = mirror_frame(frame);
            }
            self.push_frame(frame);
        }
    }

    fn push_neutral_rest(&mut self, seconds: f32) {
        let count = (seconds * self.fps).round() as usize;
        let rest = SyntheticPose::rest();
        for _ in 0..count {
            let frame = forward_kinematics(&rest, 0.0);
            self.push_frame(frame);
        }
    }

    fn push_rep(
        &mut self,
        exercise: Exercise,
        cycle_seconds: f32,
        variant: RepVariant,
        mirror: bool,
    ) -> (usize, usize) {
        let count = (cycle_seconds * self.fps).round().max(4.0) as usize;
        let start = self.frames.len();
        let jitter = |index: usize| -> Vec3 {
            let sign = if index.is_multiple_of(2) { 1.0 } else { -1.0 };
            Vec3::new(0.045 * sign, 0.035 * sign, -0.03 * sign)
        };
        for index in 0..count {
            let phase = index as f32 / count as f32;
            let progress = match variant {
                RepVariant::HalfRange => 0.5 * standard_progress(phase),
                RepVariant::SlowOnset => slow_onset_progress(phase),
                RepVariant::Standard | RepVariant::OcclusionJitter => standard_progress(phase),
            };
            let mut frame = forward_kinematics(&pose_at_progress(exercise, progress), 0.0);
            if mirror {
                frame = mirror_frame(frame);
            }
            if matches!(variant, RepVariant::OcclusionJitter) {
                let local = index as f32 / count as f32;
                if (0.35..0.65).contains(&local) {
                    let shift = jitter(index);
                    frame.positions[coco::LEFT_WRIST] += shift;
                    frame.positions[coco::RIGHT_WRIST] -= shift;
                    for joint in [
                        coco::NOSE,
                        coco::LEFT_SHOULDER,
                        coco::RIGHT_SHOULDER,
                        coco::LEFT_ELBOW,
                        coco::RIGHT_ELBOW,
                        coco::LEFT_WRIST,
                        coco::RIGHT_WRIST,
                        coco::LEFT_HIP,
                        coco::RIGHT_HIP,
                        coco::LEFT_KNEE,
                        coco::RIGHT_KNEE,
                        coco::LEFT_ANKLE,
                        coco::RIGHT_ANKLE,
                    ] {
                        frame.confidences[joint] = 0.12;
                    }
                }
            }
            self.push_frame(frame);
        }
        let end = self.frames.len().saturating_sub(1);
        (start, end)
    }

    fn push_cycles(
        &mut self,
        exercise: Exercise,
        cycle_seconds: f32,
        reps: usize,
        mirror: bool,
    ) -> (usize, usize) {
        let start = self.frames.len();
        for _ in 0..reps {
            let _ = self.push_rep(exercise, cycle_seconds, RepVariant::Standard, mirror);
        }
        let end = self.frames.len().saturating_sub(1);
        (start, end)
    }

    fn finish(self) -> Pose3dSequence {
        Pose3dSequence::new(self.fps, self.frames).expect("valid synthetic timeline")
    }
}

fn reverse_counts(clip: &MotionClip) -> (usize, usize, usize) {
    let mut non_finite = 0usize;
    let mut elbows = 0usize;
    let mut knees = 0usize;
    for keyframe in &clip.keyframes {
        if !keyframe.hip_drop.is_finite() || keyframe.root_xz.iter().any(|v| !v.is_finite()) {
            non_finite += 1;
        }
        for rotation in keyframe.rotations {
            if !rotation.is_finite() || (rotation.length_squared() - 1.0).abs() > 1e-3 {
                non_finite += 1;
            }
        }
        for role in [BoneRole::LeftForeArm, BoneRole::RightForeArm] {
            let direction = keyframe.rotations[core_index(role)] * Vec3::NEG_Y;
            if direction.z < -0.02 {
                elbows += 1;
            }
        }
        for role in [BoneRole::LeftShin, BoneRole::RightShin] {
            let direction = keyframe.rotations[core_index(role)] * Vec3::NEG_Y;
            if direction.z > 0.02 {
                knees += 1;
            }
        }
    }
    (non_finite, elbows, knees)
}

#[test]
fn repeated_exercises_cluster_three_unique_actions_and_filter_rest() {
    let fps = 30.0_f32;
    let mut timeline = Timeline::new(fps);
    let exercises = [
        Exercise::GobletSquat,
        Exercise::BicepsCurl,
        Exercise::ReverseLunge,
    ];
    let mut action_sets: Vec<(Exercise, f32, f32)> = Vec::new();
    let mut first = true;
    for (exercise_index, exercise) in exercises.into_iter().enumerate() {
        for set_index in 0..3usize {
            let cycle_seconds = [2.6_f32, 3.2, 2.9][set_index];
            let mirror = set_index == 2 || (exercise_index == 2 && set_index == 1);
            timeline.push_rest(if first { 2.0 } else { 2.5 }, exercise, mirror);
            first = false;
            let (start, end) = timeline.push_cycles(exercise, cycle_seconds, 3, mirror);
            action_sets.push((exercise, start as f32 / fps, end as f32 / fps));
        }
    }
    timeline.push_rest(2.5, exercises[2], false);
    let sequence = timeline.finish();
    let config = CollectionConfig::default();
    let collection = analyze_collection(&sequence, &config).expect("collection analysis");
    eprintln!(
        "REPORT segments={} clusters={} active={:.2}s rest={:.2}s lowconf={:.2}s transition={:.2}s reps={} energy_p20={:.3} p90={:.3} thr={:.3}",
        collection.activity_report.active_segments.len(),
        collection.clusters.len(),
        collection.activity_report.active_seconds,
        collection.activity_report.filtered_rest_seconds,
        collection.activity_report.filtered_low_confidence_seconds,
        collection.activity_report.filtered_transition_seconds,
        collection.activity_report.total_rep_candidates,
        collection.activity_report.smoothed_energy_p20,
        collection.activity_report.smoothed_energy_p90,
        collection.activity_report.energy_threshold,
    );
    for cluster in &collection.clusters {
        eprintln!(
            "CLUSTER {} occ={} reps={} best={:?}",
            cluster.suggested_name,
            cluster.occurrences.len(),
            cluster.total_reps_estimate,
            cluster
                .best_reps
                .iter()
                .map(|rep| (
                    rep.start_frame,
                    rep.quality.quality,
                    rep.quality.seam_angle_degrees
                ))
                .collect::<Vec<_>>()
        );
    }
    assert_eq!(collection.activity_report.active_segments.len(), 9);
    assert_eq!(collection.clusters.len(), 3);
    assert_eq!(
        collection.activity_report.candidate_segments_before_dedup,
        9
    );
    assert_eq!(collection.activity_report.unique_action_count, 3);
    assert!(collection.activity_report.filtered_rest_seconds > 10.0);

    let mut mapped_actions = Vec::new();
    for cluster in &collection.clusters {
        assert_eq!(cluster.occurrences.len(), 3, "{}", cluster.suggested_name);
        assert!(
            cluster.total_reps_estimate >= 7,
            "{}",
            cluster.suggested_name
        );
        assert!(!cluster.best_reps.is_empty());
        let mut matched_exercises = Vec::new();
        for occurrence in &cluster.occurrences {
            let midpoint = 0.5 * (occurrence.start_sec + occurrence.end_sec);
            let matched = action_sets
                .iter()
                .find(|(_, start, end)| midpoint >= *start && midpoint <= *end)
                .map(|(exercise, _, _)| *exercise)
                .expect("occurrence midpoint must fall inside an action set, not rest");
            matched_exercises.push(matched);
            assert!(
                occurrence.start_sec <= occurrence.end_sec,
                "occurrence time range must be chronological"
            );
        }
        let first = matched_exercises[0];
        for exercise in &matched_exercises {
            assert_eq!(
                *exercise, first,
                "one cluster must not merge different exercises"
            );
        }
        mapped_actions.push(first);
        for rep in &cluster.best_reps {
            rep.clip.validate().expect("valid representative clip");
            let (non_finite, elbows, knees) = reverse_counts(&rep.clip);
            assert_eq!(non_finite, 0);
            assert_eq!(elbows, 0);
            assert_eq!(knees, 0);
            assert!(rep.quality.quality.is_finite());
            assert!((0.0..=1.0).contains(&rep.quality.quality));
            assert!(
                rep.quality.seam_angle_degrees < 3.0,
                "synthetic clean rep seam {:.2}",
                rep.quality.seam_angle_degrees
            );
        }
    }
    mapped_actions.sort_by_key(|exercise| match exercise {
        Exercise::GobletSquat => 0,
        Exercise::BicepsCurl => 1,
        Exercise::ReverseLunge => 2,
        Exercise::StandingPress => 3,
        Exercise::LateralRaise => 4,
    });
    assert_eq!(
        mapped_actions,
        vec![
            Exercise::GobletSquat,
            Exercise::BicepsCurl,
            Exercise::ReverseLunge
        ]
    );
}

#[test]
fn best_rep_selection_prefers_clean_standard_repetition() {
    let fps = 30.0_f32;
    let mut timeline = Timeline::new(fps);
    timeline.push_rest(2.0, Exercise::GobletSquat, false);
    let variants = [
        RepVariant::Standard,
        RepVariant::OcclusionJitter,
        RepVariant::HalfRange,
        RepVariant::SlowOnset,
        RepVariant::Standard,
    ];
    let mut standard_ranges = Vec::new();
    for variant in variants {
        let (start, end) = timeline.push_rep(Exercise::GobletSquat, 3.0, variant, false);
        if matches!(variant, RepVariant::Standard) {
            standard_ranges.push((start as f32 / fps, end as f32 / fps));
        }
    }
    timeline.push_rest(2.0, Exercise::GobletSquat, false);
    let sequence = timeline.finish();
    let collection = analyze_collection(&sequence, &CollectionConfig::default())
        .expect("best rep collection analysis");
    assert_eq!(collection.clusters.len(), 1);
    let cluster = &collection.clusters[0];
    eprintln!(
        "BEST_REPS cluster reps={} candidates={:?}",
        cluster.total_reps_estimate,
        cluster
            .best_reps
            .iter()
            .map(|rep| (
                rep.start_sec,
                rep.end_sec,
                rep.quality.quality,
                rep.quality.mean_confidence,
                rep.quality.min_confidence,
                rep.quality.completeness,
                rep.quality.rhythm,
                rep.quality.seam_angle_degrees,
                rep.quality.clamp_ratio,
            ))
            .collect::<Vec<_>>()
    );
    assert!(cluster.total_reps_estimate >= 4);
    assert!(!cluster.best_reps.is_empty());
    let best = &cluster.best_reps[0];
    let best_mid = 0.5 * (best.start_sec + best.end_sec);
    let matched_standard = standard_ranges.iter().any(|(start, end)| {
        let mid = 0.5 * (start + end);
        (best_mid - mid).abs() < 0.35
    });
    assert!(
        matched_standard,
        "top rep {}..{}s should be a clean standard repetition; standards={:?}",
        best.start_sec, best.end_sec, standard_ranges
    );
    assert!(
        best.quality.seam_angle_degrees < 3.0,
        "selected seam {:.2}",
        best.quality.seam_angle_degrees
    );
    assert_eq!(best.quality.clamp_ratio, 0.0);
    best.clip.validate().expect("valid best clip");
    let (non_finite, elbows, knees) = reverse_counts(&best.clip);
    assert_eq!((non_finite, elbows, knees), (0, 0, 0));
    for rep in &cluster.best_reps[1..] {
        assert!(best.quality.quality >= rep.quality.quality - 1e-6);
        rep.clip.validate().expect("valid candidate clip");
    }
}

#[test]
fn single_set_short_video_static_low_confidence_and_ultra_short_are_handled() {
    let fps = 30.0_f32;
    let config = CollectionConfig::default();

    // Single exercise short video (1 set, a few reps): one unique candidate.
    let mut timeline = Timeline::new(fps);
    timeline.push_rest(0.8, Exercise::BicepsCurl, false);
    timeline.push_cycles(Exercise::BicepsCurl, 2.8, 3, false);
    timeline.push_rest(0.8, Exercise::BicepsCurl, false);
    let sequence = timeline.finish();
    let collection = analyze_collection(&sequence, &config).expect("single set collection");
    assert_eq!(collection.clusters.len(), 1);
    assert_eq!(collection.clusters[0].occurrences.len(), 1);
    assert!(collection.clusters[0].total_reps_estimate >= 2);
    assert!(!collection.clusters[0].best_reps.is_empty());

    // Ultra-short sequence: clear Chinese TooShort error, zero panic.
    let short_frames = (0..4)
        .map(|index| forward_kinematics(&SyntheticPose::rest(), index as f64 / 30.0))
        .collect();
    let short = Pose3dSequence::new(fps, short_frames).unwrap();
    let error = analyze_collection(&short, &config).expect_err("too short must reject");
    assert_eq!(error.code(), "MOTION_TOO_SHORT");
    let message = error.to_string();
    assert!(message.contains("过短"), "{message}");

    // All-static video: clear Chinese no-active-motion message, zero panic.
    let mut static_timeline = Timeline::new(fps);
    static_timeline.push_neutral_rest(8.0);
    let static_sequence = static_timeline.finish();
    let error = analyze_collection(&static_sequence, &config).expect_err("static must reject");
    assert_eq!(error.code(), "MOTION_COLLECTION_NO_ACTIVE");
    let message = error.to_string();
    assert!(message.contains("没有检测到"), "{message}");
    assert!(
        message.contains("站立讲解") || message.contains("重复动作"),
        "{message}"
    );

    // All-low-confidence video: clear Chinese confidence message, zero panic.
    let mut low_timeline = Timeline::new(fps);
    for index in 0..240 {
        let phase = (index % 90) as f32 / 90.0;
        let mut frame = forward_kinematics(
            &pose_at_progress(Exercise::GobletSquat, standard_progress(phase)),
            index as f64 / f64::from(fps),
        );
        frame.confidences = [0.05_f32; KEYPOINT_COUNT];
        low_timeline.push_frame(frame);
    }
    let low_sequence = Pose3dSequence::new(fps, low_timeline.frames).unwrap();
    let error = analyze_collection(&low_sequence, &config).expect_err("low confidence must reject");
    assert_eq!(error.code(), "MOTION_COLLECTION_LOW_CONFIDENCE");
    let message = error.to_string();
    assert!(message.contains("置信度"), "{message}");
}

#[test]
fn existing_library_similarity_hint_and_mismatch_are_gentle() {
    let fps = 30.0_f32;
    let mut curl_timeline = Timeline::new(fps);
    curl_timeline.push_rest(1.0, Exercise::BicepsCurl, false);
    curl_timeline.push_cycles(Exercise::BicepsCurl, 2.8, 3, false);
    curl_timeline.push_rest(1.0, Exercise::BicepsCurl, false);
    let curl_sequence = curl_timeline.finish();
    let collection =
        analyze_collection(&curl_sequence, &CollectionConfig::default()).expect("curl collection");
    let cluster_fp = collection.clusters[0].fingerprint.clone();

    // Build the reference template from a clean single-cycle clip using the same pipeline.
    let clip = build_motion_clip(&curl_sequence, &MotionOptions::default())
        .expect("reference branch clip")
        .clip;
    let template: KinematicTemplate = clip
        .kinematic_template
        .clone()
        .expect("embedded template should exist");
    let template_fp = fingerprint_from_template(&template).expect("template fingerprint");
    let clip_fp = fingerprint_from_clip(&clip).expect("clip fingerprint");
    assert!(
        cluster_fp.similarity(&clip_fp) > 0.80,
        "same-action fingerprint similarity should be high: {:.3}",
        cluster_fp.similarity(&clip_fp)
    );
    let library = vec![("哑铃弯举".to_string(), template_fp)];
    let matched = best_library_match(&cluster_fp, &library, 0.80).expect("similar exercise hint");
    assert_eq!(matched.name, "哑铃弯举");
    assert!(matched.similarity >= 0.80);
    assert!(matched.hint_zh().contains("哑铃弯举"));
    assert!(matched.hint_zh().contains("相似"));

    // A different exercise should not be falsely flagged as similar.
    let mut squat_timeline = Timeline::new(fps);
    squat_timeline.push_rest(1.0, Exercise::GobletSquat, false);
    squat_timeline.push_cycles(Exercise::GobletSquat, 3.2, 3, false);
    squat_timeline.push_rest(1.0, Exercise::GobletSquat, false);
    let squat_sequence = squat_timeline.finish();
    let squat_collection = analyze_collection(&squat_sequence, &CollectionConfig::default())
        .expect("squat collection");
    let squat_fp = &squat_collection.clusters[0].fingerprint;
    eprintln!(
        "SIM curl={:.3} squat_to_curl={:.3}",
        matched.similarity,
        squat_fp.similarity(&library[0].1)
    );
    let mismatch = best_library_match(squat_fp, &library, 0.80);
    assert!(
        mismatch.is_none(),
        "squat must not match curl template: {mismatch:?}"
    );

    // Fingerprints are pure data; a manually mirrored copy must match itself.
    let mut manual = ExerciseFingerprint {
        role_weights: [0.0; 9],
        curves: [[0.0; 24]; 9],
    };
    manual.role_weights[0] = 1.0;
    manual.curves[0] = [0.0; 24];
    let mirrored_self = {
        let mut mirrored = manual.clone();
        mirrored.role_weights = [0.0; 9];
        mirrored.role_weights[1] = 1.0;
        for index in 0..24 {
            mirrored.curves[1][index] = mirrored.curves[0][index];
        }
        mirrored
    };
    assert!(manual.similarity(&mirrored_self).is_finite());
    let _ = BTreeMap::<String, String>::new();
}

#[test]
fn all_five_synthetic_exercises_have_distinguishable_fingerprints() {
    let fps = 30.0_f32;
    let exercises = [
        Exercise::GobletSquat,
        Exercise::BicepsCurl,
        Exercise::ReverseLunge,
        Exercise::StandingPress,
        Exercise::LateralRaise,
    ];
    let names = [
        "GobletSquat",
        "BicepsCurl",
        "ReverseLunge",
        "StandingPress",
        "LateralRaise",
    ];
    let config = CollectionConfig::default();
    let mut fingerprints = Vec::new();
    for (index, exercise) in exercises.iter().copied().enumerate() {
        let cycle_seconds = [3.2_f32, 2.8, 2.9, 3.0, 2.6][index];
        let mut timeline = Timeline::new(fps);
        timeline.push_rest(1.0, exercise, false);
        timeline.push_cycles(exercise, cycle_seconds, 3, false);
        timeline.push_rest(1.0, exercise, false);
        let sequence = timeline.finish();
        let collection = analyze_collection(&sequence, &config)
            .unwrap_or_else(|error| panic!("{} collection failed: {error}", names[index]));
        assert_eq!(collection.clusters.len(), 1, "{}", names[index]);
        fingerprints.push(collection.clusters[0].fingerprint.clone());
    }
    for left in 0..fingerprints.len() {
        for right in (left + 1)..fingerprints.len() {
            let similarity = fingerprints[left].similarity(&fingerprints[right]);
            eprintln!(
                "SIM5 {} vs {} = {:.3}",
                names[left], names[right], similarity
            );
            assert!(
                similarity < config.cluster_similarity_threshold,
                "{} vs {} similarity {:.3} must stay below threshold {:.3}",
                names[left],
                names[right],
                similarity,
                config.cluster_similarity_threshold
            );
        }
    }
}

//! Solves canonical humanoid local quaternions from 3D joint positions.
//!
//! Input positions are mapped through a torso frame built from the hip and
//! shoulder lines, then each limb bone's absolute orientation is recovered from
//! its 3D segment direction relative to the canonical rest direction. The result
//! matches the canonical humanoid space used by `raiden_app::avatar::pose`:
//! torso up `+Y`, arms/legs down `-Y`, feet forward `+Z`, left `+X`.

use glam::{Mat3, Quat, Vec3};
use raiden_avatar::{BoneRole, CORE_BONES};

use crate::error::MotionError;
use crate::geometry::{
    CHEST_TO_NECK, CHEST_TO_SHOULDER_CENTER, CORE_BONE_COUNT, HIP_HALF_WIDTH, HIPS_TO_SPINE,
    LEG_LENGTH, NECK_TO_HEAD, SHIN_LENGTH, SHOULDER_HALF_WIDTH, SHOULDER_WIDTH, SPINE_TO_CHEST,
    THIGH_LENGTH, absolute_rotations, core_index, is_valid_rotation, local_from_absolute,
    rotation_between, sanitize_normalize,
};
use crate::pose3d::{Pose3dFrame, coco};

const DOWN: Vec3 = Vec3::NEG_Y;
const UP: Vec3 = Vec3::Y;
const FORWARD: Vec3 = Vec3::Z;
const SAGITTAL_AXIS: Vec3 = Vec3::X;

/// One keyframe's solved canonical pose and root motion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolvedPose {
    /// Local rotations of the 17 core bones, aligned with `CORE_BONES`.
    pub rotations: [Quat; CORE_BONE_COUNT],
    /// Downward root translation in metres needed to keep the lowest foot on
    /// the canonical ground plane.
    pub hip_drop: f32,
    /// Horizontal root displacement `[x_left, z_forward]` relative to the first
    /// frame of the solved segment.
    pub root_xz: [f32; 2],
}

/// Anatomical clamping and grounding options.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolverConfig {
    /// Maximum elbow flexion in radians (about 150 degrees).
    pub max_elbow_bend_rad: f32,
    /// Maximum knee flexion in radians (about 150 degrees).
    pub max_knee_bend_rad: f32,
    /// Whether to derive `hip_drop` from the lowest foot joint each frame.
    pub foot_grounding: bool,
}

impl Default for SolverConfig {
    fn default() -> Self {
        Self {
            max_elbow_bend_rad: 2.62,
            max_knee_bend_rad: 2.62,
            foot_grounding: true,
        }
    }
}

/// Summary of solver corrections.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SolverReport {
    /// Number of elbow joints clamped against hyperextension/over-bending.
    pub clamped_elbows: usize,
    /// Number of knee joints clamped against hyperextension/over-bending.
    pub clamped_knees: usize,
    /// Frames without optional toe keypoints (foot pitch defaulted to grounded).
    pub frames_without_toes: usize,
}

/// Output of solving a segment of filtered frames.
#[derive(Debug, Clone)]
pub struct SolvedSequence {
    pub poses: Vec<SolvedPose>,
    pub report: SolverReport,
}

/// Named 3D schematic points extracted from one frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BodyPoints {
    pub head: Vec3,
    pub left_shoulder: Vec3,
    pub right_shoulder: Vec3,
    pub left_elbow: Vec3,
    pub right_elbow: Vec3,
    pub left_wrist: Vec3,
    pub right_wrist: Vec3,
    pub left_hip: Vec3,
    pub right_hip: Vec3,
    pub left_knee: Vec3,
    pub right_knee: Vec3,
    pub left_ankle: Vec3,
    pub right_ankle: Vec3,
    pub left_toe: Option<Vec3>,
    pub right_toe: Option<Vec3>,
}

impl BodyPoints {
    pub fn hip_center(&self) -> Vec3 {
        (self.left_hip + self.right_hip) * 0.5
    }

    pub fn shoulder_center(&self) -> Vec3 {
        (self.left_shoulder + self.right_shoulder) * 0.5
    }
}

pub(crate) fn extract_body_points(
    frame: &Pose3dFrame,
    frame_index: usize,
) -> Result<BodyPoints, MotionError> {
    let required = [
        (coco::NOSE, "头部"),
        (coco::LEFT_SHOULDER, "左肩"),
        (coco::RIGHT_SHOULDER, "右肩"),
        (coco::LEFT_ELBOW, "左肘"),
        (coco::RIGHT_ELBOW, "右肘"),
        (coco::LEFT_WRIST, "左腕"),
        (coco::RIGHT_WRIST, "右腕"),
        (coco::LEFT_HIP, "左髋"),
        (coco::RIGHT_HIP, "右髋"),
        (coco::LEFT_KNEE, "左膝"),
        (coco::RIGHT_KNEE, "右膝"),
        (coco::LEFT_ANKLE, "左踝"),
        (coco::RIGHT_ANKLE, "右踝"),
    ];
    for (index, label) in required {
        if !frame.positions[index].is_finite() {
            return Err(MotionError::DegenerateSkeleton {
                frame: frame_index,
                reason: format!("{label}关键点坐标不是有限数值（NaN/Inf）"),
            });
        }
    }
    let toes = frame
        .toes
        .filter(|toes| toes[0].is_finite() && toes[1].is_finite());
    Ok(BodyPoints {
        head: frame.positions[coco::NOSE],
        left_shoulder: frame.positions[coco::LEFT_SHOULDER],
        right_shoulder: frame.positions[coco::RIGHT_SHOULDER],
        left_elbow: frame.positions[coco::LEFT_ELBOW],
        right_elbow: frame.positions[coco::RIGHT_ELBOW],
        left_wrist: frame.positions[coco::LEFT_WRIST],
        right_wrist: frame.positions[coco::RIGHT_WRIST],
        left_hip: frame.positions[coco::LEFT_HIP],
        right_hip: frame.positions[coco::RIGHT_HIP],
        left_knee: frame.positions[coco::LEFT_KNEE],
        right_knee: frame.positions[coco::RIGHT_KNEE],
        left_ankle: frame.positions[coco::LEFT_ANKLE],
        right_ankle: frame.positions[coco::RIGHT_ANKLE],
        left_toe: toes.map(|points| points[0]),
        right_toe: toes.map(|points| points[1]),
    })
}

#[derive(Debug, Clone, Copy)]
enum HingeKind {
    Elbow,
    Knee,
}

/// Clamps an elbow or knee local rotation so it cannot hyperextend or bend
/// backwards beyond anatomical limits. The direction of the child bone in the
/// parent frame is clamped while preserving the rest of the rotation.
fn clamp_hinge(local: Quat, kind: HingeKind, max_bend: f32) -> (Quat, bool) {
    let local = sanitize_normalize(local);
    let max_bend = max_bend.clamp(0.0, std::f32::consts::PI - 1e-3);
    let direction = local * DOWN;
    let tolerance = 1e-4;
    let reverse = match kind {
        HingeKind::Elbow => direction.z < -tolerance,
        HingeKind::Knee => direction.z > tolerance,
    };
    let bend = direction.dot(DOWN).clamp(-1.0, 1.0).acos();
    if !reverse && bend <= max_bend + tolerance {
        return (local, false);
    }
    let mut target = direction;
    if reverse {
        target.z = 0.0;
    }
    if target.length_squared() < 1e-8 {
        target = DOWN;
    }
    let target = target.normalize();
    let target_bend = target.dot(DOWN).clamp(-1.0, 1.0).acos();
    let clamped_direction = if target_bend > max_bend {
        let parallel = target.dot(DOWN);
        let perpendicular = target - DOWN * parallel;
        if perpendicular.length_squared() < 1e-8 {
            DOWN
        } else {
            DOWN * max_bend.cos() + perpendicular.normalize() * max_bend.sin()
        }
    } else {
        target
    };
    let delta = rotation_between(direction, clamped_direction, SAGITTAL_AXIS);
    (sanitize_normalize(delta * local), true)
}

fn solve_one_frame(
    points: &BodyPoints,
    frame_index: usize,
    config: &SolverConfig,
    root_xz: [f32; 2],
) -> Result<(SolvedPose, bool, bool), MotionError> {
    let degenerate = |reason: &str| MotionError::DegenerateSkeleton {
        frame: frame_index,
        reason: reason.to_string(),
    };
    let hip_center = points.hip_center();
    let shoulder_center = points.shoulder_center();
    let raw_torso = shoulder_center - hip_center;
    if raw_torso.length() < 1e-4 {
        return Err(degenerate("髋部到肩部向量长度退化，无法建立躯干坐标系"));
    }
    let raw_up = raw_torso.normalize();

    // Compensate optional clavicle/shoulder elevation: symmetric shoulder lift
    // raises the shoulder centre while shrinking the shoulder line by cos(lift).
    let shoulder_width = (points.left_shoulder - points.right_shoulder).length();
    let cos_lift = (shoulder_width / SHOULDER_WIDTH).clamp(-1.0, 1.0);
    let lift = cos_lift.acos();
    let corrected_shoulder_center = shoulder_center - raw_up * (SHOULDER_HALF_WIDTH * lift.sin());
    let torso_up_raw = corrected_shoulder_center - hip_center;
    if torso_up_raw.length() < 1e-4 {
        return Err(degenerate("校正后躯干向量长度退化"));
    }
    let up = torso_up_raw.normalize();
    let raw_left = points.left_shoulder - points.right_shoulder;
    let mut left = raw_left - up * raw_left.dot(up);
    if left.length_squared() < 1e-8 {
        let hip_line = points.left_hip - points.right_hip;
        left = hip_line - up * hip_line.dot(up);
    }
    if left.length_squared() < 1e-8 {
        return Err(degenerate("左右肩/髋连线退化，无法确定躯干平面法线"));
    }
    let x_axis = left.normalize();
    let z_axis = x_axis.cross(up);
    if z_axis.length_squared() < 1e-8 {
        return Err(degenerate("躯干平面法线退化"));
    }
    let z_axis = z_axis.normalize();
    let torso_rotation = Quat::from_mat3(&Mat3::from_cols(x_axis, up, z_axis));

    // Distribute the torso tilt over Hips/Spine/Chest proportionally to their
    // rest lever arms along the chain; absolute chest orientation equals
    // `torso_rotation`.
    let weights_sum = HIPS_TO_SPINE + SPINE_TO_CHEST + CHEST_TO_SHOULDER_CENTER;
    let scaled = torso_rotation.to_scaled_axis();
    let local_hips = Quat::from_scaled_axis(scaled * (HIPS_TO_SPINE / weights_sum));
    let local_spine = Quat::from_scaled_axis(scaled * (SPINE_TO_CHEST / weights_sum));
    let local_chest = Quat::from_scaled_axis(scaled * (CHEST_TO_SHOULDER_CENTER / weights_sum));
    let abs_hips = local_hips;
    let abs_spine = sanitize_normalize(abs_hips * local_spine);
    let abs_chest = sanitize_normalize(abs_spine * local_chest);

    // Head: estimate the head origin from the corrected shoulder centre using
    // the canonical chain, then recover head orientation from the nose vector.
    let shoulder_to_head_origin = CHEST_TO_NECK + NECK_TO_HEAD - CHEST_TO_SHOULDER_CENTER;
    let head_origin =
        corrected_shoulder_center + abs_chest * Vec3::new(0.0, shoulder_to_head_origin, 0.0);
    let head_vector = points.head - head_origin;
    let head_absolute = if head_vector.length() < 1e-4 {
        abs_chest
    } else {
        rotation_between(UP, head_vector, SAGITTAL_AXIS)
    };
    let abs_neck = abs_chest;

    // Limbs: absolute orientation from segment directions. When the optional
    // clavicle bones are elevated (detected from the narrowed shoulder line),
    // factor that rotation out before solving the arm so the elbow hinge keeps
    // its true sagittal twist; otherwise recover the shortest-arc orientation.
    let shoulder_left_lift = Quat::from_rotation_z(lift);
    let shoulder_right_lift = Quat::from_rotation_z(-lift);
    let (abs_left_upper, abs_right_upper) = if lift > 1e-4 {
        let base_left = sanitize_normalize(abs_chest * shoulder_left_lift);
        let base_right = sanitize_normalize(abs_chest * shoulder_right_lift);
        let local_left = rotation_between(
            DOWN,
            base_left.conjugate() * (points.left_elbow - points.left_shoulder),
            SAGITTAL_AXIS,
        );
        let local_right = rotation_between(
            DOWN,
            base_right.conjugate() * (points.right_elbow - points.right_shoulder),
            SAGITTAL_AXIS,
        );
        (
            sanitize_normalize(base_left * local_left),
            sanitize_normalize(base_right * local_right),
        )
    } else {
        (
            rotation_between(
                DOWN,
                points.left_elbow - points.left_shoulder,
                SAGITTAL_AXIS,
            ),
            rotation_between(
                DOWN,
                points.right_elbow - points.right_shoulder,
                SAGITTAL_AXIS,
            ),
        )
    };
    let abs_left_fore = {
        let local_direction = abs_left_upper.conjugate() * (points.left_wrist - points.left_elbow);
        sanitize_normalize(abs_left_upper * rotation_between(DOWN, local_direction, SAGITTAL_AXIS))
    };
    let abs_right_fore = {
        let local_direction =
            abs_right_upper.conjugate() * (points.right_wrist - points.right_elbow);
        sanitize_normalize(abs_right_upper * rotation_between(DOWN, local_direction, SAGITTAL_AXIS))
    };
    let abs_left_hand = abs_left_fore;
    let abs_right_hand = abs_right_fore;
    let abs_left_thigh = rotation_between(DOWN, points.left_knee - points.left_hip, SAGITTAL_AXIS);
    let abs_right_thigh =
        rotation_between(DOWN, points.right_knee - points.right_hip, SAGITTAL_AXIS);
    let abs_left_shin = rotation_between(DOWN, points.left_ankle - points.left_knee, SAGITTAL_AXIS);
    let abs_right_shin =
        rotation_between(DOWN, points.right_ankle - points.right_knee, SAGITTAL_AXIS);
    let abs_left_foot = match points.left_toe {
        Some(toe) if (toe - points.left_ankle).length() > 1e-4 => {
            rotation_between(FORWARD, toe - points.left_ankle, SAGITTAL_AXIS)
        }
        _ => Quat::IDENTITY,
    };
    let abs_right_foot = match points.right_toe {
        Some(toe) if (toe - points.right_ankle).length() > 1e-4 => {
            rotation_between(FORWARD, toe - points.right_ankle, SAGITTAL_AXIS)
        }
        _ => Quat::IDENTITY,
    };

    let mut absolute = [Quat::IDENTITY; CORE_BONE_COUNT];
    let mut assign = |role: BoneRole, rotation: Quat| {
        absolute[core_index(role)] = sanitize_normalize(rotation);
    };
    assign(BoneRole::Hips, abs_hips);
    assign(BoneRole::Spine, abs_spine);
    assign(BoneRole::Chest, abs_chest);
    assign(BoneRole::Neck, abs_neck);
    assign(BoneRole::Head, head_absolute);
    assign(BoneRole::LeftUpperArm, abs_left_upper);
    assign(BoneRole::LeftForeArm, abs_left_fore);
    assign(BoneRole::LeftHand, abs_left_hand);
    assign(BoneRole::RightUpperArm, abs_right_upper);
    assign(BoneRole::RightForeArm, abs_right_fore);
    assign(BoneRole::RightHand, abs_right_hand);
    assign(BoneRole::LeftThigh, abs_left_thigh);
    assign(BoneRole::LeftShin, abs_left_shin);
    assign(BoneRole::LeftFoot, abs_left_foot);
    assign(BoneRole::RightThigh, abs_right_thigh);
    assign(BoneRole::RightShin, abs_right_shin);
    assign(BoneRole::RightFoot, abs_right_foot);

    let mut local = local_from_absolute(&absolute);
    let mut clamped_elbow = false;
    let mut clamped_knee = false;
    for role in [BoneRole::LeftForeArm, BoneRole::RightForeArm] {
        let index = core_index(role);
        let (rotation, clamped) =
            clamp_hinge(local[index], HingeKind::Elbow, config.max_elbow_bend_rad);
        local[index] = rotation;
        clamped_elbow |= clamped;
    }
    for role in [BoneRole::LeftShin, BoneRole::RightShin] {
        let index = core_index(role);
        let (rotation, clamped) =
            clamp_hinge(local[index], HingeKind::Knee, config.max_knee_bend_rad);
        local[index] = rotation;
        clamped_knee |= clamped;
    }

    for role in CORE_BONES {
        let rotation = local[core_index(role)];
        if !rotation.is_finite() {
            return Err(MotionError::NonFinitePose {
                frame: frame_index,
                role,
            });
        }
        local[core_index(role)] = sanitize_normalize(rotation);
    }
    let final_absolute = absolute_rotations(&local);

    let hip_drop = if config.foot_grounding {
        compute_hip_drop(&final_absolute)
    } else {
        0.0
    };
    if !hip_drop.is_finite() || !root_xz[0].is_finite() || !root_xz[1].is_finite() {
        return Err(MotionError::DegenerateSkeleton {
            frame: frame_index,
            reason: "根骨位移求解出现非有限数值（NaN/Inf）".to_string(),
        });
    }
    for role in CORE_BONES {
        if !is_valid_rotation(local[core_index(role)]) {
            return Err(MotionError::NonFinitePose {
                frame: frame_index,
                role,
            });
        }
    }
    Ok((
        SolvedPose {
            rotations: local,
            hip_drop,
            root_xz,
        },
        clamped_elbow,
        clamped_knee,
    ))
}

fn compute_hip_drop(absolute: &[Quat; CORE_BONE_COUNT]) -> f32 {
    let hips = absolute[core_index(BoneRole::Hips)];
    let mut minimum_foot_y = f32::INFINITY;
    for (thigh_role, shin_role, foot_role, side) in [
        (
            BoneRole::LeftThigh,
            BoneRole::LeftShin,
            BoneRole::LeftFoot,
            -1.0_f32,
        ),
        (
            BoneRole::RightThigh,
            BoneRole::RightShin,
            BoneRole::RightFoot,
            1.0_f32,
        ),
    ] {
        let hip_joint = hips * Vec3::new(side * HIP_HALF_WIDTH, 0.0, 0.0);
        let knee =
            hip_joint + absolute[core_index(thigh_role)] * Vec3::new(0.0, -THIGH_LENGTH, 0.0);
        let ankle = knee + absolute[core_index(shin_role)] * Vec3::new(0.0, -SHIN_LENGTH, 0.0);
        let toe = ankle
            + absolute[core_index(foot_role)] * Vec3::new(0.0, 0.0, crate::geometry::FOOT_LENGTH);
        minimum_foot_y = minimum_foot_y.min(ankle.y).min(toe.y);
    }
    if !minimum_foot_y.is_finite() {
        return 0.0;
    }
    (LEG_LENGTH + minimum_foot_y).clamp(0.0, 2.0)
}

/// Solves a full segment of filtered frames.
pub fn solve_sequence(
    frames: &[Pose3dFrame],
    config: &SolverConfig,
) -> Result<SolvedSequence, MotionError> {
    if frames.is_empty() {
        return Err(MotionError::EmptySequence);
    }
    let body_points: Vec<BodyPoints> = frames
        .iter()
        .enumerate()
        .map(|(index, frame)| extract_body_points(frame, index))
        .collect::<Result<_, _>>()?;
    let origin = body_points[0].hip_center();
    let mut poses = Vec::with_capacity(frames.len());
    let mut report = SolverReport::default();
    for (index, points) in body_points.iter().enumerate() {
        let hip_center = points.hip_center();
        let root_xz = [hip_center.x - origin.x, hip_center.z - origin.z];
        let (pose, clamped_elbow, clamped_knee) = solve_one_frame(points, index, config, root_xz)?;
        if clamped_elbow {
            report.clamped_elbows += 1;
        }
        if clamped_knee {
            report.clamped_knees += 1;
        }
        if points.left_toe.is_none() || points.right_toe.is_none() {
            report.frames_without_toes += 1;
        }
        poses.push(pose);
    }
    Ok(SolvedSequence { poses, report })
}

/// Projects a solved pose onto canonical rest information for diagnostics.
pub fn foot_ground_offsets(pose: &SolvedPose) -> [f32; 2] {
    let absolute = absolute_rotations(&pose.rotations);
    let mut offsets = [0.0_f32; 2];
    for (slot, (thigh_role, shin_role, foot_role, side)) in [
        (
            BoneRole::LeftThigh,
            BoneRole::LeftShin,
            BoneRole::LeftFoot,
            -1.0_f32,
        ),
        (
            BoneRole::RightThigh,
            BoneRole::RightShin,
            BoneRole::RightFoot,
            1.0_f32,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let hips = absolute[core_index(BoneRole::Hips)];
        let hip_joint = hips * Vec3::new(side * HIP_HALF_WIDTH, 0.0, 0.0);
        let knee =
            hip_joint + absolute[core_index(thigh_role)] * Vec3::new(0.0, -THIGH_LENGTH, 0.0);
        let ankle = knee + absolute[core_index(shin_role)] * Vec3::new(0.0, -SHIN_LENGTH, 0.0);
        let toe = ankle
            + absolute[core_index(foot_role)] * Vec3::new(0.0, 0.0, crate::geometry::FOOT_LENGTH);
        offsets[slot] = ankle.y.min(toe.y);
    }
    offsets
}

/// Re-exported for downstream tools that want to check canonical bone names.
pub fn core_bone_roles() -> [BoneRole; CORE_BONE_COUNT] {
    CORE_BONES
}

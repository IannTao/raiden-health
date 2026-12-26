//! Shared canonical humanoid rest skeleton and core-bone hierarchy.
//!
//! The axes and bone directions match `raiden_app::avatar::pose` exactly:
//! `+X` subject-left, `+Y` up, `+Z` forward. Torso bones, upper arms, forearms,
//! thighs and shins point along `-Y` (torso bones point along `+Y`), while
//! feet point along `+Z`. `raiden-motion` stores only the 17 core bones, so the
//! optional shoulder/clavicle bones are treated as identity parents.

use glam::{Quat, Vec3};
use raiden_avatar::{BoneRole, CORE_BONES};

/// Number of core canonical bones stored in clips.
pub const CORE_BONE_COUNT: usize = CORE_BONES.len();

/// Rest height of the hips origin above the ground plane, in metres.
pub const REST_HIP_HEIGHT: f32 = 0.88;
/// Thigh rest length (hip joint to knee), in metres.
pub const THIGH_LENGTH: f32 = 0.40;
/// Shin rest length (knee to ankle), in metres.
pub const SHIN_LENGTH: f32 = 0.40;
/// Combined straight-leg length (hip joint to ankle).
pub const LEG_LENGTH: f32 = THIGH_LENGTH + SHIN_LENGTH;
/// Rest height of the foot keypoints (ankles/toes) above the ground.
pub const REST_FOOT_HEIGHT: f32 = REST_HIP_HEIGHT - LEG_LENGTH;
/// Lateral offset of each hip joint from the hips origin.
pub const HIP_HALF_WIDTH: f32 = 0.10;
/// Rest distance from ankles to toe points along the foot bone.
pub const FOOT_LENGTH: f32 = 0.14;
/// Offset from hips origin to spine origin along `+Y`.
pub const HIPS_TO_SPINE: f32 = 0.12;
/// Offset from spine origin to chest origin along `+Y`.
pub const SPINE_TO_CHEST: f32 = 0.16;
/// Rest vertical offset of the shoulder centre above the chest origin.
pub const CHEST_TO_SHOULDER_CENTER: f32 = 0.10;
/// Offset from chest origin to neck origin along `+Y`.
pub const CHEST_TO_NECK: f32 = 0.14;
/// Offset from neck origin to head origin along `+Y`.
pub const NECK_TO_HEAD: f32 = 0.08;
/// Rest offset from head origin to the nose/head keypoint along `+Y`.
pub const HEAD_TO_NOSE: f32 = 0.22;
/// Half-distance between the left and right shoulder joints at rest.
pub const SHOULDER_HALF_WIDTH: f32 = 0.18;
/// Full shoulder width at rest (used to estimate clavicle elevation).
pub const SHOULDER_WIDTH: f32 = SHOULDER_HALF_WIDTH * 2.0;
/// Upper-arm length (shoulder joint to elbow).
pub const UPPER_ARM_LENGTH: f32 = 0.28;
/// Forearm length (elbow to wrist).
pub const FOREARM_LENGTH: f32 = 0.25;

/// Canonical rest direction of a core bone in canonical world space.
pub fn rest_direction(role: BoneRole) -> Vec3 {
    match role {
        BoneRole::Hips | BoneRole::Spine | BoneRole::Chest | BoneRole::Neck | BoneRole::Head => {
            Vec3::Y
        }
        BoneRole::LeftFoot | BoneRole::RightFoot => Vec3::Z,
        BoneRole::LeftUpperArm
        | BoneRole::LeftForeArm
        | BoneRole::LeftHand
        | BoneRole::RightUpperArm
        | BoneRole::RightForeArm
        | BoneRole::RightHand
        | BoneRole::LeftThigh
        | BoneRole::LeftShin
        | BoneRole::RightThigh
        | BoneRole::RightShin => Vec3::NEG_Y,
        _ => Vec3::ZERO,
    }
}

/// Effective parent of a core bone inside the 17-bone clip hierarchy.
///
/// Shoulder/clavicle bones are optional and not stored in clips, so the upper
/// arms are parented directly to the chest.
pub const fn core_parent(role: BoneRole) -> Option<BoneRole> {
    match role {
        BoneRole::Hips => None,
        BoneRole::Spine => Some(BoneRole::Hips),
        BoneRole::Chest => Some(BoneRole::Spine),
        BoneRole::Neck => Some(BoneRole::Chest),
        BoneRole::Head => Some(BoneRole::Neck),
        BoneRole::LeftUpperArm | BoneRole::RightUpperArm => Some(BoneRole::Chest),
        BoneRole::LeftForeArm => Some(BoneRole::LeftUpperArm),
        BoneRole::LeftHand => Some(BoneRole::LeftForeArm),
        BoneRole::RightForeArm => Some(BoneRole::RightUpperArm),
        BoneRole::RightHand => Some(BoneRole::RightForeArm),
        BoneRole::LeftThigh | BoneRole::RightThigh => Some(BoneRole::Hips),
        BoneRole::LeftShin => Some(BoneRole::LeftThigh),
        BoneRole::LeftFoot => Some(BoneRole::LeftShin),
        BoneRole::RightShin => Some(BoneRole::RightThigh),
        BoneRole::RightFoot => Some(BoneRole::RightShin),
        _ => None,
    }
}

/// Slot of a core role in the fixed 17-bone arrays.
///
/// Panics only if called with a non-core role, which is a programming error.
pub const fn core_index(role: BoneRole) -> usize {
    let mut index = 0;
    while index < CORE_BONES.len() {
        if CORE_BONES[index] as u8 == role as u8 {
            return index;
        }
        index += 1;
    }
    panic!("role is not one of the 17 canonical core bones")
}

/// Count of core roles a function iterates over.
pub const fn core_roles() -> [BoneRole; CORE_BONE_COUNT] {
    CORE_BONES
}

/// Computes absolute canonical rotations from local core rotations.
pub fn absolute_rotations(local: &[Quat; CORE_BONE_COUNT]) -> [Quat; CORE_BONE_COUNT] {
    let mut absolute = [Quat::IDENTITY; CORE_BONE_COUNT];
    for role in CORE_BONES {
        let index = core_index(role);
        let parent = core_parent(role).map(|parent_role| absolute[core_index(parent_role)]);
        let local = sanitize_normalize(local[index]);
        absolute[index] = match parent {
            Some(parent_rotation) => sanitize_normalize(parent_rotation * local),
            None => local,
        };
    }
    absolute
}

/// Converts absolute core rotations back to local rotations.
pub fn local_from_absolute(absolute: &[Quat; CORE_BONE_COUNT]) -> [Quat; CORE_BONE_COUNT] {
    let mut local = [Quat::IDENTITY; CORE_BONE_COUNT];
    for role in CORE_BONES {
        let index = core_index(role);
        let target = sanitize_normalize(absolute[index]);
        local[index] = match core_parent(role) {
            Some(parent_role) => {
                let parent = sanitize_normalize(absolute[core_index(parent_role)]);
                sanitize_normalize(parent.conjugate() * target)
            }
            None => target,
        };
    }
    local
}

/// Returns a finite unit quaternion, falling back to identity.
pub fn sanitize_normalize(rotation: Quat) -> Quat {
    if rotation.is_finite() && rotation.length_squared() > 1e-12 {
        rotation.normalize()
    } else {
        Quat::IDENTITY
    }
}

/// Whether a quaternion is finite and unit length within tolerance.
pub fn is_valid_rotation(rotation: Quat) -> bool {
    rotation.is_finite() && (rotation.length_squared() - 1.0).abs() < 1e-3
}

/// Spherical interpolation between two unit quaternions, taking the shortest
/// arc and never producing NaN.
pub fn slerp(a: Quat, b: Quat, t: f32) -> Quat {
    let a = sanitize_normalize(a);
    let mut b = sanitize_normalize(b);
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut dot = a.dot(b);
    if dot < 0.0 {
        b = -b;
        dot = -dot;
    }
    if dot > 0.9995 {
        let result = Quat::from_xyzw(
            a.x + (b.x - a.x) * t,
            a.y + (b.y - a.y) * t,
            a.z + (b.z - a.z) * t,
            a.w + (b.w - a.w) * t,
        );
        return sanitize_normalize(result);
    }
    let dot = dot.clamp(-1.0, 1.0);
    let theta = dot.acos();
    let sin_theta = theta.sin();
    if sin_theta.abs() < 1e-8 {
        return a;
    }
    let weight_a = ((1.0 - t) * theta).sin() / sin_theta;
    let weight_b = (t * theta).sin() / sin_theta;
    sanitize_normalize(Quat::from_xyzw(
        a.x * weight_a + b.x * weight_b,
        a.y * weight_a + b.y * weight_b,
        a.z * weight_a + b.z * weight_b,
        a.w * weight_a + b.w * weight_b,
    ))
}

/// Angular difference between two rotations in radians, invariant to sign.
pub fn rotation_angle_between(a: Quat, b: Quat) -> f32 {
    let a = sanitize_normalize(a);
    let b = sanitize_normalize(b);
    let dot = a.dot(b).abs().clamp(-1.0, 1.0);
    2.0 * dot.acos().min(std::f32::consts::PI)
}

/// Shortest-arc rotation taking `from` onto `to`. When the vectors are
/// antiparallel the supplied canonical axis is used to avoid an arbitrary twist.
pub fn rotation_between(from: Vec3, to: Vec3, canonical_axis: Vec3) -> Quat {
    if from.length_squared() < 1e-12 || to.length_squared() < 1e-12 {
        return Quat::IDENTITY;
    }
    let from = from.normalize();
    let to = to.normalize();
    let dot = from.dot(to).clamp(-1.0, 1.0);
    if dot > 1.0 - 1e-6 {
        Quat::IDENTITY
    } else if dot < -1.0 + 1e-6 {
        Quat::from_axis_angle(canonical_axis.normalize(), std::f32::consts::PI)
    } else {
        let axis = from.cross(to);
        if axis.length_squared() < 1e-12 {
            Quat::IDENTITY
        } else {
            Quat::from_axis_angle(axis.normalize(), dot.acos())
        }
    }
}

/// Mirrors a local canonical rotation across the sagittal (YZ) plane.
///
/// For quaternion `(x, y, z, w)` this reflects the rotation axis, flipping
/// `y`/`z`; left/right roles are then swapped separately.
pub fn mirror_rotation(rotation: Quat) -> Quat {
    let rotation = sanitize_normalize(rotation);
    sanitize_normalize(Quat::from_xyzw(
        rotation.x,
        -rotation.y,
        -rotation.z,
        rotation.w,
    ))
}

/// Swaps left and right core roles; centre bones stay the same.
pub const fn mirror_role(role: BoneRole) -> BoneRole {
    match role {
        BoneRole::LeftUpperArm => BoneRole::RightUpperArm,
        BoneRole::RightUpperArm => BoneRole::LeftUpperArm,
        BoneRole::LeftForeArm => BoneRole::RightForeArm,
        BoneRole::RightForeArm => BoneRole::LeftForeArm,
        BoneRole::LeftHand => BoneRole::RightHand,
        BoneRole::RightHand => BoneRole::LeftHand,
        BoneRole::LeftThigh => BoneRole::RightThigh,
        BoneRole::RightThigh => BoneRole::LeftThigh,
        BoneRole::LeftShin => BoneRole::RightShin,
        BoneRole::RightShin => BoneRole::LeftShin,
        BoneRole::LeftFoot => BoneRole::RightFoot,
        BoneRole::RightFoot => BoneRole::LeftFoot,
        other => other,
    }
}

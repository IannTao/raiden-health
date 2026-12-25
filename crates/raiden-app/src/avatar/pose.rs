//! Canonical humanoid pose data and the [`PoseTrack`] seam.
//!
//! Every exercise animation is expressed in a *canonical humanoid space*:
//! the torso points up along `+Y`, both arms hang straight down along `-Y`,
//! and the legs point down along `-Y`. A canonical pose stores one local joint
//! rotation per [`BoneRole`] relative to that canonical rest pose. The
//! retargeting layer in [`super::rig`] turns those canonical rotations into
//! local rotations for whatever rest pose the active skeleton actually has
//! (vertical arms, MMD A-pose, Mixamo/Rigify T-pose and any bone roll).
//!
//! The procedural curves for the five V1 exercises live in
//! [`ProceduralPoseTrack`]. Future offline keyframe clips can implement
//! [`PoseTrack`] and be consumed by the exact same driver without touching
//! the rig or the screens.

use bevy::prelude::Quat;
use raiden_avatar::BoneRole;
use raiden_exercise::ExerciseId;

use crate::avatar::demo::cycle_seconds;

/// Number of canonical humanoid roles the pose tracks can address.
pub const ROLE_COUNT: usize = 17;

/// Canonical direction a bone points along in the rest pose, in canonical
/// world coordinates (metres/unit axes).
pub(crate) const fn canonical_direction(role: BoneRole) -> CanonicalDirection {
    match role {
        BoneRole::Hips | BoneRole::Spine | BoneRole::Chest | BoneRole::Neck | BoneRole::Head => {
            CanonicalDirection::Up
        }
        BoneRole::LeftUpperArm
        | BoneRole::LeftForeArm
        | BoneRole::LeftHand
        | BoneRole::RightUpperArm
        | BoneRole::RightForeArm
        | BoneRole::RightHand
        | BoneRole::LeftThigh
        | BoneRole::LeftShin
        | BoneRole::LeftFoot
        | BoneRole::RightThigh
        | BoneRole::RightShin
        | BoneRole::RightFoot => CanonicalDirection::Down,
    }
}

/// Which canonical axis a bone points along at rest.
///
/// The retargeting layer converts this to a world vector once per role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CanonicalDirection {
    Up,
    Down,
}

impl CanonicalDirection {
    /// Unit vector in canonical world space.
    pub(crate) const fn vector(self) -> bevy::prelude::Vec3 {
        match self {
            Self::Up => bevy::prelude::Vec3::Y,
            Self::Down => bevy::prelude::Vec3::NEG_Y,
        }
    }
}

/// Slot of `role` in [`CanonicalPose`]'s fixed rotation array.
pub(crate) const fn role_index(role: BoneRole) -> usize {
    match role {
        BoneRole::Hips => 0,
        BoneRole::Spine => 1,
        BoneRole::Chest => 2,
        BoneRole::Neck => 3,
        BoneRole::Head => 4,
        BoneRole::LeftUpperArm => 5,
        BoneRole::LeftForeArm => 6,
        BoneRole::LeftHand => 7,
        BoneRole::RightUpperArm => 8,
        BoneRole::RightForeArm => 9,
        BoneRole::RightHand => 10,
        BoneRole::LeftThigh => 11,
        BoneRole::LeftShin => 12,
        BoneRole::LeftFoot => 13,
        BoneRole::RightThigh => 14,
        BoneRole::RightShin => 15,
        BoneRole::RightFoot => 16,
    }
}

/// Parent bone of `role` in the canonical humanoid hierarchy.
pub(crate) const fn canonical_parent(role: BoneRole) -> Option<BoneRole> {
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
    }
}

/// One frame of animation in canonical humanoid space.
///
/// `rotations` are local joint rotations relative to the canonical rest pose
/// (arms down, torso up, legs down). They are applied hierarchically by the
/// retargeting layer; the stored quaternions are always finite and unit length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanonicalPose {
    rotations: [Quat; ROLE_COUNT],
    /// Downward root (hip) translation in metres; `0.0` means no drop.
    pub hip_drop: f32,
}

impl Default for CanonicalPose {
    fn default() -> Self {
        Self::rest()
    }
}

impl CanonicalPose {
    /// Identity joint rotations and no hip drop.
    pub fn rest() -> Self {
        Self {
            rotations: [Quat::IDENTITY; ROLE_COUNT],
            hip_drop: 0.0,
        }
    }

    /// Canonical local rotation for `role`.
    pub fn rotation(&self, role: BoneRole) -> Quat {
        self.rotations[role_index(role)]
    }

    /// Overwrites the canonical local rotation for `role`.
    pub fn set_rotation(&mut self, role: BoneRole, rotation: Quat) {
        self.rotations[role_index(role)] = normalize_or_identity(rotation);
    }

    /// Whether every rotation is finite and unit length.
    pub fn is_numerically_valid(&self) -> bool {
        self.hip_drop.is_finite()
            && self
                .rotations
                .iter()
                .all(|rotation| is_valid_rotation(*rotation))
    }
}

/// Whether `rotation` is finite and normalized within a tight tolerance.
pub(crate) fn is_valid_rotation(rotation: Quat) -> bool {
    rotation.is_finite() && (rotation.length_squared() - 1.0).abs() < 1e-4
}

/// Returns a finite unit quaternion, falling back to identity for invalid input.
pub(crate) fn normalize_or_identity(rotation: Quat) -> Quat {
    if rotation.is_finite() && rotation.length_squared() > 1e-12 {
        rotation.normalize()
    } else {
        Quat::IDENTITY
    }
}

/// A source of canonical pose frames for one exercise or clip.
///
/// The animation driver ([`super::rig::AvatarRig`]) only consumes this trait;
/// it never knows whether the frames come from procedural curves or from an
/// offline keyframe clip.
pub trait PoseTrack {
    /// Samples the pose at `elapsed` seconds from the start of the track.
    fn sample(&self, elapsed: f32) -> CanonicalPose;
}

/// Procedural curves for the five V1 exercises.
///
/// This is the extracted form of the original per-role local-angle curves:
/// every curve is now expressed in canonical humanoid space and handed to the
/// retargeting layer, which adapts it to the active skeleton's rest pose.
#[derive(Debug, Clone, Copy)]
pub struct ProceduralPoseTrack {
    exercise: ExerciseId,
    cycle_seconds: f32,
}

impl ProceduralPoseTrack {
    /// Track for `exercise` using that exercise's own demo/tempo cycle.
    pub fn new(exercise: ExerciseId) -> Self {
        Self {
            exercise,
            cycle_seconds: cycle_seconds(exercise),
        }
    }

    /// Track for `exercise` with an explicit repetition length in seconds.
    pub fn with_cycle_seconds(exercise: ExerciseId, cycle_seconds: f32) -> Self {
        Self {
            exercise,
            cycle_seconds: cycle_seconds.max(0.1),
        }
    }

    /// Length of one repetition in seconds.
    #[cfg(test)]
    pub fn cycle_seconds(&self) -> f32 {
        self.cycle_seconds
    }

    /// Samples the canonical pose for a normalized `progress` in `0.0..=1.0`.
    #[cfg(test)]
    pub fn pose_at_progress(&self, progress: f32) -> CanonicalPose {
        pose_at_progress(self.exercise, progress.clamp(0.0, 1.0))
    }
}

impl PoseTrack for ProceduralPoseTrack {
    fn sample(&self, elapsed: f32) -> CanonicalPose {
        let cycle = self.cycle_seconds.max(0.1);
        let phase = (elapsed.max(0.0) % cycle) / cycle;
        let raw = 0.5 - 0.5 * (std::f32::consts::TAU * phase).cos();
        let progress = raw * raw * (3.0 - 2.0 * raw);
        pose_at_progress(self.exercise, progress)
    }
}

/// How far the hips drop at the bottom of one repetition, in metres.
///
/// The squat drops 0.36 m. The reverse lunge only drops 0.22 m: the front leg
/// bends less than a full squat, and this value keeps the front ankle at its
/// standing height while the rear leg trails behind. The curl and the press
/// keep the hips at the bind pose.
pub(crate) fn hip_drop(exercise: ExerciseId) -> f32 {
    match exercise {
        ExerciseId::BicepsCurl | ExerciseId::StandingPress | ExerciseId::LateralRaise => 0.0,
        ExerciseId::ReverseLunge => 0.22,
        _ => 0.36,
    }
}

/// Canonical local pitch (around canonical world `+X`) for an upward-pointing
/// torso bone. Positive tilts the top forward (`+Z`), negative leans back.
fn torso_pitch(angle: f32) -> Quat {
    Quat::from_rotation_x(angle)
}

/// Canonical local elevation/abduction rotations for the lateral raise.
///
/// `progress` runs from arms hanging at the sides (`0.0`) to upper arms at
/// shoulder height (`1.0`). In canonical space the arms hang along `-Y`; a
/// positive roll around `+Z` swings the left arm outward along `+X` and a
/// negative roll swings the right arm along `-X`.
fn lateral_raise_pose(progress: f32) -> CanonicalPose {
    let lift = std::f32::consts::FRAC_PI_2 * progress;
    let mut pose = CanonicalPose::rest();
    pose.set_rotation(BoneRole::LeftUpperArm, Quat::from_rotation_z(lift));
    pose.set_rotation(BoneRole::RightUpperArm, Quat::from_rotation_z(-lift));
    pose.set_rotation(
        BoneRole::LeftForeArm,
        Quat::from_rotation_z(0.08 * progress),
    );
    pose.set_rotation(
        BoneRole::RightForeArm,
        Quat::from_rotation_z(-0.08 * progress),
    );
    pose
}

/// Start upper-arm pitch for the standing press: slightly forward and down
/// from vertical so the folded forearms put the hands right by the shoulders.
const PRESS_START_UPPER_PITCH: f32 = -0.9;
/// Overhead upper-arm pitch: arms straight up.
const PRESS_OVERHEAD_UPPER_PITCH: f32 = -std::f32::consts::PI;

/// Canonical pose for one progress value in `0.0..=1.0`.
pub(crate) fn pose_at_progress(exercise: ExerciseId, progress: f32) -> CanonicalPose {
    let p = progress;
    if exercise == ExerciseId::LateralRaise {
        return lateral_raise_pose(p);
    }

    let mut pose = CanonicalPose::rest();
    pose.hip_drop = hip_drop(exercise) * p;

    match exercise {
        ExerciseId::BicepsCurl => {
            // Upper arms stay pinned at the torso sides; only the elbows
            // flex, folding the forearms up towards the shoulders.
            let fold = Quat::from_rotation_x(-2.25 * p);
            pose.set_rotation(BoneRole::LeftForeArm, fold);
            pose.set_rotation(BoneRole::RightForeArm, fold);
        }
        ExerciseId::StandingPress => {
            // Upper arms sweep from slightly down-forward to overhead while
            // the forearms stay vertical (folded up over the shoulders at
            // progress 0, in line with the upper arms overhead at 1.0).
            let upper = PRESS_START_UPPER_PITCH
                + (PRESS_OVERHEAD_UPPER_PITCH - PRESS_START_UPPER_PITCH) * p;
            let fore = (PRESS_OVERHEAD_UPPER_PITCH - PRESS_START_UPPER_PITCH) * (1.0 - p);
            let upper_rotation = Quat::from_rotation_x(upper);
            let fore_rotation = Quat::from_rotation_x(fore);
            for role in [BoneRole::LeftUpperArm, BoneRole::RightUpperArm] {
                pose.set_rotation(role, upper_rotation);
            }
            for role in [BoneRole::LeftForeArm, BoneRole::RightForeArm] {
                pose.set_rotation(role, fore_rotation);
            }
        }
        ExerciseId::ReverseLunge => {
            // Upward torso bones: +X pitches forward (+Z); the head
            // counter-rotates back so the gaze stays roughly level.
            pose.set_rotation(BoneRole::Hips, torso_pitch(0.08 * p));
            pose.set_rotation(BoneRole::Spine, torso_pitch(0.06 * p));
            pose.set_rotation(BoneRole::Chest, torso_pitch(0.02 * p));
            pose.set_rotation(BoneRole::Head, torso_pitch(-0.10 * p));
            // Front (left) leg: thigh forward, shin back under the shoulder.
            pose.set_rotation(BoneRole::LeftThigh, Quat::from_rotation_x(-0.90 * p));
            pose.set_rotation(BoneRole::LeftShin, Quat::from_rotation_x(1.00 * p));
            pose.set_rotation(BoneRole::LeftFoot, Quat::from_rotation_x(-0.15 * p));
            // Rear (right) leg: the thigh trails back and the knee folds.
            pose.set_rotation(BoneRole::RightThigh, Quat::from_rotation_x(0.45 * p));
            pose.set_rotation(BoneRole::RightShin, Quat::from_rotation_x(0.34 * p));
            pose.set_rotation(BoneRole::RightFoot, Quat::from_rotation_x(-0.50 * p));
            // Arms hang at the sides and counter-balance the stride slightly.
            let upper = Quat::from_rotation_x(-0.12 - 0.05 * p);
            let fore = Quat::from_rotation_x(-0.25 * p);
            for role in [BoneRole::LeftUpperArm, BoneRole::RightUpperArm] {
                pose.set_rotation(role, upper);
            }
            for role in [BoneRole::LeftForeArm, BoneRole::RightForeArm] {
                pose.set_rotation(role, fore);
            }
        }
        _ => {
            // Goblet squat and the default fallback: torso hinges forward and
            // counter-tilts the head; thighs swing forward, knees fold; both
            // arms hold the weight in front of the chest.
            pose.set_rotation(BoneRole::Hips, torso_pitch(0.10 * p));
            pose.set_rotation(BoneRole::Spine, torso_pitch(0.12 * p));
            pose.set_rotation(BoneRole::Chest, torso_pitch(0.04 * p));
            pose.set_rotation(BoneRole::Head, torso_pitch(-0.16 * p));
            for role in [BoneRole::LeftThigh, BoneRole::RightThigh] {
                pose.set_rotation(role, Quat::from_rotation_x(-1.32 * p));
            }
            for role in [BoneRole::LeftShin, BoneRole::RightShin] {
                pose.set_rotation(role, Quat::from_rotation_x(1.83 * p));
            }
            for role in [BoneRole::LeftFoot, BoneRole::RightFoot] {
                pose.set_rotation(role, Quat::from_rotation_x(-0.47 * p));
            }
            let upper = Quat::from_rotation_x(-0.95 - 0.09 * p);
            let fore = Quat::from_rotation_x(-1.52 - 0.08 * p);
            for role in [BoneRole::LeftUpperArm, BoneRole::RightUpperArm] {
                pose.set_rotation(role, upper);
            }
            for role in [BoneRole::LeftForeArm, BoneRole::RightForeArm] {
                pose.set_rotation(role, fore);
            }
        }
    }
    pose
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rest_pose_is_identity_and_valid() {
        let pose = CanonicalPose::rest();
        assert!(pose.is_numerically_valid());
        assert_eq!(pose.hip_drop, 0.0);
        for role in BoneRole::ALL {
            assert_eq!(pose.rotation(role), Quat::IDENTITY);
        }
    }

    #[test]
    fn every_procedural_pose_is_finite_and_unit_length() {
        for exercise in ExerciseId::ALL {
            for step in 0..=20 {
                let progress = step as f32 / 20.0;
                let pose = pose_at_progress(exercise, progress);
                assert!(
                    pose.is_numerically_valid(),
                    "{exercise:?} at {progress} must stay finite and unit length"
                );
                assert!(pose.hip_drop.is_finite());
            }
        }
    }

    #[test]
    fn procedural_track_cycles_reach_exact_endpoints() {
        for exercise in ExerciseId::ALL {
            let track = ProceduralPoseTrack::new(exercise);
            let cycle = track.cycle_seconds();
            assert!((cycle - cycle_seconds(exercise)).abs() < f32::EPSILON);
            let start = track.sample(0.0);
            let peak = track.sample(cycle * 0.5);
            let end = track.sample(cycle);
            assert_eq!(start, pose_at_progress(exercise, 0.0));
            assert_eq!(end, start);
            assert_eq!(peak, pose_at_progress(exercise, 1.0));
        }
    }

    #[test]
    fn explicit_cycle_overrides_the_demo_cycle() {
        let track = ProceduralPoseTrack::with_cycle_seconds(ExerciseId::BicepsCurl, 2.0);
        assert_eq!(track.cycle_seconds(), 2.0);
        assert_eq!(track.sample(1.0), track.pose_at_progress(1.0));
    }

    #[test]
    fn limb_and_torso_curves_keep_their_baseline_directions() {
        let squat = pose_at_progress(ExerciseId::GobletSquat, 1.0);
        for role in [BoneRole::LeftThigh, BoneRole::RightThigh] {
            assert!(squat.rotation(role).to_scaled_axis().x < 0.0);
        }
        for role in [BoneRole::LeftShin, BoneRole::RightShin] {
            assert!(squat.rotation(role).to_scaled_axis().x > 0.0);
        }
        for role in [BoneRole::Hips, BoneRole::Spine, BoneRole::Chest] {
            assert!(squat.rotation(role).to_scaled_axis().x > 0.0);
        }
        assert!(squat.rotation(BoneRole::Head).to_scaled_axis().x < 0.0);
        assert!((squat.hip_drop - 0.36).abs() < 1e-6);

        let lunge = pose_at_progress(ExerciseId::ReverseLunge, 1.0);
        assert!(lunge.rotation(BoneRole::LeftThigh).to_scaled_axis().x < 0.0);
        assert!(lunge.rotation(BoneRole::LeftShin).to_scaled_axis().x > 0.0);
        assert!(lunge.rotation(BoneRole::RightThigh).to_scaled_axis().x > 0.0);
        assert!(lunge.rotation(BoneRole::RightShin).to_scaled_axis().x > 0.0);
        assert!((lunge.hip_drop - 0.22).abs() < 1e-6);

        assert_eq!(hip_drop(ExerciseId::BicepsCurl), 0.0);
        assert_eq!(hip_drop(ExerciseId::StandingPress), 0.0);
        assert_eq!(hip_drop(ExerciseId::LateralRaise), 0.0);
    }

    #[test]
    fn standing_press_starts_near_the_shoulders_and_ends_overhead() {
        let start = pose_at_progress(ExerciseId::StandingPress, 0.0);
        let peak = pose_at_progress(ExerciseId::StandingPress, 1.0);
        for role in [BoneRole::LeftUpperArm, BoneRole::RightUpperArm] {
            let start_upper = start.rotation(role);
            let peak_upper = peak.rotation(role);
            // Start: upper arm leans forward but still slightly down.
            let start_axis = start_upper.to_scaled_axis().x;
            assert!(
                (-2.0..-0.5).contains(&start_axis),
                "start upper arm should be slightly forward/down"
            );
            // Peak: upper arm is straight up (-pi around +X from hanging down).
            let peak_axis = peak_upper.to_scaled_axis().x;
            assert!(
                (peak_axis.abs() - std::f32::consts::PI).abs() < 1e-4,
                "peak upper arm should point straight up, got {peak_axis}"
            );
        }
        for role in [BoneRole::LeftForeArm, BoneRole::RightForeArm] {
            // Start: forearms are folded up (absolute orientation straight up).
            let forearm_start = start.rotation(BoneRole::LeftUpperArm) * start.rotation(role);
            assert!((forearm_start.to_scaled_axis().x.abs() - std::f32::consts::PI).abs() < 1e-4);
            // Peak: forearm local bend is straight.
            assert!(peak.rotation(role).to_scaled_axis().x.abs() < 1e-5);
        }
    }

    #[test]
    fn lateral_raise_abducts_to_the_coronal_plane() {
        let start = pose_at_progress(ExerciseId::LateralRaise, 0.0);
        let peak = pose_at_progress(ExerciseId::LateralRaise, 1.0);
        for role in BoneRole::ALL {
            assert_eq!(start.rotation(role), Quat::IDENTITY);
        }
        let left = peak.rotation(BoneRole::LeftUpperArm).to_scaled_axis().z;
        let right = peak.rotation(BoneRole::RightUpperArm).to_scaled_axis().z;
        assert!((left - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!((right + std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!(peak.rotation(BoneRole::LeftThigh).to_scaled_axis().x.abs() < 1e-6);
    }

    #[test]
    fn curl_keeps_upper_arms_still_and_folds_only_the_forearms() {
        let peak = pose_at_progress(ExerciseId::BicepsCurl, 1.0);
        for role in [BoneRole::LeftUpperArm, BoneRole::RightUpperArm] {
            assert_eq!(peak.rotation(role), Quat::IDENTITY);
        }
        for role in [BoneRole::LeftForeArm, BoneRole::RightForeArm] {
            assert!(peak.rotation(role).to_scaled_axis().x < -2.0);
        }
        for role in [BoneRole::LeftThigh, BoneRole::RightThigh, BoneRole::Hips] {
            assert_eq!(peak.rotation(role), Quat::IDENTITY);
        }
    }
}

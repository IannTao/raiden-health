//! Procedural squat animation for whichever humanoid is active.
//!
//! The built-in asset deliberately ships without a baked animation clip. The
//! same joint curves drive the placeholder and any external humanoid whose
//! bone names map onto `BoneRole`s. Local transforms are reset from the bind
//! pose every frame, so nothing accumulates and an avatar swap is clean.

use std::collections::BTreeMap;

use bevy::prelude::*;
use raiden_avatar::{BoneRole, SkeletonProfile};
use raiden_exercise::ExerciseId;

use crate::avatar::demo::cycle_seconds;

/// One bound joint plus the transform it had when the scene spawned.
#[derive(Debug, Clone, Copy)]
struct BoneState {
    entity: Entity,
    translation: Vec3,
    rotation: Quat,
}

/// Joints discovered in the active scene.
#[derive(Resource, Debug, Default)]
pub struct AvatarRig {
    bones: BTreeMap<BoneRole, BoneState>,
    arms_posed: bool,
}

impl AvatarRig {
    /// Clears bindings when a new scene is requested.
    pub fn reset(&mut self) {
        self.bones.clear();
        self.arms_posed = false;
    }

    /// Number of mapped joints, useful for status messages.
    pub fn bound_count(&self) -> usize {
        self.bones.len()
    }

    /// Whether the rig has all bones needed for the squat.
    pub fn is_complete(&self) -> bool {
        raiden_avatar::REQUIRED_BONES
            .into_iter()
            .all(|role| self.bones.contains_key(&role))
    }

    /// Finds newly spawned nodes by their glTF names and stores bind poses.
    ///
    /// Returns the number of joints bound on this call.
    pub fn bind(
        &mut self,
        skeleton: &SkeletonProfile,
        query: &Query<(Entity, &Name, &Transform)>,
    ) -> usize {
        let mut bound = 0;
        for role in BoneRole::ALL {
            if self.bones.contains_key(&role) {
                continue;
            }
            let Some(expected) = skeleton.node_name(role) else {
                continue;
            };
            let Some((entity, _, transform)) =
                query.iter().find(|(_, name, _)| name.as_str() == expected)
            else {
                continue;
            };
            self.bones.insert(
                role,
                BoneState {
                    entity,
                    translation: transform.translation,
                    rotation: transform.rotation,
                },
            );
            bound += 1;
        }
        bound
    }

    /// Applies one frame of the curve for `exercise`, with an explicit
    /// repetition length.
    ///
    /// The goblet squat keeps its hip-drop curve. The biceps curl keeps the
    /// legs and torso at their bind pose and rotates only the forearms around
    /// the elbows, so the upper arm stays pinned to the torso side for the
    /// whole loop. The reverse lunge keeps one leg planted in front while the
    /// other trails behind and the hips drop straight down.
    pub fn animate_exercise(
        &self,
        exercise: ExerciseId,
        elapsed: f32,
        cycle_seconds: f32,
        pose_arms: bool,
        transforms: &mut Query<&mut Transform>,
    ) {
        let cycle = cycle_seconds.max(0.1);
        let phase = (elapsed.max(0.0) % cycle) / cycle;
        let raw = 0.5 - 0.5 * (std::f32::consts::TAU * phase).cos();
        let progress = raw * raw * (3.0 - 2.0 * raw);

        for (role, state) in &self.bones {
            let Ok(mut transform) = transforms.get_mut(state.entity) else {
                continue;
            };
            transform.translation = state.translation;
            transform.rotation = state.rotation;

            if exercise == ExerciseId::LateralRaise {
                if let Some((pitch, roll)) = lateral_raise_rotation(*role, progress, pose_arms) {
                    transform.rotation *=
                        Quat::from_rotation_x(pitch) * Quat::from_rotation_z(roll);
                }
            } else if let Some(angle) = joint_angle(exercise, *role, progress, pose_arms) {
                transform.rotation *= Quat::from_rotation_x(angle);
            }
            if *role == BoneRole::Hips {
                transform.translation.y -= hip_drop(exercise) * progress;
            }
        }
    }

    /// Applies one frame with the exercise's own demo cycle length.
    pub fn animate_for(
        &self,
        exercise: ExerciseId,
        elapsed: f32,
        pose_arms: bool,
        transforms: &mut Query<&mut Transform>,
    ) {
        self.animate_exercise(
            exercise,
            elapsed,
            cycle_seconds(exercise),
            pose_arms,
            transforms,
        );
    }
}

/// How far the hips drop at the bottom of one repetition, in metres.
///
/// The squat drops 0.36 m. The reverse lunge only drops 0.22 m: the front leg
/// bends less than a full squat, and this value keeps the front ankle at its
/// standing height while the rear leg trails behind. The curl and the press
/// keep the hips at the bind pose.
fn hip_drop(exercise: ExerciseId) -> f32 {
    match exercise {
        ExerciseId::BicepsCurl | ExerciseId::StandingPress | ExerciseId::LateralRaise => 0.0,
        ExerciseId::ReverseLunge => 0.22,
        _ => 0.36,
    }
}

/// One frame of the lateral-raise loop, as a pitch (forward) and roll
/// (outward) rotation in radians.
///
/// `progress` runs from the arms hanging at the sides (`0.0`) to upper arms at
/// shoulder height (`1.0`). The left arm rolls towards +X and the right arm
/// towards -X, so the pair abducts in the coronal plane exactly like a dumbbell
/// lateral raise; the elbows stay almost straight. Legs, hips and torso keep
/// their bind pose.
fn lateral_raise_rotation(role: BoneRole, progress: f32, pose_arms: bool) -> Option<(f32, f32)> {
    if !pose_arms {
        return None;
    }
    let lift = std::f32::consts::FRAC_PI_2 * progress;
    match role {
        BoneRole::LeftUpperArm => Some((0.0, lift)),
        BoneRole::RightUpperArm => Some((0.0, -lift)),
        BoneRole::LeftForeArm => Some((0.0, 0.08 * progress)),
        BoneRole::RightForeArm => Some((0.0, -0.08 * progress)),
        _ => None,
    }
}

/// Joint rotation (radians) for one progress value in `0.0..=1.0`.
///
/// Negative X rotation pitches a downward bone forward (+Z). The thigh/shin
/// pair was chosen so the ankle stays near the floor at the bottom:
/// hip drop 0.36 m, thigh −75.6°, shin +105°, foot −27°.
///
/// For the biceps curl, `progress` runs from extended arms (`0.0`) to the
/// contracted top (`1.0`): the upper arms stay at the bind pose at the torso
/// sides and only the forearms rotate around the elbows.
///
/// For the standing press, `progress` runs from the start position (`0.0`,
/// upper arms forward, forearms folded up) to overhead (`1.0`, both arms
/// extended straight up). The legs and torso stay at the bind pose.
///
/// For the reverse lunge, `progress` runs from standing (`0.0`) to the bottom
/// of the lunge (`1.0`): the left leg stays in front (thigh forward, shin
/// nearly vertical), the right leg trails behind, and the torso leans forward
/// slightly while the arms hold the dumbbells at the sides.
fn joint_angle(
    exercise: ExerciseId,
    role: BoneRole,
    progress: f32,
    pose_arms: bool,
) -> Option<f32> {
    if exercise == ExerciseId::LateralRaise {
        // The raise drives the arms with a roll around Z, not this pitch curve.
        return None;
    }
    if exercise == ExerciseId::BicepsCurl {
        return match role {
            BoneRole::LeftUpperArm | BoneRole::RightUpperArm if pose_arms => Some(0.0),
            BoneRole::LeftForeArm | BoneRole::RightForeArm if pose_arms => {
                // 0 → straight down, 1 → forearm folded up towards the shoulder.
                Some(-2.25 * progress)
            }
            _ => None,
        };
    }
    if exercise == ExerciseId::StandingPress {
        return match role {
            BoneRole::LeftUpperArm | BoneRole::RightUpperArm if pose_arms => {
                // 0 → upper arm forward, 1 → upper arm overhead.
                Some(-1.57 - 1.57 * progress)
            }
            BoneRole::LeftForeArm | BoneRole::RightForeArm if pose_arms => {
                // 0 → forearm folded up, 1 → forearm in line overhead.
                Some(1.57 * (1.0 - progress))
            }
            _ => None,
        };
    }
    if exercise == ExerciseId::ReverseLunge {
        return match role {
            BoneRole::Hips => Some(-0.08 * progress),
            BoneRole::Spine => Some(-0.06 * progress),
            BoneRole::Chest => Some(-0.02 * progress),
            BoneRole::Head => Some(0.10 * progress),
            // Front (left) leg: thigh forward, shin back under the shoulder.
            BoneRole::LeftThigh => Some(-0.90 * progress),
            BoneRole::LeftShin => Some(1.00 * progress),
            BoneRole::LeftFoot => Some(-0.15 * progress),
            // Rear (right) leg: the thigh trails back and the knee folds.
            BoneRole::RightThigh => Some(0.45 * progress),
            BoneRole::RightShin => Some(0.34 * progress),
            BoneRole::RightFoot => Some(-0.50 * progress),
            BoneRole::LeftUpperArm | BoneRole::RightUpperArm if pose_arms => {
                Some(-0.12 - 0.05 * progress)
            }
            BoneRole::LeftForeArm | BoneRole::RightForeArm if pose_arms => Some(-0.25 * progress),
            _ => None,
        };
    }
    let angle = match role {
        BoneRole::Hips => -0.10 * progress,
        BoneRole::Spine => -0.12 * progress,
        BoneRole::Chest => -0.04 * progress,
        BoneRole::Head => 0.16 * progress,
        BoneRole::LeftThigh | BoneRole::RightThigh => -1.32 * progress,
        BoneRole::LeftShin | BoneRole::RightShin => 1.83 * progress,
        BoneRole::LeftFoot | BoneRole::RightFoot => -0.47 * progress,
        BoneRole::LeftUpperArm | BoneRole::RightUpperArm if pose_arms => -0.95 - 0.09 * progress,
        BoneRole::LeftForeArm | BoneRole::RightForeArm if pose_arms => -1.52 - 0.08 * progress,
        _ => return None,
    };
    Some(angle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joints_rest_at_zero_depth() {
        assert_eq!(
            joint_angle(ExerciseId::GobletSquat, BoneRole::LeftThigh, 0.0, true),
            Some(0.0)
        );
        assert_eq!(
            joint_angle(ExerciseId::GobletSquat, BoneRole::LeftShin, 0.0, true),
            Some(0.0)
        );
        assert_eq!(
            joint_angle(ExerciseId::GobletSquat, BoneRole::Hips, 0.0, true),
            Some(0.0)
        );
    }

    #[test]
    fn knees_bend_and_arms_hold_only_when_requested() {
        let thigh = joint_angle(ExerciseId::GobletSquat, BoneRole::LeftThigh, 1.0, true).unwrap();
        let shin = joint_angle(ExerciseId::GobletSquat, BoneRole::LeftShin, 1.0, true).unwrap();
        assert!(thigh < 0.0);
        assert!(shin > 0.0);
        assert!(joint_angle(ExerciseId::GobletSquat, BoneRole::LeftUpperArm, 1.0, true).is_some());
        assert_eq!(
            joint_angle(ExerciseId::GobletSquat, BoneRole::LeftUpperArm, 1.0, false),
            None
        );
    }

    #[test]
    fn the_curl_keeps_the_upper_arm_fixed_and_flexes_the_forearm() {
        assert_eq!(
            joint_angle(ExerciseId::BicepsCurl, BoneRole::LeftUpperArm, 1.0, true),
            Some(0.0)
        );
        assert_eq!(
            joint_angle(ExerciseId::BicepsCurl, BoneRole::LeftForeArm, 0.0, true),
            Some(0.0)
        );
        assert!(
            joint_angle(ExerciseId::BicepsCurl, BoneRole::LeftForeArm, 1.0, true).unwrap() < -2.0
        );
        assert_eq!(
            joint_angle(ExerciseId::BicepsCurl, BoneRole::LeftThigh, 1.0, true),
            None
        );
    }

    #[test]
    fn the_standing_press_raises_both_arms_and_leaves_the_legs_alone() {
        let bottom_upper =
            joint_angle(ExerciseId::StandingPress, BoneRole::LeftUpperArm, 0.0, true).unwrap();
        let top_upper =
            joint_angle(ExerciseId::StandingPress, BoneRole::LeftUpperArm, 1.0, true).unwrap();
        assert!(top_upper < bottom_upper, "the upper arm keeps rising");
        let bottom_fore =
            joint_angle(ExerciseId::StandingPress, BoneRole::LeftForeArm, 0.0, true).unwrap();
        let top_fore =
            joint_angle(ExerciseId::StandingPress, BoneRole::RightForeArm, 1.0, true).unwrap();
        assert!(bottom_fore > top_fore, "the elbow straightens overhead");
        assert!((top_fore - 0.0).abs() < 1e-6);
        assert_eq!(
            joint_angle(ExerciseId::StandingPress, BoneRole::LeftThigh, 1.0, true),
            None
        );
        assert_eq!(
            joint_angle(ExerciseId::StandingPress, BoneRole::Hips, 1.0, true),
            None
        );
        assert_eq!(
            joint_angle(
                ExerciseId::StandingPress,
                BoneRole::LeftUpperArm,
                1.0,
                false
            ),
            None
        );
    }

    #[test]
    fn the_reverse_lunge_keeps_one_leg_in_front_and_both_feet_near_the_floor() {
        let thigh = joint_angle(ExerciseId::ReverseLunge, BoneRole::LeftThigh, 1.0, true).unwrap();
        let shin = joint_angle(ExerciseId::ReverseLunge, BoneRole::LeftShin, 1.0, true).unwrap();
        let rear_thigh =
            joint_angle(ExerciseId::ReverseLunge, BoneRole::RightThigh, 1.0, true).unwrap();
        let rear_shin =
            joint_angle(ExerciseId::ReverseLunge, BoneRole::RightShin, 1.0, true).unwrap();
        assert!(thigh < 0.0, "the front thigh swings forward");
        assert!(shin > 0.0, "the front shin comes back under the knee");
        assert!(rear_thigh > 0.0, "the trailing thigh swings back");
        assert!(rear_shin > 0.0, "the trailing knee folds");
        assert!(thigh.abs() < rear_thigh.abs() + 2.0);
        assert_eq!(
            joint_angle(ExerciseId::ReverseLunge, BoneRole::LeftThigh, 0.0, true),
            Some(0.0)
        );
        assert_eq!(hip_drop(ExerciseId::ReverseLunge), 0.22);
        assert_eq!(hip_drop(ExerciseId::GobletSquat), 0.36);
        assert_eq!(hip_drop(ExerciseId::BicepsCurl), 0.0);
        assert_eq!(hip_drop(ExerciseId::StandingPress), 0.0);

        // Forward kinematics: hips at 1.0, thigh 0.42 m, shin 0.40 m. Both
        // ankles must stay near their standing height (0.12 m) at the bottom,
        // so the placeholder never sinks into the floor.
        let hip = 1.0 - hip_drop(ExerciseId::ReverseLunge);
        let ankle = |thigh: f32, shin: f32| hip - 0.42 * thigh.cos() - 0.40 * (thigh + shin).cos();
        assert!((ankle(thigh, shin) - 0.12).abs() < 0.03);
        assert!((ankle(rear_thigh, rear_shin) - 0.12).abs() < 0.03);
        assert_eq!(
            joint_angle(ExerciseId::ReverseLunge, BoneRole::LeftThigh, 1.0, false),
            Some(-0.90),
            "the legs keep their curve whether or not the arms are posed"
        );
    }

    #[test]
    fn the_lateral_raise_abducts_both_arms_and_leaves_the_legs_alone() {
        assert_eq!(
            lateral_raise_rotation(BoneRole::LeftUpperArm, 0.0, true),
            Some((0.0, 0.0))
        );
        let left =
            lateral_raise_rotation(BoneRole::LeftUpperArm, 1.0, true).expect("left upper arm");
        let right =
            lateral_raise_rotation(BoneRole::RightUpperArm, 1.0, true).expect("right upper arm");
        assert!((left.1 - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert!((right.1 + std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert_eq!(lateral_raise_rotation(BoneRole::LeftThigh, 1.0, true), None);
        assert_eq!(lateral_raise_rotation(BoneRole::Hips, 1.0, true), None);
        assert_eq!(
            lateral_raise_rotation(BoneRole::LeftUpperArm, 1.0, false),
            None
        );
        assert_eq!(hip_drop(ExerciseId::LateralRaise), 0.0);
        assert_eq!(
            joint_angle(ExerciseId::LateralRaise, BoneRole::LeftUpperArm, 1.0, true),
            None,
            "the raise never reuses the squat arm pitch"
        );
    }

    #[test]
    fn an_empty_rig_is_not_complete() {
        assert!(!AvatarRig::default().is_complete());
        assert_eq!(AvatarRig::default().bound_count(), 0);
    }
}

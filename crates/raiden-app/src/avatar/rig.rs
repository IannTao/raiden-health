//! Procedural squat animation for whichever humanoid is active.
//!
//! The built-in asset deliberately ships without a baked animation clip. The
//! same joint curves drive the placeholder and any external humanoid whose
//! bone names map onto `BoneRole`s. Local transforms are reset from the bind
//! pose every frame, so nothing accumulates and an avatar swap is clean.

use std::collections::BTreeMap;

use bevy::prelude::*;
use raiden_avatar::{BoneRole, SkeletonProfile};

use crate::avatar::demo::SQUAT_CYCLE_SECONDS;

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

    /// Applies one frame of the squat curve.
    ///
    /// `elapsed` is seconds since entering the demonstration. `pose_arms`
    /// should be true for the built-in placeholder, whose arms rest at its
    /// sides; external characters keep their own bind pose so a T-pose model
    /// does not develop broken shoulders.
    pub fn animate(&self, elapsed: f32, pose_arms: bool, transforms: &mut Query<&mut Transform>) {
        self.animate_with_cycle(elapsed, SQUAT_CYCLE_SECONDS, pose_arms, transforms);
    }

    /// Same curve as [`Self::animate`], with an explicit repetition length.
    ///
    /// The demonstration uses the 4-second programme cycle; the rhythm
    /// companion (#27) uses the exercise's suggested tempo instead, so the
    /// same rig animates at whatever pace the metadata asks for.
    pub fn animate_with_cycle(
        &self,
        elapsed: f32,
        cycle_seconds: f32,
        pose_arms: bool,
        transforms: &mut Query<&mut Transform>,
    ) {
        let cycle = cycle_seconds.max(0.1);
        let phase = (elapsed.max(0.0) % cycle) / cycle;
        let raw = 0.5 - 0.5 * (std::f32::consts::TAU * phase).cos();
        let depth = raw * raw * (3.0 - 2.0 * raw);

        for (role, state) in &self.bones {
            let Ok(mut transform) = transforms.get_mut(state.entity) else {
                continue;
            };
            transform.translation = state.translation;
            transform.rotation = state.rotation;

            if let Some(angle) = joint_angle(*role, depth, pose_arms) {
                transform.rotation *= Quat::from_rotation_x(angle);
            }
            if *role == BoneRole::Hips {
                transform.translation.y -= 0.36 * depth;
            }
        }
    }
}

/// Joint rotation (radians) for one depth value in `0.0..=1.0`.
///
/// Negative X rotation pitches a downward bone forward (+Z). The thigh/shin
/// pair was chosen so the ankle stays near the floor at the bottom:
/// hip drop 0.36 m, thigh −75.6°, shin +105°, foot −27°.
fn joint_angle(role: BoneRole, depth: f32, pose_arms: bool) -> Option<f32> {
    let angle = match role {
        BoneRole::Hips => -0.10 * depth,
        BoneRole::Spine => -0.12 * depth,
        BoneRole::Chest => -0.04 * depth,
        BoneRole::Head => 0.16 * depth,
        BoneRole::LeftThigh | BoneRole::RightThigh => -1.32 * depth,
        BoneRole::LeftShin | BoneRole::RightShin => 1.83 * depth,
        BoneRole::LeftFoot | BoneRole::RightFoot => -0.47 * depth,
        BoneRole::LeftUpperArm | BoneRole::RightUpperArm if pose_arms => -0.95 - 0.09 * depth,
        BoneRole::LeftForeArm | BoneRole::RightForeArm if pose_arms => -1.52 - 0.08 * depth,
        _ => return None,
    };
    Some(angle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joints_rest_at_zero_depth() {
        assert_eq!(joint_angle(BoneRole::LeftThigh, 0.0, true), Some(0.0));
        assert_eq!(joint_angle(BoneRole::LeftShin, 0.0, true), Some(0.0));
        assert_eq!(joint_angle(BoneRole::Hips, 0.0, true), Some(0.0));
    }

    #[test]
    fn knees_bend_and_arms_hold_only_when_requested() {
        let thigh = joint_angle(BoneRole::LeftThigh, 1.0, true).unwrap();
        let shin = joint_angle(BoneRole::LeftShin, 1.0, true).unwrap();
        assert!(thigh < 0.0);
        assert!(shin > 0.0);
        assert!(joint_angle(BoneRole::LeftUpperArm, 1.0, true).is_some());
        assert_eq!(joint_angle(BoneRole::LeftUpperArm, 1.0, false), None);
    }

    #[test]
    fn an_empty_rig_is_not_complete() {
        assert!(!AvatarRig::default().is_complete());
        assert_eq!(AvatarRig::default().bound_count(), 0);
    }
}

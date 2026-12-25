//! Procedural squat animation for whichever humanoid is active.
//!
//! The built-in asset deliberately ships without a baked animation clip. The
//! same joint curves drive the placeholder and any external humanoid whose
//! bone names map onto `BoneRole`s. Local transforms are reset from the bind
//! pose every frame, so nothing accumulates and an avatar swap is clean.

use std::collections::{BTreeMap, HashMap};

use bevy::ecs::hierarchy::ChildOf;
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

/// Where the procedural hip drop is applied.
///
/// Standard humanoids put the hips at the root of the limb hierarchy, so the
/// drop is simply a translation on the `Hips` bone converted into its parent
/// frame. Some rigs (Rigify exports) split deform bones and control bones into
/// parallel chains: `Hips` then is not an ancestor of the thighs or arms, so
/// dropping only the spine would leave the limbs floating. In that case the
/// drop is applied to the lowest common ancestor of all bound bones instead,
/// using the transform captured at bind time so the ancestor's own rest pose
/// is preserved.
#[derive(Debug, Clone, Copy)]
struct HipDropTarget {
    entity: Entity,
    base_translation: Vec3,
    /// Unit vector in the target's parent frame that points world-down.
    local_drop_direction: Vec3,
}

/// Joints discovered in the active scene.
#[derive(Resource, Debug, Default)]
pub struct AvatarRig {
    bones: BTreeMap<BoneRole, BoneState>,
    arms_posed: bool,
    hip_drop_target: Option<HipDropTarget>,
}

impl AvatarRig {
    /// Clears bindings when a new scene is requested.
    pub fn reset(&mut self) {
        self.bones.clear();
        self.arms_posed = false;
        self.hip_drop_target = None;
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
        query: &Query<(Entity, Option<&Name>, &Transform, Option<&ChildOf>)>,
    ) -> usize {
        let mut named: HashMap<&str, Entity> = HashMap::new();
        let mut parents: HashMap<Entity, Entity> = HashMap::new();
        let mut rotations: HashMap<Entity, Quat> = HashMap::new();
        let mut translations: HashMap<Entity, Vec3> = HashMap::new();
        for (entity, name, transform, parent) in query.iter() {
            if let Some(name) = name {
                named.entry(name.as_str()).or_insert(entity);
            }
            rotations.insert(entity, transform.rotation);
            translations.insert(entity, transform.translation);
            if let Some(parent) = parent {
                parents.insert(entity, parent.parent());
            }
        }

        let mut bound = 0;
        for role in BoneRole::ALL {
            if self.bones.contains_key(&role) {
                continue;
            }
            let Some(expected) = skeleton.node_name(role) else {
                continue;
            };
            let Some(&entity) = named.get(expected) else {
                continue;
            };
            let (Some(&rotation), Some(&translation)) =
                (rotations.get(&entity), translations.get(&entity))
            else {
                continue;
            };
            self.bones.insert(
                role,
                BoneState {
                    entity,
                    translation,
                    rotation,
                },
            );
            bound += 1;
        }

        if self.hip_drop_target.is_none() && self.is_complete() {
            self.hip_drop_target =
                compute_hip_drop_target(&self.bones, &parents, &rotations, &translations);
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
        }
        if let Some(target) = self.hip_drop_target
            && let Ok(mut transform) = transforms.get_mut(target.entity)
        {
            transform.translation = target.base_translation
                + target.local_drop_direction * (hip_drop(exercise) * progress);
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

/// Whether `ancestor` is `node` or one of its parents.
fn is_ancestor(ancestor: Entity, mut node: Entity, parents: &HashMap<Entity, Entity>) -> bool {
    loop {
        if node == ancestor {
            return true;
        }
        let Some(&parent) = parents.get(&node) else {
            return false;
        };
        if parent == node {
            return false;
        }
        node = parent;
    }
}

/// Lowest ancestor of `start` that is an ancestor of every entity in `others`.
fn lowest_common_ancestor(
    start: Entity,
    others: &[Entity],
    parents: &HashMap<Entity, Entity>,
) -> Option<Entity> {
    let mut candidate = Some(start);
    while let Some(entity) = candidate {
        if others
            .iter()
            .all(|other| is_ancestor(entity, *other, parents))
        {
            return Some(entity);
        }
        candidate = parents.get(&entity).copied();
    }
    None
}

/// World rotation of `entity`'s parent frame, accumulated from the local
/// rest rotations of all ancestors.
fn parent_world_rotation(
    entity: Entity,
    parents: &HashMap<Entity, Entity>,
    rotations: &HashMap<Entity, Quat>,
) -> Quat {
    let mut chain = Vec::new();
    let mut current = parents.get(&entity).copied();
    while let Some(ancestor) = current {
        if let Some(rotation) = rotations.get(&ancestor) {
            chain.push(*rotation);
        }
        let parent = parents.get(&ancestor).copied();
        if parent == Some(ancestor) {
            break;
        }
        current = parent;
    }
    let mut world = Quat::IDENTITY;
    for rotation in chain.iter().rev() {
        world *= *rotation;
    }
    world
}

fn compute_hip_drop_target(
    bones: &BTreeMap<BoneRole, BoneState>,
    parents: &HashMap<Entity, Entity>,
    rotations: &HashMap<Entity, Quat>,
    translations: &HashMap<Entity, Vec3>,
) -> Option<HipDropTarget> {
    let hips = bones.get(&BoneRole::Hips)?.entity;
    let limb_roots: Vec<Entity> = [
        BoneRole::LeftThigh,
        BoneRole::RightThigh,
        BoneRole::LeftUpperArm,
        BoneRole::RightUpperArm,
    ]
    .into_iter()
    .filter_map(|role| bones.get(&role).map(|state| state.entity))
    .collect();
    let hips_is_limb_ancestor = limb_roots
        .iter()
        .all(|limb| is_ancestor(hips, *limb, parents));
    let target = if hips_is_limb_ancestor {
        hips
    } else {
        let bound: Vec<Entity> = bones.values().map(|state| state.entity).collect();
        lowest_common_ancestor(hips, &bound, parents).unwrap_or(hips)
    };
    let world_rotation = parent_world_rotation(target, parents, rotations);
    let local_drop_direction = world_rotation.inverse() * Vec3::NEG_Y;
    Some(HipDropTarget {
        entity: target,
        base_translation: translations.get(&target).copied().unwrap_or(Vec3::ZERO),
        local_drop_direction,
    })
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
/// Rotation is local-X. For downward-pointing bones (thighs/shins) a negative
/// angle pitches them forward (+Z); for upward-pointing torso bones
/// (`Hips`/`Spine`/`Chest`/`Head`) a positive angle pitches the top forward
/// (+Z) and a negative angle leans backward (-Z). The thigh/shin pair was
/// chosen so the ankle stays near the floor at the bottom: hip drop 0.36 m,
/// thigh -75.6 deg, shin +105 deg, foot -27 deg.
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
/// nearly vertical), the right leg trails behind, the torso hinges forward
/// slightly and the head counter-rotates back to keep the gaze level while
/// the arms hold the dumbbells at the sides.
///
/// The torso curves assume the common humanoid rig layout where `Hips`,
/// `Spine`, `Chest` and `Head` point up along +Y with local X aligned to the
/// world +X (verified against the built-in placeholder, the MMD export
/// `yixuan_clean.glb`, and the Rigify export `raiden_clean.fixed.glb`).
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
            // Upward torso bones: +X pitches forward (+Z); the head
            // counter-rotates back so the gaze stays roughly level.
            BoneRole::Hips => Some(0.08 * progress),
            BoneRole::Spine => Some(0.06 * progress),
            BoneRole::Chest => Some(0.02 * progress),
            BoneRole::Head => Some(-0.10 * progress),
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
        BoneRole::Hips => 0.10 * progress,
        BoneRole::Spine => 0.12 * progress,
        BoneRole::Chest => 0.04 * progress,
        BoneRole::Head => -0.16 * progress,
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
    use std::f32::consts::FRAC_PI_2;

    use bevy::ecs::system::SystemState;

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
    fn torso_hinges_forward_and_head_counter_tilts_in_both_leg_exercises() {
        for exercise in [ExerciseId::GobletSquat, ExerciseId::ReverseLunge] {
            let hips = joint_angle(exercise, BoneRole::Hips, 1.0, false).unwrap();
            let spine = joint_angle(exercise, BoneRole::Spine, 1.0, false).unwrap();
            let chest = joint_angle(exercise, BoneRole::Chest, 1.0, false).unwrap();
            let head = joint_angle(exercise, BoneRole::Head, 1.0, false).unwrap();
            assert!(hips > 0.0, "{exercise:?} hip hinge should lean forward");
            assert!(spine > 0.0, "{exercise:?} spine should lean forward");
            assert!(chest > 0.0, "{exercise:?} chest should lean forward");
            assert!(
                head < 0.0,
                "{exercise:?} head should counter-tilt back to keep the gaze level"
            );
            assert!(
                hips + spine + chest + head > 0.0,
                "{exercise:?} net torso/head still pitches slightly forward"
            );
        }
        // Leg convention stays: thigh negative swings forward, shin positive
        // folds the knee back.
        for exercise in [ExerciseId::GobletSquat, ExerciseId::ReverseLunge] {
            let thigh = joint_angle(exercise, BoneRole::LeftThigh, 1.0, false).unwrap();
            let shin = joint_angle(exercise, BoneRole::LeftShin, 1.0, false).unwrap();
            assert!(thigh < 0.0, "{exercise:?} thigh forward");
            assert!(shin > 0.0, "{exercise:?} knee folds");
        }
    }

    #[test]
    fn empty_rig_is_not_complete() {
        assert!(!AvatarRig::default().is_complete());
        assert_eq!(AvatarRig::default().bound_count(), 0);
    }

    #[test]
    fn standard_hips_ancestor_drops_itself_in_the_parent_frame() {
        let mut world = World::new();
        let armature = world.spawn_empty().id();
        let hips = world.spawn_empty().id();
        let spine = world.spawn_empty().id();
        let left_thigh = world.spawn_empty().id();
        let right_thigh = world.spawn_empty().id();
        let left_arm = world.spawn_empty().id();
        let right_arm = world.spawn_empty().id();
        let parents = HashMap::from([
            (hips, armature),
            (spine, hips),
            (left_thigh, hips),
            (right_thigh, hips),
            (left_arm, hips),
            (right_arm, hips),
        ]);
        let mut rotations = HashMap::from([(armature, Quat::from_rotation_x(-FRAC_PI_2))]);
        let base = Vec3::new(0.0, 0.5, 0.25);
        let translations = HashMap::from([(hips, base), (armature, Vec3::ZERO)]);
        let bones: BTreeMap<BoneRole, BoneState> = [
            (BoneRole::Hips, hips),
            (BoneRole::Spine, spine),
            (BoneRole::LeftThigh, left_thigh),
            (BoneRole::RightThigh, right_thigh),
            (BoneRole::LeftUpperArm, left_arm),
            (BoneRole::RightUpperArm, right_arm),
        ]
        .into_iter()
        .map(|(role, entity)| {
            (
                role,
                BoneState {
                    entity,
                    translation: Vec3::ZERO,
                    rotation: Quat::IDENTITY,
                },
            )
        })
        .collect();

        let target = compute_hip_drop_target(&bones, &parents, &rotations, &translations)
            .expect("hip drop target");
        assert_eq!(target.entity, hips);
        assert_eq!(target.base_translation, base);
        // Parent has -90 deg X: world-down (0,-1,0) maps to local -Z.
        assert!((target.local_drop_direction - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5);

        rotations.insert(armature, Quat::IDENTITY);
        let flat = compute_hip_drop_target(&bones, &parents, &rotations, &translations)
            .expect("hip drop target");
        assert!((flat.local_drop_direction - Vec3::NEG_Y).length() < 1e-5);
    }

    #[test]
    fn parallel_rigify_chains_fall_back_to_the_lowest_common_ancestor() {
        let mut world = World::new();
        let character_rig = world.spawn_empty().id();
        let root_branch = world.spawn_empty().id();
        let torso_branch = world.spawn_empty().id();
        let hips = world.spawn_empty().id();
        let spine = world.spawn_empty().id();
        let left_thigh = world.spawn_empty().id();
        let right_thigh = world.spawn_empty().id();
        let left_arm = world.spawn_empty().id();
        let right_arm = world.spawn_empty().id();
        let parents = HashMap::from([
            (root_branch, character_rig),
            (hips, root_branch),
            (spine, hips),
            (torso_branch, character_rig),
            (left_thigh, torso_branch),
            (right_thigh, torso_branch),
            (left_arm, torso_branch),
            (right_arm, torso_branch),
        ]);
        let rotations = HashMap::from([
            (root_branch, Quat::from_rotation_x(-FRAC_PI_2)),
            (torso_branch, Quat::from_rotation_x(-FRAC_PI_2)),
        ]);
        let rig_base = Vec3::ZERO;
        let translations =
            HashMap::from([(character_rig, rig_base), (hips, Vec3::new(0.0, 0.99, 0.0))]);
        let bones: BTreeMap<BoneRole, BoneState> = [
            (BoneRole::Hips, hips),
            (BoneRole::Spine, spine),
            (BoneRole::LeftThigh, left_thigh),
            (BoneRole::RightThigh, right_thigh),
            (BoneRole::LeftUpperArm, left_arm),
            (BoneRole::RightUpperArm, right_arm),
        ]
        .into_iter()
        .map(|(role, entity)| {
            (
                role,
                BoneState {
                    entity,
                    translation: Vec3::ZERO,
                    rotation: Quat::IDENTITY,
                },
            )
        })
        .collect();

        assert!(!is_ancestor(hips, left_thigh, &parents));
        let target = compute_hip_drop_target(&bones, &parents, &rotations, &translations)
            .expect("hip drop target");
        assert_eq!(target.entity, character_rig);
        assert_eq!(target.base_translation, rig_base);
        // The LCA's parent is the asset root (identity), so world-down is
        // local -Y; the broken chain's -90 deg root below it must not matter.
        assert!((target.local_drop_direction - Vec3::NEG_Y).length() < 1e-5);
    }

    #[test]
    fn animate_exercise_offsets_the_drop_target_from_its_bind_translation() {
        let mut world = World::new();
        let target = world.spawn(Transform::from_xyz(1.0, 2.0, 3.0)).id();
        let mut state = SystemState::<Query<&mut Transform>>::new(&mut world);
        let mut rig = AvatarRig {
            bones: BTreeMap::new(),
            arms_posed: false,
            hip_drop_target: Some(HipDropTarget {
                entity: target,
                base_translation: Vec3::new(1.0, 2.0, 3.0),
                local_drop_direction: Vec3::NEG_Y,
            }),
        };
        {
            let mut transforms = state.get_mut(&mut world).expect("query");
            rig.animate_exercise(ExerciseId::GobletSquat, 2.0, 4.0, false, &mut transforms);
        }
        let transform = world.get::<Transform>(target).expect("target transform");
        assert!((transform.translation - Vec3::new(1.0, 2.0 - 0.36, 3.0)).length() < 1e-5);

        rig.reset();
        assert!(rig.hip_drop_target.is_none());
    }
}

//! Canonical humanoid retargeting for whichever humanoid is active.
//!
//! The built-in asset deliberately ships without a baked animation clip. The
//! five exercise curves live in [`crate::avatar::pose`] as canonical-space
//! poses. At bind time this module calibrates each bound bone's rest world
//! direction and local frame from the scene hierarchy, so the same canonical
//! pose drives vertical-arm placeholders, MMD A-poses with arbitrary bone roll
//! and Mixamo/Rigify T-poses alike.
//!
//! Every frame the driver consumes a [`PoseTrack`], computes the canonical
//! absolute orientation of each bone, converts it to a world-space delta from
//! that bone's rest pose, and finally writes the local rotation Bevy expects.
//! Local transforms are reset from the bind pose first, so nothing accumulates
//! and an avatar swap is clean.

use std::collections::{BTreeMap, HashMap};

use bevy::ecs::hierarchy::ChildOf;
use bevy::prelude::*;
use raiden_avatar::springbone::SpringChainSpec;
use raiden_avatar::{BoneRole, SkeletonProfile};
use raiden_exercise::ExerciseId;

use crate::avatar::pose::{
    CanonicalPose, PoseTrack, ProceduralPoseTrack, ROLE_COUNT, canonical_direction,
    canonical_parent, finger_flexion_angles, normalize_or_identity, role_index,
};
use crate::avatar::springbone::{CoreBoneRest, SpringBoneRuntime};

/// One bound joint plus the rest pose data captured at bind time.
#[derive(Debug, Clone, Copy)]
struct BoneState {
    entity: Entity,
    translation: Vec3,
    rotation: Quat,
    /// World rotation of this bone in the rest pose.
    rest_world_rotation: Quat,
    /// Shortest-arc rotation from the canonical bone direction to the actual
    /// rest bone direction (world space).
    alignment: Quat,
    /// World rotation of the actual parent node in the rest pose.
    parent_world_rotation: Quat,
    /// Nearest ancestor that is also one of the bound roles (through any
    /// unanimated intermediate nodes such as MMD `腕捩`/`手捩` twist bones).
    nearest_bound_ancestor: Option<BoneRole>,
    /// Palm-ward flexion axis for a finger phalanx, expressed in this bone's
    /// rest local frame. Zero for non-finger roles.
    finger_flex_axis: Vec3,
    /// Palm normal (thumb opposition axis) in this bone's rest local frame.
    /// Zero for non-finger roles.
    finger_opposition_axis: Vec3,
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
    hip_drop_target: Option<HipDropTarget>,
    spring: SpringBoneRuntime,
}

/// Rest-pose world transforms recomputed while (re)binding bones.
struct RestWorld<'a> {
    parents: &'a HashMap<Entity, Entity>,
    rotations: &'a HashMap<Entity, Quat>,
    translations: &'a HashMap<Entity, Vec3>,
    cache: HashMap<Entity, (Vec3, Quat)>,
}

impl<'a> RestWorld<'a> {
    fn new(
        parents: &'a HashMap<Entity, Entity>,
        rotations: &'a HashMap<Entity, Quat>,
        translations: &'a HashMap<Entity, Vec3>,
    ) -> Self {
        Self {
            parents,
            rotations,
            translations,
            cache: HashMap::new(),
        }
    }

    /// World position and rotation of `root` in the rest pose.
    fn pose_of(&mut self, root: Entity) -> (Vec3, Quat) {
        if let Some(&cached) = self.cache.get(&root) {
            return cached;
        }
        let mut path = Vec::new();
        let mut current = root;
        let mut guard = 0;
        while !self.cache.contains_key(&current) {
            path.push(current);
            guard += 1;
            if guard > 512 {
                break;
            }
            match self.parents.get(&current).copied() {
                Some(parent) if parent != current => current = parent,
                _ => break,
            }
        }
        let (mut position, mut rotation) = self
            .cache
            .get(&current)
            .copied()
            .unwrap_or((Vec3::ZERO, Quat::IDENTITY));
        for &node in path.iter().rev() {
            if node == current && self.cache.contains_key(&node) {
                continue;
            }
            let local_translation = self.translations.get(&node).copied().unwrap_or(Vec3::ZERO);
            let local_rotation =
                normalize_or_identity(self.rotations.get(&node).copied().unwrap_or(Quat::IDENTITY));
            position += rotation * local_translation;
            rotation = normalize_or_identity(rotation * local_rotation);
            self.cache.insert(node, (position, rotation));
        }
        self.cache
            .get(&root)
            .copied()
            .unwrap_or((Vec3::ZERO, Quat::IDENTITY))
    }

    fn position(&mut self, entity: Entity) -> Vec3 {
        self.pose_of(entity).0
    }

    fn rotation(&mut self, entity: Entity) -> Quat {
        self.pose_of(entity).1
    }
}

impl AvatarRig {
    /// Clears bindings when a new scene is requested.
    pub fn reset(&mut self) {
        self.bones.clear();
        self.hip_drop_target = None;
        self.spring.reset();
    }

    /// Number of mapped joints, useful for status messages.
    pub fn bound_count(&self) -> usize {
        self.bones.len()
    }

    /// Number of bound secondary spring chains.
    pub fn spring_chain_count(&self) -> usize {
        self.spring.chain_count()
    }

    /// Number of joints driven by the spring chains.
    pub fn spring_joint_count(&self) -> usize {
        self.spring.joint_count()
    }

    /// Last spring-chain update CPU time in milliseconds.
    pub fn last_spring_update_ms(&self) -> f32 {
        self.spring.last_update_ms()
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
        spring_chains: &[SpringChainSpec],
        query: &Query<(Entity, Option<&Name>, &Transform, Option<&ChildOf>)>,
    ) -> usize {
        let mut named: HashMap<&str, Entity> = HashMap::new();
        let mut parents: HashMap<Entity, Entity> = HashMap::new();
        let mut rotations: HashMap<Entity, Quat> = HashMap::new();
        let mut translations: HashMap<Entity, Vec3> = HashMap::new();
        let mut locals: HashMap<Entity, (Vec3, Quat)> = HashMap::new();
        for (entity, name, transform, parent) in query.iter() {
            if let Some(name) = name {
                named.entry(name.as_str()).or_insert(entity);
            }
            rotations.insert(entity, transform.rotation);
            translations.insert(entity, transform.translation);
            locals.insert(
                entity,
                (
                    transform.translation,
                    normalize_or_identity(transform.rotation),
                ),
            );
            if let Some(parent) = parent {
                let parent = parent.parent();
                if parent != entity {
                    parents.insert(entity, parent);
                }
            }
        }
        // Bound bones may already be posed by an earlier frame. Their rest
        // locals were captured once and are the source of truth for rest-pose
        // calibration, never the currently animated transforms.
        for state in self.bones.values() {
            rotations.insert(state.entity, state.rotation);
            translations.insert(state.entity, state.translation);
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
                    rotation: normalize_or_identity(rotation),
                    rest_world_rotation: Quat::IDENTITY,
                    alignment: Quat::IDENTITY,
                    parent_world_rotation: Quat::IDENTITY,
                    nearest_bound_ancestor: None,
                    finger_flex_axis: Vec3::ZERO,
                    finger_opposition_axis: Vec3::ZERO,
                },
            );
            bound += 1;
        }

        if bound > 0 || self.hip_drop_target.is_none() {
            self.calibrate(skeleton, &named, &parents, &rotations, &translations);
        }

        if self.hip_drop_target.is_none() && self.is_complete() {
            self.hip_drop_target =
                compute_hip_drop_target(&self.bones, &parents, &rotations, &translations);
        }

        if !spring_chains.is_empty() {
            self.spring
                .bind_missing(spring_chains, &named, &locals, &parents);
            if self.spring.chain_count() > 0 && self.spring.needs_collider_setup() {
                let mut world = RestWorld::new(&parents, &rotations, &translations);
                let mut core = HashMap::new();
                for role in [
                    BoneRole::Hips,
                    BoneRole::Spine,
                    BoneRole::Chest,
                    BoneRole::Neck,
                    BoneRole::Head,
                    BoneRole::LeftThigh,
                    BoneRole::LeftShin,
                    BoneRole::RightThigh,
                    BoneRole::RightShin,
                ] {
                    if let Some(state) = self.bones.get(&role) {
                        let entity = state.entity;
                        let position = world.position(entity);
                        let rotation = world.rotation(entity);
                        core.insert(
                            role,
                            CoreBoneRest {
                                entity,
                                position,
                                rotation,
                            },
                        );
                    }
                }
                self.spring.configure_colliders(&core, &parents);
            }
        }
        bound
    }

    /// Derives each bound bone's rest world rotation, alignment and parent
    /// relation from the hierarchy. Safe to call again when late nodes bind,
    /// because `rotations`/`translations` carry captured rest locals for every
    /// already-bound bone.
    fn calibrate(
        &mut self,
        skeleton: &SkeletonProfile,
        named: &HashMap<&str, Entity>,
        parents: &HashMap<Entity, Entity>,
        rotations: &HashMap<Entity, Quat>,
        translations: &HashMap<Entity, Vec3>,
    ) {
        let role_entities: BTreeMap<BoneRole, Entity> = BoneRole::ALL
            .into_iter()
            .filter_map(|role| {
                let name = skeleton.node_name(role)?;
                let entity = named.get(name).copied()?;
                Some((role, entity))
            })
            .collect();
        let bound_entities: HashMap<Entity, BoneRole> = self
            .bones
            .iter()
            .map(|(role, state)| (state.entity, *role))
            .collect();

        let mut world = RestWorld::new(parents, rotations, translations);
        let mut alignments: BTreeMap<BoneRole, Quat> = BTreeMap::new();
        for role in BoneRole::ALL {
            let Some(&entity) = role_entities.get(&role) else {
                continue;
            };
            let alignment =
                compute_alignment(role, entity, &role_entities, &mut world, &alignments);
            alignments.insert(role, normalize_or_identity(alignment));
        }

        // Fingers are not aligned to a shared canonical vector: doing so would
        // collapse each hand's natural fan and thumb spread. Instead derive the
        // actual palm normal from the rest geometry and let each phalanx flex
        // around its own rest-pose flexion axis.
        let left_palm = compute_palm_normal(true, &role_entities, &mut world)
            .unwrap_or_else(|| fallback_palm_normal(BoneRole::LeftHand, &alignments));
        let right_palm = compute_palm_normal(false, &role_entities, &mut world)
            .unwrap_or_else(|| fallback_palm_normal(BoneRole::RightHand, &alignments));

        for (role, state) in self.bones.iter_mut() {
            let entity = state.entity;
            let rest_world_rotation = normalize_or_identity(world.rotation(entity));
            let parent_entity = parents.get(&entity).copied();
            let parent_world_rotation = parent_entity
                .map(|parent| world.rotation(parent))
                .unwrap_or(Quat::IDENTITY);
            let nearest_bound_ancestor = parent_entity
                .and_then(|parent| nearest_bound_ancestor(parent, parents, &bound_entities));
            state.rest_world_rotation = rest_world_rotation;
            state.alignment = alignments
                .get(role)
                .copied()
                .map(normalize_or_identity)
                .unwrap_or(Quat::IDENTITY);
            state.parent_world_rotation = normalize_or_identity(parent_world_rotation);
            state.nearest_bound_ancestor = nearest_bound_ancestor;
            if role.is_finger() {
                let palm_normal = if role.is_left_finger() {
                    left_palm
                } else {
                    right_palm
                };
                let flex_world =
                    finger_flex_axis_world(*role, &role_entities, &mut world, palm_normal);
                let inverse_rest = rest_world_rotation.inverse();
                state.finger_flex_axis = normalize_or_zero(inverse_rest * flex_world);
                state.finger_opposition_axis = normalize_or_zero(inverse_rest * palm_normal);
            } else {
                state.finger_flex_axis = Vec3::ZERO;
                state.finger_opposition_axis = Vec3::ZERO;
            }
        }
    }

    /// Applies one frame sampled from `track`.
    ///
    /// This is the only animation entry point the screens use: the driver
    /// consumes a [`PoseTrack`] and never knows whether the frames come from
    /// procedural curves or an offline clip.
    pub fn animate_track(
        &mut self,
        track: &dyn PoseTrack,
        elapsed: f32,
        dt: f32,
        playing: bool,
        transforms: &mut Query<&mut Transform>,
    ) {
        let pose = track.sample(elapsed);
        self.apply_pose(&pose, transforms);
        if playing {
            self.spring.step(dt, transforms);
        }
    }

    /// Applies one frame with the exercise's own procedural track.
    pub fn animate_for(
        &mut self,
        exercise: ExerciseId,
        elapsed: f32,
        dt: f32,
        playing: bool,
        transforms: &mut Query<&mut Transform>,
    ) {
        let track = ProceduralPoseTrack::new(exercise);
        self.animate_track(&track, elapsed, dt, playing, transforms);
    }

    /// Retargets one canonical pose onto the bound skeleton.
    fn apply_pose(&self, pose: &CanonicalPose, transforms: &mut Query<&mut Transform>) {
        debug_assert!(
            pose.is_numerically_valid(),
            "pose tracks must emit finite unit quaternions"
        );
        // Canonical absolute orientation of every role in world space. Local
        // canonical rotations are composed through the canonical parent chain;
        // roles missing from the active skeleton keep identity so their bound
        // descendants still inherit the nearest present ancestor's rotation.
        let mut absolute = [Quat::IDENTITY; ROLE_COUNT];
        for role in BoneRole::ALL {
            let local = if self.bones.contains_key(&role) {
                normalize_or_identity(pose.rotation(role))
            } else {
                Quat::IDENTITY
            };
            let parent_rotation = canonical_parent(role)
                .map(|parent| absolute[role_index(parent)])
                .unwrap_or(Quat::IDENTITY);
            absolute[role_index(role)] = normalize_or_identity(parent_rotation * local);
        }

        // World-space rotation delta from the actual rest pose to the canonical
        // target. `alignment` maps the canonical rest direction to the actual
        // rest direction, so multiplying by its inverse cancels the rest pose
        // (including T/A-pose and arbitrary local bone roll). Feet/toes use
        // identity alignment, so their canonical rotation is a pure delta from
        // the model's natural standing pose.
        let mut world_delta = [Quat::IDENTITY; ROLE_COUNT];
        for (role, state) in &self.bones {
            let canonical = absolute[role_index(*role)];
            let alignment_inverse = normalize_or_identity(state.alignment).conjugate();
            world_delta[role_index(*role)] = normalize_or_identity(canonical * alignment_inverse);
        }

        let hip_drop = if pose.hip_drop.is_finite() {
            pose.hip_drop
        } else {
            0.0
        };

        for (role, state) in &self.bones {
            let Ok(mut transform) = transforms.get_mut(state.entity) else {
                continue;
            };
            transform.translation = state.translation;

            if role.is_finger() {
                // Preserve the skeleton's own rest local rotation (finger fan,
                // thumb spread and bone roll) and apply the grip as an
                // incremental bend around the rest-pose anatomical axes.
                let (bend, opposition) =
                    finger_flexion_angles(*role, pose.left_grip, pose.right_grip);
                let flex = if bend.abs() > 1e-8 && state.finger_flex_axis.length_squared() > 1e-8 {
                    Quat::from_axis_angle(state.finger_flex_axis, bend)
                } else {
                    Quat::IDENTITY
                };
                let delta = if opposition.abs() > 1e-8
                    && state.finger_opposition_axis.length_squared() > 1e-8
                {
                    Quat::from_axis_angle(state.finger_opposition_axis, opposition) * flex
                } else {
                    flex
                };
                transform.rotation = normalize_or_identity(state.rotation * delta);
                continue;
            }

            let parent_target_world = match state.nearest_bound_ancestor {
                Some(parent_role) => normalize_or_identity(
                    world_delta[role_index(parent_role)]
                        * normalize_or_identity(state.parent_world_rotation),
                ),
                None => normalize_or_identity(state.parent_world_rotation),
            };
            let target_world = normalize_or_identity(
                world_delta[role_index(*role)] * normalize_or_identity(state.rest_world_rotation),
            );
            let local = normalize_or_identity(parent_target_world.conjugate() * target_world);
            transform.rotation = local;
        }

        if let Some(target) = self.hip_drop_target
            && let Ok(mut transform) = transforms.get_mut(target.entity)
        {
            transform.translation =
                target.base_translation + target.local_drop_direction * hip_drop;
        }
    }
}

/// Child roles used to infer a bone's actual rest direction from joint world
/// positions. Terminal roles (hand, head) inherit their parent's alignment
/// instead; feet and toes stay anchored to their own rest pose alignment.
fn segment_child_candidates(role: BoneRole) -> &'static [BoneRole] {
    match role {
        BoneRole::Hips => &[
            BoneRole::Spine,
            BoneRole::Chest,
            BoneRole::Neck,
            BoneRole::Head,
        ],
        BoneRole::Spine => &[BoneRole::Chest, BoneRole::Neck, BoneRole::Head],
        BoneRole::Chest => &[BoneRole::Neck, BoneRole::Head],
        BoneRole::Neck => &[BoneRole::Head],
        BoneRole::LeftShoulder => &[BoneRole::LeftUpperArm],
        BoneRole::LeftUpperArm => &[BoneRole::LeftForeArm],
        BoneRole::LeftForeArm => &[BoneRole::LeftHand],
        BoneRole::LeftHand => &[
            BoneRole::LeftMiddle1,
            BoneRole::LeftIndex1,
            BoneRole::LeftRing1,
            BoneRole::LeftPinky1,
        ],
        BoneRole::LeftThumb1 => &[BoneRole::LeftThumb2],
        BoneRole::LeftThumb2 => &[BoneRole::LeftThumb3],
        BoneRole::LeftIndex1 => &[BoneRole::LeftIndex2],
        BoneRole::LeftIndex2 => &[BoneRole::LeftIndex3],
        BoneRole::LeftMiddle1 => &[BoneRole::LeftMiddle2],
        BoneRole::LeftMiddle2 => &[BoneRole::LeftMiddle3],
        BoneRole::LeftRing1 => &[BoneRole::LeftRing2],
        BoneRole::LeftRing2 => &[BoneRole::LeftRing3],
        BoneRole::LeftPinky1 => &[BoneRole::LeftPinky2],
        BoneRole::LeftPinky2 => &[BoneRole::LeftPinky3],
        BoneRole::RightShoulder => &[BoneRole::RightUpperArm],
        BoneRole::RightUpperArm => &[BoneRole::RightForeArm],
        BoneRole::RightForeArm => &[BoneRole::RightHand],
        BoneRole::RightHand => &[
            BoneRole::RightMiddle1,
            BoneRole::RightIndex1,
            BoneRole::RightRing1,
            BoneRole::RightPinky1,
        ],
        BoneRole::RightThumb1 => &[BoneRole::RightThumb2],
        BoneRole::RightThumb2 => &[BoneRole::RightThumb3],
        BoneRole::RightIndex1 => &[BoneRole::RightIndex2],
        BoneRole::RightIndex2 => &[BoneRole::RightIndex3],
        BoneRole::RightMiddle1 => &[BoneRole::RightMiddle2],
        BoneRole::RightMiddle2 => &[BoneRole::RightMiddle3],
        BoneRole::RightRing1 => &[BoneRole::RightRing2],
        BoneRole::RightRing2 => &[BoneRole::RightRing3],
        BoneRole::RightPinky1 => &[BoneRole::RightPinky2],
        BoneRole::RightPinky2 => &[BoneRole::RightPinky3],
        BoneRole::LeftThigh => &[BoneRole::LeftShin],
        BoneRole::LeftShin => &[BoneRole::LeftFoot],
        BoneRole::LeftFoot => &[BoneRole::LeftToe],
        BoneRole::RightThigh => &[BoneRole::RightShin],
        BoneRole::RightShin => &[BoneRole::RightFoot],
        BoneRole::RightFoot => &[BoneRole::RightToe],
        BoneRole::Head
        | BoneRole::LeftToe
        | BoneRole::RightToe
        | BoneRole::LeftThumb3
        | BoneRole::LeftIndex3
        | BoneRole::LeftMiddle3
        | BoneRole::LeftRing3
        | BoneRole::LeftPinky3
        | BoneRole::RightThumb3
        | BoneRole::RightIndex3
        | BoneRole::RightMiddle3
        | BoneRole::RightRing3
        | BoneRole::RightPinky3 => &[],
    }
}

/// Computes the shortest-arc alignment from the canonical rest direction of
/// `role` to its actual rest direction in the active skeleton.
fn compute_alignment(
    role: BoneRole,
    entity: Entity,
    role_entities: &BTreeMap<BoneRole, Entity>,
    world: &mut RestWorld<'_>,
    alignments: &BTreeMap<BoneRole, Quat>,
) -> Quat {
    // Feet and toes are anchored to the model's own standing rest pose instead
    // of being re-aligned to a horizontal canonical `+Z`. High-heeled models
    // have an ankle-to-toe rest vector that slopes down steeply (e.g. -45.7°)
    // while the shoe sole is already flat on the ground; forcing that vector to
    // horizontal would rigidly twist the whole shoe upward. With identity
    // alignment, canonical identity preserves the rest foot (`target =
    // rest_world`), and canonical foot pitch applies only the incremental
    // ankle rotation relative to the standing stance.
    if matches!(
        role,
        BoneRole::LeftFoot | BoneRole::RightFoot | BoneRole::LeftToe | BoneRole::RightToe
    ) {
        return Quat::IDENTITY;
    }
    let canonical = canonical_direction(role).vector();
    let origin = world.position(entity);
    for &child_role in segment_child_candidates(role) {
        let Some(&child_entity) = role_entities.get(&child_role) else {
            continue;
        };
        if child_entity == entity {
            continue;
        }
        let delta = world.position(child_entity) - origin;
        if delta.length_squared() > 1e-8 {
            return rotation_between(canonical, delta.normalize());
        }
    }
    let mut parent = canonical_parent(role);
    while let Some(parent_role) = parent {
        if let Some(&alignment) = alignments.get(&parent_role) {
            return alignment;
        }
        parent = canonical_parent(parent_role);
    }
    Quat::IDENTITY
}

fn normalize_or_zero(vector: Vec3) -> Vec3 {
    if vector.is_finite() && vector.length_squared() > 1e-10 {
        vector.normalize()
    } else {
        Vec3::ZERO
    }
}

/// Rest-pose palm normal for one hand derived from the wrist and finger roots.
///
/// The distal axis runs from the wrist to the middle finger root (falling back
/// to any other non-thumb root) and the radial axis from the index root to the
/// pinky root. Their cross product is the palm normal; handedness selects the
/// palm-ward sign so both hands curl toward the palm rather than the back of
/// the hand. Returns `None` when the geometry is missing or degenerate.
fn compute_palm_normal(
    left: bool,
    role_entities: &BTreeMap<BoneRole, Entity>,
    world: &mut RestWorld<'_>,
) -> Option<Vec3> {
    let hand_role = if left {
        BoneRole::LeftHand
    } else {
        BoneRole::RightHand
    };
    let hand_entity = *role_entities.get(&hand_role)?;
    let wrist = world.position(hand_entity);

    let roots = if left {
        [
            BoneRole::LeftMiddle1,
            BoneRole::LeftIndex1,
            BoneRole::LeftRing1,
            BoneRole::LeftPinky1,
        ]
    } else {
        [
            BoneRole::RightMiddle1,
            BoneRole::RightIndex1,
            BoneRole::RightRing1,
            BoneRole::RightPinky1,
        ]
    };
    let mut distal = None;
    for root in roots {
        if let Some(&entity) = role_entities.get(&root) {
            let delta = world.position(entity) - wrist;
            if delta.length_squared() > 1e-8 {
                distal = Some(delta);
                break;
            }
        }
    }
    let distal = distal?;

    let radial_order = if left {
        [
            BoneRole::LeftIndex1,
            BoneRole::LeftMiddle1,
            BoneRole::LeftRing1,
            BoneRole::LeftPinky1,
        ]
    } else {
        [
            BoneRole::RightIndex1,
            BoneRole::RightMiddle1,
            BoneRole::RightRing1,
            BoneRole::RightPinky1,
        ]
    };
    let mut radial_first = None;
    let mut radial_last = None;
    for root in radial_order {
        if let Some(&entity) = role_entities.get(&root) {
            let position = world.position(entity);
            if radial_first.is_none() {
                radial_first = Some(position);
            }
            radial_last = Some(position);
        }
    }
    let radial = radial_first? - radial_last?;
    let normal = distal.cross(radial);
    if normal.length_squared() <= 1e-10 {
        return None;
    }
    let normal = normal.normalize();
    Some(if left { normal } else { -normal })
}

/// Fallback palm normal when finger geometry is unavailable: the hand's own
/// alignment maps canonical palm `+Z` into the actual rest frame.
fn fallback_palm_normal(hand_role: BoneRole, alignments: &BTreeMap<BoneRole, Quat>) -> Vec3 {
    let alignment = alignments
        .get(&hand_role)
        .copied()
        .map(normalize_or_identity)
        .unwrap_or(Quat::IDENTITY);
    normalize_or_zero(alignment * Vec3::Z)
}

/// Rest-pose world direction of a finger phalanx. Terminal phalanges inherit
/// the direction of the parent joint segment.
fn finger_rest_direction(
    role: BoneRole,
    role_entities: &BTreeMap<BoneRole, Entity>,
    world: &mut RestWorld<'_>,
) -> Option<Vec3> {
    let &entity = role_entities.get(&role)?;
    let origin = world.position(entity);
    for &child_role in segment_child_candidates(role) {
        let Some(&child_entity) = role_entities.get(&child_role) else {
            continue;
        };
        if child_entity == entity {
            continue;
        }
        let delta = world.position(child_entity) - origin;
        if delta.length_squared() > 1e-8 {
            return Some(delta.normalize());
        }
    }
    let parent_role = canonical_parent(role)?;
    let &parent_entity = role_entities.get(&parent_role)?;
    if parent_entity == entity {
        return None;
    }
    let delta = origin - world.position(parent_entity);
    (delta.length_squared() > 1e-8).then(|| delta.normalize())
}

/// World-space flexion axis of one finger joint in the rest pose. Rotating the
/// finger direction around `direction × palm_normal` by a positive angle moves
/// it toward the palm normal.
fn finger_flex_axis_world(
    role: BoneRole,
    role_entities: &BTreeMap<BoneRole, Entity>,
    world: &mut RestWorld<'_>,
    palm_normal: Vec3,
) -> Vec3 {
    let direction = finger_rest_direction(role, role_entities, world).unwrap_or(Vec3::NEG_Y);
    let axis = direction.cross(palm_normal);
    if axis.length_squared() > 1e-8 {
        axis.normalize()
    } else {
        Vec3::NEG_X
    }
}

/// Shortest-arc rotation taking unit vector `from` onto unit vector `to`.
fn rotation_between(from: Vec3, to: Vec3) -> Quat {
    let from = from.normalize();
    let to = to.normalize();
    let dot = from.dot(to).clamp(-1.0, 1.0);
    if dot > 1.0 - 1e-6 {
        Quat::IDENTITY
    } else if dot < -1.0 + 1e-6 {
        let axis = if from.x.abs() < 0.9 {
            from.cross(Vec3::X)
        } else {
            from.cross(Vec3::Y)
        };
        Quat::from_axis_angle(axis.normalize(), std::f32::consts::PI)
    } else {
        let axis = from.cross(to);
        Quat::from_axis_angle(axis.normalize(), dot.acos())
    }
}

/// Nearest ancestor of `node` (including `node` itself) that is a bound role.
fn nearest_bound_ancestor(
    mut node: Entity,
    parents: &HashMap<Entity, Entity>,
    bound: &HashMap<Entity, BoneRole>,
) -> Option<BoneRole> {
    for _ in 0..512 {
        if let Some(role) = bound.get(&node) {
            return Some(*role);
        }
        let parent = parents.get(&node).copied()?;
        if parent == node {
            return None;
        }
        node = parent;
    }
    None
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
        world = normalize_or_identity(world * normalize_or_identity(*rotation));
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

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use bevy::ecs::system::SystemState;

    use super::*;

    fn dummy_bone(entity: Entity) -> BoneState {
        BoneState {
            entity,
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            rest_world_rotation: Quat::IDENTITY,
            alignment: Quat::IDENTITY,
            parent_world_rotation: Quat::IDENTITY,
            nearest_bound_ancestor: None,
            finger_flex_axis: Vec3::ZERO,
            finger_opposition_axis: Vec3::ZERO,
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
        .map(|(role, entity)| (role, dummy_bone(entity)))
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
        .map(|(role, entity)| (role, dummy_bone(entity)))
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
    fn animate_track_offsets_the_drop_target_from_its_bind_translation() {
        let mut world = World::new();
        let target = world.spawn(Transform::from_xyz(1.0, 2.0, 3.0)).id();
        let mut state = SystemState::<Query<&mut Transform>>::new(&mut world);
        let mut rig = AvatarRig {
            bones: BTreeMap::new(),
            hip_drop_target: Some(HipDropTarget {
                entity: target,
                base_translation: Vec3::new(1.0, 2.0, 3.0),
                local_drop_direction: Vec3::NEG_Y,
            }),
            spring: SpringBoneRuntime::default(),
        };
        let track = ProceduralPoseTrack::new(ExerciseId::GobletSquat);
        {
            let mut transforms = state.get_mut(&mut world).expect("query");
            rig.animate_track(
                &track,
                track.cycle_seconds() * 0.5,
                1.0 / 60.0,
                true,
                &mut transforms,
            );
        }
        let transform = world.get::<Transform>(target).expect("target transform");
        assert!((transform.translation - Vec3::new(1.0, 2.0 - 0.36, 3.0)).length() < 1e-5);

        rig.reset();
        assert!(rig.hip_drop_target.is_none());
    }
}

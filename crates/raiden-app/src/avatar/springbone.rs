//! Bevy-side binding and stepping for the pure spring-bone solver.
//!
//! Validation (`raiden-avatar`) already discovered hair/skirt/cloth chains and
//! stored their node names. This module resolves those names on the spawned
//! scene, captures each joint's rest local transform once, estimates simple
//! head/torso/hips/thigh colliders from the bound core bones, and steps the
//! pure solver every animated frame. The resulting local rotations are written
//! straight back to the chain joints; core bones are never touched.
//!
//! Pausing is simply skipping [`SpringBoneRuntime::step`], so velocities and
//! tail positions stay bit-identical for a jump-free resume. [`SpringBoneRuntime::reset`]
//! drops every binding and solver state for avatar swaps and page teardown.

use std::collections::HashMap;
use std::time::Instant;

use bevy::prelude::*;
use raiden_avatar::BoneRole;
use raiden_avatar::springbone::{
    COLLIDER_HEAD, COLLIDER_HIPS, COLLIDER_LEFT_THIGH, COLLIDER_RIGHT_THIGH, COLLIDER_TORSO,
    Collider, ColliderShape, SpringChainKind, SpringChainSolver, SpringChainSpec, SpringJointRest,
};

/// One core bone's rest pose used to estimate collider sizes and positions.
#[derive(Debug, Clone, Copy)]
pub struct CoreBoneRest {
    pub entity: Entity,
    pub position: Vec3,
    pub rotation: Quat,
}

#[derive(Debug, Clone)]
enum ColliderSpecShape {
    Sphere {
        path: Vec<Entity>,
        local_offset: Vec3,
    },
    Capsule {
        a_path: Vec<Entity>,
        b_path: Vec<Entity>,
    },
}

#[derive(Debug, Clone)]
struct ColliderSpec {
    shape: ColliderSpecShape,
    radius: f32,
    mask: u8,
}

#[derive(Debug)]
struct BoundSpringChain {
    #[allow(dead_code, reason = "kept for diagnostics and tests")]
    kind: SpringChainKind,
    solver: SpringChainSolver,
    joints: Vec<Entity>,
    anchor_path: Vec<Entity>,
}

/// Runtime state for every secondary chain of the active avatar.
#[derive(Debug, Default)]
pub struct SpringBoneRuntime {
    chains: Vec<BoundSpringChain>,
    bound: Vec<bool>,
    colliders: Vec<ColliderSpec>,
    frame_colliders: Vec<Collider>,
    last_update_ms: f32,
    joint_count: usize,
}

impl SpringBoneRuntime {
    /// Number of bound chains.
    pub fn chain_count(&self) -> usize {
        self.chains.len()
    }

    /// Number of simulated spring joints.
    pub fn joint_count(&self) -> usize {
        self.joint_count
    }

    /// CPU time of the last spring update in milliseconds.
    pub fn last_update_ms(&self) -> f32 {
        self.last_update_ms
    }

    /// Whether colliders still need to be estimated from the bound core bones.
    pub fn needs_collider_setup(&self) -> bool {
        self.colliders.is_empty()
    }

    /// Drops all chains, colliders and solver state.
    pub fn reset(&mut self) {
        self.chains.clear();
        self.bound.clear();
        self.colliders.clear();
        self.frame_colliders.clear();
        self.last_update_ms = 0.0;
        self.joint_count = 0;
    }

    /// Resolves and captures any not-yet-bound chain specs on `named`.
    ///
    /// Idempotent: already bound specs are skipped. Chains whose nodes are not
    /// all present yet (or whose hierarchy/length is degenerate) are skipped
    /// and retried on a later frame.
    pub fn bind_missing(
        &mut self,
        specs: &[SpringChainSpec],
        named: &HashMap<&str, Entity>,
        locals: &HashMap<Entity, (Vec3, Quat)>,
        parents: &HashMap<Entity, Entity>,
    ) {
        if specs.is_empty() {
            return;
        }
        self.bound.resize(specs.len(), false);
        for (index, spec) in specs.iter().enumerate() {
            if self.bound[index] {
                continue;
            }
            let Some(chain) = build_chain(spec, named, locals, parents) else {
                continue;
            };
            self.bound[index] = true;
            self.joint_count += chain.solver.joint_count();
            self.chains.push(chain);
        }
    }

    /// Estimates simple collider volumes from the bound core bones' rest
    /// spacing. Called once per bind; a placeholder with zero chains never
    /// reaches this path.
    pub fn configure_colliders(
        &mut self,
        core: &HashMap<BoneRole, CoreBoneRest>,
        parents: &HashMap<Entity, Entity>,
    ) {
        if !self.colliders.is_empty() || core.is_empty() {
            return;
        }
        let distance = |left: BoneRole, right: BoneRole| -> Option<f32> {
            let a = core.get(&left)?.position;
            let b = core.get(&right)?.position;
            let value = (a - b).length();
            (value.is_finite() && value > 1e-4).then_some(value)
        };
        if let Some(head) = core.get(&BoneRole::Head) {
            let head_height = distance(BoneRole::Neck, BoneRole::Head).unwrap_or(0.08);
            let radius = (1.15 * head_height).clamp(0.055, 0.16);
            let offset_world = Vec3::Y * (0.9 * head_height);
            let local_offset = head.rotation.inverse() * offset_world;
            self.colliders.push(ColliderSpec {
                shape: ColliderSpecShape::Sphere {
                    path: entity_path(head.entity, parents),
                    local_offset,
                },
                radius,
                mask: COLLIDER_HEAD,
            });
        }
        if let (Some(spine), Some(chest)) = (core.get(&BoneRole::Spine), core.get(&BoneRole::Chest))
            && let Some(spacing) = distance(BoneRole::Spine, BoneRole::Chest)
        {
            self.colliders.push(ColliderSpec {
                shape: ColliderSpecShape::Capsule {
                    a_path: entity_path(spine.entity, parents),
                    b_path: entity_path(chest.entity, parents),
                },
                radius: (0.55 * spacing).clamp(0.045, 0.18),
                mask: COLLIDER_TORSO,
            });
        }
        if let Some(hips) = core.get(&BoneRole::Hips) {
            let hip_spacing = distance(BoneRole::Hips, BoneRole::LeftThigh)
                .into_iter()
                .chain(distance(BoneRole::Hips, BoneRole::RightThigh))
                .fold(0.0_f32, f32::max);
            if hip_spacing > 0.0 {
                self.colliders.push(ColliderSpec {
                    shape: ColliderSpecShape::Sphere {
                        path: entity_path(hips.entity, parents),
                        local_offset: Vec3::ZERO,
                    },
                    radius: (0.70 * hip_spacing).clamp(0.05, 0.16),
                    mask: COLLIDER_HIPS,
                });
            }
        }
        for (thigh_role, shin_role, mask) in [
            (BoneRole::LeftThigh, BoneRole::LeftShin, COLLIDER_LEFT_THIGH),
            (
                BoneRole::RightThigh,
                BoneRole::RightShin,
                COLLIDER_RIGHT_THIGH,
            ),
        ] {
            let (Some(thigh), Some(shin)) = (core.get(&thigh_role), core.get(&shin_role)) else {
                continue;
            };
            let spacing = distance(BoneRole::Hips, thigh_role).unwrap_or(0.1);
            self.colliders.push(ColliderSpec {
                shape: ColliderSpecShape::Capsule {
                    a_path: entity_path(thigh.entity, parents),
                    b_path: entity_path(shin.entity, parents),
                },
                radius: (0.70 * spacing).clamp(0.04, 0.14),
                mask,
            });
        }
        self.frame_colliders.reserve(self.colliders.len());
    }

    /// Steps every chain for `dt` seconds and writes the local rotations onto
    /// their ECS joints. Returns the number of updated joints.
    pub fn step(&mut self, dt: f32, transforms: &mut Query<&mut Transform>) -> usize {
        if self.chains.is_empty() || !dt.is_finite() || dt <= 0.0 {
            return 0;
        }
        let started = Instant::now();
        self.rebuild_colliders(transforms);
        let colliders = &self.frame_colliders;
        for chain in &mut self.chains {
            let anchor = if chain.anchor_path.is_empty() {
                Some((Vec3::ZERO, Quat::IDENTITY))
            } else {
                world_pose_of_path(&chain.anchor_path, transforms)
            };
            let Some((position, rotation)) = anchor else {
                continue;
            };
            let rotations = chain.solver.step(
                raiden_avatar::springbone::AnchorPose { position, rotation },
                dt,
                colliders,
            );
            for (entity, rotation) in chain.joints.iter().zip(rotations) {
                if let Ok(mut transform) = transforms.get_mut(*entity) {
                    transform.rotation = rotation;
                }
            }
        }
        self.last_update_ms = started.elapsed().as_secs_f32() * 1000.0;
        self.joint_count
    }

    fn rebuild_colliders(&mut self, transforms: &mut Query<&mut Transform>) {
        let (specs, active) = (&self.colliders, &mut self.frame_colliders);
        active.clear();
        for spec in specs {
            match &spec.shape {
                ColliderSpecShape::Sphere { path, local_offset } => {
                    if let Some((position, rotation)) = world_pose_of_path(path, transforms) {
                        active.push(Collider {
                            shape: ColliderShape::Sphere {
                                center: position + rotation * *local_offset,
                                radius: spec.radius,
                            },
                            mask: spec.mask,
                        });
                    }
                }
                ColliderSpecShape::Capsule { a_path, b_path } => {
                    if let (Some((a, _)), Some((b, _))) = (
                        world_pose_of_path(a_path, transforms),
                        world_pose_of_path(b_path, transforms),
                    ) {
                        active.push(Collider {
                            shape: ColliderShape::Capsule {
                                a,
                                b,
                                radius: spec.radius,
                            },
                            mask: spec.mask,
                        });
                    }
                }
            }
        }
    }
}

/// Rolling spring update timing exposed to the performance log.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct SpringBoneMetrics {
    pub last_update_ms: f32,
    pub smoothed_update_ms: f32,
    pub chain_count: usize,
    pub joint_count: usize,
}

impl SpringBoneMetrics {
    /// Updates from a rig's latest measurements.
    pub fn record(&mut self, last_update_ms: f32, chain_count: usize, joint_count: usize) {
        self.last_update_ms = if last_update_ms.is_finite() {
            last_update_ms.max(0.0)
        } else {
            0.0
        };
        self.chain_count = chain_count;
        self.joint_count = joint_count;
        if chain_count == 0 || joint_count == 0 {
            self.smoothed_update_ms = 0.0;
        } else if self.smoothed_update_ms <= f32::EPSILON {
            self.smoothed_update_ms = self.last_update_ms;
        } else {
            self.smoothed_update_ms += (self.last_update_ms - self.smoothed_update_ms) * 0.1;
        }
    }
}

fn build_chain(
    spec: &SpringChainSpec,
    named: &HashMap<&str, Entity>,
    locals: &HashMap<Entity, (Vec3, Quat)>,
    parents: &HashMap<Entity, Entity>,
) -> Option<BoundSpringChain> {
    if spec.joints.is_empty() {
        return None;
    }
    let mut entities = Vec::with_capacity(spec.joints.len());
    for name in &spec.joints {
        let entity = *named.get(name.as_str())?;
        entities.push(entity);
    }
    let mut local_rest = Vec::with_capacity(entities.len());
    for &entity in &entities {
        let (translation, rotation) = *locals.get(&entity)?;
        if !translation.is_finite() || !rotation.is_finite() || rotation.length_squared() < 1e-12 {
            return None;
        }
        local_rest.push((translation, rotation.normalize()));
    }
    for index in 1..entities.len() {
        if parents.get(&entities[index]).copied() != Some(entities[index - 1]) {
            return None;
        }
    }
    let count = entities.len();
    let mut rests: Vec<SpringJointRest> = Vec::with_capacity(count);
    let mut previous_length = 0.0_f32;
    let mut previous_direction = Vec3::NEG_Y;
    for index in 0..count {
        let (translation, rotation) = local_rest[index];
        if index + 1 < count {
            let child_translation = local_rest[index + 1].0;
            let length = child_translation.length();
            if !length.is_finite() || length < 1e-4 {
                return None;
            }
            let direction = child_translation / length;
            rests.push(SpringJointRest::new(
                translation,
                rotation,
                length,
                direction,
            ));
            previous_length = length;
            previous_direction = direction;
        } else {
            let (length, direction) = if count >= 2 {
                (previous_length, rotation.inverse() * previous_direction)
            } else {
                let own_length = translation.length();
                let length = if own_length > 1e-3 { own_length } else { 0.05 };
                (length, Vec3::NEG_Y)
            };
            rests.push(SpringJointRest::new(
                translation,
                rotation,
                length,
                direction,
            ));
        }
    }
    let solver = SpringChainSolver::new(spec.kind, rests)?;
    let anchor_path = parents
        .get(&entities[0])
        .copied()
        .map(|anchor| entity_path(anchor, parents))
        .unwrap_or_default();
    Some(BoundSpringChain {
        kind: spec.kind,
        solver,
        joints: entities,
        anchor_path,
    })
}

fn entity_path(entity: Entity, parents: &HashMap<Entity, Entity>) -> Vec<Entity> {
    let mut path = Vec::new();
    let mut current = entity;
    for _ in 0..512 {
        path.push(current);
        let Some(&parent) = parents.get(&current) else {
            break;
        };
        if parent == current {
            break;
        }
        current = parent;
    }
    path.reverse();
    path
}

fn world_pose_of_path(
    path: &[Entity],
    transforms: &mut Query<&mut Transform>,
) -> Option<(Vec3, Quat)> {
    let mut position = Vec3::ZERO;
    let mut rotation = Quat::IDENTITY;
    for &entity in path {
        let (translation, local_rotation) = {
            let transform = transforms.get_mut(entity).ok()?;
            (transform.translation, transform.rotation)
        };
        if !translation.is_finite() || !local_rotation.is_finite() {
            return None;
        }
        let local_rotation = if local_rotation.length_squared() > 1e-12 {
            local_rotation.normalize()
        } else {
            Quat::IDENTITY
        };
        position += rotation * translation;
        rotation = (rotation * local_rotation).normalize();
    }
    Some((position, rotation))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_track_the_latest_update_and_reset_when_chains_disappear() {
        let mut metrics = SpringBoneMetrics::default();
        metrics.record(0.4, 2, 6);
        assert_eq!(metrics.chain_count, 2);
        assert_eq!(metrics.joint_count, 6);
        assert!((metrics.smoothed_update_ms - 0.4).abs() < 1e-6);
        metrics.record(0.0, 0, 0);
        assert_eq!(metrics.smoothed_update_ms, 0.0);
        assert_eq!(metrics.last_update_ms, 0.0);
    }

    #[test]
    fn runtime_reset_drops_all_bindings_and_state() {
        let mut runtime = SpringBoneRuntime::default();
        runtime.reset();
        assert_eq!(runtime.chain_count(), 0);
        assert_eq!(runtime.joint_count(), 0);
        assert_eq!(runtime.last_update_ms(), 0.0);
    }
}

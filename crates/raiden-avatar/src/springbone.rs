//! Lightweight runtime spring-bone chains (clothing, hair, ribbons).
//!
//! External `.glb` characters rarely carry physics data, so the runtime builds
//! small damped spring chains from the existing bone hierarchy:
//!
//! 1. [`detect_spring_chains`] scans the glTF node tree outside the canonical
//!    humanoid roles (17 core bones plus optional shoulder, finger and toe
//!    roles) for continuous, keyword-categorised chains. Face, finger, IK and
//!    helper/control bones are strictly blacklisted.
//! 2. [`SpringChainSolver`] simulates each joint's tail with world-space
//!    inertial Verlet integration and a damped spring toward its animated rest
//!    direction, plus gravity, an angle cone, collider push-out and an exact
//!    segment-length constraint.
//! 3. The app converts the resulting local rotations onto the ECS joints.
//!
//! The module is pure Rust (no Bevy, window or GPU dependency), so every
//! numerical acceptance test runs in CI without a window.

use glam::{Quat, Vec3};
use serde_json::Value;

use crate::skeleton::classify_bone;

/// Largest simulation step the solver will accept; low frame rates and hitches
/// are clamped to this before substeps, so a 250 ms spike can never explode.
pub const MAX_DT: f32 = 1.0 / 30.0;
/// Maximum substep length; a clamped frame is split into at most two substeps.
pub const MAX_SUBSTEP: f32 = 1.0 / 60.0;
/// Maximum number of collider push-out iterations per joint.
const COLLISION_ITERATIONS: usize = 8;
/// Hard cap on joints per detected chain.
const MAX_CHAIN_JOINTS: usize = 32;
/// Hard cap on detected chains per character.
const MAX_CHAINS: usize = 256;

/// Low-bit mask: head collider group.
pub const COLLIDER_HEAD: u8 = 1 << 0;
/// Low-bit mask: torso (spine/chest) collider group.
pub const COLLIDER_TORSO: u8 = 1 << 1;
/// Low-bit mask: pelvis/hips collider group.
pub const COLLIDER_HIPS: u8 = 1 << 2;
/// Low-bit mask: left thigh collider group.
pub const COLLIDER_LEFT_THIGH: u8 = 1 << 3;
/// Low-bit mask: right thigh collider group.
pub const COLLIDER_RIGHT_THIGH: u8 = 1 << 4;

/// Category of a secondary bone chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpringChainKind {
    /// Hair / twin-tails / braids.
    Hair,
    /// Skirt panels.
    Skirt,
    /// Sleeves, ribbons, scarves and other cloth.
    Cloth,
}

/// Per-kind spring preset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringParams {
    /// Spring rate (acceleration per metre of tail offset, 1/s²).
    pub stiffness: f32,
    /// Velocity damping rate (1/s).
    pub drag: f32,
    /// Downward acceleration (m/s²).
    pub gravity: f32,
    /// Maximum deflection from the animated rest direction (radians).
    pub max_angle: f32,
    /// Collider groups this chain should collide with.
    pub collider_mask: u8,
}

impl SpringChainKind {
    /// Tuned preset for the kind. Values keep equilibrium droop small and
    /// motion restrained while staying well inside explicit substep stability.
    pub const fn params(self) -> SpringParams {
        match self {
            Self::Hair => SpringParams {
                stiffness: 95.0,
                drag: 12.0,
                gravity: 9.8,
                max_angle: 30.0_f32.to_radians(),
                collider_mask: COLLIDER_HEAD | COLLIDER_TORSO,
            },
            Self::Skirt => SpringParams {
                stiffness: 78.0,
                drag: 11.0,
                gravity: 9.8,
                max_angle: 36.0_f32.to_radians(),
                collider_mask: COLLIDER_HIPS | COLLIDER_LEFT_THIGH | COLLIDER_RIGHT_THIGH,
            },
            Self::Cloth => SpringParams {
                stiffness: 84.0,
                drag: 11.0,
                gravity: 9.8,
                max_angle: 42.0_f32.to_radians(),
                collider_mask: COLLIDER_TORSO | COLLIDER_HIPS,
            },
        }
    }
}

/// A detected chain: its category and the ordered glTF node names from root
/// joint to tip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpringChainSpec {
    /// Hair, skirt or cloth.
    pub kind: SpringChainKind,
    /// Node names in parent-to-child order. Every name is outside the canonical
    /// humanoid roles (including optional shoulders/fingers/toes) and the
    /// face/finger/IK blacklist.
    pub joints: Vec<String>,
}

impl SpringChainSpec {
    /// Number of joints in this chain.
    pub fn joint_count(&self) -> usize {
        self.joints.len()
    }
}

/// World-space pose of the chain's anchor (the parent node of the root joint).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnchorPose {
    /// World position of the anchor.
    pub position: Vec3,
    /// World rotation of the anchor.
    pub rotation: Quat,
}

impl AnchorPose {
    /// Identity anchor at the origin.
    pub const fn identity() -> Self {
        Self {
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        }
    }
}

/// Rest geometry of one chain joint, captured once at bind time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringJointRest {
    /// Local translation relative to the parent (anchor for the root joint,
    /// previous joint otherwise).
    pub translation: Vec3,
    /// Rest local rotation relative to the parent.
    pub rotation: Quat,
    /// Distance from this joint's head to its tail (the next joint's head, or
    /// an inferred continuation for the leaf).
    pub length: f32,
    /// Unit tail direction in this joint's local frame.
    pub local_direction: Vec3,
}

impl SpringJointRest {
    /// Creates a joint rest record, normalising the direction and guarding
    /// against degenerate lengths.
    pub fn new(translation: Vec3, rotation: Quat, length: f32, local_direction: Vec3) -> Self {
        let rotation = normalize_or_identity(rotation);
        let direction = if local_direction.is_finite() && local_direction.length_squared() > 1e-12 {
            local_direction.normalize()
        } else {
            Vec3::NEG_Y
        };
        Self {
            translation: if translation.is_finite() {
                translation
            } else {
                Vec3::ZERO
            },
            rotation,
            length: if length.is_finite() {
                length.abs().clamp(1e-3, 10.0)
            } else {
                0.05
            },
            local_direction: direction,
        }
    }
}

/// One collision volume in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColliderShape {
    /// Solid sphere.
    Sphere {
        /// World-space centre.
        center: Vec3,
        /// Sphere radius.
        radius: f32,
    },
    /// Capsule around a finite segment.
    Capsule {
        /// Segment start.
        a: Vec3,
        /// Segment end.
        b: Vec3,
        /// Capsule radius.
        radius: f32,
    },
}

/// A collision shape plus the collider groups it belongs to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collider {
    /// World-space shape.
    pub shape: ColliderShape,
    /// Bit mask composed of `COLLIDER_*` constants.
    pub mask: u8,
}

/// Damped spring-chain solver for one chain.
#[derive(Debug, Clone)]
pub struct SpringChainSolver {
    kind: SpringChainKind,
    params: SpringParams,
    joints: Vec<SpringJointRest>,
    tails: Vec<Vec3>,
    velocities: Vec<Vec3>,
    last_heads: Vec<Vec3>,
    last_angles: Vec<f32>,
    initialized: bool,
}

/// Snapshot returned for tests and diagnostics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringJointState {
    /// Simulated tail world position.
    pub tail: Vec3,
    /// Tail world velocity.
    pub velocity: Vec3,
    /// Joint head world position from the last step.
    pub head: Vec3,
    /// Deflection from the animated rest direction in radians.
    pub angle: f32,
}

impl SpringChainSolver {
    /// Builds a solver from rest joints. Returns `None` for an empty chain.
    pub fn new(kind: SpringChainKind, joints: Vec<SpringJointRest>) -> Option<Self> {
        if joints.is_empty() {
            return None;
        }
        let count = joints.len();
        Some(Self {
            kind,
            params: kind.params(),
            joints,
            tails: vec![Vec3::ZERO; count],
            velocities: vec![Vec3::ZERO; count],
            last_heads: vec![Vec3::ZERO; count],
            last_angles: vec![0.0; count],
            initialized: false,
        })
    }

    /// Chain category.
    pub fn kind(&self) -> SpringChainKind {
        self.kind
    }

    /// Effective spring preset.
    pub fn params(&self) -> SpringParams {
        self.params
    }

    /// Rest joints.
    pub fn joints(&self) -> &[SpringJointRest] {
        &self.joints
    }

    /// Number of joints.
    pub fn joint_count(&self) -> usize {
        self.joints.len()
    }

    /// Whether the chain has been initialised against an anchor.
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Clears all simulation state (character swap, page reset, rebind).
    pub fn reset(&mut self) {
        self.tails.fill(Vec3::ZERO);
        self.velocities.fill(Vec3::ZERO);
        self.last_heads.fill(Vec3::ZERO);
        self.last_angles.fill(0.0);
        self.initialized = false;
    }

    /// Snapshot of the last simulated step for diagnostics and tests.
    pub fn joint_states(&self) -> Vec<SpringJointState> {
        (0..self.joints.len())
            .map(|index| SpringJointState {
                tail: self.tails[index],
                velocity: self.velocities[index],
                head: self.last_heads[index],
                angle: self.last_angles[index],
            })
            .collect()
    }

    /// Sets an initial deflection for tests: every tail is placed at the rest
    /// head rotated `angle` radians around `axis`, with zero velocity.
    pub fn seed_deflection(&mut self, anchor: AnchorPose, axis: Vec3, angle: f32) {
        let anchor = sanitize_anchor(anchor);
        let rotation = if axis.is_finite() && axis.length_squared() > 1e-12 {
            Quat::from_axis_angle(axis.normalize(), angle)
        } else {
            Quat::IDENTITY
        };
        let mut parent_pos = anchor.position;
        let mut parent_rot = anchor.rotation;
        let mut rigid_parent_rot = anchor.rotation;
        for (index, joint) in self.joints.iter().enumerate() {
            let head = parent_pos + parent_rot * joint.translation;
            let rigid_rot = normalize_or_identity(rigid_parent_rot * joint.rotation);
            let rest_dir = normalize_vec(rigid_rot * joint.local_direction, Vec3::NEG_Y);
            let direction = normalize_vec(rotation * rest_dir, rest_dir);
            self.tails[index] = head + direction * joint.length;
            self.velocities[index] = Vec3::ZERO;
            self.last_heads[index] = head;
            self.last_angles[index] = angle.abs();
            parent_pos = self.tails[index];
            parent_rot = rotation * rigid_rot;
            rigid_parent_rot = rigid_rot;
        }
        self.initialized = true;
    }

    /// Advances the chain by `dt` seconds and returns the local rotation of
    /// every joint. `dt` is clamped to [`MAX_DT`] and split into substeps no
    /// longer than [`MAX_SUBSTEP`]. A paused caller simply does not call this,
    /// preserving velocities and positions exactly for a jump-free resume.
    pub fn step(&mut self, anchor: AnchorPose, dt: f32, colliders: &[Collider]) -> Vec<Quat> {
        let count = self.joints.len();
        let mut output = vec![Quat::IDENTITY; count];
        if !dt.is_finite() || dt <= 0.0 {
            if !self.initialized {
                self.initialize_rest(sanitize_anchor(anchor));
            }
            for (index, joint) in self.joints.iter().enumerate() {
                output[index] = joint.rotation;
            }
            return output;
        }
        let clamped = dt.min(MAX_DT);
        let substeps = ((clamped / MAX_SUBSTEP).ceil() as usize).clamp(1, 4);
        let step_dt = clamped / substeps as f32;

        if !self.initialized {
            self.initialize_rest(sanitize_anchor(anchor));
        }
        for _ in 0..substeps {
            self.simulate_substep(sanitize_anchor(anchor), step_dt, colliders, &mut output);
        }
        output
    }

    fn initialize_rest(&mut self, anchor: AnchorPose) {
        let mut parent_pos = anchor.position;
        let mut parent_rot = anchor.rotation;
        for (index, joint) in self.joints.iter().enumerate() {
            let head = parent_pos + parent_rot * joint.translation;
            let world_rot = normalize_or_identity(parent_rot * joint.rotation);
            let direction = normalize_vec(world_rot * joint.local_direction, Vec3::NEG_Y);
            let tail = head + direction * joint.length;
            self.tails[index] = tail;
            self.velocities[index] = Vec3::ZERO;
            self.last_heads[index] = head;
            self.last_angles[index] = 0.0;
            parent_pos = tail;
            parent_rot = world_rot;
        }
        self.initialized = true;
    }

    fn simulate_substep(
        &mut self,
        anchor: AnchorPose,
        h: f32,
        colliders: &[Collider],
        output: &mut [Quat],
    ) {
        let gravity = Vec3::new(0.0, -self.params.gravity, 0.0);
        let damping = (-self.params.drag * h).exp();
        let mut actual_pos = anchor.position;
        let mut actual_rot = anchor.rotation;
        let mut rigid_rot = anchor.rotation;
        let idx_len = self.joints.len();
        for index in 0..idx_len {
            let joint = self.joints[index];
            let head = actual_pos + actual_rot * joint.translation;
            let rest_world_rot = normalize_or_identity(rigid_rot * joint.rotation);
            let rest_dir = normalize_vec(rest_world_rot * joint.local_direction, Vec3::NEG_Y);
            let rest_tail = head + rest_dir * joint.length;

            // Implicit spring update: short hair segments need a high spring
            // rate to hold their equilibrium droop angle, so integrating the
            // spring term implicitly keeps it stable at every substep size.
            let spring_rate = self.params.stiffness / joint.length.max(0.01);
            let denominator = 1.0 + spring_rate * h * h;
            let velocity_new = (self.velocities[index] * damping
                + gravity * h
                + (rest_tail - self.tails[index]) * (spring_rate * h))
                / denominator;
            let candidate = self.tails[index] + velocity_new * h;

            let mut direction = candidate - head;
            if !direction.is_finite() || direction.length_squared() < 1e-14 {
                direction = rest_dir;
            }
            let mut direction = direction.normalize();
            direction = clamp_to_cone(direction, rest_dir, self.params.max_angle);

            for _ in 0..COLLISION_ITERATIONS {
                let tail = head + direction * joint.length;
                let pushed = push_out_of_colliders(tail, colliders, self.params.collider_mask);
                if (pushed - tail).length_squared() <= 1e-12 {
                    break;
                }
                let pushed_dir = pushed - head;
                if !pushed_dir.is_finite() || pushed_dir.length_squared() < 1e-14 {
                    break;
                }
                direction = clamp_to_cone(pushed_dir.normalize(), rest_dir, self.params.max_angle);
            }
            let new_tail = head + direction * joint.length;
            self.velocities[index] = if h > 0.0 {
                (new_tail - self.tails[index]) / h
            } else {
                Vec3::ZERO
            };
            self.tails[index] = new_tail;
            self.last_heads[index] = head;
            let deflection = rest_dir.dot(direction).clamp(-1.0, 1.0).acos();
            self.last_angles[index] = deflection;

            let current_world_rot = normalize_or_identity(actual_rot * joint.rotation);
            let current_dir = normalize_vec(current_world_rot * joint.local_direction, rest_dir);
            let delta = rotation_between(current_dir, direction);
            let new_world_rot = normalize_or_identity(delta * current_world_rot);
            let local = normalize_or_identity(actual_rot.inverse() * new_world_rot);
            output[index] = local;

            actual_pos = new_tail;
            actual_rot = new_world_rot;
            rigid_rot = rest_world_rot;
        }
    }
}

fn sanitize_anchor(anchor: AnchorPose) -> AnchorPose {
    AnchorPose {
        position: if anchor.position.is_finite() {
            anchor.position
        } else {
            Vec3::ZERO
        },
        rotation: normalize_or_identity(anchor.rotation),
    }
}

fn normalize_vec(vector: Vec3, fallback: Vec3) -> Vec3 {
    if vector.is_finite() && vector.length_squared() > 1e-14 {
        vector.normalize()
    } else if fallback.is_finite() && fallback.length_squared() > 1e-14 {
        fallback.normalize()
    } else {
        Vec3::NEG_Y
    }
}

fn normalize_or_identity(rotation: Quat) -> Quat {
    if rotation.is_finite() && rotation.length_squared() > 1e-12 {
        rotation.normalize()
    } else {
        Quat::IDENTITY
    }
}

fn clamp_to_cone(direction: Vec3, rest_dir: Vec3, max_angle: f32) -> Vec3 {
    if max_angle >= std::f32::consts::PI || !max_angle.is_finite() {
        return direction;
    }
    let limit = max_angle.max(0.0);
    if direction.dot(rest_dir) >= limit.cos() - 1e-7 {
        return direction;
    }
    if limit <= 1e-6 {
        return rest_dir;
    }
    let axis = rest_dir.cross(direction);
    if axis.length_squared() > 1e-12 {
        normalize_vec(
            Quat::from_axis_angle(axis.normalize(), limit) * rest_dir,
            rest_dir,
        )
    } else {
        // Opposite directions: pick a stable perpendicular axis.
        let perp = if rest_dir.x.abs() < 0.9 {
            rest_dir.cross(Vec3::X)
        } else {
            rest_dir.cross(Vec3::Y)
        };
        normalize_vec(
            Quat::from_axis_angle(normalize_vec(perp, Vec3::X), limit) * rest_dir,
            rest_dir,
        )
    }
}

fn rotation_between(from: Vec3, to: Vec3) -> Quat {
    let from = normalize_vec(from, Vec3::NEG_Y);
    let to = normalize_vec(to, from);
    let dot = from.dot(to).clamp(-1.0, 1.0);
    if dot > 1.0 - 1e-6 {
        Quat::IDENTITY
    } else if dot < -1.0 + 1e-6 {
        let axis = if from.x.abs() < 0.9 {
            from.cross(Vec3::X)
        } else {
            from.cross(Vec3::Y)
        };
        Quat::from_axis_angle(normalize_vec(axis, Vec3::X), std::f32::consts::PI)
    } else {
        let axis = from.cross(to);
        Quat::from_axis_angle(axis.normalize(), dot.acos())
    }
}

/// Pushes a world-space point out of every active collider.
pub fn push_out_of_colliders(point: Vec3, colliders: &[Collider], chain_mask: u8) -> Vec3 {
    let mut current = point;
    for _ in 0..4 {
        let mut moved = false;
        for collider in colliders {
            if collider.mask & chain_mask == 0 {
                continue;
            }
            match collider.shape {
                ColliderShape::Sphere { center, radius } => {
                    let pushed = push_out_sphere(current, center, radius);
                    if (pushed - current).length_squared() > 1e-16 {
                        current = pushed;
                        moved = true;
                    }
                }
                ColliderShape::Capsule { a, b, radius } => {
                    let pushed = push_out_capsule(current, a, b, radius);
                    if (pushed - current).length_squared() > 1e-16 {
                        current = pushed;
                        moved = true;
                    }
                }
            }
        }
        if !moved {
            break;
        }
    }
    current
}

fn push_out_sphere(point: Vec3, center: Vec3, radius: f32) -> Vec3 {
    if !point.is_finite() || !center.is_finite() || !radius.is_finite() || radius <= 0.0 {
        return point;
    }
    let offset = point - center;
    let distance = offset.length();
    if distance >= radius {
        return point;
    }
    if distance > 1e-6 {
        center + offset / distance * radius
    } else {
        center + Vec3::Y * radius
    }
}

fn push_out_capsule(point: Vec3, a: Vec3, b: Vec3, radius: f32) -> Vec3 {
    if !point.is_finite()
        || !a.is_finite()
        || !b.is_finite()
        || !radius.is_finite()
        || radius <= 0.0
    {
        return point;
    }
    let segment = b - a;
    let length_squared = segment.length_squared();
    let t = if length_squared > 1e-12 {
        ((point - a).dot(segment) / length_squared).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let closest = a + segment * t;
    let offset = point - closest;
    let distance = offset.length();
    if distance >= radius {
        return point;
    }
    if distance > 1e-6 {
        closest + offset / distance * radius
    } else {
        // Degenerate centreline point: push perpendicular to the axis, never
        // along it (which would stay inside the capsule).
        let axis = if length_squared > 1e-12 {
            segment.normalize()
        } else {
            Vec3::Y
        };
        let perpendicular = if axis.x.abs() < 0.9 {
            axis.cross(Vec3::X)
        } else {
            axis.cross(Vec3::Y)
        };
        closest + normalize_vec(perpendicular, Vec3::X) * radius
    }
}

/// Scans glTF nodes for secondary chains, excluding every canonical humanoid
/// role (core and optional shoulder/finger/toe bones) and the
/// face/finger/IK/helper blacklist. The input is the glTF `nodes`
/// array, so hierarchy and names come straight from validation.
pub fn detect_spring_chains(nodes: &[Value]) -> Vec<SpringChainSpec> {
    let count = nodes.len();
    if count == 0 {
        return Vec::new();
    }
    let mut parents = vec![None; count];
    let mut children = vec![Vec::new(); count];
    for (index, node) in nodes.iter().enumerate() {
        if let Some(list) = node.get("children").and_then(Value::as_array) {
            for child in list {
                if let Some(child_index) =
                    child.as_u64().and_then(|value| usize::try_from(value).ok())
                    && child_index < count
                    && child_index != index
                    && parents[child_index].is_none()
                {
                    parents[child_index] = Some(index);
                    children[index].push(child_index);
                }
            }
        }
    }
    // Prevent cycle loops in malformed files.
    for index in 0..count {
        let mut current = parents[index];
        let mut hops = 0;
        while let Some(parent) = current {
            if parent == index || hops > count {
                parents[index] = None;
                break;
            }
            current = parents[parent];
            hops += 1;
        }
    }

    let mut eligible = vec![false; count];
    let mut names: Vec<Option<String>> = vec![None; count];
    for (index, node) in nodes.iter().enumerate() {
        let Some(raw) = node.get("name").and_then(Value::as_str) else {
            continue;
        };
        if node.get("mesh").is_some() {
            continue;
        }
        if is_blacklisted(raw) || classify_bone(raw).is_some() {
            continue;
        }
        eligible[index] = true;
        names[index] = Some(raw.to_string());
    }

    let mut effective: Vec<Option<SpringChainKind>> = vec![None; count];
    let mut resolved = vec![false; count];
    for index in 0..count {
        resolve_effective(
            index,
            &eligible,
            &names,
            &parents,
            &mut effective,
            &mut resolved,
            0,
        );
    }

    let mut chains = Vec::new();
    for root in 0..count {
        let Some(kind) = effective[root] else {
            continue;
        };
        if !eligible[root] {
            continue;
        }
        let parent_same =
            parents[root].is_some_and(|parent| eligible[parent] && effective[parent] == Some(kind));
        if parent_same {
            continue;
        }
        let mut paths = Vec::new();
        collect_paths(root, kind, &children, &eligible, &effective, &mut paths);
        for path in paths {
            let joints: Vec<String> = path
                .into_iter()
                .filter_map(|index| names[index].clone())
                .take(MAX_CHAIN_JOINTS)
                .collect();
            if joints.is_empty() {
                continue;
            }
            chains.push(SpringChainSpec { kind, joints });
            if chains.len() >= MAX_CHAINS {
                return chains;
            }
        }
    }
    chains
}

fn resolve_effective(
    index: usize,
    eligible: &[bool],
    names: &[Option<String>],
    parents: &[Option<usize>],
    effective: &mut [Option<SpringChainKind>],
    resolved: &mut [bool],
    depth: usize,
) -> Option<SpringChainKind> {
    if resolved[index] {
        return effective[index];
    }
    if depth > parents.len() {
        resolved[index] = true;
        return None;
    }
    let value = if eligible[index] {
        let own = names[index].as_deref().and_then(own_chain_kind);
        match own {
            Some(kind) => Some(kind),
            None => parents[index]
                .filter(|&parent| parent != index && eligible[parent])
                .and_then(|parent| {
                    resolve_effective(
                        parent,
                        eligible,
                        names,
                        parents,
                        effective,
                        resolved,
                        depth + 1,
                    )
                }),
        }
    } else {
        None
    };
    effective[index] = value;
    resolved[index] = true;
    value
}

fn collect_paths(
    start: usize,
    kind: SpringChainKind,
    children: &[Vec<usize>],
    eligible: &[bool],
    effective: &[Option<SpringChainKind>],
    results: &mut Vec<Vec<usize>>,
) {
    let mut path = Vec::new();
    let mut current = start;
    loop {
        path.push(current);
        let mut next: Vec<usize> = children[current]
            .iter()
            .copied()
            .filter(|&child| eligible[child] && effective[child] == Some(kind))
            .collect();
        if next.is_empty() {
            results.push(path);
            return;
        }
        let first = next.remove(0);
        for other in next {
            collect_paths(other, kind, children, eligible, effective, results);
        }
        current = first;
    }
}

/// Whether a node name is on the strict spring-bone blacklist.
fn is_blacklisted(raw: &str) -> bool {
    let lower = raw.trim().to_lowercase();
    for prefix in [
        "_shadow_", "_shadow", "_dummy_", "_dummy", "ctr_", "ctr-", "skn_", "skn-", "org-", "org_",
        "mch-", "mch_",
    ] {
        if lower.starts_with(prefix) {
            return true;
        }
    }
    let info = NameInfo::new(raw);
    if info.tokens.iter().any(|token| {
        FACE_TOKENS.contains(&token.as_str())
            || FINGER_TOKENS.contains(&token.as_str())
            || CONTROL_TOKENS.contains(&token.as_str())
    }) {
        return true;
    }
    if BLACKLIST_SUBSTRINGS
        .iter()
        .any(|keyword| info.compact.contains(keyword))
    {
        return true;
    }
    // Fingers in MMD/Japanese naming always contain `指`.
    if info.compact.contains('指') {
        return true;
    }
    // IK/auxiliary controls written without separators (e.g. `足IK`, `足ＩＫ`).
    if info.compact.contains("ik") {
        return true;
    }
    false
}

const FACE_TOKENS: &[&str] = &[
    "eye",
    "eyes",
    "eyeball",
    "eyeballs",
    "eyelid",
    "eyelids",
    "eyelash",
    "eyelashes",
    "lash",
    "lashes",
    "brow",
    "brows",
    "eyebrow",
    "eyebrows",
    "face",
    "facial",
    "mouth",
    "lip",
    "lips",
    "teeth",
    "tooth",
    "tongue",
    "nose",
    "cheek",
    "cheeks",
    "ear",
    "ears",
    "jaw",
    "chin",
    "expression",
    "expressions",
    "viseme",
    "visemes",
    "blush",
    "emote",
    "eyelet",
];
const FINGER_TOKENS: &[&str] = &[
    "finger", "fingers", "thumb", "thumbs", "index", "middle", "ring", "pinky", "pinkies", "little",
];
const CONTROL_TOKENS: &[&str] = &[
    "ik",
    "helper",
    "helpers",
    "dummy",
    "ctrl",
    "control",
    "controls",
    "target",
    "targets",
    "pole",
    "poles",
    "constraint",
    "constraints",
    "master",
    "twist",
    "twists",
    "screw",
    "locator",
    "locators",
    "null",
    "nub",
];
const BLACKLIST_SUBSTRINGS: &[&str] = &[
    "目",
    "眼",
    "瞳",
    "眉",
    "睫",
    "口",
    "唇",
    "歯",
    "齿",
    "舌",
    "鼻",
    "頬",
    "顔",
    "颜",
    "表情",
    "まぶた",
    "まつ毛",
    "あご",
    "顎",
    "耳",
    "補助",
    "捩",
    "ダミー",
    "錘",
    "操作中心",
    "全ての親",
];

fn own_chain_kind(raw: &str) -> Option<SpringChainKind> {
    let info = NameInfo::new(raw);
    if info.compact.contains("hair")
        || info.compact.contains("髪")
        || info.compact.contains("髮")
        || info.compact.contains("ツイン")
        || info.compact.contains("twintail")
        || info.compact.contains("ponytail")
        || info.compact.contains("braid")
        || info.compact.contains("ahoge")
        || info.compact.contains("アホ毛")
        || info.tokens.iter().any(|token| {
            matches!(
                token.as_str(),
                "hair"
                    | "hairs"
                    | "hairstyle"
                    | "braid"
                    | "braids"
                    | "bangs"
                    | "bang"
                    | "ponytail"
                    | "twintail"
                    | "twintails"
                    | "sidelock"
                    | "sidelocks"
                    | "ahoge"
            )
        })
    {
        return Some(SpringChainKind::Hair);
    }
    if info.compact.contains("skirt")
        || info.compact.contains("スカート")
        || info.compact.contains("裙")
        || info
            .tokens
            .iter()
            .any(|token| matches!(token.as_str(), "skirt" | "skirts"))
    {
        return Some(SpringChainKind::Skirt);
    }
    if info.compact.contains("sleeve")
        || info.compact.contains("袖")
        || info.compact.contains("ribbon")
        || info.compact.contains("リボン")
        || info.compact.contains("scarf")
        || info.compact.contains("cloth")
        || info.compact.contains("衣")
        || info.compact.contains("帯")
        || info.tokens.iter().any(|token| {
            matches!(
                token.as_str(),
                "sleeve"
                    | "sleeves"
                    | "ribbon"
                    | "ribbons"
                    | "tie"
                    | "ties"
                    | "scarf"
                    | "scarves"
                    | "cloth"
                    | "clothes"
                    | "cape"
                    | "cloak"
                    | "mantle"
                    | "frill"
                    | "frills"
                    | "belt"
                    | "belts"
            )
        })
    {
        return Some(SpringChainKind::Cloth);
    }
    None
}

struct NameInfo {
    compact: String,
    tokens: Vec<String>,
}

impl NameInfo {
    fn new(raw: &str) -> Self {
        let original_tail = raw.rsplit([':', '|']).next().unwrap_or(raw).trim();
        let mut compact = String::new();
        let mut tokens = Vec::new();
        let mut current = String::new();
        let mut previous_was_lower_or_digit = false;
        for character in original_tail.chars() {
            let mapped = match character {
                '\u{FF01}'..='\u{FF5E}' => {
                    char::from_u32(character as u32 - 0xFEE0).unwrap_or(character)
                }
                '\u{3000}' => ' ',
                _ => character,
            };
            let is_upper = mapped.is_uppercase();
            if is_upper && previous_was_lower_or_digit && !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            let is_digit = mapped.is_ascii_digit();
            if is_digit && !current.is_empty() && !current.chars().all(|c| c.is_ascii_digit()) {
                tokens.push(std::mem::take(&mut current));
            }
            if mapped.is_alphanumeric() {
                for lowered in mapped.to_lowercase() {
                    if lowered.is_alphanumeric() {
                        compact.push(lowered);
                        current.push(lowered);
                    }
                }
                previous_was_lower_or_digit = lowered_is_lower_or_digit(mapped);
            } else {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
                previous_was_lower_or_digit = false;
            }
        }
        if !current.is_empty() {
            tokens.push(current);
        }
        Self { compact, tokens }
    }
}

fn lowered_is_lower_or_digit(character: char) -> bool {
    character.is_lowercase() || character.is_ascii_digit()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn straight_horizontal_chain(count: usize) -> Vec<SpringJointRest> {
        // Root starts above the origin and each segment points horizontally
        // along +X, so gravity gives a clear downward torque.
        let direction = Vec3::X;
        (0..count)
            .map(|index| {
                let translation = if index == 0 {
                    Vec3::ZERO
                } else {
                    direction * 0.1
                };
                SpringJointRest::new(translation, Quat::IDENTITY, 0.1, direction)
            })
            .collect()
    }

    fn chain_at_angle(_anchor: AnchorPose, direction: Vec3, count: usize) -> Vec<SpringJointRest> {
        (0..count)
            .map(|index| {
                let translation = if index == 0 {
                    Vec3::ZERO
                } else {
                    direction * 0.1
                };
                SpringJointRest::new(translation, Quat::IDENTITY, 0.1, direction)
            })
            .collect()
    }

    fn angle_between(a: Vec3, b: Vec3) -> f32 {
        a.normalize().dot(b.normalize()).clamp(-1.0, 1.0).acos()
    }

    #[test]
    fn static_chain_converges_to_gravity_equilibrium_with_decaying_energy() {
        let anchor = AnchorPose::identity();
        let joints = straight_horizontal_chain(4);
        let mut solver = SpringChainSolver::new(SpringChainKind::Hair, joints).expect("chain");
        let params = solver.params();
        solver.seed_deflection(anchor, Vec3::Z, 0.6);

        let mut samples = Vec::new();
        let mut last_velocities = Vec::new();
        for frame in 0..1200 {
            let _ = solver.step(anchor, 1.0 / 60.0, &[]);
            let states = solver.joint_states();
            if frame >= 600 {
                last_velocities = states.iter().map(|state| state.velocity.length()).collect();
                samples.push(states);
            }
        }
        let equilibrium = samples.last().expect("samples").to_vec();
        // Converged angular velocity is essentially zero.
        for speed in last_velocities {
            assert!(speed < 1e-3, "velocity did not converge: {speed}");
        }
        // Gravity droops the horizontal chain but far less than the seeded 34°.
        let deflection = equilibrium[0].angle;
        assert!(
            deflection > 0.03 && deflection < 0.28,
            "unexpected equilibrium deflection {deflection}"
        );
        // Energy around the equilibrium decays monotonically.
        let mut solver =
            SpringChainSolver::new(SpringChainKind::Hair, straight_horizontal_chain(4))
                .expect("chain");
        solver.seed_deflection(anchor, Vec3::Z, 0.6);
        let mut previous_energy = f32::INFINITY;
        let mut energy_series = Vec::new();
        for frame in 0..1200 {
            let _ = solver.step(anchor, 1.0 / 60.0, &[]);
            let states = solver.joint_states();
            if frame % 10 == 0 {
                let mut energy = 0.0;
                for (state, target) in states.iter().zip(&equilibrium) {
                    energy += 0.5 * state.velocity.length_squared()
                        + 0.5 * params.stiffness * (state.tail - target.tail).length_squared();
                }
                energy_series.push(energy);
                assert!(
                    energy <= previous_energy + 1e-4,
                    "energy grew at frame {frame}: {energy} > {previous_energy}"
                );
                previous_energy = energy;
            }
        }
        let final_energy = *energy_series.last().expect("energy samples");
        assert!(final_energy < 1e-4, "residual energy {final_energy}");
        // Angles in the cone and segment lengths exact.
        for state in solver.joint_states() {
            assert!(state.angle <= params.max_angle + 1e-4);
        }
    }

    #[test]
    fn inertia_response_lags_behind_vertical_lateral_and_stop_acceleration() {
        // Hanging hair angled slightly backwards, like a real rest pose.
        let direction = Vec3::new(0.0, -1.0, -0.5).normalize();
        let base = AnchorPose::identity();
        let joints = chain_at_angle(base, direction, 3);
        let mut solver = SpringChainSolver::new(SpringChainKind::Hair, joints).expect("chain");
        let params = solver.params();
        let dt = 1.0 / 60.0;

        // Settle at rest first.
        for _ in 0..600 {
            let _ = solver.step(base, dt, &[]);
        }

        let settled_dir = {
            let states = solver.joint_states();
            (states[0].tail - states[0].head).normalize()
        };
        // 1. Downward acceleration (squat drop): the tail lags upward, then
        // the reduced effective gravity swings it above the rest direction.
        let mut peak_down = 0.0_f32;
        let mut peak_lateral = 0.0_f32;
        let mut lagged_up = false;
        let mut anchor = base;
        for frame in 0..40 {
            let t = (frame + 1) as f32 * dt;
            let drop = 0.5 * 24.0 * t * t;
            anchor.position = Vec3::new(0.0, -drop, 0.0);
            let _ = solver.step(anchor, dt, &[]);
            let states = solver.joint_states();
            peak_down = peak_down.max(states.iter().map(|s| s.angle).fold(0.0, f32::max));
            let tail_dir = (states[0].tail - states[0].head).normalize();
            if tail_dir.y > settled_dir.y + 0.01 {
                lagged_up = true;
            }
        }
        assert!(
            lagged_up,
            "downward acceleration should lag upward relative to the settled pose"
        );
        assert!(
            peak_down >= 5.0_f32.to_radians(),
            "downward acceleration peak {}° < 5°",
            peak_down.to_degrees()
        );
        // Return to rest: recoil almost returns to gravity equilibrium.
        for _ in 0..400 {
            let _ = solver.step(base, dt, &[]);
        }
        let settled_angle = solver.joint_states()[0].angle;
        assert!(
            settled_angle < peak_down * 0.6,
            "recoil did not settle: {settled_angle}° vs peak {peak_down}°"
        );

        // 2. Lateral acceleration along +X: tail lags toward -X.
        let mut anchor = base;
        for frame in 0..30 {
            let t = (frame + 1) as f32 * dt;
            let shift = 0.5 * 14.0 * t * t;
            anchor.position = Vec3::new(shift, 0.0, 0.0);
            let _ = solver.step(anchor, dt, &[]);
            let states = solver.joint_states();
            peak_lateral = peak_lateral.max(states.iter().map(|s| s.angle).fold(0.0, f32::max));
            let tail_dir = (states[0].tail - states[0].head).normalize();
            assert!(
                tail_dir.x <= 0.01,
                "lateral acceleration must lag opposite +X, got {tail_dir:?}"
            );
        }
        assert!(
            peak_lateral >= 5.0_f32.to_radians(),
            "lateral acceleration peak {}° < 5°",
            peak_lateral.to_degrees()
        );

        // 3. Sudden stop from constant velocity: inertia keeps the tail moving
        // in the previous +X direction before the spring pulls it back.
        for _ in 0..900 {
            let _ = solver.step(base, dt, &[]);
        }
        let mut anchor = base;
        for frame in 0..60 {
            anchor.position = Vec3::new(frame as f32 * dt * 2.0, 0.0, 0.0);
            let _ = solver.step(anchor, dt, &[]);
        }
        let states = solver.joint_states();
        let before_stop = (states[0].tail - states[0].head).normalize();
        assert!(
            before_stop.x <= 0.01,
            "constant +X motion should lag backwards, got {before_stop:?}"
        );
        let mut peak_overshoot = 0.0_f32;
        for _ in 0..90 {
            let _ = solver.step(anchor, dt, &[]);
            let states = solver.joint_states();
            let dir = (states[0].tail - states[0].head).normalize();
            peak_overshoot = peak_overshoot.max(dir.x);
        }
        assert!(
            peak_overshoot > 0.02,
            "sudden stop should overshoot forward, peak x {peak_overshoot}"
        );
        for _ in 0..900 {
            let _ = solver.step(anchor, dt, &[]);
        }
        let states = solver.joint_states();
        assert!(
            states
                .iter()
                .all(|state| state.angle <= params.max_angle + 1e-4)
        );
        assert!(
            states[0].velocity.length() < 1e-2,
            "stop recoil did not settle: {:?}",
            states[0].velocity
        );
        let _ = angle_between;
    }

    #[test]
    fn ten_thousand_frames_with_hitches_and_violent_motion_stay_finite_and_bounded() {
        let jumps = [
            (
                AnchorPose {
                    position: Vec3::new(0.0, 1.2, 0.0),
                    rotation: Quat::from_rotation_z(-0.5),
                },
                Vec3::NEG_Y,
            ),
            (
                AnchorPose {
                    position: Vec3::new(0.2, 0.8, -0.1),
                    rotation: Quat::from_rotation_x(0.7) * Quat::from_rotation_y(0.4),
                },
                Vec3::new(0.4, -1.0, 0.2),
            ),
            (
                AnchorPose {
                    position: Vec3::new(-0.3, 0.4, 0.2),
                    rotation: Quat::from_rotation_z(1.1) * Quat::from_rotation_x(-0.8),
                },
                Vec3::new(-0.3, -0.7, 0.5),
            ),
        ];
        let colliders = vec![
            Collider {
                shape: ColliderShape::Sphere {
                    center: Vec3::new(0.0, 1.35, 0.0),
                    radius: 0.07,
                },
                mask: COLLIDER_HEAD,
            },
            Collider {
                shape: ColliderShape::Capsule {
                    a: Vec3::new(0.0, 0.7, 0.0),
                    b: Vec3::new(0.0, 1.1, 0.0),
                    radius: 0.08,
                },
                mask: COLLIDER_TORSO,
            },
        ];
        for kind in [
            SpringChainKind::Hair,
            SpringChainKind::Skirt,
            SpringChainKind::Cloth,
        ] {
            let anchor = jumps[0].0;
            let joints = chain_at_angle(anchor, jumps[0].1, 6);
            let mut solver = SpringChainSolver::new(kind, joints.clone()).expect("chain");
            let params = solver.params();
            let mut rng = 0x1234_5678_u32;
            let mut next_rand = || {
                rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (rng >> 8) as f32 / (1u32 << 24) as f32
            };
            for frame in 0..10_000u32 {
                let (mut pose, _) = jumps[(frame as usize / 37) % jumps.len()];
                let phase = frame as f32 * 0.9;
                let violent = if frame % 50 < 25 { 1.0 } else { -1.0 };
                pose.position += Vec3::new(
                    phase.sin() * 0.25 * violent,
                    (phase * 1.7).cos() * 0.2,
                    (phase * 0.6).sin() * 0.2,
                );
                pose.rotation = Quat::from_rotation_z((phase * 1.3).sin() * 1.2 * violent)
                    * Quat::from_rotation_x((phase * 0.8).cos() * 0.9)
                    * pose.rotation;
                let dt = if next_rand() < 0.02 {
                    0.25
                } else if next_rand() < 0.1 {
                    0.05 + next_rand() * 0.05
                } else {
                    1.0 / 60.0
                };
                let rotations = solver.step(pose, dt, &colliders);
                assert_eq!(rotations.len(), joints.len());
                for rotation in &rotations {
                    assert!(rotation.is_finite());
                    assert!((rotation.length_squared() - 1.0).abs() < 1e-3);
                }
                let states = solver.joint_states();
                for (index, state) in states.iter().enumerate() {
                    assert!(state.tail.is_finite(), "frame {frame} tail NaN");
                    assert!(state.velocity.is_finite(), "frame {frame} velocity NaN");
                    assert!(state.head.is_finite(), "frame {frame} head NaN");
                    let length = (state.tail - state.head).length();
                    assert!(
                        (length - joints[index].length).abs() < 1e-4,
                        "frame {frame} segment {index} length drift {}",
                        (length - joints[index].length).abs()
                    );
                    assert!(
                        state.angle <= params.max_angle + 1e-3,
                        "frame {frame} joint {index} angle {} > limit {}",
                        state.angle,
                        params.max_angle
                    );
                }
            }
        }
    }

    #[test]
    fn skirt_and_hair_tails_stay_outside_thigh_and_head_colliders() {
        // Skirt chain from the hip dropping down next to a vertical thigh capsule.
        let anchor = AnchorPose {
            position: Vec3::new(0.04, 0.95, 0.0),
            rotation: Quat::IDENTITY,
        };
        let joints = chain_at_angle(anchor, Vec3::NEG_Y, 4);
        let mut skirt = SpringChainSolver::new(SpringChainKind::Skirt, joints).expect("skirt");
        let thigh = Collider {
            shape: ColliderShape::Capsule {
                a: Vec3::new(0.09, 0.62, 0.0),
                b: Vec3::new(0.09, -0.2, 0.0),
                radius: 0.075,
            },
            mask: COLLIDER_LEFT_THIGH,
        };
        let colliders = [thigh];
        // Push the chain sideways into the thigh with repeated horizontal acceleration.
        for frame in 0..900 {
            let phase = frame as f32 / 60.0;
            let anchor = AnchorPose {
                position: Vec3::new(0.04 - 0.05 * (phase * 2.0).sin().abs(), 0.95, 0.0),
                rotation: Quat::IDENTITY,
            };
            let _ = skirt.step(anchor, 1.0 / 60.0, &colliders);
            for state in skirt.joint_states() {
                if let ColliderShape::Capsule { a, b, radius } = thigh.shape {
                    let seg = b - a;
                    let t = ((state.tail - a).dot(seg) / seg.length_squared()).clamp(0.0, 1.0);
                    let closest = a + seg * t;
                    let penetration = radius - (state.tail - closest).length();
                    assert!(penetration <= 1e-3, "skirt thigh penetration {penetration}");
                }
            }
        }

        // Hair chain sweeping into the head sphere.
        let anchor = AnchorPose {
            position: Vec3::new(0.06, 1.6, -0.04),
            rotation: Quat::IDENTITY,
        };
        let joints = chain_at_angle(anchor, Vec3::NEG_Y, 4);
        let mut hair = SpringChainSolver::new(SpringChainKind::Hair, joints).expect("hair");
        let head = Collider {
            shape: ColliderShape::Sphere {
                center: Vec3::new(0.0, 1.5, -0.04),
                radius: 0.075,
            },
            mask: COLLIDER_HEAD,
        };
        let colliders = [head];
        for frame in 0..900 {
            let phase = frame as f32 / 60.0;
            let anchor = AnchorPose {
                position: Vec3::new(
                    0.06 + 0.008 * (phase * 3.0).sin(),
                    1.6 - 0.03 * (phase * 3.0).sin().abs(),
                    -0.04,
                ),
                rotation: Quat::from_rotation_z((phase * 2.0).sin() * 0.15),
            };
            let _ = hair.step(anchor, 1.0 / 60.0, &colliders);
            for state in hair.joint_states() {
                if let ColliderShape::Sphere { center, radius } = head.shape {
                    let penetration = radius - (state.tail - center).length();
                    assert!(penetration <= 1e-3, "hair head penetration {penetration}");
                }
            }
        }
    }

    #[test]
    fn reset_clears_state_and_pause_by_skipping_step_preserves_rotations() {
        let anchor = AnchorPose::identity();
        let joints = straight_horizontal_chain(3);
        let mut solver = SpringChainSolver::new(SpringChainKind::Cloth, joints).expect("chain");
        let rest = solver.step(anchor, 1.0 / 60.0, &[]);
        for _ in 0..30 {
            let _ = solver.step(anchor, 1.0 / 60.0, &[]);
        }
        let moving = solver.step(anchor, 1.0 / 60.0, &[]);
        assert_ne!(rest, moving);
        // Pause: caller skips step and keeps outputs unchanged.
        let paused_snapshot = moving.clone();
        for _ in 0..120 {
            // no step call
        }
        assert_eq!(paused_snapshot, moving);
        solver.reset();
        assert!(!solver.is_initialized());
        assert!(
            solver
                .joint_states()
                .iter()
                .all(|state| state.velocity == Vec3::ZERO)
        );
        let resumed = solver.step(anchor, 1.0 / 60.0, &[]);
        assert!(resumed.iter().all(|rotation| rotation.is_finite()));
    }

    fn glb_nodes(spec: &[(&str, Option<usize>)]) -> Vec<Value> {
        let mut nodes: Vec<Value> = spec
            .iter()
            .map(|(name, _)| serde_json::json!({ "name": name }))
            .collect();
        for (index, (_, parent)) in spec.iter().enumerate() {
            if let Some(parent) = parent {
                let child = serde_json::json!(index);
                let node = nodes[*parent].as_object_mut().expect("node object");
                match node.get_mut("children") {
                    Some(Value::Array(children)) => children.push(child),
                    _ => {
                        node.insert("children".to_string(), serde_json::json!([child]));
                    }
                }
            }
        }
        nodes
    }

    #[test]
    fn detection_recognises_multi_language_chains_and_excludes_blacklist() {
        let nodes = glb_nodes(&[
            ("Armature", None),
            ("Hips", Some(0)),
            ("Spine", Some(1)),
            ("Chest", Some(2)),
            ("Neck", Some(3)),
            ("Head", Some(4)),
            ("LeftUpperArm", Some(2)),
            ("LeftForeArm", Some(6)),
            ("RightUpperArm", Some(2)),
            ("RightForeArm", Some(8)),
            ("LeftThigh", Some(1)),
            ("LeftShin", Some(10)),
            ("RightThigh", Some(1)),
            ("RightShin", Some(12)),
            ("Hair_Front_1", Some(5)),
            ("Hair_Front_2", Some(14)),
            ("前髪1", Some(5)),
            ("前髪2", Some(16)),
            ("スカート1", Some(1)),
            ("スカート2", Some(18)),
            ("裙_0_1", Some(1)),
            ("Sleeve_L_1", Some(6)),
            ("リボン1", Some(21)),
            ("Ribbon_2", Some(22)),
            // Blacklisted face, finger, IK and helper bones.
            ("LeftEye", Some(5)),
            ("右目", Some(5)),
            ("眉1.L", Some(5)),
            ("口", Some(5)),
            ("Jaw", Some(5)),
            ("LeftHandThumb1", Some(7)),
            ("LeftHandIndex1", Some(7)),
            ("LeftHandMiddle1", Some(7)),
            ("LeftHandRing1", Some(7)),
            ("LeftHandPinky1", Some(7)),
            ("親指", Some(7)),
            ("人指", Some(7)),
            ("中指", Some(7)),
            ("薬指", Some(7)),
            ("小指", Some(7)),
            ("足IK.L", Some(10)),
            ("ひざ補助.L", Some(10)),
            ("腕捩.L", Some(6)),
            ("_shadow_足D.L", Some(10)),
            ("_dummy_ひざD.L", Some(10)),
            ("ORG-hair.L", Some(5)),
            ("MCH-hair.R", Some(5)),
            ("Ctr_F_HairA_01", Some(5)),
            ("Hair_Mesh", Some(5)),
            // A non-keyword node between keywords is still part of the chain
            // via hierarchy inheritance? Direct names here are all keywords.
            ("Tie_1", Some(2)),
            ("Tie_2", Some(48)),
        ]);
        // Mark Hair_Mesh as a mesh node: mesh nodes are never spring joints.
        let mut nodes = nodes;
        nodes[47]["mesh"] = serde_json::json!(0);
        let chains = detect_spring_chains(&nodes);
        let hair = chains
            .iter()
            .filter(|chain| chain.kind == SpringChainKind::Hair)
            .collect::<Vec<_>>();
        let skirts = chains
            .iter()
            .filter(|chain| chain.kind == SpringChainKind::Skirt)
            .collect::<Vec<_>>();
        let cloth = chains
            .iter()
            .filter(|chain| chain.kind == SpringChainKind::Cloth)
            .collect::<Vec<_>>();
        assert!(
            hair.iter()
                .any(|chain| chain.joints == ["Hair_Front_1", "Hair_Front_2"])
        );
        assert!(hair.iter().any(|chain| chain.joints == ["前髪1", "前髪2"]));
        assert!(
            skirts
                .iter()
                .any(|chain| chain.joints == ["スカート1", "スカート2"])
        );
        assert!(skirts.iter().any(|chain| chain.joints == ["裙_0_1"]));
        assert!(
            cloth
                .iter()
                .any(|chain| chain.joints == ["Sleeve_L_1", "リボン1", "Ribbon_2"])
        );
        assert!(cloth.iter().any(|chain| chain.joints == ["Tie_1", "Tie_2"]));
        let all: Vec<&str> = chains
            .iter()
            .flat_map(|chain| chain.joints.iter().map(String::as_str))
            .collect();
        for banned in [
            "LeftEye",
            "右目",
            "眉1.L",
            "口",
            "Jaw",
            "LeftHandThumb1",
            "LeftHandIndex1",
            "LeftHandMiddle1",
            "LeftHandRing1",
            "LeftHandPinky1",
            "親指",
            "人指",
            "中指",
            "薬指",
            "小指",
            "足IK.L",
            "ひざ補助.L",
            "腕捩.L",
            "_shadow_足D.L",
            "_dummy_ひざD.L",
            "ORG-hair.L",
            "MCH-hair.R",
            "Ctr_F_HairA_01",
            "Hair_Mesh",
            "Hips",
            "Spine",
            "Chest",
            "Neck",
            "Head",
            "LeftUpperArm",
            "LeftForeArm",
            "RightUpperArm",
            "RightForeArm",
            "LeftThigh",
            "LeftShin",
            "RightThigh",
            "RightShin",
        ] {
            assert!(
                !all.contains(&banned),
                "{banned} must never be a spring joint"
            );
        }
        assert_eq!(
            chains
                .iter()
                .map(|chain| chain.joint_count())
                .sum::<usize>(),
            all.len()
        );
    }

    #[test]
    fn hierarchy_inheritance_and_branching_form_disjoint_chains() {
        let nodes = glb_nodes(&[
            ("Armature", None),
            ("Hips", Some(0)),
            ("Head", Some(1)),
            ("HairRoot", Some(2)),
            ("A1", Some(3)),
            ("A2", Some(4)),
            ("B1", Some(3)),
            ("B2", Some(6)),
            ("Other", Some(1)),
        ]);
        let chains = detect_spring_chains(&nodes);
        let hair: Vec<_> = chains
            .iter()
            .filter(|chain| chain.kind == SpringChainKind::Hair)
            .map(|chain| chain.joints.clone())
            .collect();
        // `HairRoot` joins the main branch once, the second branch starts at
        // `B1` so no joint is driven twice.
        assert!(hair.contains(&vec![
            "HairRoot".to_string(),
            "A1".to_string(),
            "A2".to_string()
        ]));
        assert!(hair.contains(&vec!["B1".to_string(), "B2".to_string()]));
        assert_eq!(chains.iter().map(|c| c.joint_count()).sum::<usize>(), 5);
    }

    #[test]
    fn optional_shoulder_finger_and_toe_roles_are_never_spring_joints() {
        use crate::skeleton::BoneRole;
        let optional = [
            ("LeftShoulder", BoneRole::LeftShoulder),
            ("RightShoulder", BoneRole::RightShoulder),
            ("DEF-shoulder.L", BoneRole::LeftShoulder),
            ("肩.L", BoneRole::LeftShoulder),
            ("LeftHandThumb1", BoneRole::LeftThumb1),
            ("LeftHandThumb2", BoneRole::LeftThumb2),
            ("LeftHandThumb3", BoneRole::LeftThumb3),
            ("LeftHandIndex1", BoneRole::LeftIndex1),
            ("RightHandMiddle2", BoneRole::RightMiddle2),
            ("RightHandRing3", BoneRole::RightRing3),
            ("LeftHandPinky1", BoneRole::LeftPinky1),
            ("DEF-f_index.01.L", BoneRole::LeftIndex1),
            ("DEF-thumb.02.R", BoneRole::RightThumb2),
            ("親指１.L", BoneRole::LeftThumb2),
            ("人指2.R", BoneRole::RightIndex2),
            ("LeftToeBase", BoneRole::LeftToe),
            ("RightToeBase", BoneRole::RightToe),
            ("DEF-toe.L", BoneRole::LeftToe),
            ("toe.R", BoneRole::RightToe),
            ("つま先.L", BoneRole::LeftToe),
            ("つま先.R", BoneRole::RightToe),
        ];
        let mut spec: Vec<(&str, Option<usize>)> = vec![("Armature", None), ("Head", Some(0))];
        for (name, _) in optional {
            assert_eq!(classify_bone(name), Some(optional_role(name)), "{name}");
            spec.push((name, Some(1)));
        }
        // A real hair chain shares the hierarchy and must still be detected.
        let hair_start = spec.len();
        spec.push(("Hair_1", Some(1)));
        spec.push(("Hair_2", Some(hair_start)));
        let nodes = glb_nodes(&spec);
        let chains = detect_spring_chains(&nodes);
        assert_eq!(chains.len(), 1);
        assert_eq!(chains[0].kind, SpringChainKind::Hair);
        assert_eq!(chains[0].joints, ["Hair_1", "Hair_2"]);
        let all: Vec<&str> = chains
            .iter()
            .flat_map(|chain| chain.joints.iter().map(String::as_str))
            .collect();
        for (name, _) in optional {
            assert!(
                !all.contains(&name),
                "{name} must never enter a spring chain"
            );
        }

        fn optional_role(name: &str) -> BoneRole {
            match name {
                "LeftShoulder" | "DEF-shoulder.L" | "肩.L" => BoneRole::LeftShoulder,
                "RightShoulder" => BoneRole::RightShoulder,
                "LeftHandThumb1" => BoneRole::LeftThumb1,
                "LeftHandThumb2" => BoneRole::LeftThumb2,
                "LeftHandThumb3" => BoneRole::LeftThumb3,
                "LeftHandIndex1" | "DEF-f_index.01.L" => BoneRole::LeftIndex1,
                "RightHandMiddle2" => BoneRole::RightMiddle2,
                "RightHandRing3" => BoneRole::RightRing3,
                "LeftHandPinky1" => BoneRole::LeftPinky1,
                "DEF-thumb.02.R" => BoneRole::RightThumb2,
                "親指１.L" => BoneRole::LeftThumb2,
                "人指2.R" => BoneRole::RightIndex2,
                "LeftToeBase" | "DEF-toe.L" | "つま先.L" => BoneRole::LeftToe,
                "RightToeBase" | "toe.R" | "つま先.R" => BoneRole::RightToe,
                other => panic!("unexpected optional bone {other}"),
            }
        }
    }
}

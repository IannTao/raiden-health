//! L1/L2 acceptance tests for optional shoulder, finger-grip and toe detail
//! bones over the repository's CC0 synthetic fixture
//! (`synthetic-detail-bones.glb`).
//!
//! The fixture passes production validation, spawns headlessly with the same
//! `Name`/`Transform`/`ChildOf` query the app uses, binds all 51 recognised
//! roles and is animated through the real `AvatarRig` / `PoseTrack` path.

use std::collections::HashMap;
use std::path::PathBuf;

use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use raiden_avatar::springbone::SpringChainKind;
use raiden_avatar::{BoneRole, validate_glb};
use raiden_exercise::ExerciseId;
use serde_json::Value;

use crate::avatar::pose::{CanonicalPose, MAX_SHOULDER_LIFT, PoseTrack, ProceduralPoseTrack};
use crate::avatar::rig::AvatarRig;

const FIXTURE: &str = "synthetic-detail-bones.glb";

struct FixtureNode {
    name: String,
    translation: Vec3,
    rotation: Quat,
    parent: Option<usize>,
}

fn parse_nodes(bytes: &[u8]) -> Vec<FixtureNode> {
    assert_eq!(&bytes[0..4], b"glTF");
    let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let json: Value = serde_json::from_slice(&bytes[20..20 + json_len]).expect("fixture json");
    let nodes = json["nodes"].as_array().expect("nodes");
    let mut parents = vec![None; nodes.len()];
    for (index, node) in nodes.iter().enumerate() {
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children {
                parents[child.as_u64().unwrap() as usize] = Some(index);
            }
        }
    }
    nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let translation = node
                .get("translation")
                .and_then(Value::as_array)
                .map(|values| {
                    Vec3::new(
                        values[0].as_f64().unwrap() as f32,
                        values[1].as_f64().unwrap() as f32,
                        values[2].as_f64().unwrap() as f32,
                    )
                })
                .unwrap_or(Vec3::ZERO);
            let rotation = node
                .get("rotation")
                .and_then(Value::as_array)
                .map(|values| {
                    Quat::from_xyzw(
                        values[0].as_f64().unwrap() as f32,
                        values[1].as_f64().unwrap() as f32,
                        values[2].as_f64().unwrap() as f32,
                        values[3].as_f64().unwrap() as f32,
                    )
                    .normalize()
                })
                .unwrap_or(Quat::IDENTITY);
            FixtureNode {
                name: node["name"].as_str().unwrap_or_default().to_string(),
                translation,
                rotation,
                parent: parents[index],
            }
        })
        .collect()
}

struct DetailFixture {
    world: World,
    by_name: HashMap<String, Entity>,
    rig: AvatarRig,
}

impl DetailFixture {
    fn new() -> Self {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../raiden-avatar/tests/fixtures")
            .join(FIXTURE);
        let bytes = std::fs::read(&path).expect("synthetic detail-bones fixture");
        let validated = validate_glb(&bytes).expect("fixture must pass production validation");
        let skeleton = validated.skeleton().clone();
        let chains = validated.spring_chains().to_vec();
        assert_eq!(skeleton.len(), 51);
        assert_eq!(chains.len(), 1);
        assert_eq!(chains[0].kind, SpringChainKind::Hair);
        assert_eq!(
            chains[0].joints,
            ["Hair_Front_1".to_string(), "Hair_Front_2".to_string()]
        );

        let nodes = parse_nodes(&bytes);
        let mut world = World::new();
        let mut entities = Vec::with_capacity(nodes.len());
        let mut by_name = HashMap::new();
        for node in &nodes {
            let mut entity = world.spawn(Transform {
                translation: node.translation,
                rotation: node.rotation,
                scale: Vec3::ONE,
            });
            entity.insert(Name::new(node.name.clone()));
            if let Some(parent) = node.parent {
                entity.insert(ChildOf(entities[parent]));
            }
            let id = entity.id();
            by_name.insert(node.name.clone(), id);
            entities.push(id);
        }

        let mut rig = AvatarRig::default();
        {
            let mut state = SystemState::<
                Query<(Entity, Option<&Name>, &Transform, Option<&ChildOf>)>,
            >::new(&mut world);
            let query = state.get(&world).expect("bind query");
            assert_eq!(rig.bind(&skeleton, &chains, &query), 51);
            assert!(rig.is_complete());
        }
        // Only the two hair joints are spring-driven; shoulder, finger and toe
        // bones are never captured by the secondary physics runtime.
        assert_eq!(rig.spring_chain_count(), 1);
        assert_eq!(rig.spring_joint_count(), 2);
        assert_eq!(rig.bound_count(), 51);

        Self {
            world,
            by_name,
            rig,
        }
    }

    fn animate(&mut self, track: &dyn PoseTrack, elapsed: f32, playing: bool) {
        let mut state = SystemState::<Query<&mut Transform>>::new(&mut self.world);
        let mut transforms = state.get_mut(&mut self.world).expect("transform query");
        self.rig
            .animate_track(track, elapsed, 1.0 / 60.0, playing, &mut transforms);
    }

    fn rotation(&mut self, name: &str) -> Quat {
        let mut state = SystemState::<Query<&Transform>>::new(&mut self.world);
        let query = state.get(&self.world).expect("transform query");
        query
            .get(self.by_name[name])
            .unwrap_or_else(|_| panic!("missing node {name}"))
            .rotation
    }
}

fn role_name(skeleton: &raiden_avatar::SkeletonProfile, role: BoneRole) -> String {
    skeleton
        .node_name(role)
        .unwrap_or_else(|| panic!("missing role {role:?}"))
        .to_string()
}

struct GripTrack {
    left: f32,
    right: f32,
}

impl PoseTrack for GripTrack {
    fn sample(&self, _elapsed: f32) -> CanonicalPose {
        let mut pose = CanonicalPose::rest();
        pose.set_grips(self.left, self.right);
        pose
    }
}

fn rotation_angle(rotation: Quat) -> f32 {
    let w = rotation.w.abs().min(1.0);
    2.0 * w.acos()
}

#[test]
fn grip_switching_drives_every_finger_node_without_reverse_bend() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../raiden-avatar/tests/fixtures")
        .join(FIXTURE);
    let bytes = std::fs::read(&path).expect("fixture");
    let skeleton = validate_glb(&bytes).expect("fixture").skeleton().clone();
    let finger_roles: Vec<BoneRole> = BoneRole::ALL
        .into_iter()
        .filter(|role| role.is_finger())
        .collect();
    assert_eq!(finger_roles.len(), 30);

    let mut fixture = DetailFixture::new();
    fixture.animate(
        &GripTrack {
            left: 0.0,
            right: 0.0,
        },
        0.0,
        false,
    );
    let relaxed: Vec<Quat> = finger_roles
        .iter()
        .map(|role| {
            let name = role_name(&skeleton, *role);
            fixture.rotation(&name)
        })
        .collect();
    let core_before = fixture.rotation("mixamorig:LeftForeArm");

    fixture.animate(
        &GripTrack {
            left: 1.0,
            right: 1.0,
        },
        0.0,
        false,
    );
    for (index, role) in finger_roles.iter().enumerate() {
        let name = role_name(&skeleton, *role);
        let closed = fixture.rotation(&name);
        assert!(
            closed.is_finite() && (closed.length_squared() - 1.0).abs() < 1e-4,
            "{name} must stay a finite unit quaternion"
        );
        let direction = closed * Vec3::NEG_Y;
        assert!(
            direction.z > 0.0,
            "{role:?} ({name}) curls toward the palm, got {direction}"
        );
        assert!(direction.y < 0.0, "{role:?} ({name}) never bends backwards");
        let changed = relaxed[index].angle_between(closed);
        assert!(
            changed > 0.05,
            "{name} should visibly close when grip goes 0 -> 1, changed {changed}"
        );
        assert!(
            rotation_angle(closed) <= 1.65,
            "{name} bend angle stays plausible"
        );
    }
    assert_eq!(
        fixture.rotation("mixamorig:LeftForeArm"),
        core_before,
        "grip must not rotate the forearm"
    );

    // Individual hands are independent.
    fixture.animate(
        &GripTrack {
            left: 1.0,
            right: 0.0,
        },
        0.0,
        false,
    );
    let left_index = fixture.rotation("mixamorig:LeftHandIndex1");
    let right_index = fixture.rotation("mixamorig:RightHandIndex1");
    assert!(rotation_angle(left_index) > rotation_angle(right_index));
}

#[test]
fn overhead_shoulders_and_lunge_toe_drive_the_optional_nodes() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../raiden-avatar/tests/fixtures")
        .join(FIXTURE);
    let bytes = std::fs::read(&path).expect("fixture");
    let skeleton = validate_glb(&bytes).expect("fixture").skeleton().clone();
    let mut fixture = DetailFixture::new();

    for exercise in [ExerciseId::StandingPress, ExerciseId::LateralRaise] {
        let track = ProceduralPoseTrack::new(exercise);
        fixture.animate(&track, 0.0, false);
        assert_eq!(fixture.rotation("mixamorig:LeftShoulder"), Quat::IDENTITY);
        assert_eq!(fixture.rotation("mixamorig:RightShoulder"), Quat::IDENTITY);
        fixture.animate(&track, track.cycle_seconds() * 0.5, false);
        let left = fixture.rotation("mixamorig:LeftShoulder");
        let right = fixture.rotation("mixamorig:RightShoulder");
        let left_angle = rotation_angle(left);
        assert!(
            left_angle > MAX_SHOULDER_LIFT * 0.85 && left_angle <= MAX_SHOULDER_LIFT + 1e-4,
            "{exercise:?} left shoulder lift {left_angle} must be controlled"
        );
        assert!(left.to_scaled_axis().z > 0.0);
        assert!(right.to_scaled_axis().z < 0.0);
        assert!((rotation_angle(right) - left_angle).abs() < 1e-4);
    }

    for exercise in [
        ExerciseId::GobletSquat,
        ExerciseId::BicepsCurl,
        ExerciseId::StandingPress,
        ExerciseId::LateralRaise,
    ] {
        let track = ProceduralPoseTrack::new(exercise);
        fixture.animate(&track, track.cycle_seconds() * 0.5, false);
        let left_toe = role_name(&skeleton, BoneRole::LeftToe);
        let right_toe = role_name(&skeleton, BoneRole::RightToe);
        assert_eq!(
            fixture.rotation(&left_toe),
            Quat::IDENTITY,
            "{exercise:?} keeps left toe neutral"
        );
        assert_eq!(
            fixture.rotation(&right_toe),
            Quat::IDENTITY,
            "{exercise:?} keeps right toe neutral"
        );
    }

    let lunge = ProceduralPoseTrack::new(ExerciseId::ReverseLunge);
    fixture.animate(&lunge, lunge.cycle_seconds() * 0.5, false);
    let left_toe_name = role_name(&skeleton, BoneRole::LeftToe);
    let right_toe_name = role_name(&skeleton, BoneRole::RightToe);
    let right_foot_name = role_name(&skeleton, BoneRole::RightFoot);
    assert_eq!(fixture.rotation(&left_toe_name), Quat::IDENTITY);
    let toe = fixture.rotation(&right_toe_name);
    let toe_axis = toe.to_scaled_axis();
    assert!(
        toe_axis.x < -0.25,
        "rear toe should counter-bend dorsally, got {toe_axis}"
    );
    assert!(toe.is_finite() && (toe.length_squared() - 1.0).abs() < 1e-4);
    let foot = fixture.rotation(&right_foot_name);
    assert!(
        foot.to_scaled_axis().x < -0.45,
        "rear foot plantarflexes while heel lifts"
    );
}

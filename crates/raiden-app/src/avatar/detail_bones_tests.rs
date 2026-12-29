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

struct RestTrack;

impl PoseTrack for RestTrack {
    fn sample(&self, _elapsed: f32) -> CanonicalPose {
        CanonicalPose::rest()
    }
}

/// Minimal MMD-named skeleton whose ankle-to-toe rest vector pitches down by
/// 45.7° (like a high-heeled shoe) while the shoe sole geometry stays flat.
struct HighHeelFixture {
    world: World,
    by_name: HashMap<String, Entity>,
    rig: AvatarRig,
}

const HEEL_PITCH_DEGREES: f32 = 45.7;
const HEEL_FOOT_LENGTH: f32 = 0.14;

#[allow(
    clippy::too_many_arguments,
    reason = "test fixture builder mirrors the glTF node TRS fields"
)]
fn spawn_heel_bone(
    world: &mut World,
    entities: &mut HashMap<BoneRole, Entity>,
    by_name: &mut HashMap<String, Entity>,
    role: BoneRole,
    name: &str,
    parent: Entity,
    translation: Vec3,
    rotation: Quat,
) -> Entity {
    let entity = world
        .spawn((
            Name::new(name.to_string()),
            Transform {
                translation,
                rotation,
                scale: Vec3::ONE,
            },
            ChildOf(parent),
        ))
        .id();
    entities.insert(role, entity);
    by_name.insert(name.to_string(), entity);
    entity
}

impl HighHeelFixture {
    fn new() -> Self {
        let roles = [
            (BoneRole::Hips, "腰"),
            (BoneRole::Spine, "上半身"),
            (BoneRole::Chest, "上半身2"),
            (BoneRole::Neck, "首"),
            (BoneRole::Head, "頭"),
            (BoneRole::LeftUpperArm, "腕.L"),
            (BoneRole::LeftForeArm, "ひじ.L"),
            (BoneRole::LeftHand, "手首.L"),
            (BoneRole::RightUpperArm, "腕.R"),
            (BoneRole::RightForeArm, "ひじ.R"),
            (BoneRole::RightHand, "手首.R"),
            (BoneRole::LeftThigh, "足D.L"),
            (BoneRole::LeftShin, "ひざD.L"),
            (BoneRole::LeftFoot, "足首D.L"),
            (BoneRole::LeftToe, "足先EX.L"),
            (BoneRole::RightThigh, "足D.R"),
            (BoneRole::RightShin, "ひざD.R"),
            (BoneRole::RightFoot, "足首D.R"),
            (BoneRole::RightToe, "足先EX.R"),
        ];
        let mut skeleton = raiden_avatar::SkeletonProfile::default();
        for (role, name) in roles {
            skeleton.insert(role, name);
        }

        let heel_pitch = Quat::from_rotation_x(HEEL_PITCH_DEGREES.to_radians());
        let mut world = World::new();
        let root = world
            .spawn((Name::new("Armature"), Transform::default()))
            .id();
        let mut entities: HashMap<BoneRole, Entity> = HashMap::new();
        let mut by_name = HashMap::new();

        let hips = spawn_heel_bone(
            &mut world,
            &mut entities,
            &mut by_name,
            BoneRole::Hips,
            "腰",
            root,
            Vec3::new(0.0, 1.0, 0.0),
            Quat::IDENTITY,
        );
        let spine = spawn_heel_bone(
            &mut world,
            &mut entities,
            &mut by_name,
            BoneRole::Spine,
            "上半身",
            hips,
            Vec3::new(0.0, 0.12, 0.0),
            Quat::IDENTITY,
        );
        let chest = spawn_heel_bone(
            &mut world,
            &mut entities,
            &mut by_name,
            BoneRole::Chest,
            "上半身2",
            spine,
            Vec3::new(0.0, 0.16, 0.0),
            Quat::IDENTITY,
        );
        let neck = spawn_heel_bone(
            &mut world,
            &mut entities,
            &mut by_name,
            BoneRole::Neck,
            "首",
            chest,
            Vec3::new(0.0, 0.10, 0.0),
            Quat::IDENTITY,
        );
        spawn_heel_bone(
            &mut world,
            &mut entities,
            &mut by_name,
            BoneRole::Head,
            "頭",
            neck,
            Vec3::new(0.0, 0.08, 0.0),
            Quat::IDENTITY,
        );

        for (sign, upper_name, fore_name, hand_name, upper_role, fore_role, hand_role) in [
            (
                1.0_f32,
                "腕.L",
                "ひじ.L",
                "手首.L",
                BoneRole::LeftUpperArm,
                BoneRole::LeftForeArm,
                BoneRole::LeftHand,
            ),
            (
                -1.0_f32,
                "腕.R",
                "ひじ.R",
                "手首.R",
                BoneRole::RightUpperArm,
                BoneRole::RightForeArm,
                BoneRole::RightHand,
            ),
        ] {
            let upper = spawn_heel_bone(
                &mut world,
                &mut entities,
                &mut by_name,
                upper_role,
                upper_name,
                chest,
                Vec3::new(sign * 0.18, 0.08, 0.0),
                Quat::IDENTITY,
            );
            let forearm = spawn_heel_bone(
                &mut world,
                &mut entities,
                &mut by_name,
                fore_role,
                fore_name,
                upper,
                Vec3::new(0.0, -0.28, 0.0),
                Quat::IDENTITY,
            );
            spawn_heel_bone(
                &mut world,
                &mut entities,
                &mut by_name,
                hand_role,
                hand_name,
                forearm,
                Vec3::new(0.0, -0.25, 0.0),
                Quat::IDENTITY,
            );
        }

        for (
            sign,
            thigh_name,
            shin_name,
            foot_name,
            toe_name,
            thigh_role,
            shin_role,
            foot_role,
            toe_role,
        ) in [
            (
                1.0_f32,
                "足D.L",
                "ひざD.L",
                "足首D.L",
                "足先EX.L",
                BoneRole::LeftThigh,
                BoneRole::LeftShin,
                BoneRole::LeftFoot,
                BoneRole::LeftToe,
            ),
            (
                -1.0_f32,
                "足D.R",
                "ひざD.R",
                "足首D.R",
                "足先EX.R",
                BoneRole::RightThigh,
                BoneRole::RightShin,
                BoneRole::RightFoot,
                BoneRole::RightToe,
            ),
        ] {
            let thigh = spawn_heel_bone(
                &mut world,
                &mut entities,
                &mut by_name,
                thigh_role,
                thigh_name,
                hips,
                Vec3::new(sign * 0.10, -0.06, 0.0),
                Quat::IDENTITY,
            );
            let shin = spawn_heel_bone(
                &mut world,
                &mut entities,
                &mut by_name,
                shin_role,
                shin_name,
                thigh,
                Vec3::new(0.0, -0.40, 0.0),
                Quat::IDENTITY,
            );
            let foot = spawn_heel_bone(
                &mut world,
                &mut entities,
                &mut by_name,
                foot_role,
                foot_name,
                shin,
                Vec3::new(0.0, -0.40, 0.0),
                heel_pitch,
            );
            // The bone tip sits along the pitched foot axis; its rest world
            // rotation is horizontal like the flat shoe tip.
            spawn_heel_bone(
                &mut world,
                &mut entities,
                &mut by_name,
                toe_role,
                toe_name,
                foot,
                Vec3::new(0.0, 0.0, HEEL_FOOT_LENGTH),
                heel_pitch.inverse(),
            );
        }

        let mut rig = AvatarRig::default();
        {
            let mut state = SystemState::<
                Query<(Entity, Option<&Name>, &Transform, Option<&ChildOf>)>,
            >::new(&mut world);
            let query = state.get(&world).expect("bind query");
            assert_eq!(rig.bind(&skeleton, &[], &query), 19);
            assert!(rig.is_complete());
        }
        Self {
            world,
            by_name,
            rig,
        }
    }

    fn animate(&mut self, track: &dyn PoseTrack, elapsed: f32) {
        let mut state = SystemState::<Query<&mut Transform>>::new(&mut self.world);
        let mut transforms = state.get_mut(&mut self.world).expect("transform query");
        self.rig
            .animate_track(track, elapsed, 1.0 / 60.0, false, &mut transforms);
    }

    fn world_rotation(&mut self, name: &str) -> Quat {
        let target = self.by_name[name];
        let mut state =
            SystemState::<Query<(Entity, &Transform, Option<&ChildOf>)>>::new(&mut self.world);
        let query = state.get(&self.world).expect("world query");
        let mut locals: HashMap<Entity, (Quat, Option<Entity>)> = HashMap::new();
        for (entity, transform, parent) in query.iter() {
            locals.insert(
                entity,
                (transform.rotation, parent.map(|parent| parent.parent())),
            );
        }
        fn accumulate(entity: Entity, locals: &HashMap<Entity, (Quat, Option<Entity>)>) -> Quat {
            let (rotation, parent) = locals[&entity];
            match parent {
                Some(parent) => accumulate(parent, locals) * rotation,
                None => rotation,
            }
        }
        accumulate(target, &locals).normalize()
    }
}

fn pitch_from_horizontal_degrees(vector: Vec3) -> f32 {
    let horizontal = (vector.x * vector.x + vector.z * vector.z).sqrt();
    (-vector.y).atan2(horizontal).to_degrees()
}

#[test]
fn high_heel_rest_pose_keeps_the_shoe_sole_flat() {
    let mut fixture = HighHeelFixture::new();
    let foot_rest = fixture.world_rotation("足首D.L");
    let toe_rest = fixture.world_rotation("足先EX.L");
    // Sanity: rest ankle-to-toe vector slopes down by the modelled 45.7°.
    let foot_tip_rest = foot_rest * Vec3::Z;
    assert!(
        (pitch_from_horizontal_degrees(foot_tip_rest) - HEEL_PITCH_DEGREES).abs() < 0.5,
        "rest foot pitch should be {HEEL_PITCH_DEGREES}°, got {}",
        pitch_from_horizontal_degrees(foot_tip_rest)
    );

    // Shoe sole forward axis expressed in each bone's own rest frame.
    let foot_sole_local = foot_rest.inverse() * Vec3::Z;
    let toe_sole_local = toe_rest.inverse() * Vec3::Z;
    fixture.animate(&RestTrack, 0.0);

    for (name, rest, sole_local) in [
        ("足首D.L", foot_rest, foot_sole_local),
        ("足首D.R", foot_rest, foot_sole_local),
        ("足先EX.L", toe_rest, toe_sole_local),
        ("足先EX.R", toe_rest, toe_sole_local),
    ] {
        let animated = fixture.world_rotation(name);
        let angular_error = (animated.angle_between(rest)).to_degrees();
        assert!(
            angular_error < 2.0,
            "{name} must preserve its rest pose under canonical identity, got {angular_error:.2}°"
        );
        let sole_pitch = pitch_from_horizontal_degrees(animated * sole_local);
        assert!(
            sole_pitch.abs() < 2.0,
            "{name} shoe sole must stay horizontal on the ground, got {sole_pitch:.2}°"
        );
    }
}

#[test]
fn high_heel_reverse_lunge_lifts_rear_heel_and_bends_toe_dorsally() {
    let mut fixture = HighHeelFixture::new();
    let rest_foot = fixture.world_rotation("足首D.R");
    let rest_toe = fixture.world_rotation("足先EX.R");
    let rest_relative = rest_foot.inverse() * rest_toe;

    let lunge = ProceduralPoseTrack::new(ExerciseId::ReverseLunge);
    fixture.animate(&lunge, lunge.cycle_seconds() * 0.5);
    let peak_foot = fixture.world_rotation("足首D.R");
    let peak_toe = fixture.world_rotation("足先EX.R");

    // Rear heel lifts: the ankle rotates the rest foot further toe-down.
    let foot_delta = rest_foot.inverse() * peak_foot;
    let foot_axis = foot_delta.to_scaled_axis();
    assert!(
        foot_axis.x > 0.15,
        "rear high-heel foot should plantarflex (heel lift), got delta {foot_axis}"
    );

    // Rear toe counter-bends dorsally relative to the foot instead of folding
    // the wrong way.
    let peak_relative = peak_foot.inverse() * peak_toe;
    let toe_bend = peak_relative * rest_relative.inverse();
    let toe_axis = toe_bend.to_scaled_axis();
    assert!(
        toe_axis.x < -0.2,
        "rear toe should counter-bend dorsally, got {toe_axis}"
    );
    assert!(
        toe_bend.angle_between(Quat::IDENTITY).to_degrees() < 25.0,
        "toe counter-bend stays anatomically plausible"
    );

    // The toe tip stays close to its rest horizontal orientation while the
    // heel lifts, so the forefoot does not point into the floor.
    let toe_world_error = peak_toe.angle_between(rest_toe).to_degrees();
    let foot_world_error = peak_foot.angle_between(rest_foot).to_degrees();
    assert!(
        toe_world_error < 10.0 && toe_world_error + 8.0 < foot_world_error,
        "toe error {toe_world_error:.1}° should stay much smaller than heel/foot error {foot_world_error:.1}°"
    );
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

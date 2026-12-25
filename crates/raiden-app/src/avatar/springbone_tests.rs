//! L2 acceptance test: offline spring-bone chains over the repository's CC0
//! synthetic fixture (`synthetic-springbone.glb`).
//!
//! The fixture passes production validation, spawns headlessly with the same
//! `Name`/`Transform`/`ChildOf` query the app uses, binds hair/skirt/sleeve
//! chains, and is animated through the real procedural squat and lateral-raise
//! tracks. Secondary joints must rotate dynamically without touching core
//! bones, freeze exactly while paused, and clear on a hot avatar reset.

use std::collections::HashMap;
use std::path::PathBuf;

use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use raiden_avatar::springbone::SpringChainKind;
use raiden_avatar::validate_glb;
use raiden_exercise::ExerciseId;
use serde_json::Value;

use crate::avatar::pose::ProceduralPoseTrack;
use crate::avatar::rig::AvatarRig;

const FIXTURE: &str = "synthetic-springbone.glb";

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

struct SpringFixture {
    world: World,
    entities: Vec<Entity>,
    by_name: HashMap<String, Entity>,
    rig: AvatarRig,
    chain_joint_names: Vec<String>,
}

impl SpringFixture {
    fn new() -> Self {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../raiden-avatar/tests/fixtures")
            .join(FIXTURE);
        let bytes = std::fs::read(&path).expect("synthetic spring-bone fixture");
        let validated = validate_glb(&bytes).expect("fixture must pass production validation");
        let skeleton = validated.skeleton().clone();
        let chains = validated.spring_chains().to_vec();
        assert_eq!(skeleton.len(), 17);
        assert_eq!(chains.len(), 3);
        assert_eq!(
            chains
                .iter()
                .filter(|chain| chain.kind == SpringChainKind::Hair)
                .count(),
            1
        );
        assert_eq!(
            chains
                .iter()
                .filter(|chain| chain.kind == SpringChainKind::Skirt)
                .count(),
            1
        );
        assert_eq!(
            chains
                .iter()
                .filter(|chain| chain.kind == SpringChainKind::Cloth)
                .count(),
            1
        );
        let chain_joint_names: Vec<String> = chains
            .iter()
            .flat_map(|chain| chain.joints.iter().cloned())
            .collect();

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
            assert_eq!(rig.bind(&skeleton, &chains, &query), 17);
            assert!(rig.is_complete());
        }
        assert_eq!(rig.spring_chain_count(), 3);
        assert_eq!(rig.spring_joint_count(), 11);

        Self {
            world,
            entities,
            by_name,
            rig,
            chain_joint_names,
        }
    }

    fn step(&mut self, exercise: ExerciseId, elapsed: f32, dt: f32, playing: bool) {
        let track = ProceduralPoseTrack::new(exercise);
        let mut state = SystemState::<Query<&mut Transform>>::new(&mut self.world);
        let mut transforms = state.get_mut(&mut self.world).expect("transform query");
        self.rig
            .animate_track(&track, elapsed, dt, playing, &mut transforms);
    }

    fn spring_rotations(&mut self) -> Vec<Quat> {
        let mut state = SystemState::<Query<&Transform>>::new(&mut self.world);
        let query = state.get(&self.world).expect("transform query");
        self.chain_joint_names
            .iter()
            .map(|name| {
                let entity = self.by_name[name];
                query.get(entity).expect("joint transform").rotation
            })
            .collect()
    }

    fn core_rotations(&mut self) -> Vec<Quat> {
        let mut state = SystemState::<Query<&Transform>>::new(&mut self.world);
        let query = state.get(&self.world).expect("transform query");
        ["Hips", "Spine", "Chest", "Head", "LeftThigh", "RightThigh"]
            .iter()
            .map(|name| query.get(self.by_name[*name]).expect("core").rotation)
            .collect()
    }
}

fn rotation_angle(rotation: Quat) -> f32 {
    let w = rotation.w.abs().min(1.0);
    2.0 * w.acos()
}

#[test]
fn fixture_binds_three_classified_chains_and_moves_dynamically_in_squat_and_raise() {
    let mut fixture = SpringFixture::new();
    let rest = fixture.spring_rotations();

    // Goblet squat: hips drop and the torso hinges. Hair and skirt chains must
    // swing while core bones stay finite.
    let track = ProceduralPoseTrack::new(ExerciseId::GobletSquat);
    let cycle = track.cycle_seconds();
    let mut min_angles = vec![f32::INFINITY; rest.len()];
    let mut max_angles = vec![0.0_f32; rest.len()];
    let dt = 1.0 / 60.0;
    let frames = (2.0 * cycle / dt) as usize;
    for frame in 0..frames {
        let elapsed = frame as f32 * dt;
        fixture.step(ExerciseId::GobletSquat, elapsed, dt, true);
        let rotations = fixture.spring_rotations();
        for (index, rotation) in rotations.iter().enumerate() {
            assert!(rotation.is_finite());
            assert!((rotation.length_squared() - 1.0).abs() < 1e-3);
            let angle = rotation_angle(*rotation);
            min_angles[index] = min_angles[index].min(angle);
            max_angles[index] = max_angles[index].max(angle);
        }
    }
    for (index, name) in fixture.chain_joint_names.iter().enumerate() {
        if name.contains("Hair") || name.contains("Skirt") {
            let range = max_angles[index] - min_angles[index];
            assert!(
                range > 0.004,
                "squat should animate {name}: range {range} rad (min {} max {})",
                min_angles[index],
                max_angles[index]
            );
            assert!(
                max_angles[index] < 60.0_f32.to_radians(),
                "{name} exceeded a plausible angle: {}",
                max_angles[index]
            );
        }
    }
    let core_after_squat = fixture.core_rotations();
    assert!(core_after_squat.iter().all(|rotation| rotation.is_finite()));

    // Lateral raise moves the arms, so the sleeve chain must react dynamically.
    let mut sleeve_min = f32::INFINITY;
    let mut sleeve_max = 0.0_f32;
    let raise_cycle = ProceduralPoseTrack::new(ExerciseId::LateralRaise).cycle_seconds();
    let raise_frames = (2.0 * raise_cycle / dt) as usize;
    for frame in 0..raise_frames {
        let elapsed = frame as f32 * dt;
        fixture.step(ExerciseId::LateralRaise, elapsed, dt, true);
        let rotations = fixture.spring_rotations();
        for (index, name) in fixture.chain_joint_names.iter().enumerate() {
            if name.contains("Sleeve") {
                let angle = rotation_angle(rotations[index]);
                sleeve_min = sleeve_min.min(angle);
                sleeve_max = sleeve_max.max(angle);
            }
        }
    }
    assert!(
        sleeve_max - sleeve_min > 0.02,
        "lateral raise should animate the sleeve chain: {sleeve_min}..{sleeve_max}"
    );
}

#[test]
fn pause_freezes_spring_joints_exactly_and_reset_clears_the_chains() {
    let mut fixture = SpringFixture::new();
    let dt = 1.0 / 60.0;
    for frame in 0..90 {
        fixture.step(ExerciseId::GobletSquat, frame as f32 * dt, dt, true);
    }
    let paused_elapsed = 90.0 * dt;
    let before_pause = fixture.spring_rotations();
    assert!(
        before_pause
            .iter()
            .any(|rotation| rotation_angle(*rotation) > 1e-4),
        "chains should have moved before pausing"
    );
    for _ in 0..90 {
        fixture.step(ExerciseId::GobletSquat, paused_elapsed, dt, false);
    }
    let during_pause = fixture.spring_rotations();
    for (index, (before, frozen)) in before_pause.iter().zip(&during_pause).enumerate() {
        assert!(
            before.angle_between(*frozen) < 1e-6,
            "spring joint {index} moved while paused: {} rad",
            before.angle_between(*frozen)
        );
    }

    // Resume advances smoothly without a jump.
    fixture.step(ExerciseId::GobletSquat, paused_elapsed + dt, dt, true);
    let after_resume = fixture.spring_rotations();
    for (index, (frozen, resumed)) in during_pause.iter().zip(&after_resume).enumerate() {
        assert!(
            frozen.angle_between(*resumed) < 0.12,
            "spring joint {index} jumped on resume: {} rad",
            frozen.angle_between(*resumed)
        );
    }

    // Hot swap / page reset: old chain state is dropped completely and a
    // rebound fixture starts fresh with the same chain counts.
    fixture.rig.reset();
    assert_eq!(fixture.rig.spring_chain_count(), 0);
    assert_eq!(fixture.rig.spring_joint_count(), 0);
    assert_eq!(fixture.rig.bound_count(), 0);

    let bytes = std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../raiden-avatar/tests/fixtures")
            .join(FIXTURE),
    )
    .expect("fixture");
    let validated = validate_glb(&bytes).expect("fixture");
    let skeleton = validated.skeleton().clone();
    let chains = validated.spring_chains().to_vec();
    {
        let mut state =
            SystemState::<Query<(Entity, Option<&Name>, &Transform, Option<&ChildOf>)>>::new(
                &mut fixture.world,
            );
        let query = state.get(&fixture.world).expect("bind query");
        assert_eq!(fixture.rig.bind(&skeleton, &chains, &query), 17);
    }
    assert_eq!(fixture.rig.spring_chain_count(), 3);
    assert_eq!(fixture.rig.spring_joint_count(), 11);
    let rebound = fixture.spring_rotations();
    for rotation in rebound {
        assert!(rotation.is_finite());
    }
    // `entities` is kept so the fixture world mirrors the app hierarchy.
    assert_eq!(fixture.entities.len(), 30);
}

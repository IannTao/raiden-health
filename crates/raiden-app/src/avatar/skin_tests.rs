//! L2 acceptance test: offline linear-blend skinning over the repository's
//! CC0 synthetic MMD-style `.glb` fixture.
//!
//! The fixture is validated with the production `validate_glb` path, its node
//! hierarchy is spawned headlessly, driven through the real canonical
//! retargeting layer, and skinned on the CPU with its `JOINTS_0`/`WEIGHTS_0`
//! and inverse bind matrices. Forearm/hand-dominated vertices must move more
//! than 0.15 m in the curl, lateral raise and press.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use raiden_avatar::{BoneRole, SkeletonProfile, validate_glb};
use raiden_exercise::ExerciseId;
use serde_json::Value;

use crate::avatar::pose::ProceduralPoseTrack;
use crate::avatar::rig::AvatarRig;

const FIXTURE: &str = "synthetic-mmd-arms.glb";

#[derive(Debug, Clone)]
struct GlbNode {
    name: Option<String>,
    translation: Vec3,
    rotation: Quat,
    parent: Option<usize>,
}

#[derive(Debug)]
struct GlbData {
    nodes: Vec<GlbNode>,
    skin_joints: Vec<usize>,
    inverse_bind: Vec<[f32; 16]>,
    positions: Vec<[f32; 3]>,
    joints: Vec<[u16; 4]>,
    weights: Vec<[f32; 4]>,
}

fn read_glb_chunks(bytes: &[u8]) -> (Value, Vec<u8>) {
    assert_eq!(&bytes[0..4], b"glTF");
    let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let json_end = 20 + json_len;
    let json: Value = serde_json::from_slice(&bytes[20..json_end]).expect("glb json");
    let bin_len = u32::from_le_bytes(bytes[json_end..json_end + 4].try_into().unwrap()) as usize;
    let bin_start = json_end + 8;
    let bin = bytes[bin_start..bin_start + bin_len].to_vec();
    (json, bin)
}

fn accessor_layout(json: &Value, index: usize) -> (usize, usize, usize, usize, usize) {
    let accessor = &json["accessors"][index];
    let view_index = accessor["bufferView"].as_u64().unwrap() as usize;
    let view = &json["bufferViews"][view_index];
    let base = view.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize
        + accessor
            .get("byteOffset")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
    let component_type = accessor["componentType"].as_u64().unwrap();
    let component_size = match component_type {
        5123 => 2,
        5126 => 4,
        other => panic!("unsupported fixture component type {other}"),
    };
    let components = match accessor["type"].as_str().unwrap() {
        "SCALAR" => 1,
        "VEC3" => 3,
        "VEC4" => 4,
        "MAT4" => 16,
        other => panic!("unsupported fixture accessor type {other}"),
    };
    let count = accessor["count"].as_u64().unwrap() as usize;
    let stride = view
        .get("byteStride")
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .unwrap_or(component_size * components);
    (base, count, components, component_size, stride)
}

fn read_f32_accessor(json: &Value, bin: &[u8], index: usize) -> Vec<Vec<f32>> {
    let (base, count, components, _, stride) = accessor_layout(json, index);
    (0..count)
        .map(|row| {
            let row_start = base + row * stride;
            (0..components)
                .map(|component| {
                    let start = row_start + component * 4;
                    f32::from_le_bytes(bin[start..start + 4].try_into().unwrap())
                })
                .collect()
        })
        .collect()
}

fn read_u16_accessor(json: &Value, bin: &[u8], index: usize) -> Vec<Vec<u16>> {
    let (base, count, components, _, stride) = accessor_layout(json, index);
    (0..count)
        .map(|row| {
            let row_start = base + row * stride;
            (0..components)
                .map(|component| {
                    let start = row_start + component * 2;
                    u16::from_le_bytes(bin[start..start + 2].try_into().unwrap())
                })
                .collect()
        })
        .collect()
}

fn parse_fixture(bytes: &[u8]) -> GlbData {
    let (json, bin) = read_glb_chunks(bytes);
    let nodes_json = json["nodes"].as_array().expect("nodes");
    let mut parents = vec![None; nodes_json.len()];
    for (index, node) in nodes_json.iter().enumerate() {
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children {
                parents[child.as_u64().unwrap() as usize] = Some(index);
            }
        }
    }
    let nodes = nodes_json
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
            GlbNode {
                name: node
                    .get("name")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                translation,
                rotation,
                parent: parents[index],
            }
        })
        .collect();

    let skin = &json["skins"][0];
    let skin_joints: Vec<usize> = skin["joints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|joint| joint.as_u64().unwrap() as usize)
        .collect();
    let inverse_bind: Vec<[f32; 16]> = read_f32_accessor(
        &json,
        &bin,
        skin["inverseBindMatrices"].as_u64().unwrap() as usize,
    )
    .into_iter()
    .map(|row| {
        let mut matrix = [0.0_f32; 16];
        matrix.copy_from_slice(&row);
        matrix
    })
    .collect();
    let primitive = &json["meshes"][0]["primitives"][0];
    let attributes = &primitive["attributes"];
    let positions: Vec<[f32; 3]> = read_f32_accessor(
        &json,
        &bin,
        attributes["POSITION"].as_u64().unwrap() as usize,
    )
    .into_iter()
    .map(|row| [row[0], row[1], row[2]])
    .collect();
    let joints: Vec<[u16; 4]> = read_u16_accessor(
        &json,
        &bin,
        attributes["JOINTS_0"].as_u64().unwrap() as usize,
    )
    .into_iter()
    .map(|row| [row[0], row[1], row[2], row[3]])
    .collect();
    let weights: Vec<[f32; 4]> = read_f32_accessor(
        &json,
        &bin,
        attributes["WEIGHTS_0"].as_u64().unwrap() as usize,
    )
    .into_iter()
    .map(|row| [row[0], row[1], row[2], row[3]])
    .collect();
    assert_eq!(positions.len(), joints.len());
    assert_eq!(positions.len(), weights.len());
    assert_eq!(inverse_bind.len(), skin_joints.len());

    GlbData {
        nodes,
        skin_joints,
        inverse_bind,
        positions,
        joints,
        weights,
    }
}

struct SkinnedFixture {
    world: World,
    data: GlbData,
    entities: Vec<Entity>,
    rig: AvatarRig,
    role_slots: BTreeMap<BoneRole, usize>,
}

impl SkinnedFixture {
    fn new() -> Self {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../raiden-avatar/tests/fixtures")
            .join(FIXTURE);
        let bytes = std::fs::read(&path).expect("synthetic MMD arm fixture");
        let validated = validate_glb(&bytes).expect("fixture must pass production validation");
        let skeleton: SkeletonProfile = validated.skeleton().clone();
        assert_eq!(skeleton.len(), 17);
        assert_eq!(skeleton.node_name(BoneRole::Hips), Some("腰"));
        assert_eq!(skeleton.node_name(BoneRole::LeftForeArm), Some("ひじ.L"));
        assert_eq!(skeleton.node_name(BoneRole::RightHand), Some("手首.R"));
        assert_eq!(skeleton.node_name(BoneRole::LeftThigh), Some("足D.L"));

        let data = parse_fixture(&bytes);
        let mut world = World::new();
        let mut entities = Vec::with_capacity(data.nodes.len());
        for node in &data.nodes {
            let mut entity = world.spawn(Transform {
                translation: node.translation,
                rotation: node.rotation,
                scale: Vec3::ONE,
            });
            if let Some(name) = &node.name {
                entity.insert(Name::new(name.clone()));
            }
            if let Some(parent) = node.parent {
                entity.insert(ChildOf(entities[parent]));
            }
            entities.push(entity.id());
        }

        let mut rig = AvatarRig::default();
        {
            let mut bind_state = SystemState::<
                Query<(Entity, Option<&Name>, &Transform, Option<&ChildOf>)>,
            >::new(&mut world);
            let query = bind_state.get(&world).expect("bind query");
            assert_eq!(rig.bind(&skeleton, &[], &query), 17);
            assert!(rig.is_complete());
        }

        let mut role_slots = BTreeMap::new();
        for role in raiden_avatar::CORE_BONES {
            let name = skeleton.node_name(role).expect("role name");
            let node_index = data
                .nodes
                .iter()
                .position(|node| node.name.as_deref() == Some(name))
                .expect("role node");
            let slot = data
                .skin_joints
                .iter()
                .position(|joint| *joint == node_index)
                .expect("role joint slot");
            role_slots.insert(role, slot);
        }

        Self {
            world,
            data,
            entities,
            rig,
            role_slots,
        }
    }

    fn skin_current(&mut self) -> Vec<Vec3> {
        let locals: Vec<(Vec3, Quat)> = {
            let mut state = SystemState::<Query<&Transform>>::new(&mut self.world);
            let query = state.get(&self.world).expect("transform query");
            self.entities
                .iter()
                .map(|&entity| {
                    let transform = query.get(entity).expect("node transform");
                    (transform.translation, transform.rotation)
                })
                .collect()
        };
        let mut cache = HashMap::new();
        let world_poses: Vec<(Vec3, Quat)> = (0..self.data.nodes.len())
            .map(|index| node_world_pose(index, &self.data.nodes, &locals, &mut cache))
            .collect();
        let joint_matrices: Vec<Mat4> = self
            .data
            .skin_joints
            .iter()
            .enumerate()
            .map(|(slot, &node_index)| {
                let (position, rotation) = world_poses[node_index];
                let world = Mat4::from_translation(position) * Mat4::from_quat(rotation);
                let inverse_bind = Mat4::from_cols_array(&self.data.inverse_bind[slot]);
                world * inverse_bind
            })
            .collect();
        self.data
            .positions
            .iter()
            .enumerate()
            .map(|(vertex, position)| {
                let mut skinned = Vec3::ZERO;
                for influence in 0..4 {
                    let weight = self.data.weights[vertex][influence];
                    if weight == 0.0 {
                        continue;
                    }
                    let slot = self.data.joints[vertex][influence] as usize;
                    let point = joint_matrices[slot]
                        * Vec4::new(position[0], position[1], position[2], 1.0);
                    skinned += Vec3::new(point.x, point.y, point.z) * weight;
                }
                skinned
            })
            .collect()
    }

    fn animate_and_skin(&mut self, exercise: ExerciseId, phase: f32) -> Vec<Vec3> {
        let track = ProceduralPoseTrack::new(exercise);
        let elapsed = track.cycle_seconds() * phase;
        {
            let mut transforms_state = SystemState::<Query<&mut Transform>>::new(&mut self.world);
            let mut transforms = transforms_state
                .get_mut(&mut self.world)
                .expect("transform query");
            self.rig
                .animate_track(&track, elapsed, 1.0 / 60.0, true, &mut transforms);
        }
        self.skin_current()
    }

    fn forearm_hand_weight(&self, vertex: usize) -> f32 {
        let dominated = [
            self.role_slots[&BoneRole::LeftForeArm],
            self.role_slots[&BoneRole::LeftHand],
            self.role_slots[&BoneRole::RightForeArm],
            self.role_slots[&BoneRole::RightHand],
        ];
        self.data.joints[vertex]
            .iter()
            .zip(self.data.weights[vertex])
            .filter(|(slot, _)| dominated.contains(&(**slot as usize)))
            .map(|(_, weight)| weight)
            .sum()
    }
}

fn node_world_pose(
    index: usize,
    nodes: &[GlbNode],
    locals: &[(Vec3, Quat)],
    cache: &mut HashMap<usize, (Vec3, Quat)>,
) -> (Vec3, Quat) {
    if let Some(&cached) = cache.get(&index) {
        return cached;
    }
    let (translation, rotation) = locals[index];
    let (parent_position, parent_rotation) = match nodes[index].parent {
        Some(parent) => node_world_pose(parent, nodes, locals, cache),
        None => (Vec3::ZERO, Quat::IDENTITY),
    };
    let position = parent_position + parent_rotation * translation;
    let orientation = (parent_rotation * rotation).normalize();
    cache.insert(index, (position, orientation));
    (position, orientation)
}

#[test]
fn synthetic_mmd_fixture_skinning_moves_forearm_and_hand_vertices() {
    let mut fixture = SkinnedFixture::new();

    // At bind rest the full skinning matrix chain must reproduce the mesh.
    let rest_skinned = fixture.skin_current();
    for (vertex, (skinned, authored)) in
        rest_skinned.iter().zip(&fixture.data.positions).enumerate()
    {
        let authored = Vec3::new(authored[0], authored[1], authored[2]);
        assert!(
            (*skinned - authored).length() < 1e-3,
            "rest skinning vertex {vertex}: {skinned:?} vs {authored:?}"
        );
    }

    let dominated: Vec<usize> = (0..fixture.data.positions.len())
        .filter(|&vertex| fixture.forearm_hand_weight(vertex) >= 0.5)
        .collect();
    assert!(
        dominated.len() >= 4,
        "fixture must have forearm/hand-dominated vertices, got {dominated:?}"
    );

    for exercise in [
        ExerciseId::BicepsCurl,
        ExerciseId::LateralRaise,
        ExerciseId::StandingPress,
    ] {
        let start = fixture.animate_and_skin(exercise, 0.0);
        let peak = fixture.animate_and_skin(exercise, 0.5);
        for &vertex in &dominated {
            let displacement = (peak[vertex] - start[vertex]).length();
            assert!(
                displacement > 0.15,
                "{exercise:?} vertex {vertex} (forearm/hand weight {}) moved only {displacement} m",
                fixture.forearm_hand_weight(vertex)
            );
        }
    }
}

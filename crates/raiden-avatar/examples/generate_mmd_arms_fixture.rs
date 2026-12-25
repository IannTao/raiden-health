//! Generates the CC0 synthetic MMD-style arm-skinning fixture used by the
//! offline skinning test (L2 of #86).
//!
//! Run from the workspace root:
//!
//! ```text
//! cargo run -p raiden-avatar --example generate_mmd_arms_fixture
//! ```
//!
//! The output is deterministic and tiny: a 17-bone MMD-named humanoid in an
//! A-pose with arbitrary bone roll, plus a tiny mesh whose forearm/hand
//! vertices are weighted to `ひじ.*` / `手首.*`. It contains no third-party
//! model, texture, animation or screenshot; it is CC0-1.0 like the built-in
//! placeholder.

use std::f32::consts::FRAC_PI_4;
use std::fs;
use std::path::PathBuf;

use raiden_avatar::validate_glb;
use serde_json::{Value, json};

type Vec3 = [f32; 3];
type Quat = [f32; 4]; // x, y, z, w

const IDENTITY: Quat = [0.0, 0.0, 0.0, 1.0];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/synthetic-mmd-arms.glb")
        });
    let bytes = build_glb();
    let avatar = validate_glb(&bytes)?;
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&output, &bytes)?;
    println!(
        "wrote {} ({} bytes, {} meshes, {} bones)",
        output.display(),
        bytes.len(),
        avatar.mesh_count(),
        avatar.skeleton().len()
    );
    Ok(())
}

fn q_mul(a: Quat, b: Quat) -> Quat {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    let q = [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ];
    q_normalize(q)
}

fn q_normalize(q: Quat) -> Quat {
    let length = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    [q[0] / length, q[1] / length, q[2] / length, q[3] / length]
}

fn q_axis_angle(axis: Vec3, angle: f32) -> Quat {
    let half = angle * 0.5;
    let s = half.sin();
    q_normalize([axis[0] * s, axis[1] * s, axis[2] * s, half.cos()])
}

fn q_rotate(q: Quat, v: Vec3) -> Vec3 {
    // Standard unit-quaternion vector rotation: v + 2q_w(q_v × v) +
    // 2(q_v × (q_v × v)). Kept independent of `q_mul` because that helper
    // normalizes its result, which would rescale a pure quaternion.
    let [x, y, z, w] = q;
    let cross = [
        y * v[2] - z * v[1],
        z * v[0] - x * v[2],
        x * v[1] - y * v[0],
    ];
    let cross2 = [
        y * cross[2] - z * cross[1],
        z * cross[0] - x * cross[2],
        x * cross[1] - y * cross[0],
    ];
    [
        v[0] + 2.0 * (w * cross[0] + cross2[0]),
        v[1] + 2.0 * (w * cross[1] + cross2[1]),
        v[2] + 2.0 * (w * cross[2] + cross2[2]),
    ]
}

fn q_to_mat3(q: Quat) -> [[f32; 3]; 3] {
    let [x, y, z, w] = q;
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + z * w),
            2.0 * (x * z - y * w),
        ],
        [
            2.0 * (x * y - z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + x * w),
        ],
        [
            2.0 * (x * z + y * w),
            2.0 * (y * z - x * w),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

/// Column-major 4x4 inverse of a rigid world transform (rotation, position).
fn inverse_rigid_column_major(rotation: Quat, position: Vec3) -> [f32; 16] {
    let m = q_to_mat3(rotation);
    // Inverse rotation is the transpose of m.
    let r00 = m[0][0];
    let r10 = m[0][1];
    let r20 = m[0][2];
    let r01 = m[1][0];
    let r11 = m[1][1];
    let r21 = m[1][2];
    let r02 = m[2][0];
    let r12 = m[2][1];
    let r22 = m[2][2];
    // t_inv = -R^T * p
    let tx = -(r00 * position[0] + r10 * position[1] + r20 * position[2]);
    let ty = -(r01 * position[0] + r11 * position[1] + r21 * position[2]);
    let tz = -(r02 * position[0] + r12 * position[1] + r22 * position[2]);
    [
        r00, r01, r02, 0.0, //
        r10, r11, r12, 0.0, //
        r20, r21, r22, 0.0, //
        tx, ty, tz, 1.0,
    ]
}

fn normalize(v: Vec3) -> Vec3 {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / length, v[1] / length, v[2] / length]
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(v: Vec3, amount: f32) -> Vec3 {
    [v[0] * amount, v[1] * amount, v[2] * amount]
}

struct NodeSpec {
    name: &'static str,
    parent: Option<usize>,
    translation: Vec3,
    rotation: Quat,
}

fn nodes() -> Vec<NodeSpec> {
    vec![
        NodeSpec {
            name: "Armature",
            parent: None,
            translation: [0.0; 3],
            rotation: IDENTITY,
        },
        NodeSpec {
            name: "腰",
            parent: Some(0),
            translation: [0.0, 1.0, 0.0],
            rotation: IDENTITY,
        },
        NodeSpec {
            name: "上半身",
            parent: Some(1),
            translation: [0.0, 0.11, 0.0],
            rotation: [0.0, (0.15_f32).sin(), 0.0, (0.15_f32).cos()],
        },
        NodeSpec {
            name: "上半身2",
            parent: Some(2),
            translation: [0.0, 0.34, 0.0],
            rotation: [0.0, (-0.15_f32).sin(), 0.0, (0.15_f32).cos()],
        },
        NodeSpec {
            name: "首",
            parent: Some(3),
            translation: [0.0, 0.23, 0.0],
            rotation: IDENTITY,
        },
        NodeSpec {
            name: "頭",
            parent: Some(4),
            translation: [0.0, 0.08, 0.0],
            rotation: q_axis_angle([0.0, 1.0, 0.0], 0.45),
        },
        // Left arm: 45-degree A-pose with a deliberately non-aligned bone roll.
        NodeSpec {
            name: "腕.L",
            parent: Some(3),
            translation: [0.22, 0.17, 0.0],
            rotation: q_mul(
                q_axis_angle([0.0, 0.0, 1.0], FRAC_PI_4),
                q_axis_angle([0.0, 1.0, 0.0], 1.1),
            ),
        },
        NodeSpec {
            name: "ひじ.L",
            parent: Some(6),
            translation: [0.0, -0.28, 0.0],
            rotation: q_axis_angle([0.0, 1.0, 0.0], -0.8),
        },
        NodeSpec {
            name: "手首.L",
            parent: Some(7),
            translation: [0.0, -0.26, 0.0],
            rotation: q_axis_angle([0.0, 1.0, 0.0], 0.5),
        },
        NodeSpec {
            name: "腕.R",
            parent: Some(3),
            translation: [-0.22, 0.17, 0.0],
            rotation: q_mul(
                q_axis_angle([0.0, 0.0, 1.0], -FRAC_PI_4),
                q_axis_angle([0.0, 1.0, 0.0], -2.1),
            ),
        },
        NodeSpec {
            name: "ひじ.R",
            parent: Some(9),
            translation: [0.0, -0.28, 0.0],
            rotation: q_axis_angle([0.0, 1.0, 0.0], 1.7),
        },
        NodeSpec {
            name: "手首.R",
            parent: Some(10),
            translation: [0.0, -0.26, 0.0],
            rotation: q_axis_angle([0.0, 1.0, 0.0], -0.6),
        },
        NodeSpec {
            name: "足D.L",
            parent: Some(1),
            translation: [0.11, -0.06, 0.0],
            rotation: IDENTITY,
        },
        NodeSpec {
            name: "ひざD.L",
            parent: Some(12),
            translation: [0.0, -0.42, 0.0],
            rotation: IDENTITY,
        },
        NodeSpec {
            name: "足首D.L",
            parent: Some(13),
            translation: [0.0, -0.40, 0.0],
            rotation: IDENTITY,
        },
        NodeSpec {
            name: "足D.R",
            parent: Some(1),
            translation: [-0.11, -0.06, 0.0],
            rotation: IDENTITY,
        },
        NodeSpec {
            name: "ひざD.R",
            parent: Some(15),
            translation: [0.0, -0.42, 0.0],
            rotation: IDENTITY,
        },
        NodeSpec {
            name: "足首D.R",
            parent: Some(16),
            translation: [0.0, -0.40, 0.0],
            rotation: IDENTITY,
        },
        NodeSpec {
            name: "Body",
            parent: Some(0),
            translation: [0.0; 3],
            rotation: IDENTITY,
        },
    ]
}

fn skin_joints() -> Vec<usize> {
    // Role order: Hips, Spine, Chest, Neck, Head, then arms/legs both sides.
    vec![
        1, 2, 3, 4, 5, // torso
        6, 7, 8, // left arm
        9, 10, 11, // right arm
        12, 13, 14, // left leg
        15, 16, 17, // right leg
    ]
}

fn build_glb() -> Vec<u8> {
    let nodes_spec = nodes();
    let joints = skin_joints();
    let slot_of = |node_index: usize| -> u16 {
        joints
            .iter()
            .position(|joint| *joint == node_index)
            .expect("skin joint") as u16
    };

    // Rest world transforms of every node.
    let mut world: Vec<(Vec3, Quat)> = Vec::with_capacity(nodes_spec.len());
    for node in &nodes_spec {
        match node.parent {
            None => world.push((node.translation, node.rotation)),
            Some(parent) => {
                let (parent_pos, parent_rot) = world[parent];
                let pos = add(parent_pos, q_rotate(parent_rot, node.translation));
                let rot = q_mul(parent_rot, node.rotation);
                world.push((pos, rot));
            }
        }
    }

    let pos_of = |node_index: usize| world[node_index].0;
    let left_shoulder = pos_of(6);
    let left_elbow = pos_of(7);
    let left_wrist = pos_of(8);
    let left_upper_dir = normalize(add(left_elbow, scale(left_shoulder, -1.0)));
    let left_fore_dir = normalize(add(left_wrist, scale(left_elbow, -1.0)));
    let right_shoulder = pos_of(9);
    let right_elbow = pos_of(10);
    let right_wrist = pos_of(11);
    let right_upper_dir = normalize(add(right_elbow, scale(right_shoulder, -1.0)));
    let right_fore_dir = normalize(add(right_wrist, scale(right_elbow, -1.0)));

    let forearm_slot = slot_of(7);
    let hand_slot = slot_of(8);
    let right_forearm_slot = slot_of(10);
    let right_hand_slot = slot_of(11);
    let upper_slot = slot_of(6);
    let right_upper_slot = slot_of(9);

    let left_forearm_vertex = add(left_elbow, scale(left_fore_dir, 0.13));
    let left_hand_vertex = add(left_wrist, scale(left_fore_dir, 0.10));
    let left_blend_vertex = add(left_elbow, scale(left_fore_dir, 0.20));
    let left_upper_vertex = add(left_shoulder, scale(left_upper_dir, 0.14));
    let right_forearm_vertex = add(right_elbow, scale(right_fore_dir, 0.13));
    let right_hand_vertex = add(right_wrist, scale(right_fore_dir, 0.10));
    let right_blend_vertex = add(right_elbow, scale(right_fore_dir, 0.20));
    let right_upper_vertex = add(right_shoulder, scale(right_upper_dir, 0.14));

    let positions: [[f32; 3]; 8] = [
        left_forearm_vertex,
        left_hand_vertex,
        left_blend_vertex,
        left_upper_vertex,
        right_forearm_vertex,
        right_hand_vertex,
        right_blend_vertex,
        right_upper_vertex,
    ];
    let joints_0: [[u16; 4]; 8] = [
        [forearm_slot, 0, 0, 0],
        [hand_slot, 0, 0, 0],
        [forearm_slot, hand_slot, 0, 0],
        [upper_slot, 0, 0, 0],
        [right_forearm_slot, 0, 0, 0],
        [right_hand_slot, 0, 0, 0],
        [right_forearm_slot, right_hand_slot, 0, 0],
        [right_upper_slot, 0, 0, 0],
    ];
    let weights_0: [[f32; 4]; 8] = [
        [1.0, 0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.5, 0.5, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.5, 0.5, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
    ];
    let indices: [u16; 12] = [0, 1, 2, 4, 5, 6, 0, 3, 1, 4, 7, 5];

    let inverse_bind: Vec<[f32; 16]> = joints
        .iter()
        .map(|&node_index| {
            let (position, rotation) = world[node_index];
            inverse_rigid_column_major(rotation, position)
        })
        .collect();

    let mut bin = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();

    let mut push_view = |bin: &mut Vec<u8>, bytes: &[u8], target: Option<u32>| -> usize {
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let offset = bin.len();
        bin.extend_from_slice(bytes);
        let mut view = json!({ "buffer": 0, "byteOffset": offset, "byteLength": bytes.len() });
        if let Some(target) = target {
            view["target"] = json!(target);
        }
        views.push(view);
        views.len() - 1
    };

    // POSITION
    let mut pos_bytes = Vec::new();
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for position in &positions {
        for (axis, value) in position.iter().enumerate() {
            min[axis] = min[axis].min(*value);
            max[axis] = max[axis].max(*value);
        }
        for value in position {
            pos_bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    let pos_view = push_view(&mut bin, &pos_bytes, Some(34962));
    accessors.push(json!({
        "bufferView": pos_view,
        "componentType": 5126,
        "count": positions.len(),
        "type": "VEC3",
        "min": min,
        "max": max
    }));

    // JOINTS_0
    let mut joint_bytes = Vec::new();
    for row in &joints_0 {
        for value in row {
            joint_bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    let joint_view = push_view(&mut bin, &joint_bytes, Some(34962));
    accessors.push(json!({
        "bufferView": joint_view,
        "componentType": 5123,
        "count": joints_0.len(),
        "type": "VEC4"
    }));

    // WEIGHTS_0
    let mut weight_bytes = Vec::new();
    for row in &weights_0 {
        for value in row {
            weight_bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    let weight_view = push_view(&mut bin, &weight_bytes, Some(34962));
    accessors.push(json!({
        "bufferView": weight_view,
        "componentType": 5126,
        "count": weights_0.len(),
        "type": "VEC4"
    }));

    // inverseBindMatrices
    let mut ibm_bytes = Vec::new();
    for matrix in &inverse_bind {
        for value in matrix {
            ibm_bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    let ibm_view = push_view(&mut bin, &ibm_bytes, None);
    accessors.push(json!({
        "bufferView": ibm_view,
        "componentType": 5126,
        "count": inverse_bind.len(),
        "type": "MAT4"
    }));

    // indices
    let mut index_bytes = Vec::new();
    for value in indices {
        index_bytes.extend_from_slice(&value.to_le_bytes());
    }
    let index_view = push_view(&mut bin, &index_bytes, Some(34963));
    accessors.push(json!({
        "bufferView": index_view,
        "componentType": 5123,
        "count": indices.len(),
        "type": "SCALAR"
    }));

    // Build nodes with children arrays.
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); nodes_spec.len()];
    for (index, node) in nodes_spec.iter().enumerate() {
        if let Some(parent) = node.parent {
            children[parent].push(index);
        }
    }
    let nodes: Vec<Value> = nodes_spec
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let mut value = json!({ "name": node.name });
            if node.translation != [0.0; 3] {
                value["translation"] = json!(node.translation);
            }
            if node.rotation != IDENTITY {
                value["rotation"] = json!(node.rotation);
            }
            if !children[index].is_empty() {
                value["children"] = json!(children[index]);
            }
            if node.name == "Body" {
                value["mesh"] = json!(0);
                value["skin"] = json!(0);
            }
            value
        })
        .collect();

    let document = json!({
        "asset": {
            "version": "2.0",
            "generator": "raiden-health synthetic MMD arm-skinning fixture",
            "copyright": "CC0-1.0 raiden-health contributors"
        },
        "scene": 0,
        "scenes": [{ "name": "SyntheticMmdArms", "nodes": [0] }],
        "nodes": nodes,
        "skins": [{
            "name": "SyntheticMmdRig",
            "joints": joints,
            "inverseBindMatrices": 3
        }],
        "meshes": [{
            "name": "SyntheticMmdArmMesh",
            "primitives": [{
                "attributes": {
                    "POSITION": 0,
                    "JOINTS_0": 1,
                    "WEIGHTS_0": 2
                },
                "indices": 4
            }]
        }],
        "buffers": [{ "byteLength": bin.len() }],
        "bufferViews": views,
        "accessors": accessors
    });
    pack_glb(&document, &bin)
}

fn pack_glb(document: &Value, binary: &[u8]) -> Vec<u8> {
    let mut json_bytes = serde_json::to_vec(document).expect("serialize glTF");
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }
    let mut binary = binary.to_vec();
    while !binary.len().is_multiple_of(4) {
        binary.push(0);
    }
    let total = 12 + 8 + json_bytes.len() + 8 + binary.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    glb.extend_from_slice(&json_bytes);
    glb.extend_from_slice(&(binary.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    glb.extend_from_slice(&binary);
    glb
}

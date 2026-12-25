//! Tiny in-memory GLB fixtures used by the loader tests.
//!
//! These are intentionally JSON-only containers: validation only inspects the
//! container, scene/mesh arrays and node names, so a few hundred bytes are
//! enough to exercise every fallback branch without committing binary fixtures.

use serde_json::{Value, json};

/// Node names for a Mixamo-style humanoid skeleton.
pub const MIXAMO_BONES: &[&str] = &[
    "mixamorig:Hips",
    "mixamorig:Spine",
    "mixamorig:Spine1",
    "mixamorig:Neck",
    "mixamorig:Head",
    "mixamorig:LeftArm",
    "mixamorig:LeftForeArm",
    "mixamorig:RightArm",
    "mixamorig:RightForeArm",
    "mixamorig:LeftUpLeg",
    "mixamorig:LeftLeg",
    "mixamorig:LeftFoot",
    "mixamorig:RightUpLeg",
    "mixamorig:RightLeg",
    "mixamorig:RightFoot",
];

/// Node names from a Blender export (`thigh.L`, `shin.L`, ...).
pub const BLENDER_BONES: &[&str] = &[
    "Hips",
    "Spine",
    "Chest",
    "Head",
    "upper_arm.L",
    "forearm.L",
    "hand.L",
    "upper_arm.R",
    "forearm.R",
    "hand.R",
    "thigh.L",
    "shin.L",
    "foot.L",
    "thigh.R",
    "shin.R",
    "foot.R",
];

/// A minimal valid humanoid GLB using Mixamo names.
pub fn minimal_glb(with_bones: bool) -> Vec<u8> {
    glb_with_nodes(if with_bones {
        MIXAMO_BONES
    } else {
        &["Cube", "Dumbbell"]
    })
}

/// A GLB containing `nodes` names and a single mesh.
pub fn glb_with_nodes(nodes: &[&str]) -> Vec<u8> {
    let nodes: Vec<Value> = nodes.iter().map(|name| json!({ "name": name })).collect();
    glb_from_json(&json!({
        "asset": { "version": "2.0", "generator": "raiden-avatar test fixture" },
        "scene": 0,
        "scenes": [{ "name": "Fixture", "nodes": [0] }],
        "nodes": nodes,
        "meshes": [{ "name": "Body", "primitives": [] }]
    }))
}

/// A minimal Blender-style GLB with one zero-initialized morph target accessor.
///
/// The second accessor omits both `bufferView` and `sparse`, which is valid
/// glTF 2.0 (zeros) and common in Blender 5.2 exports, but rejected by the
/// `gltf` crate validation used by Bevy until the accessor is materialized.
pub fn glb_with_zero_initialized_accessor() -> Vec<u8> {
    let nodes: Vec<Value> = MIXAMO_BONES
        .iter()
        .map(|name| json!({ "name": name }))
        .collect();
    let document = json!({
        "asset": { "version": "2.0", "generator": "raiden-avatar zero-accessor fixture" },
        "scene": 0,
        "scenes": [{ "name": "Fixture", "nodes": [0] }],
        "nodes": nodes,
        "meshes": [{
            "name": "Body",
            "primitives": [{
                "attributes": { "POSITION": 0 },
                "targets": [{ "POSITION": 1 }]
            }]
        }],
        "buffers": [{ "byteLength": 12 }],
        "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": 12 }],
        "accessors": [
            {
                "bufferView": 0,
                "componentType": 5126,
                "count": 1,
                "type": "VEC3",
                "min": [0, 0, 0],
                "max": [0, 0, 0]
            },
            {
                "componentType": 5126,
                "count": 1,
                "type": "VEC3",
                "min": [0, 0, 0],
                "max": [0, 0, 0]
            }
        ]
    });
    glb_from_json_and_bin(&document, &[0u8; 12])
}

/// A minimal Rigify-style skinned GLB whose mesh node carries
/// `JOINTS_0`/`WEIGHTS_0` but omits `node.skin`.
///
/// The mesh node also keeps a +90° X rotation like real Rigify exports; once
/// the copy handed to Bevy is bound to skin 0, the skinned rest bounds remain
/// the local `POSITION` bounds (`rest_min_y = -0.25`).
pub fn glb_with_missing_skin() -> Vec<u8> {
    let bones = [
        "DEF-spine",
        "DEF-spine.001",
        "DEF-spine.002",
        "DEF-spine.003",
        "DEF-spine.004",
        "DEF-spine.005",
        "DEF-spine.006",
        "DEF-thigh.L",
        "DEF-shin.L",
        "DEF-thigh.R",
        "DEF-shin.R",
    ];
    let half_sqrt_two = std::f32::consts::FRAC_1_SQRT_2;
    let mut nodes = vec![json!({
        "name": "Body",
        "mesh": 0,
        "rotation": [half_sqrt_two, 0.0, 0.0, half_sqrt_two]
    })];
    nodes.extend(bones.iter().map(|name| json!({ "name": name })));
    let joints: Vec<Value> = (0..4u64).map(|slot| json!(1 + slot)).collect();

    let mut bin = Vec::new();
    for value in [0.0f32, -0.25, 0.0] {
        bin.extend_from_slice(&value.to_le_bytes());
    }
    for joint in [0u16, 0, 0, 0] {
        bin.extend_from_slice(&joint.to_le_bytes());
    }
    for weight in [1.0f32, 0.0, 0.0, 0.0] {
        bin.extend_from_slice(&weight.to_le_bytes());
    }

    let document = json!({
        "asset": { "version": "2.0", "generator": "raiden-avatar missing-skin fixture" },
        "scene": 0,
        "scenes": [{ "name": "Fixture", "nodes": [0] }],
        "nodes": nodes,
        "skins": [{ "name": "Rig", "joints": joints }],
        "meshes": [{
            "name": "Body",
            "primitives": [{
                "attributes": { "POSITION": 0, "JOINTS_0": 1, "WEIGHTS_0": 2 }
            }]
        }],
        "buffers": [{ "byteLength": 36 }],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": 12 },
            { "buffer": 0, "byteOffset": 12, "byteLength": 8 },
            { "buffer": 0, "byteOffset": 20, "byteLength": 16 }
        ],
        "accessors": [
            {
                "bufferView": 0,
                "componentType": 5126,
                "count": 1,
                "type": "VEC3",
                "min": [0.0, -0.25, 0.0],
                "max": [0.0, -0.25, 0.0]
            },
            { "bufferView": 1, "componentType": 5123, "count": 1, "type": "VEC4" },
            { "bufferView": 2, "componentType": 5126, "count": 1, "type": "VEC4" }
        ]
    });
    glb_from_json_and_bin(&document, &bin)
}

/// Packs a JSON document and an optional BIN chunk into a GLB container.
pub fn glb_from_json_and_bin(document: &Value, bin: &[u8]) -> Vec<u8> {
    let mut json_bytes = serde_json::to_vec(document).expect("fixture JSON");
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }
    let mut bin_bytes = bin.to_vec();
    while !bin_bytes.len().is_multiple_of(4) {
        bin_bytes.push(0);
    }

    let total_len = 12 + 8 + json_bytes.len() + 8 + bin_bytes.len();
    let mut bytes = Vec::with_capacity(total_len);
    bytes.extend_from_slice(b"glTF");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&(total_len as u32).to_le_bytes());
    bytes.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    bytes.extend_from_slice(&json_bytes);
    bytes.extend_from_slice(&(bin_bytes.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    bytes.extend_from_slice(&bin_bytes);
    bytes
}

/// Packs a JSON document into a spec-shaped GLB container.
pub fn glb_from_json(document: &Value) -> Vec<u8> {
    let mut json_bytes = serde_json::to_vec(document).expect("fixture JSON");
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }

    let total_len = 12 + 8 + json_bytes.len();
    let mut bytes = Vec::with_capacity(total_len);
    bytes.extend_from_slice(b"glTF");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&(total_len as u32).to_le_bytes());
    bytes.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    bytes.extend_from_slice(&json_bytes);
    bytes
}

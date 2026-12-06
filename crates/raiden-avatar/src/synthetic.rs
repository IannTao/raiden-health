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

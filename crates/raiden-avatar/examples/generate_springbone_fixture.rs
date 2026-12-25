//! Generates the CC0 synthetic spring-bone fixture used by the L2 integration
//! test of #87 (core 17 humanoid bones + hair, skirt and sleeve chains).
//!
//! Run from the workspace root:
//!
//! ```text
//! cargo run -p raiden-avatar --example generate_springbone_fixture
//! ```
//!
//! The output is deterministic and tiny. It contains no third-party model,
//! texture, animation or screenshot; it is CC0-1.0 like the built-in
//! placeholder.

use std::fs;
use std::path::PathBuf;

use raiden_avatar::validate_glb;
use serde_json::{Value, json};

struct NodeSpec {
    name: &'static str,
    parent: Option<usize>,
    translation: [f32; 3],
}

fn nodes() -> Vec<NodeSpec> {
    vec![
        NodeSpec {
            name: "Armature",
            parent: None,
            translation: [0.0; 3],
        },
        NodeSpec {
            name: "Hips",
            parent: Some(0),
            translation: [0.0, 0.95, 0.0],
        },
        NodeSpec {
            name: "Spine",
            parent: Some(1),
            translation: [0.0, 0.10, 0.0],
        },
        NodeSpec {
            name: "Chest",
            parent: Some(2),
            translation: [0.0, 0.16, 0.0],
        },
        NodeSpec {
            name: "Neck",
            parent: Some(3),
            translation: [0.0, 0.18, 0.0],
        },
        NodeSpec {
            name: "Head",
            parent: Some(4),
            translation: [0.0, 0.08, 0.0],
        },
        NodeSpec {
            name: "LeftUpperArm",
            parent: Some(3),
            translation: [0.16, 0.12, 0.0],
        },
        NodeSpec {
            name: "LeftForeArm",
            parent: Some(6),
            translation: [0.0, -0.25, 0.0],
        },
        NodeSpec {
            name: "LeftHand",
            parent: Some(7),
            translation: [0.0, -0.24, 0.0],
        },
        NodeSpec {
            name: "RightUpperArm",
            parent: Some(3),
            translation: [-0.16, 0.12, 0.0],
        },
        NodeSpec {
            name: "RightForeArm",
            parent: Some(9),
            translation: [0.0, -0.25, 0.0],
        },
        NodeSpec {
            name: "RightHand",
            parent: Some(10),
            translation: [0.0, -0.24, 0.0],
        },
        NodeSpec {
            name: "LeftThigh",
            parent: Some(1),
            translation: [0.10, -0.05, 0.0],
        },
        NodeSpec {
            name: "LeftShin",
            parent: Some(12),
            translation: [0.0, -0.40, 0.0],
        },
        NodeSpec {
            name: "LeftFoot",
            parent: Some(13),
            translation: [0.0, -0.42, 0.0],
        },
        NodeSpec {
            name: "RightThigh",
            parent: Some(1),
            translation: [-0.10, -0.05, 0.0],
        },
        NodeSpec {
            name: "RightShin",
            parent: Some(15),
            translation: [0.0, -0.40, 0.0],
        },
        NodeSpec {
            name: "RightFoot",
            parent: Some(16),
            translation: [0.0, -0.42, 0.0],
        },
        // Hair chain: four segments hanging back from the head.
        NodeSpec {
            name: "Hair_Back_1",
            parent: Some(5),
            translation: [0.0, 0.07, -0.12],
        },
        NodeSpec {
            name: "Hair_Back_2",
            parent: Some(18),
            translation: [0.0, -0.08, -0.02],
        },
        NodeSpec {
            name: "Hair_Back_3",
            parent: Some(19),
            translation: [0.0, -0.08, -0.02],
        },
        NodeSpec {
            name: "Hair_Back_4",
            parent: Some(20),
            translation: [0.0, -0.08, -0.02],
        },
        // Skirt panel: four segments hanging beside the left thigh.
        NodeSpec {
            name: "Skirt_Left_1",
            parent: Some(1),
            translation: [0.18, -0.03, 0.0],
        },
        NodeSpec {
            name: "Skirt_Left_2",
            parent: Some(22),
            translation: [0.045, -0.08, 0.0],
        },
        NodeSpec {
            name: "Skirt_Left_3",
            parent: Some(23),
            translation: [0.045, -0.08, 0.0],
        },
        NodeSpec {
            name: "Skirt_Left_4",
            parent: Some(24),
            translation: [0.045, -0.08, 0.0],
        },
        // Sleeve chain hanging from the left upper arm.
        NodeSpec {
            name: "Sleeve_Left_1",
            parent: Some(6),
            translation: [0.02, -0.08, 0.0],
        },
        NodeSpec {
            name: "Sleeve_Left_2",
            parent: Some(26),
            translation: [0.0, -0.09, 0.0],
        },
        NodeSpec {
            name: "Sleeve_Left_3",
            parent: Some(27),
            translation: [0.0, -0.09, 0.0],
        },
        NodeSpec {
            name: "Body",
            parent: Some(0),
            translation: [0.0; 3],
        },
    ]
}

fn build_document() -> Value {
    let nodes_spec = nodes();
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
            if !children[index].is_empty() {
                value["children"] = json!(children[index]);
            }
            if node.name == "Body" {
                value["mesh"] = json!(0);
            }
            value
        })
        .collect();
    json!({
        "asset": {
            "version": "2.0",
            "generator": "raiden-health synthetic spring-bone fixture",
            "copyright": "CC0-1.0 raiden-health contributors"
        },
        "scene": 0,
        "scenes": [{ "name": "SyntheticSpringBone", "nodes": [0] }],
        "nodes": nodes,
        "meshes": [{ "name": "SyntheticSpringBoneBody", "primitives": [] }]
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/synthetic-springbone.glb")
        });
    let bytes = raiden_avatar::synthetic::glb_from_json(&build_document());
    let avatar = validate_glb(&bytes)?;
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&output, &bytes)?;
    println!(
        "wrote {} ({} bytes, {} bones, {} spring chains / {} joints)",
        output.display(),
        bytes.len(),
        avatar.skeleton().len(),
        avatar.spring_chains().len(),
        avatar
            .spring_chains()
            .iter()
            .map(|chain| chain.joint_count())
            .sum::<usize>()
    );
    Ok(())
}

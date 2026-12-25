//! Generates the CC0 synthetic optional-detail fixture used by the L2
//! integration test of #88: 17 core humanoid bones plus shoulders, five
//! three-phalange fingers per hand, toes and one small hair chain.
//!
//! Run from the workspace root:
//!
//! ```text
//! cargo run -p raiden-avatar --example generate_detail_bones_fixture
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
    name: String,
    parent: Option<usize>,
    translation: [f32; 3],
}

struct Builder {
    nodes: Vec<NodeSpec>,
}

impl Builder {
    fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    fn add(
        &mut self,
        name: impl Into<String>,
        parent: Option<usize>,
        translation: [f32; 3],
    ) -> usize {
        let index = self.nodes.len();
        self.nodes.push(NodeSpec {
            name: name.into(),
            parent,
            translation,
        });
        index
    }

    fn arm(&mut self, chest: usize, left: bool) -> usize {
        let side = if left { "Left" } else { "Right" };
        let sign = if left { 1.0 } else { -1.0 };
        let shoulder = self.add(
            format!("mixamorig:{side}Shoulder"),
            Some(chest),
            [sign * 0.06, 0.12, 0.0],
        );
        let arm = self.add(
            format!("mixamorig:{side}Arm"),
            Some(shoulder),
            [sign * 0.10, 0.0, 0.0],
        );
        let forearm = self.add(
            format!("mixamorig:{side}ForeArm"),
            Some(arm),
            [0.0, -0.25, 0.0],
        );
        let hand = self.add(
            format!("mixamorig:{side}Hand"),
            Some(forearm),
            [0.0, -0.24, 0.0],
        );
        let fingers = [
            ("Thumb", sign * 0.034, 0.018),
            ("Index", sign * 0.018, 0.030),
            ("Middle", sign * 0.004, 0.034),
            ("Ring", sign * -0.010, 0.030),
            ("Pinky", sign * -0.024, 0.022),
        ];
        for (finger, offset, length) in fingers {
            let mut parent = hand;
            for segment in 1..=3 {
                let translation = if segment == 1 {
                    [offset, -0.018, 0.0]
                } else {
                    [0.0, -length, 0.0]
                };
                parent = self.add(
                    format!("mixamorig:{side}Hand{finger}{segment}"),
                    Some(parent),
                    translation,
                );
            }
        }
        hand
    }

    fn leg(&mut self, hips: usize, left: bool) -> usize {
        let side = if left { "Left" } else { "Right" };
        let sign = if left { 1.0 } else { -1.0 };
        let thigh = self.add(
            format!("mixamorig:{side}UpLeg"),
            Some(hips),
            [sign * 0.10, -0.05, 0.0],
        );
        let shin = self.add(
            format!("mixamorig:{side}Leg"),
            Some(thigh),
            [0.0, -0.40, 0.0],
        );
        let foot = self.add(
            format!("mixamorig:{side}Foot"),
            Some(shin),
            [0.0, -0.42, 0.0],
        );
        self.add(
            format!("mixamorig:{side}ToeBase"),
            Some(foot),
            [0.0, -0.04, 0.13],
        );
        foot
    }
}

fn build_document() -> Value {
    let mut builder = Builder::new();
    let armature = builder.add("Armature", None, [0.0; 3]);
    let hips = builder.add("mixamorig:Hips", Some(armature), [0.0, 0.95, 0.0]);
    let spine = builder.add("mixamorig:Spine", Some(hips), [0.0, 0.10, 0.0]);
    let chest = builder.add("mixamorig:Spine2", Some(spine), [0.0, 0.16, 0.0]);
    let neck = builder.add("mixamorig:Neck", Some(chest), [0.0, 0.18, 0.0]);
    let head = builder.add("mixamorig:Head", Some(neck), [0.0, 0.08, 0.0]);
    builder.arm(chest, true);
    builder.arm(chest, false);
    builder.leg(hips, true);
    builder.leg(hips, false);

    // Hair chain: excluded from skeleton roles, still a valid spring chain.
    let hair_root = builder.add("Hair_Front_1", Some(head), [0.0, 0.06, -0.10]);
    builder.add("Hair_Front_2", Some(hair_root), [0.0, -0.07, -0.02]);

    let body = builder.add("SyntheticDetailBody", Some(armature), [0.0; 3]);

    let nodes_spec = builder.nodes;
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
            if index == body {
                value["mesh"] = json!(0);
            }
            value
        })
        .collect();
    json!({
        "asset": {
            "version": "2.0",
            "generator": "raiden-health synthetic detail-bones fixture",
            "copyright": "CC0-1.0 raiden-health contributors"
        },
        "scene": 0,
        "scenes": [{ "name": "SyntheticDetailBones", "nodes": [0] }],
        "nodes": nodes,
        "meshes": [{ "name": "SyntheticDetailBonesBody", "primitives": [] }]
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/synthetic-detail-bones.glb")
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

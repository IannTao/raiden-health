//! Generates the built-in placeholder avatar.
//!
//! Run from the workspace root:
//!
//! ```text
//! cargo run -p raiden-avatar --example generate_placeholder
//! ```
//!
//! The output is deterministic and tiny (tens of KB), so it is committed under
//! `assets/models/placeholder-avatar.glb`. The character is made of simple
//! boxes on a real node hierarchy (`Hips`, `Spine`, `LeftUpLeg`, ...); the
//! squat motion is driven procedurally at runtime, which keeps the asset CC0
//! and avoids shipping third-party animation data.

use std::fs;
use std::path::PathBuf;

use raiden_avatar::validate_glb;
use serde_json::{Value, json};

const METERS: f32 = 1.0;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets/models/placeholder-avatar.glb")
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

fn build_glb() -> Vec<u8> {
    let mut geometry = Geometry::default();

    let pelvis = geometry.add_mesh(
        "Pelvis",
        &[(block([0.0, 0.0, 0.0], [0.30, 0.20, 0.21]), Material::Pants)],
    );
    let torso = geometry.add_mesh(
        "Torso",
        &[(block([0.0, 0.17, 0.0], [0.30, 0.34, 0.20]), Material::Top)],
    );
    let chest = geometry.add_mesh(
        "Chest",
        &[(block([0.0, 0.10, 0.0], [0.36, 0.24, 0.23]), Material::Top)],
    );
    let head = geometry.add_mesh(
        "Head",
        &[(block([0.0, 0.12, 0.01], [0.22, 0.24, 0.22]), Material::Skin)],
    );
    let upper_arm = geometry.add_mesh(
        "UpperArm",
        &[(block([0.0, -0.14, 0.0], [0.11, 0.28, 0.12]), Material::Top)],
    );
    let fore_arm = geometry.add_mesh(
        "ForeArm",
        &[(block([0.0, -0.13, 0.0], [0.10, 0.26, 0.11]), Material::Skin)],
    );
    let hand = geometry.add_mesh(
        "Hand",
        &[(block([0.0, -0.05, 0.0], [0.10, 0.11, 0.10]), Material::Skin)],
    );
    let thigh = geometry.add_mesh(
        "Thigh",
        &[(
            block([0.0, -0.21, 0.0], [0.15, 0.42, 0.16]),
            Material::Pants,
        )],
    );
    let shin = geometry.add_mesh(
        "Shin",
        &[(
            block([0.0, -0.20, 0.0], [0.12, 0.40, 0.13]),
            Material::Pants,
        )],
    );
    let foot = geometry.add_mesh(
        "Foot",
        &[(
            block([0.0, -0.035, 0.06], [0.12, 0.07, 0.25]),
            Material::Shoe,
        )],
    );
    let dumbbell = geometry.add_mesh(
        "Dumbbell",
        &[
            (block([0.0, 0.0, 0.0], [0.32, 0.05, 0.05]), Material::Handle),
            (
                block([-0.17, 0.0, 0.0], [0.10, 0.18, 0.18]),
                Material::Weight,
            ),
            (
                block([0.17, 0.0, 0.0], [0.10, 0.18, 0.18]),
                Material::Weight,
            ),
        ],
    );

    let mut nodes = NodeBuilder::default();
    let root = nodes.add("PlaceholderAvatar", [0.0; 3], None);
    let armature = nodes.add("Armature", [0.0; 3], None);
    nodes.child(root, armature);

    let hips = nodes.add("Hips", [0.0, 1.0 * METERS, 0.0], Some(pelvis));
    nodes.child(armature, hips);
    let spine = nodes.add("Spine", [0.0, 0.11, 0.0], Some(torso));
    nodes.child(hips, spine);
    let chest = nodes.add("Chest", [0.0, 0.34, 0.0], Some(chest));
    nodes.child(spine, chest);
    let neck = nodes.add("Neck", [0.0, 0.23, 0.0], None);
    nodes.child(chest, neck);
    let head_node = nodes.add("Head", [0.0, 0.08, 0.0], Some(head));
    nodes.child(neck, head_node);

    let dumbbell_node = nodes.add("Dumbbell", [0.0, 0.16, 0.31], Some(dumbbell));
    nodes.child(chest, dumbbell_node);

    for (side, x) in [("Left", 0.22), ("Right", -0.22)] {
        let shoulder = nodes.add(&format!("{side}Shoulder"), [x, 0.17, 0.0], None);
        nodes.child(chest, shoulder);
        let upper = nodes.add(&format!("{side}Arm"), [0.0, 0.0, 0.0], Some(upper_arm));
        nodes.child(shoulder, upper);
        let fore = nodes.add(&format!("{side}ForeArm"), [0.0, -0.28, 0.0], Some(fore_arm));
        nodes.child(upper, fore);
        let hand_node = nodes.add(&format!("{side}Hand"), [0.0, -0.26, 0.0], Some(hand));
        nodes.child(fore, hand_node);
    }

    for (side, x) in [("Left", 0.11), ("Right", -0.11)] {
        let up_leg = nodes.add(&format!("{side}UpLeg"), [x, -0.06, 0.0], Some(thigh));
        nodes.child(hips, up_leg);
        let leg = nodes.add(&format!("{side}Leg"), [0.0, -0.42, 0.0], Some(shin));
        nodes.child(up_leg, leg);
        let foot_node = nodes.add(&format!("{side}Foot"), [0.0, -0.40, 0.0], Some(foot));
        nodes.child(leg, foot_node);
    }

    let document = json!({
        "asset": {
            "version": "2.0",
            "generator": "raiden-health placeholder generator",
            "copyright": "CC0-1.0 raiden-health contributors"
        },
        "scene": 0,
        "scenes": [{ "name": "Demonstration", "nodes": [root] }],
        "nodes": nodes.into_json(),
        "meshes": geometry.meshes,
        "materials": geometry.materials,
        "bufferViews": geometry.buffer_views,
        "accessors": geometry.accessors,
        "buffers": [{
            "byteLength": geometry.buffer.len()
        }]
    });

    pack_glb(&document, &geometry.buffer)
}

#[derive(Debug, Clone, Copy)]
struct Block {
    center: [f32; 3],
    size: [f32; 3],
}

fn block(center: [f32; 3], size: [f32; 3]) -> Block {
    Block { center, size }
}

#[derive(Debug, Clone, Copy)]
enum Material {
    Top,
    Pants,
    Skin,
    Shoe,
    Handle,
    Weight,
}

#[derive(Default)]
struct Geometry {
    buffer: Vec<u8>,
    buffer_views: Vec<Value>,
    accessors: Vec<Value>,
    meshes: Vec<Value>,
    materials: Vec<Value>,
}

impl Geometry {
    fn add_mesh(&mut self, name: &str, parts: &[(Block, Material)]) -> usize {
        let mut primitives = Vec::with_capacity(parts.len());
        for (block, material) in parts {
            let (positions, normals, indices) = box_geometry(*block);
            let position = self.add_vec3_accessor(&positions);
            let normal = self.add_vec3_accessor(&normals);
            let indices = self.add_index_accessor(&indices);
            let material = self.material_index(*material);
            primitives.push(json!({
                "attributes": { "POSITION": position, "NORMAL": normal },
                "indices": indices,
                "material": material
            }));
        }

        self.meshes
            .push(json!({ "name": name, "primitives": primitives }));
        self.meshes.len() - 1
    }

    fn add_vec3_accessor(&mut self, values: &[[f32; 3]]) -> usize {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for value in values {
            for (axis, component) in value.iter().enumerate() {
                min[axis] = min[axis].min(*component);
                max[axis] = max[axis].max(*component);
            }
        }

        let offset = self.align_buffer();
        for value in values {
            for component in value {
                self.buffer.extend_from_slice(&component.to_le_bytes());
            }
        }
        let byte_length = values.len() * 12;
        self.buffer_views
            .push(buffer_view(offset, byte_length, 34962));
        self.accessors.push(json!({
            "bufferView": self.buffer_views.len() - 1,
            "componentType": 5126,
            "count": values.len(),
            "type": "VEC3",
            "min": min,
            "max": max
        }));
        self.accessors.len() - 1
    }

    fn add_index_accessor(&mut self, values: &[u16]) -> usize {
        let offset = self.align_buffer();
        for value in values {
            self.buffer.extend_from_slice(&value.to_le_bytes());
        }
        let byte_length = values.len() * 2;
        self.buffer_views
            .push(buffer_view(offset, byte_length, 34963));
        self.accessors.push(json!({
            "bufferView": self.buffer_views.len() - 1,
            "componentType": 5123,
            "count": values.len(),
            "type": "SCALAR"
        }));
        self.accessors.len() - 1
    }

    fn align_buffer(&mut self) -> usize {
        while !self.buffer.len().is_multiple_of(4) {
            self.buffer.push(0);
        }
        self.buffer.len()
    }

    fn material_index(&mut self, material: Material) -> usize {
        let existing = match material {
            Material::Top => 0,
            Material::Pants => 1,
            Material::Skin => 2,
            Material::Shoe => 3,
            Material::Handle => 4,
            Material::Weight => 5,
        };
        if self.materials.len() <= existing {
            self.materials = vec![
                material_json("TrainingTop", [0.373, 0.784, 0.620], 0.0, 0.72),
                material_json("Pants", [0.102, 0.122, 0.149], 0.0, 0.85),
                material_json("Skin", [0.847, 0.647, 0.518], 0.0, 0.65),
                material_json("Shoe", [0.071, 0.082, 0.098], 0.0, 0.9),
                material_json("Handle", [0.31, 0.33, 0.36], 0.85, 0.35),
                material_json("Weight", [0.16, 0.17, 0.19], 0.9, 0.3),
            ];
        }
        existing
    }
}

fn material_json(name: &str, color: [f32; 3], metallic: f32, roughness: f32) -> Value {
    json!({
        "name": name,
        "pbrMetallicRoughness": {
            "baseColorFactor": [color[0], color[1], color[2], 1.0],
            "metallicFactor": metallic,
            "roughnessFactor": roughness
        }
    })
}

fn buffer_view(byte_offset: usize, byte_length: usize, target: u32) -> Value {
    json!({
        "buffer": 0,
        "byteOffset": byte_offset,
        "byteLength": byte_length,
        "target": target
    })
}

fn box_geometry(block: Block) -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<u16>) {
    let [cx, cy, cz] = block.center;
    let [sx, sy, sz] = block.size;
    let (x, y, z) = (sx * 0.5, sy * 0.5, sz * 0.5);

    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [1.0, 0.0, 0.0],
            [[x, -y, -z], [x, y, -z], [x, y, z], [x, -y, z]],
        ),
        (
            [-1.0, 0.0, 0.0],
            [[-x, -y, z], [-x, y, z], [-x, y, -z], [-x, -y, -z]],
        ),
        (
            [0.0, 1.0, 0.0],
            [[-x, y, -z], [-x, y, z], [x, y, z], [x, y, -z]],
        ),
        (
            [0.0, -1.0, 0.0],
            [[-x, -y, z], [-x, -y, -z], [x, -y, -z], [x, -y, z]],
        ),
        (
            [0.0, 0.0, 1.0],
            [[-x, -y, z], [x, -y, z], [x, y, z], [-x, y, z]],
        ),
        (
            [0.0, 0.0, -1.0],
            [[x, -y, -z], [-x, -y, -z], [-x, y, -z], [x, y, -z]],
        ),
    ];

    let mut positions = Vec::with_capacity(24);
    let mut normals = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);
    for (normal, corners) in faces {
        let base = positions.len() as u16;
        for corner in corners {
            positions.push([corner[0] + cx, corner[1] + cy, corner[2] + cz]);
            normals.push(normal);
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (positions, normals, indices)
}

#[derive(Default)]
struct NodeBuilder {
    specs: Vec<NodeSpec>,
}

struct NodeSpec {
    name: String,
    translation: [f32; 3],
    mesh: Option<usize>,
    children: Vec<usize>,
}

impl NodeBuilder {
    fn add(&mut self, name: &str, translation: [f32; 3], mesh: Option<usize>) -> usize {
        self.specs.push(NodeSpec {
            name: name.to_string(),
            translation,
            mesh,
            children: Vec::new(),
        });
        self.specs.len() - 1
    }

    fn child(&mut self, parent: usize, child: usize) {
        self.specs[parent].children.push(child);
    }

    fn into_json(self) -> Vec<Value> {
        self.specs
            .into_iter()
            .map(|spec| {
                let mut node = json!({ "name": spec.name });
                if spec.translation != [0.0, 0.0, 0.0] {
                    node["translation"] = json!(spec.translation);
                }
                if let Some(mesh) = spec.mesh {
                    node["mesh"] = json!(mesh);
                }
                if !spec.children.is_empty() {
                    node["children"] = json!(spec.children);
                }
                node
            })
            .collect()
    }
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

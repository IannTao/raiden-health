//! Minimal, dependency-light GLB (binary glTF 2.0) structural validation.
//!
//! The validator intentionally reads only the data the demonstration needs:
//! the GLB container, the glTF JSON document, scene/mesh presence and the
//! humanoid node names. Mesh skinning, materials and animation clips are left
//! to Bevy's loader. This keeps the fallback decision testable without a
//! window or a GPU.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::AvatarError;
use crate::skeleton::{BoneRole, SkeletonProfile, classify_bone_match, rigify_spine_segment};
use crate::springbone::{SpringChainSpec, detect_spring_chains};

const GLB_MAGIC: &[u8; 4] = b"glTF";
const JSON_CHUNK_TYPE: u32 = 0x4E4F_534A;
const BIN_CHUNK_TYPE: u32 = 0x004E_4942;
const HEADER_LEN: usize = 12;
const CHUNK_HEADER_LEN: usize = 8;

/// A glTF file that passed structural and skeleton checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedAvatar {
    bytes: Vec<u8>,
    skeleton: SkeletonProfile,
    spring_chains: Vec<SpringChainSpec>,
    mesh_count: usize,
    rest_min_y_bits: u32,
}

impl ValidatedAvatar {
    /// The original bytes, ready to hand to Bevy's glTF loader.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Consumes the avatar and returns its bytes.
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Canonical roles recovered from the node hierarchy.
    pub fn skeleton(&self) -> &SkeletonProfile {
        &self.skeleton
    }

    /// Secondary hair/skirt/cloth chains discovered outside the 17 core bones.
    pub fn spring_chains(&self) -> &[SpringChainSpec] {
        &self.spring_chains
    }

    /// Number of glTF meshes in the file.
    pub fn mesh_count(&self) -> usize {
        self.mesh_count
    }

    /// Lowest world-space `y` of the mesh `POSITION` bounds at rest.
    ///
    /// Skinned meshes use their local rest `POSITION` bounds (as Bevy ignores
    /// the mesh node transform when skinning); rigid meshes use their node
    /// transform. Stage root calibration uses this to keep external characters
    /// standing on the pad surface instead of sinking into it or floating.
    pub fn rest_min_y(&self) -> f32 {
        f32::from_bits(self.rest_min_y_bits)
    }
}

/// One node that matched a canonical role during validation.
struct RoleCandidate {
    node_index: usize,
    name: String,
    role: BoneRole,
    priority: u8,
    skin_order: Option<usize>,
    weight: f64,
    rigify_segment: Option<u32>,
}

/// Picks one node per role.
///
/// When a file has skins, nodes that are skin joints are preferred over
/// equally named non-joint nodes. A node that actually carries skin weight
/// beats a zero-weight control bone; among weighted candidates the larger
/// total weight wins, then the classification priority (`D` deform bones and
/// Rigify `DEF-` bones over controls), then the order in `skins[].joints` and
/// finally the node order. Flat synthetic fixtures without skins keep the
/// original node-order fallback.
fn select_skeleton(candidates: &[RoleCandidate]) -> SkeletonProfile {
    let mut skeleton = SkeletonProfile::default();
    for role in BoneRole::ALL {
        let role_candidates: Vec<&RoleCandidate> = candidates
            .iter()
            .filter(|candidate| candidate.role == role)
            .collect();
        if role_candidates.is_empty() {
            continue;
        }
        let skin_candidates: Vec<&RoleCandidate> = role_candidates
            .iter()
            .copied()
            .filter(|candidate| candidate.skin_order.is_some())
            .collect();
        let pool = if skin_candidates.is_empty() {
            role_candidates
        } else {
            skin_candidates
        };
        if let Some(best) = pool
            .into_iter()
            .min_by(|left, right| compare_candidates(left, right))
        {
            skeleton.insert(role, best.name.clone());
        }
    }
    skeleton
}

fn compare_candidates(left: &RoleCandidate, right: &RoleCandidate) -> Ordering {
    // Rigify has multiple deform segments that share one canonical role
    // (`DEF-spine.001` / `.002` for Spine, `.005` / `.006` for Head). Driving
    // the upper segment bends the whole chain naturally and keeps the head
    // pivot at the skull base; the child segment follows for free. Doing this
    // before the weight tie-breaker prevents a heavier lower/terminal segment
    // from skipping the natural joint.
    if let (Some(left_segment), Some(right_segment)) = (left.rigify_segment, right.rigify_segment)
        && left_segment != right_segment
    {
        return left_segment.cmp(&right_segment);
    }
    let left_weighted = left.weight > 0.0;
    let right_weighted = right.weight > 0.0;
    match (left_weighted, right_weighted) {
        (true, false) => return Ordering::Less,
        (false, true) => return Ordering::Greater,
        _ => {}
    }
    if left_weighted {
        let by_weight = right.weight.total_cmp(&left.weight);
        if by_weight != Ordering::Equal {
            return by_weight;
        }
    }
    let by_priority = right.priority.cmp(&left.priority);
    if by_priority != Ordering::Equal {
        return by_priority;
    }
    match (left.skin_order, right.skin_order) {
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => left.node_index.cmp(&right.node_index),
    }
}

/// Returns the first position of every joint node in `skins[].joints`.
fn skin_joint_order(json: &Value) -> HashMap<usize, usize> {
    let mut order = HashMap::new();
    if let Some(skins) = json.get("skins").and_then(Value::as_array) {
        for skin in skins {
            let Some(joints) = skin.get("joints").and_then(Value::as_array) else {
                continue;
            };
            for joint in joints {
                if let Some(index) = joint.as_u64().and_then(|value| usize::try_from(value).ok()) {
                    let next = order.len();
                    order.entry(index).or_insert(next);
                }
            }
        }
    }
    order
}

/// Sums skin weights per joint node across all actually skinned mesh nodes.
///
/// Only nodes that carry `node.skin` (or that validation will safely bind to
/// the single skin) are counted, matching what Bevy will actually skin. A
/// mesh referenced without a skin is not implicitly treated as skinned here.
/// Returns an empty map when the GLB has no embedded buffer, no skins, or
/// accessors that cannot be interpreted safely (only a tie-breaker for bone
/// selection).
fn skin_joint_weights(
    json: &Value,
    bin: Option<&[u8]>,
    repaired_nodes: &[usize],
) -> HashMap<usize, f64> {
    let mut totals = HashMap::new();
    let Some(bin) = bin else {
        return totals;
    };
    let Some(buffer) = json
        .get("buffers")
        .and_then(Value::as_array)
        .and_then(|buffers| buffers.first())
        .and_then(Value::as_object)
    else {
        return totals;
    };
    if buffer.contains_key("uri") {
        return totals;
    }
    let base = match buffer.get("byteOffset").and_then(Value::as_u64) {
        Some(value) => usize::try_from(value).unwrap_or(0),
        None => 0,
    };
    let Some(skins) = json.get("skins").and_then(Value::as_array) else {
        return totals;
    };
    let Some(meshes) = json.get("meshes").and_then(Value::as_array) else {
        return totals;
    };
    let Some(nodes) = json.get("nodes").and_then(Value::as_array) else {
        return totals;
    };

    let mut mesh_skins: HashMap<usize, usize> = HashMap::new();
    for (node_index, node) in nodes.iter().enumerate() {
        let Some(mesh) = node
            .get("mesh")
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
        else {
            continue;
        };
        let skin = node
            .get("skin")
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
            .or_else(|| repaired_nodes.contains(&node_index).then_some(0));
        let Some(skin) = skin else {
            continue;
        };
        mesh_skins.entry(mesh).or_insert(skin);
    }

    for (mesh_index, skin_index) in mesh_skins {
        let Some(joints) = skins
            .get(skin_index)
            .and_then(|skin| skin.get("joints"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        let Some(primitives) = meshes
            .get(mesh_index)
            .and_then(|mesh| mesh.get("primitives"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        for primitive in primitives {
            let Some(attributes) = primitive.get("attributes").and_then(Value::as_object) else {
                continue;
            };
            let Some(joints_accessor) = attributes
                .get("JOINTS_0")
                .and_then(Value::as_u64)
                .and_then(|value| usize::try_from(value).ok())
            else {
                continue;
            };
            let Some(weights_accessor) = attributes
                .get("WEIGHTS_0")
                .and_then(Value::as_u64)
                .and_then(|value| usize::try_from(value).ok())
            else {
                continue;
            };
            let Some(joints_reader) = Vec4Accessor::new(json, bin, base, joints_accessor) else {
                continue;
            };
            let Some(weights_reader) = Vec4Accessor::new(json, bin, base, weights_accessor) else {
                continue;
            };
            let count = joints_reader.count.min(weights_reader.count);
            for row in 0..count {
                let slots = joints_reader.read(bin, row);
                let weights = weights_reader.read(bin, row);
                for influence in 0..4 {
                    let weight = weights[influence];
                    let slot = slots[influence];
                    if !weight.is_finite() || weight <= 0.0 || !slot.is_finite() || slot < 0.0 {
                        continue;
                    }
                    let Some(node_index) = joints
                        .get(slot as usize)
                        .and_then(Value::as_u64)
                        .and_then(|value| usize::try_from(value).ok())
                    else {
                        continue;
                    };
                    *totals.entry(node_index).or_insert(0.0) += weight;
                }
            }
        }
    }
    totals
}

/// Minimal reader for a non-sparse `VEC4` accessor in buffer 0.
struct Vec4Accessor {
    start: usize,
    count: usize,
    stride: usize,
    component_size: usize,
    component_type: u64,
    normalized: bool,
}

impl Vec4Accessor {
    fn new(json: &Value, bin: &[u8], base: usize, index: usize) -> Option<Self> {
        let accessor = json.get("accessors")?.as_array()?.get(index)?.as_object()?;
        if accessor.get("type")?.as_str()? != "VEC4" || accessor.contains_key("sparse") {
            return None;
        }
        let component_type = accessor.get("componentType")?.as_u64()?;
        let component_size = match component_type {
            5120 | 5121 => 1usize,
            5122 | 5123 => 2usize,
            5125 | 5126 => 4usize,
            _ => return None,
        };
        let normalized = accessor
            .get("normalized")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let view_index = usize::try_from(accessor.get("bufferView")?.as_u64()?).ok()?;
        let view = json
            .get("bufferViews")?
            .as_array()?
            .get(view_index)?
            .as_object()?;
        if view.get("buffer")?.as_u64()? != 0 {
            return None;
        }
        let view_offset =
            usize::try_from(view.get("byteOffset").and_then(Value::as_u64).unwrap_or(0)).ok()?;
        let stride = usize::try_from(
            view.get("byteStride")
                .and_then(Value::as_u64)
                .unwrap_or((component_size * 4) as u64),
        )
        .ok()?;
        if stride < component_size * 4 {
            return None;
        }
        let accessor_offset = usize::try_from(
            accessor
                .get("byteOffset")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        )
        .ok()?;
        let count = usize::try_from(accessor.get("count")?.as_u64()?).ok()?;
        let start = base
            .checked_add(view_offset)?
            .checked_add(accessor_offset)?;
        let end = start.checked_add(count.checked_mul(stride)?)?;
        if end > bin.len() {
            return None;
        }
        Some(Self {
            start,
            count,
            stride,
            component_size,
            component_type,
            normalized,
        })
    }

    fn read(&self, bin: &[u8], row: usize) -> [f64; 4] {
        let mut values = [0.0; 4];
        let row_start = self.start + row * self.stride;
        for (slot, value) in values.iter_mut().enumerate() {
            let offset = row_start + slot * self.component_size;
            let raw = match self.component_type {
                5120 => f64::from(bin[offset] as i8),
                5121 => f64::from(bin[offset]),
                5122 => f64::from(i16::from_le_bytes([bin[offset], bin[offset + 1]])),
                5123 => f64::from(u16::from_le_bytes([bin[offset], bin[offset + 1]])),
                5125 => f64::from(u32::from_le_bytes([
                    bin[offset],
                    bin[offset + 1],
                    bin[offset + 2],
                    bin[offset + 3],
                ])),
                5126 => f64::from(f32::from_le_bytes([
                    bin[offset],
                    bin[offset + 1],
                    bin[offset + 2],
                    bin[offset + 3],
                ])),
                _ => 0.0,
            };
            *value = if self.normalized {
                match self.component_type {
                    5120 => (raw / 127.0).max(-1.0),
                    5121 => raw / 255.0,
                    5122 => (raw / 32767.0).max(-1.0),
                    5123 => raw / 65535.0,
                    _ => raw,
                }
            } else {
                raw
            };
        }
        values
    }
}

/// Result of auditing mesh nodes whose primitives declare skinning attributes
/// but whose node does not carry `node.skin`.
#[derive(Debug, Default)]
struct SkinAudit {
    repair_nodes: Vec<usize>,
}

fn is_skin_attribute(key: &str) -> bool {
    key.starts_with("JOINTS_") || key.starts_with("WEIGHTS_")
}

fn mesh_has_skin_attributes(mesh: &Value) -> bool {
    mesh.get("primitives")
        .and_then(Value::as_array)
        .is_some_and(|primitives| {
            primitives.iter().any(|primitive| {
                primitive
                    .get("attributes")
                    .and_then(Value::as_object)
                    .is_some_and(|attributes| attributes.keys().any(|key| is_skin_attribute(key)))
            })
        })
}

fn node_display_name(node: &Value, index: usize) -> String {
    node.get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("node {index}"))
}

fn unskinned_error(names: Vec<String>, reason: &str) -> AvatarError {
    tracing::warn!(reason, nodes = ?names, "rejecting glTF with unskinned mesh nodes");
    AvatarError::UnskinnedMesh(names)
}

fn buffer_base(json: &Value) -> Option<usize> {
    let buffer = json
        .get("buffers")
        .and_then(Value::as_array)
        .and_then(|buffers| buffers.first())
        .and_then(Value::as_object)?;
    if buffer.contains_key("uri") {
        return None;
    }
    match buffer.get("byteOffset").and_then(Value::as_u64) {
        Some(value) => usize::try_from(value).ok(),
        None => Some(0),
    }
}

/// Verifies that one mesh with skin attributes can be safely bound to skin 0
/// without producing invalid joint matrices in Bevy.
fn validate_backfill_mesh_data(
    json: &Value,
    bin: Option<&[u8]>,
    mesh: &Value,
    joints_len: usize,
    base: usize,
) -> Result<(), &'static str> {
    let Some(bin) = bin else {
        return Err("缺少内嵌二进制缓冲区，无法校验蒙皮数据");
    };
    let Some(primitives) = mesh.get("primitives").and_then(Value::as_array) else {
        return Err("网格缺少 primitives");
    };
    for primitive in primitives {
        let Some(attributes) = primitive.get("attributes").and_then(Value::as_object) else {
            return Err("蒙皮 primitive 缺少 attributes");
        };
        let mut skin_keys: Vec<&str> = attributes
            .keys()
            .map(String::as_str)
            .filter(|key| is_skin_attribute(key))
            .collect();
        skin_keys.sort_unstable();
        if skin_keys.is_empty() {
            return Err("同一网格混用了蒙皮与非蒙皮 primitive");
        }
        if skin_keys != ["JOINTS_0", "WEIGHTS_0"] {
            return Err("不支持的蒙皮属性集合（需要 JOINTS_0 + WEIGHTS_0）");
        }
        let Some(joints_accessor) = attributes
            .get("JOINTS_0")
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
        else {
            return Err("JOINTS_0 accessor 索引非法");
        };
        let Some(weights_accessor) = attributes
            .get("WEIGHTS_0")
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
        else {
            return Err("WEIGHTS_0 accessor 索引非法");
        };
        let Some(joints_reader) = Vec4Accessor::new(json, bin, base, joints_accessor) else {
            return Err("无法读取 JOINTS_0 accessor");
        };
        let Some(weights_reader) = Vec4Accessor::new(json, bin, base, weights_accessor) else {
            return Err("无法读取 WEIGHTS_0 accessor");
        };
        if joints_reader.count != weights_reader.count {
            return Err("JOINTS_0 与 WEIGHTS_0 顶点数不一致");
        }
        if joints_reader.count == 0 {
            return Err("蒙皮 primitive 没有顶点");
        }
        for row in 0..joints_reader.count {
            let slots = joints_reader.read(bin, row);
            let weights = weights_reader.read(bin, row);
            let mut sum = 0.0f64;
            for influence in 0..4 {
                let weight = weights[influence];
                if !weight.is_finite() || weight < 0.0 {
                    return Err("蒙皮权重包含非法值");
                }
                let slot = slots[influence];
                if !slot.is_finite() || slot < 0.0 || slot.fract() != 0.0 {
                    return Err("joint 索引非法");
                }
                let slot_index = slot as usize;
                if slot_index >= joints_len {
                    return Err("joint 索引超出 skin.joints 范围");
                }
                sum += weight;
            }
            if !sum.is_finite() || (sum - 1.0).abs() > 0.02 {
                return Err("蒙皮权重和未归一化");
            }
        }
    }
    Ok(())
}

/// Audits mesh skin bindings.
///
/// Nodes that use skinning attributes but omit `node.skin` are repairable
/// only when the file has exactly one skin, no mesh is shared between skinned
/// and unskinned nodes, and every joint index/weight is valid. Anything else
/// is rejected with `AvatarError::UnskinnedMesh` instead of letting Bevy
/// silently fall back to an unskinned, possibly badly posed model.
fn audit_mesh_skinning(json: &Value, bin: Option<&[u8]>) -> Result<SkinAudit, AvatarError> {
    let nodes = json
        .get("nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let meshes = json
        .get("meshes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let skins = json
        .get("skins")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut skinned_meshes = HashSet::new();
    let mut missing: Vec<(usize, String, usize)> = Vec::new();
    for (node_index, node) in nodes.iter().enumerate() {
        let Some(mesh_index) = node
            .get("mesh")
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
        else {
            continue;
        };
        let Some(mesh) = meshes.get(mesh_index) else {
            continue;
        };
        if !mesh_has_skin_attributes(mesh) {
            continue;
        }
        if node.get("skin").is_some() {
            skinned_meshes.insert(mesh_index);
        } else {
            missing.push((node_index, node_display_name(node, node_index), mesh_index));
        }
    }
    if missing.is_empty() {
        return Ok(SkinAudit::default());
    }

    let mut repair_names = Vec::new();
    for (_, name, _) in &missing {
        if !repair_names.iter().any(|existing| existing == name) {
            repair_names.push(name.clone());
        }
    }
    if skins.len() != 1 {
        return Err(unskinned_error(
            repair_names,
            "多个 skin 或缺少 skin，无法唯一绑定",
        ));
    }
    let joints = skins[0]
        .get("joints")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if joints.is_empty() {
        return Err(unskinned_error(repair_names, "skin 没有可用的 joints"));
    }
    for (_, _, mesh_index) in &missing {
        if skinned_meshes.contains(mesh_index) {
            return Err(unskinned_error(
                repair_names,
                "同一网格同时被蒙皮节点和非蒙皮节点引用",
            ));
        }
    }
    let Some(base) = buffer_base(json) else {
        return Err(unskinned_error(
            repair_names,
            "缺少可校验的内嵌二进制缓冲区",
        ));
    };
    let mut checked = HashSet::new();
    for (_, _, mesh_index) in &missing {
        if !checked.insert(*mesh_index) {
            continue;
        }
        if let Err(reason) =
            validate_backfill_mesh_data(json, bin, &meshes[*mesh_index], joints.len(), base)
        {
            return Err(unskinned_error(repair_names, reason));
        }
    }

    Ok(SkinAudit {
        repair_nodes: missing.iter().map(|(index, _, _)| *index).collect(),
    })
}

fn identity_matrix() -> [f64; 16] {
    [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
}

fn mul_matrix(left: &[f64; 16], right: &[f64; 16]) -> [f64; 16] {
    let mut out = [0.0; 16];
    for row in 0..4 {
        for column in 0..4 {
            let mut value = 0.0;
            for k in 0..4 {
                value += left[row * 4 + k] * right[k * 4 + column];
            }
            out[row * 4 + column] = value;
        }
    }
    out
}

fn finite_f64_array(value: Option<&Value>, expected: usize) -> Option<Vec<f64>> {
    let array = value?.as_array()?;
    if array.len() < expected {
        return None;
    }
    let values: Vec<f64> = array
        .iter()
        .take(expected)
        .map(Value::as_f64)
        .collect::<Option<Vec<f64>>>()?;
    values
        .iter()
        .all(|value| value.is_finite())
        .then_some(values)
}

fn node_local_matrix(node: &Value) -> [f64; 16] {
    if let Some(matrix) = finite_f64_array(node.get("matrix"), 16) {
        return [
            matrix[0], matrix[4], matrix[8], matrix[12], matrix[1], matrix[5], matrix[9],
            matrix[13], matrix[2], matrix[6], matrix[10], matrix[14], matrix[3], matrix[7],
            matrix[11], matrix[15],
        ];
    }
    let translation =
        finite_f64_array(node.get("translation"), 3).unwrap_or_else(|| vec![0.0, 0.0, 0.0]);
    let rotation =
        finite_f64_array(node.get("rotation"), 4).unwrap_or_else(|| vec![0.0, 0.0, 0.0, 1.0]);
    let scale = finite_f64_array(node.get("scale"), 3).unwrap_or_else(|| vec![1.0, 1.0, 1.0]);
    let [x, y, z, w] = [rotation[0], rotation[1], rotation[2], rotation[3]];
    let (xx, yy, zz) = (x * x, y * y, z * z);
    let (xy, xz, yz) = (x * y, x * z, y * z);
    let (wx, wy, wz) = (w * x, w * y, w * z);
    [
        (1.0 - 2.0 * (yy + zz)) * scale[0],
        2.0 * (xy - wz) * scale[1],
        2.0 * (xz + wy) * scale[2],
        translation[0],
        2.0 * (xy + wz) * scale[0],
        (1.0 - 2.0 * (xx + zz)) * scale[1],
        2.0 * (yz - wx) * scale[2],
        translation[1],
        2.0 * (xz - wy) * scale[0],
        2.0 * (yz + wx) * scale[1],
        (1.0 - 2.0 * (xx + yy)) * scale[2],
        translation[2],
        0.0,
        0.0,
        0.0,
        1.0,
    ]
}

fn node_world_matrices(nodes: &[Value]) -> Vec<[f64; 16]> {
    let mut parents = vec![-1i64; nodes.len()];
    for (index, node) in nodes.iter().enumerate() {
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children {
                if let Some(child_index) =
                    child.as_u64().and_then(|value| usize::try_from(value).ok())
                    && let Some(parent) = parents.get_mut(child_index)
                {
                    *parent = index as i64;
                }
            }
        }
    }
    fn resolve(
        index: usize,
        nodes: &[Value],
        parents: &[i64],
        memo: &mut [Option<[f64; 16]>],
        active: &mut [bool],
    ) -> [f64; 16] {
        if let Some(world) = memo[index] {
            return world;
        }
        if active[index] {
            return identity_matrix();
        }
        active[index] = true;
        let local = node_local_matrix(&nodes[index]);
        let parent = parents[index];
        let world = if parent >= 0 && (parent as usize) != index {
            mul_matrix(
                &resolve(parent as usize, nodes, parents, memo, active),
                &local,
            )
        } else {
            local
        };
        active[index] = false;
        memo[index] = Some(world);
        world
    }
    let mut memo = vec![None; nodes.len()];
    let mut active = vec![false; nodes.len()];
    let mut worlds = vec![identity_matrix(); nodes.len()];
    for (index, world) in worlds.iter_mut().enumerate() {
        *world = resolve(index, nodes, &parents, &mut memo, &mut active);
    }
    worlds
}

fn position_bounds(
    json: &Value,
    bin: Option<&[u8]>,
    base: usize,
    accessor_index: usize,
) -> Option<([f64; 3], [f64; 3])> {
    let accessor = json
        .get("accessors")?
        .as_array()?
        .get(accessor_index)?
        .as_object()?;
    if let (Some(min), Some(max)) = (
        finite_f64_array(accessor.get("min"), 3),
        finite_f64_array(accessor.get("max"), 3),
    ) {
        return Some(([min[0], min[1], min[2]], [max[0], max[1], max[2]]));
    }
    let bin = bin?;
    if accessor.get("type")?.as_str()? != "VEC3"
        || accessor.get("componentType")?.as_u64()? != 5126
        || accessor.contains_key("sparse")
    {
        return None;
    }
    let view_index = usize::try_from(accessor.get("bufferView")?.as_u64()?).ok()?;
    let view = json
        .get("bufferViews")?
        .as_array()?
        .get(view_index)?
        .as_object()?;
    if view.get("buffer")?.as_u64()? != 0 {
        return None;
    }
    let stride =
        usize::try_from(view.get("byteStride").and_then(Value::as_u64).unwrap_or(12)).ok()?;
    if stride < 12 {
        return None;
    }
    let view_offset =
        usize::try_from(view.get("byteOffset").and_then(Value::as_u64).unwrap_or(0)).ok()?;
    let accessor_offset = usize::try_from(
        accessor
            .get("byteOffset")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    )
    .ok()?;
    let count = usize::try_from(accessor.get("count")?.as_u64()?).ok()?;
    if count == 0 {
        return None;
    }
    let start = base
        .checked_add(view_offset)?
        .checked_add(accessor_offset)?;
    let end = start.checked_add((count - 1).checked_mul(stride)?.checked_add(12)?)?;
    if end > bin.len() {
        return None;
    }
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for row in 0..count {
        let offset = start + row * stride;
        for axis in 0..3 {
            let cursor = offset + axis * 4;
            let value = f64::from(f32::from_le_bytes([
                bin[cursor],
                bin[cursor + 1],
                bin[cursor + 2],
                bin[cursor + 3],
            ]));
            if !value.is_finite() {
                return None;
            }
            min[axis] = min[axis].min(value);
            max[axis] = max[axis].max(value);
        }
    }
    Some((min, max))
}

fn compute_rest_min_y(json: &Value, bin: Option<&[u8]>, repaired_nodes: &[usize]) -> f32 {
    let nodes = json
        .get("nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let meshes = json
        .get("meshes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let Some(base) = buffer_base(json) else {
        return 0.0;
    };
    let worlds = node_world_matrices(nodes);
    let mut min_y = f64::INFINITY;
    for (node_index, node) in nodes.iter().enumerate() {
        let Some(mesh_index) = node
            .get("mesh")
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
        else {
            continue;
        };
        let Some(mesh) = meshes.get(mesh_index) else {
            continue;
        };
        let skinned = node.get("skin").is_some() || repaired_nodes.contains(&node_index);
        let Some(primitives) = mesh.get("primitives").and_then(Value::as_array) else {
            continue;
        };
        for primitive in primitives {
            let Some(accessor_index) = primitive
                .get("attributes")
                .and_then(Value::as_object)
                .and_then(|attributes| attributes.get("POSITION"))
                .and_then(Value::as_u64)
                .and_then(|value| usize::try_from(value).ok())
            else {
                continue;
            };
            let Some((min, max)) = position_bounds(json, bin, base, accessor_index) else {
                continue;
            };
            if skinned {
                // Bevy ignores the mesh node transform for skinned meshes; the
                // rest pose maps POSITION directly into skeleton model space.
                min_y = min_y.min(min[1]);
            } else {
                let world = worlds[node_index];
                for corner in 0..8 {
                    let x = if corner & 1 == 0 { min[0] } else { max[0] };
                    let y = if corner & 2 == 0 { min[1] } else { max[1] };
                    let z = if corner & 4 == 0 { min[2] } else { max[2] };
                    let wy = world[4] * x + world[5] * y + world[6] * z + world[7];
                    min_y = min_y.min(wy);
                }
            }
        }
    }
    if min_y.is_finite() { min_y as f32 } else { 0.0 }
}

/// Parses and validates a GLB file.
///
/// The returned bytes are ready for Bevy's glTF loader. A glTF 2.0 accessor
/// may omit both `bufferView` and `sparse`, meaning it is initialized with
/// zeros (Blender emits this for zeroed morph targets). The `gltf` crate used
/// by Bevy rejects that valid form, so such accessors are materialized into
/// explicit zero-filled buffer views in the copy handed to Bevy; the user's
/// own file is never modified.
///
/// Mesh nodes whose primitives carry `JOINTS_0`/`WEIGHTS_0` but omit
/// `node.skin` are safely bound to `skin: 0` in the handoff copy when the file
/// has one unambiguous skin and valid joint/weight data (with a warning). Any
/// unsafe case is rejected with [`AvatarError::UnskinnedMesh`].
pub fn validate_glb(bytes: &[u8]) -> Result<ValidatedAvatar, AvatarError> {
    let parsed = parse_glb(bytes)?;
    let json = parsed.json.clone();

    let version = json
        .get("asset")
        .and_then(|asset| asset.get("version"))
        .and_then(Value::as_str)
        .ok_or_else(|| AvatarError::MalformedGlb("缺少 asset.version".to_string()))?;
    if !version.starts_with("2.") {
        return Err(AvatarError::UnsupportedVersion(version.to_string()));
    }

    let scenes = json
        .get("scenes")
        .and_then(Value::as_array)
        .ok_or_else(|| AvatarError::MalformedGlb("缺少 scenes 数组".to_string()))?;
    if scenes.is_empty() {
        return Err(AvatarError::NoScene);
    }

    let meshes = json
        .get("meshes")
        .and_then(Value::as_array)
        .ok_or_else(|| AvatarError::MalformedGlb("缺少 meshes 数组".to_string()))?;
    if meshes.is_empty() {
        return Err(AvatarError::NoMesh);
    }

    let nodes = json
        .get("nodes")
        .and_then(Value::as_array)
        .ok_or_else(|| AvatarError::MalformedGlb("缺少 nodes 数组".to_string()))?;

    let skin_audit = audit_mesh_skinning(&json, parsed.bin)?;
    let weights = skin_joint_weights(&json, parsed.bin, &skin_audit.repair_nodes);
    let skin_order = skin_joint_order(&json);
    let candidates: Vec<RoleCandidate> = nodes
        .iter()
        .enumerate()
        .filter_map(|(index, node)| {
            let name = node.get("name").and_then(Value::as_str)?;
            let matched = classify_bone_match(name)?;
            Some(RoleCandidate {
                node_index: index,
                name: name.to_string(),
                role: matched.role,
                priority: matched.priority,
                skin_order: skin_order.get(&index).copied(),
                weight: weights.get(&index).copied().unwrap_or(0.0),
                rigify_segment: rigify_spine_segment(name),
            })
        })
        .collect();

    let skeleton = select_skeleton(&candidates);
    let missing = skeleton.missing_required();
    if !missing.is_empty() {
        return Err(AvatarError::MissingBones(missing));
    }

    let rest_min_y = compute_rest_min_y(&json, parsed.bin, &skin_audit.repair_nodes);
    let spring_chains = detect_spring_chains(nodes);
    let prepared =
        prepare_for_bevy(parsed, &skin_audit.repair_nodes).unwrap_or_else(|| bytes.to_vec());

    Ok(ValidatedAvatar {
        bytes: prepared,
        skeleton,
        spring_chains,
        mesh_count: meshes.len(),
        rest_min_y_bits: rest_min_y.to_bits(),
    })
}

/// A parsed GLB container kept for rebuilding after validation.
struct ParsedGlb<'a> {
    json: Value,
    chunks: Vec<(u32, &'a [u8])>,
    bin: Option<&'a [u8]>,
}

fn parse_glb(bytes: &[u8]) -> Result<ParsedGlb<'_>, AvatarError> {
    if bytes.len() < HEADER_LEN + CHUNK_HEADER_LEN || &bytes[0..4] != GLB_MAGIC {
        return Err(AvatarError::NotGlb);
    }

    let declared_version = read_u32(bytes, 4)?;
    if declared_version != 2 {
        return Err(AvatarError::UnsupportedVersion(format!(
            "GLB {declared_version}"
        )));
    }

    let declared_len = read_u32(bytes, 8)? as usize;
    if declared_len != bytes.len() {
        return Err(AvatarError::MalformedGlb(format!(
            "文件头声明 {declared_len} 字节，实际 {} 字节",
            bytes.len()
        )));
    }

    let mut offset = HEADER_LEN;
    let mut json: Option<&[u8]> = None;
    let mut bin: Option<&[u8]> = None;
    let mut chunks = Vec::new();

    while offset < bytes.len() {
        if offset + CHUNK_HEADER_LEN > bytes.len() {
            return Err(AvatarError::MalformedGlb("数据块头部被截断".to_string()));
        }
        let chunk_len = read_u32(bytes, offset)? as usize;
        let chunk_type = read_u32(bytes, offset + 4)?;
        offset += CHUNK_HEADER_LEN;

        let end = offset
            .checked_add(chunk_len)
            .ok_or_else(|| AvatarError::MalformedGlb("数据块长度溢出".to_string()))?;
        if end > bytes.len() {
            return Err(AvatarError::MalformedGlb(format!(
                "数据块声明 {chunk_len} 字节，超出文件末尾"
            )));
        }
        let chunk = &bytes[offset..end];
        offset = end;
        chunks.push((chunk_type, chunk));

        match chunk_type {
            JSON_CHUNK_TYPE => {
                if json.is_some() {
                    return Err(AvatarError::MalformedGlb(
                        "包含多个 JSON 数据块".to_string(),
                    ));
                }
                json = Some(chunk);
            }
            BIN_CHUNK_TYPE => {
                if bin.is_some() {
                    return Err(AvatarError::MalformedGlb("包含多个 BIN 数据块".to_string()));
                }
                bin = Some(chunk);
            }
            // Unknown chunks are allowed by the glTF specification; skip them.
            _ => {}
        }
    }

    if offset != bytes.len() {
        return Err(AvatarError::MalformedGlb(
            "数据块之后存在多余字节".to_string(),
        ));
    }

    let json = json.ok_or_else(|| AvatarError::MalformedGlb("缺少 JSON 数据块".to_string()))?;
    let json: Value = serde_json::from_slice(json)
        .map_err(|error| AvatarError::MalformedGlb(format!("JSON 无法解析：{error}")))?;
    if !json.is_object() {
        return Err(AvatarError::MalformedGlb("JSON 根节点不是对象".to_string()));
    }
    Ok(ParsedGlb { json, chunks, bin })
}

/// Rewrites the cache copy before Bevy loads it:
///
/// - valid zero-initialized accessors are materialized into explicit
///   zero-filled buffer views so Bevy's `gltf` crate accepts them;
/// - mesh nodes that declare `JOINTS_0`/`WEIGHTS_0` but omit `node.skin` are
///   bound to `skin: 0` when [`audit_mesh_skinning`] proved the single-skin
///   binding safe (the user's own file is never modified).
///
/// Returns `None` when nothing needs fixing or the file is not a simple
/// single-buffer GLB; in that case the caller keeps the original bytes and
/// lets Bevy report any remaining problem through the normal fallback path.
fn prepare_for_bevy(mut parsed: ParsedGlb<'_>, repair_nodes: &[usize]) -> Option<Vec<u8>> {
    let mut pending = Vec::new();
    if let Some(accessors) = parsed.json.get("accessors") {
        let accessors = accessors.as_array()?;
        for (index, accessor) in accessors.iter().enumerate() {
            let object = accessor.as_object()?;
            if object.contains_key("bufferView") || object.contains_key("sparse") {
                continue;
            }
            let count = usize::try_from(object.get("count")?.as_u64()?).ok()?;
            let component = match object.get("componentType")?.as_u64()? {
                5120 | 5121 => 1usize,
                5122 | 5123 => 2,
                5125 | 5126 => 4,
                _ => return None,
            };
            let multiplicity = match object.get("type")?.as_str()? {
                "SCALAR" => 1usize,
                "VEC2" => 2,
                "VEC3" => 3,
                "VEC4" => 4,
                "MAT2" => 4,
                "MAT3" => 9,
                "MAT4" => 16,
                _ => return None,
            };
            let byte_len = count.checked_mul(component)?.checked_mul(multiplicity)?;
            if byte_len == 0 {
                return None;
            }
            pending.push((index, byte_len));
        }
    }
    if pending.is_empty() && repair_nodes.is_empty() {
        return None;
    }

    if !repair_nodes.is_empty() {
        let nodes = parsed.json.get_mut("nodes")?.as_array_mut()?;
        let mut repaired_names = Vec::with_capacity(repair_nodes.len());
        for &node_index in repair_nodes {
            let node = nodes.get_mut(node_index)?.as_object_mut()?;
            let name = node
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("unnamed")
                .to_string();
            if node.insert("skin".to_string(), json!(0)).is_none() {
                repaired_names.push(name);
            }
        }
        tracing::warn!(
            nodes = ?repaired_names,
            "glTF mesh node(s) declare JOINTS_0/WEIGHTS_0 without node.skin; auto-binding them to skin 0 in the Bevy handoff copy"
        );
    }

    // Only the embedded GLB binary buffer can be extended safely. If the file
    // references an external buffer, leave it untouched.
    let bin_base = parsed.bin.unwrap_or(&[]);
    let mut new_bin = bin_base.to_vec();
    if !pending.is_empty() {
        let buffers = parsed.json.get("buffers")?;
        match buffers {
            Value::Array(items) if !items.is_empty() => {
                let first = items.first()?.as_object()?;
                if first.contains_key("uri") {
                    return None;
                }
            }
            Value::Array(_) => {
                parsed
                    .json
                    .as_object_mut()?
                    .insert("buffers".to_string(), json!([]));
            }
            _ => return None,
        }

        let total_extra: usize = pending
            .iter()
            .try_fold(0usize, |sum, (_, len)| sum.checked_add(*len))?;
        new_bin.reserve(total_extra);
        let mut placements = Vec::with_capacity(pending.len());
        for (index, byte_len) in pending {
            while !new_bin.len().is_multiple_of(4) {
                new_bin.push(0);
            }
            let offset = new_bin.len();
            let end = offset.checked_add(byte_len)?;
            new_bin.resize(end, 0);
            placements.push((index, offset, byte_len));
        }

        let existing_views = match parsed.json.get("bufferViews") {
            Some(Value::Array(views)) => views.len(),
            None => {
                parsed
                    .json
                    .as_object_mut()?
                    .insert("bufferViews".to_string(), Value::Array(Vec::new()));
                0
            }
            Some(_) => return None,
        };

        let mut indexed = Vec::with_capacity(placements.len());
        {
            let views = parsed.json.get_mut("bufferViews")?.as_array_mut()?;
            for (slot, (index, offset, byte_len)) in placements.into_iter().enumerate() {
                let view_index = existing_views.checked_add(slot)?;
                views.push(json!({
                    "buffer": 0,
                    "byteOffset": offset,
                    "byteLength": byte_len,
                }));
                indexed.push((index, view_index));
            }
        }
        {
            let accessors = parsed.json.get_mut("accessors")?.as_array_mut()?;
            for (index, view_index) in indexed {
                let accessor = accessors.get_mut(index)?.as_object_mut()?;
                accessor.insert("bufferView".to_string(), json!(view_index));
                accessor.remove("byteOffset");
            }
        }

        let buffer_len = new_bin.len();
        match parsed.json.get_mut("buffers")?.as_array_mut()? {
            buffers if buffers.is_empty() => {
                buffers.push(json!({ "byteLength": buffer_len }));
            }
            buffers => {
                let first = buffers.first_mut()?.as_object_mut()?;
                first.insert("byteLength".to_string(), json!(buffer_len));
            }
        }
    }

    rebuild_glb(&parsed.json, &new_bin, &parsed.chunks, parsed.bin.is_some())
}

fn rebuild_glb(
    json: &Value,
    bin: &[u8],
    original_chunks: &[(u32, &[u8])],
    had_bin: bool,
) -> Option<Vec<u8>> {
    let mut json_bytes = serde_json::to_vec(json).ok()?;
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }
    let mut bin_bytes = if had_bin || !bin.is_empty() {
        Some(bin.to_vec())
    } else {
        None
    };
    if let Some(bytes) = bin_bytes.as_mut() {
        while !bytes.len().is_multiple_of(4) {
            bytes.push(0);
        }
    }

    let mut total = HEADER_LEN + CHUNK_HEADER_LEN + json_bytes.len();
    if let Some(bytes) = &bin_bytes {
        total = total
            .checked_add(CHUNK_HEADER_LEN)?
            .checked_add(bytes.len())?;
    }
    for (chunk_type, data) in original_chunks {
        if *chunk_type != JSON_CHUNK_TYPE && *chunk_type != BIN_CHUNK_TYPE {
            total = total
                .checked_add(CHUNK_HEADER_LEN)?
                .checked_add(data.len())?;
        }
    }
    let total_u32 = u32::try_from(total).ok()?;

    let mut output = Vec::with_capacity(total);
    output.extend_from_slice(GLB_MAGIC);
    output.extend_from_slice(&2u32.to_le_bytes());
    output.extend_from_slice(&total_u32.to_le_bytes());
    push_chunk(&mut output, JSON_CHUNK_TYPE, &json_bytes);
    if let Some(bytes) = &bin_bytes {
        push_chunk(&mut output, BIN_CHUNK_TYPE, bytes);
    }
    for (chunk_type, data) in original_chunks {
        if *chunk_type != JSON_CHUNK_TYPE && *chunk_type != BIN_CHUNK_TYPE {
            push_chunk(&mut output, *chunk_type, data);
        }
    }
    Some(output)
}

fn push_chunk(output: &mut Vec<u8>, chunk_type: u32, data: &[u8]) {
    output.extend_from_slice(&(data.len() as u32).to_le_bytes());
    output.extend_from_slice(&chunk_type.to_le_bytes());
    output.extend_from_slice(data);
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, AvatarError> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| AvatarError::MalformedGlb("文件被截断".to_string()))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthetic::{glb_from_json_and_bin, glb_with_nodes};
    use crate::test_support::minimal_glb;

    #[test]
    fn accepts_a_well_formed_humanoid_glb() {
        let avatar = validate_glb(&minimal_glb(true)).expect("valid fixture");
        assert_eq!(avatar.mesh_count(), 1);
        assert_eq!(
            avatar.skeleton().node_name(crate::BoneRole::LeftThigh),
            Some("mixamorig:LeftUpLeg")
        );
    }

    #[test]
    fn rejects_non_glb_bytes() {
        assert!(matches!(
            validate_glb(b"not a model at all"),
            Err(AvatarError::NotGlb)
        ));
    }

    #[test]
    fn rejects_a_truncated_container() {
        let mut bytes = minimal_glb(true);
        bytes.truncate(bytes.len() - 3);
        assert!(matches!(
            validate_glb(&bytes),
            Err(AvatarError::MalformedGlb(_))
        ));
    }

    #[test]
    fn rejects_a_file_without_bones() {
        let result = validate_glb(&minimal_glb(false));
        match result {
            Err(AvatarError::MissingBones(missing)) => {
                assert!(missing.contains(&crate::BoneRole::Hips));
                assert!(missing.contains(&crate::BoneRole::LeftShin));
            }
            other => panic!("expected missing bones, got {other:?}"),
        }
    }

    #[test]
    fn maps_mmd_bones_and_prefers_deform_d_bones() {
        let bones = [
            "腰",
            "上半身",
            "上半身1",
            "上半身2",
            "首",
            "頭",
            "腕.L",
            "ひじ.L",
            "手首.L",
            "腕.R",
            "ひじ.R",
            "手首.R",
            "足.L",
            "足D.L",
            "ひざ.L",
            "ひざD.L",
            "足首.L",
            "足首D.L",
            "足.R",
            "足D.R",
            "ひざ.R",
            "ひざD.R",
            "足首.R",
            "足首D.R",
            "_shadow_足D.L",
            "_dummy_ひざD.R",
            "足2.L",
            "ひざ2.L",
            "腕捩.L",
            "手首補助.L",
            "腰キャンセル.L",
            "ダミー.L",
            "足IK親.L",
            "足ＩＫ.L",
            "裙_3_0.L",
        ];
        let avatar = validate_glb(&glb_with_nodes(&bones)).expect("MMD fixture");
        let skeleton = avatar.skeleton();
        let expected = [
            ("Hips", "腰"),
            ("Spine", "上半身"),
            ("Chest", "上半身2"),
            ("Neck", "首"),
            ("Head", "頭"),
            ("LeftUpperArm", "腕.L"),
            ("LeftForeArm", "ひじ.L"),
            ("LeftHand", "手首.L"),
            ("RightUpperArm", "腕.R"),
            ("RightForeArm", "ひじ.R"),
            ("RightHand", "手首.R"),
            ("LeftThigh", "足D.L"),
            ("LeftShin", "ひざD.L"),
            ("LeftFoot", "足首D.L"),
            ("RightThigh", "足D.R"),
            ("RightShin", "ひざD.R"),
            ("RightFoot", "足首D.R"),
        ];
        assert_eq!(skeleton.len(), expected.len());
        for (role, name) in expected {
            let role = match role {
                "Hips" => BoneRole::Hips,
                "Spine" => BoneRole::Spine,
                "Chest" => BoneRole::Chest,
                "Neck" => BoneRole::Neck,
                "Head" => BoneRole::Head,
                "LeftUpperArm" => BoneRole::LeftUpperArm,
                "LeftForeArm" => BoneRole::LeftForeArm,
                "LeftHand" => BoneRole::LeftHand,
                "RightUpperArm" => BoneRole::RightUpperArm,
                "RightForeArm" => BoneRole::RightForeArm,
                "RightHand" => BoneRole::RightHand,
                "LeftThigh" => BoneRole::LeftThigh,
                "LeftShin" => BoneRole::LeftShin,
                "LeftFoot" => BoneRole::LeftFoot,
                "RightThigh" => BoneRole::RightThigh,
                "RightShin" => BoneRole::RightShin,
                "RightFoot" => BoneRole::RightFoot,
                _ => unreachable!(),
            };
            assert_eq!(skeleton.node_name(role), Some(name));
        }
    }

    #[test]
    fn maps_rigify_def_bones_and_ignores_control_bones() {
        let bones = [
            "Root",
            "hips",
            "chest",
            "neck",
            "head",
            "DEF-spine",
            "DEF-spine.001",
            "DEF-spine.002",
            "DEF-spine.003",
            "DEF-spine.004",
            "DEF-spine.005",
            "DEF-spine.006",
            "ORG-thigh.L",
            "ORG-spine",
            "MCH-foot_fk.L",
            "MCH-spine.003",
            "DEF-upper_arm.L",
            "DEF-upper_arm.L.001",
            "DEF-forearm.L",
            "DEF-hand.L",
            "DEF-upper_arm.R",
            "DEF-forearm.R",
            "DEF-hand.R",
            "DEF-thigh.L.001",
            "DEF-thigh.L",
            "DEF-shin.L.001",
            "DEF-shin.L",
            "DEF-foot.L",
            "DEF-thigh.R",
            "DEF-shin.R",
            "DEF-foot.R",
        ];
        let avatar = validate_glb(&glb_with_nodes(&bones)).expect("Rigify fixture");
        let skeleton = avatar.skeleton();
        assert_eq!(skeleton.len(), 17);
        assert_eq!(skeleton.node_name(BoneRole::Hips), Some("DEF-spine"));
        assert_eq!(skeleton.node_name(BoneRole::Spine), Some("DEF-spine.001"));
        assert_eq!(skeleton.node_name(BoneRole::Chest), Some("DEF-spine.003"));
        assert_eq!(skeleton.node_name(BoneRole::Neck), Some("DEF-spine.004"));
        assert_eq!(skeleton.node_name(BoneRole::Head), Some("DEF-spine.005"));
        assert_eq!(
            skeleton.node_name(BoneRole::LeftUpperArm),
            Some("DEF-upper_arm.L")
        );
        assert_eq!(
            skeleton.node_name(BoneRole::LeftForeArm),
            Some("DEF-forearm.L")
        );
        assert_eq!(skeleton.node_name(BoneRole::LeftHand), Some("DEF-hand.L"));
        assert_eq!(skeleton.node_name(BoneRole::LeftThigh), Some("DEF-thigh.L"));
        assert_eq!(skeleton.node_name(BoneRole::LeftShin), Some("DEF-shin.L"));
        assert_eq!(skeleton.node_name(BoneRole::LeftFoot), Some("DEF-foot.L"));
        assert_eq!(
            skeleton.node_name(BoneRole::RightUpperArm),
            Some("DEF-upper_arm.R")
        );
        assert_eq!(
            skeleton.node_name(BoneRole::RightForeArm),
            Some("DEF-forearm.R")
        );
        assert_eq!(skeleton.node_name(BoneRole::RightHand), Some("DEF-hand.R"));
        assert_eq!(
            skeleton.node_name(BoneRole::RightThigh),
            Some("DEF-thigh.R")
        );
        assert_eq!(skeleton.node_name(BoneRole::RightShin), Some("DEF-shin.R"));
        assert_eq!(skeleton.node_name(BoneRole::RightFoot), Some("DEF-foot.R"));
    }

    #[test]
    fn weighted_mmd_foot_tip_ex_beats_zero_weight_tsumasaki_control() {
        let candidates = vec![
            RoleCandidate {
                node_index: 0,
                name: "つま先.L".to_string(),
                role: BoneRole::LeftToe,
                priority: 2,
                skin_order: Some(0),
                weight: 0.0,
                rigify_segment: None,
            },
            RoleCandidate {
                node_index: 1,
                name: "つま先.R".to_string(),
                role: BoneRole::RightToe,
                priority: 2,
                skin_order: Some(1),
                weight: 0.0,
                rigify_segment: None,
            },
            RoleCandidate {
                node_index: 2,
                name: "足先EX.L".to_string(),
                role: BoneRole::LeftToe,
                priority: 3,
                skin_order: Some(2),
                weight: 96.8,
                rigify_segment: None,
            },
            RoleCandidate {
                node_index: 3,
                name: "足先EX.R".to_string(),
                role: BoneRole::RightToe,
                priority: 3,
                skin_order: Some(3),
                weight: 94.2,
                rigify_segment: None,
            },
        ];
        let skeleton = select_skeleton(&candidates);
        assert_eq!(skeleton.node_name(BoneRole::LeftToe), Some("足先EX.L"));
        assert_eq!(skeleton.node_name(BoneRole::RightToe), Some("足先EX.R"));
    }

    #[test]
    fn prefers_the_weighted_skin_joint_over_a_zero_weight_variant() {
        let document = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0, 1] }],
            "nodes": [
                { "name": "Mesh", "mesh": 0, "skin": 0 },
                { "name": "DEF-spine" },
                { "name": "DEF-spine.001" },
                { "name": "DEF-thigh.L" },
                { "name": "DEF-thigh.L.001" },
                { "name": "DEF-thigh.R" },
                { "name": "DEF-shin.L" },
                { "name": "DEF-shin.R" }
            ],
            "skins": [{ "joints": [1, 2, 3, 4, 5, 6, 7] }],
            "meshes": [{
                "primitives": [{
                    "attributes": { "JOINTS_0": 0, "WEIGHTS_0": 1 }
                }]
            }],
            "buffers": [{ "byteLength": 24 }],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 8 },
                { "buffer": 0, "byteOffset": 8, "byteLength": 16 }
            ],
            "accessors": [
                { "bufferView": 0, "componentType": 5123, "count": 1, "type": "VEC4" },
                { "bufferView": 1, "componentType": 5126, "count": 1, "type": "VEC4" }
            ]
        });
        // Joint slot 3 (DEF-thigh.L.001) carries weight 1.0; other slots 0.
        let mut bin = Vec::new();
        for joint in [3u16, 0, 0, 0] {
            bin.extend_from_slice(&joint.to_le_bytes());
        }
        bin.extend_from_slice(&1.0f32.to_le_bytes());
        for _ in 0..3 {
            bin.extend_from_slice(&0.0f32.to_le_bytes());
        }
        let avatar = validate_glb(&glb_from_json_and_bin(&document, &bin)).expect("skin fixture");
        assert_eq!(
            avatar.skeleton().node_name(BoneRole::LeftThigh),
            Some("DEF-thigh.L.001")
        );
        assert_eq!(
            avatar.skeleton().node_name(BoneRole::Hips),
            Some("DEF-spine")
        );
    }

    fn skin_bones() -> [&'static str; 11] {
        [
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
        ]
    }

    fn skin_fixture(
        mesh_nodes: Vec<Value>,
        skin_count: usize,
        joint_slots: [u16; 4],
        weights: [f32; 4],
    ) -> Vec<u8> {
        let bone_start = mesh_nodes.len();
        let mut nodes = mesh_nodes;
        nodes.extend(skin_bones().iter().map(|name| json!({ "name": name })));
        let joints: Vec<Value> = (0..8u64)
            .map(|slot| json!(bone_start + slot as usize))
            .collect();
        let skins: Vec<Value> = (0..skin_count)
            .map(|_| json!({ "joints": joints.clone() }))
            .collect();

        let mut bin = Vec::new();
        for value in [0.0f32, -0.25, 0.0] {
            bin.extend_from_slice(&value.to_le_bytes());
        }
        for joint in joint_slots {
            bin.extend_from_slice(&joint.to_le_bytes());
        }
        for weight in weights {
            bin.extend_from_slice(&weight.to_le_bytes());
        }
        let document = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0, 1] }],
            "nodes": nodes,
            "skins": skins,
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

    #[test]
    fn auto_binds_a_single_skin_mesh_node_missing_skin_and_reports_rest_min_y() {
        let source = crate::synthetic::glb_with_missing_skin();
        let avatar = validate_glb(&source).expect("single skin can be auto-bound");
        assert_ne!(avatar.bytes(), source.as_slice());
        let json_len = u32::from_le_bytes(avatar.bytes()[12..16].try_into().unwrap()) as usize;
        let json: Value = serde_json::from_slice(&avatar.bytes()[20..20 + json_len]).unwrap();
        assert_eq!(json["nodes"][0]["skin"], 0);
        assert_eq!(
            avatar.skeleton().node_name(BoneRole::Spine),
            Some("DEF-spine.001")
        );
        assert_eq!(
            avatar.skeleton().node_name(BoneRole::Head),
            Some("DEF-spine.005")
        );
        assert!((avatar.rest_min_y() - (-0.25)).abs() < 1e-5);

        // The repaired copy is already normalized; validating it again is a no-op.
        let again = validate_glb(avatar.bytes()).expect("repaired copy stays valid");
        assert_eq!(again.bytes(), avatar.bytes());
    }

    #[test]
    fn weighted_rigify_spine_still_prefers_the_upper_chain_segments() {
        // Direct weight sits on .002 and .006 while .001 and .005 are zero;
        // structural upper-segment preference must still win.
        let source = skin_fixture(
            vec![json!({ "name": "Body", "mesh": 0 })],
            1,
            [2, 6, 0, 0],
            [0.5, 0.5, 0.0, 0.0],
        );
        let avatar = validate_glb(&source).expect("weighted rigify fixture");
        assert_eq!(
            avatar.skeleton().node_name(BoneRole::Spine),
            Some("DEF-spine.001")
        );
        assert_eq!(
            avatar.skeleton().node_name(BoneRole::Head),
            Some("DEF-spine.005")
        );
    }

    #[test]
    fn multiple_skins_without_a_node_binding_are_rejected_as_unskinned() {
        let source = skin_fixture(
            vec![json!({ "name": "Body", "mesh": 0 })],
            2,
            [0, 0, 0, 0],
            [1.0, 0.0, 0.0, 0.0],
        );
        match validate_glb(&source) {
            Err(AvatarError::UnskinnedMesh(nodes)) => {
                assert!(nodes.contains(&"Body".to_string()));
            }
            other => panic!("expected UnskinnedMesh, got {other:?}"),
        }
        assert_eq!(
            AvatarError::UnskinnedMesh(vec!["Body".to_string()]).code(),
            "unskinned_mesh"
        );
        assert!(
            AvatarError::UnskinnedMesh(vec!["Body".to_string()])
                .user_message()
                .contains("node.skin")
        );
    }

    #[test]
    fn a_mesh_shared_between_skinned_and_unskinned_nodes_is_rejected() {
        let source = skin_fixture(
            vec![
                json!({ "name": "Body", "mesh": 0, "skin": 0 }),
                json!({ "name": "BodyClone", "mesh": 0 }),
            ],
            1,
            [0, 0, 0, 0],
            [1.0, 0.0, 0.0, 0.0],
        );
        assert!(matches!(
            validate_glb(&source),
            Err(AvatarError::UnskinnedMesh(_))
        ));
    }

    #[test]
    fn invalid_joint_indices_or_weights_are_rejected_instead_of_auto_bound() {
        let joint_out_of_range = skin_fixture(
            vec![json!({ "name": "Body", "mesh": 0 })],
            1,
            [99, 0, 0, 0],
            [1.0, 0.0, 0.0, 0.0],
        );
        assert!(matches!(
            validate_glb(&joint_out_of_range),
            Err(AvatarError::UnskinnedMesh(_))
        ));
        let unnormalized = skin_fixture(
            vec![json!({ "name": "Body", "mesh": 0 })],
            1,
            [0, 0, 0, 0],
            [0.5, 0.0, 0.0, 0.0],
        );
        assert!(matches!(
            validate_glb(&unnormalized),
            Err(AvatarError::UnskinnedMesh(_))
        ));
        let negative = skin_fixture(
            vec![json!({ "name": "Body", "mesh": 0 })],
            1,
            [0, 0, 0, 0],
            [1.5, -0.5, 0.0, 0.0],
        );
        assert!(matches!(
            validate_glb(&negative),
            Err(AvatarError::UnskinnedMesh(_))
        ));
    }
}

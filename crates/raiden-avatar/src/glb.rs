//! Minimal, dependency-light GLB (binary glTF 2.0) structural validation.
//!
//! The validator intentionally reads only the data the demonstration needs:
//! the GLB container, the glTF JSON document, scene/mesh presence and the
//! humanoid node names. Mesh skinning, materials and animation clips are left
//! to Bevy's loader. This keeps the fallback decision testable without a
//! window or a GPU.

use std::cmp::Ordering;
use std::collections::HashMap;

use serde_json::{Value, json};

use crate::AvatarError;
use crate::skeleton::{BoneRole, SkeletonProfile, classify_bone_match};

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
    mesh_count: usize,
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

    /// Number of glTF meshes in the file.
    pub fn mesh_count(&self) -> usize {
        self.mesh_count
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

/// Sums skin weights per joint node across all skinned mesh primitives.
///
/// Returns an empty map when the GLB has no embedded buffer, no skins, or
/// accessors that cannot be interpreted safely. This is only a tie-breaker
/// for bone selection, so malformed optional data is skipped rather than
/// rejecting an otherwise usable file.
fn skin_joint_weights(json: &Value, bin: Option<&[u8]>) -> HashMap<usize, f64> {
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
    for node in nodes {
        let Some(mesh) = node
            .get("mesh")
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
        else {
            continue;
        };
        let Some(skin) = node
            .get("skin")
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
        else {
            continue;
        };
        mesh_skins.entry(mesh).or_insert(skin);
    }
    // Some exporters (and simplified files) leave `node.skin` off mesh nodes
    // even though their primitives carry JOINTS_0/WEIGHTS_0 for the only skin.
    if skins.len() == 1 {
        for mesh_index in 0..meshes.len() {
            mesh_skins.entry(mesh_index).or_insert(0);
        }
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

/// Parses and validates a GLB file.
///
/// The returned bytes are ready for Bevy's glTF loader. A glTF 2.0 accessor
/// may omit both `bufferView` and `sparse`, meaning it is initialized with
/// zeros (Blender emits this for zeroed morph targets). The `gltf` crate used
/// by Bevy rejects that valid form, so such accessors are materialized into
/// explicit zero-filled buffer views in the copy handed to Bevy; the user's
/// own file is never modified.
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

    let weights = skin_joint_weights(&json, parsed.bin);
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
            })
        })
        .collect();

    let skeleton = select_skeleton(&candidates);
    let missing = skeleton.missing_required();
    if !missing.is_empty() {
        return Err(AvatarError::MissingBones(missing));
    }

    let prepared = prepare_for_bevy(parsed).unwrap_or_else(|| bytes.to_vec());

    Ok(ValidatedAvatar {
        bytes: prepared,
        skeleton,
        mesh_count: meshes.len(),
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

/// Rewrites valid zero-initialized accessors into explicit zero-filled buffer
/// views so Bevy's `gltf` crate accepts the copy in the asset cache.
///
/// Returns `None` when nothing needs fixing or the file is not a simple
/// single-buffer GLB; in that case the caller keeps the original bytes and
/// lets Bevy report any remaining problem through the normal fallback path.
fn prepare_for_bevy(mut parsed: ParsedGlb<'_>) -> Option<Vec<u8>> {
    let accessors = parsed.json.get("accessors")?.as_array()?;
    let mut pending = Vec::new();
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
    if pending.is_empty() {
        return None;
    }

    // Only the embedded GLB binary buffer can be extended safely. If the file
    // references an external buffer, leave it untouched.
    let bin_base = parsed.bin.unwrap_or(&[]);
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
    let base_len = bin_base.len();
    let mut new_bin = Vec::with_capacity(base_len.saturating_add(total_extra));
    new_bin.extend_from_slice(bin_base);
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
}

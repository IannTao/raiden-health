//! Minimal, dependency-light GLB (binary glTF 2.0) structural validation.
//!
//! The validator intentionally reads only the data the demonstration needs:
//! the GLB container, the glTF JSON document, scene/mesh presence and the
//! humanoid node names. Mesh skinning, materials and animation clips are left
//! to Bevy's loader. This keeps the fallback decision testable without a
//! window or a GPU.

use serde_json::{Value, json};

use crate::AvatarError;
use crate::skeleton::{SkeletonProfile, classify_bone};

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

    let mut skeleton = SkeletonProfile::default();
    for node in nodes {
        let Some(name) = node.get("name").and_then(Value::as_str) else {
            continue;
        };
        if let Some(role) = classify_bone(name) {
            skeleton.insert(role, name);
        }
    }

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
}

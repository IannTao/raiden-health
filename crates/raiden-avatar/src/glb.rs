//! Minimal, dependency-light GLB (binary glTF 2.0) structural validation.
//!
//! The validator intentionally reads only the data the demonstration needs:
//! the GLB container, the glTF JSON document, scene/mesh presence and the
//! humanoid node names. Mesh skinning, materials and animation clips are left
//! to Bevy's loader. This keeps the fallback decision testable without a
//! window or a GPU.

use serde_json::Value;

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
pub fn validate_glb(bytes: &[u8]) -> Result<ValidatedAvatar, AvatarError> {
    let json = parse_glb(bytes)?;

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

    Ok(ValidatedAvatar {
        bytes: bytes.to_vec(),
        skeleton,
        mesh_count: meshes.len(),
    })
}

fn parse_glb(bytes: &[u8]) -> Result<Value, AvatarError> {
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
    let mut binary_seen = false;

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
                if binary_seen {
                    return Err(AvatarError::MalformedGlb("包含多个 BIN 数据块".to_string()));
                }
                binary_seen = true;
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
    Ok(json)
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

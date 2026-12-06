use std::fs;
use std::path::Path;

use raiden_avatar::synthetic::{BLENDER_BONES, MIXAMO_BONES, glb_with_nodes, minimal_glb};
use raiden_avatar::{
    AvatarError, AvatarLoadStatus, AvatarLoader, GlbAvatarLoader, REQUIRED_BONES, validate_glb,
};
use tempfile::tempdir;

fn write(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).expect("write fixture");
}

#[test]
fn embedded_placeholder_is_valid_and_has_the_required_bones() {
    let avatar = validate_glb(raiden_avatar::DEFAULT_AVATAR_GLB).expect("built-in avatar");
    for role in REQUIRED_BONES {
        assert!(
            avatar.skeleton().contains(role),
            "built-in avatar is missing {role:?}"
        );
    }
    assert!(avatar.mesh_count() >= 1);
    assert!(!avatar.bytes().is_empty());
}

#[test]
fn the_loader_starts_on_the_builtin_avatar() {
    let loader = GlbAvatarLoader::new();
    let outcome = loader.load_builtin();
    assert_eq!(outcome.status, AvatarLoadStatus::Builtin);
    assert_eq!(outcome.external_name(), None);
}

#[test]
fn a_missing_file_falls_back_to_the_builtin_avatar() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("does-not-exist.glb");
    let loader = GlbAvatarLoader::new();

    let outcome = loader.load(&path);

    match &outcome.status {
        AvatarLoadStatus::Fallback { reason, requested } => {
            assert!(matches!(reason, AvatarError::Missing(_)));
            assert_eq!(requested.as_deref(), Some(path.as_path()));
            assert!(reason.user_message().contains("未找到"));
        }
        other => panic!("expected fallback, got {other:?}"),
    }
    assert_eq!(outcome.avatar.bytes(), raiden_avatar::DEFAULT_AVATAR_GLB);
}

#[test]
fn a_corrupt_file_falls_back_with_a_clear_message() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("corrupt.glb");
    write(&path, b"this is definitely not a glb file");
    let loader = GlbAvatarLoader::new();

    let outcome = loader.load(&path);

    match &outcome.status {
        AvatarLoadStatus::Fallback { reason, .. } => {
            assert_eq!(reason.code(), "not_glb");
            assert!(reason.user_message().contains(".glb"));
        }
        other => panic!("expected fallback, got {other:?}"),
    }
    assert_eq!(outcome.avatar.bytes(), raiden_avatar::DEFAULT_AVATAR_GLB);
}

#[test]
fn a_truncated_glb_falls_back_instead_of_panicking() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("truncated.glb");
    let mut bytes = minimal_glb(true);
    bytes.truncate(bytes.len() / 2);
    write(&path, &bytes);
    let loader = GlbAvatarLoader::new();

    let outcome = loader.load(&path);

    assert!(outcome.status.is_fallback());
    assert_eq!(outcome.avatar.bytes(), raiden_avatar::DEFAULT_AVATAR_GLB);
}

#[test]
fn a_skeleton_mismatch_names_the_missing_bones_and_falls_back() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("prop.glb");
    write(&path, &minimal_glb(false));
    let loader = GlbAvatarLoader::new();

    let outcome = loader.load(&path);

    match &outcome.status {
        AvatarLoadStatus::Fallback { reason, .. } => {
            assert!(matches!(reason, AvatarError::MissingBones(_)));
            let message = reason.user_message();
            assert!(message.contains("骨骼不匹配"), "{message}");
            assert!(message.contains("髋部"), "{message}");
            assert!(message.contains("左小腿"), "{message}");
        }
        other => panic!("expected fallback, got {other:?}"),
    }
    assert_eq!(outcome.avatar.bytes(), raiden_avatar::DEFAULT_AVATAR_GLB);
}

#[test]
fn an_empty_file_falls_back() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("empty.glb");
    write(&path, b"");
    let outcome = GlbAvatarLoader::new().load(&path);
    match &outcome.status {
        AvatarLoadStatus::Fallback { reason, .. } => assert_eq!(reason.code(), "empty"),
        other => panic!("expected fallback, got {other:?}"),
    }
}

#[test]
fn an_oversized_file_is_rejected_before_reading_it_into_memory() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("huge.glb");
    write(&path, &minimal_glb(true));
    let loader = GlbAvatarLoader::with_max_bytes(64);

    let outcome = loader.load(&path);

    match &outcome.status {
        AvatarLoadStatus::Fallback { reason, .. } => {
            assert_eq!(reason.code(), "too_large");
        }
        other => panic!("expected fallback, got {other:?}"),
    }
}

#[test]
fn an_unsupported_gltf_version_falls_back() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("v1.glb");
    let document = serde_json::json!({
        "asset": { "version": "1.0" },
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "name": "Hips" }],
        "meshes": [{ "primitives": [] }]
    });
    write(&path, &raiden_avatar::synthetic::glb_from_json(&document));

    let outcome = GlbAvatarLoader::new().load(&path);

    match &outcome.status {
        AvatarLoadStatus::Fallback { reason, .. } => {
            assert_eq!(reason.code(), "unsupported_version")
        }
        other => panic!("expected fallback, got {other:?}"),
    }
}

#[test]
fn a_valid_mixamo_style_character_loads_without_fallback() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("mixamo.glb");
    write(&path, &glb_with_nodes(MIXAMO_BONES));

    let outcome = GlbAvatarLoader::new().load(&path);

    assert_eq!(
        outcome.status,
        AvatarLoadStatus::External {
            name: "mixamo.glb".to_string()
        }
    );
    assert_eq!(outcome.avatar.mesh_count(), 1);
    assert_eq!(
        outcome
            .avatar
            .skeleton()
            .node_name(raiden_avatar::BoneRole::LeftThigh),
        Some("mixamorig:LeftUpLeg")
    );
}

#[test]
fn a_valid_blender_style_character_loads_without_fallback() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("blender.glb");
    write(&path, &glb_with_nodes(BLENDER_BONES));

    let outcome = GlbAvatarLoader::new().load(&path);

    assert!(!outcome.status.is_fallback());
    assert_eq!(
        outcome
            .avatar
            .skeleton()
            .node_name(raiden_avatar::BoneRole::RightShin),
        Some("shin.R")
    );
}

#[test]
fn a_directory_path_is_not_treated_as_a_model() {
    let directory = tempdir().unwrap();
    let loader = GlbAvatarLoader::new();

    let outcome = loader.load(directory.path());

    match &outcome.status {
        AvatarLoadStatus::Fallback { reason, .. } => {
            assert_eq!(reason.code(), "unreadable");
        }
        other => panic!("expected fallback, got {other:?}"),
    }
}

#[test]
fn the_loader_can_be_built_from_custom_bytes_for_tests() {
    let loader = GlbAvatarLoader::from_builtin_bytes(&minimal_glb(true), 1024).unwrap();
    assert!(
        loader
            .builtin()
            .skeleton()
            .contains(raiden_avatar::BoneRole::Hips)
    );

    let error = GlbAvatarLoader::from_builtin_bytes(b"bad", 1024).unwrap_err();
    assert_eq!(error.code(), "not_glb");
}

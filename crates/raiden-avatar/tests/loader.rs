use std::fs;
use std::path::Path;

use raiden_avatar::synthetic::{BLENDER_BONES, MIXAMO_BONES, glb_with_nodes, minimal_glb};
use raiden_avatar::{
    AvatarError, AvatarLoadStatus, AvatarLoader, BoneRole, GlbAvatarLoader, REQUIRED_BONES,
    validate_glb,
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
    assert!(
        avatar.spring_chains().is_empty(),
        "the built-in placeholder has no secondary chains and must stay zero-cost"
    );
}

#[test]
fn the_synthetic_springbone_fixture_is_classified_into_hair_skirt_and_cloth() {
    use raiden_avatar::springbone::SpringChainKind;

    let bytes = include_bytes!("fixtures/synthetic-springbone.glb");
    let avatar = validate_glb(bytes).expect("spring-bone fixture");
    assert_eq!(avatar.skeleton().len(), 17);
    let chains = avatar.spring_chains();
    assert_eq!(chains.len(), 3);
    let hair: Vec<_> = chains
        .iter()
        .filter(|chain| chain.kind == SpringChainKind::Hair)
        .collect();
    let skirt: Vec<_> = chains
        .iter()
        .filter(|chain| chain.kind == SpringChainKind::Skirt)
        .collect();
    let cloth: Vec<_> = chains
        .iter()
        .filter(|chain| chain.kind == SpringChainKind::Cloth)
        .collect();
    assert_eq!(hair.len(), 1);
    assert_eq!(hair[0].joints.len(), 4);
    assert_eq!(hair[0].joints[0], "Hair_Back_1");
    assert_eq!(skirt.len(), 1);
    assert_eq!(skirt[0].joints.len(), 4);
    assert_eq!(skirt[0].joints[0], "Skirt_Left_1");
    assert_eq!(cloth.len(), 1);
    assert_eq!(cloth[0].joints.len(), 3);
    assert_eq!(cloth[0].joints[0], "Sleeve_Left_1");
    for chain in chains {
        for name in &chain.joints {
            assert!(
                raiden_avatar::classify_bone(name).is_none(),
                "{name} must not be a core humanoid bone"
            );
        }
    }
}

#[test]
fn the_synthetic_detail_bones_fixture_binds_the_optional_roles() {
    let bytes = include_bytes!("fixtures/synthetic-detail-bones.glb");
    let avatar = validate_glb(bytes).expect("detail-bones fixture");
    let skeleton = avatar.skeleton();
    assert_eq!(skeleton.len(), 51);
    assert!(skeleton.missing_required().is_empty());
    let expected = [
        (BoneRole::Hips, "mixamorig:Hips"),
        (BoneRole::Chest, "mixamorig:Spine2"),
        (BoneRole::LeftShoulder, "mixamorig:LeftShoulder"),
        (BoneRole::RightShoulder, "mixamorig:RightShoulder"),
        (BoneRole::LeftThumb1, "mixamorig:LeftHandThumb1"),
        (BoneRole::LeftThumb3, "mixamorig:LeftHandThumb3"),
        (BoneRole::LeftIndex2, "mixamorig:LeftHandIndex2"),
        (BoneRole::RightMiddle1, "mixamorig:RightHandMiddle1"),
        (BoneRole::RightRing3, "mixamorig:RightHandRing3"),
        (BoneRole::LeftPinky2, "mixamorig:LeftHandPinky2"),
        (BoneRole::LeftToe, "mixamorig:LeftToeBase"),
        (BoneRole::RightToe, "mixamorig:RightToeBase"),
    ];
    for (role, name) in expected {
        assert_eq!(skeleton.node_name(role), Some(name));
    }
    // The hair chain remains a spring chain; no shoulder/finger/toe bone is.
    assert_eq!(avatar.spring_chains().len(), 1);
    let joints = &avatar.spring_chains()[0].joints;
    assert_eq!(
        joints,
        &["Hair_Front_1".to_string(), "Hair_Front_2".to_string()]
    );
}

#[test]
fn a_simplified_model_without_detail_bones_still_validates_and_never_falls_back() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("simple.glb");
    // Minimal Mixamo-style humanoid: no shoulders, no fingers, no toes.
    write(&path, &minimal_glb(true));
    let loader = GlbAvatarLoader::new();
    let outcome = loader.load(&path);
    assert_eq!(
        outcome.status,
        AvatarLoadStatus::External {
            name: "simple.glb".to_string()
        }
    );
    assert!(!outcome.status.is_fallback());
    let skeleton = outcome.avatar.skeleton();
    assert_eq!(skeleton.len(), 14);
    assert!(skeleton.missing_required().is_empty());
    for role in [
        BoneRole::LeftShoulder,
        BoneRole::RightShoulder,
        BoneRole::LeftThumb1,
        BoneRole::RightPinky3,
        BoneRole::LeftToe,
        BoneRole::RightToe,
    ] {
        assert!(!skeleton.contains(role), "{role:?} must be optional");
    }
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
fn a_zero_initialized_accessor_is_materialized_for_bevy() {
    // Blender 5.2 exports zeroed morph targets as accessors without a
    // bufferView or sparse block. The source is valid glTF 2.0 and our
    // loader must accept it, but the cache copy handed to Bevy needs an
    // explicit zero-filled view.
    let source = raiden_avatar::synthetic::glb_with_zero_initialized_accessor();
    let source_json = glb_json(&source);
    assert!(source_json["accessors"][1].get("bufferView").is_none());

    let avatar = validate_glb(&source).expect("valid glTF 2.0 zero accessor");

    let normalized_json = glb_json(avatar.bytes());
    let view_index = normalized_json["accessors"][1]["bufferView"]
        .as_u64()
        .expect("zero accessor gets a buffer view");
    let view = &normalized_json["bufferViews"][view_index as usize];
    assert_eq!(view["buffer"], 0);
    assert_eq!(view["byteLength"], 12);
    assert_eq!(normalized_json["buffers"][0]["byteLength"], 24);
    assert_eq!(glb_bin(avatar.bytes()).len(), 24);
    assert!(glb_bin(avatar.bytes()).iter().all(|byte| *byte == 0));
    assert!(
        avatar.bytes().len() > source.len(),
        "materialized zero bytes are appended to the cache copy"
    );

    // Normalizing an already normalized file is a no-op.
    let again = validate_glb(avatar.bytes()).expect("normalized copy stays valid");
    assert_eq!(again.bytes(), avatar.bytes());
}

#[test]
fn an_external_zero_accessor_fixture_loads_without_fallback() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("zero-accessor.glb");
    let source = raiden_avatar::synthetic::glb_with_zero_initialized_accessor();
    write(&path, &source);
    let loader = GlbAvatarLoader::new();

    let outcome = loader.load(&path);

    assert_eq!(
        outcome.status,
        AvatarLoadStatus::External {
            name: "zero-accessor.glb".to_string()
        }
    );
    assert!(!outcome.status.is_fallback());
    assert_ne!(outcome.avatar.bytes(), raiden_avatar::DEFAULT_AVATAR_GLB);
    assert_ne!(outcome.avatar.bytes(), source.as_slice());
    let json = glb_json(outcome.avatar.bytes());
    assert!(json["accessors"][1]["bufferView"].as_u64().is_some());
    assert!(
        json["bufferViews"]
            .as_array()
            .is_some_and(|views| views.len() == 2)
    );
}

#[test]
fn an_external_missing_skin_fixture_is_auto_bound_without_fallback() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("missing-skin.glb");
    let source = raiden_avatar::synthetic::glb_with_missing_skin();
    write(&path, &source);
    let loader = GlbAvatarLoader::new();

    let outcome = loader.load(&path);

    assert_eq!(
        outcome.status,
        AvatarLoadStatus::External {
            name: "missing-skin.glb".to_string()
        }
    );
    assert_ne!(outcome.avatar.bytes(), source.as_slice());
    let json = glb_json(outcome.avatar.bytes());
    assert_eq!(json["nodes"][0]["skin"], 0);
    assert!((outcome.avatar.rest_min_y() - (-0.25)).abs() < 1e-5);
}

fn glb_json(bytes: &[u8]) -> serde_json::Value {
    let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&bytes[20..20 + json_len]).expect("fixture JSON")
}

fn glb_bin(bytes: &[u8]) -> &[u8] {
    let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let bin_header = 20 + json_len;
    let bin_len =
        u32::from_le_bytes(bytes[bin_header..bin_header + 4].try_into().unwrap()) as usize;
    &bytes[bin_header + 8..bin_header + 8 + bin_len]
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
fn a_valid_mmd_style_character_loads_without_fallback() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("yixuan-like.glb");
    write(
        &path,
        &glb_with_nodes(&[
            "腰",
            "上半身",
            "上半身1",
            "上半身2",
            "首",
            "頭",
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
            "腕捩.L",
            "腰キャンセル.L",
        ]),
    );

    let outcome = GlbAvatarLoader::new().load(&path);

    assert_eq!(
        outcome.status,
        AvatarLoadStatus::External {
            name: "yixuan-like.glb".to_string()
        }
    );
    let skeleton = outcome.avatar.skeleton();
    assert_eq!(skeleton.node_name(BoneRole::Hips), Some("腰"));
    assert_eq!(skeleton.node_name(BoneRole::Spine), Some("上半身"));
    assert_eq!(skeleton.node_name(BoneRole::Chest), Some("上半身2"));
    assert_eq!(skeleton.node_name(BoneRole::LeftThigh), Some("足D.L"));
    assert_eq!(skeleton.node_name(BoneRole::LeftShin), Some("ひざD.L"));
    assert_eq!(skeleton.node_name(BoneRole::LeftFoot), Some("足首D.L"));
    assert_eq!(skeleton.node_name(BoneRole::RightThigh), Some("足D.R"));
    assert_eq!(skeleton.node_name(BoneRole::RightShin), Some("ひざD.R"));
    assert_eq!(skeleton.node_name(BoneRole::RightFoot), Some("足首D.R"));
}

#[test]
fn a_valid_rigify_style_character_loads_without_fallback() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("rigify.glb");
    write(
        &path,
        &glb_with_nodes(&[
            "Root",
            "hips",
            "chest",
            "head",
            "neck",
            "ORG-thigh.L",
            "MCH-foot_fk.L",
            "DEF-spine",
            "DEF-spine.001",
            "DEF-spine.002",
            "DEF-spine.003",
            "DEF-spine.004",
            "DEF-spine.005",
            "DEF-spine.006",
            "DEF-upper_arm.L",
            "DEF-forearm.L",
            "DEF-hand.L",
            "DEF-upper_arm.R",
            "DEF-forearm.R",
            "DEF-hand.R",
            "DEF-thigh.L",
            "DEF-shin.L",
            "DEF-foot.L",
            "DEF-thigh.R",
            "DEF-shin.R",
            "DEF-foot.R",
        ]),
    );

    let outcome = GlbAvatarLoader::new().load(&path);

    assert!(!outcome.status.is_fallback());
    let skeleton = outcome.avatar.skeleton();
    assert_eq!(skeleton.node_name(BoneRole::Hips), Some("DEF-spine"));
    assert_eq!(skeleton.node_name(BoneRole::Spine), Some("DEF-spine.001"));
    assert_eq!(skeleton.node_name(BoneRole::Chest), Some("DEF-spine.003"));
    assert_eq!(skeleton.node_name(BoneRole::LeftThigh), Some("DEF-thigh.L"));
    assert_eq!(skeleton.node_name(BoneRole::RightShin), Some("DEF-shin.R"));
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

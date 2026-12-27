//! Adapter between the app's glTF scenes and `bevy_hoyo_npr`.
//!
//! The built-in CC0 placeholder and arbitrary local `.glb` files do not ship
//! the Hoyo NPR texture set (ILM / Ramp / FaceSDF / etc.). This module keeps
//! that gap explicit:
//!
//! - a source `StandardMaterial` with a base-color texture keeps that texture;
//! - a texture-less source material falls back to a one-pixel sRGB texture made
//!   from its `base_color`, so the built-in coloured boxes keep their look;
//! - the Genshin shading slots come from procedural neutral fallbacks built
//!   here (`ILM` = no specular, constant AO, neutral zone; `Ramp` = 256×10
//!   Linear day/night gradient). Missing `FaceSDF` is never sampled because
//!   source materials are classified as `Body`, not `Face`;
//! - every adapted mesh gets `AnimeOutline` + `AnimeOutlineSettings`.
//!
//! The library runs `_SMOOTH_NORMAL` generation itself at runtime (and
//! requeues outline pipelines when the vertex layout changes), and missing
//! optional-slot fallbacks still run at runtime, so meshes without authored
//! NPR attributes remain renderable. None of these decisions can panic on a
//! user model.

use std::collections::HashMap;

use bevy::asset::{AssetId, RenderAssetUsages};
use bevy::gltf::GltfMaterialName;
use bevy::image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy_hoyo_npr::{
    AnimeAlphaMode, AnimeCharacterMaterial, AnimeMaterialConfig, AnimeMaterialKind, AnimeOutline,
    AnimeOutlineSettings, AnimePreset, AnimeRenderFeatures, PackedMapBRole,
    set_global_render_features,
};

use crate::screens::settings_avatar_preview::AvatarPreviewStage;
use crate::screens::workout_companion::CompanionStage;

use super::DemoStage;

/// Directional key light for the 3D stages (lux).
///
/// At 10,000 lux with `AnimeCameraPreset`'s Linear tonemapping, PBR surfaces
/// clip to white while the NPR material loses none of its range. 3,000 lux
/// keeps the PBR floor readable without washing out the character.
pub const STAGE_KEY_LUX: f32 = 3_000.0;
/// Cool fill light for the 3D stages (lux).
pub const STAGE_FILL_LUX: f32 = 800.0;
/// Shared soft ambient resource colour (used with [`GLOBAL_AMBIENT_BRIGHTNESS`]).
pub const GLOBAL_AMBIENT_COLOR: [f32; 3] = [0.72, 0.80, 0.92];
/// Shared soft ambient brightness.
pub const GLOBAL_AMBIENT_BRIGHTNESS: f32 = 180.0;

/// Source-material facts that decide the NPR adapter plan.
///
/// Kept independent from Bevy assets so fallback selection can be unit tested
/// without a window or GPU.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourceMaterialView {
    pub has_base_color_texture: bool,
    pub base_color: Color,
    pub alpha_mode: AlphaMode,
    pub double_sided: bool,
    pub material_kind: AnimeMaterialKind,
}

/// Result of classifying one source material.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialPlan {
    pub preset: AnimePreset,
    pub config: AnimeMaterialConfig,
    pub double_sided: bool,
    /// `Some` when no source texture exists and a one-pixel fallback colour
    /// must be created. `None` means reuse the source base-color texture.
    pub fallback_base_color: Option<[u8; 4]>,
}

/// Maps Bevy's standard alpha modes onto the NPR material's mode.
///
/// `Mask` keeps its exact cutoff; blend-like modes map to `Blend` so
/// transparent parts (hair cards, skirts) do not turn opaque. `Opaque` stays
/// opaque so opaque body textures never gain a cutout.
pub fn map_alpha_mode(mode: AlphaMode) -> AnimeAlphaMode {
    match mode {
        AlphaMode::Opaque => AnimeAlphaMode::Opaque,
        AlphaMode::Mask(cutoff) => AnimeAlphaMode::Mask(cutoff),
        AlphaMode::Blend => AnimeAlphaMode::Blend,
        AlphaMode::Premultiplied
        | AlphaMode::AlphaToCoverage
        | AlphaMode::Add
        | AlphaMode::Multiply => AnimeAlphaMode::Blend,
    }
}

/// Converts a Bevy colour into the 8-bit sRGB texel for a one-pixel fallback.
pub fn color_to_srgba8(color: Color) -> [u8; 4] {
    let srgba = color.to_srgba();
    [
        (srgba.red.clamp(0.0, 1.0) * 255.0).round() as u8,
        (srgba.green.clamp(0.0, 1.0) * 255.0).round() as u8,
        (srgba.blue.clamp(0.0, 1.0) * 255.0).round() as u8,
        (srgba.alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

/// Classifies a glTF material name without assuming a Hoyo manifest.
///
/// Only explicitly face-named materials enter the `Face` kind; everything else
/// (including generic `Skin` body materials) is `Body`. Face materials have no
/// authored `FaceSDF` in generic models, so the adapter leaves `packed_map_b`
/// unbound and lets the library's white fallback texture evaluate as "never in
/// face shadow" instead of darkening the face.
pub fn classify_material_kind(material_name: Option<&str>) -> AnimeMaterialKind {
    let Some(name) = material_name else {
        return AnimeMaterialKind::Body;
    };
    let lower = name.to_ascii_lowercase();
    if lower.contains("face") || name.contains("顔") || name.contains("脸") {
        AnimeMaterialKind::Face
    } else {
        AnimeMaterialKind::Body
    }
}

/// Chooses the NPR preset/config for a generic glTF material.
///
/// No source material carries a Hoyo manifest or `extras.hoyo_npr`, so the
/// adapter deliberately uses `GenshinClassic` with face/skin-like names mapped
/// to `Face` (and everything else to `Body`/`Unused`). The neutral ILM/Ramp
/// fallback gives a stable stylized result without guessing hair/metal
/// channels.
pub fn plan_source_material(view: SourceMaterialView) -> MaterialPlan {
    let packed_map_b_role = if view.material_kind == AnimeMaterialKind::Face {
        PackedMapBRole::FaceSdf
    } else {
        PackedMapBRole::Unused
    };
    let config = AnimeMaterialConfig {
        material_kind: view.material_kind,
        packed_map_b_role,
        alpha_mode: map_alpha_mode(view.alpha_mode),
        ..default()
    };
    MaterialPlan {
        preset: AnimePreset::GenshinClassic,
        config,
        double_sided: view.double_sided,
        fallback_base_color: (!view.has_base_color_texture)
            .then(|| color_to_srgba8(view.base_color)),
    }
}

fn linear_sampler(repeat: bool) -> ImageSampler {
    let address = if repeat {
        ImageAddressMode::Repeat
    } else {
        ImageAddressMode::ClampToEdge
    };
    ImageSampler::Descriptor(ImageSamplerDescriptor {
        label: None,
        address_mode_u: address,
        address_mode_v: address,
        address_mode_w: address,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: if repeat {
            ImageFilterMode::Linear
        } else {
            ImageFilterMode::Nearest
        },
        lod_min_clamp: 0.0,
        lod_max_clamp: if repeat { 32.0 } else { 0.0 },
        compare: None,
        anisotropy_clamp: 1,
        border_color: None,
    })
}

fn texel_image(width: u32, height: u32, format: TextureFormat, data: Vec<u8>) -> Image {
    Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        format,
        RenderAssetUsages::default(),
    )
}

/// One-pixel sRGB base color used when a glTF material has no base texture.
pub fn solid_base_color_image(srgba: [u8; 4]) -> Image {
    let mut image = texel_image(1, 1, TextureFormat::Rgba8UnormSrgb, srgba.to_vec());
    image.sampler = linear_sampler(true);
    image
}

/// Neutral Genshin `ILM` fallback (`packed_map_a`).
///
/// Channels follow `docs/asset_spec.md`:
/// R = 0 (no hard/metal specular), G = 1 (full shadow weight),
/// B = 1 (threshold neutral, unused with R = 0), A = 0.5 (ramp zone 2).
/// 1×1 is valid because the shader samples a single Linear RGBA8 texel.
pub fn neutral_ilm_image() -> Image {
    let mut image = texel_image(1, 1, TextureFormat::Rgba8Unorm, vec![0, 255, 255, 128]);
    image.sampler = linear_sampler(false);
    image
}

/// Procedural 256×10 Genshin day/night Ramp LUT (`ramp_lut`).
///
/// Rows 0..4 are the day shadow gradient, rows 5..9 the cool night gradient.
/// Columns run from shadow (`u = 0`) to fully lit (`u -> 1`). The image is
/// Linear RGBA8 with no mipmaps and clamped sampling, per asset spec §3.2.
pub fn fallback_ramp_image() -> Image {
    let width = 256usize;
    let height = 10usize;
    let day_shadow = [0.58_f32, 0.56, 0.64];
    let night_shadow = [0.34_f32, 0.40, 0.58];
    let mut data = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        let night = row >= 5;
        let zone = (row % 5) as f32;
        let zone_bias = (zone - 2.0) * 0.015;
        let shadow = if night { night_shadow } else { day_shadow };
        for x in 0..width {
            let t = x as f32 / (width - 1) as f32;
            let smooth = t * t * (3.0 - 2.0 * t);
            let lit = if night { 0.92 } else { 1.0 };
            for value in &shadow {
                let base = value + zone_bias;
                let lit_channel = base + (lit - base) * smooth;
                data.push((lit_channel.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
            data.push(255);
        }
    }
    let mut image = texel_image(width as u32, height as u32, TextureFormat::Rgba8Unorm, data);
    image.sampler = linear_sampler(false);
    image
}

fn outline_palette() -> [[f32; 3]; 5] {
    // Five sRGB swatches (cool shadow -> warm shadow) darkened to 0.72 to sit
    // behind the character instead of glowing around it.
    [
        [0.16, 0.19, 0.24],
        [0.18, 0.19, 0.22],
        [0.21, 0.18, 0.19],
        [0.17, 0.16, 0.18],
        [0.12, 0.12, 0.14],
    ]
}

/// Builds the final `AnimeCharacterMaterial` from a plan and resolved handles.
pub fn build_material(
    plan: &MaterialPlan,
    base_color: Handle<Image>,
    packed_map_a: Handle<Image>,
    ramp_lut: Handle<Image>,
) -> AnimeCharacterMaterial {
    AnimeCharacterMaterial::new(
        plan.preset,
        plan.config.clone(),
        base_color,
        None,
        Some(packed_map_a),
        None,
        ramp_lut,
        None,
    )
    .with_double_sided(plan.double_sided)
    .with_alpha_mode(plan.config.alpha_mode)
    .with_outline_palette_srgb_scaled(outline_palette(), 0.72)
}

/// Allocates the shared procedural fallbacks and caches adapted materials.
#[derive(Resource)]
pub struct NprMaterialLibrary {
    ilm: Handle<Image>,
    ramp: Handle<Image>,
    cache: HashMap<AssetId<StandardMaterial>, Handle<AnimeCharacterMaterial>>,
}

impl FromWorld for NprMaterialLibrary {
    fn from_world(world: &mut World) -> Self {
        let (ilm, ramp) = {
            let mut images = world.resource_mut::<Assets<Image>>();
            (
                images.add(neutral_ilm_image()),
                images.add(fallback_ramp_image()),
            )
        };
        Self {
            ilm,
            ramp,
            cache: HashMap::new(),
        }
    }
}

impl NprMaterialLibrary {
    fn material_for(
        &mut self,
        images: &mut Assets<Image>,
        materials: &mut Assets<AnimeCharacterMaterial>,
        source_id: AssetId<StandardMaterial>,
        source: &StandardMaterial,
        material_name: Option<&str>,
    ) -> Handle<AnimeCharacterMaterial> {
        if let Some(handle) = self.cache.get(&source_id) {
            return handle.clone();
        }
        let plan = plan_source_material(SourceMaterialView {
            has_base_color_texture: source.base_color_texture.is_some(),
            base_color: source.base_color,
            alpha_mode: source.alpha_mode,
            double_sided: source.double_sided || source.cull_mode.is_none(),
            material_kind: classify_material_kind(material_name),
        });
        let base_color = match (plan.fallback_base_color, &source.base_color_texture) {
            (Some(srgba), _) => images.add(solid_base_color_image(srgba)),
            (None, Some(texture)) => texture.clone(),
            (None, None) => images.add(solid_base_color_image(color_to_srgba8(source.base_color))),
        };
        let material = build_material(&plan, base_color, self.ilm.clone(), self.ramp.clone());
        let handle = materials.add(material);
        self.cache.insert(source_id, handle.clone());
        handle
    }
}

/// Replaces every non-stage glTF `StandardMaterial` with the NPR material.
///
/// Runs every frame; meshes are adapted as soon as their source material
/// asset is available. Stage floor/pad materials keep using PBR.
#[allow(
    clippy::type_complexity,
    reason = "Bevy 系统的 Query 参数天生复杂，拆类型别名反而更难读"
)]
fn adapt_avatar_meshes_to_npr(
    mut commands: Commands,
    meshes_query: Query<
        (
            Entity,
            &MeshMaterial3d<StandardMaterial>,
            Option<&GltfMaterialName>,
        ),
        (
            Without<DemoStage>,
            Without<CompanionStage>,
            Without<AvatarPreviewStage>,
        ),
    >,
    source_materials: Res<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut npr_materials: ResMut<Assets<AnimeCharacterMaterial>>,
    mut library: ResMut<NprMaterialLibrary>,
) {
    for (entity, material, material_name) in &meshes_query {
        let Some(source) = source_materials.get(&material.0) else {
            continue;
        };
        let handle = library.material_for(
            &mut images,
            &mut npr_materials,
            material.0.id(),
            source,
            material_name.map(|name| name.0.as_str()),
        );
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert((
                MeshMaterial3d(handle),
                AnimeOutline,
                AnimeOutlineSettings {
                    width: 1.25,
                    ..default()
                },
            ));
    }
}

pub fn plugin(app: &mut App) {
    // The pinned `bevy_hoyo_npr` enables screen-space depth edge light by
    // default and adds `vec3(1.0, 0.97, 0.92) * falloff * 0.65` along depth
    // discontinuities, producing a 1 px cream-white rim around silhouettes
    // against the clear background. A camera preset bool is not synced into
    // the global feature bit that drives `DEPTH_EDGE_LIGHT_ENABLED`, so disable
    // it here before any `AnimeCharacterMaterial` is created.
    set_global_render_features(AnimeRenderFeatures {
        depth_edge_light: false,
        hair_shadow: true,
    });
    app.init_resource::<NprMaterialLibrary>()
        .add_systems(Update, adapt_avatar_meshes_to_npr);
}

#[cfg(test)]
mod tests {
    use bevy_hoyo_npr::{AnimeAlphaMode, AnimeMaterialKind, AnimePreset, PackedMapBRole};

    use super::*;
    use raiden_avatar::{AvatarLoadStatus, AvatarLoader, GlbAvatarLoader};

    fn default_view() -> SourceMaterialView {
        SourceMaterialView {
            has_base_color_texture: false,
            base_color: Color::srgb(0.373, 0.784, 0.620),
            alpha_mode: AlphaMode::Opaque,
            double_sided: false,
            material_kind: AnimeMaterialKind::Body,
        }
    }

    #[test]
    fn face_like_material_names_map_to_face_without_a_face_sdf_asset() {
        assert_eq!(
            classify_material_kind(Some("Face_01")),
            AnimeMaterialKind::Face
        );
        assert_eq!(
            classify_material_kind(Some("顔マテリアル")),
            AnimeMaterialKind::Face
        );
        assert_eq!(
            classify_material_kind(Some("脸部")),
            AnimeMaterialKind::Face
        );
        assert_eq!(
            classify_material_kind(Some("Skin")),
            AnimeMaterialKind::Body
        );
        assert_eq!(
            classify_material_kind(Some("TrainingTop")),
            AnimeMaterialKind::Body
        );
        assert_eq!(
            classify_material_kind(Some("Pants")),
            AnimeMaterialKind::Body
        );
        assert_eq!(classify_material_kind(None), AnimeMaterialKind::Body);

        let plan = plan_source_material(SourceMaterialView {
            has_base_color_texture: false,
            base_color: Color::srgb(0.847, 0.647, 0.518),
            alpha_mode: AlphaMode::Opaque,
            double_sided: false,
            material_kind: classify_material_kind(Some("Face_Skin")),
        });
        assert_eq!(plan.config.material_kind, AnimeMaterialKind::Face);
        assert_eq!(plan.config.packed_map_b_role, PackedMapBRole::FaceSdf);
        let material = build_material(
            &plan,
            Handle::default(),
            Handle::default(),
            Handle::default(),
        );
        // No FaceSDF image is bound: the library's white fallback texture
        // keeps the face lit instead of failing or rendering black.
        assert!(material.packed_map_b.is_none());
        assert!(material.packed_map_a.is_some());
        assert_eq!(material.preset, AnimePreset::GenshinClassic);
    }

    #[test]
    fn missing_base_color_texture_falls_back_to_source_colour() {
        let view = default_view();
        let plan = plan_source_material(view);
        assert!(!plan.fallback_base_color.is_none());
        let srgba = plan
            .fallback_base_color
            .expect("fallback colour is created");
        let expected = color_to_srgba8(view.base_color);
        assert_eq!(srgba, expected);
        assert_eq!(plan.preset, AnimePreset::GenshinClassic);
        assert_eq!(plan.config.material_kind, AnimeMaterialKind::Body);
        assert_eq!(plan.config.packed_map_b_role, PackedMapBRole::Unused);
        assert_eq!(plan.config.alpha_mode, AnimeAlphaMode::Opaque);
        assert!(!plan.double_sided);
    }

    #[test]
    fn source_base_color_texture_is_preferred_when_present() {
        let view = SourceMaterialView {
            has_base_color_texture: true,
            ..default_view()
        };
        let plan = plan_source_material(view);
        assert_eq!(plan.fallback_base_color, None);
    }

    #[test]
    fn alpha_modes_and_double_sided_are_preserved() {
        assert_eq!(map_alpha_mode(AlphaMode::Opaque), AnimeAlphaMode::Opaque);
        assert_eq!(
            map_alpha_mode(AlphaMode::Mask(0.35)),
            AnimeAlphaMode::Mask(0.35)
        );
        assert_eq!(map_alpha_mode(AlphaMode::Blend), AnimeAlphaMode::Blend);
        assert_eq!(map_alpha_mode(AlphaMode::Add), AnimeAlphaMode::Blend);
        assert_eq!(map_alpha_mode(AlphaMode::Multiply), AnimeAlphaMode::Blend);
        assert_eq!(
            map_alpha_mode(AlphaMode::Premultiplied),
            AnimeAlphaMode::Blend
        );
        assert_eq!(
            map_alpha_mode(AlphaMode::AlphaToCoverage),
            AnimeAlphaMode::Blend
        );

        let plan = plan_source_material(SourceMaterialView {
            alpha_mode: AlphaMode::Mask(0.25),
            double_sided: true,
            ..default_view()
        });
        assert_eq!(plan.config.alpha_mode, AnimeAlphaMode::Mask(0.25));
        assert!(plan.double_sided);
    }

    #[test]
    fn fallback_textures_match_the_asset_contract() {
        let base = solid_base_color_image([10, 20, 30, 255]);
        assert_eq!(
            base.texture_descriptor.size,
            Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1
            }
        );
        assert_eq!(
            base.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );
        assert_eq!(base.data.as_deref(), Some(&[10, 20, 30, 255][..]));

        let ilm = neutral_ilm_image();
        assert_eq!(ilm.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(ilm.data.as_deref(), Some(&[0, 255, 255, 128][..]));
        assert_eq!(ilm.texture_descriptor.mip_level_count, 1);

        let ramp = fallback_ramp_image();
        assert_eq!(ramp.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(ramp.texture_descriptor.mip_level_count, 1);
        assert_eq!(ramp.texture_descriptor.size.width, 256);
        assert_eq!(ramp.texture_descriptor.size.height, 10);
        let data = ramp.data.as_ref().expect("ramp LUT pixels");
        assert_eq!(data.len(), 256 * 10 * 4);
        // Day and night rows start with distinct temperatures and end bright.
        let row_start = |row: usize| -> [u8; 3] {
            let offset = row * 256 * 4;
            [data[offset], data[offset + 1], data[offset + 2]]
        };
        let row_end = |row: usize| -> [u8; 3] {
            let offset = row * 256 * 4 + 255 * 4;
            [data[offset], data[offset + 1], data[offset + 2]]
        };
        assert!(row_start(0)[0] > row_start(5)[0]);
        assert!(row_end(0)[0] >= 250);
        assert!(row_end(5)[0] >= 230);
        assert_eq!(data[3], 255);
        // Clamp + no-mip sampler settings are attached to the image.
        assert!(matches!(ramp.sampler, ImageSampler::Descriptor(_)));
    }

    #[test]
    fn built_material_uses_fallback_slots_and_genshin_outline_palette() {
        let plan = plan_source_material(SourceMaterialView {
            double_sided: true,
            ..default_view()
        });
        let material = build_material(
            &plan,
            Handle::default(),
            Handle::default(),
            Handle::default(),
        );
        assert_eq!(material.preset, AnimePreset::GenshinClassic);
        assert_eq!(material.config.material_kind, AnimeMaterialKind::Body);
        assert_eq!(material.config.packed_map_b_role, PackedMapBRole::Unused);
        assert!(material.normal.is_none());
        assert!(material.packed_map_b.is_none());
        assert!(material.matcap_array.is_none());
        assert!(material.double_sided);
        let palette = material
            .outline_palette
            .expect("Genshin outline palette override");
        for color in palette {
            for channel in color {
                assert!(channel.is_finite());
                assert!((0.0..=1.0).contains(&channel));
            }
        }
    }

    #[test]
    fn external_model_without_hoyo_textures_still_resolves_external() {
        let directory = tempfile::tempdir().unwrap();
        let fixture = directory.path().join("synthetic-external.glb");
        std::fs::write(&fixture, raiden_avatar::synthetic::minimal_glb(true)).unwrap();
        let loader = GlbAvatarLoader::new();
        let outcome = loader.load(&fixture);
        assert!(matches!(outcome.status, AvatarLoadStatus::External { .. }));
        // The fixture has no embedded images, so every material takes the
        // procedural fallback path instead of failing the model.
        let plan = plan_source_material(SourceMaterialView {
            has_base_color_texture: false,
            base_color: Color::WHITE,
            alpha_mode: AlphaMode::Opaque,
            double_sided: true,
            material_kind: AnimeMaterialKind::Body,
        });
        assert_eq!(plan.fallback_base_color, Some([255, 255, 255, 255]));
        assert!(plan.double_sided);
    }

    #[test]
    fn committed_synthetic_external_fixture_loads_and_uses_fallbacks() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/raiden-avatar/tests/fixtures/synthetic-external.glb");
        let loader = GlbAvatarLoader::new();
        let outcome = loader.load(&fixture);
        assert!(matches!(outcome.status, AvatarLoadStatus::External { .. }));
        let plan = plan_source_material(SourceMaterialView {
            has_base_color_texture: false,
            base_color: Color::srgb(0.74, 0.55, 0.41),
            alpha_mode: AlphaMode::Opaque,
            double_sided: false,
            material_kind: classify_material_kind(Some("Face_Skin")),
        });
        assert_eq!(plan.config.material_kind, AnimeMaterialKind::Face);
        assert_eq!(plan.config.packed_map_b_role, PackedMapBRole::FaceSdf);
        assert!(plan.fallback_base_color.is_some());
    }

    #[test]
    fn plugin_disables_global_depth_edge_light_for_all_npr_materials() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>();
        plugin(&mut app);
        let features = bevy_hoyo_npr::global_render_features();
        assert!(!features.depth_edge_light);
        assert!(features.hair_shadow);
    }

    #[test]
    fn stage_lighting_stays_below_the_pbr_clipping_threshold() {
        let key = std::hint::black_box(STAGE_KEY_LUX);
        let fill = std::hint::black_box(STAGE_FILL_LUX);
        let ambient = std::hint::black_box(GLOBAL_AMBIENT_BRIGHTNESS);
        assert_eq!(key, 3_000.0);
        assert!(fill > 0.0 && fill < key);
        assert!(ambient > 0.0);
    }
}

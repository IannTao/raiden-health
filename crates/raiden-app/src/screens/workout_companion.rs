//! 3D rhythm companion window rendering for the live workout screen (#27).
//!
//! The screen owns a small UI card; this module puts a second `Camera3d` on
//! top of exactly that card's rectangle (a camera viewport), plays the built-in
//! or selected avatar at the exercise's suggested tempo, and switches the
//! camera off when the user closes the window, pauses the set or the
//! performance guard gives it up.
//!
//! The decision logic lives in [`crate::companion`]. This module only reads
//! `CompanionRuntime`, `WorkoutState` and Bevy frame time; it never counts,
//! advances sets or writes history.

use std::path::PathBuf;

use bevy::asset::LoadState;
use bevy::camera::Viewport;
use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::gltf::GltfAssetLabel;
use bevy::prelude::*;
use bevy::world_serialization::{WorldAsset, WorldAssetRoot};
use bevy_hoyo_npr::{AnimeCameraPreset, AnimeQualityPreset};
use raiden_avatar::springbone::SpringChainSpec;
use raiden_avatar::{AvatarLoadOutcome, AvatarLoadStatus, AvatarLoader};

use crate::avatar::npr::{STAGE_FILL_LUX, STAGE_KEY_LUX};
use crate::avatar::pose::ProceduralPoseTrack;
use crate::avatar::rig::AvatarRig;
use crate::avatar::{
    AvatarChoice, AvatarState, FpsMeter, SpringBoneMetrics, fallback_notice, resolve_current_avatar,
};
use crate::companion::{CompanionClose, CompanionRuntime};
use crate::custom_exercises::CustomExercises;
use crate::pose::PoseRuntime;
use crate::screens::Screen;
use crate::session::{AppSession, SaveStatus, SessionStoreResource, persist};
use crate::workout::WorkoutState;
use crate::workout_layout::{self as layout, CompanionSize, CompanionSizeMode};
use crate::{theme, ui};

/// Camera that renders only inside the companion card.
#[derive(Component)]
pub struct CompanionCamera;

/// Marker for the companion stage roots (lights and floor).
#[derive(Component)]
pub(crate) struct CompanionStage;

/// Companion floor slab thickness and centre height.
const COMPANION_FLOOR_THICKNESS: f32 = 0.04;
const COMPANION_FLOOR_CENTER_Y: f32 = -0.06;
/// Top face of the companion floor slab.
pub(crate) const COMPANION_FLOOR_TOP_Y: f32 =
    COMPANION_FLOOR_CENTER_Y + COMPANION_FLOOR_THICKNESS / 2.0;
/// Companion pad height and centre height.
const COMPANION_PAD_HEIGHT: f32 = 0.02;
const COMPANION_PAD_CENTER_Y: f32 = 0.0;
/// Top face of the companion pad where the character stands.
pub(crate) const COMPANION_PAD_TOP_Y: f32 = COMPANION_PAD_CENTER_Y + COMPANION_PAD_HEIGHT / 2.0;
const _: () = assert!(COMPANION_PAD_TOP_Y >= COMPANION_FLOOR_TOP_Y);

/// The avatar scene root of the companion.
#[derive(Component)]
struct CompanionAvatarRoot;

/// UI node whose physical rectangle becomes the 3D viewport.
#[derive(Component)]
pub struct CompanionViewport;

/// Centered hint shown while the 3D window is off.
#[derive(Component)]
pub struct CompanionPlaceholder;

/// Tempo / closed-reason line under the viewport.
#[derive(Component)]
pub struct CompanionStatusText;

/// Toggle button label.
#[derive(Component)]
pub struct CompanionToggleLabel;

/// Companion size toggle label (standard / enlarged).
#[derive(Component)]
pub struct CompanionSizeButtonLabel;

/// The card that hosts the 3D viewport; its `min_height` is updated by the
/// responsive workout layout.
#[derive(Component)]
pub struct CompanionCard;

/// The one-time "closed for performance" notice.
#[derive(Component)]
pub struct CompanionNoticeText;

/// Skeleton + arm policy of the companion avatar.
#[derive(Resource, Debug, Default)]
struct CompanionAvatar {
    skeleton: Option<raiden_avatar::SkeletonProfile>,
    spring_chains: Vec<SpringChainSpec>,
    loaded: bool,
    /// Persisted path that produced the current scene (`None` = built-in).
    selected: Option<PathBuf>,
    external: bool,
    name: String,
    handle: Option<Handle<WorldAsset>>,
}

/// Latest avatar fallback explanation shown in the companion card.
#[derive(Resource, Debug, Default)]
struct CompanionAvatarNotice(Option<String>);

/// The companion's own rig bindings, kept apart from the demonstration rig.
#[derive(Resource, Debug, Default)]
pub struct CompanionRig(pub AvatarRig);

impl CompanionRig {
    fn reset(&mut self) {
        self.0.reset();
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<CompanionRuntime>()
        .init_resource::<CompanionRig>()
        .init_resource::<CompanionAvatar>()
        .init_resource::<CompanionAvatarNotice>()
        .init_resource::<CompanionSizeMode>()
        .add_systems(OnEnter(Screen::WorkoutPreview), spawn_companion_stage)
        .add_systems(OnExit(Screen::WorkoutPreview), teardown_companion)
        .add_systems(
            Update,
            (
                watch_companion_avatar,
                reload_companion_avatar,
                bind_companion_rig,
                prepare_companion,
                tick_companion,
                guard_companion,
                sync_camera_viewport,
                sync_companion_text,
                sync_companion_size_label,
            )
                .chain()
                .run_if(in_state(Screen::WorkoutPreview)),
        );
}

/// Creates the window state for a new training session (the workout screen is
/// re-entered for every set, so this is a no-op for sets 2..n). Called every
/// frame because the workout flow may start in the same frame as the screen
/// entry; `begin_session` is idempotent for the current session.
fn prepare_companion(
    session: Res<AppSession>,
    state: Res<WorkoutState>,
    custom: Res<CustomExercises>,
    mut runtime: ResMut<CompanionRuntime>,
) {
    runtime.begin_session(
        state.session_serial(),
        session.companion_window(),
        custom.tempo_seconds(state.exercise_id()),
    );
}

/// Preset for the companion viewport camera.
fn companion_camera_preset() -> AnimeCameraPreset {
    AnimeCameraPreset {
        enable_contact_shadows: false,
        // Depth edge light is globally disabled in `avatar::npr::plugin`;
        // keep the camera component semantically aligned with it.
        enable_depth_edge_light: false,
        ..Default::default()
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "companion stage setup needs Bevy mesh, asset, session and avatar resources"
)]
fn spawn_companion_stage(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    asset_server: Res<AssetServer>,
    mut session: ResMut<AppSession>,
    store: Res<SessionStoreResource>,
    mut save_status: ResMut<SaveStatus>,
    mut avatar_state: ResMut<AvatarState>,
    mut avatar: ResMut<CompanionAvatar>,
    mut notice: ResMut<CompanionAvatarNotice>,
    mut rig: ResMut<CompanionRig>,
    mut metrics: ResMut<SpringBoneMetrics>,
) {
    rig.reset();
    *metrics = SpringBoneMetrics::default();
    // A compact stage: two shadowless lights, a floor pad and a ring. Same
    // visual language as the demonstration, a fraction of the geometry.
    commands.spawn((
        DirectionalLight {
            illuminance: STAGE_KEY_LUX,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(2.5, 5.5, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
        CompanionStage,
        DespawnOnExit(Screen::WorkoutPreview),
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: STAGE_FILL_LUX,
            color: Color::srgb(0.66, 0.78, 1.0),
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(-3.0, 2.5, -2.5).looking_at(Vec3::ZERO, Vec3::Y),
        CompanionStage,
        DespawnOnExit(Screen::WorkoutPreview),
    ));

    let floor_material = materials.add(StandardMaterial {
        base_color: theme::BACKGROUND,
        perceptual_roughness: 0.95,
        ..default()
    });
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(6.0, COMPANION_FLOOR_THICKNESS, 6.0))),
        MeshMaterial3d(floor_material),
        Transform::from_xyz(0.0, COMPANION_FLOOR_CENTER_Y, 0.0),
        CompanionStage,
        DespawnOnExit(Screen::WorkoutPreview),
    ));
    let pad_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.10, 0.20, 0.16),
        perceptual_roughness: 0.8,
        ..default()
    });
    commands.spawn((
        Mesh3d(meshes.add(Cylinder::new(0.7, COMPANION_PAD_HEIGHT))),
        MeshMaterial3d(pad_material),
        Transform::from_xyz(0.0, COMPANION_PAD_CENTER_Y, 0.0),
        CompanionStage,
        DespawnOnExit(Screen::WorkoutPreview),
    ));

    // Inactive until the first viewport sync: the camera must never render
    // full-screen for a frame.
    commands.spawn((
        Camera3d::default(),
        Camera {
            order: 1,
            is_active: false,
            clear_color: ClearColorConfig::Custom(theme::BACKGROUND),
            ..default()
        },
        Msaa::Off,
        Tonemapping::Linear,
        DepthPrepass,
        NormalPrepass,
        companion_camera_preset(),
        AnimeQualityPreset::PcHigh,
        // Chest-height framing; the larger viewport shows the whole body with
        // room for the raised-arm exercises, and the multiplied viewport
        // resolution keeps the demonstration readable from 2–3 m away.
        Transform::from_xyz(0.0, 1.05, 3.0).looking_at(Vec3::new(0.0, 0.95, 0.0), Vec3::Y),
        CompanionCamera,
        DespawnOnExit(Screen::WorkoutPreview),
    ));

    *avatar = CompanionAvatar::default();
    *notice = CompanionAvatarNotice::default();
    spawn_companion_avatar(
        &mut commands,
        &asset_server,
        &mut session,
        &store,
        &mut save_status,
        &mut avatar_state,
        &mut avatar,
        &mut notice,
    );
}

/// Loads the persisted 「当前角色」 through the same resolver as the
/// demonstration, keeping its own scene root. A missing or corrupt local file
/// falls back to the built-in character, clears the persisted selection and
/// shows the Chinese reason in the card.
#[allow(
    clippy::too_many_arguments,
    reason = "companion spawn needs the Bevy resources for session, cache and scene root"
)]
fn spawn_companion_avatar(
    commands: &mut Commands,
    asset_server: &AssetServer,
    session: &mut AppSession,
    store: &SessionStoreResource,
    save_status: &mut SaveStatus,
    state: &mut AvatarState,
    avatar: &mut CompanionAvatar,
    notice: &mut CompanionAvatarNotice,
) {
    let (choice, outcome) = resolve_current_avatar(&state.loader, session);
    if let Some(fallback) = fallback_notice(&outcome) {
        warn!("{}", fallback.message);
        notice.0 = Some(fallback.message);
        if session.selected_avatar().is_some() {
            session.remember_avatar(None);
            persist(session, store, save_status);
        }
    } else {
        notice.0 = None;
    }
    avatar.selected = match choice {
        AvatarChoice::External(path) => Some(path),
        AvatarChoice::Builtin => None,
    };
    mount_companion_outcome(commands, asset_server, state, avatar, outcome);
}

/// Spawns one validated avatar outcome as the companion scene root.
fn mount_companion_outcome(
    commands: &mut Commands,
    asset_server: &AssetServer,
    state: &mut AvatarState,
    avatar: &mut CompanionAvatar,
    outcome: AvatarLoadOutcome,
) {
    let Some(cache) = state.cache.as_mut() else {
        warn!("无法创建本地角色缓存，伴练小窗暂不显示示范角色");
        avatar.loaded = false;
        return;
    };
    let file_name = match cache.write(outcome.avatar.bytes()) {
        Ok(name) => name,
        Err(error) => {
            warn!("无法写入伴练小窗角色缓存：{error}");
            avatar.loaded = false;
            return;
        }
    };
    let external = matches!(outcome.status, AvatarLoadStatus::External { .. });
    let root_y =
        crate::avatar::avatar_root_y(external, outcome.avatar.rest_min_y(), COMPANION_PAD_TOP_Y);
    let handle: Handle<WorldAsset> =
        asset_server.load(GltfAssetLabel::Scene(0).from_asset(file_name));
    commands.spawn((
        WorldAssetRoot(handle.clone()),
        Transform::from_xyz(0.0, root_y, 0.0),
        Visibility::default(),
        CompanionAvatarRoot,
        DespawnOnExit(Screen::WorkoutPreview),
    ));
    avatar.skeleton = Some(outcome.avatar.skeleton().clone());
    avatar.spring_chains = outcome.avatar.spring_chains().to_vec();
    avatar.external = external;
    avatar.name = match &outcome.status {
        AvatarLoadStatus::External { name } => name.clone(),
        AvatarLoadStatus::Fallback { requested, .. } => requested
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "本地角色".to_string()),
        AvatarLoadStatus::Builtin => "内置占位角色".to_string(),
    };
    avatar.handle = Some(handle);
    avatar.loaded = true;
}

/// Reloads the companion scene if the persisted 「当前角色」 changes while the
/// workout screen stays open, so a switch takes effect immediately.
#[allow(
    clippy::too_many_arguments,
    reason = "reload needs the same session, cache, notice and scene-root resources as spawn"
)]
fn reload_companion_avatar(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut session: ResMut<AppSession>,
    store: Res<SessionStoreResource>,
    mut save_status: ResMut<SaveStatus>,
    mut state: ResMut<AvatarState>,
    mut avatar: ResMut<CompanionAvatar>,
    mut notice: ResMut<CompanionAvatarNotice>,
    mut rig: ResMut<CompanionRig>,
    mut metrics: ResMut<SpringBoneMetrics>,
    roots: Query<Entity, With<CompanionAvatarRoot>>,
) {
    if !session.is_changed() || avatar.selected == session.selected_avatar() {
        return;
    }
    for entity in &roots {
        commands.entity(entity).despawn();
    }
    rig.reset();
    *metrics = SpringBoneMetrics::default();
    *avatar = CompanionAvatar::default();
    spawn_companion_avatar(
        &mut commands,
        &asset_server,
        &mut session,
        &store,
        &mut save_status,
        &mut state,
        &mut avatar,
        &mut notice,
    );
}

/// Watches the companion's own glTF load. If Bevy still rejects an external
/// file after our validation, fall back to the built-in character with a
/// Chinese notice instead of leaving the card empty.
#[allow(
    clippy::too_many_arguments,
    reason = "load failure handling needs session persistence and the companion scene resources"
)]
fn watch_companion_avatar(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut session: ResMut<AppSession>,
    store: Res<SessionStoreResource>,
    mut save_status: ResMut<SaveStatus>,
    mut state: ResMut<AvatarState>,
    mut avatar: ResMut<CompanionAvatar>,
    mut notice: ResMut<CompanionAvatarNotice>,
    mut rig: ResMut<CompanionRig>,
    mut metrics: ResMut<SpringBoneMetrics>,
    roots: Query<Entity, With<CompanionAvatarRoot>>,
) {
    let Some(handle) = avatar.handle.clone() else {
        return;
    };
    let Some(LoadState::Failed(error)) = asset_server.get_load_state(handle.id()) else {
        return;
    };
    if !avatar.external {
        error!("内置示范角色加载失败：{error}");
        return;
    }
    let message = format!(
        "Bevy 无法解析「{}」（{error}），已自动回退到内置示范角色。",
        avatar.name
    );
    warn!("{message}");
    if session.selected_avatar().is_some() {
        session.remember_avatar(None);
        persist(&session, &store, &mut save_status);
    }
    for entity in &roots {
        commands.entity(entity).despawn();
    }
    rig.reset();
    *metrics = SpringBoneMetrics::default();
    *avatar = CompanionAvatar::default();
    notice.0 = Some(message);
    let outcome = state.loader.load_builtin();
    mount_companion_outcome(
        &mut commands,
        &asset_server,
        &mut state,
        &mut avatar,
        outcome,
    );
}

fn teardown_companion(
    mut rig: ResMut<CompanionRig>,
    mut avatar: ResMut<CompanionAvatar>,
    mut notice: ResMut<CompanionAvatarNotice>,
    mut runtime: ResMut<CompanionRuntime>,
    mut metrics: ResMut<SpringBoneMetrics>,
) {
    rig.reset();
    *avatar = CompanionAvatar::default();
    *notice = CompanionAvatarNotice::default();
    *metrics = SpringBoneMetrics::default();
    runtime.reset_guard_accumulator();
}

fn bind_companion_rig(
    avatar: Res<CompanionAvatar>,
    mut rig: ResMut<CompanionRig>,
    names: Query<(Entity, Option<&Name>, &Transform, Option<&ChildOf>)>,
) {
    let Some(skeleton) = &avatar.skeleton else {
        return;
    };
    if rig.0.is_complete() {
        return;
    }
    if rig.0.bind(skeleton, &avatar.spring_chains, &names) > 0 && rig.0.is_complete() {
        if rig.0.spring_chain_count() > 0 {
            info!(
                "伴练小窗角色骨骼已就绪：已绑定 {} 个关节，识别 {} 条次级弹簧链（{} 关节）",
                rig.0.bound_count(),
                rig.0.spring_chain_count(),
                rig.0.spring_joint_count()
            );
        } else {
            info!(
                "伴练小窗角色骨骼已就绪：已绑定 {} 个关节",
                rig.0.bound_count()
            );
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "Bevy companion tick reads pose/custom/time resources plus the companion rig"
)]
fn tick_companion(
    time: Res<Time>,
    state: Res<WorkoutState>,
    custom: Res<CustomExercises>,
    avatar: Res<CompanionAvatar>,
    mut rig: ResMut<CompanionRig>,
    mut runtime: ResMut<CompanionRuntime>,
    mut metrics: ResMut<SpringBoneMetrics>,
    mut transforms: Query<&mut Transform>,
) {
    let paused = state.is_paused();
    if !paused {
        runtime.tick_tempo(time.delta());
    }
    if runtime.window().enabled()
        && !paused
        && state.stage_is_active()
        && avatar.loaded
        && rig.0.bound_count() > 0
    {
        let tempo = runtime.window().tempo();
        let exercise = state.exercise_id();
        if let Some(clip_track) = custom.clip_track(exercise) {
            // Keep the companion's one-beat-per-cycle clock aligned with the
            // clip's own cycle length even if the metadata tempo is rounded.
            let rate = if clip_track.cycle_seconds() > f32::EPSILON {
                clip_track.cycle_seconds() / tempo.cycle_seconds().max(f32::EPSILON)
            } else {
                1.0
            };
            let track = clip_track.with_playback_rate(rate);
            rig.0.animate_track(
                &track,
                tempo.phase_seconds(),
                time.delta_secs(),
                true,
                &mut transforms,
            );
        } else {
            let track = ProceduralPoseTrack::with_cycle_seconds(exercise, tempo.cycle_seconds());
            rig.0.animate_track(
                &track,
                tempo.phase_seconds(),
                time.delta_secs(),
                true,
                &mut transforms,
            );
        }
        metrics.record(
            rig.0.last_spring_update_ms(),
            rig.0.spring_chain_count(),
            rig.0.spring_joint_count(),
        );
    }
}

/// Feeds the render / inference rates into the guard. A trigger closes the
/// window once; the one-time notice is rendered by `sync_companion_text`.
fn guard_companion(
    time: Res<Time>,
    fps: Res<FpsMeter>,
    pose: Res<PoseRuntime>,
    state: Res<WorkoutState>,
    mut runtime: ResMut<CompanionRuntime>,
) {
    if state.is_paused() {
        runtime.reset_guard_accumulator();
        return;
    }
    let status = pose.status();
    let inference = status.can_analyse().then_some(status.inference_fps);
    if runtime.observe_performance(time.delta(), fps.frames_per_second() as f32, inference) {
        info!("连续 3 秒低于性能下限：已自动关闭伴练小窗，计数与训练流继续");
    }
}

#[allow(
    clippy::type_complexity,
    reason = "Bevy 系统的 Query 参数天生复杂，拆类型别名反而更难读"
)]
fn sync_camera_viewport(
    runtime: Res<CompanionRuntime>,
    state: Res<WorkoutState>,
    viewports: Query<(&ComputedNode, &UiGlobalTransform), With<CompanionViewport>>,
    windows: Query<&Window>,
    mut cameras: Query<&mut Camera, With<CompanionCamera>>,
) {
    let visible = runtime.window().enabled() && !state.is_paused() && state.stage_is_active();
    let rect = viewports.iter().next().map(|(node, transform)| {
        let size = node.size().as_uvec2().max(UVec2::ONE);
        let center = transform.translation;
        let min = (center - size.as_vec2() * 0.5).max(Vec2::ZERO).as_uvec2();
        (min, size)
    });
    for mut camera in &mut cameras {
        let Some((min, size)) = rect.filter(|_| visible) else {
            camera.is_active = false;
            continue;
        };
        let mut viewport = Viewport {
            physical_position: min,
            physical_size: size,
            depth: 0.0..1.0,
        };
        if let Some(window) = windows.iter().next() {
            viewport.clamp_to_size(window.physical_size());
        }
        camera.viewport = Some(viewport);
        camera.is_active = true;
    }
}

#[allow(
    clippy::type_complexity,
    reason = "Bevy 系统的 Query/ParamSet 参数天生复杂，拆类型别名反而更难读"
)]
fn sync_companion_text(
    runtime: Res<CompanionRuntime>,
    state: Res<WorkoutState>,
    avatar_notice: Res<CompanionAvatarNotice>,
    mut texts: ParamSet<(
        Query<(&mut Text, &mut Node), With<CompanionPlaceholder>>,
        Query<&mut Text, With<CompanionStatusText>>,
        Query<&mut Text, With<CompanionToggleLabel>>,
        Query<(&mut Text, &mut TextColor, &mut Node), With<CompanionNoticeText>>,
    )>,
) {
    let window = runtime.window();
    let paused = state.is_paused();
    let placeholder = if window.enabled() {
        if paused { "训练已暂停" } else { "" }
    } else {
        "伴练小窗已关闭"
    };
    for (mut text, mut node) in &mut texts.p0() {
        if text.as_str() != placeholder {
            **text = placeholder.to_string();
        }
        node.display = if placeholder.is_empty() {
            Display::None
        } else {
            Display::Flex
        };
    }

    let status = if window.enabled() {
        format!(
            "建议节奏 {:.0} 秒 / 次 · 已完成 {} 拍",
            window.tempo().cycle_seconds(),
            window.tempo().beats()
        )
    } else if window.close_reason() == Some(CompanionClose::Performance) {
        "小窗已为流畅度让路，计数照常".to_string()
    } else {
        "小窗已关闭，计数与训练流照常".to_string()
    };
    for mut text in &mut texts.p1() {
        if text.as_str() != status {
            **text = status.clone();
        }
    }

    let label = if window.enabled() {
        "关闭小窗"
    } else {
        "开启小窗"
    };
    for mut text in &mut texts.p2() {
        if text.as_str() != label {
            **text = label.to_string();
        }
    }

    let notice = avatar_notice
        .0
        .as_deref()
        .or_else(|| window.notice())
        .unwrap_or("");
    for (mut text, mut color, mut node) in &mut texts.p3() {
        if text.as_str() != notice {
            **text = notice.to_string();
        }
        color.0 = if notice.is_empty() {
            theme::TEXT_FAINT
        } else {
            theme::WARNING
        };
        node.display = if notice.is_empty() {
            Display::None
        } else {
            Display::Flex
        };
    }
}

/// Updates the size toggle label from the shared companion size mode.
fn sync_companion_size_label(
    mode: Res<CompanionSizeMode>,
    mut labels: Query<&mut Text, With<CompanionSizeButtonLabel>>,
) {
    let label = match mode.0 {
        CompanionSize::Standard => "放大伴练",
        CompanionSize::Expanded => "还原尺寸",
    };
    for mut text in &mut labels {
        if text.as_str() != label {
            **text = label.to_string();
        }
    }
}

/// The bordered card that hosts the 3D viewport and the controls, reused by
/// the workout layout so the render side and the UI side agree on the
/// rectangle. The viewport fills almost the whole card so the default window
/// is much larger than the compact pre-#85 card; the responsive layout system
/// raises `min_height` when the user switches to the enlarged mode.
pub fn companion_card() -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_grow: 1.0,
            min_height: px(layout::companion_card_min_height(CompanionSize::Standard)),
            flex_direction: FlexDirection::Column,
            row_gap: px(6),
            padding: UiRect::all(px(6)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(20)),
            ..default()
        },
        BackgroundColor(theme::SURFACE),
        BorderColor::all(theme::SURFACE_BORDER),
        CompanionCard,
        children![
            (
                Node {
                    width: percent(100),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: px(8),
                    flex_wrap: FlexWrap::Wrap,
                    ..default()
                },
                children![
                    ui::text(
                        "3D 节奏伴练",
                        layout::COMPANION_TITLE_FONT,
                        theme::TEXT_PRIMARY,
                    ),
                    (
                        Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: px(8),
                            ..default()
                        },
                        children![companion_size_button(), companion_toggle_button()],
                    ),
                ],
            ),
            (
                Node {
                    width: percent(100),
                    flex_grow: 1.0,
                    min_height: px(layout::COMPANION_MIN_VIEWPORT_HEIGHT),
                    position_type: PositionType::Relative,
                    padding: UiRect::all(px(4)),
                    border_radius: BorderRadius::all(px(14)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.02, 0.025, 0.03)),
                children![
                    (
                        Node {
                            width: percent(100),
                            height: percent(100),
                            ..default()
                        },
                        CompanionViewport
                    ),
                    (
                        Node {
                            position_type: PositionType::Absolute,
                            left: px(0),
                            top: px(0),
                            width: percent(100),
                            height: percent(100),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        children![(
                            ui::text(
                                "伴练小窗已关闭",
                                layout::COMPANION_PLACEHOLDER_FONT,
                                theme::TEXT_MUTED,
                            ),
                            CompanionPlaceholder,
                        )],
                    ),
                ],
            ),
            (
                ui::text("", layout::COMPANION_STATUS_FONT, theme::TEXT_MUTED),
                CompanionStatusText,
            ),
            (
                ui::paragraph("", layout::COMPANION_NOTICE_FONT, theme::WARNING),
                CompanionNoticeText,
            ),
        ],
    )
}

fn companion_size_button() -> impl Bundle {
    (
        ui::button_marked_sized_padding(
            "放大伴练",
            layout::COMPANION_CONTROL_FONT,
            ui::ButtonPalette::secondary(),
            px(layout::COMPANION_CONTROL_WIDTH),
            layout::COMPANION_CONTROL_HEIGHT,
            10.0,
            CompanionSizeButtonLabel,
        ),
        bevy::ui_widgets::observe(
            |_: On<bevy::picking::events::PointerClick>, mut mode: ResMut<CompanionSizeMode>| {
                mode.0 = mode.0.toggled();
                info!("伴练窗口尺寸已切换：{:?}", mode.0);
            },
        ),
    )
}

fn companion_toggle_button() -> impl Bundle {
    (
        ui::button_marked_sized_padding(
            "关闭小窗",
            layout::COMPANION_CONTROL_FONT,
            ui::ButtonPalette::secondary(),
            px(layout::COMPANION_CONTROL_WIDTH),
            layout::COMPANION_CONTROL_HEIGHT,
            10.0,
            CompanionToggleLabel,
        ),
        bevy::ui_widgets::observe(
            |_: On<bevy::picking::events::PointerClick>, mut runtime: ResMut<CompanionRuntime>| {
                runtime.toggle();
            },
        ),
    )
}

#[cfg(test)]
mod tests {
    use crate::companion::COMPANION_CLOSED_NOTICE;

    use super::{COMPANION_FLOOR_TOP_Y, COMPANION_PAD_TOP_Y};

    #[test]
    fn companion_camera_preset_keeps_depth_edge_light_disabled() {
        assert!(!super::companion_camera_preset().enable_depth_edge_light);
    }

    #[test]
    fn external_avatars_stand_on_the_companion_pad_not_in_the_floor() {
        assert!((COMPANION_FLOOR_TOP_Y + 0.04).abs() < 1e-6);
        assert!((COMPANION_PAD_TOP_Y - 0.01).abs() < 1e-6);
        for rest_min_y in [-0.0294_f32, 0.0047] {
            let root_y = crate::avatar::avatar_root_y(true, rest_min_y, COMPANION_PAD_TOP_Y);
            let sole_y = root_y + rest_min_y;
            assert!((sole_y - COMPANION_PAD_TOP_Y).abs() < 1e-5);
            assert!(sole_y > COMPANION_FLOOR_TOP_Y);
        }
        assert_eq!(
            crate::avatar::avatar_root_y(false, -0.0294, COMPANION_PAD_TOP_Y),
            crate::avatar::PLACEHOLDER_ROOT_Y
        );
    }

    #[test]
    fn the_companion_copy_stays_gentle_and_non_medical() {
        let copy = [
            "3D 节奏伴练",
            "放大伴练",
            "还原尺寸",
            "关闭小窗",
            "开启小窗",
            "伴练小窗已关闭",
            "训练已暂停",
            "小窗已关闭，计数与训练流照常",
            COMPANION_CLOSED_NOTICE,
        ];
        for line in copy {
            for banned in ["标准", "错误", "不达标", "医疗", "诊断", "治疗"] {
                assert!(
                    !line.contains(banned),
                    "visible copy contains absolute/medical wording {banned}: {line}"
                );
            }
            assert!(!line.trim().is_empty());
        }
    }
}

//! Live 3D character preview inside 「应用设置 → 示范角色」 (#83).
//!
//! The preview reuses the same real character pipeline as the opening
//! demonstration and workout companion: the validated avatar bytes go through
//! the per-run asset cache, `WorldAssetRoot` loads the scene, `bevy_hoyo_npr`
//! adapts materials + outlines, and [`AvatarRig`] drives the procedural
//! animation. It keeps its own camera, stage, rig, clock and cache marker so
//! none of the other 3D stages can cross-talk with it.
//!
//! The render side is a dedicated viewport camera placed over the preview
//! card (same approach as the rhythm companion). The pure lifecycle, fallback
//! and viewport-clipping rules live in plain functions so the settings-preview
//! state machine is covered without a window or GPU.

use bevy::asset::LoadState;
use bevy::camera::Viewport;
use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::gltf::GltfAssetLabel;
use bevy::prelude::*;
use bevy::world_serialization::{WorldAsset, WorldAssetRoot};
use bevy_hoyo_npr::{AnimeCameraPreset, AnimeQualityPreset};
use raiden_avatar::{
    AvatarLoadOutcome, AvatarLoadStatus, AvatarLoader, GlbAvatarLoader, SkeletonProfile,
};
use raiden_exercise::ExerciseId;

use crate::avatar::npr::{STAGE_FILL_LUX, STAGE_KEY_LUX};
use crate::avatar::pose::{CanonicalPose, PoseTrack, ProceduralPoseTrack};
use crate::avatar::rig::AvatarRig;
use crate::avatar::{
    AvatarChoice, AvatarState, Notice, NoticeKind, avatar_choice_for, avatar_root_y,
    fallback_notice, resolve_current_avatar,
};
use crate::screens::{Screen, SettingsSection};
use crate::scroll::{SCROLLBAR_INSET, SCROLLBAR_WIDTH};
use crate::session::{AppSession, SaveStatus, SessionStoreResource, persist, same_avatar_path};
use crate::theme;

/// Title on the preview card itself.
pub const PREVIEW_TITLE: &str = "角色外观与动作";
/// One-line explanation under the title.
pub const PREVIEW_HINT: &str = "预览直接复用开场示范与跟练的真实 3D 角色管线；切换角色后立即刷新。";
/// Toggle button label while the action loop is running.
pub const PREVIEW_LABEL_TO_REST: &str = "切换为待机";
/// Toggle button label while the rest pose is shown.
pub const PREVIEW_LABEL_TO_MOTION: &str = "切换为示范动作";
/// Status while the avatar scene is being loaded.
pub const PREVIEW_LOADING: &str = "正在加载预览角色…";
/// Placeholder before the viewport is first laid out.
pub const PREVIEW_PLACEHOLDER_PREPARING: &str = "正在准备 3D 预览…";
/// Placeholder while the card is scrolled partially outside the viewport.
pub const PREVIEW_PLACEHOLDER_PAUSED: &str = "预览已暂停，滚动回完整可见区域后继续";
/// Status line for the bundled placeholder.
pub const PREVIEW_STATUS_BUILTIN: &str = "当前预览：内置 CC0 默认角色";
/// Status line before any role is mounted.
pub const PREVIEW_STATUS_IDLE: &str = "3D 预览会在「示范角色」分栏中显示。";
/// Notice when the per-run cache cannot be created.
pub const PREVIEW_CACHE_MISSING: &str = "无法创建本地角色缓存，当前无法显示预览角色。";
/// Notice when the cache directory rejects a write.
pub const PREVIEW_CACHE_WRITE_FAILED: &str = "无法把预览角色写入本地缓存，请检查磁盘权限后重试。";
/// Notice when even the bundled character cannot be loaded by Bevy.
pub const PREVIEW_BUILTIN_FAILED: &str = "内置示范角色加载失败，请稍后重新进入预览。";

/// Length of one preview action repetition.
pub const PREVIEW_CYCLE_SECONDS: f32 = 4.0;

const PREVIEW_BACKGROUND: Color = Color::srgb(0.02, 0.025, 0.03);

/// Preview floor slab thickness and centre height.
const PREVIEW_FLOOR_THICKNESS: f32 = 0.04;
const PREVIEW_FLOOR_CENTER_Y: f32 = -0.06;
/// Top face of the preview floor slab.
pub(crate) const PREVIEW_FLOOR_TOP_Y: f32 = PREVIEW_FLOOR_CENTER_Y + PREVIEW_FLOOR_THICKNESS / 2.0;
/// Preview pad height and centre height.
const PREVIEW_PAD_HEIGHT: f32 = 0.02;
const PREVIEW_PAD_CENTER_Y: f32 = 0.0;
/// Top face of the preview pad where the character stands.
pub(crate) const PREVIEW_PAD_TOP_Y: f32 = PREVIEW_PAD_CENTER_Y + PREVIEW_PAD_HEIGHT / 2.0;
const _: () = assert!(PREVIEW_PAD_TOP_Y >= PREVIEW_FLOOR_TOP_Y);

/// Which animation the preview currently shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreviewAction {
    /// Gentle looping demonstration movement (default).
    #[default]
    Motion,
    /// Static rest pose so the silhouette and outfit are easy to inspect.
    Rest,
}

impl PreviewAction {
    /// Flips between motion and rest.
    pub const fn toggled(self) -> Self {
        match self {
            Self::Motion => Self::Rest,
            Self::Rest => Self::Motion,
        }
    }

    /// Label of the button that switches to the other mode.
    pub const fn toggle_label(self) -> &'static str {
        match self {
            Self::Motion => PREVIEW_LABEL_TO_REST,
            Self::Rest => PREVIEW_LABEL_TO_MOTION,
        }
    }
}

/// UI node whose rectangle becomes the preview camera viewport.
#[derive(Component)]
pub struct AvatarPreviewViewport;

/// Placeholder shown while the 3D viewport is not rendering.
#[derive(Component)]
pub struct AvatarPreviewPlaceholder;

/// Status line under the viewport.
#[derive(Component)]
pub struct AvatarPreviewStatusText;

/// Chinese failure/fallback explanation under the viewport.
#[derive(Component)]
pub struct AvatarPreviewNoticeText;

/// Toggle button label marker.
#[derive(Component)]
pub struct AvatarPreviewToggleLabel;

/// Camera that renders only inside the preview card.
#[derive(Component)]
pub struct AvatarPreviewCamera;

/// Every top-level entity owned by the preview (camera, lights, prop meshes,
/// avatar scene root) so teardown can release all of them.
#[derive(Component)]
pub struct AvatarPreviewEntity;

/// Marker for preview floor / pad meshes that keep their PBR materials and
/// must not be converted by the NPR adapter.
#[derive(Component)]
pub struct AvatarPreviewStage;

/// The avatar glTF scene root spawned for the preview.
#[derive(Component)]
pub struct AvatarPreviewAvatarRoot;

/// What the runtime should do next for the preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewStep {
    /// Nothing changed: keep the current state.
    Idle,
    /// The preview is outside its active context (other tab or screen):
    /// release camera, stage and avatar scene.
    Teardown,
    /// Activate the preview and mount `choice`.
    Mount(AvatarChoice),
    /// Preview stays active but the selected role changed: replace the scene.
    Replace(AvatarChoice),
}

/// Runtime state of the settings-page preview.
#[derive(Resource, Debug)]
pub struct AvatarPreviewState {
    /// Whether the preview stage and camera are mounted for the Avatar tab.
    pub active: bool,
    /// The playable role currently mounted (or being loaded).
    pub mounted: Option<AvatarChoice>,
    /// Whether the glTF scene is still loading.
    pub loading: bool,
    /// Whether the viewport rectangle is fully visible inside the scroll
    /// region and the camera is currently rendering.
    pub visible: bool,
    /// Motion vs rest pose.
    pub action: PreviewAction,
    /// Elapsed animation phase in seconds for the motion loop.
    pub phase: f32,
    /// Chinese warning/fallback explanation for the preview.
    pub notice: Option<Notice>,
    external: bool,
    name: String,
    skeleton: Option<SkeletonProfile>,
    handle: Option<Handle<WorldAsset>>,
    root: Option<Entity>,
    cache_file: Option<String>,
}

impl Default for AvatarPreviewState {
    fn default() -> Self {
        Self {
            active: false,
            mounted: None,
            loading: false,
            visible: false,
            action: PreviewAction::default(),
            phase: 0.0,
            notice: None,
            external: false,
            name: "内置占位角色".to_string(),
            skeleton: None,
            handle: None,
            root: None,
            cache_file: None,
        }
    }
}

impl AvatarPreviewState {
    /// Pure lifecycle decision for one frame of the settings context.
    ///
    /// Keeping this free of Bevy lets tests cover tab switches, page exits,
    /// built-in ↔ external reloads and failed-file fallback without a window.
    pub fn plan(&self, context_active: bool, selected: &AvatarChoice) -> PreviewStep {
        if !context_active {
            if self.active || self.mounted.is_some() {
                PreviewStep::Teardown
            } else {
                PreviewStep::Idle
            }
        } else if !self.active {
            PreviewStep::Mount(selected.clone())
        } else if self
            .mounted
            .as_ref()
            .is_some_and(|mounted| same_choice(mounted, selected))
        {
            PreviewStep::Idle
        } else {
            PreviewStep::Replace(selected.clone())
        }
    }

    /// Flips motion / rest and restarts the action loop when returning to
    /// motion.
    pub fn toggle_action(&mut self) {
        self.action = self.action.toggled();
        if self.action == PreviewAction::Motion {
            self.phase = 0.0;
        }
    }

    /// Clears every runtime field owned by the 3D stage while preserving the
    /// user's motion/rest choice.
    pub fn reset_runtime(&mut self) {
        self.active = false;
        self.mounted = None;
        self.loading = false;
        self.visible = false;
        self.notice = None;
        self.external = false;
        self.name = "内置占位角色".to_string();
        self.skeleton = None;
        self.handle = None;
        self.root = None;
        self.cache_file = None;
        self.phase = 0.0;
    }
}

/// Own rig for the preview so it never shares bindings with the opening
/// demonstration, exercise detail or workout companion.
#[derive(Resource, Debug, Default)]
pub struct AvatarPreviewRig(pub AvatarRig);

impl AvatarPreviewRig {
    fn reset(&mut self) {
        self.0.reset();
    }
}

/// Result of resolving the persisted 「当前角色」 for the preview.
#[derive(Debug, Clone)]
pub struct PreviewLoadPlan {
    /// The playable role after validation/fallback.
    pub mounted: AvatarChoice,
    /// Validated avatar bytes and fallback status.
    pub outcome: AvatarLoadOutcome,
    /// Chinese reason when an external file was rejected or failed to load.
    pub notice: Option<Notice>,
    /// Whether the persisted path should be cleared to match the playable
    /// fallback role, exactly like the demonstration/companion stages.
    pub clear_persisted: bool,
}

/// Resolves the persisted current role with the same rules every 3D stage
/// uses, including a Chinese fallback reason when the file is unusable.
pub fn plan_preview_load(loader: &GlbAvatarLoader, session: &AppSession) -> PreviewLoadPlan {
    let (mounted, outcome) = resolve_current_avatar(loader, session);
    let notice = fallback_notice(&outcome);
    let clear_persisted = notice.is_some() && session.selected_avatar().is_some();
    PreviewLoadPlan {
        mounted,
        outcome,
        notice,
        clear_persisted,
    }
}

fn same_choice(left: &AvatarChoice, right: &AvatarChoice) -> bool {
    match (left, right) {
        (AvatarChoice::Builtin, AvatarChoice::Builtin) => true,
        (AvatarChoice::External(a), AvatarChoice::External(b)) => {
            same_avatar_path(&a.display().to_string(), &b.display().to_string())
        }
        _ => false,
    }
}

/// Computes the physical viewport of the preview camera.
///
/// Returns `None` when the preview card is clipped by its scroll region or
/// would overlap the fixed scrollbar gutter. Hiding the viewport in that case
/// keeps the 3D rectangle from floating over unrelated UI while scrolling, and
/// also guarantees the separate 3D camera never draws over the scrollbar.
pub fn preview_viewport_rect(
    preview_size: Vec2,
    preview_center: Vec2,
    region_size: Vec2,
    region_center: Vec2,
    window_size: UVec2,
    right_gutter: f32,
) -> Option<(UVec2, UVec2)> {
    let values = [
        preview_size.x,
        preview_size.y,
        preview_center.x,
        preview_center.y,
        region_size.x,
        region_size.y,
        region_center.x,
        region_center.y,
        right_gutter,
    ];
    if values.iter().any(|value| !value.is_finite())
        || preview_size.x <= 0.0
        || preview_size.y <= 0.0
        || region_size.x <= 0.0
        || region_size.y <= 0.0
        || window_size.x == 0
        || window_size.y == 0
    {
        return None;
    }
    let tolerance = 1.0;
    let preview_min = preview_center - preview_size * 0.5;
    let preview_max = preview_center + preview_size * 0.5;
    let region_min = region_center - region_size * 0.5;
    let region_max = region_center + region_size * 0.5 - Vec2::new(right_gutter.max(0.0), 0.0);
    let window_max = window_size.as_vec2();
    if preview_min.x + tolerance < region_min.x
        || preview_min.y + tolerance < region_min.y
        || preview_max.x > region_max.x + tolerance
        || preview_max.y > region_max.y + tolerance
    {
        return None;
    }
    if preview_min.x + tolerance < 0.0
        || preview_min.y + tolerance < 0.0
        || preview_max.x > window_max.x + tolerance
        || preview_max.y > window_max.y + tolerance
    {
        return None;
    }
    let min = preview_min.max(Vec2::ZERO).floor();
    let max = preview_max.min(window_max).ceil();
    let size = (max - min).max(Vec2::ONE).as_uvec2();
    Some((min.as_uvec2(), size))
}

pub fn plugin(app: &mut App) {
    app.init_resource::<AvatarPreviewState>()
        .init_resource::<AvatarPreviewRig>()
        .add_systems(OnExit(Screen::Settings), leave_preview_page)
        .add_systems(
            Update,
            (
                drive_preview,
                watch_preview_load,
                bind_preview_rig,
                animate_preview,
                sync_preview_viewport,
                sync_preview_text,
            )
                .chain()
                .run_if(in_state(Screen::Settings)),
        );
}

#[allow(
    clippy::too_many_arguments,
    reason = "preview lifecycle needs Bevy scene, asset, session and avatar resources"
)]
fn drive_preview(
    mut commands: Commands,
    section: Res<SettingsSection>,
    mut session: ResMut<AppSession>,
    store: Res<SessionStoreResource>,
    mut save_status: ResMut<SaveStatus>,
    asset_server: Res<AssetServer>,
    mut avatar_state: ResMut<AvatarState>,
    mut state: ResMut<AvatarPreviewState>,
    mut rig: ResMut<AvatarPreviewRig>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    entities: Query<Entity, With<AvatarPreviewEntity>>,
    roots: Query<Entity, With<AvatarPreviewAvatarRoot>>,
) {
    let context_active = *section == SettingsSection::Avatar;
    let selected = avatar_choice_for(session.selected_avatar());
    match state.plan(context_active, &selected) {
        PreviewStep::Idle => {}
        PreviewStep::Teardown => {
            teardown_preview(
                &mut commands,
                &entities,
                &mut avatar_state,
                &mut state,
                &mut rig,
            );
        }
        PreviewStep::Mount(_) => {
            spawn_preview_stage(&mut commands, &mut meshes, &mut materials);
            spawn_preview_camera(&mut commands);
            state.active = true;
            state.visible = false;
            load_preview_selection(
                &mut commands,
                &asset_server,
                &mut session,
                &store,
                &mut save_status,
                &mut avatar_state,
                &mut state,
                &mut rig,
            );
        }
        PreviewStep::Replace(_) => {
            for entity in &roots {
                commands.entity(entity).despawn();
            }
            release_preview_scene(&mut avatar_state, &mut state);
            rig.reset();
            load_preview_selection(
                &mut commands,
                &asset_server,
                &mut session,
                &store,
                &mut save_status,
                &mut avatar_state,
                &mut state,
                &mut rig,
            );
        }
    }
}

fn leave_preview_page(
    mut commands: Commands,
    entities: Query<Entity, With<AvatarPreviewEntity>>,
    mut avatar_state: ResMut<AvatarState>,
    mut state: ResMut<AvatarPreviewState>,
    mut rig: ResMut<AvatarPreviewRig>,
) {
    teardown_preview(
        &mut commands,
        &entities,
        &mut avatar_state,
        &mut state,
        &mut rig,
    );
}

#[allow(
    clippy::too_many_arguments,
    reason = "loading one preview selection needs session, cache, assets and scene state"
)]
fn load_preview_selection(
    commands: &mut Commands,
    asset_server: &AssetServer,
    session: &mut AppSession,
    store: &SessionStoreResource,
    save_status: &mut SaveStatus,
    avatar_state: &mut AvatarState,
    state: &mut AvatarPreviewState,
    rig: &mut AvatarPreviewRig,
) {
    let plan = plan_preview_load(&avatar_state.loader, session);
    state.phase = 0.0;
    state.notice = plan.notice.clone();
    state.mounted = Some(plan.mounted);
    rig.reset();
    if let Some(notice) = &state.notice {
        warn!("{}", notice.message);
    }
    if plan.clear_persisted {
        session.remember_avatar(None);
        persist(session, store, save_status);
    }
    mount_preview_outcome(commands, asset_server, avatar_state, state, plan.outcome);
}

fn mount_preview_outcome(
    commands: &mut Commands,
    asset_server: &AssetServer,
    avatar_state: &mut AvatarState,
    state: &mut AvatarPreviewState,
    outcome: AvatarLoadOutcome,
) {
    state.loading = false;
    state.handle = None;
    state.root = None;
    state.skeleton = None;
    state.cache_file = None;
    state.external = false;
    state.name = match &outcome.status {
        AvatarLoadStatus::External { name } => name.clone(),
        AvatarLoadStatus::Fallback { requested, .. } => requested
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "本地角色".to_string()),
        AvatarLoadStatus::Builtin => "内置占位角色".to_string(),
    };

    let Some(cache) = avatar_state.cache.as_mut() else {
        warn!("{PREVIEW_CACHE_MISSING}");
        state.notice = Some(Notice::warning(PREVIEW_CACHE_MISSING));
        return;
    };
    let file_name = match cache.write(outcome.avatar.bytes()) {
        Ok(name) => name,
        Err(error) => {
            warn!("无法写入预览角色缓存：{error}");
            state.notice = Some(Notice::warning(PREVIEW_CACHE_WRITE_FAILED));
            return;
        }
    };

    let external = matches!(outcome.status, AvatarLoadStatus::External { .. });
    let root_y = avatar_root_y(external, outcome.avatar.rest_min_y(), PREVIEW_PAD_TOP_Y);
    let handle: Handle<WorldAsset> =
        asset_server.load(GltfAssetLabel::Scene(0).from_asset(file_name.clone()));
    let root = commands
        .spawn((
            WorldAssetRoot(handle.clone()),
            Transform::from_xyz(0.0, root_y, 0.0),
            Visibility::default(),
            AvatarPreviewAvatarRoot,
            AvatarPreviewEntity,
        ))
        .id();
    state.external = external;
    state.skeleton = Some(outcome.avatar.skeleton().clone());
    state.handle = Some(handle);
    state.root = Some(root);
    state.cache_file = Some(file_name);
    state.loading = true;
}

fn teardown_preview(
    commands: &mut Commands,
    entities: &Query<Entity, With<AvatarPreviewEntity>>,
    avatar_state: &mut AvatarState,
    state: &mut AvatarPreviewState,
    rig: &mut AvatarPreviewRig,
) {
    for entity in entities {
        commands.entity(entity).despawn();
    }
    release_preview_scene(avatar_state, state);
    rig.reset();
    state.reset_runtime();
}

fn release_preview_scene(avatar_state: &mut AvatarState, state: &mut AvatarPreviewState) {
    if let Some(name) = state.cache_file.take()
        && let Some(cache) = avatar_state.cache.as_ref()
    {
        cache.remove(&name);
    }
    state.handle = None;
    state.root = None;
    state.skeleton = None;
    state.external = false;
    state.loading = false;
}

fn spawn_preview_stage(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    commands.spawn((
        DirectionalLight {
            illuminance: STAGE_KEY_LUX,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(2.5, 5.5, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
        AvatarPreviewStage,
        AvatarPreviewEntity,
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: STAGE_FILL_LUX,
            color: Color::srgb(0.66, 0.78, 1.0),
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(-3.0, 2.5, -2.5).looking_at(Vec3::ZERO, Vec3::Y),
        AvatarPreviewStage,
        AvatarPreviewEntity,
    ));

    let floor_material = materials.add(StandardMaterial {
        base_color: theme::BACKGROUND,
        perceptual_roughness: 0.95,
        ..default()
    });
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(6.0, PREVIEW_FLOOR_THICKNESS, 6.0))),
        MeshMaterial3d(floor_material),
        Transform::from_xyz(0.0, PREVIEW_FLOOR_CENTER_Y, 0.0),
        AvatarPreviewStage,
        AvatarPreviewEntity,
    ));
    let pad_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.10, 0.20, 0.16),
        perceptual_roughness: 0.8,
        ..default()
    });
    commands.spawn((
        Mesh3d(meshes.add(Cylinder::new(0.7, PREVIEW_PAD_HEIGHT))),
        MeshMaterial3d(pad_material),
        Transform::from_xyz(0.0, PREVIEW_PAD_CENTER_Y, 0.0),
        AvatarPreviewStage,
        AvatarPreviewEntity,
    ));
}

/// Preset for the settings preview viewport camera.
fn preview_camera_preset() -> AnimeCameraPreset {
    AnimeCameraPreset {
        enable_contact_shadows: false,
        // Depth edge light is globally disabled in `avatar::npr::plugin`;
        // keep the camera component semantically aligned with it.
        enable_depth_edge_light: false,
        ..Default::default()
    }
}

fn spawn_preview_camera(commands: &mut Commands) {
    commands.spawn((
        Camera3d::default(),
        Camera {
            order: 1,
            is_active: false,
            clear_color: ClearColorConfig::Custom(PREVIEW_BACKGROUND),
            ..default()
        },
        Msaa::Off,
        Tonemapping::Linear,
        DepthPrepass,
        NormalPrepass,
        preview_camera_preset(),
        AnimeQualityPreset::PcHigh,
        Transform::from_xyz(1.15, 1.35, 3.05).looking_at(Vec3::new(0.0, 0.95, 0.0), Vec3::Y),
        AvatarPreviewCamera,
        AvatarPreviewEntity,
    ));
}

#[allow(
    clippy::too_many_arguments,
    reason = "load failure handling needs session persistence and preview scene resources"
)]
fn watch_preview_load(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut session: ResMut<AppSession>,
    store: Res<SessionStoreResource>,
    mut save_status: ResMut<SaveStatus>,
    mut avatar_state: ResMut<AvatarState>,
    mut state: ResMut<AvatarPreviewState>,
    mut rig: ResMut<AvatarPreviewRig>,
    roots: Query<Entity, With<AvatarPreviewAvatarRoot>>,
) {
    if !state.active {
        return;
    }
    let Some(handle) = state.handle.clone() else {
        return;
    };
    match asset_server.get_load_state(handle.id()) {
        Some(LoadState::Loaded) => {
            if state.loading {
                state.loading = false;
            }
        }
        Some(LoadState::Failed(error)) => {
            let was_external = state.external;
            let name = state.name.clone();
            for entity in &roots {
                commands.entity(entity).despawn();
            }
            release_preview_scene(&mut avatar_state, &mut state);
            rig.reset();
            if was_external {
                let message =
                    format!("Bevy 无法解析「{name}」（{error}），已自动回退到内置示范角色。");
                warn!("{message}");
                state.notice = Some(Notice::warning(message));
                state.mounted = Some(AvatarChoice::Builtin);
                if session.selected_avatar().is_some() {
                    session.remember_avatar(None);
                    persist(&session, &store, &mut save_status);
                }
                let outcome = avatar_state.loader.load_builtin();
                mount_preview_outcome(
                    &mut commands,
                    &asset_server,
                    &mut avatar_state,
                    &mut state,
                    outcome,
                );
            } else {
                error!("内置预览角色加载失败：{error}");
                state.notice = Some(Notice::warning(PREVIEW_BUILTIN_FAILED));
                state.mounted = Some(AvatarChoice::Builtin);
                state.loading = false;
            }
        }
        _ => {}
    }
}

fn bind_preview_rig(
    state: Res<AvatarPreviewState>,
    mut rig: ResMut<AvatarPreviewRig>,
    names: Query<(Entity, Option<&Name>, &Transform, Option<&ChildOf>)>,
) {
    if !state.active {
        return;
    }
    let Some(skeleton) = state.skeleton.as_ref() else {
        return;
    };
    if rig.0.is_complete() {
        return;
    }
    if rig.0.bind(skeleton, &[], &names) > 0 && rig.0.is_complete() {
        info!("预览角色骨骼已就绪：已绑定 {} 个关节", rig.0.bound_count());
    }
}

struct RestPoseTrack;

impl PoseTrack for RestPoseTrack {
    fn sample(&self, _elapsed: f32) -> CanonicalPose {
        CanonicalPose::rest()
    }
}

fn animate_preview(
    time: Res<Time>,
    mut state: ResMut<AvatarPreviewState>,
    mut rig: ResMut<AvatarPreviewRig>,
    mut transforms: Query<&mut Transform>,
) {
    if !state.active || !state.visible || rig.0.bound_count() == 0 {
        return;
    }
    match state.action {
        PreviewAction::Motion => {
            let next = (state.phase + time.delta_secs()) % PREVIEW_CYCLE_SECONDS;
            if (next - state.phase).abs() > f32::EPSILON {
                state.phase = next;
            }
            let track = ProceduralPoseTrack::with_cycle_seconds(
                ExerciseId::GobletSquat,
                PREVIEW_CYCLE_SECONDS,
            );
            rig.0.animate_track(
                &track,
                state.phase,
                time.delta_secs(),
                state.visible,
                &mut transforms,
            );
        }
        PreviewAction::Rest => {
            rig.0.animate_track(
                &RestPoseTrack,
                0.0,
                time.delta_secs(),
                false,
                &mut transforms,
            );
        }
    }
}

#[allow(
    clippy::type_complexity,
    reason = "viewport sync needs UI rects, the scroll region ancestor, window and camera"
)]
fn sync_preview_viewport(
    mut state: ResMut<AvatarPreviewState>,
    viewports: Query<(Entity, &ComputedNode, &UiGlobalTransform), With<AvatarPreviewViewport>>,
    parents: Query<&ChildOf>,
    regions: Query<(&ComputedNode, &UiGlobalTransform), With<crate::scroll::ScrollRegion>>,
    windows: Query<&Window>,
    mut cameras: Query<&mut Camera, With<AvatarPreviewCamera>>,
) {
    let rect = if state.active {
        viewports
            .iter()
            .next()
            .and_then(|(entity, node, transform)| {
                let (region_node, region_transform) = parents
                    .iter_ancestors(entity)
                    .find_map(|ancestor| regions.get(ancestor).ok())?;
                let window = windows.iter().next()?;
                let scale = region_node.inverse_scale_factor().max(f32::EPSILON);
                let gutter = (SCROLLBAR_WIDTH + SCROLLBAR_INSET) / scale;
                preview_viewport_rect(
                    node.size(),
                    transform.translation,
                    region_node.size(),
                    region_transform.translation,
                    window.physical_size(),
                    gutter,
                )
            })
    } else {
        None
    };
    let visible = rect.is_some();
    if state.visible != visible {
        state.visible = visible;
    }
    for mut camera in &mut cameras {
        let Some((min, size)) = rect else {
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
    reason = "text sync updates the placeholder, status, notice and toggle label independently"
)]
fn sync_preview_text(
    state: Res<AvatarPreviewState>,
    mut placeholders: Query<(&mut Text, &mut Node), With<AvatarPreviewPlaceholder>>,
    mut statuses: Query<
        &mut Text,
        (
            With<AvatarPreviewStatusText>,
            Without<AvatarPreviewPlaceholder>,
        ),
    >,
    mut notices: Query<
        (&mut Text, &mut TextColor, &mut Node),
        (
            With<AvatarPreviewNoticeText>,
            Without<AvatarPreviewPlaceholder>,
            Without<AvatarPreviewStatusText>,
        ),
    >,
    mut labels: Query<
        &mut Text,
        (
            With<AvatarPreviewToggleLabel>,
            Without<AvatarPreviewPlaceholder>,
            Without<AvatarPreviewStatusText>,
            Without<AvatarPreviewNoticeText>,
        ),
    >,
) {
    let placeholder = if state.loading {
        PREVIEW_LOADING
    } else if state.active && state.visible {
        ""
    } else if state.active {
        PREVIEW_PLACEHOLDER_PAUSED
    } else {
        PREVIEW_PLACEHOLDER_PREPARING
    };
    for (mut text, mut node) in &mut placeholders {
        if text.as_str() != placeholder {
            **text = placeholder.to_string();
        }
        node.display = if placeholder.is_empty() {
            Display::None
        } else {
            Display::Flex
        };
    }

    let status = if state.active && state.loading {
        PREVIEW_LOADING.to_string()
    } else if !state.active {
        PREVIEW_STATUS_IDLE.to_string()
    } else {
        match &state.mounted {
            Some(AvatarChoice::Builtin) => PREVIEW_STATUS_BUILTIN.to_string(),
            Some(AvatarChoice::External(_)) => format!("当前预览：{}", state.name),
            None => PREVIEW_STATUS_IDLE.to_string(),
        }
    };
    for mut text in &mut statuses {
        if text.as_str() != status {
            **text = status.clone();
        }
    }

    let (message, color, display) = match &state.notice {
        Some(notice) => {
            let color = match notice.kind {
                NoticeKind::Warning => theme::WARNING,
                NoticeKind::Info => theme::ACCENT,
            };
            (notice.message.clone(), color, Display::Flex)
        }
        None => (String::new(), theme::WARNING, Display::None),
    };
    for (mut text, mut text_color, mut node) in &mut notices {
        if text.as_str() != message {
            **text = message.clone();
        }
        if text_color.0 != color {
            text_color.0 = color;
        }
        if node.display != display {
            node.display = display;
        }
    }

    let label = state.action.toggle_label();
    for mut text in &mut labels {
        if text.as_str() != label {
            **text = label.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_avatar::synthetic::{MIXAMO_BONES, glb_with_nodes};
    use raiden_domain::WorkoutPreferences;
    use raiden_store::SessionSnapshot;
    use tempfile::tempdir;

    fn session() -> AppSession {
        AppSession::from_snapshot(SessionSnapshot::new(true, WorkoutPreferences::default()))
    }

    fn write_valid(path: &std::path::Path) {
        std::fs::write(path, glb_with_nodes(MIXAMO_BONES)).unwrap();
    }

    #[test]
    fn preview_camera_preset_keeps_depth_edge_light_disabled() {
        assert!(!preview_camera_preset().enable_depth_edge_light);
    }

    #[test]
    fn an_inactive_preview_never_holds_scene_resources() {
        let state = AvatarPreviewState::default();
        assert_eq!(
            state.plan(false, &AvatarChoice::Builtin),
            PreviewStep::Idle,
            "a preview that was never mounted has nothing to release"
        );
    }

    #[test]
    fn builtin_and_external_roles_trigger_immediate_mount_and_reload() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("coach.glb");
        let external = AvatarChoice::External(path.clone());

        let mut state = AvatarPreviewState::default();
        assert_eq!(
            state.plan(true, &external),
            PreviewStep::Mount(external.clone())
        );
        state.active = true;
        state.mounted = Some(external.clone());

        // Same external path keeps the scene.
        assert_eq!(state.plan(true, &external), PreviewStep::Idle);
        // Restoring built-in replaces immediately.
        assert_eq!(
            state.plan(true, &AvatarChoice::Builtin),
            PreviewStep::Replace(AvatarChoice::Builtin)
        );
        state.mounted = Some(AvatarChoice::Builtin);
        // Picking a new local file replaces immediately.
        assert_eq!(state.plan(true, &external), PreviewStep::Replace(external));
    }

    #[test]
    fn switching_tabs_or_leaving_settings_releases_the_preview() {
        let mut state = AvatarPreviewState {
            active: true,
            mounted: Some(AvatarChoice::Builtin),
            visible: true,
            loading: true,
            ..Default::default()
        };

        assert_eq!(
            state.plan(false, &AvatarChoice::Builtin),
            PreviewStep::Teardown
        );
        state.reset_runtime();
        assert!(!state.active);
        assert!(state.mounted.is_none());
        assert!(!state.visible);
        assert!(!state.loading);
        assert_eq!(state.plan(false, &AvatarChoice::Builtin), PreviewStep::Idle);

        // Return to the tab mounts the persisted role again.
        let directory = tempdir().unwrap();
        let external = AvatarChoice::External(directory.path().join("again.glb"));
        assert_eq!(state.plan(true, &external), PreviewStep::Mount(external));
    }

    #[test]
    fn a_missing_or_corrupt_external_role_falls_back_with_a_chinese_reason() {
        let directory = tempdir().unwrap();
        let missing = directory.path().join("gone.glb");
        let corrupt = directory.path().join("corrupt.glb");
        std::fs::write(&corrupt, b"definitely not a glb").unwrap();
        let loader = GlbAvatarLoader::new();

        for path in [&missing, &corrupt] {
            let mut session = session();
            session.remember_avatar(Some(path.clone()));
            let plan = plan_preview_load(&loader, &session);

            assert_eq!(plan.mounted, AvatarChoice::Builtin);
            assert!(plan.clear_persisted);
            let notice = plan.notice.expect("a fallback reason is shown");
            assert_eq!(notice.kind, NoticeKind::Warning);
            assert!(
                notice.message.contains("已自动回退到内置示范角色"),
                "{}",
                notice.message
            );
            assert!(
                !notice.message.trim().is_empty()
                    && !notice.message.contains("标准")
                    && !notice.message.contains("错误"),
                "{}",
                notice.message
            );
            assert_eq!(
                plan.outcome.avatar.bytes(),
                loader.builtin().bytes(),
                "the built-in role stays playable"
            );
        }
    }

    #[test]
    fn a_valid_synthetic_external_fixture_loads_into_the_preview() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("synthetic-external.glb");
        write_valid(&path);
        let loader = GlbAvatarLoader::new();
        let mut session = session();
        session.remember_avatar(Some(path.clone()));

        let plan = plan_preview_load(&loader, &session);

        assert_eq!(plan.mounted, AvatarChoice::External(path));
        assert!(plan.notice.is_none());
        assert!(!plan.clear_persisted);
        assert!(matches!(
            plan.outcome.status,
            AvatarLoadStatus::External { .. }
        ));
    }

    #[test]
    fn a_builtin_selection_plans_the_placeholder_without_a_warning() {
        let loader = GlbAvatarLoader::new();
        let plan = plan_preview_load(&loader, &session());
        assert_eq!(plan.mounted, AvatarChoice::Builtin);
        assert!(plan.notice.is_none());
        assert!(!plan.clear_persisted);
        assert_eq!(plan.outcome.status, AvatarLoadStatus::Builtin);
    }

    #[test]
    fn the_action_toggle_switches_labels_and_restarts_motion() {
        let mut state = AvatarPreviewState::default();
        assert_eq!(state.action, PreviewAction::Motion);
        assert_eq!(state.action.toggle_label(), PREVIEW_LABEL_TO_REST);
        state.phase = 2.5;
        state.toggle_action();
        assert_eq!(state.action, PreviewAction::Rest);
        assert_eq!(state.action.toggle_label(), PREVIEW_LABEL_TO_MOTION);
        assert!((state.phase - 2.5).abs() < f32::EPSILON);
        state.toggle_action();
        assert_eq!(state.action, PreviewAction::Motion);
        assert_eq!(state.phase, 0.0, "returning to motion restarts the loop");
    }

    #[test]
    fn rest_pose_track_stays_at_the_canonical_rest_pose() {
        for elapsed in [0.0, 1.5, 10.0] {
            let pose = RestPoseTrack.sample(elapsed);
            assert_eq!(pose, CanonicalPose::rest());
        }
    }

    #[test]
    fn external_avatars_stand_on_the_preview_pad() {
        for rest_min_y in [-0.0294_f32, 0.0047] {
            let root_y = avatar_root_y(true, rest_min_y, PREVIEW_PAD_TOP_Y);
            let sole_y = root_y + rest_min_y;
            assert!((sole_y - PREVIEW_PAD_TOP_Y).abs() < 1e-5);
            assert!(sole_y > PREVIEW_FLOOR_TOP_Y);
        }
    }

    #[test]
    fn the_viewport_only_renders_when_fully_inside_the_scroll_region() {
        let rect = preview_viewport_rect(
            Vec2::new(400.0, 280.0),
            Vec2::new(500.0, 400.0),
            Vec2::new(900.0, 700.0),
            Vec2::new(450.0, 350.0),
            UVec2::new(1180, 820),
            16.0,
        )
        .expect("fully visible preview");
        assert_eq!(rect, (UVec2::new(300, 260), UVec2::new(400, 280)));

        // Partially scrolled above the region's top edge: hide instead of
        // floating over the header.
        assert!(
            preview_viewport_rect(
                Vec2::new(400.0, 280.0),
                Vec2::new(500.0, 110.0),
                Vec2::new(900.0, 700.0),
                Vec2::new(450.0, 350.0),
                UVec2::new(1180, 820),
                16.0,
            )
            .is_none()
        );

        // Overlapping the scrollbar gutter on the right must not draw over it.
        assert!(
            preview_viewport_rect(
                Vec2::new(400.0, 280.0),
                Vec2::new(810.0, 400.0),
                Vec2::new(900.0, 700.0),
                Vec2::new(450.0, 350.0),
                UVec2::new(1180, 820),
                16.0,
            )
            .is_none()
        );

        // Outside the window or with degenerate sizes.
        assert!(
            preview_viewport_rect(
                Vec2::new(400.0, 280.0),
                Vec2::new(1200.0, 400.0),
                Vec2::new(900.0, 700.0),
                Vec2::new(450.0, 350.0),
                UVec2::new(1180, 820),
                16.0,
            )
            .is_none()
        );
        assert!(
            preview_viewport_rect(
                Vec2::new(0.0, 280.0),
                Vec2::new(500.0, 400.0),
                Vec2::new(900.0, 700.0),
                Vec2::new(450.0, 350.0),
                UVec2::new(1180, 820),
                16.0,
            )
            .is_none()
        );
    }

    #[test]
    fn leaving_the_settings_page_releases_entities_and_resets_state() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<AvatarState>()
            .init_resource::<AvatarPreviewState>()
            .init_resource::<AvatarPreviewRig>()
            .add_systems(Update, leave_preview_page);
        let entity = app
            .world_mut()
            .spawn((AvatarPreviewEntity, AvatarPreviewCamera))
            .id();
        {
            let mut state = app.world_mut().resource_mut::<AvatarPreviewState>();
            state.active = true;
            state.mounted = Some(AvatarChoice::Builtin);
            state.visible = true;
            state.loading = true;
        }

        app.update();

        assert!(app.world().get_entity(entity).is_err());
        let state = app.world().resource::<AvatarPreviewState>();
        assert!(!state.active);
        assert!(state.mounted.is_none());
        assert!(!state.visible);
        assert!(!state.loading);
        assert!(state.notice.is_none());
    }

    #[test]
    fn headless_text_sync_hides_the_placeholder_and_shows_fallback_notice() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<AvatarPreviewState>()
            .add_systems(Update, sync_preview_text);
        let placeholder = app
            .world_mut()
            .spawn((Text::new(""), Node::default(), AvatarPreviewPlaceholder))
            .id();
        let status = app
            .world_mut()
            .spawn((Text::new(""), AvatarPreviewStatusText))
            .id();
        let notice = app
            .world_mut()
            .spawn((
                Text::new(""),
                TextColor(theme::WARNING),
                Node::default(),
                AvatarPreviewNoticeText,
            ))
            .id();
        let label = app
            .world_mut()
            .spawn((Text::new(""), AvatarPreviewToggleLabel))
            .id();
        {
            let mut state = app.world_mut().resource_mut::<AvatarPreviewState>();
            state.active = true;
            state.visible = true;
            state.mounted = Some(AvatarChoice::Builtin);
            state.loading = false;
            state.notice = Some(Notice::warning("测试回退原因"));
        }

        app.update();

        assert_eq!(
            app.world()
                .entity(placeholder)
                .get::<Node>()
                .unwrap()
                .display,
            Display::None,
            "a visible 3D viewport hides its placeholder"
        );
        assert_eq!(
            app.world().entity(status).get::<Text>().unwrap().as_str(),
            PREVIEW_STATUS_BUILTIN
        );
        let notice_text = app.world().entity(notice).get::<Text>().unwrap();
        assert_eq!(notice_text.as_str(), "测试回退原因");
        assert_eq!(
            app.world().entity(notice).get::<Node>().unwrap().display,
            Display::Flex
        );
        assert_eq!(
            app.world().entity(label).get::<Text>().unwrap().as_str(),
            PREVIEW_LABEL_TO_REST
        );

        // Scrolling the card out pauses the viewport and reveals the helper.
        {
            let mut state = app.world_mut().resource_mut::<AvatarPreviewState>();
            state.visible = false;
        }
        app.update();
        let node = app.world().entity(placeholder).get::<Node>().unwrap();
        assert_eq!(node.display, Display::Flex);
        assert_eq!(
            app.world()
                .entity(placeholder)
                .get::<Text>()
                .unwrap()
                .as_str(),
            PREVIEW_PLACEHOLDER_PAUSED
        );
    }

    #[test]
    fn preview_copy_avoids_absolute_and_medical_wording() {
        let samples = [
            PREVIEW_TITLE,
            PREVIEW_HINT,
            PREVIEW_LABEL_TO_REST,
            PREVIEW_LABEL_TO_MOTION,
            PREVIEW_LOADING,
            PREVIEW_PLACEHOLDER_PREPARING,
            PREVIEW_PLACEHOLDER_PAUSED,
            PREVIEW_STATUS_BUILTIN,
            PREVIEW_STATUS_IDLE,
            PREVIEW_CACHE_MISSING,
            PREVIEW_CACHE_WRITE_FAILED,
            PREVIEW_BUILTIN_FAILED,
        ];
        for line in samples {
            for banned in ["标准", "错误", "不达标", "诊断", "治疗", "处方", "医疗"]
            {
                assert!(!line.contains(banned), "{line:?} contains {banned}");
            }
            assert!(!line.trim().is_empty());
        }
    }
}

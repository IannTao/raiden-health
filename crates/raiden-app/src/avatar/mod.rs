//! 3D demonstration: avatar loading, fallback, orbit camera and rig animation.
//!
//! The pure avatar rules live in `raiden-avatar`. This module is the Bevy
//! wiring: it validates a choice through `AvatarLoader`, copies the bytes into
//! the asset cache, spawns a `WorldAssetRoot`, and reports any failure both to
//! the log and to the UI before falling back to the built-in character.

pub mod assets;
pub mod camera;
pub mod demo;
pub mod picker;
pub mod rig;

use std::path::PathBuf;

use bevy::asset::LoadState;
use bevy::gltf::GltfAssetLabel;
use bevy::prelude::*;
use bevy::world_serialization::{WorldAsset, WorldAssetRoot};
use raiden_avatar::{
    AvatarLoadOutcome, AvatarLoadStatus, AvatarLoader, GlbAvatarLoader, SkeletonProfile,
};

use crate::screens::Screen;
use crate::workout::WorkoutState;
pub use assets::AvatarAssetCache;
pub use camera::{CameraPreset, OrbitCamera};
use demo::{DemoOutcome, DemoTimeline};
pub use picker::AvatarPicker;
use picker::PickerEvent;
use rig::AvatarRig;

/// Bevy wrapper around the pure demonstration clock.
#[derive(Resource, Debug, Default)]
pub struct DemoClock(pub DemoTimeline);

/// Bevy wrapper around the pure completion outcome.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DemoStatus(pub DemoOutcome);

/// Avatar chosen across visits to the demonstration screen.
#[derive(Resource, Debug, Clone, PartialEq, Eq, Default)]
pub enum AvatarChoice {
    /// The embedded CC0 placeholder.
    #[default]
    Builtin,
    /// A validated local file. Re-validated every time the screen opens.
    External(PathBuf),
}

/// External requests queued by the UI or file picker.
#[derive(Debug, Clone)]
pub enum AvatarRequest {
    /// Restore whatever was selected last time.
    Restore(AvatarChoice),
    /// Validate and use a local `.glb`.
    Select(PathBuf),
    /// Go back to the embedded placeholder.
    UseBuiltin,
}

/// Queue consumed by the avatar activation system.
#[derive(Resource, Default)]
pub struct AvatarRequests(pub Vec<AvatarRequest>);

impl AvatarRequests {
    /// Queues one request.
    pub fn push(&mut self, request: AvatarRequest) {
        self.0.push(request);
    }
}

/// Severity for the status line under the demonstration controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Info,
    Warning,
}

/// A message shown on the demonstration screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub kind: NoticeKind,
    pub message: String,
}

impl Notice {
    pub fn warning(message: impl Into<String>) -> Self {
        Self {
            kind: NoticeKind::Warning,
            message: message.into(),
        }
    }

    pub fn info(message: impl Into<String>) -> Self {
        Self {
            kind: NoticeKind::Info,
            message: message.into(),
        }
    }
}

/// Which avatar is currently installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvatarKind {
    Builtin,
    External,
}

impl AvatarKind {
    pub const fn is_builtin(self) -> bool {
        matches!(self, Self::Builtin)
    }
}

/// The scene currently being loaded or shown.
#[derive(Debug)]
pub struct ActiveAvatar {
    pub handle: Handle<WorldAsset>,
    pub root: Entity,
    pub skeleton: SkeletonProfile,
    pub kind: AvatarKind,
    pub name: String,
    cache_file: String,
}

/// Runtime state shared with the UI.
#[derive(Resource)]
pub struct AvatarState {
    pub loader: GlbAvatarLoader,
    pub cache: Option<AvatarAssetCache>,
    pub active: Option<ActiveAvatar>,
    pub notice: Option<Notice>,
    pub loading: bool,
}

impl Default for AvatarState {
    fn default() -> Self {
        Self {
            loader: GlbAvatarLoader::new(),
            cache: None,
            active: None,
            notice: None,
            loading: false,
        }
    }
}

impl AvatarState {
    /// Installs a prepared cache (or reports that none was writable).
    pub fn with_cache(cache: Option<AvatarAssetCache>) -> Self {
        Self { cache, ..default() }
    }

    /// Label shown in the top bar.
    pub fn avatar_label(&self) -> String {
        match &self.active {
            Some(active) if active.kind.is_builtin() => "内置示范角色 · CC0 占位".to_string(),
            Some(active) => format!("本地角色 · {}", active.name),
            None => "正在准备示范角色…".to_string(),
        }
    }

    /// Whether the procedural arm hold should be applied.
    pub fn pose_arms(&self) -> bool {
        self.active
            .as_ref()
            .is_none_or(|active| active.kind.is_builtin())
    }
}

/// Smoothed frames-per-second value shown on the demo HUD.
#[derive(Resource, Debug, Default)]
pub struct FpsMeter {
    average: f32,
}

impl FpsMeter {
    pub fn frames_per_second(&self) -> u32 {
        self.average.max(0.0).round() as u32
    }

    pub(crate) fn sample(&mut self, delta_seconds: f32) {
        if delta_seconds <= f32::EPSILON {
            return;
        }
        let instant = 1.0 / delta_seconds;
        if self.average <= f32::EPSILON {
            self.average = instant;
        } else {
            self.average += (instant - self.average) * 0.08;
        }
    }
}

/// Marker for the demonstration lighting/floor root.
#[derive(Component)]
struct DemoStage;

pub struct AvatarPlugin;

impl Plugin for AvatarPlugin {
    fn build(&self, app: &mut App) {
        camera::plugin(app);
        app.init_resource::<AvatarState>()
            .init_resource::<AvatarChoice>()
            .init_resource::<AvatarRequests>()
            .init_resource::<AvatarPicker>()
            .init_resource::<AvatarRig>()
            .init_resource::<FpsMeter>()
            .init_resource::<DemoClock>()
            .init_resource::<DemoStatus>()
            .add_systems(
                OnEnter(Screen::Demonstration),
                (
                    reset_demo_clock,
                    begin_demonstration,
                    enter_demo_camera,
                    spawn_demo_stage,
                )
                    .chain(),
            )
            .add_systems(OnExit(Screen::Demonstration), end_demonstration)
            .add_systems(
                Update,
                (
                    poll_file_picker,
                    handle_avatar_requests,
                    watch_scene_load,
                    bind_rig,
                    animate_rig,
                    tick_demo,
                )
                    .chain()
                    .run_if(in_state(Screen::Demonstration)),
            )
            .add_systems(Update, sample_fps);
    }
}

fn reset_demo_clock(mut timeline: ResMut<DemoClock>, mut outcome: ResMut<DemoStatus>) {
    timeline.0.reset();
    *outcome = DemoStatus(DemoOutcome::Playing);
}

fn begin_demonstration(
    mut state: ResMut<AvatarState>,
    choice: Res<AvatarChoice>,
    mut requests: ResMut<AvatarRequests>,
    mut orbit: ResMut<OrbitCamera>,
    mut rig: ResMut<AvatarRig>,
) {
    *orbit = OrbitCamera::default();
    rig.reset();

    state.active = None;
    state.loading = false;
    state.notice = None;

    requests.0.clear();
    requests.push(AvatarRequest::Restore(choice.clone()));
}

fn enter_demo_camera(
    mut commands: Commands,
    orbit: Res<OrbitCamera>,
    cameras_2d: Query<Entity, With<Camera2d>>,
) {
    camera::hide_2d_camera(&mut commands, &cameras_2d);
    camera::spawn_camera(&mut commands, &orbit);
}

fn spawn_demo_stage(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    spawn_stage(&mut commands, &mut meshes, &mut materials);
}

fn end_demonstration(
    mut commands: Commands,
    mut state: ResMut<AvatarState>,
    cameras_2d: Query<Entity, With<Camera2d>>,
) {
    state.active = None;
    state.loading = false;
    state.notice = None;
    camera::restore_2d_camera(&mut commands, &cameras_2d);
}

fn spawn_stage(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    commands.spawn((
        DirectionalLight {
            illuminance: 8_500.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(3.0, 6.5, 4.5).looking_at(Vec3::ZERO, Vec3::Y),
        DemoStage,
        DespawnOnExit(Screen::Demonstration),
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: 2_400.0,
            color: Color::srgb(0.66, 0.78, 1.0),
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(-4.0, 3.0, -3.0).looking_at(Vec3::ZERO, Vec3::Y),
        DemoStage,
        DespawnOnExit(Screen::Demonstration),
    ));

    let floor = meshes.add(Cuboid::new(14.0, 0.06, 14.0));
    let floor_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.075, 0.09, 0.11),
        perceptual_roughness: 0.96,
        ..default()
    });
    commands.spawn((
        Mesh3d(floor),
        MeshMaterial3d(floor_material),
        Transform::from_xyz(0.0, -0.06, 0.0),
        DemoStage,
        DespawnOnExit(Screen::Demonstration),
    ));

    // A subtle ring under the character anchors the silhouette without a
    // texture or shadow map.
    let pad = meshes.add(Cylinder::new(0.85, 0.02));
    let pad_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.12, 0.24, 0.19),
        perceptual_roughness: 0.75,
        ..default()
    });
    commands.spawn((
        Mesh3d(pad),
        MeshMaterial3d(pad_material),
        Transform::from_xyz(0.0, 0.005, 0.0),
        DemoStage,
        DespawnOnExit(Screen::Demonstration),
    ));
}

fn poll_file_picker(
    mut picker: ResMut<AvatarPicker>,
    mut requests: ResMut<AvatarRequests>,
    mut state: ResMut<AvatarState>,
) {
    match picker.poll() {
        PickerEvent::Picked(path) => {
            state.notice = Some(Notice::info("已选择模型，正在校验文件结构与骨骼…"));
            requests.push(AvatarRequest::Select(path));
        }
        PickerEvent::Cancelled => {
            state.notice = None;
        }
        PickerEvent::Idle => {}
    }
}

fn handle_avatar_requests(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut state: ResMut<AvatarState>,
    mut choice: ResMut<AvatarChoice>,
    mut requests: ResMut<AvatarRequests>,
    mut rig: ResMut<AvatarRig>,
) {
    if requests.0.is_empty() {
        return;
    }

    let pending = std::mem::take(&mut requests.0);
    for request in pending {
        let (outcome, next_choice) = match request {
            AvatarRequest::Restore(restore) => {
                let outcome = match &restore {
                    AvatarChoice::Builtin => state.loader.load_builtin(),
                    AvatarChoice::External(path) => state.loader.load(path),
                };
                (outcome, restore)
            }
            AvatarRequest::Select(path) => {
                let outcome = state.loader.load(&path);
                let next = if matches!(outcome.status, AvatarLoadStatus::External { .. }) {
                    AvatarChoice::External(path)
                } else {
                    AvatarChoice::Builtin
                };
                (outcome, next)
            }
            AvatarRequest::UseBuiltin => (state.loader.load_builtin(), AvatarChoice::Builtin),
        };

        *choice = next_choice;
        activate(&mut commands, &asset_server, &mut state, &mut rig, outcome);
    }
}

fn activate(
    commands: &mut Commands,
    asset_server: &AssetServer,
    state: &mut AvatarState,
    rig: &mut AvatarRig,
    outcome: AvatarLoadOutcome,
) {
    let fallback = match &outcome.status {
        AvatarLoadStatus::Fallback { reason, requested } => {
            let file_name = requested
                .as_ref()
                .and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned());
            Some((reason.user_message(), file_name))
        }
        _ => None,
    };

    let Some(cache) = state.cache.as_mut() else {
        state.loading = false;
        state.notice = Some(Notice::warning(
            "无法创建本地角色缓存目录，示范角色暂不可用。",
        ));
        return;
    };

    let file_name = match cache.write(outcome.avatar.bytes()) {
        Ok(name) => name,
        Err(error) => {
            warn!("无法写入角色缓存：{error}");
            state.loading = false;
            state.notice = Some(Notice::warning(
                "无法把角色写入本地缓存，请检查磁盘权限后重试。",
            ));
            return;
        }
    };

    if let Some(active) = state.active.take() {
        commands.entity(active.root).despawn();
        cache.remove(&active.cache_file);
    }
    rig.reset();

    let handle: Handle<WorldAsset> =
        asset_server.load(GltfAssetLabel::Scene(0).from_asset(file_name.clone()));
    let kind = if outcome.status == AvatarLoadStatus::Builtin || fallback.is_some() {
        AvatarKind::Builtin
    } else {
        AvatarKind::External
    };
    let name = match &outcome.status {
        AvatarLoadStatus::External { name } => name.clone(),
        AvatarLoadStatus::Fallback { requested, .. } => requested
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "本地角色".to_string()),
        AvatarLoadStatus::Builtin => "内置占位角色".to_string(),
    };

    let root = commands
        .spawn((
            WorldAssetRoot(handle.clone()),
            Transform::from_xyz(0.0, -0.11, 0.0),
            Visibility::default(),
            DespawnOnExit(Screen::Demonstration),
        ))
        .id();

    state.active = Some(ActiveAvatar {
        handle,
        root,
        skeleton: outcome.avatar.skeleton().clone(),
        kind,
        name,
        cache_file: file_name,
    });
    state.loading = true;
    state.notice = fallback.map(|(reason, file_name)| {
        let message = match file_name {
            Some(name) => {
                format!("无法加载「{name}」：{reason} 已自动回退到内置示范角色。")
            }
            None => format!("{reason} 已自动回退到内置示范角色。"),
        };
        Notice::warning(message)
    });

    if let Some(notice) = &state.notice {
        warn!("{}", notice.message);
    }
}

fn watch_scene_load(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut state: ResMut<AvatarState>,
    mut requests: ResMut<AvatarRequests>,
    mut choice: ResMut<AvatarChoice>,
) {
    let Some(active) = &state.active else {
        return;
    };
    let handle = active.handle.id();
    let was_external = active.kind == AvatarKind::External;
    let root = active.root;
    let name = active.name.clone();
    match asset_server.get_load_state(handle) {
        Some(LoadState::Loaded) => {
            state.loading = false;
        }
        Some(LoadState::Failed(error)) => {
            if was_external {
                warn!("Bevy 无法加载外部角色：{error}");
                state.notice = Some(Notice::warning(format!(
                    "Bevy 无法解析「{}」（{error}），已自动回退到内置示范角色。",
                    name
                )));
                *choice = AvatarChoice::Builtin;
                requests.push(AvatarRequest::UseBuiltin);
            } else {
                error!("内置示范角色加载失败：{error}");
                state.notice = Some(Notice::warning(
                    "内置示范角色加载失败，请退出后重新进入示范页面。",
                ));
            }
            commands.entity(root).despawn();
            state.active = None;
            state.loading = false;
        }
        _ => {}
    }
}

fn bind_rig(
    state: Res<AvatarState>,
    mut rig: ResMut<AvatarRig>,
    names: Query<(Entity, &Name, &Transform)>,
) {
    let Some(active) = &state.active else {
        return;
    };
    let bound = rig.bind(&active.skeleton, &names);
    if bound > 0 && rig.is_complete() {
        info!("示范角色骨骼已就绪：已绑定 {} 个关节", rig.bound_count());
    }
}

fn animate_rig(
    state: Res<AvatarState>,
    rig: Res<AvatarRig>,
    timeline: Res<DemoClock>,
    mut transforms: Query<&mut Transform>,
) {
    if rig.bound_count() == 0 {
        return;
    }
    rig.animate(timeline.0.elapsed(), state.pose_arms(), &mut transforms);
}

fn tick_demo(
    time: Res<Time>,
    mut timeline: ResMut<DemoClock>,
    mut outcome: ResMut<DemoStatus>,
    mut state: ResMut<WorkoutState>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if outcome.0 != DemoOutcome::Playing {
        return;
    }
    if timeline.0.tick(time.delta()) {
        *outcome = DemoStatus(DemoOutcome::Completed);
        state.finish_demonstration();
        next_screen.set(Screen::StationCheck);
    }
}

fn sample_fps(time: Res<Time>, mut fps: ResMut<FpsMeter>) {
    fps.sample(time.delta_secs());
}

/// Opens the native picker. Called from the UI button observer.
pub fn request_local_avatar(picker: &mut AvatarPicker) {
    picker.open();
}

/// Tests and the UI use the same public entry points.
pub fn request_builtin_avatar(requests: &mut AvatarRequests) {
    requests.push(AvatarRequest::UseBuiltin);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fps_sampling_smooths_towards_the_instant_rate() {
        let mut meter = FpsMeter::default();
        for _ in 0..100 {
            meter.sample(1.0 / 60.0);
        }
        assert!((meter.frames_per_second() as i32 - 60).abs() <= 1);
    }

    #[test]
    fn zero_or_negative_deltas_are_ignored() {
        let mut meter = FpsMeter::default();
        meter.sample(0.0);
        meter.sample(-1.0);
        assert_eq!(meter.frames_per_second(), 0);
    }
}

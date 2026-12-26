//! 3D demonstration: avatar loading, fallback, orbit camera and rig animation.
//!
//! The pure avatar rules live in `raiden-avatar`. This module is the Bevy
//! wiring: it validates a choice through `AvatarLoader`, copies the bytes into
//! the asset cache, spawns a `WorldAssetRoot`, and reports any failure both to
//! the log and to the UI before falling back to the built-in character.

pub mod assets;
pub mod camera;
pub mod demo;
pub mod npr;
pub mod picker;
pub mod pose;
pub mod rig;
pub mod springbone;

#[cfg(test)]
mod detail_bones_tests;
#[cfg(test)]
mod retarget_tests;
#[cfg(test)]
mod skin_tests;
#[cfg(test)]
mod springbone_tests;

use std::path::{Path, PathBuf};

use bevy::asset::LoadState;
use bevy::gltf::GltfAssetLabel;
use bevy::prelude::*;
use bevy::world_serialization::{WorldAsset, WorldAssetRoot};
use raiden_avatar::{
    AvatarLoadOutcome, AvatarLoadStatus, AvatarLoader, GlbAvatarLoader, SkeletonProfile,
};

use crate::avatar::pose::ClipPoseTrack;
use crate::custom_exercises::CustomExercises;
use crate::motion_import::MotionImportState;
use crate::screens::exercise_detail::ExerciseDetailState;
use crate::screens::{Screen, in_3d_stage};
use crate::session::{self, AppSession, SaveStatus, SessionStoreResource};
use crate::video_import::VideoImportState;
use crate::workout::WorkoutState;
pub use assets::AvatarAssetCache;
pub use camera::{CameraPreset, OrbitCamera};
use demo::{DemoOutcome, DemoProgram, DemoTimeline, cycle_seconds};
pub use picker::AvatarPicker;
use picker::PickerEvent;
use raiden_avatar::springbone::SpringChainSpec;
use rig::AvatarRig;
pub use springbone::SpringBoneMetrics;

/// Bevy wrapper around the pure demonstration clock.
#[derive(Resource, Debug, Default)]
pub struct DemoClock(pub DemoTimeline);

/// The programme resolved for the current visit to the demonstration screen.
///
/// `None` means the stored strategy is 自动跳过: the screen must route straight
/// to the station check and never play anything. Resolved on every entry, with
/// 完整重看 overriding the stored strategy for one visit only.
#[derive(Resource, Debug, Default)]
pub struct DemoProgramState(pub Option<DemoProgram>);

impl DemoProgramState {
    /// Narration script of the resolved programme, if one plays.
    pub fn script(&self) -> Option<&'static [raiden_voice::NarrationLine]> {
        self.0.map(DemoProgram::script)
    }
}

/// Entry-time systems that resolve the programme and reset the clock. The
/// demonstration screen's UI setup runs after this set, so it can read
/// [`DemoProgramState`] regardless of plugin insertion order.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DemoEntrySet;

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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AvatarRequest {
    /// Restore whatever was selected last time.
    Restore(AvatarChoice),
    /// Validate and use a local `.glb`.
    Select(PathBuf),
    /// Go back to the embedded placeholder.
    UseBuiltin,
    /// Bevy rejected bytes that our validator accepted; show the message and
    /// fall back to the built-in character instead of failing silently.
    BevyFailed(String),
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

/// What one queued request resolves to, without touching Bevy.
///
/// A user picking a file is non-destructive: a rejected file keeps the role
/// that is already on screen. A persisted role that is missing or broken does
/// fall back to the built-in character, because continuing to point at it
/// would fail on every launch (#35).
#[derive(Debug, Clone)]
pub enum RequestOutcome {
    /// Replace the scene with `outcome` and remember `choice`.
    Activate {
        choice: AvatarChoice,
        outcome: AvatarLoadOutcome,
        /// Optional notice that must survive activation (e.g. Bevy rejected
        /// an external file and the built-in character took over).
        notice: Option<Notice>,
    },
    /// Keep the current scene and only report why the file was rejected.
    Rejected {
        choice: AvatarChoice,
        notice: Notice,
    },
}

/// Resolves a request against the loader without touching Bevy state.
pub fn resolve_request(
    loader: &GlbAvatarLoader,
    request: AvatarRequest,
    current: AvatarChoice,
) -> RequestOutcome {
    match request {
        AvatarRequest::Restore(choice) => {
            let outcome = match &choice {
                AvatarChoice::Builtin => loader.load_builtin(),
                AvatarChoice::External(path) => loader.load(path),
            };
            let next = if matches!(outcome.status, AvatarLoadStatus::External { .. }) {
                choice
            } else {
                AvatarChoice::Builtin
            };
            RequestOutcome::Activate {
                choice: next,
                outcome,
                notice: None,
            }
        }
        AvatarRequest::Select(path) => {
            let outcome = loader.load(&path);
            if matches!(outcome.status, AvatarLoadStatus::External { .. }) {
                RequestOutcome::Activate {
                    choice: AvatarChoice::External(path),
                    outcome,
                    notice: None,
                }
            } else {
                RequestOutcome::Rejected {
                    choice: current,
                    notice: select_failure_notice(&path, &outcome),
                }
            }
        }
        AvatarRequest::UseBuiltin => RequestOutcome::Activate {
            choice: AvatarChoice::Builtin,
            outcome: loader.load_builtin(),
            notice: None,
        },
        AvatarRequest::BevyFailed(message) => RequestOutcome::Activate {
            choice: AvatarChoice::Builtin,
            outcome: loader.load_builtin(),
            notice: Some(Notice::warning(message)),
        },
    }
}

/// Resolves the persisted 「当前角色」 with the same rules every 3D screen
/// uses: a valid local `.glb` wins, otherwise the built-in placeholder.
///
/// Returns the choice that is actually playable after the decision and the
/// load outcome (including any fallback reason).
pub fn resolve_current_avatar(
    loader: &GlbAvatarLoader,
    session: &AppSession,
) -> (AvatarChoice, AvatarLoadOutcome) {
    let choice = avatar_choice_for(session.selected_avatar());
    match resolve_request(
        loader,
        AvatarRequest::Restore(choice),
        AvatarChoice::Builtin,
    ) {
        RequestOutcome::Activate {
            choice, outcome, ..
        } => (choice, outcome),
        RequestOutcome::Rejected { choice, notice } => {
            let _ = notice;
            (choice, loader.load_builtin())
        }
    }
}

/// Chinese warning for an outcome that fell back to the built-in character.
pub fn fallback_notice(outcome: &AvatarLoadOutcome) -> Option<Notice> {
    let AvatarLoadStatus::Fallback { reason, requested } = &outcome.status else {
        return None;
    };
    let reason = reason.user_message();
    let file_name = requested
        .as_ref()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned());
    let message = match file_name {
        Some(name) => {
            format!("无法加载「{name}」：{reason} 已自动回退到内置示范角色。")
        }
        None => format!("{reason} 已自动回退到内置示范角色。"),
    };
    Some(Notice::warning(message))
}

/// Gentle message shown when a freshly picked file is rejected.
pub fn select_failure_notice(path: &Path, outcome: &AvatarLoadOutcome) -> Notice {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let reason = outcome
        .status
        .fallback_reason()
        .map(|reason| reason.user_message())
        .unwrap_or_else(|| "文件目前无法用于示范。".to_string());
    Notice::warning(format!("无法使用「{name}」：{reason} 当前角色保持不变。"))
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
    pub spring_chains: Vec<SpringChainSpec>,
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

/// Root height used by the built-in placeholder avatar (kept unchanged).
pub(crate) const PLACEHOLDER_ROOT_Y: f32 = -0.11;
/// Demonstration floor slab thickness and centre height.
const DEMO_FLOOR_THICKNESS: f32 = 0.06;
const DEMO_FLOOR_CENTER_Y: f32 = -0.06;
/// Top face of the demonstration stage floor slab.
pub(crate) const DEMO_FLOOR_TOP_Y: f32 = DEMO_FLOOR_CENTER_Y + DEMO_FLOOR_THICKNESS / 2.0;
/// Demonstration pad height and centre height.
const DEMO_PAD_HEIGHT: f32 = 0.02;
const DEMO_PAD_CENTER_Y: f32 = 0.005;
/// Top face of the demonstration pad where the character stands.
pub(crate) const DEMO_PAD_TOP_Y: f32 = DEMO_PAD_CENTER_Y + DEMO_PAD_HEIGHT / 2.0;
const _: () = assert!(DEMO_PAD_TOP_Y >= DEMO_FLOOR_TOP_Y);

/// Vertical root offset for a spawned avatar.
///
/// The built-in placeholder keeps its calibrated `-0.11` offset. External
/// models use their rest-pose lowest point (`rest_min_y`) so their soles land
/// on the stage pad instead of sinking into it or floating above it.
pub(crate) fn avatar_root_y(external: bool, rest_min_y: f32, pad_top_y: f32) -> f32 {
    if external && rest_min_y.is_finite() {
        pad_top_y - rest_min_y
    } else {
        PLACEHOLDER_ROOT_Y
    }
}

pub struct AvatarPlugin;

impl Plugin for AvatarPlugin {
    fn build(&self, app: &mut App) {
        camera::plugin(app);
        npr::plugin(app);
        app.init_resource::<AvatarState>()
            .init_resource::<AvatarChoice>()
            .init_resource::<AvatarRequests>()
            .init_resource::<AvatarPicker>()
            .init_resource::<AvatarRig>()
            .init_resource::<SpringBoneMetrics>()
            .init_resource::<FpsMeter>()
            .init_resource::<DemoClock>()
            .init_resource::<DemoProgramState>()
            .init_resource::<DemoStatus>()
            .configure_sets(OnEnter(Screen::Demonstration), DemoEntrySet)
            .add_systems(
                OnEnter(Screen::Demonstration),
                (resolve_demo_program, reset_demo_clock)
                    .chain()
                    .in_set(DemoEntrySet),
            )
            .add_systems(
                OnEnter(Screen::Demonstration),
                (begin_avatar_stage, enter_demo_camera, spawn_demo_stage)
                    .chain()
                    .after(DemoEntrySet),
            )
            // The 3D exercise detail (#31) reuses the very same avatar, camera
            // and animation systems; only the clock loops instead of advancing
            // the opening-demonstration programme.
            .add_systems(
                OnEnter(Screen::ExerciseDetail),
                (
                    reset_detail_clock,
                    begin_avatar_stage,
                    enter_detail_camera,
                    spawn_detail_stage,
                )
                    .chain(),
            )
            .add_systems(
                OnEnter(Screen::VideoImport),
                (
                    reset_video_import_clock,
                    begin_avatar_stage,
                    enter_video_import_camera,
                    spawn_video_import_stage,
                )
                    .chain(),
            )
            .add_systems(OnExit(Screen::Demonstration), end_demonstration)
            .add_systems(OnExit(Screen::ExerciseDetail), end_demonstration)
            .add_systems(OnExit(Screen::VideoImport), end_demonstration)
            .add_systems(
                Update,
                (
                    poll_file_picker,
                    sync_avatar_with_session,
                    handle_avatar_requests,
                    watch_scene_load,
                    bind_rig,
                    animate_rig,
                    persist_avatar_choice,
                )
                    .chain()
                    .run_if(in_3d_stage),
            )
            .add_systems(Update, tick_demo.run_if(in_state(Screen::Demonstration)))
            .add_systems(Update, loop_detail.run_if(in_state(Screen::ExerciseDetail)))
            .add_systems(
                Update,
                loop_video_import.run_if(in_state(Screen::VideoImport)),
            )
            .add_systems(Update, sample_fps);
    }
}

/// Resolves which demonstration plays on this visit.
///
/// The stored strategy is read from `session.json` (`training.demo_mode`,
/// written by the settings centre #34) and never modified here. A 完整重看
/// request from the station check (or the review button) overrides it for one
/// visit only.
fn resolve_demo_program(
    session: Res<AppSession>,
    mut workout: ResMut<WorkoutState>,
    mut program: ResMut<DemoProgramState>,
) {
    let exercise = workout.exercise_id();
    program.0 = if workout.take_demo_review() {
        Some(DemoProgram::full_review(exercise))
    } else {
        DemoProgram::resolve(exercise, session.demo_mode())
    };
    match program.0 {
        Some(resolved) => info!(
            "开场示范：{} · {:.0} 秒 · {} 句讲解{}",
            resolved.kind().label_zh(),
            resolved.duration(),
            resolved.line_count(),
            if resolved.is_review() {
                "（完整重看）"
            } else {
                ""
            }
        ),
        None => info!("开场示范策略为自动跳过：直接进入站位自检"),
    }
}

fn reset_demo_clock(
    program: Res<DemoProgramState>,
    mut timeline: ResMut<DemoClock>,
    mut outcome: ResMut<DemoStatus>,
) {
    timeline.0 = program
        .0
        .map(DemoTimeline::for_program)
        .unwrap_or_else(|| DemoTimeline::new(0.0));
    *outcome = DemoStatus(DemoOutcome::Playing);
}

/// The detail page loops one repetition of the current exercise; pausing and
/// 0.75x reuse the same [`DemoTimeline`] controls as the opening
/// demonstration. A custom exercise loops its own clip's `cycle_seconds`.
fn reset_detail_clock(
    detail: Res<ExerciseDetailState>,
    custom: Res<CustomExercises>,
    import: Res<MotionImportState>,
    mut timeline: ResMut<DemoClock>,
) {
    let duration = if detail.previewing_import
        && let Some(draft) = import.draft()
    {
        draft.clip.cycle_seconds
    } else {
        custom
            .clip(detail.exercise)
            .map_or_else(|| cycle_seconds(detail.exercise), |clip| clip.cycle_seconds)
    };
    let mut next = DemoTimeline::new(duration);
    next.set_rate(timeline.0.rate());
    timeline.0 = next;
}

/// The video import page loops the extracted preview clip using the same
/// atomic timeline controls as the 3D detail page.
fn reset_video_import_clock(video_import: Res<VideoImportState>, mut timeline: ResMut<DemoClock>) {
    let duration = video_import
        .preview_track()
        .map_or(1.0, |track| track.cycle_seconds());
    let mut next = DemoTimeline::new(duration);
    next.set_rate(timeline.0.rate());
    timeline.0 = next;
}

/// Resets avatar selection, orbit and notices for a fresh visit to either 3D
/// page. The persisted 「当前角色」 is restored through the same request queue.
fn begin_avatar_stage(
    mut state: ResMut<AvatarState>,
    session: Res<AppSession>,
    mut choice: ResMut<AvatarChoice>,
    mut requests: ResMut<AvatarRequests>,
    mut orbit: ResMut<OrbitCamera>,
    mut rig: ResMut<AvatarRig>,
    mut metrics: ResMut<SpringBoneMetrics>,
) {
    *orbit = OrbitCamera::default();
    rig.reset();
    *metrics = SpringBoneMetrics::default();

    state.active = None;
    state.loading = false;
    state.notice = None;

    // The persisted 「当前角色」 is the single source shared with the future
    // settings-page character library (#35); the cache is rebuilt per run.
    let restored = avatar_choice_for(session.selected_avatar());
    *choice = restored.clone();

    requests.0.clear();
    requests.push(AvatarRequest::Restore(restored));
}

fn enter_demo_camera(
    mut commands: Commands,
    orbit: Res<OrbitCamera>,
    cameras_2d: Query<Entity, With<Camera2d>>,
) {
    camera::hide_2d_camera(&mut commands, &cameras_2d);
    camera::spawn_camera(&mut commands, &orbit, Screen::Demonstration);
}

fn enter_detail_camera(
    mut commands: Commands,
    orbit: Res<OrbitCamera>,
    cameras_2d: Query<Entity, With<Camera2d>>,
) {
    camera::hide_2d_camera(&mut commands, &cameras_2d);
    camera::spawn_camera(&mut commands, &orbit, Screen::ExerciseDetail);
}

fn enter_video_import_camera(
    mut commands: Commands,
    orbit: Res<OrbitCamera>,
    cameras_2d: Query<Entity, With<Camera2d>>,
) {
    camera::hide_2d_camera(&mut commands, &cameras_2d);
    camera::spawn_camera(&mut commands, &orbit, Screen::VideoImport);
}

fn spawn_demo_stage(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    spawn_stage(
        &mut commands,
        &mut meshes,
        &mut materials,
        Screen::Demonstration,
    );
}

fn spawn_detail_stage(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    spawn_stage(
        &mut commands,
        &mut meshes,
        &mut materials,
        Screen::ExerciseDetail,
    );
}

fn spawn_video_import_stage(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    spawn_stage(
        &mut commands,
        &mut meshes,
        &mut materials,
        Screen::VideoImport,
    );
}

/// Leaves the shared 3D stage: clears the runtime avatar and restores the 2D
/// camera for the navigation pages. Entities stamped with `DespawnOnExit` are
/// cleaned by Bevy for the page that is leaving.
fn end_demonstration(
    mut commands: Commands,
    mut state: ResMut<AvatarState>,
    mut rig: ResMut<AvatarRig>,
    mut metrics: ResMut<SpringBoneMetrics>,
    cameras_2d: Query<Entity, With<Camera2d>>,
) {
    state.active = None;
    state.loading = false;
    state.notice = None;
    rig.reset();
    *metrics = SpringBoneMetrics::default();
    camera::restore_2d_camera(&mut commands, &cameras_2d);
}

fn spawn_stage(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    screen: Screen,
) {
    commands.spawn((
        DirectionalLight {
            illuminance: npr::STAGE_KEY_LUX,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(3.0, 6.5, 4.5).looking_at(Vec3::ZERO, Vec3::Y),
        DemoStage,
        DespawnOnExit(screen),
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: npr::STAGE_FILL_LUX,
            color: Color::srgb(0.66, 0.78, 1.0),
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(-4.0, 3.0, -3.0).looking_at(Vec3::ZERO, Vec3::Y),
        DemoStage,
        DespawnOnExit(screen),
    ));

    let floor = meshes.add(Cuboid::new(14.0, DEMO_FLOOR_THICKNESS, 14.0));
    let floor_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.075, 0.09, 0.11),
        perceptual_roughness: 0.96,
        ..default()
    });
    commands.spawn((
        Mesh3d(floor),
        MeshMaterial3d(floor_material),
        Transform::from_xyz(0.0, DEMO_FLOOR_CENTER_Y, 0.0),
        DemoStage,
        DespawnOnExit(screen),
    ));

    // A subtle ring under the character anchors the silhouette without a
    // texture or shadow map.
    let pad = meshes.add(Cylinder::new(0.85, DEMO_PAD_HEIGHT));
    let pad_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.12, 0.24, 0.19),
        perceptual_roughness: 0.75,
        ..default()
    });
    commands.spawn((
        Mesh3d(pad),
        MeshMaterial3d(pad_material),
        Transform::from_xyz(0.0, DEMO_PAD_CENTER_Y, 0.0),
        DemoStage,
        DespawnOnExit(screen),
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

/// Applies a change to the persisted 「当前角色」 while a 3D page is already
/// open. Normal navigation goes through [`begin_avatar_stage`], which pushes
/// `Restore` on entry; this keeps an open setup/demonstration page in sync if
/// the session changes without leaving the page (e.g. a data import or a test
/// mutating the resource).
fn sync_avatar_with_session(
    session: Res<AppSession>,
    choice: Res<AvatarChoice>,
    mut requests: ResMut<AvatarRequests>,
) {
    if !session.is_changed() {
        return;
    }
    if requests
        .0
        .iter()
        .any(|request| matches!(request, AvatarRequest::Restore(_)))
    {
        return;
    }
    let selected = avatar_choice_for(session.selected_avatar());
    if selected != *choice {
        requests.push(AvatarRequest::Restore(selected));
    }
}

fn handle_avatar_requests(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    current: Res<State<Screen>>,
    mut state: ResMut<AvatarState>,
    mut choice: ResMut<AvatarChoice>,
    mut requests: ResMut<AvatarRequests>,
    mut rig: ResMut<AvatarRig>,
) {
    if requests.0.is_empty() {
        return;
    }

    let screen = *current.get();
    let pending = std::mem::take(&mut requests.0);
    for request in pending {
        let resolved = resolve_request(&state.loader, request, choice.clone());
        match resolved {
            RequestOutcome::Activate {
                choice: next_choice,
                outcome,
                notice,
            } => {
                *choice = next_choice;
                activate(
                    &mut commands,
                    &asset_server,
                    &mut state,
                    &mut rig,
                    outcome,
                    screen,
                );
                if let Some(notice) = notice {
                    warn!("{}", notice.message);
                    state.notice = Some(notice);
                }
            }
            RequestOutcome::Rejected {
                choice: next_choice,
                notice,
            } => {
                // A failed pick never replaces the role that is on screen;
                // only the reason is shown (#35 acceptance 1).
                *choice = next_choice;
                state.notice = Some(notice);
            }
        }
    }
}

fn activate(
    commands: &mut Commands,
    asset_server: &AssetServer,
    state: &mut AvatarState,
    rig: &mut AvatarRig,
    outcome: AvatarLoadOutcome,
    screen: Screen,
) {
    let fallback = fallback_notice(&outcome);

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

    let root_y = avatar_root_y(
        kind == AvatarKind::External,
        outcome.avatar.rest_min_y(),
        DEMO_PAD_TOP_Y,
    );
    let root = commands
        .spawn((
            WorldAssetRoot(handle.clone()),
            Transform::from_xyz(0.0, root_y, 0.0),
            Visibility::default(),
            DespawnOnExit(screen),
        ))
        .id();

    state.active = Some(ActiveAvatar {
        handle,
        root,
        skeleton: outcome.avatar.skeleton().clone(),
        spring_chains: outcome.avatar.spring_chains().to_vec(),
        kind,
        name,
        cache_file: file_name,
    });
    state.loading = true;
    state.notice = fallback;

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
    mut rig: ResMut<AvatarRig>,
    mut metrics: ResMut<SpringBoneMetrics>,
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
                let message = format!(
                    "Bevy 无法解析「{}」（{error}），已自动回退到内置示范角色。",
                    name
                );
                warn!("{message}");
                *choice = AvatarChoice::Builtin;
                requests.push(AvatarRequest::BevyFailed(message));
            } else {
                error!("内置示范角色加载失败：{error}");
                state.notice = Some(Notice::warning(
                    "内置示范角色加载失败，请退出后重新进入示范页面。",
                ));
            }
            commands.entity(root).despawn();
            rig.reset();
            *metrics = SpringBoneMetrics::default();
            state.active = None;
            state.loading = false;
        }
        _ => {}
    }
}

fn bind_rig(
    state: Res<AvatarState>,
    mut rig: ResMut<AvatarRig>,
    names: Query<(Entity, Option<&Name>, &Transform, Option<&ChildOf>)>,
) {
    let Some(active) = &state.active else {
        return;
    };
    let bound = rig.bind(&active.skeleton, &active.spring_chains, &names);
    if bound > 0 && rig.is_complete() {
        if rig.spring_chain_count() > 0 {
            info!(
                "示范角色骨骼已就绪：已绑定 {} 个关节，识别 {} 条次级弹簧链（{} 关节）",
                rig.bound_count(),
                rig.spring_chain_count(),
                rig.spring_joint_count()
            );
        } else {
            info!("示范角色骨骼已就绪：已绑定 {} 个关节", rig.bound_count());
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "Bevy animation system needs rig, clock, frame time, metrics and active exercise resources"
)]
fn animate_rig(
    mut rig: ResMut<AvatarRig>,
    timeline: Res<DemoClock>,
    time: Res<Time>,
    mut metrics: ResMut<SpringBoneMetrics>,
    screen: Res<State<Screen>>,
    detail: Res<ExerciseDetailState>,
    workout: Res<WorkoutState>,
    custom: Res<CustomExercises>,
    import: Res<MotionImportState>,
    video_import: Res<VideoImportState>,
    mut transforms: Query<&mut Transform>,
) {
    if rig.bound_count() == 0 {
        metrics.record(0.0, rig.spring_chain_count(), rig.spring_joint_count());
        return;
    }
    let exercise = if *screen.get() == Screen::ExerciseDetail {
        detail.exercise
    } else {
        workout.exercise_id()
    };
    let playing = timeline.0.is_playing();
    let dt = time.delta_secs() * timeline.0.rate();
    let detail_preview = if *screen.get() == Screen::ExerciseDetail
        && detail.previewing_import
        && let Some(draft) = import.draft()
    {
        Some(ClipPoseTrack::from_clip(draft.clip.clone()).with_mirrored(draft.mirrored))
    } else {
        None
    };
    if let Some(track) = detail_preview {
        rig.animate_track(&track, timeline.0.elapsed(), dt, playing, &mut transforms);
    } else if *screen.get() == Screen::VideoImport
        && let Some(track) = video_import.preview_track()
    {
        rig.animate_track(track, timeline.0.elapsed(), dt, playing, &mut transforms);
    } else if let Some(track) = custom.clip_track(exercise) {
        rig.animate_track(&track, timeline.0.elapsed(), dt, playing, &mut transforms);
    } else {
        rig.animate_for(exercise, timeline.0.elapsed(), dt, playing, &mut transforms);
    }
    metrics.record(
        rig.last_spring_update_ms(),
        rig.spring_chain_count(),
        rig.spring_joint_count(),
    );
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

/// The exercise detail never advances to another page: the same squat cycle
/// loops for as long as the user watches it.
fn loop_detail(time: Res<Time>, mut timeline: ResMut<DemoClock>) {
    timeline.0.tick_looping(time.delta());
}

/// The import preview also loops the trimmed clip until the user saves or
/// leaves the page.
fn loop_video_import(time: Res<Time>, mut timeline: ResMut<DemoClock>) {
    timeline.0.tick_looping(time.delta());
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

/// Maps the path persisted in `session.json` to the runtime choice.
pub fn avatar_choice_for(path: Option<PathBuf>) -> AvatarChoice {
    path.map(AvatarChoice::External)
        .unwrap_or(AvatarChoice::Builtin)
}

/// Path that should be persisted for `choice` (`None` = built-in character).
fn selected_path_for(choice: &AvatarChoice) -> Option<PathBuf> {
    match choice {
        AvatarChoice::Builtin => None,
        AvatarChoice::External(path) => Some(path.clone()),
    }
}

/// Writes the current character choice to `session.json` as soon as it
/// changes, so it survives a restart and stays the one 「当前角色」 shared with
/// the settings-page character library (#35). Cache management is that
/// library's job; this only remembers the user's source file.
fn persist_avatar_choice(
    choice: Res<AvatarChoice>,
    mut session: ResMut<AppSession>,
    store: Res<SessionStoreResource>,
    mut status: ResMut<SaveStatus>,
) {
    if !choice.is_changed() {
        return;
    }
    let selected = selected_path_for(&choice);
    if session.selected_avatar() == selected {
        return;
    }
    session.remember_avatar(selected);
    session::persist(&session, &store, &mut status);
    match *status {
        SaveStatus::Failed => warn!("示范角色选择未写入本地会话，仅本次运行生效"),
        _ => info!("示范角色选择已保存到本地会话"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_avatars_stand_on_the_demo_pad_not_in_the_floor() {
        assert!((DEMO_FLOOR_TOP_Y + 0.03).abs() < 1e-6);
        assert!((DEMO_PAD_TOP_Y - 0.015).abs() < 1e-6);
        for rest_min_y in [-0.0294_f32, 0.0047] {
            let root_y = avatar_root_y(true, rest_min_y, DEMO_PAD_TOP_Y);
            let sole_y = root_y + rest_min_y;
            assert!((sole_y - DEMO_PAD_TOP_Y).abs() < 1e-5);
            assert!(sole_y > DEMO_FLOOR_TOP_Y);
        }
        assert_eq!(
            avatar_root_y(false, -0.0294, DEMO_PAD_TOP_Y),
            PLACEHOLDER_ROOT_Y
        );
        assert_eq!(
            avatar_root_y(true, f32::NAN, DEMO_PAD_TOP_Y),
            PLACEHOLDER_ROOT_Y
        );
    }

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

    #[test]
    fn the_persisted_path_restores_the_external_choice() {
        let path = PathBuf::from("C:/models/coach.glb");
        assert_eq!(
            avatar_choice_for(Some(path.clone())),
            AvatarChoice::External(path)
        );
        assert_eq!(avatar_choice_for(None), AvatarChoice::Builtin);
    }

    #[test]
    fn a_missing_or_corrupt_local_role_falls_back_to_the_builtin_with_a_reason() {
        // Acceptance #29-5: the persisted character is re-validated on every
        // entry; a deleted or broken file must fall back with a Chinese
        // explanation instead of blocking the workout.
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing.glb");
        let corrupt = directory.path().join("corrupt.glb");
        std::fs::write(&corrupt, b"definitely not a glb").unwrap();
        let loader = GlbAvatarLoader::new();

        for path in [&missing, &corrupt] {
            let outcome = loader.load(path);
            let AvatarLoadStatus::Fallback { reason, requested } = &outcome.status else {
                panic!(
                    "{} must fall back to the built-in character",
                    path.display()
                );
            };
            assert_eq!(requested.as_ref(), Some(path));
            let message = reason.user_message();
            assert!(!message.trim().is_empty());
            assert!(
                !message.contains("标准") && !message.contains("错误"),
                "fallback reason must stay gentle: {message}"
            );
            assert_eq!(
                outcome.avatar.bytes(),
                loader.builtin().bytes(),
                "the built-in character is still playable"
            );
        }
    }

    #[test]
    fn a_failed_pick_keeps_the_role_that_is_already_active() {
        let directory = tempfile::tempdir().unwrap();
        let current = directory.path().join("current.glb");
        let broken = directory.path().join("broken.glb");
        std::fs::write(&current, raiden_avatar::synthetic::minimal_glb(true)).unwrap();
        std::fs::write(&broken, b"not a glb").unwrap();
        let loader = GlbAvatarLoader::new();
        let active = AvatarChoice::External(current.clone());

        let RequestOutcome::Rejected { choice, notice } = resolve_request(
            &loader,
            AvatarRequest::Select(broken.clone()),
            active.clone(),
        ) else {
            panic!("a broken pick must not be activated");
        };

        assert_eq!(choice, active, "the current role stays selected");
        assert_eq!(notice.kind, NoticeKind::Warning);
        assert!(
            notice.message.contains("当前角色保持不变"),
            "{}",
            notice.message
        );
        assert!(
            !notice.message.contains("标准") && !notice.message.contains("错误"),
            "{}",
            notice.message
        );
    }

    #[test]
    fn an_external_zero_accessor_avatar_is_normalized_before_activation() {
        use raiden_avatar::synthetic::glb_with_zero_initialized_accessor;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("external.glb");
        let source = glb_with_zero_initialized_accessor();
        std::fs::write(&path, &source).unwrap();
        let loader = GlbAvatarLoader::new();
        let mut session = crate::session::AppSession::from_snapshot(
            raiden_store::SessionSnapshot::new(true, raiden_domain::WorkoutPreferences::default()),
        );
        session.remember_avatar(Some(path.clone()));

        // Every 3D screen resolves the persisted current role through this
        // entry point; it must pick the external file and hand Bevy normalized
        // bytes instead of silently using the built-in placeholder.
        let (choice, outcome) = resolve_current_avatar(&loader, &session);

        assert_eq!(choice, AvatarChoice::External(path.clone()));
        assert_eq!(
            outcome.status,
            AvatarLoadStatus::External {
                name: "external.glb".to_string()
            }
        );
        assert!(!outcome.status.is_fallback());
        assert_ne!(outcome.avatar.bytes(), raiden_avatar::DEFAULT_AVATAR_GLB);
        assert_ne!(outcome.avatar.bytes(), source.as_slice());
        assert!(
            outcome.avatar.bytes().len() > source.len(),
            "the handoff bytes must carry the materialized zero accessor"
        );
    }

    #[test]
    fn an_open_stage_reloads_when_the_session_avatar_changes() {
        use raiden_store::SessionSnapshot;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("next.glb");
        std::fs::write(&path, raiden_avatar::synthetic::minimal_glb(true)).unwrap();
        let mut app = App::new();
        app.insert_resource(AppSession::from_snapshot(SessionSnapshot::new(
            true,
            raiden_domain::WorkoutPreferences::default(),
        )))
        .init_resource::<AvatarChoice>()
        .init_resource::<AvatarRequests>()
        .add_systems(Update, sync_avatar_with_session);
        app.update();
        assert!(app.world().resource::<AvatarRequests>().0.is_empty());

        app.world_mut()
            .resource_mut::<AppSession>()
            .remember_avatar(Some(path.clone()));
        app.update();

        let requests = &app.world().resource::<AvatarRequests>().0;
        assert_eq!(
            requests,
            &[AvatarRequest::Restore(AvatarChoice::External(path))]
        );
    }

    #[test]
    fn a_bevy_load_failure_falls_back_with_a_chinese_notice() {
        let loader = GlbAvatarLoader::new();
        let RequestOutcome::Activate {
            choice,
            outcome,
            notice,
        } = resolve_request(
            &loader,
            AvatarRequest::BevyFailed(
                "Bevy 无法解析「coach.glb」（bad），已自动回退到内置示范角色。".to_string(),
            ),
            AvatarChoice::External(PathBuf::from("coach.glb")),
        )
        else {
            panic!("a Bevy failure must activate the built-in character");
        };

        assert_eq!(choice, AvatarChoice::Builtin);
        assert_eq!(outcome.status, AvatarLoadStatus::Builtin);
        assert_eq!(outcome.avatar.bytes(), loader.builtin().bytes());
        let notice = notice.expect("the reason must survive activation");
        assert_eq!(notice.kind, NoticeKind::Warning);
        assert!(notice.message.contains("已自动回退到内置示范角色"));
    }

    #[test]
    fn a_missing_persisted_role_falls_back_and_the_workout_stays_usable() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("gone.glb");
        let corrupt = directory.path().join("corrupt.glb");
        std::fs::write(&corrupt, b"not a glb").unwrap();
        let loader = GlbAvatarLoader::new();

        for path in [&missing, &corrupt] {
            let RequestOutcome::Activate {
                choice, outcome, ..
            } = resolve_request(
                &loader,
                AvatarRequest::Restore(AvatarChoice::External(path.clone())),
                AvatarChoice::Builtin,
            )
            else {
                panic!("a restore always activates something");
            };

            assert_eq!(choice, AvatarChoice::Builtin);
            assert!(outcome.status.is_fallback());
            assert_eq!(outcome.avatar.bytes(), loader.builtin().bytes());
            let reason = outcome
                .status
                .fallback_reason()
                .expect("a reason is reported")
                .user_message();
            assert!(!reason.trim().is_empty(), "{reason}");

            // The runtime choice follows what is playable, so the next save
            // stops pointing at the unusable file and the workout flow is
            // unaffected.
            let mut session =
                crate::session::AppSession::from_snapshot(raiden_store::SessionSnapshot::new(
                    true,
                    raiden_domain::WorkoutPreferences::default(),
                ));
            session.remember_avatar(None);
            let mut workout = WorkoutState::default();
            workout.begin_quick_start_with(session.quick_start(), session.auto_countdown());
            assert_eq!(workout.total_sets(), 3);
            assert_eq!(
                workout.stage(),
                Some(raiden_flow::Stage::Demonstration),
                "training can still start on the built-in role"
            );
        }
    }
}

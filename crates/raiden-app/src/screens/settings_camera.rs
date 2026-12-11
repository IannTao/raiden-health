//! 「摄像头与画面」settings group (#36).
//!
//! Enumerates the local cameras through the injected device list, lets the
//! user pick the built-in or a USB camera, and previews the selected source with its
//! current resolution and capture FPS. The four picture switches (mirror,
//! keypoints, station reference frame, debug metrics) are persisted through the
//! shared [`persist`] path and consumed by the station / workout screens through
//! [`AppSession::camera_view_settings`].
//!
//! Device enumeration and the selection rules are pure data; the settings page
//! never needs a real camera for its tests. `RAIDEN_CAMERA_SOURCE` still wins
//! over the persisted choice so fault/video injection keeps working.

use bevy::asset::RenderAssetUsages;
use bevy::picking::Pickable;
use bevy::picking::events::PointerClick;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui_widgets::{Button, observe};

#[cfg(test)]
use crate::pose::devices::CameraEnumerator;
use crate::pose::devices::{
    CameraDevice, CameraListing, NO_CAMERA_GUIDANCE, devices_from_environment, panel_notice,
};
use crate::pose::{CameraState, PipelineStatus, PoseRuntime, PreviewFrame};
use crate::screens::{Screen, SettingsSection};
use crate::session::{AppSession, CameraViewSettings, SaveStatus, SessionStoreResource, persist};
use crate::workout::{WorkoutLaunch, WorkoutState};
use crate::{theme, ui};

/// Maximum device rows rendered; the local camera count is far below this.
pub const MAX_DEVICE_ROWS: usize = 8;
/// Entry offered when no camera can be opened.
pub const DEMO_ONLY_ENTRY_LABEL: &str = "进入无识别伴练";
/// Shown under the no-camera guidance when the companion mode is available.
pub const DEMO_ONLY_ENTRY_HINT: &str =
    "也可以直接进入无识别伴练：3D 节拍 + 手动「完成本组」，训练记录不会包含姿态质量指标。";
/// The companion mode starts on the workout screen; the station check and
/// countdown are skipped by #30's mode.
pub const DEMO_ONLY_ENTRY_SCREEN: Screen = Screen::WorkoutPreview;
/// Button that re-runs enumeration without leaving the page.
pub const REFRESH_DEVICES_LABEL: &str = "重新检测摄像头";
/// Button that clears the persisted choice and uses the first camera.
pub const SYSTEM_DEFAULT_LABEL: &str = "使用系统默认摄像头";
/// Preview panel heading.
pub const PREVIEW_TITLE: &str = "当前画面预览";
/// Surfaces the Windows privacy route even when enumeration returns nothing.
pub const NO_CAMERA_CARD_TITLE: &str = "没有检测到摄像头";

/// One persisted picture switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraToggle {
    Mirror,
    Keypoints,
    ReferenceFrame,
    DebugMetrics,
}

impl CameraToggle {
    const ALL: [Self; 4] = [
        Self::Mirror,
        Self::Keypoints,
        Self::ReferenceFrame,
        Self::DebugMetrics,
    ];

    fn value(self, view: CameraViewSettings) -> bool {
        match self {
            Self::Mirror => view.mirror,
            Self::Keypoints => view.show_keypoints,
            Self::ReferenceFrame => view.show_reference_frame,
            Self::DebugMetrics => view.show_debug_metrics,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Mirror => "预览左右镜像",
            Self::Keypoints => "骨架关键点",
            Self::ReferenceFrame => "站位参考框",
            Self::DebugMetrics => "调试性能指标栏",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Mirror => "像照镜子一样左右翻转预览与关键点；关闭后画面按摄像头原始方向显示。",
            Self::Keypoints => "在站位预览上叠加识别到的骨架点；默认关闭，只影响画面显示。",
            Self::ReferenceFrame => "叠加半透明人形参考框，入框前后会变色；默认开启。",
            Self::DebugMetrics => {
                "显示采集 / 推理帧率与延迟；默认关闭，开启后站位与跟练页都会出现调试行。"
            }
        }
    }
}

/// Applies one switch to the session.
pub fn apply_toggle(session: &mut AppSession, toggle: CameraToggle) {
    let view = session.camera_view_settings();
    let next = !toggle.value(view);
    match toggle {
        CameraToggle::Mirror => session.set_camera_mirror(next),
        CameraToggle::Keypoints => session.set_show_keypoints(next),
        CameraToggle::ReferenceFrame => session.set_show_reference_frame(next),
        CameraToggle::DebugMetrics => session.set_show_debug_metrics(next),
    }
}

/// The live diagnostic line under the preview: source, resolution and the
/// capture FPS measured by the #24 rate meter.
pub fn capture_stats_line(status: &PipelineStatus) -> String {
    match &status.camera {
        CameraState::Running { label } => {
            if status.capture_width > 0 && status.capture_height > 0 {
                format!(
                    "{label} · 分辨率 {} × {} · 采集 {:.1} FPS",
                    status.capture_width, status.capture_height, status.capture_fps
                )
            } else {
                format!("{label} · 正在获取第一帧…")
            }
        }
        CameraState::Starting => "正在打开摄像头…".to_string(),
        CameraState::Failed(error) => format!("{}：{}", error.message_zh(), error.guidance_zh()),
        CameraState::Stopped => "摄像头预览已停止".to_string(),
    }
}

/// Whether the settings page should show the no-camera card and companion
/// entry. Kept pure so the degraded path is testable without a window.
pub fn shows_no_camera_card(listing: &CameraListing) -> bool {
    listing.scanned && (listing.devices.is_empty() || listing.error.is_some())
}

/// The currently active device, if any.
pub fn active_device<'a>(
    listing: &'a CameraListing,
    selected: Option<&str>,
) -> Option<&'a CameraDevice> {
    let active = listing.selection(selected).active_device().cloned()?;
    listing.devices.iter().find(|item| item.id == active.id)
}

/// Runs one enumeration pass through the configured source.
pub fn scan_listing() -> CameraListing {
    match devices_from_environment() {
        Ok(devices) => CameraListing::ready(devices),
        Err(error) => CameraListing::failed(error),
    }
}

/// Latest enumeration result, shared by the panel rows and the notice.
#[derive(Resource, Debug, Default)]
pub struct CameraListingResource(pub CameraListing);

impl CameraListingResource {
    fn refresh(&mut self) {
        self.0 = scan_listing();
    }
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
struct CameraToggleState(CameraToggle);

#[derive(Component, Clone, Copy)]
struct DeviceRow(usize);

#[derive(Component, Clone, Copy)]
struct DeviceRowName(usize);

#[derive(Component, Clone, Copy)]
struct DeviceRowKind(usize);

#[derive(Component, Clone, Copy)]
struct DeviceRowBadge(usize);

#[derive(Component)]
struct CameraPanelNoticeText;

#[derive(Component)]
struct CameraStatsText;

#[derive(Component)]
struct DeviceCountText;

#[derive(Component)]
struct CameraPreviewImage;

#[derive(Component)]
struct CameraPreviewPlaceholder;

pub fn plugin(app: &mut App) {
    app.init_resource::<CameraListingResource>()
        .add_systems(OnEnter(Screen::Settings), refresh_listing)
        .add_systems(OnExit(Screen::Settings), stop_preview)
        .add_systems(
            Update,
            (
                drive_preview,
                poll_runtime,
                sync_preview,
                sync_stats,
                sync_notice,
                sync_device_rows,
                sync_toggle_states,
            )
                .chain()
                .run_if(in_state(Screen::Settings)),
        );
}

fn refresh_listing(mut listing: ResMut<CameraListingResource>) {
    listing.refresh();
    match &listing.0.error {
        Some(error) => warn!(
            "摄像头设备枚举失败：{}（{}）",
            error.message_zh(),
            error.guidance_zh()
        ),
        None => info!("摄像头设备枚举完成：{} 台", listing.0.devices.len()),
    }
}

fn stop_preview(mut runtime: ResMut<PoseRuntime>) {
    if runtime.is_preview_only() {
        runtime.stop();
    }
}

/// Starts a capture-only preview while the camera group is visible and stops
/// it as soon as another group or page is selected. Inference is deliberately
/// skipped: the settings page only needs the picture and its capture stats.
fn drive_preview(
    section: Res<SettingsSection>,
    session: Res<AppSession>,
    state: Res<WorkoutState>,
    mut runtime: ResMut<PoseRuntime>,
) {
    // Companion mode is manual and must not open the camera (#30).
    if state.is_demo_only() {
        if runtime.is_preview_only() {
            runtime.stop();
        }
        return;
    }
    if *section == SettingsSection::Camera {
        if !runtime.is_running() {
            runtime.set_device(session.camera_device_id().map(str::to_string));
            runtime.set_mirror(session.camera_mirror());
            runtime.start_preview_only();
        }
    } else if runtime.is_preview_only() {
        runtime.stop();
    }
}

fn poll_runtime(mut runtime: ResMut<PoseRuntime>) {
    runtime.poll();
}

fn sync_preview(
    runtime: Res<PoseRuntime>,
    mut images: ResMut<Assets<Image>>,
    mut preview_nodes: Query<&mut ImageNode, With<CameraPreviewImage>>,
    mut placeholders: Query<(&mut Text, &mut Node), With<CameraPreviewPlaceholder>>,
    mut last: Local<Option<usize>>,
) {
    if runtime.preview().is_none() {
        *last = None;
    }
    if let Some(preview) = runtime.preview() {
        let pointer = std::sync::Arc::as_ptr(preview) as usize;
        if *last != Some(pointer) {
            if let Ok(mut node) = preview_nodes.single_mut() {
                node.image = install_preview(&mut images, preview);
            }
            *last = Some(pointer);
        }
    }

    let placeholder = match (&runtime.status().camera, runtime.preview().is_some()) {
        (CameraState::Failed(error), _) => {
            format!("{}\n{}", error.message_zh(), error.guidance_zh())
        }
        (CameraState::Starting, false) => "正在打开摄像头…".to_string(),
        (_, true) => String::new(),
        (CameraState::Stopped, false) => "摄像头预览已停止".to_string(),
        _ => "正在获取第一帧…".to_string(),
    };
    for (mut text, mut node) in &mut placeholders {
        if text.as_str() != placeholder {
            **text = placeholder.clone();
        }
        let display = if placeholder.is_empty() {
            Display::None
        } else {
            Display::Flex
        };
        if node.display != display {
            node.display = display;
        }
    }
}

fn install_preview(images: &mut Assets<Image>, preview: &PreviewFrame) -> Handle<Image> {
    images.add(Image::new(
        Extent3d {
            width: preview.width,
            height: preview.height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        preview.rgba.clone(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    ))
}

fn sync_stats(runtime: Res<PoseRuntime>, mut texts: Query<&mut Text, With<CameraStatsText>>) {
    let line = capture_stats_line(runtime.status());
    for mut text in &mut texts {
        if text.as_str() != line {
            **text = line.clone();
        }
    }
}

fn sync_notice(
    listing: Res<CameraListingResource>,
    session: Res<AppSession>,
    runtime: Res<PoseRuntime>,
    mut texts: Query<(&mut Text, &mut TextColor), With<CameraPanelNoticeText>>,
    mut cards: Query<&mut Node, (With<NoCameraCard>, Without<CameraPanelNoticeText>)>,
) {
    let notice = panel_notice(&listing.0, session.camera_device_id());
    for (mut text, mut color) in &mut texts {
        if text.as_str() != notice.text {
            **text = notice.text.clone();
        }
        color.0 = if notice.warning {
            theme::WARNING
        } else {
            theme::TEXT_MUTED
        };
    }
    // Also surface the entry when enumeration succeeded but the selected
    // device cannot be opened (busy / permission / disconnected), so the
    // degraded path is never a dead end.
    let camera_failed = matches!(runtime.status().camera, CameraState::Failed(_));
    let display = if shows_no_camera_card(&listing.0) || camera_failed {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut cards {
        if node.display != display {
            node.display = display;
        }
    }
}

#[derive(Component)]
struct NoCameraCard;

#[allow(
    clippy::type_complexity,
    reason = "Bevy 的每类行标记各要一条 Query，拆类型别名反而更难读"
)]
fn sync_device_rows(
    listing: Res<CameraListingResource>,
    session: Res<AppSession>,
    mut rows: Query<(
        &DeviceRow,
        &mut Node,
        &mut BackgroundColor,
        &mut BorderColor,
    )>,
    mut names: Query<
        (&DeviceRowName, &mut Text),
        (Without<DeviceRowKind>, Without<DeviceCountText>),
    >,
    mut kinds: Query<
        (&DeviceRowKind, &mut Text),
        (Without<DeviceRowName>, Without<DeviceCountText>),
    >,
    mut badges: Query<
        (&DeviceRowBadge, &mut Text),
        (
            Without<DeviceRowName>,
            Without<DeviceRowKind>,
            Without<DeviceCountText>,
        ),
    >,
    mut counts: Query<
        &mut Text,
        (
            With<DeviceCountText>,
            Without<DeviceRowName>,
            Without<DeviceRowKind>,
            Without<DeviceRowBadge>,
        ),
    >,
) {
    let devices = &listing.0.devices;
    let active = active_device(&listing.0, session.camera_device_id()).map(|device| &device.id);
    for (row, mut node, mut background, mut border) in &mut rows {
        let visible = row.0 < devices.len();
        let display = if visible {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
        let selected = active.is_some_and(|id| devices.get(row.0).is_some_and(|d| &d.id == id));
        background.0 = if selected {
            theme::ACCENT.with_alpha(0.16)
        } else {
            theme::SURFACE_ALT
        };
        border.set_all(if selected {
            theme::ACCENT
        } else {
            theme::SURFACE_BORDER
        });
    }
    for (marker, mut text) in &mut names {
        let value = devices
            .get(marker.0)
            .map_or("", |device| device.name.as_str());
        if text.as_str() != value {
            **text = value.to_string();
        }
    }
    for (marker, mut text) in &mut kinds {
        let value = devices
            .get(marker.0)
            .map_or("", |device| device.kind.label());
        if text.as_str() != value {
            **text = value.to_string();
        }
    }
    for (marker, mut text) in &mut badges {
        let selected = devices
            .get(marker.0)
            .is_some_and(|device| active.is_some_and(|id| device.id == *id));
        let value = if selected { "使用中" } else { "" };
        if text.as_str() != value {
            **text = value.to_string();
        }
    }
    let count = if listing.0.scanned {
        format!("已检测到 {} 台摄像头", devices.len())
    } else {
        "正在检测本机摄像头…".to_string()
    };
    for mut text in &mut counts {
        if text.as_str() != count {
            **text = count.clone();
        }
    }
}

fn sync_toggle_states(
    session: Res<AppSession>,
    mut states: Query<(&CameraToggleState, &mut Text, &mut TextColor)>,
) {
    let view = session.camera_view_settings();
    for (marker, mut text, mut color) in &mut states {
        let on = marker.0.value(view);
        let label = if on { "已开启" } else { "已关闭" };
        if text.as_str() != label {
            **text = label.to_string();
        }
        color.0 = if on { theme::ACCENT } else { theme::TEXT_FAINT };
    }
}

/// The settings-page group body.
pub fn spawn(parent: &mut ChildSpawnerCommands<'_>, session: &AppSession) {
    let view = session.camera_view_settings();

    parent.spawn(section_title("摄像头设备"));
    parent.spawn((
        ui::text("正在检测本机摄像头…", 13.0, theme::TEXT_FAINT),
        DeviceCountText,
    ));
    parent.spawn((
        ui::paragraph("", 13.5, theme::TEXT_MUTED),
        CameraPanelNoticeText,
    ));
    for index in 0..MAX_DEVICE_ROWS {
        spawn_device_row(parent, index);
    }
    parent
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(8),
            row_gap: px(8),
            ..default()
        })
        .with_children(|row| {
            row.spawn(refresh_button());
            row.spawn(system_default_button());
        });

    parent.spawn(no_camera_card());

    parent.spawn(section_title(PREVIEW_TITLE));
    spawn_preview(parent);
    parent.spawn((ui::text("", 13.0, theme::TEXT_MUTED), CameraStatsText));

    parent.spawn(section_title("画面开关"));
    for toggle in CameraToggle::ALL {
        parent.spawn(toggle_row(toggle, toggle.value(view)));
    }
    parent.spawn(ui::paragraph(
        "开关只影响画面显示，不会改变姿态判定阈值；所有修改会立即写入本机配置，无需重启。",
        13.0,
        theme::TEXT_FAINT,
    ));
}

fn section_title(label: &'static str) -> impl Bundle {
    (
        ui::text(label, 17.0, theme::ACCENT),
        Node {
            margin: UiRect::top(px(4)),
            ..default()
        },
    )
}

fn spawn_device_row(parent: &mut ChildSpawnerCommands<'_>, index: usize) {
    parent
        .spawn((
            Button,
            Pickable::default(),
            Hovered::default(),
            Node {
                width: percent(100),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: px(12),
                padding: UiRect::axes(px(14), px(10)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(12)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(theme::SURFACE_ALT),
            BorderColor::all(theme::SURFACE_BORDER),
            DeviceRow(index),
        ))
        .with_children(|row| {
            row.spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(2),
                flex_grow: 1.0,
                min_width: px(0),
                ..default()
            })
            .with_children(|labels| {
                labels.spawn((
                    ui::text("", 15.0, theme::TEXT_PRIMARY),
                    DeviceRowName(index),
                ));
                labels.spawn((ui::text("", 12.0, theme::TEXT_FAINT), DeviceRowKind(index)));
            });
            row.spawn((ui::text("", 12.0, theme::ACCENT), DeviceRowBadge(index)));
        })
        .observe(
            move |_: On<PointerClick>,
                  listing: Res<CameraListingResource>,
                  mut session: ResMut<AppSession>,
                  store: Res<SessionStoreResource>,
                  mut status: ResMut<SaveStatus>,
                  mut runtime: ResMut<PoseRuntime>| {
                let Some(device) = listing.0.devices.get(index).cloned() else {
                    return;
                };
                session.set_camera_device_id(Some(device.id.clone()));
                persist(&session, &store, &mut status);
                runtime.set_device(Some(device.id));
                runtime.set_mirror(session.camera_mirror());
                runtime.start_preview_only();
            },
        );
}

fn refresh_button() -> impl Bundle {
    (
        ui::button(
            REFRESH_DEVICES_LABEL,
            14.0,
            ui::ButtonPalette::secondary(),
            px(180),
        ),
        observe(
            |_: On<PointerClick>,
             mut listing: ResMut<CameraListingResource>,
             session: Res<AppSession>,
             mut runtime: ResMut<PoseRuntime>| {
                listing.refresh();
                runtime.set_device(session.camera_device_id().map(str::to_string));
                runtime.set_mirror(session.camera_mirror());
                runtime.start_preview_only();
            },
        ),
    )
}

fn system_default_button() -> impl Bundle {
    (
        ui::button(
            SYSTEM_DEFAULT_LABEL,
            14.0,
            ui::ButtonPalette::secondary(),
            px(210),
        ),
        observe(
            |_: On<PointerClick>,
             mut session: ResMut<AppSession>,
             store: Res<SessionStoreResource>,
             mut status: ResMut<SaveStatus>,
             mut runtime: ResMut<PoseRuntime>| {
                session.set_camera_device_id(None);
                persist(&session, &store, &mut status);
                runtime.set_device(None);
                runtime.set_mirror(session.camera_mirror());
                runtime.start_preview_only();
            },
        ),
    )
}

fn no_camera_card() -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(8),
            padding: UiRect::all(px(16)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            display: Display::None,
            ..default()
        },
        BackgroundColor(theme::WARNING_SURFACE),
        BorderColor::all(Color::srgb(0.29, 0.23, 0.13)),
        NoCameraCard,
        children![
            ui::text(NO_CAMERA_CARD_TITLE, 14.0, theme::WARNING),
            ui::paragraph(NO_CAMERA_GUIDANCE, 13.5, theme::TEXT_MUTED),
            ui::paragraph(DEMO_ONLY_ENTRY_HINT, 13.0, theme::TEXT_MUTED),
            demo_only_button(),
        ],
    )
}

/// The degraded-path entry (acceptance #36-4): starts a fresh practice in the
/// no-recognition companion mode from the current quick-start defaults. The
/// demonstration and voice coach stay available; the workout flow never opens
/// the camera in this mode (#30).
fn demo_only_button() -> impl Bundle {
    (
        ui::button(
            DEMO_ONLY_ENTRY_LABEL,
            14.0,
            ui::ButtonPalette::primary(),
            px(190),
        ),
        observe(
            |_: On<PointerClick>,
             mut launch: ResMut<WorkoutLaunch>,
             session: Res<AppSession>,
             mut next_screen: ResMut<NextState<Screen>>| {
                launch.request_demo_only(session.quick_start());
                next_screen.set(DEMO_ONLY_ENTRY_SCREEN);
            },
        ),
    )
}

fn spawn_preview(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            Node {
                width: percent(100),
                height: px(280),
                position_type: PositionType::Relative,
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(14)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.02, 0.025, 0.03)),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|preview| {
            preview.spawn((
                ImageNode::default(),
                Node {
                    width: percent(100),
                    height: percent(100),
                    ..default()
                },
                CameraPreviewImage,
            ));
            preview.spawn((
                ui::text("正在等待摄像头画面…", 15.0, theme::TEXT_MUTED),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0),
                    top: px(120),
                    width: percent(100),
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                TextLayout::justify(Justify::Center),
                CameraPreviewPlaceholder,
            ));
        });
}

fn toggle_row(toggle: CameraToggle, on: bool) -> impl Bundle {
    (
        Button,
        Pickable::default(),
        Hovered::default(),
        Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(16),
            padding: UiRect::axes(px(14), px(12)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(2),
                    flex_grow: 1.0,
                    ..default()
                },
                children![
                    ui::text(toggle.label(), 15.0, theme::TEXT_PRIMARY),
                    ui::text(toggle.hint(), 12.0, theme::TEXT_FAINT),
                ],
            ),
            (
                ui::text(
                    if on { "已开启" } else { "已关闭" },
                    14.0,
                    if on { theme::ACCENT } else { theme::TEXT_FAINT }
                ),
                CameraToggleState(toggle),
            ),
        ],
        observe(
            move |_: On<PointerClick>,
                  mut session: ResMut<AppSession>,
                  store: Res<SessionStoreResource>,
                  mut status: ResMut<SaveStatus>,
                  mut runtime: ResMut<PoseRuntime>| {
                apply_toggle(&mut session, toggle);
                persist(&session, &store, &mut status);
                if toggle == CameraToggle::Mirror {
                    runtime.set_mirror(session.camera_mirror());
                }
            },
        ),
    )
}

/// A test-only friendly helper used by the settings tests.
#[cfg(test)]
pub fn current_view(session: &AppSession) -> CameraViewSettings {
    session.camera_view_settings()
}

/// Enumerates through an injected enumerator; production uses the system
/// enumerator via [`scan_listing`].
#[cfg(test)]
pub fn scan_with(enumerator: &impl CameraEnumerator) -> CameraListing {
    match enumerator.enumerate() {
        Ok(devices) => CameraListing::ready(devices),
        Err(error) => CameraListing::failed(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose::devices::{CameraKind, DEMO_ONLY_REMINDER};
    use crate::session::AppSession;
    use raiden_domain::WorkoutPreferences;
    use raiden_history::RecordMode;
    use raiden_pose::camera::CameraError;
    use raiden_store::{SessionSnapshot, SessionStore};
    use tempfile::tempdir;

    fn session() -> AppSession {
        AppSession::from_snapshot(SessionSnapshot::new(true, WorkoutPreferences::default()))
    }

    fn device(id: &str, name: &str) -> CameraDevice {
        CameraDevice::new(id, name)
    }

    fn sample_listing() -> CameraListing {
        CameraListing::ready(vec![
            device("index:0", "Integrated Camera"),
            device("index:1", "USB2.0 HD UVC WebCam"),
        ])
    }

    struct Fixed(Vec<CameraDevice>);

    impl CameraEnumerator for Fixed {
        fn enumerate(&self) -> Result<Vec<CameraDevice>, CameraError> {
            Ok(self.0.clone())
        }
    }

    struct Failing;

    impl CameraEnumerator for Failing {
        fn enumerate(&self) -> Result<Vec<CameraDevice>, CameraError> {
            Err(CameraError::NoCamera)
        }
    }

    #[test]
    fn the_device_list_abstraction_covers_zero_one_and_many_cameras() {
        assert!(scan_with(&Fixed(Vec::new())).devices.is_empty());
        assert_eq!(
            scan_with(&Fixed(vec![device("index:0", "Built-in")]))
                .devices
                .len(),
            1
        );
        assert_eq!(scan_with(&Fixed(sample_listing().devices)).devices.len(), 2);
        assert!(scan_with(&Failing).error.is_some());
    }

    #[test]
    fn the_selected_camera_survives_a_store_rebuild() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        let chosen = "index:1";
        {
            let store = SessionStore::new(&path);
            let mut session = session();
            session.set_camera_device_id(Some(chosen.to_string()));
            assert_eq!(session.camera_device_id(), Some(chosen));
            store.save(&session.snapshot()).unwrap();
        }

        let restarted = AppSession::from_snapshot(SessionStore::new(&path).load().session);
        assert_eq!(restarted.camera_device_id(), Some(chosen));
        assert_eq!(
            restarted.camera_view_settings().mirror,
            session().camera_view_settings().mirror,
            "switching device does not change the picture switches"
        );
    }

    #[test]
    fn the_four_picture_switches_round_trip_through_the_store() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        {
            let store = SessionStore::new(&path);
            let mut session = session();
            let defaults = session.camera_view_settings();
            assert!(defaults.mirror);
            assert!(!defaults.show_keypoints);
            assert!(defaults.show_reference_frame);
            assert!(!defaults.show_debug_metrics);

            for toggle in CameraToggle::ALL {
                apply_toggle(&mut session, toggle);
            }
            store.save(&session.snapshot()).unwrap();
        }

        let restarted = AppSession::from_snapshot(SessionStore::new(&path).load().session);
        let view = current_view(&restarted);
        assert!(!view.mirror, "mirror turned off");
        assert!(view.show_keypoints, "keypoints turned on");
        assert!(!view.show_reference_frame, "reference frame turned off");
        assert!(view.show_debug_metrics, "debug line turned on");
        // The station and workout screens read these exact accessors; the
        // settings page wrote the same session, so no restart is required.
        assert!(!restarted.camera_mirror());
        assert!(restarted.show_keypoints());
        assert!(!restarted.show_reference_frame());
        assert!(restarted.show_debug_metrics());
        let mut live = restarted;
        apply_toggle(&mut live, CameraToggle::Mirror);
        assert!(current_view(&live).mirror);
        assert_eq!(
            live.camera_view_settings(),
            current_view(&live),
            "one configuration for settings and picture screens"
        );
    }

    #[test]
    fn a_missing_selected_camera_falls_back_with_actionable_copy() {
        let listing = sample_listing();
        let notice = panel_notice(&listing, Some("name:gone"));
        assert!(notice.warning);
        assert!(notice.text.contains("name:gone"), "{}", notice.text);
        assert!(notice.text.contains("系统默认摄像头"), "{}", notice.text);
        assert!(notice.text.contains("重新检测摄像头"), "{}", notice.text);
        assert!(active_device(&listing, Some("name:gone")).is_some());
        // Reselecting one of the still-present devices resolves normally.
        assert_eq!(
            active_device(&listing, Some("index:1")).map(|device| device.name.as_str()),
            Some("USB2.0 HD UVC WebCam")
        );
    }

    #[test]
    fn no_camera_shows_the_windows_guidance_and_the_companion_entry() {
        let listing = CameraListing::ready(Vec::new());
        assert!(shows_no_camera_card(&listing));
        let notice = panel_notice(&listing, None);
        assert!(notice.text.contains("隐私和安全性"), "{}", notice.text);
        assert!(notice.text.contains("无识别伴练"), "{}", notice.text);
        assert!(!DEMO_ONLY_ENTRY_LABEL.trim().is_empty());
        assert!(DEMO_ONLY_ENTRY_HINT.contains("无识别伴练"));
        assert!(DEMO_ONLY_REMINDER.contains("3D"));
    }

    #[test]
    fn the_no_camera_entry_queues_a_companion_practice() {
        let mut launch = WorkoutLaunch::default();
        launch.request_demo_only(session().quick_start());
        assert_eq!(launch.pending_mode(), Some(RecordMode::DemoOnly));
        assert_eq!(DEMO_ONLY_ENTRY_SCREEN, Screen::WorkoutPreview);
    }

    #[test]
    fn the_stats_line_reports_resolution_and_capture_fps() {
        let status = PipelineStatus {
            camera: CameraState::Running {
                label: "Windows 摄像头 · Integrated Camera".to_string(),
            },
            model: crate::pose::ModelState::Stopped,
            capture_fps: 29.97,
            inference_fps: 0.0,
            capture_width: 1280,
            capture_height: 720,
            last_error: None,
        };
        let line = capture_stats_line(&status);
        assert!(line.contains("1280 × 720"), "{line}");
        assert!(line.contains("30.0 FPS"), "{line}");
        assert!(line.contains("Integrated Camera"), "{line}");

        let before_first_frame = PipelineStatus {
            camera: CameraState::Running {
                label: "cam".to_string(),
            },
            ..status.clone()
        };
        let line = capture_stats_line(&PipelineStatus {
            capture_width: 0,
            capture_height: 0,
            ..before_first_frame
        });
        assert!(line.contains("正在获取第一帧"), "{line}");
    }

    #[test]
    fn the_camera_group_copy_avoids_absolute_and_medical_wording() {
        let mut samples: Vec<String> = vec![
            NO_CAMERA_GUIDANCE.to_string(),
            DEMO_ONLY_ENTRY_LABEL.to_string(),
            DEMO_ONLY_ENTRY_HINT.to_string(),
            REFRESH_DEVICES_LABEL.to_string(),
            SYSTEM_DEFAULT_LABEL.to_string(),
            PREVIEW_TITLE.to_string(),
            NO_CAMERA_CARD_TITLE.to_string(),
        ];
        for toggle in CameraToggle::ALL {
            samples.push(toggle.label().to_string());
            samples.push(toggle.hint().to_string());
        }
        for text in samples {
            assert!(!text.trim().is_empty());
            for banned in ["标准", "错误", "不达标", "诊断", "治疗", "处方"] {
                assert!(!text.contains(banned), "{text:?} contains {banned}");
            }
        }
    }

    #[test]
    fn the_kind_label_is_part_of_the_visible_row() {
        let listing = sample_listing();
        assert_eq!(listing.devices[0].kind, CameraKind::BuiltIn);
        assert_eq!(listing.devices[1].kind, CameraKind::External);
        assert!(listing.devices[1].label().contains("外接 USB"));
    }
}

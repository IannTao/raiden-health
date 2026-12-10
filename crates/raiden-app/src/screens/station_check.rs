//! Station self-check screen: live camera preview, keypoint overlay and the
//! 1.5 second unlock gate.

use std::sync::Arc;

use bevy::asset::RenderAssetUsages;
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::observe;

use crate::pose::{CameraState, ModelState, PoseRuntime, PreviewFrame};
use crate::screens::Screen;
use crate::voice;
use crate::workout::WorkoutState;
use crate::{theme, ui};
use raiden_pose::keypoint::KeypointKind;
use raiden_pose::station::{StationConfig, StationState};

#[derive(Component)]
struct CameraPreviewImage;

#[derive(Component)]
struct PreviewPlaceholder;

#[derive(Component)]
struct PreviewBorder;

#[derive(Component)]
struct PoseDot(KeypointKind);

#[derive(Component)]
struct StationStatusText;

#[derive(Component)]
struct StationSetText;

#[derive(Component)]
struct StationHintText;

#[derive(Component)]
struct StationCountdownText;

#[derive(Component)]
struct StationMetricText;

#[derive(Component)]
struct HoldProgressFill;

#[derive(Component)]
struct StartWorkoutButton;

#[derive(Component)]
struct StartWorkoutLabel;

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(Screen::StationCheck), setup)
        .add_systems(
            Update,
            (
                poll_runtime,
                sync_preview,
                sync_status,
                sync_set_label,
                sync_start_button,
            )
                .chain()
                .run_if(in_state(Screen::StationCheck)),
        );
}

fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let placeholder = images.add(Image::new_fill(
        Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    ));

    commands
        .spawn((
            ui::screen_root(),
            BackgroundColor(theme::BACKGROUND),
            DespawnOnExit(Screen::StationCheck),
        ))
        .with_children(|root| {
            root.spawn(Node {
                width: percent(100),
                max_width: px(920),
                flex_direction: FlexDirection::Column,
                row_gap: px(16),
                ..default()
            })
            .with_children(|page| {
                page.spawn(header());
                page.spawn(Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    column_gap: px(22),
                    align_items: AlignItems::Stretch,
                    ..default()
                })
                .with_children(|row| {
                    spawn_preview(row, placeholder);
                    spawn_panel(row);
                });
            });
        });
}

fn header() -> impl Bundle {
    (
        Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        },
        children![
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(3),
                    ..default()
                },
                children![
                    ui::text("RAIDEN HEALTH · 站位自检", 13.0, theme::ACCENT),
                    (
                        ui::text("确认站位后开始跟练", 30.0, theme::TEXT_PRIMARY),
                        StationSetText,
                    ),
                ],
            ),
            voice::mute_button(),
        ],
    )
}

fn spawn_preview(parent: &mut ChildSpawnerCommands<'_>, placeholder: Handle<Image>) {
    parent
        .spawn((
            Node {
                width: px(500),
                height: px(375),
                flex_shrink: 0.0,
                position_type: PositionType::Relative,
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.02, 0.025, 0.03)),
            BorderColor::all(theme::SURFACE_BORDER),
            PreviewBorder,
        ))
        .with_children(|preview| {
            preview.spawn((
                ImageNode {
                    image: placeholder,
                    image_mode: NodeImageMode::Stretch,
                    ..default()
                },
                Node {
                    width: percent(100),
                    height: percent(100),
                    ..default()
                },
                CameraPreviewImage,
            ));
            preview.spawn((
                ui::text("正在等待摄像头画面…", 17.0, theme::TEXT_MUTED),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0),
                    top: px(170),
                    width: percent(100),
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                TextLayout::justify(Justify::Center),
                PreviewPlaceholder,
            ));
            for kind in KeypointKind::ALL {
                preview.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: percent(0),
                        top: percent(0),
                        width: px(8),
                        height: px(8),
                        display: Display::None,
                        border_radius: BorderRadius::all(px(99)),
                        ..default()
                    },
                    BackgroundColor(theme::TEXT_FAINT),
                    PoseDot(kind),
                ));
            }
        });
}

fn spawn_panel(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_direction: FlexDirection::Column,
                row_gap: px(12),
                padding: UiRect::all(px(24)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|panel| {
            panel.spawn(ui::text(
                "全身入镜 · 正面或前斜 30°–45°",
                18.0,
                theme::ACCENT,
            ));
            panel.spawn(ui::paragraph(
                "请站到镜头前 2–3 米处，让头顶到脚踝完整入框。肩、髋、膝、踝四个部位\
                 连续稳定可见满 1.5 秒后，「开始跟练」才会解锁；中途丢失会重新计时。",
                14.0,
                theme::TEXT_MUTED,
            ));
            panel.spawn(ui::divider());
            panel.spawn((
                ui::text("正在准备摄像头…", 22.0, theme::TEXT_PRIMARY),
                StationStatusText,
            ));
            panel.spawn((ui::paragraph("", 14.0, theme::TEXT_MUTED), StationHintText));
            panel.spawn((ui::text("", 14.0, theme::WARNING), StationCountdownText));
            panel.spawn((
                Node {
                    width: percent(100),
                    height: px(10),
                    border_radius: BorderRadius::all(px(99)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(theme::SURFACE_ALT),
                children![(
                    Node {
                        width: percent(0),
                        height: percent(100),
                        border_radius: BorderRadius::all(px(99)),
                        ..default()
                    },
                    BackgroundColor(theme::ACCENT),
                    HoldProgressFill,
                )],
            ));
            panel.spawn((ui::text("", 12.0, theme::TEXT_FAINT), StationMetricText));
            panel.spawn(Node {
                flex_grow: 1.0,
                min_height: px(6),
                ..default()
            });
            panel
                .spawn((
                    ui::button_marked(
                        "开始跟练（等待站位确认）",
                        17.0,
                        ui::ButtonPalette::primary(),
                        percent(100),
                        StartWorkoutLabel,
                    ),
                    StartWorkoutButton,
                    observe(
                        |_: On<PointerClick>,
                         runtime: Res<PoseRuntime>,
                         mut state: ResMut<WorkoutState>,
                         mut next_screen: ResMut<NextState<Screen>>| {
                            if runtime.is_unlocked() {
                                state.mark_station_ready();
                                next_screen.set(Screen::WorkoutPreview);
                            }
                        },
                    ),
                ))
                .insert(InteractionDisabled);
            panel.spawn((
                ui::button(
                    "重试摄像头",
                    16.0,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                ),
                observe(|_: On<PointerClick>, mut runtime: ResMut<PoseRuntime>| {
                    runtime.start();
                }),
            ));
            panel.spawn((
                ui::button(
                    "重新观看开场示范",
                    16.0,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                ),
                observe(
                    |_: On<PointerClick>,
                     mut state: ResMut<WorkoutState>,
                     mut next_screen: ResMut<NextState<Screen>>| {
                        state.review_demonstration();
                        next_screen.set(Screen::Demonstration);
                    },
                ),
            ));
            panel.spawn((
                ui::button(
                    "返回首页",
                    16.0,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                ),
                observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                    state.stop();
                }),
            ));
        });
}

fn sync_set_label(state: Res<WorkoutState>, mut labels: Query<&mut Text, With<StationSetText>>) {
    let label = format!(
        "第 {} / {} 组 · 确认站位后开始跟练",
        state.current_set(),
        state.total_sets()
    );
    for mut text in &mut labels {
        if text.as_str() != label {
            **text = label.clone();
        }
    }
}

fn poll_runtime(mut runtime: ResMut<PoseRuntime>) {
    runtime.poll();
}

#[allow(
    clippy::type_complexity,
    reason = "Bevy 系统的 Query/ParamSet 参数天生复杂，拆类型别名反而更难读"
)]
fn sync_preview(
    runtime: Res<PoseRuntime>,
    mut images: ResMut<Assets<Image>>,
    mut preview_nodes: Query<&mut ImageNode, With<CameraPreviewImage>>,
    mut placeholders: Query<(&mut Text, &mut Node), (With<PreviewPlaceholder>, Without<PoseDot>)>,
    mut borders: Query<&mut BorderColor, With<PreviewBorder>>,
    mut dots: Query<(&PoseDot, &mut Node, &mut BackgroundColor), Without<PreviewPlaceholder>>,
    mut last: Local<Option<usize>>,
) {
    if runtime.preview().is_none() {
        *last = None;
    }
    if let Some(preview) = runtime.preview() {
        let pointer = Arc::as_ptr(preview) as usize;
        if *last != Some(pointer) {
            if let Ok(mut node) = preview_nodes.single_mut() {
                node.image = install_preview(&mut images, preview);
            }
            *last = Some(pointer);
        }
    }

    let placeholder_text = match (&runtime.status().camera, runtime.preview().is_some()) {
        (CameraState::Failed(error), _) => {
            format!("{}\n{}", error.message_zh(), error.guidance_zh())
        }
        (CameraState::Starting, false) => "正在打开摄像头…".to_string(),
        (_, true) => String::new(),
        _ => "正在等待摄像头画面…".to_string(),
    };
    for (mut text, mut node) in &mut placeholders {
        if text.as_str() != placeholder_text {
            **text = placeholder_text.clone();
        }
        node.display = if placeholder_text.is_empty() {
            Display::None
        } else {
            Display::Flex
        };
    }

    let unlocked = runtime.is_unlocked();
    if let Ok(mut border) = borders.single_mut() {
        border.set_all(if unlocked {
            theme::ACCENT
        } else {
            theme::SURFACE_BORDER
        });
    }

    let pose = runtime
        .observation()
        .and_then(|observation| observation.pose.as_ref());
    let threshold = StationConfig::default().visibility_threshold;
    for (dot, mut node, mut color) in &mut dots {
        let Some(keypoint) = pose.map(|pose| pose.get(dot.0)) else {
            node.display = Display::None;
            continue;
        };
        if keypoint.confidence < threshold {
            node.display = Display::None;
            continue;
        }
        node.display = Display::Flex;
        node.left = percent((keypoint.x * 100.0).clamp(0.0, 100.0));
        node.top = percent((keypoint.y * 100.0).clamp(0.0, 100.0));
        let required = KeypointKind::REQUIRED.contains(&dot.0);
        node.width = px(if required { 10.0 } else { 6.0 });
        node.height = px(if required { 10.0 } else { 6.0 });
        color.0 = if required {
            theme::ACCENT
        } else {
            theme::TEXT_FAINT
        };
    }
}

fn install_preview(images: &mut Assets<Image>, preview: &PreviewFrame) -> Handle<Image> {
    let extent = Extent3d {
        width: preview.width,
        height: preview.height,
        depth_or_array_layers: 1,
    };
    images.add(Image::new(
        extent,
        TextureDimension::D2,
        preview.rgba.clone(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    ))
}

#[allow(
    clippy::type_complexity,
    reason = "Bevy 系统的 Query/ParamSet 参数天生复杂，拆类型别名反而更难读"
)]
fn sync_status(
    runtime: Res<PoseRuntime>,
    mut texts: ParamSet<(
        Query<(&mut Text, &mut TextColor), With<StationStatusText>>,
        Query<&mut Text, With<StationHintText>>,
        Query<&mut Text, With<StationCountdownText>>,
        Query<&mut Text, With<StationMetricText>>,
    )>,
    mut progress: Query<&mut Node, With<HoldProgressFill>>,
) {
    let status = runtime.status();
    let config = StationConfig::default();
    let mut fill = 0.0f32;

    let (title, hint, countdown) = match (&status.camera, &status.model) {
        (CameraState::Failed(error), _) => (
            format!("摄像头不可用：{}", error.message_zh()),
            error.guidance_zh(),
            String::new(),
        ),
        (_, ModelState::Failed(reason)) => (
            "离线姿态模型不可用".to_string(),
            format!(
                "{reason}。仍可正常观看 3D 开场示范与中文配音；请重新构建或检查 RAIDEN_POSE_MODEL。"
            ),
            String::new(),
        ),
        (_, ModelState::Loading) => (
            "正在加载离线姿态模型…".to_string(),
            "模型只在本机加载，不会联网。首次加载通常需要 1–2 秒。".to_string(),
            String::new(),
        ),
        (CameraState::Starting, _) => (
            "正在打开摄像头…".to_string(),
            "如果系统弹出摄像头权限提示，请选择允许。".to_string(),
            String::new(),
        ),
        (CameraState::Stopped, _) => (
            "摄像头已停止".to_string(),
            "可点击「重试摄像头」重新开始。".to_string(),
            String::new(),
        ),
        _ => match runtime.station() {
            None => (
                "正在等待第一帧…".to_string(),
                "请站到镜头前，保持自然站立。".to_string(),
                String::new(),
            ),
            Some(snapshot) => match &snapshot.state {
                StationState::Ready { yaw_degrees } => {
                    fill = 1.0;
                    (
                        "站位已确认，可以开始跟练".to_string(),
                        format!(
                            "已连续稳定保持 1.5 秒（前斜角约 {yaw_degrees:.0}°）。点击下方「开始跟练」。"
                        ),
                        String::new(),
                    )
                }
                StationState::Holding { elapsed } => {
                    fill = snapshot.progress;
                    let remaining = config.hold.saturating_sub(*elapsed);
                    (
                        "站位已锁定，请保持不动".to_string(),
                        snapshot
                            .state
                            .to_issue_message_zh()
                            .unwrap_or_else(|| "肩、髋、膝、踝均已稳定可见。".to_string()),
                        format!("还需 {:.1} 秒", remaining.as_secs_f32()),
                    )
                }
                StationState::Waiting(issue) => (
                    issue.message_zh(),
                    issue.hint_zh().to_string(),
                    String::new(),
                ),
            },
        },
    };

    for (mut text, mut color) in &mut texts.p0() {
        if text.as_str() != title {
            **text = title.clone();
        }
        color.0 = if runtime.is_unlocked() {
            theme::ACCENT
        } else if matches!(status.camera, CameraState::Failed(_))
            || matches!(status.model, ModelState::Failed(_))
        {
            theme::DANGER
        } else {
            theme::TEXT_PRIMARY
        };
    }
    for mut text in &mut texts.p1() {
        if text.as_str() != hint {
            **text = hint.clone();
        }
    }
    for mut text in &mut texts.p2() {
        if text.as_str() != countdown {
            **text = countdown.clone();
        }
    }

    let visible = runtime
        .station()
        .map(|snapshot| snapshot.visible_required)
        .unwrap_or(0);
    let yaw = runtime
        .station()
        .and_then(|snapshot| snapshot.yaw_degrees)
        .map(|yaw| format!("前斜角 {yaw:.0}°"))
        .unwrap_or_else(|| "前斜角 --".to_string());
    let (inference_fps, latency_ms, frame_seconds) = runtime
        .observation()
        .map(|observation| {
            (
                observation.inference_fps,
                observation.latency_ms,
                observation.timestamp.as_secs_f32(),
            )
        })
        .unwrap_or((status.inference_fps, 0.0, 0.0));
    let metric = format!(
        "采集 {:.1} FPS · 推理 {inference_fps:.1} FPS（单帧 {latency_ms:.0} ms）· 可见关键点 {visible}/8 · {yaw} · 帧 {frame_seconds:.2}s",
        status.capture_fps
    );
    for mut text in &mut texts.p3() {
        if text.as_str() != metric {
            **text = metric.clone();
        }
    }
    for mut node in &mut progress {
        node.width = percent((fill * 100.0).clamp(0.0, 100.0));
    }
}

fn sync_start_button(
    runtime: Res<PoseRuntime>,
    mut commands: Commands,
    buttons: Query<(Entity, Has<InteractionDisabled>), With<StartWorkoutButton>>,
    mut labels: Query<&mut Text, With<StartWorkoutLabel>>,
) {
    let unlocked = runtime.is_unlocked();
    let label = if unlocked {
        "开始跟练"
    } else {
        "开始跟练（等待站位确认）"
    };
    for mut text in &mut labels {
        if text.as_str() != label {
            **text = label.to_string();
        }
    }
    for (entity, disabled) in &buttons {
        if unlocked && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !unlocked && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        }
    }
}

trait StationStateMessage {
    fn to_issue_message_zh(&self) -> Option<String>;
}

impl StationStateMessage for StationState {
    fn to_issue_message_zh(&self) -> Option<String> {
        match self {
            StationState::Waiting(issue) => Some(issue.message_zh()),
            _ => None,
        }
    }
}

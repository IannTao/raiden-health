//! Live workout screen: rep counter, target, pause guidance and the post-set
//! summary. The deterministic rules live in `raiden-squat`; this screen only
//! renders `WorkoutState` and forwards the two user actions.

use std::sync::Arc;

use bevy::asset::RenderAssetUsages;
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::observe;

use crate::pose::{CameraState, PoseRuntime, PreviewFrame};
use crate::screens::Screen;
use crate::session::AppSession;
use crate::voice;
use crate::workout::WorkoutState;
use crate::{theme, ui};
use raiden_pose::keypoint::KeypointKind;
use raiden_squat::SetEndReason;

#[derive(Component)]
struct WorkoutPreviewImage;

#[derive(Component)]
struct WorkoutPreviewPlaceholder;

#[derive(Component)]
struct WorkoutPoseDot(KeypointKind);

#[derive(Component)]
struct LivePanel;

#[derive(Component)]
struct SummaryPanel;

#[derive(Component)]
struct WorkoutHeaderTitle;

#[derive(Component)]
struct RepText;

#[derive(Component)]
struct ProgressFill;

#[derive(Component)]
struct StatusText;

#[derive(Component)]
struct GuidanceText;

#[derive(Component)]
struct MetricText;

#[derive(Component)]
struct SummaryTitle;

#[derive(Component)]
struct SummaryReps;

#[derive(Component)]
struct AdviceText(usize);

#[derive(Component)]
struct EndSetButton;

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(Screen::WorkoutPreview), setup)
        .add_systems(
            Update,
            (sync_preview, sync_live, sync_summary, sync_header)
                .chain()
                .run_if(in_state(Screen::WorkoutPreview)),
        );
}

fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    session: Res<AppSession>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if !session.can_start_workout() {
        next_screen.set(Screen::SafetyGate);
        return;
    }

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
            DespawnOnExit(Screen::WorkoutPreview),
        ))
        .with_children(|root| {
            root.spawn(Node {
                width: percent(100),
                max_width: px(1080),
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
                    row.spawn(Node {
                        flex_grow: 1.0,
                        flex_direction: FlexDirection::Column,
                        row_gap: px(14),
                        ..default()
                    })
                    .with_children(|column| {
                        spawn_live_panel(column);
                        spawn_summary_panel(column);
                    });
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
                    ui::text("RAIDEN HEALTH · 跟练", 13.0, theme::ACCENT),
                    (
                        ui::text("哑铃高脚杯深蹲 · 本组进行中", 30.0, theme::TEXT_PRIMARY),
                        WorkoutHeaderTitle,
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
                WorkoutPreviewImage,
            ));
            preview.spawn((
                ui::text("正在读取画面…", 17.0, theme::TEXT_MUTED),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0),
                    top: px(170),
                    width: percent(100),
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                TextLayout::justify(Justify::Center),
                WorkoutPreviewPlaceholder,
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
                    WorkoutPoseDot(kind),
                ));
            }
        });
}

fn spawn_live_panel(parent: &mut ChildSpawnerCommands<'_>) {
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
            LivePanel,
        ))
        .with_children(|panel| {
            panel.spawn(ui::text("有效次数 / 目标次数", 15.0, theme::TEXT_MUTED));
            panel.spawn((ui::text("0 / 10", 54.0, theme::TEXT_PRIMARY), RepText));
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
                    ProgressFill,
                )],
            ));
            panel.spawn((
                ui::text("正在等待画面…", 20.0, theme::TEXT_PRIMARY),
                StatusText,
            ));
            panel.spawn((ui::paragraph("", 14.0, theme::WARNING), GuidanceText));
            panel.spawn((ui::text("", 12.0, theme::TEXT_FAINT), MetricText));
            panel.spawn(ui::divider());
            panel.spawn((
                ui::button(
                    "结束本组",
                    17.0,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                ),
                EndSetButton,
                observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                    state.end_set();
                }),
            ));
            panel.spawn(ui::paragraph(
                "下蹲过最低点后站回直立算 1 次。肩、髋、膝、踝任意一处离开画面超过 \
                 2 秒，计数会暂停并给出一次站位引导；回到画面后自动继续。",
                13.0,
                theme::TEXT_MUTED,
            ));
        });
}

fn spawn_summary_panel(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_direction: FlexDirection::Column,
                row_gap: px(12),
                padding: UiRect::all(px(24)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
            SummaryPanel,
        ))
        .with_children(|panel| {
            panel.spawn(ui::text("本组总结", 15.0, theme::ACCENT));
            panel.spawn((
                ui::text("本组已结束", 28.0, theme::TEXT_PRIMARY),
                SummaryTitle,
            ));
            panel.spawn((ui::text("", 16.0, theme::TEXT_MUTED), SummaryReps));
            panel.spawn(ui::divider());
            panel.spawn(ui::text("下蹲深度", 14.0, theme::ACCENT));
            panel.spawn((ui::paragraph("", 15.0, theme::TEXT_PRIMARY), AdviceText(0)));
            panel.spawn(ui::text("膝盖方向", 14.0, theme::ACCENT));
            panel.spawn((ui::paragraph("", 15.0, theme::TEXT_PRIMARY), AdviceText(1)));
            panel.spawn(ui::text("下 / 上节奏", 14.0, theme::ACCENT));
            panel.spawn((ui::paragraph("", 15.0, theme::TEXT_PRIMARY), AdviceText(2)));
            panel.spawn(ui::divider());
            panel.spawn((
                ui::button("再练一组", 17.0, ui::ButtonPalette::primary(), percent(100)),
                observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                    state.restart();
                }),
            ));
            panel.spawn((
                ui::button(
                    "返回首页",
                    17.0,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                ),
                observe(
                    |_: On<PointerClick>, mut next_screen: ResMut<NextState<Screen>>| {
                        next_screen.set(Screen::Home);
                    },
                ),
            ));
            panel.spawn(ui::paragraph(
                "以上只是本组动作的温和提醒，不替代专业指导；如有疼痛或不适请立即停止。",
                13.0,
                theme::TEXT_MUTED,
            ));
        });
}

#[allow(clippy::type_complexity)]
fn sync_preview(
    runtime: Res<PoseRuntime>,
    mut images: ResMut<Assets<Image>>,
    mut preview_nodes: Query<&mut ImageNode, With<WorkoutPreviewImage>>,
    mut overlays: ParamSet<(
        Query<(&mut Text, &mut Node), With<WorkoutPreviewPlaceholder>>,
        Query<(&WorkoutPoseDot, &mut Node, &mut BackgroundColor), With<WorkoutPoseDot>>,
    )>,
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

    let placeholder_text = match &runtime.status().camera {
        CameraState::Failed(error) => format!("{}\n{}", error.message_zh(), error.guidance_zh()),
        CameraState::Starting => "正在打开摄像头…".to_string(),
        _ if runtime.preview().is_some() => String::new(),
        _ => "正在等待摄像头画面…".to_string(),
    };
    for (mut text, mut node) in &mut overlays.p0() {
        if text.as_str() != placeholder_text {
            **text = placeholder_text.clone();
        }
        node.display = if placeholder_text.is_empty() {
            Display::None
        } else {
            Display::Flex
        };
    }

    let pose = runtime
        .observation()
        .and_then(|observation| observation.pose.as_ref());
    let threshold = raiden_pose::station::StationConfig::default().visibility_threshold;
    for (dot, mut node, mut color) in &mut overlays.p1() {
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

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn sync_live(
    runtime: Res<PoseRuntime>,
    state: Res<WorkoutState>,
    mut nodes: ParamSet<(
        Query<&mut Node, With<LivePanel>>,
        Query<&mut Node, With<SummaryPanel>>,
        Query<&mut Node, With<ProgressFill>>,
    )>,
    mut texts: ParamSet<(
        Query<&mut Text, With<RepText>>,
        Query<(&mut Text, &mut TextColor), With<StatusText>>,
        Query<&mut Text, With<GuidanceText>>,
        Query<&mut Text, With<MetricText>>,
    )>,
    buttons: Query<(Entity, Has<InteractionDisabled>), With<EndSetButton>>,
    mut commands: Commands,
) {
    let summary = state.summary().is_some();
    for (entity, disabled) in &buttons {
        if summary && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        } else if !summary && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        }
    }
    for mut node in &mut nodes.p0() {
        node.display = if summary {
            Display::None
        } else {
            Display::Flex
        };
    }
    for mut node in &mut nodes.p1() {
        node.display = if summary {
            Display::Flex
        } else {
            Display::None
        };
    }
    if summary {
        return;
    }

    let reps = state.reps();
    let target = state.target_reps();
    let rep_label = format!("{reps} / {target}");
    for mut text in &mut texts.p0() {
        if text.as_str() != rep_label {
            **text = rep_label.clone();
        }
    }
    let progress = if target == 0 {
        0.0
    } else {
        reps as f32 / target as f32
    };
    for mut node in &mut nodes.p2() {
        node.width = percent((progress * 100.0).clamp(0.0, 100.0));
    }

    let camera_failed = matches!(runtime.status().camera, CameraState::Failed(_));
    let (status, color) = if camera_failed {
        ("摄像头不可用 · 计数已停止".to_string(), theme::DANGER)
    } else if state.is_paused() {
        ("计数已暂停 · 请调整站位".to_string(), theme::WARNING)
    } else if runtime.observation().is_none() {
        ("正在读取画面…".to_string(), theme::TEXT_MUTED)
    } else {
        ("计数中 · 站稳后下蹲".to_string(), theme::ACCENT)
    };
    for (mut text, mut text_color) in &mut texts.p1() {
        if text.as_str() != status {
            **text = status.clone();
        }
        text_color.0 = color;
    }

    let guidance_text = if let CameraState::Failed(error) = &runtime.status().camera {
        error.guidance_zh()
    } else if state.is_paused() {
        state
            .guidance()
            .unwrap_or("请让肩膀、髋部、膝盖和脚踝重新完整进入画面。")
            .to_string()
    } else {
        "肩、髋、膝、踝保持入镜；下蹲过最低点后站直算 1 次。".to_string()
    };
    for mut text in &mut texts.p2() {
        if text.as_str() != guidance_text {
            **text = guidance_text.clone();
        }
    }

    let empty_pose = raiden_pose::Pose::default();
    let (capture_fps, inference_fps, latency_ms, visible) = runtime
        .observation()
        .map(|observation| {
            let missing = raiden_pose::station::missing_required(
                observation.pose.as_ref().unwrap_or(&empty_pose),
                raiden_pose::station::StationConfig::default().visibility_threshold,
            );
            (
                runtime.status().capture_fps,
                observation.inference_fps,
                observation.latency_ms,
                8usize.saturating_sub(missing.len()),
            )
        })
        .unwrap_or((
            runtime.status().capture_fps,
            runtime.status().inference_fps,
            0.0,
            0,
        ));
    let metric = format!(
        "采集 {capture_fps:.1} FPS · 推理 {inference_fps:.1} FPS（单帧 {latency_ms:.0} ms）· 可见关键点 {visible}/8 · 下蹲幅度 {:.0}%",
        (state.depth() * 100.0).clamp(0.0, 150.0)
    );
    for mut text in &mut texts.p3() {
        if text.as_str() != metric {
            **text = metric.clone();
        }
    }
}

#[allow(clippy::type_complexity)]
fn sync_summary(
    state: Res<WorkoutState>,
    mut texts: ParamSet<(
        Query<&mut Text, With<SummaryTitle>>,
        Query<&mut Text, With<SummaryReps>>,
        Query<(&AdviceText, &mut Text)>,
    )>,
) {
    let Some(summary) = state.summary() else {
        return;
    };
    let title = match summary.reason {
        SetEndReason::TargetReached => "本组完成 · 已达到目标次数",
        SetEndReason::Manual => "本组已提前结束",
    };
    for mut text in &mut texts.p0() {
        if text.as_str() != title {
            **text = title.to_string();
        }
    }
    let rep_line = format!(
        "有效次数 {} 次，目标 {} 次。下蹲深度较充分 {} 次，膝盖向内靠拢倾向 {} 次，下放偏快 {} 次。",
        summary.reps,
        summary.target_reps,
        summary.depth.sufficient,
        summary.valgus.tendency_reps,
        summary.tempo.fast_descent_reps
    );
    for mut text in &mut texts.p1() {
        if text.as_str() != rep_line {
            **text = rep_line.clone();
        }
    }
    for (slot, mut text) in &mut texts.p2() {
        let line = summary.advice[slot.0].clone();
        if text.as_str() != line {
            **text = line;
        }
    }
}

fn sync_header(state: Res<WorkoutState>, mut titles: Query<&mut Text, With<WorkoutHeaderTitle>>) {
    let label = if state.summary().is_some() {
        "哑铃高脚杯深蹲 · 本组总结"
    } else {
        "哑铃高脚杯深蹲 · 本组进行中"
    };
    for mut text in &mut titles {
        if text.as_str() != label {
            **text = label.to_string();
        }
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

//! Live workout screen: set progress, rep counter, the single live cue, the
//! pause state and the two emergency controls. The deterministic rules live in
//! `raiden-squat`, `raiden-cue` and `raiden-domain`; this screen only renders
//! `WorkoutState` and forwards user actions to the one interrupt entry point.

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
use crate::voice::{self, VoiceRuntime};
use crate::workout::{Interrupt, WorkoutState, interrupt_training};
use crate::{theme, ui};
use raiden_pose::keypoint::KeypointKind;

#[derive(Component)]
struct WorkoutPreviewImage;

#[derive(Component)]
struct WorkoutPreviewPlaceholder;

#[derive(Component)]
struct WorkoutPoseDot(KeypointKind);

#[derive(Component)]
struct LivePanel;

#[derive(Component)]
struct PauseOverlay;

#[derive(Component)]
struct CompleteOverlay;

#[derive(Component)]
struct WorkoutHeaderTitle;

#[derive(Component)]
struct HeaderSetText;

#[derive(Component)]
struct RepText;

#[derive(Component)]
struct ProgressFill;

#[derive(Component)]
struct StatusText;

#[derive(Component)]
struct GuidanceText;

#[derive(Component)]
struct LiveCueText;

#[derive(Component)]
struct MetricText;

#[derive(Component)]
struct PauseButtonLabel;

#[derive(Component)]
struct EndSetButton;

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(Screen::WorkoutPreview), setup)
        .add_systems(
            Update,
            (
                sync_preview,
                sync_live,
                sync_overlays,
                sync_header,
                sync_pause_label,
            )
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
                    });
                });
            });
            spawn_pause_overlay(root);
            spawn_complete_overlay(root);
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
                    (
                        ui::text("RAIDEN HEALTH · 跟练", 13.0, theme::ACCENT),
                        HeaderSetText
                    ),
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

            // Exactly one live cue can occupy this line.
            panel.spawn((
                Node {
                    width: percent(100),
                    padding: UiRect::axes(px(14), px(12)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(12)),
                    ..default()
                },
                BackgroundColor(theme::SURFACE_ALT),
                BorderColor::all(theme::SURFACE_BORDER),
                children![(
                    ui::paragraph("暂无提示，保持稳定节奏。", 17.0, theme::TEXT_MUTED),
                    LiveCueText,
                )],
            ));

            panel.spawn((ui::paragraph("", 14.0, theme::WARNING), GuidanceText));
            panel.spawn((ui::text("", 12.0, theme::TEXT_FAINT), MetricText));
            panel.spawn(ui::divider());
            panel
                .spawn(Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    column_gap: px(10),
                    ..default()
                })
                .with_children(|controls| {
                    controls.spawn((
                        ui::button_marked(
                            "暂停",
                            17.0,
                            ui::ButtonPalette::secondary(),
                            percent(50),
                            PauseButtonLabel,
                        ),
                        observe(
                            |_: On<PointerClick>,
                             mut state: ResMut<WorkoutState>,
                             mut voice: ResMut<VoiceRuntime>,
                             mut commands: Commands| {
                                interrupt_training(
                                    &mut state,
                                    &mut voice,
                                    &mut commands,
                                    Interrupt::Pause,
                                );
                            },
                        ),
                    ));
                    controls.spawn((
                    ui::button(
                        "结束训练",
                        17.0,
                        ui::ButtonPalette::secondary(),
                        percent(50),
                    ),
                    observe(
                        |_: On<PointerClick>,
                         mut state: ResMut<WorkoutState>,
                         mut voice: ResMut<VoiceRuntime>,
                         mut commands: Commands,
                         mut next_screen: ResMut<NextState<Screen>>| {
                            interrupt_training(
                                &mut state,
                                &mut voice,
                                &mut commands,
                                Interrupt::End,
                            );
                            next_screen.set(Screen::Home);
                        },
                    ),
                ));
                });
            panel.spawn((
                Node {
                    width: percent(100),
                    padding: UiRect::axes(px(14), px(10)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(12)),
                    ..default()
                },
                BackgroundColor(theme::SURFACE_ALT),
                BorderColor::all(theme::SURFACE_BORDER),
                children![(
                    ui::text("Space 暂停 / 继续 · Esc 结束训练", 13.0, theme::TEXT_MUTED),
                    TextLayout::justify(Justify::Center),
                )],
            ));
            panel.spawn((
                ui::button(
                    "结束本组",
                    16.0,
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
                 2 秒，计数会暂停并给出一次站位引导；回到画面后自动继续。每组结束后\
                 自动进入组间休息。",
                13.0,
                theme::TEXT_MUTED,
            ));
        });
}

fn spawn_pause_overlay(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: px(0),
                top: px(0),
                width: percent(100),
                height: percent(100),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.03, 0.04, 0.88)),
            PauseOverlay,
        ))
        .with_children(|overlay| {
            overlay
                .spawn((
                    Node {
                        width: px(420),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(14),
                        padding: UiRect::all(px(28)),
                        border: UiRect::all(px(1)),
                        border_radius: BorderRadius::all(px(20)),
                        ..default()
                    },
                    BackgroundColor(theme::SURFACE),
                    BorderColor::all(theme::SURFACE_BORDER),
                ))
                .with_children(|card| {
                    card.spawn(ui::text("训练已暂停", 32.0, theme::TEXT_PRIMARY));
                    card.spawn(ui::paragraph(
                        "计次、组间倒计时和语音都已停下。继续后从当前站姿重新开始，\
                         暂停期间的动作不会补算。",
                        15.0,
                        theme::TEXT_MUTED,
                    ));
                    card.spawn((
                        ui::button("继续训练", 17.0, ui::ButtonPalette::primary(), percent(100)),
                        observe(
                            |_: On<PointerClick>,
                             mut state: ResMut<WorkoutState>,
                             mut voice: ResMut<VoiceRuntime>,
                             mut commands: Commands| {
                                interrupt_training(
                                    &mut state,
                                    &mut voice,
                                    &mut commands,
                                    Interrupt::Pause,
                                );
                            },
                        ),
                    ));
                    card.spawn((
                        ui::button(
                            "结束训练",
                            17.0,
                            ui::ButtonPalette::secondary(),
                            percent(100),
                        ),
                        observe(
                            |_: On<PointerClick>,
                             mut state: ResMut<WorkoutState>,
                             mut voice: ResMut<VoiceRuntime>,
                             mut commands: Commands,
                             mut next_screen: ResMut<NextState<Screen>>| {
                                interrupt_training(
                                    &mut state,
                                    &mut voice,
                                    &mut commands,
                                    Interrupt::End,
                                );
                                next_screen.set(Screen::Home);
                            },
                        ),
                    ));
                });
        });
}

fn spawn_complete_overlay(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: px(0),
                top: px(0),
                width: percent(100),
                height: percent(100),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.03, 0.04, 0.88)),
            CompleteOverlay,
        ))
        .with_children(|overlay| {
            overlay
                .spawn((
                    Node {
                        width: px(460),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(14),
                        padding: UiRect::all(px(28)),
                        border: UiRect::all(px(1)),
                        border_radius: BorderRadius::all(px(20)),
                        ..default()
                    },
                    BackgroundColor(theme::SURFACE),
                    BorderColor::all(theme::SURFACE_BORDER),
                ))
                .with_children(|card| {
                    card.spawn(ui::text("3 组训练完成", 32.0, theme::TEXT_PRIMARY));
                    card.spawn(ui::paragraph(
                        "本次训练的三组都已完成。每组结束后都进入过组间休息；\
                         如有疼痛或不适请立即停止。",
                        15.0,
                        theme::TEXT_MUTED,
                    ));
                    card.spawn((
                        ui::button(
                            "返回首页",
                            17.0,
                            ui::ButtonPalette::primary(),
                            percent(100),
                        ),
                        observe(
                            |_: On<PointerClick>,
                             mut state: ResMut<WorkoutState>,
                             mut next_screen: ResMut<NextState<Screen>>| {
                                state.reset_session();
                                next_screen.set(Screen::Home);
                            },
                        ),
                    ));
                });
        });
}

#[allow(
    clippy::type_complexity,
    reason = "Bevy 系统的 Query/ParamSet 参数天生复杂，拆类型别名反而更难读"
)]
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

#[allow(
    clippy::type_complexity,
    reason = "Bevy 系统的 Query/ParamSet 参数天生复杂，拆类型别名反而更难读"
)]
fn sync_live(
    runtime: Res<PoseRuntime>,
    state: Res<WorkoutState>,
    voice: Res<VoiceRuntime>,
    mut nodes: Query<&mut Node, With<ProgressFill>>,
    mut texts: ParamSet<(
        Query<&mut Text, With<RepText>>,
        Query<(&mut Text, &mut TextColor), With<StatusText>>,
        Query<&mut Text, With<GuidanceText>>,
        Query<&mut Text, With<MetricText>>,
        Query<(&mut Text, &mut TextColor), With<LiveCueText>>,
    )>,
    buttons: Query<(Entity, Has<InteractionDisabled>), With<EndSetButton>>,
    mut commands: Commands,
) {
    let can_end_set = state.stage_is_active() && !state.is_paused();
    for (entity, disabled) in &buttons {
        if !can_end_set && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        } else if can_end_set && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        }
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
    for mut node in &mut nodes {
        node.width = percent((progress * 100.0).clamp(0.0, 100.0));
    }

    let camera_failed = matches!(runtime.status().camera, CameraState::Failed(_));
    let (status, color) = if state.is_complete() {
        ("3 组已完成 · 训练结束".to_string(), theme::ACCENT)
    } else if state.is_paused() {
        (
            "训练已暂停 · 计次与倒计时已停止".to_string(),
            theme::WARNING,
        )
    } else if camera_failed {
        ("摄像头不可用 · 计数已停止".to_string(), theme::DANGER)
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
        error.guidance_zh().to_string()
    } else if state.is_paused() {
        "按 Space 或「继续训练」恢复；暂停期间的动作不会补算。".to_string()
    } else {
        state.guidance().unwrap_or("").to_string()
    };
    for mut text in &mut texts.p2() {
        if text.as_str() != guidance_text {
            **text = guidance_text.clone();
        }
    }

    let cue = state.live_cue();
    let (cue_text, cue_color) = match cue {
        Some(cue) => (cue.text.to_string(), theme::ACCENT),
        None if state.is_paused() => ("训练已暂停，提示已收起。".to_string(), theme::TEXT_MUTED),
        None => ("暂无提示，保持稳定节奏。".to_string(), theme::TEXT_MUTED),
    };
    for (mut text, mut text_color) in &mut texts.p4() {
        if text.as_str() != cue_text {
            **text = cue_text.clone();
        }
        text_color.0 = cue_color;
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
        "采集 {capture_fps:.1} FPS · 推理 {inference_fps:.1} FPS（单帧 {latency_ms:.0} ms）· 可见关键点 {visible}/8 · 下蹲幅度 {:.0}%{}",
        (state.depth() * 100.0).clamp(0.0, 150.0),
        voice
            .last_live_latency_ms()
            .map(|milliseconds| format!(" · 提示延迟 {milliseconds:.0} ms"))
            .unwrap_or_default()
    );
    for mut text in &mut texts.p3() {
        if text.as_str() != metric {
            **text = metric.clone();
        }
    }
}

fn sync_overlays(
    state: Res<WorkoutState>,
    mut pause: Query<&mut Node, (With<PauseOverlay>, Without<CompleteOverlay>)>,
    mut complete: Query<&mut Node, (With<CompleteOverlay>, Without<PauseOverlay>)>,
) {
    for mut node in &mut pause {
        node.display = if state.is_paused() {
            Display::Flex
        } else {
            Display::None
        };
    }
    for mut node in &mut complete {
        node.display = if state.is_complete() {
            Display::Flex
        } else {
            Display::None
        };
    }
}

fn sync_header(
    state: Res<WorkoutState>,
    mut titles: Query<&mut Text, (With<WorkoutHeaderTitle>, Without<HeaderSetText>)>,
    mut sets: Query<&mut Text, (With<HeaderSetText>, Without<WorkoutHeaderTitle>)>,
) {
    let label = if state.is_complete() {
        "哑铃高脚杯深蹲 · 训练完成"
    } else if state.is_paused() {
        "哑铃高脚杯深蹲 · 已暂停"
    } else {
        "哑铃高脚杯深蹲 · 本组进行中"
    };
    for mut text in &mut titles {
        if text.as_str() != label {
            **text = label.to_string();
        }
    }
    let set_label = format!(
        "RAIDEN HEALTH · 第 {} / {} 组",
        state.current_set(),
        state.total_sets()
    );
    for mut text in &mut sets {
        if text.as_str() != set_label {
            **text = set_label.clone();
        }
    }
}

fn sync_pause_label(
    state: Res<WorkoutState>,
    mut labels: Query<&mut Text, With<PauseButtonLabel>>,
) {
    let label = if state.is_paused() {
        "继续训练"
    } else {
        "暂停"
    };
    for mut text in &mut labels {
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

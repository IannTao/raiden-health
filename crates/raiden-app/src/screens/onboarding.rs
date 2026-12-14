//! First-run device check (#38).
//!
//! Shown once, after the safety gate, for about thirty seconds: camera
//! picture, one voice preview sentence, and a static placement diagram. The
//! step order, the skip rule and the camera/voice decisions live in
//! [`crate::onboarding`]; this module only renders them and writes the
//! `onboarding.done` marker (finish and skip both count) through the shared
//! [`persist`] path.
//!
//! The page deliberately reuses the faults and labels #30/#36/#37 already
//! publish — the Windows privacy route, the capture statistics line, the
//! engine label and the 「离线语音不可用」 note — so a first-time user reads
//! the same words here and in the settings centre.

use std::sync::Arc;

use bevy::asset::RenderAssetUsages;
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::observe;
use raiden_voice::StopReason;

use super::Screen;
use super::settings_camera::{REFRESH_DEVICES_LABEL, capture_stats_line, scan_listing};
use super::settings_voice::{PREVIEW_MUTED, PREVIEW_PLAYING, PREVIEW_UNAVAILABLE, TEXT_ONLY_NOTE};
use crate::onboarding::{self, OnboardingFlow, OnboardingStep, VoiceStepState};
use crate::pose::devices::CameraListing;
use crate::pose::{PoseRuntime, PreviewFrame};
use crate::session::{AppSession, SaveStatus, SessionStoreResource, persist};
use crate::voice::{self, PreviewDecision, VoiceRuntime};
use crate::{theme, ui};

/// The 试听 button; the sentence itself comes from the voice coach.
pub const PREVIEW_BUTTON_LABEL: &str = "试听一句";
/// Shown inside the camera box when there is nothing to preview yet.
pub const NO_PREVIEW_PLACEHOLDER: &str = "没有可预览的画面";

#[derive(Resource, Debug, Default)]
struct OnboardingFlowState(OnboardingFlow);

/// This visit's enumeration result, refreshed on entry and by the retry
/// button. Cleared with the page.
#[derive(Resource, Debug, Default)]
struct OnboardingCameraScan(CameraListing);

/// Last 试听 feedback, mirrored from #37's decision.
#[derive(Resource, Debug, Default)]
struct OnboardingNotice(String);

#[derive(Component, Clone, Copy)]
struct StepPanel(OnboardingStep);

#[derive(Component, Clone, Copy)]
struct StepChip(OnboardingStep);

#[derive(Component, Clone, Copy)]
struct StepChipLabel(OnboardingStep);

#[derive(Component)]
struct ProgressText;

#[derive(Component)]
struct CameraPreviewImage;

#[derive(Component)]
struct CameraPreviewPlaceholder;

/// One camera-step line; a single query keeps the mutable `Text` access
/// disjoint.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum CameraText {
    Stats,
    Notice,
}

/// One voice-step line, same idea as [`CameraText`].
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum VoiceText {
    Engine,
    Hint,
    Notice,
}

#[derive(Component, Clone, Copy)]
struct VoicePreviewButton;

#[derive(Component)]
struct BackButton;

#[derive(Component)]
struct NextButtonLabel;

pub fn plugin(app: &mut App) {
    app.init_resource::<OnboardingFlowState>()
        .init_resource::<OnboardingCameraScan>()
        .init_resource::<OnboardingNotice>()
        .add_systems(OnEnter(Screen::Onboarding), setup)
        .add_systems(OnExit(Screen::Onboarding), teardown)
        .add_systems(
            Update,
            (
                poll_runtime,
                drive_camera_preview,
                sync_preview,
                sync_camera_step,
                sync_voice_step,
                sync_voice_preview_button,
                sync_flow_ui,
                sync_step_bar,
            )
                .chain()
                .run_if(in_state(Screen::Onboarding)),
        );
}

fn setup(
    mut commands: Commands,
    mut flow: ResMut<OnboardingFlowState>,
    mut scan: ResMut<OnboardingCameraScan>,
    mut notice: ResMut<OnboardingNotice>,
) {
    flow.0.reset();
    notice.0.clear();
    scan.0 = scan_listing();
    info!(
        "首次设备初检：摄像头枚举 {} 台（{}）",
        scan.0.devices.len(),
        scan.0
            .error
            .as_ref()
            .map_or("枚举正常", raiden_pose::camera::CameraError::message_zh)
    );

    commands
        .spawn((
            ui::screen_root(),
            BackgroundColor(theme::BACKGROUND),
            DespawnOnExit(Screen::Onboarding),
        ))
        .with_children(|root| {
            // Fixed card: only the step content scrolls, so 「下一步」 and
            // 「稍后跳过」 stay on screen on the first paint of every step.
            root.spawn((
                Node {
                    width: percent(100),
                    max_width: px(900),
                    max_height: percent(100),
                    min_height: px(0),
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
                // Header: brand, the three-step bar and the always-visible
                // 「稍后跳过」 from the UI spec's M0-3 layout.
                card.spawn((
                    Node {
                        width: percent(100),
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        column_gap: px(16),
                        ..default()
                    },
                    children![
                        (
                            Node {
                                flex_direction: FlexDirection::Column,
                                row_gap: px(2),
                                flex_shrink: 0.0,
                                ..default()
                            },
                            children![
                                ui::text("RAIDEN HEALTH", 13.0, theme::ACCENT),
                                ui::text(onboarding::CARD_LABEL, 12.0, theme::TEXT_FAINT),
                            ],
                        ),
                        step_bar(flow.0),
                        (
                            Node {
                                flex_direction: FlexDirection::Column,
                                align_items: AlignItems::FlexEnd,
                                row_gap: px(4),
                                flex_shrink: 0.0,
                                ..default()
                            },
                            children![skip_button(), progress_label(flow.0)],
                        ),
                    ],
                ));

                card.spawn(ui::paragraph(onboarding::TITLE, 30.0, theme::TEXT_PRIMARY));
                card.spawn(ui::paragraph(onboarding::INTRO, 15.0, theme::TEXT_MUTED));
                card.spawn(ui::paragraph(
                    onboarding::SKIP_HINT,
                    12.5,
                    theme::TEXT_FAINT,
                ));
                card.spawn(ui::divider());

                card.spawn((
                    Node {
                        width: percent(100),
                        flex_grow: 1.0,
                        min_height: px(0),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(16),
                        overflow: Overflow::scroll_y(),
                        ..default()
                    },
                    ScrollPosition::default(),
                    ui::ScrollableRoot,
                ))
                .with_children(|panels| {
                    spawn_camera_panel(panels);
                    spawn_voice_panel(panels);
                    spawn_placement_panel(panels);
                });

                card.spawn(ui::divider());
                spawn_footer(card);
                card.spawn((
                    ui::text(onboarding::FOOTER_NOTE, 12.5, theme::TEXT_FAINT),
                    TextLayout::justify(Justify::Center),
                ));
            });
        });
}

/// Horizontal three-step bar; the active chip follows the flow cursor.
fn step_bar(flow: OnboardingFlow) -> impl Bundle {
    (
        Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: px(8),
            ..default()
        },
        children![
            step_chip(OnboardingStep::Camera, flow),
            step_chip(OnboardingStep::Voice, flow),
            step_chip(OnboardingStep::Placement, flow),
        ],
    )
}

fn step_chip(step: OnboardingStep, flow: OnboardingFlow) -> impl Bundle {
    let active = flow.step() == step;
    (
        Node {
            padding: UiRect::axes(px(10), px(5)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(999)),
            ..default()
        },
        BackgroundColor(if active {
            theme::ACCENT.with_alpha(0.16)
        } else {
            theme::SURFACE_ALT
        }),
        BorderColor::all(if active {
            theme::ACCENT
        } else {
            theme::SURFACE_BORDER
        }),
        StepChip(step),
        children![(
            ui::text(
                format!("{} {}", step.number(), step.short_label()),
                12.5,
                if active {
                    theme::ACCENT
                } else {
                    theme::TEXT_FAINT
                },
            ),
            StepChipLabel(step),
        )],
    )
}

fn progress_label(flow: OnboardingFlow) -> impl Bundle {
    (
        ui::text(flow.progress_label(), 12.0, theme::TEXT_FAINT),
        ProgressText,
    )
}

/// 「稍后跳过（直达首页）」, pinned to the top-right of every step.
fn skip_button() -> impl Bundle {
    (
        ui::button(
            onboarding::SKIP_LABEL,
            13.0,
            ui::ButtonPalette::secondary(),
            px(190),
        ),
        observe(
            |_: On<PointerClick>,
             mut session: ResMut<AppSession>,
             store: Res<SessionStoreResource>,
             mut status: ResMut<SaveStatus>,
             mut next_screen: ResMut<NextState<Screen>>| {
                mark_seen(&mut session, &store, &mut status);
                info!("首次设备初检：已跳过，之后不再自动出现");
                next_screen.set(Screen::Home);
            },
        ),
    )
}

/// Left control column + right guidance column, as the UI spec's M0-3 layout
/// asks: the live preview / preview button stays on the left, the plain
/// troubleshooting path on the right.
fn step_columns(
    panel: &mut ChildSpawnerCommands<'_>,
    left: impl FnOnce(&mut ChildSpawnerCommands<'_>),
    right: impl FnOnce(&mut ChildSpawnerCommands<'_>),
) {
    panel
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            column_gap: px(18),
            align_items: AlignItems::FlexStart,
            ..default()
        })
        .with_children(|row| {
            row.spawn(Node {
                flex_grow: 1.0,
                min_width: px(0),
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                ..default()
            })
            .with_children(left);
            row.spawn(Node {
                width: px(300),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                ..default()
            })
            .with_children(right);
        });
}

fn spawn_camera_panel(parent: &mut ChildSpawnerCommands<'_>) {
    step_panel(parent, OnboardingStep::Camera, |panel| {
        panel.spawn(ui::paragraph(
            onboarding::CAMERA_STEP_BODY,
            15.0,
            theme::TEXT_MUTED,
        ));
        step_columns(
            panel,
            |left| {
                left.spawn((
                    Node {
                        width: percent(100),
                        height: px(240),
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
                        ui::text("正在检测本机摄像头…", 15.0, theme::TEXT_MUTED),
                        Node {
                            position_type: PositionType::Absolute,
                            left: px(24),
                            right: px(24),
                            top: px(100),
                            justify_content: JustifyContent::Center,
                            ..default()
                        },
                        TextLayout::justify(Justify::Center),
                        CameraPreviewPlaceholder,
                    ));
                });
                left.spawn((ui::text("", 13.0, theme::TEXT_MUTED), CameraText::Stats));
            },
            |right| {
                right.spawn((
                    ui::paragraph("", 13.5, theme::TEXT_MUTED),
                    CameraText::Notice,
                ));
                right.spawn((
                    ui::button(
                        REFRESH_DEVICES_LABEL,
                        14.0,
                        ui::ButtonPalette::secondary(),
                        percent(100),
                    ),
                    observe(
                        |_: On<PointerClick>,
                         mut scan: ResMut<OnboardingCameraScan>,
                         mut runtime: ResMut<PoseRuntime>| {
                            scan.0 = scan_listing();
                            runtime.stop();
                        },
                    ),
                ));
                right.spawn(ui::paragraph(
                    onboarding::CAMERA_STEP_READY_HINT,
                    12.5,
                    theme::TEXT_FAINT,
                ));
            },
        );
    });
}

fn spawn_voice_panel(parent: &mut ChildSpawnerCommands<'_>) {
    step_panel(parent, OnboardingStep::Voice, |panel| {
        panel.spawn(ui::paragraph(
            onboarding::VOICE_STEP_BODY,
            15.0,
            theme::TEXT_MUTED,
        ));
        step_columns(
            panel,
            |left| {
                left.spawn((
                    Node {
                        width: percent(100),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(8),
                        padding: UiRect::all(px(16)),
                        border: UiRect::all(px(1)),
                        border_radius: BorderRadius::all(px(12)),
                        ..default()
                    },
                    BackgroundColor(theme::SURFACE_ALT),
                    BorderColor::all(theme::SURFACE_BORDER),
                ))
                .with_children(|card| {
                    card.spawn((ui::text("", 18.0, theme::TEXT_PRIMARY), VoiceText::Engine));
                    card.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        flex_wrap: FlexWrap::Wrap,
                        align_items: AlignItems::Center,
                        column_gap: px(12),
                        row_gap: px(6),
                        ..default()
                    })
                    .with_children(|row| {
                        row.spawn(preview_button());
                        row.spawn((ui::text("", 13.5, theme::TEXT_MUTED), VoiceText::Hint));
                    });
                    card.spawn((ui::paragraph("", 13.0, theme::ACCENT), VoiceText::Notice));
                });
            },
            |right| {
                right.spawn(ui::paragraph(TEXT_ONLY_NOTE, 12.5, theme::TEXT_FAINT));
                right.spawn(ui::paragraph(
                    onboarding::VOICE_SETTINGS_HINT,
                    12.5,
                    theme::TEXT_FAINT,
                ));
            },
        );
    });
}

fn spawn_placement_panel(parent: &mut ChildSpawnerCommands<'_>) {
    step_panel(parent, OnboardingStep::Placement, |panel| {
        panel.spawn(ui::paragraph(
            onboarding::PLACEMENT_STEP_BODY,
            15.0,
            theme::TEXT_MUTED,
        ));
        step_columns(
            panel,
            |left| {
                left.spawn(placement_diagram());
                left.spawn(ui::paragraph(
                    onboarding::PLACEMENT_SETTINGS_HINT,
                    12.5,
                    theme::TEXT_FAINT,
                ));
            },
            |right| {
                right.spawn(recommendation(
                    onboarding::PLACEMENT_FRONT_LABEL,
                    onboarding::PLACEMENT_FRONT_HINT,
                    theme::TEXT_PRIMARY,
                ));
                right.spawn(recommendation(
                    onboarding::PLACEMENT_DIAGONAL_LABEL,
                    onboarding::PLACEMENT_DIAGONAL_HINT,
                    theme::ACCENT,
                ));
                right.spawn(recommendation(
                    onboarding::PLACEMENT_PERSON_CAPTION,
                    onboarding::PLACEMENT_FRAMING_HINT,
                    theme::TEXT_PRIMARY,
                ));
            },
        );
    });
}

/// Static camera → 2–3 m → full-body diagram. No camera, video or animation is
/// involved: the user only needs to see where the phone/laptop and their body
/// should be.
fn placement_diagram() -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: px(20),
            padding: UiRect::all(px(20)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(14)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            camera_glyph(),
            distance_glyph(),
            person_glyph(),
            (
                Node {
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Column,
                    row_gap: px(4),
                    ..default()
                },
                children![
                    ui::text(
                        onboarding::PLACEMENT_CAMERA_CAPTION,
                        13.0,
                        theme::TEXT_FAINT
                    ),
                    ui::text(onboarding::PLACEMENT_PERSON_CAPTION, 13.0, theme::ACCENT),
                ],
            ),
        ],
    )
}

fn camera_glyph() -> impl Bundle {
    (
        Node {
            width: px(84),
            height: px(60),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            row_gap: px(4),
            border: UiRect::all(px(2)),
            border_radius: BorderRadius::all(px(10)),
            ..default()
        },
        BorderColor::all(theme::TEXT_FAINT),
        children![
            (
                Node {
                    width: px(18),
                    height: px(18),
                    border_radius: BorderRadius::all(px(99)),
                    border: UiRect::all(px(3)),
                    ..default()
                },
                BorderColor::all(theme::ACCENT),
            ),
            ui::text("摄像头", 11.0, theme::TEXT_MUTED),
        ],
    )
}

fn distance_glyph() -> impl Bundle {
    (
        Node {
            flex_grow: 1.0,
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: px(4),
            ..default()
        },
        children![
            ui::text(onboarding::PLACEMENT_DISTANCE_LABEL, 20.0, theme::ACCENT),
            (
                Node {
                    width: percent(100),
                    height: px(2),
                    ..default()
                },
                BackgroundColor(theme::SURFACE_BORDER),
            ),
        ],
    )
}

/// Coarse head / torso / legs silhouette; it marks the full-body area, not a
/// measurement.
fn person_glyph() -> impl Bundle {
    (
        Node {
            width: px(96),
            height: px(160),
            position_type: PositionType::Relative,
            flex_shrink: 0.0,
            ..default()
        },
        children![
            figure_part(percent(38), percent(0), percent(24), percent(19), true),
            figure_part(percent(22), percent(20), percent(56), percent(38), false),
            figure_part(percent(30), percent(60), percent(14), percent(38), false),
            figure_part(percent(56), percent(60), percent(14), percent(38), false),
        ],
    )
}

fn figure_part(left: Val, top: Val, width: Val, height: Val, round: bool) -> impl Bundle {
    (
        Node {
            position_type: PositionType::Absolute,
            left,
            top,
            width,
            height,
            border: UiRect::all(px(2)),
            border_radius: BorderRadius::all(px(if round { 999 } else { 15 })),
            ..default()
        },
        BackgroundColor(theme::ACCENT.with_alpha(0.10)),
        BorderColor::all(theme::ACCENT.with_alpha(0.55)),
    )
}

fn recommendation(label: &'static str, hint: &'static str, color: Color) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(2),
            padding: UiRect::axes(px(14), px(10)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            ui::text(label, 15.0, color),
            ui::text(hint, 12.5, theme::TEXT_FAINT),
        ],
    )
}

fn spawn_footer(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: px(10),
            ..default()
        })
        .with_children(|row| {
            row.spawn((
                ui::button(
                    onboarding::BACK_LABEL,
                    15.0,
                    ui::ButtonPalette::secondary(),
                    px(120),
                ),
                BackButton,
                observe(
                    |_: On<PointerClick>, mut flow: ResMut<OnboardingFlowState>| {
                        flow.0.back();
                    },
                ),
            ));
            row.spawn(Node {
                flex_grow: 1.0,
                ..default()
            });
            row.spawn((
                ui::button_marked(
                    onboarding::NEXT_LABEL,
                    16.0,
                    ui::ButtonPalette::primary(),
                    px(260),
                    NextButtonLabel,
                ),
                observe(
                    |_: On<PointerClick>,
                     mut flow: ResMut<OnboardingFlowState>,
                     mut session: ResMut<AppSession>,
                     store: Res<SessionStoreResource>,
                     mut status: ResMut<SaveStatus>,
                     mut next_screen: ResMut<NextState<Screen>>| {
                        if flow.0.advance() {
                            return;
                        }
                        mark_seen(&mut session, &store, &mut status);
                        info!("首次设备初检：已完成三步，之后不再自动出现");
                        next_screen.set(Screen::Home);
                    },
                ),
            ));
        });
}

/// Finishing and skipping write the same marker: the device check is a
/// one-time orientation, never a gate.
fn mark_seen(session: &mut AppSession, store: &SessionStoreResource, status: &mut SaveStatus) {
    session.finish_onboarding();
    persist(session, store, status);
}

fn preview_button() -> impl Bundle {
    (
        ui::button(
            PREVIEW_BUTTON_LABEL,
            14.0,
            ui::ButtonPalette::primary(),
            px(150),
        ),
        VoicePreviewButton,
        observe(
            |_: On<PointerClick>,
             mut voice: ResMut<VoiceRuntime>,
             mut commands: Commands,
             mut notice: ResMut<OnboardingNotice>| {
                notice.0 = match voice.preview(voice::PREVIEW_SENTENCE, &mut commands) {
                    PreviewDecision::Play => PREVIEW_PLAYING.to_string(),
                    PreviewDecision::Muted => PREVIEW_MUTED.to_string(),
                    PreviewDecision::Unavailable => PREVIEW_UNAVAILABLE.to_string(),
                };
            },
        ),
    )
}

fn step_panel(
    parent: &mut ChildSpawnerCommands<'_>,
    step: OnboardingStep,
    build: impl FnOnce(&mut ChildSpawnerCommands<'_>),
) {
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(12),
                display: if step == OnboardingStep::Camera {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            StepPanel(step),
        ))
        .with_children(|panel| {
            panel.spawn(ui::text(step.title(), 19.0, theme::ACCENT));
            build(panel);
        });
}

fn teardown(
    mut runtime: ResMut<PoseRuntime>,
    mut voice: ResMut<VoiceRuntime>,
    mut commands: Commands,
) {
    if runtime.is_preview_only() {
        runtime.stop();
    }
    voice.stop(StopReason::Skipped);
    voice.stop_playback(&mut commands);
}

fn poll_runtime(mut runtime: ResMut<PoseRuntime>) {
    runtime.poll();
}

/// Opens the capture-only preview while the camera step is visible, and
/// releases the camera as soon as the user moves on or skips.
fn drive_camera_preview(
    flow: Res<OnboardingFlowState>,
    scan: Res<OnboardingCameraScan>,
    session: Res<AppSession>,
    mut runtime: ResMut<PoseRuntime>,
) {
    let view = onboarding::camera_step_view(&scan.0, runtime.status());
    let wanted = flow.0.step() == OnboardingStep::Camera && view.preview_allowed;
    if wanted {
        if !runtime.is_running() || !runtime.is_preview_only() {
            runtime.set_device(session.camera_device_id().map(str::to_string));
            runtime.set_mirror(session.camera_mirror());
            runtime.start_preview_only();
        }
    } else if runtime.is_preview_only() {
        runtime.stop();
    }
}

fn sync_preview(
    listing: Res<OnboardingCameraScan>,
    runtime: Res<PoseRuntime>,
    mut images: ResMut<Assets<Image>>,
    mut preview_nodes: Query<&mut ImageNode, With<CameraPreviewImage>>,
    mut placeholders: Query<(&mut Text, &mut TextColor), With<CameraPreviewPlaceholder>>,
    mut last: Local<Option<usize>>,
) {
    if runtime.preview().is_none() {
        // Drop the last frame with the pipeline so a stopped preview never
        // leaves a frozen picture behind the placeholder.
        if last.take().is_some()
            && let Ok(mut node) = preview_nodes.single_mut()
        {
            node.image = Handle::default();
        }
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

    let view = onboarding::camera_step_view(&listing.0, runtime.status());
    let placeholder = if runtime.preview().is_some() {
        String::new()
    } else if view.preview_allowed {
        capture_stats_line(runtime.status())
    } else {
        NO_PREVIEW_PLACEHOLDER.to_string()
    };
    for (mut text, mut text_color) in &mut placeholders {
        if text.as_str() != placeholder {
            **text = placeholder.clone();
        }
        text_color.0 = if view.warning {
            theme::WARNING
        } else {
            theme::TEXT_MUTED
        };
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

fn sync_camera_step(
    scan: Res<OnboardingCameraScan>,
    runtime: Res<PoseRuntime>,
    mut texts: Query<(&CameraText, &mut Text, &mut TextColor)>,
) {
    let view = onboarding::camera_step_view(&scan.0, runtime.status());
    let stats = capture_stats_line(runtime.status());
    for (line, mut text, mut color) in &mut texts {
        let value = match line {
            CameraText::Stats => stats.clone(),
            CameraText::Notice => view.text.clone(),
        };
        if text.as_str() != value {
            **text = value;
        }
        color.0 = if *line == CameraText::Notice && view.warning {
            theme::WARNING
        } else {
            theme::TEXT_MUTED
        };
    }
}

fn voice_hint(state: VoiceStepState, muted: bool) -> &'static str {
    match state {
        VoiceStepState::Unavailable => PREVIEW_UNAVAILABLE,
        VoiceStepState::Loading => onboarding::VOICE_STEP_LOADING_HINT,
        VoiceStepState::Ready if muted => onboarding::VOICE_STEP_MUTED_HINT,
        VoiceStepState::Ready => onboarding::VOICE_STEP_READY_HINT,
    }
}

fn sync_voice_step(
    session: Res<AppSession>,
    voice: Res<VoiceRuntime>,
    notice: Res<OnboardingNotice>,
    mut texts: Query<(&VoiceText, &mut Text, &mut TextColor)>,
) {
    let kind = voice.engine_kind();
    let state = onboarding::voice_step_state(kind);
    let label = voice.status_label();
    let hint = voice_hint(state, session.voice_muted());
    for (line, mut text, mut color) in &mut texts {
        let value = match line {
            VoiceText::Engine => label.clone(),
            VoiceText::Hint => hint.to_string(),
            VoiceText::Notice => notice.0.clone(),
        };
        if text.as_str() != value {
            **text = value;
        }
        color.0 = match line {
            VoiceText::Engine if state == VoiceStepState::Unavailable => theme::WARNING,
            VoiceText::Engine => theme::TEXT_PRIMARY,
            VoiceText::Hint => theme::TEXT_MUTED,
            VoiceText::Notice => theme::ACCENT,
        };
    }
}

/// The button is only clickable when a backend can actually speak; #37's
/// unavailable state shows the explanation instead of a dead button.
fn sync_voice_preview_button(
    voice: Res<VoiceRuntime>,
    mut commands: Commands,
    buttons: Query<(Entity, Has<InteractionDisabled>), With<VoicePreviewButton>>,
) {
    let enabled = onboarding::voice_preview_enabled(voice.engine_kind());
    for (entity, disabled) in &buttons {
        if enabled && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !enabled && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        }
    }
}

fn sync_flow_ui(
    flow: Res<OnboardingFlowState>,
    mut commands: Commands,
    mut panels: Query<(&StepPanel, &mut Node)>,
    mut progress: Query<&mut Text, With<ProgressText>>,
    mut labels: Query<&mut Text, (With<NextButtonLabel>, Without<ProgressText>)>,
    backs: Query<(Entity, Has<InteractionDisabled>), With<BackButton>>,
) {
    for (panel, mut node) in &mut panels {
        let display = if panel.0 == flow.0.step() {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
    }
    let label = flow.0.progress_label();
    for mut text in &mut progress {
        if text.as_str() != label {
            **text = label.clone();
        }
    }
    let next = if flow.0.is_last() {
        onboarding::FINISH_LABEL
    } else {
        onboarding::NEXT_LABEL
    };
    for mut text in &mut labels {
        if text.as_str() != next {
            **text = next.to_string();
        }
    }
    let back_enabled = !flow.0.is_first();
    for (entity, disabled) in &backs {
        if back_enabled && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !back_enabled && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        }
    }
}

/// Keeps the horizontal step bar in sync with the cursor: the current chip is
/// filled with the accent colour, the others stay quiet.
fn sync_step_bar(
    flow: Res<OnboardingFlowState>,
    mut chips: Query<(&StepChip, &mut BackgroundColor, &mut BorderColor)>,
    mut labels: Query<(&StepChipLabel, &mut Text, &mut TextColor)>,
) {
    let current = flow.0.step();
    for (chip, mut background, mut border) in &mut chips {
        let active = chip.0 == current;
        background.0 = if active {
            theme::ACCENT.with_alpha(0.16)
        } else {
            theme::SURFACE_ALT
        };
        border.set_all(if active {
            theme::ACCENT
        } else {
            theme::SURFACE_BORDER
        });
    }
    for (label, mut text, mut color) in &mut labels {
        let active = label.0 == current;
        color.0 = if active {
            theme::ACCENT
        } else {
            theme::TEXT_FAINT
        };
        let value = format!("{} {}", label.0.number(), label.0.short_label());
        if text.as_str() != value {
            **text = value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose::{CameraState, PipelineStatus};
    use crate::voice::VoiceEngineKind;
    use raiden_pose::camera::CameraError;

    #[test]
    fn the_voice_hint_follows_the_engine_state_and_the_mute_switch() {
        assert_eq!(
            voice_hint(VoiceStepState::Unavailable, false),
            PREVIEW_UNAVAILABLE,
            "the #37 unavailable note is reused verbatim"
        );
        assert_eq!(
            voice_hint(VoiceStepState::Loading, false),
            onboarding::VOICE_STEP_LOADING_HINT
        );
        assert_eq!(
            voice_hint(VoiceStepState::Ready, true),
            onboarding::VOICE_STEP_MUTED_HINT
        );
        assert_eq!(
            voice_hint(VoiceStepState::Ready, false),
            onboarding::VOICE_STEP_READY_HINT
        );
    }

    #[test]
    fn the_voice_step_is_built_from_the_37_engine_state() {
        // Same mapping as the settings group: engine kind in, label + copy out.
        assert_eq!(
            onboarding::voice_step_state(VoiceEngineKind::Unavailable),
            VoiceStepState::Unavailable
        );
        assert!(!onboarding::voice_preview_enabled(
            VoiceEngineKind::Unavailable
        ));
        assert_eq!(
            onboarding::voice_step_state(VoiceEngineKind::System),
            VoiceStepState::Ready
        );
        assert!(onboarding::voice_preview_enabled(VoiceEngineKind::System));
    }

    #[test]
    fn the_camera_box_never_goes_blank_or_hides_a_fault() {
        let listing = CameraListing::ready(Vec::new());
        let view = onboarding::camera_step_view(&listing, &PipelineStatus::default());
        assert!(view.warning);
        assert!(!view.preview_allowed);
        assert!(!NO_PREVIEW_PLACEHOLDER.trim().is_empty());

        let failed = PipelineStatus {
            camera: CameraState::Failed(CameraError::PermissionDenied {
                detail: "注入：隐私开关关闭".to_string(),
            }),
            ..PipelineStatus::default()
        };
        let line = capture_stats_line(&failed);
        assert!(line.contains("摄像头权限被拒绝"), "{line}");
        assert!(line.contains("隐私和安全性"), "{line}");
        assert!(!line.contains("标准"), "{line}");
    }

    #[test]
    fn the_wizard_visible_copy_is_gentle() {
        let mut samples: Vec<&str> = vec![
            PREVIEW_BUTTON_LABEL,
            NO_PREVIEW_PLACEHOLDER,
            REFRESH_DEVICES_LABEL,
            PREVIEW_MUTED,
            PREVIEW_PLAYING,
            PREVIEW_UNAVAILABLE,
            TEXT_ONLY_NOTE,
            onboarding::SKIP_HINT,
            onboarding::FOOTER_NOTE,
            onboarding::CAMERA_STEP_READY_HINT,
            onboarding::VOICE_STEP_READY_HINT,
            onboarding::VOICE_STEP_LOADING_HINT,
            onboarding::VOICE_STEP_MUTED_HINT,
            onboarding::PLACEMENT_SETTINGS_HINT,
            onboarding::PLACEMENT_FRONT_HINT,
            onboarding::PLACEMENT_DIAGONAL_HINT,
            onboarding::PLACEMENT_FRAMING_HINT,
        ];
        for text in samples.drain(..) {
            assert!(!text.trim().is_empty());
            for banned in [
                "标准",
                "错误",
                "不达标",
                "诊断",
                "治疗",
                "处方",
                "及格",
                "打分",
            ] {
                assert!(!text.contains(banned), "{text:?} contains {banned}");
            }
        }
    }
}

//! Live workout screen: set progress, rep counter, the single live cue, the
//! pause state and the two emergency controls. The deterministic rules live in
//! `raiden-squat`, `raiden-cue` and `raiden-domain`; this screen only renders
//! `WorkoutState` and forwards user actions to the one interrupt entry point.

use std::sync::Arc;

use bevy::asset::RenderAssetUsages;
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::{InteractionDisabled, UiScale};
use bevy::ui_widgets::observe;
use bevy::window::PrimaryWindow;

use super::workout_companion;
use crate::beat::BeatSoundRuntime;
use crate::custom_exercises::CustomExercises;
use crate::demo_only;
use crate::hud::WorkoutHud;
use crate::pose::{CameraState, PoseRuntime, PreviewFrame};
use crate::screens::Screen;
use crate::session::AppSession;
use crate::voice::{self, VoiceRuntime};
use crate::workout::{Interrupt, WorkoutState, interrupt_training};
use crate::workout_layout::{self, CompanionSize, CompanionSizeMode};
use crate::{scroll, theme, ui};
use raiden_pose::keypoint::KeypointKind;

/// Shortcut hint shown in the fixed emergency bar.
const SHORTCUT_HINT: &str = "Space 暂停 / 继续 · Esc 结束训练";

#[derive(Component)]
struct WorkoutLeftColumn;

#[derive(Component)]
struct WorkoutCameraPreview;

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
struct WorkoutHeaderTitle;

#[derive(Component)]
struct HeaderSetText;

#[derive(Component)]
struct RepText;

#[derive(Component)]
struct ProgressFill;

#[derive(Component)]
struct GroupProgressFill;

#[derive(Component)]
struct GroupText;

#[derive(Component)]
struct StatusText;

#[derive(Component)]
struct GuidanceText;

#[derive(Component)]
struct LiveCueText;

#[derive(Component)]
struct MetricText;

#[derive(Component)]
struct RepCaptionText;

#[derive(Component)]
struct DemoModeBadge;

#[derive(Component)]
struct DemoOnlyControls;

#[derive(Component)]
struct BeatToggleLabel;

#[derive(Component)]
struct CameraFaultCard;

#[derive(Component)]
struct CameraFaultTitleText;

#[derive(Component)]
struct CameraFaultGuidanceText;

#[derive(Component)]
struct PauseButtonLabel;

#[derive(Component)]
struct EndSetButton;

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(Screen::WorkoutPreview), setup)
        .add_systems(
            Update,
            (
                sync_workout_layout,
                sync_preview,
                sync_live,
                sync_debug_line,
                sync_overlays,
                sync_header,
                sync_pause_label,
                sync_demo_only_ui,
                sync_camera_fault_card,
                handle_demo_only_shortcuts,
            )
                .chain()
                .run_if(in_state(Screen::WorkoutPreview)),
        );
}

fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    session: Res<AppSession>,
    state: Res<WorkoutState>,
    custom: Res<CustomExercises>,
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
            ui::frame_screen_root(),
            BackgroundColor(theme::BACKGROUND),
            DespawnOnExit(Screen::WorkoutPreview),
        ))
        .with_children(|root| {
            root.spawn(Node {
                width: percent(100),
                max_width: px(workout_layout::PAGE_MAX_WIDTH),
                height: percent(100),
                min_height: px(0),
                flex_direction: FlexDirection::Column,
                row_gap: px(workout_layout::PAGE_GAP),
                ..default()
            })
            .with_children(|page| {
                let exercise_name = custom.name_zh(state.exercise_id());
                page.spawn(header(exercise_name.clone()));
                page.spawn(Node {
                    width: percent(100),
                    flex_grow: 1.0,
                    min_height: px(0),
                    flex_direction: FlexDirection::Row,
                    column_gap: px(workout_layout::COLUMN_GAP),
                    align_items: AlignItems::Stretch,
                    ..default()
                })
                .with_children(|row| {
                    row.spawn((
                        scroll::region(Node {
                            width: px(workout_layout::LEFT_MIN_WIDTH),
                            flex_shrink: 0.0,
                            min_width: px(0),
                            min_height: px(0),
                            flex_direction: FlexDirection::Column,
                            row_gap: px(workout_layout::LEFT_STACK_GAP),
                            padding: UiRect::right(px(workout_layout::LEFT_COLUMN_RIGHT_PADDING)),
                            ..default()
                        }),
                        WorkoutLeftColumn,
                    ))
                    .with_children(|left| {
                        spawn_preview(left, placeholder);
                        left.spawn(workout_companion::companion_card());
                        scroll::spawn_scrollbar(left);
                    });
                    row.spawn(Node {
                        flex_grow: 1.0,
                        min_width: px(0),
                        min_height: px(0),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(10),
                        ..default()
                    })
                    .with_children(|column| {
                        spawn_live_panel(column, state.exercise_id());
                    });
                });
                spawn_emergency_bar(page);
            });
            spawn_pause_overlay(root);
        });
}

/// One-line rule under the controls, matching the exercise's counting rule.
fn rep_rule_copy(exercise: raiden_exercise::ExerciseId) -> &'static str {
    match exercise {
        raiden_exercise::ExerciseId::BicepsCurl => {
            "手臂伸直后向上弯举到顶部，再回到起始位置算 1 次。肩、肘、腕任意一处离开画面超过 \
             2 秒，计数会暂停并给出一次站位引导；回到画面后自动继续。每组结束后\
             自动进入组间休息。"
        }
        raiden_exercise::ExerciseId::LateralRaise => {
            "手臂从身体两侧抬到接近肩高、再放回起始位置算 1 次。肩、肘、腕任意一处离开画面超过 \
             2 秒，计数会暂停并给出一次站位引导；回到画面后自动继续，被打断的半程不补算。\
             每组结束后自动进入组间休息。"
        }
        raiden_exercise::ExerciseId::Custom(_) => {
            "跟着示范完成一次完整起落计为 1 次；幅度略小或节奏偏快时会给出温和轻提示。\
             无识别伴练模式下则每完成一次点一次「完成一次」，做完这一组点「完成本组（Enter）」。"
        }
        _ => {
            "下蹲过最低点后站回直立算 1 次。肩、髋、膝、踝任意一处离开画面超过 \
             2 秒，计数会暂停并给出一次站位引导；回到画面后自动继续。每组结束后\
             自动进入组间休息。"
        }
    }
}

/// The small live-status line while counting is running.
fn counting_status(exercise: raiden_exercise::ExerciseId) -> &'static str {
    match exercise {
        raiden_exercise::ExerciseId::BicepsCurl => "计数中 · 手臂伸直准备弯举",
        raiden_exercise::ExerciseId::LateralRaise => "计数中 · 手臂垂在身体两侧",
        raiden_exercise::ExerciseId::Custom(_) => "计数中 · 跟随示范完成起落",
        _ => "计数中 · 站稳后下蹲",
    }
}

fn header(exercise_name: String) -> impl Bundle {
    (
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
                    row_gap: px(4),
                    flex_grow: 1.0,
                    min_width: px(0),
                    ..default()
                },
                children![
                    (
                        ui::text(
                            "RAIDEN HEALTH · 跟练",
                            workout_layout::HUD_HEADER_LABEL_FONT,
                            theme::ACCENT,
                        ),
                        HeaderSetText
                    ),
                    (
                        ui::text(
                            format!("{exercise_name} · 本组进行中"),
                            workout_layout::HUD_TITLE_FONT,
                            theme::TEXT_PRIMARY,
                        ),
                        WorkoutHeaderTitle,
                    ),
                    (
                        Node {
                            padding: UiRect::axes(px(12), px(6)),
                            border_radius: BorderRadius::all(px(999)),
                            display: Display::None,
                            ..default()
                        },
                        BackgroundColor(theme::SURFACE_ALT),
                        children![(ui::text(
                            demo_only::DEMO_ONLY_BADGE,
                            workout_layout::HUD_BADGE_FONT,
                            theme::ACCENT,
                        ),)],
                        DemoModeBadge,
                    ),
                ],
            ),
            voice::mute_button_large(),
        ],
    )
}

fn spawn_preview(parent: &mut ChildSpawnerCommands<'_>, placeholder: Handle<Image>) {
    parent
        .spawn((
            Node {
                width: percent(100),
                height: px(workout_layout::PREVIEW_MIN_HEIGHT),
                flex_shrink: 0.0,
                position_type: PositionType::Relative,
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.02, 0.025, 0.03)),
            BorderColor::all(theme::SURFACE_BORDER),
            WorkoutCameraPreview,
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
                ui::text(
                    "正在读取画面…",
                    workout_layout::HUD_FAULT_GUIDANCE_FONT,
                    theme::TEXT_MUTED,
                ),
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

fn spawn_live_panel(parent: &mut ChildSpawnerCommands<'_>, exercise: raiden_exercise::ExerciseId) {
    parent
        .spawn((
            scroll::region(Node {
                flex_grow: 1.0,
                min_width: px(0),
                min_height: px(0),
                flex_direction: FlexDirection::Column,
                row_gap: px(12),
                padding: UiRect::all(px(workout_layout::HUD_PANEL_PADDING)),
                border: UiRect::all(px(workout_layout::HUD_PANEL_BORDER)),
                border_radius: BorderRadius::all(px(20)),
                ..default()
            }),
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
            LivePanel,
        ))
        .with_children(|panel| {
            panel.spawn((
                ui::text(
                    "有效次数 / 目标次数",
                    workout_layout::HUD_CAPTION_FONT,
                    theme::TEXT_MUTED,
                ),
                RepCaptionText,
            ));
            panel.spawn((
                ui::text(
                    "0 / 10",
                    workout_layout::HUD_REP_TOKENS[0],
                    theme::TEXT_PRIMARY,
                ),
                RepText,
            ));
            panel.spawn((
                Node {
                    width: percent(100),
                    height: px(workout_layout::HUD_PROGRESS_HEIGHT),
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
                Node {
                    width: percent(100),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: px(10),
                    ..default()
                },
                children![
                    (
                        ui::text(
                            "已完成 0 / 3 组",
                            workout_layout::HUD_GROUP_FONT,
                            theme::TEXT_MUTED,
                        ),
                        GroupText
                    ),
                    (ui::text("组进度", 20.0, theme::TEXT_MUTED),),
                ],
            ));
            panel.spawn((
                Node {
                    width: percent(100),
                    height: px(workout_layout::HUD_GROUP_PROGRESS_HEIGHT),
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
                    BackgroundColor(theme::ACCENT_DARK),
                    GroupProgressFill,
                )],
            ));
            spawn_demo_only_controls(panel);
            panel.spawn((
                ui::paragraph(
                    "正在等待画面…",
                    workout_layout::HUD_STATUS_FONT,
                    theme::TEXT_PRIMARY,
                ),
                StatusText,
            ));

            // Exactly one live cue can occupy this banner (#24/#26 arbitration
            // is unchanged); the high-contrast card and far-field text keep it
            // readable from 2–3 m away.
            panel.spawn((
                Node {
                    width: percent(100),
                    min_height: px(workout_layout::HUD_CUE_MIN_HEIGHT),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    padding: UiRect::axes(px(14), px(14)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(16)),
                    ..default()
                },
                BackgroundColor(theme::SURFACE_ALT),
                BorderColor::all(theme::ACCENT_DARK),
                children![(
                    ui::centered_paragraph(
                        "暂无提示，保持稳定节奏。",
                        workout_layout::HUD_CUE_FONT,
                        theme::TEXT_MUTED,
                    ),
                    LiveCueText,
                )],
            ));

            spawn_camera_fault_card(panel);
            panel.spawn((
                ui::paragraph("", workout_layout::HUD_GUIDANCE_FONT, theme::WARNING),
                GuidanceText,
            ));
            // Debug line: hidden unless `camera.show_debug_metrics` is on
            // (`sync_live` only flips it; the settings centre is #34).
            panel.spawn((
                ui::text("", workout_layout::HUD_METRIC_FONT, theme::TEXT_FAINT),
                MetricText,
                Node {
                    display: Display::None,
                    ..default()
                },
            ));
            panel.spawn(ui::divider());
            panel.spawn((
                ui::button_sized(
                    "结束本组",
                    workout_layout::HUD_BUTTON_FONT,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                    workout_layout::HUD_BUTTON_HEIGHT,
                ),
                EndSetButton,
                observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                    state.end_set();
                }),
            ));
            panel.spawn((
                ui::button_sized(
                    crate::workout::SKIP_EXERCISE_LABEL,
                    workout_layout::HUD_BUTTON_FONT,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                    workout_layout::HUD_BUTTON_HEIGHT,
                ),
                observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                    state.skip_exercise();
                }),
            ));
            panel.spawn(ui::paragraph(
                rep_rule_copy(exercise),
                workout_layout::HUD_RULE_FONT,
                theme::TEXT_MUTED,
            ));
            scroll::spawn_scrollbar(panel);
        });
}

fn spawn_demo_only_controls(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                display: Display::None,
                ..default()
            },
            DemoOnlyControls,
        ))
        .with_children(|controls| {
            controls.spawn((ui::paragraph(
                "未启用姿态评估：每完成一次点「完成一次」，做完这一组点「完成本组」。",
                workout_layout::HUD_DEMO_PARAGRAPH_FONT,
                theme::TEXT_MUTED,
            ),));
            controls.spawn((
                ui::button_sized(
                    demo_only::DEMO_ONLY_ADD_REP_LABEL,
                    workout_layout::HUD_DEMO_REP_FONT,
                    ui::ButtonPalette::primary(),
                    percent(100),
                    workout_layout::HUD_PRIMARY_BUTTON_HEIGHT,
                ),
                observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                    state.manual_rep();
                }),
            ));
            controls.spawn((
                ui::button_sized(
                    demo_only::DEMO_ONLY_FINISH_SET_LABEL,
                    workout_layout::HUD_DEMO_FINISH_FONT,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                    workout_layout::HUD_BUTTON_HEIGHT,
                ),
                observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                    state.finish_manual_set();
                }),
            ));
            controls.spawn((
                ui::button_sized(
                    demo_only::BEAT_SOUND_OFF_LABEL,
                    workout_layout::HUD_DEMO_BEAT_FONT,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                    workout_layout::HUD_FAULT_BUTTON_HEIGHT,
                ),
                BeatToggleLabel,
                observe(|_: On<PointerClick>, mut beat: ResMut<BeatSoundRuntime>| {
                    beat.toggle();
                }),
            ));
        });
}

fn spawn_camera_fault_card(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                padding: UiRect::all(px(16)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(14)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(theme::WARNING_SURFACE),
            BorderColor::all(theme::DANGER),
            CameraFaultCard,
        ))
        .with_children(|card| {
            card.spawn((
                ui::text("", workout_layout::HUD_FAULT_TITLE_FONT, theme::DANGER),
                CameraFaultTitleText,
            ));
            card.spawn((
                ui::paragraph(
                    "",
                    workout_layout::HUD_FAULT_GUIDANCE_FONT,
                    theme::TEXT_MUTED,
                ),
                CameraFaultGuidanceText,
            ));
            card.spawn(Node {
                width: percent(100),
                flex_direction: FlexDirection::Row,
                column_gap: px(8),
                ..default()
            })
            .with_children(|row| {
                row.spawn((
                    ui::button_sized_padding(
                        demo_only::RETRY_CAMERA_LABEL,
                        workout_layout::HUD_FAULT_BUTTON_FONT,
                        ui::ButtonPalette::secondary(),
                        percent(50),
                        workout_layout::HUD_FAULT_BUTTON_HEIGHT,
                        10.0,
                    ),
                    observe(|_: On<PointerClick>, mut runtime: ResMut<PoseRuntime>| {
                        runtime.start();
                    }),
                ));
                row.spawn((
                    ui::button_sized_padding(
                        demo_only::SWITCH_TO_DEMO_LABEL,
                        workout_layout::HUD_FAULT_BUTTON_FONT,
                        ui::ButtonPalette::primary(),
                        percent(50),
                        workout_layout::HUD_FAULT_BUTTON_HEIGHT,
                        10.0,
                    ),
                    observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                        state.switch_to_demo_only();
                    }),
                ));
            });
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
                        width: percent(88),
                        max_width: px(540),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(16),
                        padding: UiRect::all(px(32)),
                        border: UiRect::all(px(1)),
                        border_radius: BorderRadius::all(px(22)),
                        ..default()
                    },
                    BackgroundColor(theme::SURFACE),
                    BorderColor::all(theme::SURFACE_BORDER),
                ))
                .with_children(|card| {
                    card.spawn(ui::text(
                        "训练已暂停",
                        workout_layout::HUD_PAUSE_TITLE_FONT,
                        theme::TEXT_PRIMARY,
                    ));
                    card.spawn(ui::paragraph(
                        "计次、组间倒计时和语音都已停下。继续后从当前站姿重新开始，\
                         暂停期间的动作不会补算。",
                        workout_layout::HUD_PAUSE_BODY_FONT,
                        theme::TEXT_MUTED,
                    ));
                    card.spawn((
                        ui::button_sized(
                            "继续训练",
                            workout_layout::HUD_BUTTON_FONT,
                            ui::ButtonPalette::primary(),
                            percent(100),
                            workout_layout::HUD_EMERGENCY_BUTTON_HEIGHT,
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
                    card.spawn((
                        ui::button_sized(
                            "重做本组",
                            workout_layout::HUD_BUTTON_FONT,
                            ui::ButtonPalette::secondary(),
                            percent(100),
                            workout_layout::HUD_BUTTON_HEIGHT,
                        ),
                        observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                            state.redo_set();
                        }),
                    ));
                    card.spawn((
                        ui::button_sized(
                            "结束训练",
                            workout_layout::HUD_BUTTON_FONT,
                            ui::ButtonPalette::danger(),
                            percent(100),
                            workout_layout::HUD_BUTTON_HEIGHT,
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
                                    Interrupt::End,
                                );
                            },
                        ),
                    ));
                });
        });
}

/// Fixed emergency bar below the scrolling columns: pause/end stay visible and
/// unobstructed on every window size, including demo-only mode.
fn spawn_emergency_bar(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            flex_wrap: FlexWrap::Wrap,
            row_gap: px(8),
            column_gap: px(12),
            ..default()
        })
        .with_children(|bar| {
            bar.spawn((
                ui::text(
                    SHORTCUT_HINT,
                    workout_layout::HUD_HINT_FONT,
                    theme::TEXT_MUTED,
                ),
                TextLayout::new(Justify::Left, LineBreak::AnyCharacter),
                Node {
                    flex_grow: 1.0,
                    min_width: px(180),
                    ..default()
                },
            ));
            bar.spawn((
                ui::button_marked_sized(
                    "暂停",
                    workout_layout::HUD_BUTTON_FONT,
                    ui::ButtonPalette::secondary(),
                    px(workout_layout::HUD_EMERGENCY_BUTTON_WIDTH),
                    workout_layout::HUD_EMERGENCY_BUTTON_HEIGHT,
                    PauseButtonLabel,
                ),
                observe(
                    |_: On<PointerClick>,
                     mut state: ResMut<WorkoutState>,
                     mut voice: ResMut<VoiceRuntime>,
                     mut commands: Commands| {
                        interrupt_training(&mut state, &mut voice, &mut commands, Interrupt::Pause);
                    },
                ),
            ));
            bar.spawn((
                ui::button_sized(
                    "结束训练",
                    workout_layout::HUD_BUTTON_FONT,
                    ui::ButtonPalette::danger(),
                    px(workout_layout::HUD_EMERGENCY_BUTTON_WIDTH),
                    workout_layout::HUD_EMERGENCY_BUTTON_HEIGHT,
                ),
                observe(
                    |_: On<PointerClick>,
                     mut state: ResMut<WorkoutState>,
                     mut voice: ResMut<VoiceRuntime>,
                     mut commands: Commands| {
                        interrupt_training(&mut state, &mut voice, &mut commands, Interrupt::End);
                    },
                ),
            ));
        });
}

/// Applies the resolved responsive layout to the left column, preview card,
/// companion card and rep counter whenever the window size or companion size
/// mode changes.
#[allow(
    clippy::type_complexity,
    clippy::too_many_arguments,
    reason = "Bevy 系统的 Query 参数天生复杂，拆类型别名反而更难读"
)]
fn sync_workout_layout(
    window: Query<&Window, With<PrimaryWindow>>,
    ui_scale: Option<Res<UiScale>>,
    mode: Res<CompanionSizeMode>,
    mut columns: Query<
        &mut Node,
        (
            With<WorkoutLeftColumn>,
            Without<WorkoutCameraPreview>,
            Without<workout_companion::CompanionCard>,
        ),
    >,
    mut previews: Query<
        &mut Node,
        (
            With<WorkoutCameraPreview>,
            Without<WorkoutLeftColumn>,
            Without<workout_companion::CompanionCard>,
        ),
    >,
    mut cards: Query<
        &mut Node,
        (
            With<workout_companion::CompanionCard>,
            Without<WorkoutLeftColumn>,
            Without<WorkoutCameraPreview>,
        ),
    >,
    mut rep_fonts: Query<&mut TextFont, With<RepText>>,
    mut last: Local<Option<(u32, u32, bool)>>,
) {
    let Ok(window) = window.single() else {
        return;
    };
    let scale = ui_scale
        .as_ref()
        .map(|scale| scale.0)
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .unwrap_or(1.0);
    let width = window.width() / scale;
    let height = window.height() / scale;
    let expanded = mode.0 == CompanionSize::Expanded;
    let signature = (width.to_bits(), height.to_bits(), expanded);
    if *last == Some(signature) {
        return;
    }
    *last = Some(signature);

    let layout = workout_layout::layout_for(width, height, mode.0);
    let (companion_width, companion_height) = layout.companion_viewport_size();
    info!(
        "跟练界面布局：视口 {:.0}×{:.0} · 左栏 {:.0} px · 伴练窗口 {:.0}×{:.0} px（{}）· 计数 {:.0} px",
        width,
        height,
        layout.left_column_width,
        companion_width,
        companion_height,
        if layout.expanded { "放大" } else { "默认" },
        layout.rep_font
    );
    for mut node in &mut columns {
        node.width = px(layout.left_column_width);
    }
    for mut node in &mut previews {
        node.height = px(layout.preview_height);
    }
    for mut node in &mut cards {
        node.min_height = px(layout.companion_card_min_height);
    }
    for mut font in &mut rep_fonts {
        font.font_size = FontSize::Px(layout.rep_font);
    }
}

#[allow(
    clippy::type_complexity,
    reason = "Bevy 系统的 Query 参数天生复杂，拆类型别名反而更难读"
)]
fn sync_demo_only_ui(
    state: Res<WorkoutState>,
    beat: Res<BeatSoundRuntime>,
    mut nodes: ParamSet<(
        Query<&mut Node, With<DemoModeBadge>>,
        Query<&mut Node, With<DemoOnlyControls>>,
        Query<&mut Node, With<EndSetButton>>,
    )>,
    mut texts: ParamSet<(
        Query<&mut Text, With<RepCaptionText>>,
        Query<&mut Text, With<BeatToggleLabel>>,
    )>,
) {
    let demo = state.is_demo_only();
    for mut node in &mut nodes.p0() {
        node.display = if demo { Display::Flex } else { Display::None };
    }
    for mut node in &mut nodes.p1() {
        node.display = if demo { Display::Flex } else { Display::None };
    }
    for mut node in &mut nodes.p2() {
        node.display = if demo { Display::None } else { Display::Flex };
    }
    for mut text in &mut texts.p0() {
        let label = if demo {
            demo_only::DEMO_ONLY_COUNTER_LABEL
        } else {
            "有效次数 / 目标次数"
        };
        if text.as_str() != label {
            **text = label.to_string();
        }
    }
    let beat_label = if beat.is_enabled() {
        demo_only::BEAT_SOUND_ON_LABEL
    } else {
        demo_only::BEAT_SOUND_OFF_LABEL
    };
    for mut text in &mut texts.p1() {
        if text.as_str() != beat_label {
            **text = beat_label.to_string();
        }
    }
}

fn sync_camera_fault_card(
    runtime: Res<PoseRuntime>,
    state: Res<WorkoutState>,
    mut cards: Query<&mut Node, With<CameraFaultCard>>,
    mut titles: Query<&mut Text, With<CameraFaultTitleText>>,
    mut guidances: Query<&mut Text, (With<CameraFaultGuidanceText>, Without<CameraFaultTitleText>)>,
) {
    let failure = match &runtime.status().camera {
        CameraState::Failed(error) if !state.is_demo_only() => Some(error),
        _ => None,
    };
    for mut node in &mut cards {
        node.display = if failure.is_some() {
            Display::Flex
        } else {
            Display::None
        };
    }
    let (title, guidance) = failure.map_or_else(
        || (String::new(), String::new()),
        |error| {
            (
                demo_only::fault_title(error),
                demo_only::fault_guidance(error),
            )
        },
    );
    for mut text in &mut titles {
        if text.as_str() != title {
            **text = title.clone();
        }
    }
    for mut text in &mut guidances {
        if text.as_str() != guidance {
            **text = guidance.clone();
        }
    }
}

/// Enter finishes a manually counted set; Space stays the global pause key.
fn handle_demo_only_shortcuts(keys: Res<ButtonInput<KeyCode>>, mut state: ResMut<WorkoutState>) {
    if state.is_demo_only()
        && state.stage_is_active()
        && !state.is_paused()
        && keys.just_pressed(KeyCode::Enter)
    {
        state.finish_manual_set();
    }
}

#[allow(
    clippy::type_complexity,
    reason = "Bevy 系统的 Query/ParamSet 参数天生复杂，拆类型别名反而更难读"
)]
fn sync_preview(
    runtime: Res<PoseRuntime>,
    state: Res<WorkoutState>,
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

    let placeholder_text = if state.is_demo_only() {
        "无识别伴练模式 · 不使用摄像头".to_string()
    } else {
        match &runtime.status().camera {
            CameraState::Failed(error) => demo_only::fault_title(error),
            CameraState::Starting => "正在打开摄像头…".to_string(),
            _ if runtime.preview().is_some() => String::new(),
            _ => "正在等待摄像头画面…".to_string(),
        }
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
    mut nodes: Query<(&mut Node, Option<&ProgressFill>, Option<&GroupProgressFill>)>,
    mut texts: ParamSet<(
        Query<&mut Text, With<RepText>>,
        Query<(&mut Text, &mut TextColor), With<StatusText>>,
        Query<&mut Text, With<GuidanceText>>,
        Query<&mut Text, With<MetricText>>,
        Query<(&mut Text, &mut TextColor), With<LiveCueText>>,
        Query<&mut Text, With<GroupText>>,
    )>,
    buttons: Query<(Entity, Has<InteractionDisabled>), With<EndSetButton>>,
    mut commands: Commands,
) {
    let can_end_set = state.stage_is_active() && !state.is_paused() && !state.is_demo_only();
    for (entity, disabled) in &buttons {
        if !can_end_set && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        } else if can_end_set && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        }
    }

    // One pure snapshot: the big numbers can only say what the flow says.
    let hud = WorkoutHud::new(&state);
    for mut text in &mut texts.p0() {
        if text.as_str() != hud.rep_label {
            **text = hud.rep_label.clone();
        }
    }
    for mut text in &mut texts.p5() {
        if text.as_str() != hud.group_label {
            **text = hud.group_label.clone();
        }
    }
    for (mut node, rep, group) in &mut nodes {
        if rep.is_some() {
            node.width = percent((hud.rep_progress * 100.0).clamp(0.0, 100.0));
        } else if group.is_some() {
            node.width = percent((hud.group_progress * 100.0).clamp(0.0, 100.0));
        }
    }

    let camera_failed = matches!(runtime.status().camera, CameraState::Failed(_));
    let (status, color) = if state.is_complete() {
        (format!("{} · 训练结束", hud.group_label), theme::ACCENT)
    } else if state.is_paused() {
        (
            "训练已暂停 · 计次与倒计时已停止".to_string(),
            theme::WARNING,
        )
    } else if state.is_demo_only() {
        (
            "无识别伴练 · 手动计数中（未启用姿态评估）".to_string(),
            theme::ACCENT,
        )
    } else if camera_failed {
        ("摄像头不可用 · 计数已停止".to_string(), theme::DANGER)
    } else if runtime.observation().is_none() {
        ("正在读取画面…".to_string(), theme::TEXT_MUTED)
    } else {
        (
            counting_status(state.exercise_id()).to_string(),
            theme::ACCENT,
        )
    };
    for (mut text, mut text_color) in &mut texts.p1() {
        if text.as_str() != status {
            **text = status.clone();
        }
        text_color.0 = color;
    }

    let guidance_text = if state.is_paused() {
        "按 Space 或「继续训练」恢复；暂停期间的动作不会补算。".to_string()
    } else if state.is_demo_only() {
        if state.exercise_id().is_custom() {
            crate::exercise_catalog::CUSTOM_DEMO_ONLY_NOTICE.to_string()
        } else {
            demo_only::DEMO_ONLY_TRAINING_HINT.to_string()
        }
    } else if let CameraState::Failed(error) = &runtime.status().camera {
        demo_only::fault_guidance(error)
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
        None if state.is_demo_only() => {
            (demo_only::DEMO_ONLY_LIVE_CUE.to_string(), theme::TEXT_MUTED)
        }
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
        "采集 {capture_fps:.1} FPS · 推理 {inference_fps:.1} FPS（单帧 {latency_ms:.0} ms）· 可见关键点 {visible}/8 · 动作幅度 {:.0}%{}",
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

/// The FPS / latency line is hidden by default and only appears when
/// `camera.show_debug_metrics` is on (settings centre #34 owns the switch).
fn sync_debug_line(session: Res<AppSession>, mut lines: Query<&mut Node, With<MetricText>>) {
    let display = if session.show_debug_metrics() {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut lines {
        if node.display != display {
            node.display = display;
        }
    }
}

fn sync_overlays(state: Res<WorkoutState>, mut pause: Query<&mut Node, With<PauseOverlay>>) {
    for mut node in &mut pause {
        node.display = if state.is_paused() {
            Display::Flex
        } else {
            Display::None
        };
    }
}

fn sync_header(
    state: Res<WorkoutState>,
    custom: Res<CustomExercises>,
    mut titles: Query<&mut Text, (With<WorkoutHeaderTitle>, Without<HeaderSetText>)>,
    mut sets: Query<&mut Text, (With<HeaderSetText>, Without<WorkoutHeaderTitle>)>,
) {
    let name = custom.name_zh(state.exercise_id());
    let label = if state.is_complete() {
        format!("{name} · 训练完成")
    } else if state.is_paused() {
        format!("{name} · 已暂停")
    } else if state.is_demo_only() {
        "无识别伴练 · 本组进行中".to_string()
    } else {
        format!("{name} · 本组进行中")
    };
    for mut text in &mut titles {
        if text.as_str() != label {
            **text = label.to_string();
        }
    }
    let hud = WorkoutHud::new(&state);
    let set_label = format!("RAIDEN HEALTH · {}", hud.set_label);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::companion::COMPANION_CLOSED_NOTICE;

    #[test]
    fn the_far_reading_hud_copy_stays_gentle_and_non_medical() {
        let copy = [
            "有效次数 / 目标次数",
            "已完成 0 / 3 组",
            "组进度",
            "暂无提示，保持稳定节奏。",
            "训练已暂停，提示已收起。",
            "计数中 · 站稳后下蹲",
            "训练已暂停 · 计次与倒计时已停止",
            "摄像头不可用 · 计数已停止",
            SHORTCUT_HINT,
            rep_rule_copy(raiden_exercise::ExerciseId::GobletSquat),
            rep_rule_copy(raiden_exercise::ExerciseId::BicepsCurl),
            counting_status(raiden_exercise::ExerciseId::GobletSquat),
            counting_status(raiden_exercise::ExerciseId::BicepsCurl),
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

    #[test]
    fn the_biceps_curl_follow_along_uses_its_own_counting_rule() {
        let curl = rep_rule_copy(raiden_exercise::ExerciseId::BicepsCurl);
        assert!(curl.contains("弯举"));
        assert!(!curl.contains("下蹲"));
        assert!(counting_status(raiden_exercise::ExerciseId::BicepsCurl).contains("弯举"));
    }

    #[test]
    fn the_lateral_raise_follow_along_uses_its_own_counting_rule() {
        let raise = rep_rule_copy(raiden_exercise::ExerciseId::LateralRaise);
        assert!(raise.contains("肩高"));
        assert!(raise.contains("两侧"));
        assert!(!raise.contains("下蹲"));
        assert!(counting_status(raiden_exercise::ExerciseId::LateralRaise).contains("两侧"));
    }

    #[test]
    #[allow(
        clippy::assertions_on_constants,
        reason = "the test pins the discrete HUD size tokens against pre-#85 baselines"
    )]
    fn the_super_sized_rep_counter_stays_within_the_frame_budget() {
        // The old HUD used 72 px; the far-field scale tops out at 104 px on
        // common desktop viewports and steps down to 84 px in 800×600 so the
        // counter never wraps or overflows its column.
        assert!(workout_layout::HUD_REP_TOKENS[0] >= 96.0);
        assert!(workout_layout::HUD_REP_TOKENS[0] <= 112.0);
        assert!((24.0..=48.0).contains(&workout_layout::HUD_CUE_FONT));
        assert!(workout_layout::rep_font_for_panel_width(520.0) >= 96.0);
        assert!(
            workout_layout::rep_font_for_panel_width(342.0) >= workout_layout::HUD_REP_TOKENS[4]
        );
    }
}

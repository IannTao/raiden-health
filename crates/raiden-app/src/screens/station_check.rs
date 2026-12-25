//! Station self-check screen: live camera preview, keypoint overlay and the
//! 1.5 second unlock gate.

use std::sync::Arc;
use std::time::Duration;

use bevy::asset::RenderAssetUsages;
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::observe;

use crate::pose::{CameraState, ModelState, PoseRuntime, PreviewFrame};
use crate::screens::Screen;
use crate::session::AppSession;
use crate::voice::{self, VoiceRuntime};
use crate::workout::WorkoutState;
use crate::{demo_only, scroll, theme, ui};
use raiden_flow::Stage;
use raiden_pose::keypoint::KeypointKind;
use raiden_pose::station::{StationConfig, StationState};
use raiden_voice::{SpeechPriority, StopReason};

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

/// Root of the translucent human reference figure; hidden by its switch.
#[derive(Component)]
struct ReferenceFigureRoot;

/// One part of the translucent human reference figure (head, torso, limbs).
#[derive(Component)]
struct ReferenceFigurePart;

#[derive(Component)]
struct CountdownOverlay;

#[derive(Component)]
struct CountdownNumberText;

#[derive(Component)]
struct CountdownHintText;

#[derive(Component)]
struct CancelCountdownButton;

pub fn plugin(app: &mut App) {
    app.init_resource::<StationVoiceGuide>()
        .init_resource::<StationRelock>()
        .add_systems(OnEnter(Screen::StationCheck), setup)
        .add_systems(
            Update,
            (
                handle_station_shortcuts,
                poll_runtime,
                drive_station_flow,
                forward_station_voice,
                sync_preview,
                sync_status,
                sync_countdown_overlay,
                sync_set_label,
                sync_start_button,
                sync_reference_frame,
                sync_station_metric_visibility,
            )
                .chain()
                .run_if(in_state(Screen::StationCheck)),
        );
}

fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut guide: ResMut<StationVoiceGuide>,
    mut relock: ResMut<StationRelock>,
) {
    guide.reset();
    relock.armed = true;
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
            DespawnOnExit(Screen::StationCheck),
        ))
        .with_children(|root| {
            root.spawn(Node {
                width: percent(100),
                max_width: px(920),
                height: percent(100),
                min_height: px(0),
                flex_direction: FlexDirection::Column,
                row_gap: px(16),
                ..default()
            })
            .with_children(|page| {
                page.spawn(header());
                page.spawn(Node {
                    width: percent(100),
                    flex_grow: 1.0,
                    min_height: px(0),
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
            spawn_reference_figure(preview);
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
            spawn_countdown_overlay(preview);
        });
}

/// Translucent human silhouette showing where the full body must appear. The
/// shape is intentionally coarse: it marks the shoulder-to-ankle area the
/// self-check already measures, and only changes colour before/after the body
/// is in frame.
fn spawn_reference_figure(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: percent(29),
                top: percent(4),
                width: percent(42),
                height: percent(92),
                ..default()
            },
            ReferenceFigureRoot,
        ))
        .with_children(|figure| {
            figure.spawn(reference_part(Node {
                left: percent(37),
                top: percent(0),
                width: percent(26),
                height: percent(15),
                ..default()
            }));
            figure.spawn(reference_part(Node {
                left: percent(17),
                top: percent(17),
                width: percent(66),
                height: percent(40),
                ..default()
            }));
            figure.spawn(reference_part(Node {
                left: percent(1),
                top: percent(19),
                width: percent(13),
                height: percent(42),
                ..default()
            }));
            figure.spawn(reference_part(Node {
                left: percent(86),
                top: percent(19),
                width: percent(13),
                height: percent(42),
                ..default()
            }));
            figure.spawn(reference_part(Node {
                left: percent(25),
                top: percent(58),
                width: percent(17),
                height: percent(42),
                ..default()
            }));
            figure.spawn(reference_part(Node {
                left: percent(58),
                top: percent(58),
                width: percent(17),
                height: percent(42),
                ..default()
            }));
        });
}

fn reference_part(node: Node) -> impl Bundle {
    (
        Node {
            position_type: PositionType::Absolute,
            border: UiRect::all(px(2)),
            border_radius: BorderRadius::all(px(999)),
            ..node
        },
        BackgroundColor(theme::WARNING.with_alpha(0.10)),
        BorderColor::all(theme::WARNING.with_alpha(0.45)),
        ReferenceFigurePart,
    )
}

fn spawn_countdown_overlay(parent: &mut ChildSpawnerCommands<'_>) {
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
            BackgroundColor(Color::srgba(0.02, 0.03, 0.04, 0.72)),
            CountdownOverlay,
        ))
        .with_children(|overlay| {
            overlay
                .spawn(Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: px(10),
                    padding: UiRect::all(px(22)),
                    ..default()
                })
                .with_children(|card| {
                    card.spawn((ui::text("3", 92.0, theme::ACCENT), CountdownNumberText));
                    card.spawn((
                        ui::text(COUNTDOWN_HINT, 19.0, theme::TEXT_PRIMARY),
                        CountdownHintText,
                    ));
                    card.spawn(ui::text(COUNTDOWN_CANCEL_HINT, 14.0, theme::TEXT_MUTED));
                });
        });
}

fn spawn_panel(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            scroll::region(Node {
                flex_grow: 1.0,
                min_height: px(0),
                min_width: px(0),
                flex_direction: FlexDirection::Column,
                row_gap: px(12),
                padding: UiRect::all(px(24)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                ..default()
            }),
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
                AUTO_START_DESCRIPTION,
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
                        START_WAITING_LABEL,
                        17.0,
                        ui::ButtonPalette::primary(),
                        percent(100),
                        StartWorkoutLabel,
                    ),
                    StartWorkoutButton,
                    observe(
                        |_: On<PointerClick>,
                         runtime: Res<PoseRuntime>,
                         mut state: ResMut<WorkoutState>| {
                            if runtime.is_unlocked() {
                                // Manual mode starts directly; automatic mode
                                // is driven by the station flow below.
                                state.mark_station_ready();
                            }
                        },
                    ),
                ))
                .insert(InteractionDisabled);
            panel
                .spawn((
                    ui::button(
                        CANCEL_COUNTDOWN_LABEL,
                        16.0,
                        ui::ButtonPalette::secondary(),
                        percent(100),
                    ),
                    CancelCountdownButton,
                ))
                .insert(InteractionDisabled)
                .insert(observe(
                    |_: On<PointerClick>,
                     mut runtime: ResMut<PoseRuntime>,
                     mut state: ResMut<WorkoutState>,
                     mut voice: ResMut<VoiceRuntime>,
                     mut commands: Commands,
                     mut relock: ResMut<StationRelock>| {
                        if state.cancel_countdown() {
                            runtime.reset_station();
                            relock.armed = false;
                            voice.stop(StopReason::Skipped);
                            voice.stop_playback(&mut commands);
                        }
                    },
                ));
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
                    crate::workout::SKIP_EXERCISE_LABEL,
                    16.0,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                ),
                observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                    state.skip_exercise();
                }),
            ));
            panel.spawn((
                ui::button(
                    demo_only::SWITCH_TO_DEMO_LABEL,
                    16.0,
                    ui::ButtonPalette::primary(),
                    percent(100),
                ),
                observe(
                    |_: On<PointerClick>,
                     mut state: ResMut<WorkoutState>,
                     mut next_screen: ResMut<NextState<Screen>>| {
                        if state.switch_to_demo_only() {
                            next_screen.set(Screen::WorkoutPreview);
                        }
                    },
                ),
            ));
            panel.spawn(ui::paragraph(
                demo_only::FAULT_STILL_AVAILABLE,
                12.5,
                theme::TEXT_MUTED,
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
            scroll::spawn_scrollbar(panel);
        });
}

/// Visible copy for the automatic start. Kept in one place so the wording
/// test covers exactly what the screen renders.
const AUTO_START_DESCRIPTION: &str = "请站到镜头前 2–3 米处，让人形参考框包住头顶到脚踝。肩、髋、膝、踝\
     连续稳定可见满 1.5 秒后自动开始 3 秒倒数并进入跟练；中途丢失会重新计时。\
     想自己掌控时，可在设置里切回手动开始。";
const COUNTDOWN_HINT: &str = "站稳别动，即将自动开始跟练";
const COUNTDOWN_CANCEL_HINT: &str = "按 Space 或离开参考框可取消";
const COUNTDOWN_PANEL_HINT: &str = "保持自然站立，离开参考框会立即取消倒数。";
const AUTO_START_READY_HINT: &str = "保持站立，3 秒倒数后进入跟练。";
const MANUAL_READY_HINT: &str = "已连续稳定保持 1.5 秒。点击下方「开始跟练」。";
const GUIDE_FALLBACK: &str = "请站到镜头前 2–3 米处，让头顶到脚踝完整入框。";
const START_WAITING_LABEL: &str = "开始跟练（等待站位确认）";
const START_MANUAL_LABEL: &str = "开始跟练";
const START_ARMED_LABEL: &str = "站位已锁定，即将自动开始";
const START_COUNTING_LABEL: &str = "自动倒数中…";
const CANCEL_COUNTDOWN_LABEL: &str = "取消倒数（Space）";
const COUNTING_TITLE: &str = "站位已确认，准备开始";
const AUTO_READY_TITLE: &str = "站位已确认，即将自动开始";
const MANUAL_READY_TITLE: &str = "站位已确认，可以开始跟练";

/// How long the body must stay completely out of frame before one gentle
/// standing-position sentence is spoken.
const STATION_GUIDE_DELAY: Duration = Duration::from_secs(4);
/// A second guidance sentence cannot play before this much time has passed,
/// so an unready user is never nagged every frame.
const STATION_GUIDE_COOLDOWN: Duration = Duration::from_secs(20);

/// Deterministic 4-second station-guidance timer with a cooldown. Pure data so
/// the no-device tests can drive it with synthesized timestamps.
/// Guards against a stale "Ready" frame racing the reset request: after a
/// cancelled countdown the auto-start stays disarmed until a fresh
/// `Holding` snapshot proves the 1.5-second hold is accumulating again.
#[derive(Resource, Debug, Clone, Copy)]
struct StationRelock {
    armed: bool,
}

impl Default for StationRelock {
    fn default() -> Self {
        Self { armed: true }
    }
}

#[derive(Resource, Debug, Clone)]
struct StationVoiceGuide {
    missing_since: Option<Duration>,
    last_spoken: Option<Duration>,
    delay: Duration,
    cooldown: Duration,
}

impl Default for StationVoiceGuide {
    fn default() -> Self {
        Self::new(STATION_GUIDE_DELAY, STATION_GUIDE_COOLDOWN)
    }
}

impl StationVoiceGuide {
    fn new(delay: Duration, cooldown: Duration) -> Self {
        Self {
            missing_since: None,
            last_spoken: None,
            delay,
            cooldown,
        }
    }

    /// A fresh station visit starts with no elapsed out-of-frame time and no
    /// cooldown carried over from the previous set.
    fn reset(&mut self) {
        self.missing_since = None;
        self.last_spoken = None;
    }

    /// The body is in frame again: the 4-second timer starts over.
    fn mark_present(&mut self) {
        self.missing_since = None;
    }

    /// Returns `true` exactly when one guidance sentence is due. Marks the
    /// sentence as spoken so the cooldown starts.
    fn observe(&mut self, at: Duration, in_frame: bool) -> bool {
        if in_frame {
            self.mark_present();
            return false;
        }
        let missing_since = *self.missing_since.get_or_insert(at);
        if at.saturating_sub(missing_since) < self.delay {
            return false;
        }
        if self
            .last_spoken
            .is_some_and(|last| at.saturating_sub(last) < self.cooldown)
        {
            return false;
        }
        self.last_spoken = Some(at);
        true
    }
}

/// Runs the station gate: auto-lock, the 3-second countdown, out-of-frame
/// cancellation and the single 4-second guidance sentence.
fn drive_station_flow(
    mut runtime: ResMut<PoseRuntime>,
    mut state: ResMut<WorkoutState>,
    mut voice: ResMut<VoiceRuntime>,
    mut commands: Commands,
    mut last_tick: Local<Option<Duration>>,
    mut guide: ResMut<StationVoiceGuide>,
    mut relock: ResMut<StationRelock>,
) {
    let Some(stage) = state.stage() else {
        *last_tick = None;
        return;
    };
    if !matches!(stage, Stage::StationCheck | Stage::Countdown) {
        *last_tick = None;
        guide.mark_present();
        return;
    }

    if state.is_counting_down() {
        if !runtime.status().can_analyse()
            || !runtime
                .station()
                .is_some_and(|snapshot| snapshot.is_ready())
        {
            if state.station_lost() {
                // One missing frame is enough: go back to the self-check and
                // require the full 1.5 seconds again.
                runtime.reset_station();
                relock.armed = false;
                *last_tick = None;
                voice.stop(StopReason::Skipped);
                voice.stop_playback(&mut commands);
            }
            return;
        }
        let Some(timestamp) = runtime
            .observation()
            .map(|observation| observation.timestamp)
        else {
            return;
        };
        // A smaller timestamp means a new capture timeline (for example a
        // re-entered station screen); rebase instead of freezing.
        if let Some(previous) = *last_tick
            && timestamp > previous
        {
            state.tick_countdown(timestamp - previous);
        }
        *last_tick = Some(timestamp);
        return;
    }

    *last_tick = None;
    if runtime
        .station()
        .is_some_and(|snapshot| matches!(&snapshot.state, StationState::Holding { .. }))
    {
        // A real hold is running, so a later Ready is a new lock rather than
        // the frame that was in flight when the reset was requested.
        relock.armed = true;
    }
    if runtime.is_unlocked() {
        guide.mark_present();
        if state.auto_countdown() && relock.armed {
            state.mark_station_ready();
        }
        return;
    }

    if !runtime.status().can_analyse() {
        return;
    }
    let Some(timestamp) = runtime
        .observation()
        .map(|observation| observation.timestamp)
    else {
        return;
    };
    let in_frame = runtime.station().is_some_and(|snapshot| {
        matches!(
            &snapshot.state,
            StationState::Holding { .. } | StationState::Ready { .. }
        )
    });
    if guide.observe(timestamp, in_frame) {
        let text = runtime
            .station()
            .and_then(|snapshot| match &snapshot.state {
                StationState::Waiting(issue) => Some(issue.hint_zh()),
                _ => None,
            })
            .unwrap_or(GUIDE_FALLBACK);
        voice.speak_priority(text, SpeechPriority::StationGuidance);
    }
}

fn forward_station_voice(mut state: ResMut<WorkoutState>, mut voice: ResMut<VoiceRuntime>) {
    if let Some(prompt) = state.take_pending_voice() {
        voice.speak_priority(&prompt.text, prompt.priority);
    }
}

/// `Space` during the countdown cancels it and requires the full 1.5-second
/// hold again, exactly like stepping out of the reference frame.
fn handle_station_shortcuts(
    keys: Res<ButtonInput<KeyCode>>,
    mut runtime: ResMut<PoseRuntime>,
    mut state: ResMut<WorkoutState>,
    mut voice: ResMut<VoiceRuntime>,
    mut commands: Commands,
    mut relock: ResMut<StationRelock>,
) {
    if !state.is_counting_down() || !keys.just_pressed(KeyCode::Space) {
        return;
    }
    if state.cancel_countdown() {
        runtime.reset_station();
        relock.armed = false;
        voice.stop(StopReason::Skipped);
        voice.stop_playback(&mut commands);
    }
}

fn sync_countdown_overlay(
    state: Res<WorkoutState>,
    mut overlays: Query<&mut Node, With<CountdownOverlay>>,
    mut numbers: Query<&mut Text, (With<CountdownNumberText>, Without<CountdownHintText>)>,
    mut hints: Query<&mut Text, (With<CountdownHintText>, Without<CountdownNumberText>)>,
) {
    let active = state.is_counting_down();
    for mut node in &mut overlays {
        node.display = if active { Display::Flex } else { Display::None };
    }
    if !active {
        return;
    }
    let seconds = state.countdown_seconds().max(1);
    let number = seconds.to_string();
    for mut text in &mut numbers {
        if text.as_str() != number {
            **text = number.clone();
        }
    }
    let hint = format!("站稳别动，{seconds} 秒后自动开始跟练");
    for mut text in &mut hints {
        if text.as_str() != hint {
            **text = hint.clone();
        }
    }
}

fn sync_reference_frame(
    session: Res<AppSession>,
    runtime: Res<PoseRuntime>,
    mut roots: Query<&mut Node, With<ReferenceFigureRoot>>,
    mut parts: Query<(&mut BackgroundColor, &mut BorderColor), With<ReferenceFigurePart>>,
) {
    // #36: the reference frame switch applies live while the station preview
    // keeps running, without re-entering the screen.
    let show_frame = session.show_reference_frame();
    for mut node in &mut roots {
        let display = if show_frame {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
    }
    if !show_frame {
        return;
    }
    let locked = runtime.is_unlocked()
        || runtime.station().is_some_and(|snapshot| {
            matches!(
                &snapshot.state,
                StationState::Holding { .. } | StationState::Ready { .. }
            )
        });
    let (fill, border) = if locked {
        (
            theme::ACCENT.with_alpha(0.16),
            theme::ACCENT.with_alpha(0.85),
        )
    } else {
        (
            theme::WARNING.with_alpha(0.08),
            theme::WARNING.with_alpha(0.40),
        )
    };
    for (mut background, mut border_color) in &mut parts {
        if background.0 != fill {
            background.0 = fill;
        }
        border_color.set_all(border);
    }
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
    clippy::too_many_arguments,
    reason = "Bevy 系统的 Query/ParamSet 参数天生复杂，拆类型别名反而更难读"
)]
fn sync_preview(
    session: Res<AppSession>,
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
        (CameraState::Failed(error), _) => demo_only::fault_guidance(error),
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

    let show_keypoints = session.show_keypoints();
    let pose = runtime
        .observation()
        .and_then(|observation| observation.pose.as_ref());
    let threshold = StationConfig::default().visibility_threshold;
    for (dot, mut node, mut color) in &mut dots {
        if !show_keypoints {
            node.display = Display::None;
            continue;
        }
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

/// #36: the FPS / latency line is a debug aid and stays hidden unless the
/// user turned it on in the settings centre (default off). The switch applies
/// live on the still-running station preview.
fn sync_station_metric_visibility(
    session: Res<AppSession>,
    mut metrics: Query<&mut Node, With<StationMetricText>>,
) {
    let display = if session.show_debug_metrics() {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut metrics {
        if node.display != display {
            node.display = display;
        }
    }
}

#[allow(
    clippy::type_complexity,
    reason = "Bevy 系统的 Query/ParamSet 参数天生复杂，拆类型别名反而更难读"
)]
fn sync_status(
    runtime: Res<PoseRuntime>,
    state: Res<WorkoutState>,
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

    if state.is_counting_down() {
        fill = 1.0;
    }

    let (title, hint, countdown) = if state.is_counting_down() {
        let remaining = state.countdown_seconds().max(1);
        (
            COUNTING_TITLE.to_string(),
            COUNTDOWN_PANEL_HINT.to_string(),
            format!("{remaining} 秒后自动开始跟练 · 按 Space 取消"),
        )
    } else {
        match (&status.camera, &status.model) {
            (CameraState::Failed(error), _) => (
                demo_only::fault_title(error),
                demo_only::fault_guidance(error),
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
                        let (title, hint) = if state.auto_countdown() {
                            (
                                AUTO_READY_TITLE.to_string(),
                                AUTO_START_READY_HINT.to_string(),
                            )
                        } else {
                            (
                                MANUAL_READY_TITLE.to_string(),
                                format!("{MANUAL_READY_HINT}（前斜角约 {yaw_degrees:.0}°）"),
                            )
                        };
                        (title, hint, String::new())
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
        }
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

#[allow(
    clippy::type_complexity,
    reason = "Bevy 系统的 Query 参数天生复杂，拆类型别名反而更难读"
)]
fn sync_start_button(
    runtime: Res<PoseRuntime>,
    state: Res<WorkoutState>,
    mut commands: Commands,
    buttons: Query<(Entity, Has<InteractionDisabled>), With<StartWorkoutButton>>,
    mut labels: Query<&mut Text, With<StartWorkoutLabel>>,
    mut cancels: Query<
        (Entity, &mut Node, Has<InteractionDisabled>),
        (With<CancelCountdownButton>, Without<StartWorkoutButton>),
    >,
) {
    let counting_down = state.is_counting_down();
    let unlocked = runtime.is_unlocked();
    let label = if counting_down {
        START_COUNTING_LABEL
    } else if unlocked && state.auto_countdown() {
        START_ARMED_LABEL
    } else if unlocked {
        START_MANUAL_LABEL
    } else {
        START_WAITING_LABEL
    };
    for mut text in &mut labels {
        if text.as_str() != label {
            **text = label.to_string();
        }
    }
    // The manual start button is usable only when the automatic countdown is
    // off; in automatic mode the station flow owns the transition.
    let start_enabled = unlocked && !state.auto_countdown();
    for (entity, disabled) in &buttons {
        if start_enabled && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !start_enabled && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        }
    }
    for (entity, mut node, disabled) in &mut cancels {
        node.display = if counting_down {
            Display::Flex
        } else {
            Display::None
        };
        if counting_down && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !counting_down && !disabled {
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

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_pose::station::StationIssue;

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn four_seconds_out_of_frame_produces_exactly_one_guidance_sentence() {
        let mut guide = StationVoiceGuide::default();
        let cases = [
            (0, false, false),
            (3_999, false, false),
            (4_000, false, true),
            (4_001, false, false),
            (10_000, false, false),
            (23_999, false, false),
            (24_000, false, true),
        ];
        for (at, in_frame, expected) in cases {
            assert_eq!(
                guide.observe(ms(at), in_frame),
                expected,
                "guidance decision at {at} ms"
            );
        }
    }

    #[test]
    fn entering_the_frame_resets_the_four_second_timer() {
        let mut guide = StationVoiceGuide::new(ms(4_000), ms(20_000));
        assert!(!guide.observe(ms(0), false));
        assert!(!guide.observe(ms(3_500), false));
        // Back in frame before the delay: the timer starts over.
        assert!(!guide.observe(ms(3_600), true));
        assert!(!guide.observe(ms(7_000), false));
        assert!(!guide.observe(ms(7_599), false));
        assert!(guide.observe(ms(11_000), false));
    }

    #[test]
    fn the_cooldown_blocks_a_second_sentence_even_after_a_reset() {
        let mut guide = StationVoiceGuide::new(ms(4_000), ms(20_000));
        assert!(!guide.observe(ms(0), false));
        assert!(guide.observe(ms(4_000), false));
        assert!(!guide.observe(ms(4_100), true));
        assert!(!guide.observe(ms(4_200), false));
        // A new 4-second episode finishes at 8.2 s, but the 20-second
        // cooldown from 4 s has not elapsed.
        assert!(!guide.observe(ms(8_200), false));
        assert!(!guide.observe(ms(23_999), false));
        assert!(guide.observe(ms(24_000), false));
    }

    #[test]
    fn the_station_guidance_ignores_a_body_that_is_already_holding() {
        let mut guide = StationVoiceGuide::default();
        for at in [0, 1_000, 4_000, 40_000] {
            assert!(!guide.observe(ms(at), true));
        }
    }

    #[test]
    fn visible_copy_avoids_absolute_and_medical_wording() {
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方", "及格"];
        let mut texts = vec![
            AUTO_START_DESCRIPTION,
            COUNTDOWN_HINT,
            COUNTDOWN_CANCEL_HINT,
            COUNTDOWN_PANEL_HINT,
            AUTO_START_READY_HINT,
            MANUAL_READY_HINT,
            GUIDE_FALLBACK,
            START_WAITING_LABEL,
            START_MANUAL_LABEL,
            START_ARMED_LABEL,
            START_COUNTING_LABEL,
            CANCEL_COUNTDOWN_LABEL,
            COUNTING_TITLE,
            AUTO_READY_TITLE,
            MANUAL_READY_TITLE,
        ];
        for issue in [
            StationIssue::NoPerson,
            StationIssue::MissingKeypoints(vec![KeypointKind::LeftAnkle]),
            StationIssue::OutOfFrame,
            StationIssue::TooFar,
            StationIssue::NotStanding,
            StationIssue::SideOn { yaw_degrees: 70.0 },
        ] {
            texts.push(issue.hint_zh());
        }
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains banned word {word}");
            }
        }
    }
}

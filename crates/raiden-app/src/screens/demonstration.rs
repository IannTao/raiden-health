//! Opening demonstration screen: 3D viewport plus minimal overlay controls.

use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::ui_widgets::observe;

use crate::avatar::{
    self, AvatarPicker, AvatarRequests, AvatarState, CameraPreset, DemoClock, DemoStatus, FpsMeter,
    OrbitCamera, demo::DemoOutcome,
};
use crate::screens::Screen;
use crate::session::AppSession;
use crate::voice::{self, VoiceRuntime};
use crate::workout::WorkoutState;
use crate::{theme, ui};
use raiden_voice::StopReason;

const PANEL: Color = Color::srgba(0.043, 0.055, 0.071, 0.86);
const PANEL_BORDER: Color = Color::srgba(0.29, 0.34, 0.40, 0.7);

#[derive(Component)]
struct DemoTimeText;

#[derive(Component)]
struct DemoProgressFill;

#[derive(Component)]
struct DemoAvatarText;

#[derive(Component)]
struct DemoTopAvatarText;

#[derive(Component)]
struct DemoStatusText;

#[derive(Component)]
struct DemoFpsText;

#[derive(Component)]
struct PresetButton(CameraPreset);

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(Screen::Demonstration), setup)
        .add_systems(
            Update,
            (
                sync_clock_text,
                sync_avatar_text,
                sync_status_text,
                sync_fps_text,
                sync_progress,
                sync_preset_borders,
                skip_with_keyboard,
            )
                .run_if(in_state(Screen::Demonstration)),
        );
}

fn setup(
    mut commands: Commands,
    session: Res<AppSession>,
    state: Res<AvatarState>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if !session.can_start_workout() {
        next_screen.set(Screen::SafetyGate);
        return;
    }

    commands
        .spawn((
            Node {
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect::all(px(20)),
                row_gap: px(16),
                ..default()
            },
            DespawnOnExit(Screen::Demonstration),
        ))
        .with_children(|root| {
            root.spawn(top_bar(&state));
            root.spawn(bottom_bar());
        });
}

fn top_bar(state: &AvatarState) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(12),
            padding: UiRect::axes(px(20), px(14)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(16)),
            ..default()
        },
        BackgroundColor(PANEL),
        BorderColor::all(PANEL_BORDER),
        children![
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
                            row_gap: px(3),
                            ..default()
                        },
                        children![
                            ui::text("RAIDEN HEALTH · 开场示范", 12.0, theme::ACCENT),
                            ui::text("哑铃高脚杯深蹲", 26.0, theme::TEXT_PRIMARY),
                        ],
                    ),
                    (
                        Node {
                            flex_direction: FlexDirection::Column,
                            align_items: AlignItems::End,
                            row_gap: px(3),
                            ..default()
                        },
                        children![
                            (
                                ui::text(state.avatar_label(), 13.0, theme::TEXT_MUTED),
                                DemoTopAvatarText,
                            ),
                            (ui::text("00:00 / 00:36", 17.0, theme::ACCENT), DemoTimeText),
                        ],
                    ),
                ],
            ),
            (
                Node {
                    width: percent(100),
                    height: px(5),
                    border_radius: BorderRadius::all(px(999)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(theme::SURFACE_ALT),
                children![(
                    Node {
                        width: percent(0),
                        height: percent(100),
                        border_radius: BorderRadius::all(px(999)),
                        ..default()
                    },
                    BackgroundColor(theme::ACCENT),
                    DemoProgressFill,
                )],
            ),
        ],
    )
}

fn bottom_bar() -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(10),
            padding: UiRect::axes(px(20), px(14)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(16)),
            ..default()
        },
        BackgroundColor(PANEL),
        BorderColor::all(PANEL_BORDER),
        children![
            (
                Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: px(12),
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: px(8),
                    ..default()
                },
                children![
                    (
                        ui::text(
                            "鼠标左键拖动旋转视角 · 滚轮缩放 · 正面/侧面一键切换",
                            13.0,
                            theme::TEXT_FAINT,
                        ),
                        DemoStatusText,
                    ),
                    ui::text("", 13.0, theme::TEXT_FAINT),
                ],
            ),
            (
                Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: px(10),
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: px(8),
                    ..default()
                },
                children![
                    preset_button("正面视角", CameraPreset::Front),
                    preset_button("侧面视角", CameraPreset::Side),
                    pick_button(),
                    restore_button(),
                    (Node {
                        flex_grow: 1.0,
                        min_width: px(8),
                        ..default()
                    },),
                    voice::mute_button(),
                    skip_button(),
                ],
            ),
            (
                Node {
                    width: percent(100),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                },
                children![
                    (ui::text("", 13.0, theme::TEXT_MUTED), DemoAvatarText),
                    voice::status_text(),
                    (ui::text("", 12.0, theme::TEXT_FAINT), DemoFpsText),
                ],
            ),
            ui::text(
                format!("内置素材：{}", raiden_avatar::DEFAULT_AVATAR_CREDIT),
                12.0,
                theme::TEXT_FAINT,
            ),
        ],
    )
}

fn preset_button(label: &'static str, preset: CameraPreset) -> impl Bundle {
    (
        ui::button(label, 16.0, ui::ButtonPalette::secondary(), px(118)),
        PresetButton(preset),
        observe(move |_: On<PointerClick>, mut orbit: ResMut<OrbitCamera>| {
            orbit.set_preset(preset);
        }),
    )
}

fn pick_button() -> impl Bundle {
    (
        ui::button(
            "选择本地 .glb",
            16.0,
            ui::ButtonPalette::secondary(),
            px(168),
        ),
        observe(|_: On<PointerClick>, mut picker: ResMut<AvatarPicker>| {
            avatar::request_local_avatar(&mut picker);
        }),
    )
}

fn restore_button() -> impl Bundle {
    (
        ui::button(
            "恢复默认角色",
            16.0,
            ui::ButtonPalette::secondary(),
            px(158),
        ),
        observe(
            |_: On<PointerClick>, mut requests: ResMut<AvatarRequests>| {
                avatar::request_builtin_avatar(&mut requests);
            },
        ),
    )
}

fn skip_button() -> impl Bundle {
    (
        ui::button("跳过示范", 17.0, ui::ButtonPalette::primary(), px(148)),
        observe(
            |_: On<PointerClick>,
             mut status: ResMut<DemoStatus>,
             mut voice: ResMut<VoiceRuntime>,
             mut commands: Commands,
             mut workout: ResMut<WorkoutState>,
             mut next_screen: ResMut<NextState<Screen>>| {
                voice.stop(StopReason::Skipped);
                voice.stop_playback(&mut commands);
                status.0 = DemoOutcome::Skipped;
                workout.skip_demonstration();
                next_screen.set(Screen::StationCheck);
            },
        ),
    )
}

fn sync_progress(timeline: Res<DemoClock>, mut fills: Query<&mut Node, With<DemoProgressFill>>) {
    let percent_done = timeline.0.progress() * 100.0;
    for mut node in &mut fills {
        node.width = percent(percent_done);
    }
}

fn sync_clock_text(
    time: Res<Time>,
    timeline: Res<DemoClock>,
    mut accumulator: Local<f32>,
    mut times: Query<&mut Text, With<DemoTimeText>>,
) {
    *accumulator += time.delta_secs();
    if *accumulator < 0.15 {
        return;
    }
    *accumulator = 0.0;

    let elapsed = timeline.0.elapsed();
    let duration = timeline.0.duration();
    for mut text in &mut times {
        **text = format!("{} / {}", clock(elapsed), clock(duration));
    }
}

fn sync_avatar_text(
    time: Res<Time>,
    state: Res<AvatarState>,
    rig: Res<avatar::rig::AvatarRig>,
    mut accumulator: Local<f32>,
    mut avatars: Query<&mut Text, With<DemoAvatarText>>,
    mut top_labels: Query<&mut Text, (With<DemoTopAvatarText>, Without<DemoAvatarText>)>,
) {
    *accumulator += time.delta_secs();
    if *accumulator < 0.15 {
        return;
    }
    *accumulator = 0.0;
    let label = match &state.active {
        Some(active) if active.kind == avatar::AvatarKind::External => {
            format!("已加载本地角色 · {}", active.name)
        }
        Some(_) => format!("内置示范角色 · 已绑定 {} 个关节", rig.bound_count()),
        None => "正在准备示范角色…".to_string(),
    };
    for mut text in &mut avatars {
        **text = label.clone();
    }
    let top = state.avatar_label();
    for mut text in &mut top_labels {
        **text = top.clone();
    }
}

fn sync_status_text(
    time: Res<Time>,
    state: Res<AvatarState>,
    picker: Res<AvatarPicker>,
    mut accumulator: Local<f32>,
    mut statuses: Query<(&mut Text, &mut TextColor), With<DemoStatusText>>,
) {
    *accumulator += time.delta_secs();
    if *accumulator < 0.15 && !state.is_changed() {
        return;
    }
    *accumulator = 0.0;
    let (message, color) = if picker.is_open() {
        (
            "请在系统窗口中选择一个 .glb 文件…".to_string(),
            theme::ACCENT,
        )
    } else if state.loading {
        ("正在加载示范角色…".to_string(), theme::ACCENT)
    } else if let Some(notice) = &state.notice {
        let color = match notice.kind {
            avatar::NoticeKind::Warning => theme::WARNING,
            avatar::NoticeKind::Info => theme::ACCENT,
        };
        (notice.message.clone(), color)
    } else {
        (
            "鼠标左键拖动旋转视角 · 滚轮缩放 · 正面/侧面一键切换".to_string(),
            theme::TEXT_FAINT,
        )
    };
    for (mut text, mut text_color) in &mut statuses {
        **text = message.clone();
        text_color.0 = color;
    }
}

fn sync_fps_text(
    time: Res<Time>,
    fps: Res<FpsMeter>,
    mut accumulator: Local<f32>,
    mut texts: Query<&mut Text, With<DemoFpsText>>,
) {
    *accumulator += time.delta_secs();
    if *accumulator < 0.4 {
        return;
    }
    *accumulator = 0.0;
    for mut text in &mut texts {
        **text = format!("FPS {}", fps.frames_per_second());
    }
}

fn sync_preset_borders(
    orbit: Res<OrbitCamera>,
    mut buttons: Query<(&PresetButton, &mut BorderColor)>,
) {
    let active = orbit.preset();
    for (button, mut border) in &mut buttons {
        border.set_all(if button.0 == active {
            theme::ACCENT
        } else {
            theme::SURFACE_BORDER
        });
    }
}

fn skip_with_keyboard(
    keys: Res<ButtonInput<KeyCode>>,
    mut status: ResMut<DemoStatus>,
    mut voice: ResMut<VoiceRuntime>,
    mut commands: Commands,
    mut workout: ResMut<WorkoutState>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if keys.just_pressed(KeyCode::Escape) {
        voice.stop(StopReason::Skipped);
        voice.stop_playback(&mut commands);
        status.0 = DemoOutcome::Skipped;
        workout.skip_demonstration();
        next_screen.set(Screen::StationCheck);
    }
}

#[allow(
    dead_code,
    reason = "跟练 HUD 的时间轴格式化函数，当前屏幕尚未接入，下一次改版会用上"
)]
fn clock(seconds: f32) -> String {
    let total = seconds.max(0.0).floor() as u32;
    format!("{:02}:{:02}", total / 60, total % 60)
}

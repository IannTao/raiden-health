//! Opening demonstration screen: 3D viewport, subtitle strip, playback and
//! camera controls, and the quick avatar swap.
//!
//! The screen only renders. Which programme plays (full / brief / skipped),
//! how long it runs and which narration script drives both the voice and the
//! subtitles are decided by `avatar::demo` and `raiden-voice`; the strategy is
//! read from `session.json` and never written here.

use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::ui_widgets::observe;

use crate::avatar::{
    self, AvatarPicker, AvatarRequests, AvatarState, CameraPreset, DemoClock, DemoEntrySet,
    DemoProgramState, DemoStatus, FpsMeter, OrbitCamera,
    demo::{DemoOutcome, DemoProgram, SLOW_MOTION_RATE},
};
use crate::custom_exercises::CustomExercises;
use crate::screens::Screen;
use crate::screens::fullscreen::DemoFullscreenState;
use crate::session::AppSession;
use crate::voice::{self, VoiceRuntime};
use crate::workout::{WorkoutLaunch, WorkoutState};
use crate::{theme, ui};
use raiden_history::RecordMode;
use raiden_voice::StopReason;

/// Translucent overlay panels so the 3D stage stays visible while keeping the
/// controls and Chinese subtitles readable over it.
const PANEL: Color = Color::srgba(0.043, 0.055, 0.071, 0.58);
const PANEL_BORDER: Color = Color::srgba(0.29, 0.34, 0.40, 0.45);
const SUBTITLE_PANEL: Color = Color::srgba(0.102, 0.122, 0.149, 0.80);

/// Hint shown while nothing else needs to be said.
const HINT_VIEW_CONTROLS: &str =
    "鼠标左键拖动旋转视角 · 滚轮缩放 · 「视角复位」回到默认正面 · F11 切换全屏/窗口。";
const LABEL_PLAY: &str = "播放";
const LABEL_PAUSE: &str = "暂停";
const LABEL_SLOW: &str = "0.75x 慢放";
const LABEL_NORMAL_RATE: &str = "回到 1x";
const LABEL_RESET_VIEW: &str = "视角复位";
const LABEL_REPLAY_FULL: &str = "完整重看";
const LABEL_SKIP: &str = "跳过示范";
const LABEL_PICK_LOCAL: &str = "选择本地 .glb";
const LABEL_BUILTIN: &str = "恢复默认角色";
const LABEL_FULLSCREEN: &str = "全屏";
const LABEL_EXIT_FULLSCREEN: &str = "退出全屏";
const SUBTITLE_EMPTY: &str = "字幕会在这里同步显示正在播报的讲解。";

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
struct DemoSubtitleText;

#[derive(Component)]
struct DemoStrategyText;

#[derive(Component)]
struct DemoPlayLabel;

#[derive(Component)]
struct DemoRateLabel;

#[derive(Component)]
struct PresetButton(CameraPreset);

#[derive(Component)]
struct DemoFullscreenLabel;

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(Screen::Demonstration), setup.after(DemoEntrySet))
        .add_systems(
            Update,
            (
                sync_clock_text,
                sync_avatar_text,
                sync_status_text,
                sync_fps_text,
                sync_progress,
                sync_subtitle,
                sync_play_label,
                sync_rate_label,
                sync_strategy_text,
                sync_preset_borders,
                sync_fullscreen_label,
                skip_with_keyboard,
            )
                .run_if(in_state(Screen::Demonstration)),
        );
}

#[allow(
    clippy::too_many_arguments,
    reason = "Bevy OnEnter 系统需要同时读取会话、角色、节目、启动参数与写入路由"
)]
fn setup(
    mut commands: Commands,
    session: Res<AppSession>,
    custom: Res<CustomExercises>,
    state: Res<AvatarState>,
    program: Res<DemoProgramState>,
    launch: Res<WorkoutLaunch>,
    mut workout: ResMut<WorkoutState>,
    mut voice: ResMut<VoiceRuntime>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if !session.can_start_workout() {
        next_screen.set(Screen::SafetyGate);
        return;
    }

    // The flow may not be initialised yet when this OnEnter system runs, so
    // consult the queued launch mode for the badge and the skip route.
    let companion = workout.is_demo_only() || launch.pending_mode() == Some(RecordMode::DemoOnly);

    let Some(active) = program.0 else {
        // 自动跳过策略: no demonstration at all.
        info!("开场示范策略为自动跳过：直接进入站位自检");
        voice.stop(StopReason::Skipped);
        workout.skip_demonstration();
        next_screen.set(if companion {
            Screen::WorkoutPreview
        } else {
            Screen::StationCheck
        });
        return;
    };

    commands
        .spawn((
            Node {
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect::axes(px(16), px(12)),
                row_gap: px(10),
                ..default()
            },
            DespawnOnExit(Screen::Demonstration),
        ))
        .with_children(|root| {
            let exercise = workout.exercise_id();
            let custom_notice = if exercise.is_custom() {
                if companion || !custom.supports_camera_counting(exercise) {
                    crate::exercise_catalog::CUSTOM_DEMO_ONLY_NOTICE
                } else {
                    crate::exercise_catalog::CUSTOM_CAMERA_NOTICE
                }
            } else {
                ""
            };
            root.spawn(top_bar(
                &state,
                active,
                companion,
                custom.name_zh(exercise),
                custom_notice,
            ));
            root.spawn(bottom_bar());
        });
}

fn strategy_label(program: DemoProgram) -> String {
    if program.is_review() {
        format!(
            "完整重看 · {:.0} 秒 · {} 句讲解",
            program.duration(),
            program.line_count()
        )
    } else {
        format!(
            "{} · {:.0} 秒 · {} 句讲解",
            program.kind().label_zh(),
            program.duration(),
            program.line_count()
        )
    }
}

fn top_bar(
    state: &AvatarState,
    program: DemoProgram,
    companion: bool,
    exercise_name: String,
    custom_notice: &'static str,
) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(8),
            padding: UiRect::axes(px(16), px(10)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(14)),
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
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: px(6),
                    ..default()
                },
                children![
                    (
                        Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: px(12),
                            flex_wrap: FlexWrap::Wrap,
                            row_gap: px(4),
                            ..default()
                        },
                        children![
                            ui::text("RAIDEN HEALTH · 开场示范", 12.0, theme::ACCENT),
                            ui::text(exercise_name, 24.0, theme::TEXT_PRIMARY),
                            (
                                ui::text(strategy_label(program), 13.0, theme::TEXT_MUTED),
                                DemoStrategyText,
                            ),
                            ui::text(
                                if companion {
                                    crate::demo_only::DEMO_ONLY_BADGE
                                } else {
                                    ""
                                },
                                13.0,
                                theme::ACCENT,
                            ),
                            ui::text(custom_notice, 12.5, theme::TEXT_MUTED),
                        ],
                    ),
                    (
                        Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: px(12),
                            ..default()
                        },
                        children![
                            (
                                ui::text(state.avatar_label(), 12.0, theme::TEXT_MUTED),
                                DemoTopAvatarText
                            ),
                            (
                                ui::text(
                                    format!("00:00 / {}", clock(program.duration())),
                                    17.0,
                                    theme::ACCENT
                                ),
                                DemoTimeText
                            ),
                        ],
                    ),
                ],
            ),
            (
                Node {
                    width: percent(100),
                    height: px(4),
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
            row_gap: px(8),
            padding: UiRect::axes(px(16), px(10)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(14)),
            ..default()
        },
        BackgroundColor(PANEL),
        BorderColor::all(PANEL_BORDER),
        children![
            // Subtitle strip: same source as the spoken line.
            (
                Node {
                    width: percent(100),
                    min_height: px(42),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    padding: UiRect::axes(px(14), px(6)),
                    border_radius: BorderRadius::all(px(10)),
                    ..default()
                },
                BackgroundColor(SUBTITLE_PANEL),
                children![(
                    ui::text(SUBTITLE_EMPTY, 19.0, theme::TEXT_PRIMARY),
                    DemoSubtitleText,
                )],
            ),
            (
                Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: px(8),
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: px(8),
                    ..default()
                },
                children![
                    play_button(),
                    rate_button(),
                    preset_button("正面视角", CameraPreset::Front),
                    preset_button("侧面视角", CameraPreset::Side),
                    preset_button("前斜 45°", CameraPreset::FrontOblique),
                    reset_view_button(),
                ],
            ),
            (
                Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: px(8),
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: px(8),
                    ..default()
                },
                children![
                    replay_button(),
                    pick_button(),
                    restore_button(),
                    (Node {
                        flex_grow: 1.0,
                        min_width: px(8),
                        ..default()
                    },),
                    voice::mute_button(),
                    fullscreen_button(),
                    skip_button(),
                ],
            ),
            (
                Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: px(12),
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: px(4),
                    ..default()
                },
                children![
                    (
                        Node {
                            flex_grow: 1.0,
                            min_width: px(200),
                            ..default()
                        },
                        children![(
                            ui::text(HINT_VIEW_CONTROLS, 12.0, theme::TEXT_MUTED),
                            DemoStatusText,
                        )],
                    ),
                    (
                        Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: px(12),
                            flex_wrap: FlexWrap::Wrap,
                            row_gap: px(2),
                            ..default()
                        },
                        children![
                            (ui::text("", 11.0, theme::TEXT_FAINT), DemoAvatarText),
                            voice::status_text(),
                            (ui::text("", 11.0, theme::TEXT_FAINT), DemoFpsText),
                        ],
                    ),
                ],
            ),
        ],
    )
}

fn preset_button(label: &'static str, preset: CameraPreset) -> impl Bundle {
    (
        ui::button(label, 15.0, ui::ButtonPalette::secondary(), px(112)),
        PresetButton(preset),
        observe(move |_: On<PointerClick>, mut orbit: ResMut<OrbitCamera>| {
            orbit.set_preset(preset);
        }),
    )
}

fn reset_view_button() -> impl Bundle {
    (
        ui::button(
            LABEL_RESET_VIEW,
            15.0,
            ui::ButtonPalette::secondary(),
            px(112),
        ),
        observe(|_: On<PointerClick>, mut orbit: ResMut<OrbitCamera>| {
            orbit.reset_view();
        }),
    )
}

fn play_button() -> impl Bundle {
    (
        ui::button_marked(
            LABEL_PAUSE,
            16.0,
            ui::ButtonPalette::secondary(),
            px(104),
            DemoPlayLabel,
        ),
        observe(
            |_: On<PointerClick>,
             mut timeline: ResMut<DemoClock>,
             mut voice: ResMut<VoiceRuntime>,
             mut commands: Commands| {
                if timeline.0.is_finished() {
                    return;
                }
                let playing = timeline.0.toggle_playing();
                if !playing {
                    voice.stop_speech(StopReason::Skipped);
                    voice.stop_playback(&mut commands);
                }
            },
        ),
    )
}

fn rate_button() -> impl Bundle {
    (
        ui::button_marked(
            LABEL_SLOW,
            16.0,
            ui::ButtonPalette::secondary(),
            px(136),
            DemoRateLabel,
        ),
        observe(|_: On<PointerClick>, mut timeline: ResMut<DemoClock>| {
            let next = if timeline.0.rate() < 0.999 {
                1.0
            } else {
                SLOW_MOTION_RATE
            };
            timeline.0.set_rate(next);
        }),
    )
}

fn replay_button() -> impl Bundle {
    (
        ui::button(
            LABEL_REPLAY_FULL,
            16.0,
            ui::ButtonPalette::secondary(),
            px(132),
        ),
        observe(
            |_: On<PointerClick>,
             mut timeline: ResMut<DemoClock>,
             mut program: ResMut<DemoProgramState>,
             mut status: ResMut<DemoStatus>,
             mut voice: ResMut<VoiceRuntime>,
             workout: Res<crate::workout::WorkoutState>,
             mut commands: Commands| {
                let review = DemoProgram::full_review(workout.exercise_id());
                program.0 = Some(review);
                timeline.0.restart_with(review.duration());
                status.0 = DemoOutcome::Playing;
                voice.stop_speech(StopReason::Skipped);
                voice.stop_playback(&mut commands);
                voice.restart_narration(review.script());
                info!("完整重看：重新播放 36 秒完整示范");
            },
        ),
    )
}

fn pick_button() -> impl Bundle {
    (
        ui::button(
            LABEL_PICK_LOCAL,
            15.0,
            ui::ButtonPalette::secondary(),
            px(156),
        ),
        observe(|_: On<PointerClick>, mut picker: ResMut<AvatarPicker>| {
            avatar::request_local_avatar(&mut picker);
        }),
    )
}

fn restore_button() -> impl Bundle {
    (
        ui::button(LABEL_BUILTIN, 15.0, ui::ButtonPalette::secondary(), px(148)),
        observe(
            |_: On<PointerClick>, mut requests: ResMut<AvatarRequests>| {
                avatar::request_builtin_avatar(&mut requests);
            },
        ),
    )
}

fn fullscreen_button() -> impl Bundle {
    (
        ui::button_marked(
            LABEL_EXIT_FULLSCREEN,
            15.0,
            ui::ButtonPalette::secondary(),
            px(128),
            DemoFullscreenLabel,
        ),
        observe(
            |_: On<PointerClick>, mut fullscreen: ResMut<DemoFullscreenState>| {
                fullscreen.toggle();
            },
        ),
    )
}

fn skip_button() -> impl Bundle {
    (
        ui::button(LABEL_SKIP, 17.0, ui::ButtonPalette::primary(), px(148)),
        observe(
            |_: On<PointerClick>,
             mut status: ResMut<DemoStatus>,
             mut voice: ResMut<VoiceRuntime>,
             mut commands: Commands,
             mut workout: ResMut<WorkoutState>,
             mut next_screen: ResMut<NextState<Screen>>| {
                skip_demonstration(
                    &mut status,
                    &mut voice,
                    &mut commands,
                    &mut workout,
                    &mut next_screen,
                );
            },
        ),
    )
}

/// Esc / 跳过示范: stop the voice immediately, clear the subtitle and move on
/// to the next stage.
fn skip_demonstration(
    status: &mut DemoStatus,
    voice: &mut VoiceRuntime,
    commands: &mut Commands,
    workout: &mut WorkoutState,
    next_screen: &mut NextState<Screen>,
) {
    voice.stop(StopReason::Skipped);
    voice.stop_playback(commands);
    status.0 = DemoOutcome::Skipped;
    workout.skip_demonstration();
    next_screen.set(if workout.is_demo_only() {
        Screen::WorkoutPreview
    } else {
        Screen::StationCheck
    });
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
    let suffix = match (timeline.0.is_playing(), timeline.0.rate() < 0.999) {
        (false, _) => " · 已暂停",
        (true, true) => " · 0.75x",
        (true, false) => "",
    };
    for mut text in &mut times {
        **text = format!("{} / {}{suffix}", clock(elapsed), clock(duration));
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
        (HINT_VIEW_CONTROLS.to_string(), theme::TEXT_FAINT)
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

/// Subtitle: exactly the line the voice is speaking, projected from the same
/// narration state. Muted / unavailable voice still shows it.
fn sync_subtitle(
    voice: Res<VoiceRuntime>,
    mut last: Local<Option<&'static str>>,
    mut texts: Query<&mut Text, With<DemoSubtitleText>>,
) {
    if *last == voice.subtitle() {
        return;
    }
    *last = voice.subtitle();
    let line = voice.subtitle().unwrap_or(SUBTITLE_EMPTY);
    for mut text in &mut texts {
        **text = line.to_string();
    }
}

fn sync_play_label(timeline: Res<DemoClock>, mut labels: Query<&mut Text, With<DemoPlayLabel>>) {
    let label = if timeline.0.is_playing() {
        LABEL_PAUSE
    } else {
        LABEL_PLAY
    };
    for mut text in &mut labels {
        if text.as_str() != label {
            **text = label.to_string();
        }
    }
}

fn sync_rate_label(timeline: Res<DemoClock>, mut labels: Query<&mut Text, With<DemoRateLabel>>) {
    let label = if timeline.0.rate() < 0.999 {
        LABEL_NORMAL_RATE
    } else {
        LABEL_SLOW
    };
    for mut text in &mut labels {
        if text.as_str() != label {
            **text = label.to_string();
        }
    }
}

fn sync_strategy_text(
    program: Res<DemoProgramState>,
    mut last: Local<Option<String>>,
    mut texts: Query<&mut Text, With<DemoStrategyText>>,
) {
    let label = program.0.map(strategy_label).unwrap_or_default();
    if last.as_deref() == Some(label.as_str()) {
        return;
    }
    *last = Some(label.clone());
    for mut text in &mut texts {
        **text = label.clone();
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

fn sync_fullscreen_label(
    fullscreen: Res<DemoFullscreenState>,
    mut labels: Query<&mut Text, With<DemoFullscreenLabel>>,
) {
    let label = if fullscreen.is_fullscreen() {
        LABEL_EXIT_FULLSCREEN
    } else {
        LABEL_FULLSCREEN
    };
    for mut text in &mut labels {
        if text.as_str() != label {
            **text = label.to_string();
        }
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
        skip_demonstration(
            &mut status,
            &mut voice,
            &mut commands,
            &mut workout,
            &mut next_screen,
        );
    }
}

fn clock(seconds: f32) -> String {
    let total = seconds.max(0.0).floor() as u32;
    format!("{:02}:{:02}", total / 60, total % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_copy_avoids_absolute_and_medical_wording() {
        let copy = [
            HINT_VIEW_CONTROLS,
            LABEL_PLAY,
            LABEL_PAUSE,
            LABEL_SLOW,
            LABEL_NORMAL_RATE,
            LABEL_RESET_VIEW,
            LABEL_REPLAY_FULL,
            LABEL_SKIP,
            LABEL_PICK_LOCAL,
            LABEL_BUILTIN,
            LABEL_FULLSCREEN,
            LABEL_EXIT_FULLSCREEN,
            SUBTITLE_EMPTY,
            "正面视角",
            "侧面视角",
            "前斜 45°",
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
        assert!(
            HINT_VIEW_CONTROLS.contains("F11"),
            "the overlay hint must advertise the F11 fullscreen shortcut"
        );
        assert!(
            PANEL.to_srgba().alpha < 1.0 && SUBTITLE_PANEL.to_srgba().alpha < 1.0,
            "the overlay panels stay translucent so the 3D stage remains visible"
        );
    }

    #[test]
    fn the_strategy_header_states_the_seconds_and_line_count() {
        let full = strategy_label(DemoProgram::full_review(
            raiden_exercise::ExerciseId::GobletSquat,
        ));
        assert!(full.contains("完整重看"));
        assert!(full.contains("36 秒"));
        assert!(full.contains("7 句"));

        let brief = DemoProgram::resolve(
            raiden_exercise::ExerciseId::GobletSquat,
            raiden_exercise::DemoMode::Brief,
        )
        .expect("brief");
        let label = strategy_label(brief);
        assert!(label.contains("精简示范"));
        assert!(label.contains("12 秒"));
        assert!(label.contains("2 句"));
    }

    #[test]
    fn the_clock_formats_seconds_as_minutes() {
        assert_eq!(clock(0.0), "00:00");
        assert_eq!(clock(36.0), "00:36");
        assert_eq!(clock(-5.0), "00:00");
        assert_eq!(clock(75.4), "01:15");
    }
}

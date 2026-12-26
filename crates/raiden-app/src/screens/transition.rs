//! Inter-exercise rest page (#45): the 90-second pause between two exercises of
//! one training day. It announces the next exercise and its recommended camera
//! position, offers "+15 秒" / "提前开始下一动作" / "跳过下一个动作" and then
//! hands over to the next exercise's opening demonstration and station check.
//!
//! Like the between-set rest page, this file only renders; the timer and the
//! sequence rules live in `raiden_flow::DayFlow`.

use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::ui_widgets::observe;

use crate::custom_exercises::CustomExercises;
use crate::screens::Screen;
use crate::voice::{self, VoiceRuntime};
use crate::workout::{self, Interrupt, WorkoutState, interrupt_training};
use crate::workout_layout;
use crate::{demo_only, scroll, theme, ui};

/// Heading of the transition page.
pub const TRANSITION_HEADER: &str = "RAIDEN HEALTH · 动作间休息";
/// Title of the countdown panel.
pub const TRANSITION_COUNTDOWN_TITLE: &str = "下一动作准备倒计时";
/// Explanation under the countdown.
pub const TRANSITION_HINT: &str = "倒计时结束会自动进入下一个动作的开场示范与站位自检；\
     想多休息一会儿可以点「+15 秒」，也可以提前开始或直接跳过下一个动作。";
/// Label above the next exercise name.
pub const NEXT_EXERCISE_TITLE: &str = "下一个动作";
/// Camera-position line prefix.
pub const CAMERA_HINT: &str = "推荐机位：";
/// Button labels.
pub const EXTEND_LABEL: &str = "+15 秒";
pub const START_NEXT_LABEL: &str = "提前开始下一动作";
pub const SKIP_NEXT_LABEL: &str = "跳过下一个动作";
pub const PAUSE_LABEL: &str = "暂停";
pub const RESUME_LABEL: &str = "继续";
pub const END_LABEL: &str = "结束训练";
/// Footer safety line.
pub const TRANSITION_SAFETY: &str = "休息时可以喝水、调整站姿；如有疼痛、眩晕或胸闷请立即停止。";

#[derive(Component)]
struct TransitionCountdownText;

#[derive(Component)]
struct TransitionProgressFill;

#[derive(Component)]
struct TransitionNextText;

#[derive(Component)]
struct TransitionPauseLabel;

pub fn plugin(app: &mut App) {
    app.add_systems(
        OnEnter(Screen::Transition),
        (setup, ensure_transitioning).chain(),
    )
    .add_systems(
        Update,
        (
            tick_transition,
            workout::forward_workout_voice,
            sync_transition,
            sync_pause_label,
        )
            .chain()
            .run_if(in_state(Screen::Transition)),
    );
}

fn ensure_transitioning(state: Res<WorkoutState>, mut next_screen: ResMut<NextState<Screen>>) {
    if !state.is_inter_resting() {
        next_screen.set(Screen::StationCheck);
    }
}

fn setup(mut commands: Commands, state: Res<WorkoutState>, custom: Res<CustomExercises>) {
    let Some(next) = state.next_exercise() else {
        return;
    };
    let camera_ready = next.is_custom() && custom.supports_camera_counting(next);
    let demo_only = state.is_demo_only() || (next.is_custom() && !camera_ready);
    let name = custom.name_zh(next);
    let placement_line = if next.is_custom() && !camera_ready {
        "自定义动作以无识别伴练模式运行，不需要打开摄像头；站在屏幕前 2–3 米，跟着 3D 示范按自己的节奏完成。".to_string()
    } else if camera_ready {
        "自定义动作已启用摄像头自动计数；站在镜头前 2–3 米处，让全身保持在画面内，跟着 3D 示范完成动作。".to_string()
    } else {
        format!(
            "{CAMERA_HINT}{}。站到镜头前 2–3 米处，让人形参考框包住头顶到脚踝。",
            next.spec().camera_position.label_zh()
        )
    };
    let next_step_line = if next.is_custom() && !camera_ready {
        "倒计时结束后会先播放这个动作的开场示范，然后直接开始无识别伴练。"
    } else {
        "倒计时结束后会先播放这个动作的开场示范，再做一次站位自检，然后才开始第一组。"
    };
    commands
        .spawn((
            ui::frame_screen_root(),
            BackgroundColor(theme::BACKGROUND),
            DespawnOnExit(Screen::Transition),
        ))
        .with_children(|root| {
            root.spawn(Node {
                width: percent(100),
                max_width: px(1080),
                height: percent(100),
                min_height: px(0),
                flex_direction: FlexDirection::Column,
                row_gap: px(18),
                ..default()
            })
            .with_children(|page| {
                page.spawn(header(demo_only));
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
                    spawn_countdown(row);
                    spawn_next_preview(row, &state, &name, &placement_line, next_step_line);
                });
                page.spawn(ui::paragraph(
                    TRANSITION_SAFETY,
                    workout_layout::REST_FOOTNOTE_FONT,
                    theme::TEXT_MUTED,
                ));
            });
        });
}

fn header(companion: bool) -> impl Bundle {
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
                    ui::text(
                        TRANSITION_HEADER,
                        workout_layout::REST_FOOTNOTE_FONT,
                        theme::ACCENT,
                    ),
                    ui::text(
                        "上一个动作已完成 · 下一项准备",
                        workout_layout::REST_TITLE_FONT,
                        theme::TEXT_PRIMARY,
                    ),
                    (ui::text(
                        if companion {
                            demo_only::DEMO_ONLY_BADGE
                        } else {
                            ""
                        },
                        workout_layout::HUD_BADGE_FONT,
                        theme::ACCENT,
                    ),),
                ],
            ),
            voice::mute_button_large(),
        ],
    )
}

fn spawn_countdown(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            scroll::region(Node {
                flex_grow: 1.0,
                min_height: px(0),
                flex_direction: FlexDirection::Column,
                row_gap: px(14),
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
                TRANSITION_COUNTDOWN_TITLE,
                workout_layout::REST_SECTION_FONT,
                theme::TEXT_MUTED,
            ));
            panel.spawn((
                ui::text(
                    "01:30",
                    workout_layout::REST_COUNTDOWN_FONT,
                    theme::TEXT_PRIMARY,
                ),
                TransitionCountdownText,
            ));
            panel.spawn((
                Node {
                    width: percent(100),
                    height: px(16),
                    border_radius: BorderRadius::all(px(99)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(theme::SURFACE_ALT),
                children![(
                    Node {
                        width: percent(100),
                        height: percent(100),
                        border_radius: BorderRadius::all(px(99)),
                        ..default()
                    },
                    BackgroundColor(theme::ACCENT),
                    TransitionProgressFill,
                )],
            ));
            panel.spawn(ui::paragraph(
                TRANSITION_HINT,
                workout_layout::REST_BODY_FONT,
                theme::TEXT_MUTED,
            ));
            panel.spawn(ui::divider());
            panel.spawn((
                ui::button_sized(
                    EXTEND_LABEL,
                    workout_layout::HUD_BUTTON_FONT,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                    workout_layout::HUD_BUTTON_HEIGHT,
                ),
                observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                    state.extend_rest();
                }),
            ));
            panel.spawn((
                ui::button_sized(
                    START_NEXT_LABEL,
                    workout_layout::HUD_PRIMARY_BUTTON_FONT,
                    ui::ButtonPalette::primary(),
                    percent(100),
                    workout_layout::HUD_PRIMARY_BUTTON_HEIGHT,
                ),
                observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                    state.skip_rest();
                }),
            ));
            panel.spawn((
                ui::button_sized(
                    SKIP_NEXT_LABEL,
                    workout_layout::HUD_BUTTON_FONT,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                    workout_layout::HUD_BUTTON_HEIGHT,
                ),
                observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                    state.skip_exercise();
                }),
            ));
            panel.spawn((
                ui::button_marked_sized(
                    PAUSE_LABEL,
                    workout_layout::HUD_BUTTON_FONT,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                    workout_layout::HUD_BUTTON_HEIGHT,
                    TransitionPauseLabel,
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
            panel.spawn((
                ui::button_sized(
                    END_LABEL,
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
                        interrupt_training(&mut state, &mut voice, &mut commands, Interrupt::End);
                    },
                ),
            ));
            scroll::spawn_scrollbar(panel);
        });
}

fn spawn_next_preview(
    parent: &mut ChildSpawnerCommands<'_>,
    state: &WorkoutState,
    next_name: &str,
    placement_line: &str,
    next_step_line: &'static str,
) {
    let slot = state
        .day_exercises()
        .get(state.next_exercise_index())
        .copied();
    let sets_line = slot.map_or_else(
        || "下一个动作的组数暂不可用。".to_string(),
        |slot| {
            format!(
                "{} 组 × {} 次 · 组间休息 {} 秒",
                slot.total_sets,
                slot.target_reps,
                slot.rest_seconds.clamp(60, 90)
            )
        },
    );
    parent
        .spawn((
            scroll::region(Node {
                flex_grow: 1.0,
                min_height: px(0),
                flex_direction: FlexDirection::Column,
                row_gap: px(12),
                padding: UiRect::all(px(24)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                ..default()
            }),
            BackgroundColor(theme::SURFACE_ALT),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|panel| {
            panel.spawn(ui::text(
                NEXT_EXERCISE_TITLE,
                workout_layout::REST_SECTION_FONT,
                theme::ACCENT,
            ));
            panel.spawn((
                ui::text(
                    next_name,
                    workout_layout::REST_TITLE_FONT,
                    theme::TEXT_PRIMARY,
                ),
                TransitionNextText,
            ));
            panel.spawn(ui::paragraph(
                placement_line.to_string(),
                workout_layout::REST_BODY_FONT,
                theme::TEXT_PRIMARY,
            ));
            panel.spawn(ui::paragraph(
                sets_line,
                workout_layout::REST_BODY_FONT,
                theme::TEXT_MUTED,
            ));
            panel.spawn(ui::divider());
            panel.spawn(ui::paragraph(
                next_step_line,
                workout_layout::REST_FOOTNOTE_FONT,
                theme::TEXT_MUTED,
            ));
            scroll::spawn_scrollbar(panel);
        });
}

fn tick_transition(time: Res<Time>, mut state: ResMut<WorkoutState>) {
    state.tick_rest(time.delta());
}

fn sync_transition(
    state: Res<WorkoutState>,
    mut progress: Query<&mut Node, With<TransitionProgressFill>>,
    mut countdowns: Query<(&mut Text, &mut TextColor), With<TransitionCountdownText>>,
) {
    let remaining = state.inter_rest_remaining_seconds();
    let countdown_text = format!("{:02}:{:02}", remaining / 60, remaining % 60);
    let color = if remaining <= 10 {
        theme::WARNING
    } else {
        theme::TEXT_PRIMARY
    };
    for (mut text, mut text_color) in &mut countdowns {
        if text.as_str() != countdown_text {
            **text = countdown_text.clone();
        }
        text_color.0 = color;
    }
    let total = u64::from(state.inter_rest_total_seconds()).max(1);
    let ratio = (remaining as f32 / total as f32).clamp(0.0, 1.0);
    for mut node in &mut progress {
        node.width = percent(ratio * 100.0);
    }
}

fn sync_pause_label(
    state: Res<WorkoutState>,
    mut labels: Query<&mut Text, With<TransitionPauseLabel>>,
) {
    let label = if state.is_paused() {
        RESUME_LABEL
    } else {
        PAUSE_LABEL
    };
    for mut text in &mut labels {
        if text.as_str() != label {
            **text = label.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_transition_copy_is_gentle_and_mentions_the_next_camera() {
        let banned = [
            "标准",
            "错误",
            "不达标",
            "诊断",
            "治疗",
            "处方",
            "打分",
            "断签",
        ];
        let texts = [
            TRANSITION_HEADER,
            TRANSITION_COUNTDOWN_TITLE,
            TRANSITION_HINT,
            NEXT_EXERCISE_TITLE,
            CAMERA_HINT,
            EXTEND_LABEL,
            START_NEXT_LABEL,
            SKIP_NEXT_LABEL,
            PAUSE_LABEL,
            RESUME_LABEL,
            END_LABEL,
            TRANSITION_SAFETY,
        ];
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains {word}");
            }
            assert!(!text.trim().is_empty());
        }
        assert!(TRANSITION_HINT.contains("开场示范"));
        assert!(TRANSITION_HINT.contains("站位自检"));
        assert!(CAMERA_HINT.ends_with('：'));
    }
}

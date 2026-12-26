//! Between-set rest screen: countdown, the finished set's three-part summary,
//! "+15 秒" and "提前开始下一组".
//!
//! The countdown logic is `raiden_domain::RestTimer`; this screen only ticks it
//! with the Bevy frame delta and renders the state.

use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::ui_widgets::observe;

use crate::custom_exercises::CustomExercises;
use crate::screens::Screen;
use crate::voice::{self, VoiceRuntime};
use crate::workout::{self, Interrupt, WorkoutState, interrupt_training};
use crate::workout_layout;
use crate::{demo_only, scroll, theme, ui};
use raiden_exercise::SetSummary;

/// Copy for the rest-page next-set stepper. Kept together so the wording test
/// sees exactly what the page renders.
pub const TARGET_ADJUST_TITLE: &str = "下一组目标有效次数";
/// Companion-mode wording: the unit is a manually completed rep.
pub const DEMO_ONLY_TARGET_ADJUST_TITLE: &str = "下一组目标完成次数";
pub const TARGET_ADJUST_SAVED_HINT: &str = "只影响接下来这一组，不会改变首页的默认参数。";

#[derive(Component)]
struct RestSetText;

#[derive(Component)]
struct RestTargetText;

#[derive(Component)]
struct RestCountdownText;

#[derive(Component)]
struct RestProgressFill;

#[derive(Component)]
struct RestSummaryText;

#[derive(Component)]
struct RestAdviceText(usize);

#[derive(Component)]
struct RestPauseOverlay;

#[derive(Component)]
struct RestPauseButtonLabel;

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(Screen::Rest), (setup, ensure_resting).chain())
        .add_systems(
            Update,
            (
                tick_rest,
                // Same frame as the 10/5-second text colour change: the
                // reminder voice is submitted through the shared arbiter.
                workout::forward_workout_voice,
                sync_rest,
                sync_pause_overlay,
                sync_pause_label,
            )
                .chain()
                .run_if(in_state(Screen::Rest)),
        );
}

fn ensure_resting(state: Res<WorkoutState>, mut next_screen: ResMut<NextState<Screen>>) {
    if !state.is_resting() {
        next_screen.set(Screen::StationCheck);
    }
}

fn setup(mut commands: Commands, state: Res<WorkoutState>, custom: Res<CustomExercises>) {
    let rep_range = custom.rep_range(state.exercise_id());
    let demo_only = state.is_demo_only();
    commands
        .spawn((
            ui::frame_screen_root(),
            BackgroundColor(theme::BACKGROUND),
            DespawnOnExit(Screen::Rest),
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
                    spawn_countdown(row, rep_range.min, rep_range.max, demo_only);
                    spawn_summary(row, demo_only, state.exercise_id());
                });
                page.spawn(ui::paragraph(
                    "组间休息时可以喝水、调整站姿。倒计时结束会自动进入下一组站位准备；\
                     也可以提前开始。训练全程按 Space 暂停、按 Esc 结束训练。",
                    workout_layout::REST_FOOTNOTE_FONT,
                    theme::TEXT_MUTED,
                ));
            });
            spawn_pause_overlay(root);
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
                    (
                        ui::text(
                            "RAIDEN HEALTH · 组间休息",
                            workout_layout::REST_FOOTNOTE_FONT,
                            theme::ACCENT,
                        ),
                        RestSetText
                    ),
                    ui::text(
                        "上一组已完成 · 休息一下",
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

fn spawn_countdown(
    parent: &mut ChildSpawnerCommands<'_>,
    target_min: u8,
    target_max: u8,
    companion: bool,
) {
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
                "下一组准备倒计时",
                workout_layout::REST_SECTION_FONT,
                theme::TEXT_MUTED,
            ));
            panel.spawn((
                ui::text(
                    "01:00",
                    workout_layout::REST_COUNTDOWN_FONT,
                    theme::TEXT_PRIMARY,
                ),
                RestCountdownText,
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
                    RestProgressFill,
                )],
            ));
            panel.spawn(ui::paragraph(
                if companion {
                    "倒计时结束会直接进入下一组手动计数；如果还想多休息一会儿，可以点「+15 秒」。"
                } else {
                    "倒计时结束会自动进入下一组的站位自检；如果还想多休息一会儿，可以点「+15 秒」。"
                },
                workout_layout::REST_BODY_FONT,
                theme::TEXT_MUTED,
            ));
            panel.spawn(ui::divider());
            panel.spawn((
                Node {
                    width: percent(100),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: px(12),
                    ..default()
                },
                children![
                    (
                        Node {
                            flex_direction: FlexDirection::Column,
                            row_gap: px(2),
                            ..default()
                        },
                        children![
                            ui::text(
                                if companion {
                                    DEMO_ONLY_TARGET_ADJUST_TITLE
                                } else {
                                    TARGET_ADJUST_TITLE
                                },
                                workout_layout::REST_BODY_FONT,
                                theme::TEXT_MUTED
                            ),
                            (ui::text("", 32.0, theme::ACCENT), RestTargetText),
                        ],
                    ),
                    (
                        Node {
                            flex_direction: FlexDirection::Row,
                            column_gap: px(8),
                            flex_shrink: 0.0,
                            ..default()
                        },
                        children![
                            (
                                ui::stepper_button_sized(
                                    "-",
                                    ui::ButtonPalette::secondary(),
                                    workout_layout::REST_STEPPER_SIZE,
                                    workout_layout::REST_STEPPER_FONT,
                                ),
                                observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                                    state.adjust_next_target(-1);
                                },),
                            ),
                            (
                                ui::stepper_button_sized(
                                    "+",
                                    ui::ButtonPalette::secondary(),
                                    workout_layout::REST_STEPPER_SIZE,
                                    workout_layout::REST_STEPPER_FONT,
                                ),
                                observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                                    state.adjust_next_target(1);
                                },),
                            ),
                        ],
                    ),
                ],
            ));
            panel.spawn(ui::paragraph(
                format!("{TARGET_ADJUST_SAVED_HINT}可调范围 {target_min}–{target_max} 次。"),
                workout_layout::REST_FOOTNOTE_FONT,
                theme::TEXT_FAINT,
            ));
            panel.spawn(ui::divider());
            panel.spawn((
                ui::button_sized(
                    "+15 秒",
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
                    "提前开始下一组",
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
                ui::button_marked_sized(
                    "暂停",
                    workout_layout::HUD_BUTTON_FONT,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                    workout_layout::HUD_BUTTON_HEIGHT,
                    RestPauseButtonLabel,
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
                        interrupt_training(&mut state, &mut voice, &mut commands, Interrupt::End);
                    },
                ),
            ));
            scroll::spawn_scrollbar(panel);
        });
}

fn spawn_summary(
    parent: &mut ChildSpawnerCommands<'_>,
    companion: bool,
    exercise: raiden_exercise::ExerciseId,
) {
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
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|panel| {
            if companion {
                panel.spawn(ui::text(
                    "上一组完成情况",
                    workout_layout::REST_SECTION_FONT,
                    theme::ACCENT,
                ));
                panel.spawn((ui::text("", 22.0, theme::TEXT_MUTED), RestSummaryText));
                panel.spawn(ui::divider());
                panel.spawn(ui::paragraph(
                    demo_only::DEMO_ONLY_REST_NOTE,
                    workout_layout::REST_BODY_FONT,
                    theme::TEXT_PRIMARY,
                ));
                panel.spawn(ui::paragraph(
                    "以上只是上一组的完成记录，不替代专业指导；如有疼痛或不适请立即停止。",
                    workout_layout::REST_FOOTNOTE_FONT,
                    theme::TEXT_MUTED,
                ));
                scroll::spawn_scrollbar(panel);
                return;
            }
            // Card titles come from the exercise spec's metric names.
            let spec = exercise.spec();
            panel.spawn(ui::text(
                "上一组三项总结",
                workout_layout::REST_SECTION_FONT,
                theme::ACCENT,
            ));
            panel.spawn((
                ui::text("", workout_layout::REST_SUMMARY_FONT, theme::TEXT_MUTED),
                RestSummaryText,
            ));
            panel.spawn(ui::divider());
            panel.spawn(ui::text(spec.metrics[0].name, 18.0, theme::ACCENT));
            panel.spawn((
                ui::paragraph("", workout_layout::REST_BODY_FONT, theme::TEXT_PRIMARY),
                RestAdviceText(0),
            ));
            panel.spawn(ui::text(spec.metrics[1].name, 18.0, theme::ACCENT));
            panel.spawn((
                ui::paragraph("", workout_layout::REST_BODY_FONT, theme::TEXT_PRIMARY),
                RestAdviceText(1),
            ));
            panel.spawn(ui::text(spec.metrics[2].name, 18.0, theme::ACCENT));
            panel.spawn((
                ui::paragraph("", workout_layout::REST_BODY_FONT, theme::TEXT_PRIMARY),
                RestAdviceText(2),
            ));
            panel.spawn(ui::paragraph(
                "以上只是上一组动作的温和提醒，不替代专业指导；如有疼痛或不适请立即停止。",
                workout_layout::REST_FOOTNOTE_FONT,
                theme::TEXT_MUTED,
            ));
            scroll::spawn_scrollbar(panel);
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
            RestPauseOverlay,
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
                        "组间倒计时已停住，继续后从剩余秒数接着数。",
                        workout_layout::HUD_PAUSE_BODY_FONT,
                        theme::TEXT_MUTED,
                    ));
                    card.spawn((
                        ui::button_sized(
                            "继续休息",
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

fn tick_rest(time: Res<Time>, mut state: ResMut<WorkoutState>) {
    state.tick_rest(time.delta());
}

#[allow(
    clippy::type_complexity,
    reason = "Bevy 系统的 Query/ParamSet 参数天生复杂，拆类型别名反而更难读"
)]
fn sync_rest(
    state: Res<WorkoutState>,
    mut progress: Query<&mut Node, With<RestProgressFill>>,
    mut texts: ParamSet<(
        Query<(&mut Text, &mut TextColor), With<RestCountdownText>>,
        Query<&mut Text, With<RestSetText>>,
        Query<&mut Text, With<RestSummaryText>>,
        Query<(&RestAdviceText, &mut Text)>,
        Query<&mut Text, With<RestTargetText>>,
    )>,
) {
    let remaining = state.rest_remaining_seconds();
    let countdown_text = format!("{:02}:{:02}", remaining / 60, remaining % 60);
    let countdown_color = if remaining <= 10 {
        theme::WARNING
    } else {
        theme::TEXT_PRIMARY
    };
    for (mut text, mut color) in &mut texts.p0() {
        if text.as_str() != countdown_text {
            **text = countdown_text.clone();
        }
        color.0 = countdown_color;
    }

    let target_line = format!("{} 次", state.target_reps());
    for mut text in &mut texts.p4() {
        if text.as_str() != target_line {
            **text = target_line.clone();
        }
    }

    let set_label = format!(
        "RAIDEN HEALTH · 第 {} / {} 组已完成",
        state.completed_sets(),
        state.total_sets()
    );
    for mut text in &mut texts.p1() {
        if text.as_str() != set_label {
            **text = set_label.clone();
        }
    }

    let total = u64::from(state.rest_seconds()).max(1);
    let ratio = (remaining as f32 / total as f32).clamp(0.0, 1.0);
    for mut node in &mut progress {
        node.width = percent(ratio * 100.0);
    }

    let summary = state.last_summary();
    let summary_line = if state.is_demo_only() {
        summary.map_or_else(
            || "上一组完成次数暂不可用。".to_string(),
            |summary| {
                format!(
                    "这一组完成 {} 次，目标 {} 次。",
                    summary.reps, summary.target_reps
                )
            },
        )
    } else {
        summary
            .map(format_summary)
            .unwrap_or_else(|| "上一组总结暂不可用。".to_string())
    };
    for mut text in &mut texts.p2() {
        if text.as_str() != summary_line {
            **text = summary_line.clone();
        }
    }
    for (slot, mut text) in &mut texts.p3() {
        let line = summary
            .map(|summary| summary.advice[slot.0].clone())
            .unwrap_or_default();
        if text.as_str() != line {
            **text = line;
        }
    }
}

fn format_summary(summary: &SetSummary) -> String {
    // Metric names and directions come from the exercise registry, so the
    // same sentence works for every movement without squat-specific nouns.
    let spec = summary.exercise_id.spec();
    let percent = |index: usize| {
        (summary.metrics[index].value * 100.0)
            .round()
            .clamp(0.0, 100.0) as u32
    };
    format!(
        "有效次数 {} 次，目标 {} 次。{} {}%，{} {}%，{} {}%。",
        summary.reps,
        summary.target_reps,
        spec.metrics[0].name,
        percent(0),
        spec.metrics[1].name,
        percent(1),
        spec.metrics[2].name,
        percent(2)
    )
}

fn sync_pause_overlay(
    state: Res<WorkoutState>,
    mut overlay: Query<&mut Node, With<RestPauseOverlay>>,
) {
    for mut node in &mut overlay {
        node.display = if state.is_paused() {
            Display::Flex
        } else {
            Display::None
        };
    }
}

fn sync_pause_label(
    state: Res<WorkoutState>,
    mut labels: Query<&mut Text, With<RestPauseButtonLabel>>,
) {
    let label = if state.is_paused() {
        "继续休息"
    } else {
        "暂停"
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
    fn next_target_copy_avoids_absolute_and_medical_wording() {
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方", "打分"];
        let texts = [
            TARGET_ADJUST_TITLE.to_string(),
            DEMO_ONLY_TARGET_ADJUST_TITLE.to_string(),
            TARGET_ADJUST_SAVED_HINT.to_string(),
            format!("{TARGET_ADJUST_SAVED_HINT}可调范围 8–12 次。"),
        ];
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains banned word {word}");
            }
        }
    }
}

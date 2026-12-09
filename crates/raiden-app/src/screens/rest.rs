//! Between-set rest screen: countdown, the finished set's three-part summary,
//! "+15 秒" and "提前开始下一组".
//!
//! The countdown logic is `raiden_domain::RestTimer`; this screen only ticks it
//! with the Bevy frame delta and renders the state.

use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::ui_widgets::observe;

use crate::screens::Screen;
use crate::voice::{self, VoiceRuntime};
use crate::workout::{Interrupt, SessionEndRequest, WorkoutState, interrupt_training};
use crate::{theme, ui};
use raiden_exercise::SetSummary;

#[derive(Component)]
struct RestSetText;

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
            (tick_rest, sync_rest, sync_pause_overlay, sync_pause_label)
                .chain()
                .run_if(in_state(Screen::Rest)),
        );
}

fn ensure_resting(state: Res<WorkoutState>, mut next_screen: ResMut<NextState<Screen>>) {
    if !state.is_resting() {
        next_screen.set(Screen::StationCheck);
    }
}

fn setup(mut commands: Commands) {
    commands
        .spawn((
            ui::screen_root(),
            BackgroundColor(theme::BACKGROUND),
            DespawnOnExit(Screen::Rest),
        ))
        .with_children(|root| {
            root.spawn(Node {
                width: percent(100),
                max_width: px(900),
                flex_direction: FlexDirection::Column,
                row_gap: px(18),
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
                    spawn_countdown(row);
                    spawn_summary(row);
                });
                page.spawn(ui::paragraph(
                    "组间休息时可以喝水、调整站姿。倒计时结束会自动进入下一组站位准备；\
                     也可以提前开始。训练全程按 Space 暂停、按 Esc 结束训练。",
                    13.0,
                    theme::TEXT_MUTED,
                ));
            });
            spawn_pause_overlay(root);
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
                        ui::text("RAIDEN HEALTH · 组间休息", 13.0, theme::ACCENT),
                        RestSetText
                    ),
                    ui::text("上一组已完成 · 休息一下", 30.0, theme::TEXT_PRIMARY),
                ],
            ),
            voice::mute_button(),
        ],
    )
}

fn spawn_countdown(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_direction: FlexDirection::Column,
                row_gap: px(14),
                padding: UiRect::all(px(24)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|panel| {
            panel.spawn(ui::text("下一组准备倒计时", 15.0, theme::TEXT_MUTED));
            panel.spawn((
                ui::text("01:00", 64.0, theme::TEXT_PRIMARY),
                RestCountdownText,
            ));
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
                "倒计时结束会自动进入下一组的站位自检；如果还想多休息一会儿，可以点「+15 秒」。",
                14.0,
                theme::TEXT_MUTED,
            ));
            panel.spawn(ui::divider());
            panel.spawn((
                ui::button("+15 秒", 17.0, ui::ButtonPalette::secondary(), percent(100)),
                observe(|_: On<PointerClick>, mut state: ResMut<WorkoutState>| {
                    state.extend_rest();
                }),
            ));
            panel.spawn((
                ui::button(
                    "提前开始下一组",
                    17.0,
                    ui::ButtonPalette::primary(),
                    percent(100),
                ),
                observe(
                    |_: On<PointerClick>,
                     mut state: ResMut<WorkoutState>,
                     mut next_screen: ResMut<NextState<Screen>>| {
                        state.skip_rest();
                        next_screen.set(Screen::StationCheck);
                    },
                ),
            ));
            panel.spawn((
                ui::button_marked(
                    "暂停",
                    16.0,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                    RestPauseButtonLabel,
                ),
                observe(
                    |_: On<PointerClick>,
                     mut state: ResMut<WorkoutState>,
                     mut voice: ResMut<VoiceRuntime>,
                     mut commands: Commands,
                     mut request: ResMut<SessionEndRequest>| {
                        interrupt_training(
                            &mut state,
                            &mut voice,
                            &mut commands,
                            &mut request,
                            Interrupt::Pause,
                        );
                    },
                ),
            ));
            panel.spawn((
                ui::button(
                    "结束训练",
                    16.0,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                ),
                observe(
                    |_: On<PointerClick>,
                     mut state: ResMut<WorkoutState>,
                     mut voice: ResMut<VoiceRuntime>,
                     mut commands: Commands,
                     mut request: ResMut<SessionEndRequest>| {
                        interrupt_training(
                            &mut state,
                            &mut voice,
                            &mut commands,
                            &mut request,
                            Interrupt::End,
                        );
                    },
                ),
            ));
        });
}

fn spawn_summary(parent: &mut ChildSpawnerCommands<'_>) {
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
            // Card titles come from the exercise spec's metric names; for
            // the goblet squat they are exactly the pre-refactor labels.
            let spec = raiden_exercise::ExerciseId::GobletSquat.spec();
            panel.spawn(ui::text("上一组三项总结", 15.0, theme::ACCENT));
            panel.spawn((ui::text("", 18.0, theme::TEXT_MUTED), RestSummaryText));
            panel.spawn(ui::divider());
            panel.spawn(ui::text(spec.metrics[0].name, 14.0, theme::ACCENT));
            panel.spawn((
                ui::paragraph("", 15.0, theme::TEXT_PRIMARY),
                RestAdviceText(0),
            ));
            panel.spawn(ui::text(spec.metrics[1].name, 14.0, theme::ACCENT));
            panel.spawn((
                ui::paragraph("", 15.0, theme::TEXT_PRIMARY),
                RestAdviceText(1),
            ));
            panel.spawn(ui::text(spec.metrics[2].name, 14.0, theme::ACCENT));
            panel.spawn((
                ui::paragraph("", 15.0, theme::TEXT_PRIMARY),
                RestAdviceText(2),
            ));
            panel.spawn(ui::paragraph(
                "以上只是上一组动作的温和提醒，不替代专业指导；如有疼痛或不适请立即停止。",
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
            RestPauseOverlay,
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
                        "组间倒计时已停住，继续后从剩余秒数接着数。",
                        15.0,
                        theme::TEXT_MUTED,
                    ));
                    card.spawn((
                        ui::button("继续休息", 17.0, ui::ButtonPalette::primary(), percent(100)),
                        observe(
                            |_: On<PointerClick>,
                             mut state: ResMut<WorkoutState>,
                             mut voice: ResMut<VoiceRuntime>,
                             mut commands: Commands,
                             mut request: ResMut<SessionEndRequest>| {
                                interrupt_training(
                                    &mut state,
                                    &mut voice,
                                    &mut commands,
                                    &mut request,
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
                             mut request: ResMut<SessionEndRequest>| {
                                interrupt_training(
                                    &mut state,
                                    &mut voice,
                                    &mut commands,
                                    &mut request,
                                    Interrupt::End,
                                );
                            },
                        ),
                    ));
                });
        });
}

fn tick_rest(
    time: Res<Time>,
    mut state: ResMut<WorkoutState>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if state.tick_rest(time.delta()) {
        next_screen.set(Screen::StationCheck);
    }
}

#[allow(
    clippy::type_complexity,
    reason = "Bevy 系统的 Query/ParamSet 参数天生复杂，拆类型别名反而更难读"
)]
fn sync_rest(
    state: Res<WorkoutState>,
    mut progress: Query<&mut Node, With<RestProgressFill>>,
    mut texts: ParamSet<(
        Query<&mut Text, With<RestCountdownText>>,
        Query<&mut Text, With<RestSetText>>,
        Query<&mut Text, With<RestSummaryText>>,
        Query<(&RestAdviceText, &mut Text)>,
    )>,
) {
    let remaining = state.rest_remaining_seconds();
    let countdown_text = format!("{:02}:{:02}", remaining / 60, remaining % 60);
    for mut text in &mut texts.p0() {
        if text.as_str() != countdown_text {
            **text = countdown_text.clone();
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
    let summary_line = summary
        .map(format_summary)
        .unwrap_or_else(|| "上一组总结暂不可用。".to_string());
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
    // Generic metric ratios (spec metric order) back to per-set counts;
    // the sentence itself is the unchanged goblet wording.
    let count =
        |index: usize| (summary.metrics[index].value * f32::from(summary.reps)).round() as u32;
    format!(
        "有效次数 {} 次，目标 {} 次。下蹲深度较充分 {} 次，膝盖向内靠拢倾向 {} 次，下放偏快 {} 次。",
        summary.reps,
        summary.target_reps,
        count(0),
        count(1),
        count(2)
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

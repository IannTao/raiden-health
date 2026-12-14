//! End-of-session summary: date, completed sets and the three metrics for the
//! session, with the gentle next-step advice. The same record has already been
//! written to the local history before this screen is entered.

use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui_widgets::{TextInput, observe};
use raiden_history::{
    Feel, RecordMode, TrainingHistory, TrainingRecord, TrendReport, session_advice,
};

use crate::demo_only;
use crate::history::{
    HistoryWrite, SummaryState, TrainingHistoryResource, format_local_timestamp, update_record,
};
use crate::screens::Screen;
use crate::session::SessionStoreResource;
use crate::workout::WorkoutState;
use crate::{font, theme, ui};

#[derive(Component)]
struct SummaryBody;

/// One of the three one-tap feel choices on the summary page.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
struct FeelChoice(Feel);

/// The optional free-text note input on the summary page.
#[derive(Component)]
struct NoteInput;

/// Mirrors the latest local save result, including feel/note edits made after
/// the initial record was written.
#[derive(Component)]
struct SummarySaveText;

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(Screen::Summary), setup)
        .add_systems(
            Update,
            (sync_feel_buttons, sync_save_text, save_note).run_if(in_state(Screen::Summary)),
        );
}

fn setup(
    mut commands: Commands,
    summary: Res<SummaryState>,
    history: Res<TrainingHistoryResource>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    let Some(record) = summary.record.as_ref() else {
        next_screen.set(Screen::Home);
        return;
    };
    let write = summary.write.unwrap_or(HistoryWrite::Failed);
    let demo_only = record.mode() == RecordMode::DemoOnly;
    let spec = record.exercise_id().spec();
    let session_trend = record.trend(spec);
    let history_summary = history.0.summary(spec);

    commands
        .spawn((
            ui::scrollable_screen_root(),
            BackgroundColor(theme::BACKGROUND),
            DespawnOnExit(Screen::Summary),
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: percent(100),
                    max_width: px(1000),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(18),
                    ..default()
                },
                SummaryBody,
            ))
            .with_children(|page| {
                spawn_header(page, demo_only);
                page.spawn(Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    column_gap: px(18),
                    align_items: AlignItems::Stretch,
                    ..default()
                })
                .with_children(|row| {
                    spawn_session_card(row, record);
                    spawn_history_card(row, &history.0, history_summary.sessions, write);
                });
                if demo_only {
                    page.spawn(ui::paragraph(
                        demo_only::DEMO_ONLY_SUMMARY_NOTE,
                        16.0,
                        theme::TEXT_PRIMARY,
                    ));
                } else {
                    spawn_metric_row(page, record, session_trend);
                }
                spawn_feel_card(page, record);
                page.spawn(ui::paragraph(
                    session_advice(record.completed_sets(), record.total_sets()),
                    16.0,
                    theme::TEXT_PRIMARY,
                ));
                page.spawn(ui::paragraph(
                    "本页只回顾刚才的动作表现，不构成医疗建议。如有疼痛或不适请立即停止；\
                     所有记录只保存在本机，不会上传。",
                    13.0,
                    theme::TEXT_MUTED,
                ));
                page.spawn((
                    ui::button("返回首页", 18.0, ui::ButtonPalette::primary(), percent(100)),
                    observe(
                        |_: On<PointerClick>,
                         mut state: ResMut<crate::workout::WorkoutState>,
                         mut next_screen: ResMut<NextState<Screen>>| {
                            state.reset_session();
                            next_screen.set(Screen::Home);
                        },
                    ),
                ));
            });
        });
}

fn spawn_header(parent: &mut ChildSpawnerCommands<'_>, demo_only: bool) {
    parent
        .spawn(Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|header| {
            header.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(4),
                    ..default()
                },
                children![
                    ui::text("RAIDEN HEALTH · 训练总结", 13.0, theme::ACCENT),
                    ui::text("本次训练结束", 32.0, theme::TEXT_PRIMARY),
                    (ui::text(
                        if demo_only {
                            demo_only::DEMO_ONLY_BADGE
                        } else {
                            ""
                        },
                        14.0,
                        theme::ACCENT,
                    ),),
                ],
            ));
            header.spawn((
                Node {
                    padding: UiRect::axes(px(12), px(6)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(999)),
                    ..default()
                },
                BackgroundColor(theme::SURFACE),
                BorderColor::all(theme::SURFACE_BORDER),
                children![ui::text("数据仅保存在本机", 13.0, theme::ACCENT)],
            ));
        });
}

fn spawn_session_card(parent: &mut ChildSpawnerCommands<'_>, record: &TrainingRecord) {
    parent
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                padding: UiRect::all(px(24)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|card| {
            card.spawn(ui::text("实际完成组数", 15.0, theme::TEXT_MUTED));
            card.spawn(ui::text(record.sets_label(), 54.0, theme::TEXT_PRIMARY));
            card.spawn(ui::text(
                format!(
                    "共 {} 次{} · 目标 {} 次/组",
                    record.total_reps(),
                    if record.mode() == RecordMode::DemoOnly {
                        "完成次数"
                    } else {
                        "有效次数"
                    },
                    record.target_reps()
                ),
                16.0,
                theme::TEXT_MUTED,
            ));
            card.spawn(ui::divider());
            card.spawn(ui::text(
                format_local_timestamp(record.finished_at_unix_seconds()),
                20.0,
                theme::ACCENT,
            ));
            card.spawn(ui::text("训练结束时间", 13.0, theme::TEXT_FAINT));
        });
}

fn spawn_history_card(
    parent: &mut ChildSpawnerCommands<'_>,
    history: &TrainingHistory,
    sessions: usize,
    write: HistoryWrite,
) {
    parent
        .spawn((
            Node {
                width: px(360),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                padding: UiRect::all(px(24)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|card| {
            card.spawn(ui::text("本机训练记录", 22.0, theme::TEXT_PRIMARY));
            card.spawn(ui::text(format!("{sessions} 次"), 30.0, theme::ACCENT));
            card.spawn(ui::paragraph(
                "记录保存在本机，不设条数上限。",
                13.0,
                theme::TEXT_MUTED,
            ));
            card.spawn(ui::divider());
            card.spawn((
                ui::text(
                    write.message(),
                    14.0,
                    if write.is_failure() {
                        theme::DANGER
                    } else {
                        theme::ACCENT
                    },
                ),
                SummarySaveText,
            ));
            card.spawn(ui::text(
                format!(
                    "最近一次：{}",
                    history
                        .latest()
                        .map(|record| record.sets_label())
                        .unwrap_or_else(|| "—".to_string())
                ),
                13.0,
                theme::TEXT_FAINT,
            ));
        });
}

fn spawn_feel_card(parent: &mut ChildSpawnerCommands<'_>, record: &TrainingRecord) {
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                padding: UiRect::all(px(22)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|card| {
            card.spawn(ui::text(
                "这次练得怎么样？（可选）",
                20.0,
                theme::TEXT_PRIMARY,
            ));
            card.spawn(ui::paragraph(
                "点一下体感，会写进刚保存的本机记录；备注可以写今天的重量或状态。\
                 不填也能正常结束。",
                14.0,
                theme::TEXT_MUTED,
            ));
            card.spawn(Node {
                width: percent(100),
                flex_direction: FlexDirection::Row,
                column_gap: px(10),
                flex_wrap: FlexWrap::Wrap,
                row_gap: px(8),
                ..default()
            })
            .with_children(|row| {
                for (feel, label) in [
                    (Feel::Easy, "较轻松"),
                    (Feel::Good, "刚刚好"),
                    (Feel::Hard, "略吃力"),
                ] {
                    row.spawn((
                        ui::button(
                            label,
                            16.0,
                            feel_palette(record.feel() == Some(feel)),
                            percent(32),
                        ),
                        FeelChoice(feel),
                        observe(
                            move |_: On<PointerClick>,
                                  mut summary: ResMut<SummaryState>,
                                  mut history: ResMut<TrainingHistoryResource>,
                                  mut workout: ResMut<WorkoutState>,
                                  store: Res<SessionStoreResource>| {
                                persist_feel(
                                    feel,
                                    &mut summary,
                                    &mut history.0,
                                    &mut workout,
                                    &store,
                                );
                            },
                        ),
                    ));
                }
            });
            card.spawn(ui::text(
                "备注（可选，例如：今天用 4 kg）",
                13.0,
                theme::TEXT_MUTED,
            ));
            card.spawn((
                Node {
                    width: percent(100),
                    min_height: px(52),
                    padding: UiRect::axes(px(14), px(12)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(12)),
                    ..default()
                },
                BackgroundColor(theme::SURFACE_ALT),
                BorderColor::all(theme::SURFACE_BORDER),
                TextInput,
                EditableText::new(record.note().unwrap_or("")),
                TextFont {
                    font: font::ui_font(),
                    font_size: FontSize::Px(16.0),
                    ..default()
                },
                TextColor(theme::TEXT_PRIMARY),
                TextLayout::new(Justify::Left, LineBreak::AnyCharacter),
                NoteInput,
            ));
            card.spawn((
                ui::text("编辑会自动保存到本机", 13.0, theme::TEXT_FAINT),
                SummarySaveText,
            ));
        });
}

fn feel_palette(selected: bool) -> ui::ButtonPalette {
    if selected {
        ui::ButtonPalette::primary()
    } else {
        ui::ButtonPalette::secondary()
    }
}

fn persist_feel(
    feel: Feel,
    summary: &mut SummaryState,
    history: &mut TrainingHistory,
    workout: &mut WorkoutState,
    store: &SessionStoreResource,
) {
    // The feel goes through the pure flow so the edit is part of the same
    // event sequence tests as the rest of the training session.
    workout.select_feel(feel);
    let Some(record) = summary.record.as_mut() else {
        return;
    };
    record.set_feel(workout.feel());
    let write = update_record(history, store, record);
    summary.write = Some(write);
}

fn sync_feel_buttons(
    summary: Res<SummaryState>,
    mut buttons: Query<(&FeelChoice, &mut ui::ButtonPalette)>,
) {
    let selected = summary.record.as_ref().and_then(TrainingRecord::feel);
    for (choice, mut palette) in &mut buttons {
        *palette = feel_palette(selected == Some(choice.0));
    }
}

fn sync_save_text(
    summary: Res<SummaryState>,
    mut texts: Query<(&mut Text, &mut TextColor), With<SummarySaveText>>,
) {
    let write = summary.write.unwrap_or(HistoryWrite::Failed);
    let message = write.message();
    let color = if write.is_failure() {
        theme::DANGER
    } else {
        theme::ACCENT
    };
    for (mut text, mut text_color) in &mut texts {
        if text.as_str() != message {
            **text = message.to_string();
        }
        text_color.0 = color;
    }
}

/// Persists the note after a short idle pause instead of on every keystroke.
fn save_note(
    time: Res<Time>,
    mut summary: ResMut<SummaryState>,
    mut history: ResMut<TrainingHistoryResource>,
    mut workout: ResMut<WorkoutState>,
    store: Res<SessionStoreResource>,
    input: Query<&EditableText, With<NoteInput>>,
    mut pending: Local<(String, f32)>,
) {
    let Ok(editable) = input.single() else {
        return;
    };
    let text = editable.value().to_string();
    let Some(record) = summary.record.as_mut() else {
        return;
    };
    if record.note().unwrap_or("") == text.trim() {
        pending.1 = 0.0;
        return;
    }
    if pending.0 != text {
        pending.0 = text.clone();
        pending.1 = 0.0;
    }
    pending.1 += time.delta_secs();
    if pending.1 < 0.6 {
        return;
    }
    workout.edit_note(text);
    record.set_note(workout.note().map(str::to_string));
    let write = update_record(&mut history.0, &store, record);
    summary.write = Some(write);
    pending.1 = 0.0;
}

fn spawn_metric_row(
    parent: &mut ChildSpawnerCommands<'_>,
    record: &TrainingRecord,
    trend: TrendReport,
) {
    let aggregate = record.aggregate();
    // Titles and trend lines come from the exercise spec (goblet labels and
    // phrases are unchanged); values are the generic metric ratios in spec
    // order, with the goblet phase averages for the tempo card.
    let exercise = record.exercise_id();
    let spec = exercise.spec();
    let (first_phase, second_phase) = match exercise {
        raiden_exercise::ExerciseId::BicepsCurl => ("弯举", "下放"),
        raiden_exercise::ExerciseId::LateralRaise => ("抬臂", "下放"),
        _ => ("下放", "起身"),
    };
    let (amplitude_line, alignment_line) = match exercise {
        raiden_exercise::ExerciseId::BicepsCurl => (
            format!(
                "{:.0}% 的有效次数弯举幅度比较完整",
                aggregate.values[0] * 100.0
            ),
            format!(
                "{:.0}% 的有效次数出现上臂前移倾向",
                aggregate.values[1] * 100.0
            ),
        ),
        raiden_exercise::ExerciseId::LateralRaise => (
            format!(
                "{:.0}% 的有效次数抬到了接近肩高的位置",
                aggregate.values[0] * 100.0
            ),
            format!("{:.0}% 的有效次数出现耸肩倾向", aggregate.values[1] * 100.0),
        ),
        _ => (
            format!("{:.0}% 的有效次数下蹲比较充分", aggregate.values[0] * 100.0),
            format!(
                "{:.0}% 的有效次数出现向内靠拢倾向",
                aggregate.values[1] * 100.0
            ),
        ),
    };
    parent
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            column_gap: px(14),
            align_items: AlignItems::Stretch,
            ..default()
        })
        .with_children(|row| {
            spawn_metric_card(
                row,
                spec.metrics[0].name,
                &amplitude_line,
                &trend.text_for(spec, 0),
            );
            spawn_metric_card(
                row,
                spec.metrics[1].name,
                &alignment_line,
                &trend.text_for(spec, 1),
            );
            spawn_metric_card(
                row,
                spec.metrics[2].name,
                &format!(
                    "{first_phase}平均 {:.1} 秒 · {second_phase}平均 {:.1} 秒 · 偏快 {:.0}%",
                    aggregate.average_phase_seconds[0],
                    aggregate.average_phase_seconds[1],
                    aggregate.values[2] * 100.0
                ),
                &trend.text_for(spec, 2),
            );
        });
}

fn spawn_metric_card(
    parent: &mut ChildSpawnerCommands<'_>,
    title: &'static str,
    value: &str,
    trend: &str,
) {
    parent
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_basis: px(0),
                flex_direction: FlexDirection::Column,
                row_gap: px(8),
                padding: UiRect::all(px(18)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(14)),
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|card| {
            card.spawn(ui::text(title, 15.0, theme::ACCENT));
            card.spawn(ui::paragraph(value.to_string(), 17.0, theme::TEXT_PRIMARY));
            card.spawn(ui::paragraph(trend.to_string(), 14.0, theme::TEXT_MUTED));
        });
}

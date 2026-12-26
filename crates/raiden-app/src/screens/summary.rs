//! End-of-day summary: every exercise of the training day, the aggregate set
//! and rep totals, plan progress (「今日计划已完成」 or what is left) and the two
//! ways out — home or the full history review. The records were already
//! written to the local history before this screen was entered; all records of
//! one training day share `session_group`.

use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui_widgets::{TextInput, observe};
use raiden_history::{
    Feel, RecordMode, TrainingHistory, TrainingRecord, TrendReport, session_advice,
};

use crate::custom_exercises::CustomExercises;
use crate::demo_only;
use crate::history::{
    DayPlanProgress, HistoryWrite, SummaryState, TrainingHistoryResource, format_local_timestamp,
    update_record,
};
use crate::screens::Screen;
use crate::session::SessionStoreResource;
use crate::workout::WorkoutState;
use crate::{font, scroll, theme, ui};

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

/// Copy for the plan line when the day counts as completed.
pub const PLAN_DAY_COMPLETED: &str = "今日计划已完成";
/// Copy for a replay of a day that was already completed earlier.
pub const PLAN_DAY_ALREADY_COMPLETED: &str =
    "这一天之前已经完成；本次记录会正常保存，但不会重复增加计划进度。";
/// Copy for a partially completed day.
pub const PLAN_DAY_REMAINING_TITLE: &str = "今天还没有完成这一天";
/// Copy after the whole plan finished.
pub const PLAN_FINISHED: &str = "这套计划已经全部完成，可以回到运动计划页换一套或重置进度。";
/// Secondary action: open the full history review.
pub const HISTORY_REVIEW_LABEL: &str = "查看历史回顾";
/// Primary action: back to the home page.
pub const HOME_LABEL: &str = "返回首页";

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
    custom: Res<CustomExercises>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    let Some(record) = summary.primary() else {
        next_screen.set(Screen::Home);
        return;
    };
    let write = summary.write.unwrap_or(HistoryWrite::Failed);
    let demo_only = summary
        .records
        .iter()
        .any(|record| record.mode() == RecordMode::DemoOnly);
    let multi = summary.is_multi_exercise();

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
                spawn_header(page, demo_only, multi, summary.rows.len());
                page.spawn(Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    column_gap: px(18),
                    align_items: AlignItems::Stretch,
                    ..default()
                })
                .with_children(|row| {
                    spawn_session_card(row, &summary, record);
                    spawn_history_card(row, &history.0, write);
                });
                if summary.is_multi_exercise() {
                    spawn_exercise_rows(page, &summary, &custom);
                }
                if let Some(plan) = summary.plan.as_ref() {
                    spawn_plan_card(page, plan);
                }
                if !multi && !demo_only {
                    let spec = record.exercise_id().spec();
                    spawn_metric_row(page, record, record.trend(spec));
                }
                if demo_only {
                    page.spawn(ui::paragraph(
                        demo_only::DEMO_ONLY_SUMMARY_NOTE,
                        16.0,
                        theme::TEXT_PRIMARY,
                    ));
                }
                let custom_records: Vec<RecordMode> = summary
                    .records
                    .iter()
                    .filter(|record| record.exercise_id().is_custom())
                    .map(TrainingRecord::mode)
                    .collect();
                if !custom_records.is_empty() {
                    let notice = if custom_records.contains(&RecordMode::DemoOnly) {
                        crate::exercise_catalog::CUSTOM_DEMO_ONLY_NOTICE
                    } else {
                        crate::exercise_catalog::CUSTOM_CAMERA_NOTICE
                    };
                    page.spawn(ui::paragraph(notice, 15.0, theme::TEXT_MUTED));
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
                page.spawn(Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    column_gap: px(12),
                    ..default()
                })
                .with_children(|row| {
                    row.spawn((
                        ui::button(HOME_LABEL, 18.0, ui::ButtonPalette::primary(), percent(50)),
                        observe(
                            |_: On<PointerClick>,
                             mut state: ResMut<WorkoutState>,
                             mut next_screen: ResMut<NextState<Screen>>| {
                                state.reset_session();
                                next_screen.set(Screen::Home);
                            },
                        ),
                    ));
                    row.spawn((
                        ui::button(
                            HISTORY_REVIEW_LABEL,
                            18.0,
                            ui::ButtonPalette::secondary(),
                            percent(50),
                        ),
                        observe(
                            |_: On<PointerClick>,
                             mut state: ResMut<WorkoutState>,
                             mut next_screen: ResMut<NextState<Screen>>| {
                                state.reset_session();
                                next_screen.set(Screen::History);
                            },
                        ),
                    ));
                });
            });
            scroll::spawn_scrollbar(root);
        });
}

fn spawn_header(
    parent: &mut ChildSpawnerCommands<'_>,
    demo_only: bool,
    multi: bool,
    exercise_count: usize,
) {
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
                    ui::text(
                        if multi {
                            format!("本次训练结束 · {exercise_count} 个动作")
                        } else {
                            "本次训练结束".to_string()
                        },
                        32.0,
                        theme::TEXT_PRIMARY,
                    ),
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

fn spawn_session_card(
    parent: &mut ChildSpawnerCommands<'_>,
    summary: &SummaryState,
    record: &TrainingRecord,
) {
    let completed = if summary.is_multi_exercise() {
        summary.completed_sets()
    } else {
        u32::from(record.completed_sets())
    };
    let total = if summary.is_multi_exercise() {
        summary.total_sets()
    } else {
        u32::from(record.total_sets())
    };
    let reps = if summary.is_multi_exercise() {
        summary.total_reps()
    } else {
        record.total_reps()
    };
    let unit = if record.mode() == RecordMode::DemoOnly {
        "完成次数"
    } else {
        "有效次数"
    };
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
            card.spawn(ui::text(
                format!("{completed}/{total} 组"),
                54.0,
                theme::TEXT_PRIMARY,
            ));
            card.spawn(ui::text(
                format!("共 {reps} 次{unit}"),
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
    write: HistoryWrite,
) {
    // One training day counts once, however many exercises it wrote.
    let sessions: std::collections::BTreeSet<u64> = history
        .records()
        .map(TrainingRecord::session_group)
        .collect();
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
            card.spawn(ui::text(
                format!("{} 次", sessions.len()),
                30.0,
                theme::ACCENT,
            ));
            card.spawn(ui::paragraph(
                "记录保存在本机，不设条数上限。同一次训练的多个动作在历史里折叠为一组。",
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

/// One row per exercise of the day, including skipped / never-attempted slots.
fn spawn_exercise_rows(
    parent: &mut ChildSpawnerCommands<'_>,
    summary: &SummaryState,
    custom: &CustomExercises,
) {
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
            card.spawn(ui::text("本次训练的动作", 20.0, theme::TEXT_PRIMARY));
            for row in &summary.rows {
                card.spawn((
                    Node {
                        width: percent(100),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        column_gap: px(10),
                        flex_wrap: FlexWrap::Wrap,
                        row_gap: px(6),
                        padding: UiRect::axes(px(12), px(10)),
                        border_radius: BorderRadius::all(px(12)),
                        ..default()
                    },
                    BackgroundColor(theme::SURFACE_ALT),
                    children![
                        ui::text(custom.name_zh(row.exercise_id), 17.0, theme::TEXT_PRIMARY),
                        ui::text(row.sets_label(), 15.0, theme::TEXT_MUTED),
                        exercise_badge(row),
                    ],
                ));
            }
        });
}

fn exercise_badge(row: &crate::history::DaySummaryRow) -> impl Bundle {
    let (label, color) = if row.skipped {
        ("已跳过".to_string(), theme::TEXT_MUTED)
    } else if row.target_reached() {
        ("已达标".to_string(), theme::ACCENT)
    } else if row.completed_sets == 0 {
        ("未练习".to_string(), theme::TEXT_MUTED)
    } else {
        ("部分完成".to_string(), theme::WARNING)
    };
    let label = if row.mode == RecordMode::DemoOnly && !row.skipped {
        format!("{label} · 无识别")
    } else {
        label
    };
    badge(label, color)
}

fn spawn_plan_card(parent: &mut ChildSpawnerCommands<'_>, plan: &DayPlanProgress) {
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(8),
                padding: UiRect::all(px(22)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|card| {
            card.spawn(ui::text(plan.plan_name.as_str(), 20.0, theme::TEXT_PRIMARY));
            if plan.day_completed {
                card.spawn(ui::text(PLAN_DAY_COMPLETED, 26.0, theme::ACCENT));
                card.spawn(ui::paragraph(
                    if plan.newly_completed && plan.completed_cycles > 0 && plan.completed_days == 0 {
                        format!(
                            "第 {} 训练日已完成，这一轮已经练完：已完成 {} 个循环。",
                            plan.day_index + 1,
                            plan.completed_cycles
                        )
                    } else if plan.newly_completed {
                        format!(
                            "第 {} 训练日已计入进度：已完成 {} / {} 个训练日。",
                            plan.day_index + 1,
                            plan.completed_days,
                            plan.total_days
                        )
                    } else {
                        PLAN_DAY_ALREADY_COMPLETED.to_string()
                    },
                    15.0,
                    theme::TEXT_MUTED,
                ));
            } else {
                card.spawn(ui::text(PLAN_DAY_REMAINING_TITLE, 24.0, theme::WARNING));
                card.spawn(ui::paragraph(
                    format!(
                        "这一天还需要补上未完成的动作或组数；计划还剩 {} 个训练日，已完成 {} / {} 个训练日，\
                         下次仍从第 {} 训练日开始。",
                        plan.remaining_days(),
                        plan.completed_days,
                        plan.total_days,
                        plan.next_day_index + 1
                    ),
                    15.0,
                    theme::TEXT_MUTED,
                ));
            }
            if plan.finished {
                card.spawn(ui::paragraph(PLAN_FINISHED, 14.0, theme::ACCENT));
            }
            if plan.completed_cycles > 0 {
                card.spawn(ui::text(
                    format!("已完成 {} 个循环", plan.completed_cycles),
                    13.0,
                    theme::TEXT_FAINT,
                ));
            }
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
                "点一下体感，会写进刚保存的本机记录（同一次训练的多个动作一起记）；\
                 备注可以写今天的重量或状态。不填也能正常结束。",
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
    let mut write = summary.write.unwrap_or(HistoryWrite::Saved);
    for record in &mut summary.records {
        record.set_feel(workout.feel());
        write = update_record(history, store, record);
    }
    summary.write = Some(write);
}

fn sync_feel_buttons(
    summary: Res<SummaryState>,
    mut buttons: Query<(&FeelChoice, &mut ui::ButtonPalette)>,
) {
    let selected = summary.primary().and_then(TrainingRecord::feel);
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
    let Some(record) = summary.primary() else {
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
    let note = workout.note().map(str::to_string);
    let mut write = summary.write.unwrap_or(HistoryWrite::Saved);
    for record in &mut summary.records {
        record.set_note(note.clone());
        write = update_record(&mut history.0, &store, record);
    }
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

fn badge(label: String, color: Color) -> impl Bundle {
    (
        Node {
            padding: UiRect::axes(px(10), px(4)),
            border_radius: BorderRadius::all(px(999)),
            ..default()
        },
        BackgroundColor(theme::SURFACE),
        children![ui::text(label, 12.5, color)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_copy_is_gentle_and_offers_both_ways_out() {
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
            PLAN_DAY_COMPLETED,
            PLAN_DAY_ALREADY_COMPLETED,
            PLAN_DAY_REMAINING_TITLE,
            PLAN_FINISHED,
            HISTORY_REVIEW_LABEL,
            HOME_LABEL,
        ];
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains {word}");
            }
        }
        assert_eq!(PLAN_DAY_COMPLETED, "今日计划已完成");
        assert_eq!(HISTORY_REVIEW_LABEL, "查看历史回顾");
        assert_eq!(HOME_LABEL, "返回首页");
    }
}

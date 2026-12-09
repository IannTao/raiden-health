//! End-of-session summary: date, completed sets and the three metrics for the
//! session, with the gentle next-step advice. The same record has already been
//! written to the rolling local history before this screen is entered.

use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::ui_widgets::observe;
use raiden_history::{
    HISTORY_CAPACITY, TrainingHistory, TrainingRecord, TrendReport, session_advice,
};

use crate::history::{HistoryWrite, SummaryState, TrainingHistoryResource, format_local_timestamp};
use crate::screens::Screen;
use crate::{theme, ui};

#[derive(Component)]
struct SummaryBody;

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(Screen::Summary), setup);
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
    let spec = raiden_exercise::ExerciseId::GobletSquat.spec();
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
                spawn_header(page);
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
                spawn_metric_row(page, record, session_trend);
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

fn spawn_header(parent: &mut ChildSpawnerCommands<'_>) {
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
                    "共 {} 次有效次数 · 目标 {} 次/组",
                    record.total_reps(),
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
            card.spawn(ui::text(
                format!("{sessions} / {HISTORY_CAPACITY} 次"),
                30.0,
                theme::ACCENT,
            ));
            card.spawn(ui::paragraph(
                "超过 30 次后自动淘汰最旧记录，继续滚动保存最新 30 次。",
                13.0,
                theme::TEXT_MUTED,
            ));
            card.spawn(ui::divider());
            card.spawn(ui::text(
                write.message(),
                14.0,
                if write.is_failure() {
                    theme::DANGER
                } else {
                    theme::ACCENT
                },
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

fn spawn_metric_row(
    parent: &mut ChildSpawnerCommands<'_>,
    record: &TrainingRecord,
    trend: TrendReport,
) {
    let aggregate = record.aggregate();
    // Titles and trend lines come from the exercise spec (goblet labels and
    // phrases are unchanged); values are the generic metric ratios in spec
    // order, with the goblet phase averages for the tempo card.
    let spec = raiden_exercise::ExerciseId::GobletSquat.spec();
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
                &format!("{:.0}% 的有效次数下蹲比较充分", aggregate.values[0] * 100.0),
                &trend.text_for(spec, 0),
            );
            spawn_metric_card(
                row,
                spec.metrics[1].name,
                &format!(
                    "{:.0}% 的有效次数出现向内靠拢倾向",
                    aggregate.values[1] * 100.0
                ),
                &trend.text_for(spec, 1),
            );
            spawn_metric_card(
                row,
                spec.metrics[2].name,
                &format!(
                    "下放平均 {:.1} 秒 · 起身平均 {:.1} 秒 · 偏快 {:.0}%",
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

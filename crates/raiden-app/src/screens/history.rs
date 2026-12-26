//! History review page: time/exercise filters, the five-stat summary board,
//! independent plan-day progress, the month calendar and the paged timeline.
//!
//! All values come from the pure [`crate::history_view`] module; this file only
//! renders them and turns clicks into filter changes. The page rebuilds its
//! tree after a filter/month/page change instead of diffing dozens of nodes,
//! which keeps the interaction code small and the rendered timeline bounded:
//! at most [`PAGE_SESSION_GROUPS`](crate::history_view::PAGE_SESSION_GROUPS)
//! training-day cards, no matter how long the local history is.

use std::collections::{BTreeMap, BTreeSet};

use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::picking::events::PointerClick;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::{Button, TextInput, observe};
use chrono::{Datelike, FixedOffset, NaiveDate};
use raiden_exercise::ExerciseId;
use raiden_history::{Feel, RecordKey, TREND_WINDOW_SESSIONS, TrainingHistory, TrendPoint};
use raiden_store::SessionStore;

use crate::custom_exercises::CustomExercises;
use crate::history::{TrainingHistoryResource, now_unix_seconds, persist_history};
use crate::history_export::{
    EXPORT_CANCELLED, EXPORT_HINT, EXPORT_SAVED_PREFIX, ExportFormat, ExportPoll,
    HistoryExportDialog, default_file_name, export_contents_with_names,
};
use crate::history_view::{
    CALENDAR_HINT, COMPLETION_HINT, CalendarDay, DELETE_CONFIRM_HINT, DELETE_CONFIRM_TITLE,
    DELETE_MISSING, DELETE_SINGLE_MESSAGE, DEMO_ONLY_NOTE, EDIT_RECORD_MISSING, EMPTY_FILTER_COPY,
    EMPTY_HISTORY_COPY, EXPORT_FAILED_PREFIX, FEEL_SAVED, FEEL_WRITE_FAILED, HistoryFilter,
    INTENSITY_LIGHT, INTENSITY_MEDIUM, INTENSITY_NONE, INTENSITY_STRONG, MonthCalendar, NOTE_HINT,
    NOTE_SAVED, NOTE_WRITE_FAILED, PAGE_SESSION_GROUPS, PLAN_PROGRESS_HINT, PlanDayProgress,
    RECORD_DELETE_HINT, RECORD_MISSING, RECORD_SELECT_HINT, RecordPage, SessionGroupView,
    SummaryStats, TREND_SELECT_HINT, TREND_WINDOW_HINT, TimeRange, YearMonth, delete_done,
    delete_filtered_message, delete_write_failed, feel_label, filter_label_with, filtered_records,
    format_duration, format_timestamp, mode_label, month_calendar, page_records, percent_label,
    plan_day_progress, record_detail_for, summarize, trend_empty_copy,
};
use crate::home_data;
use crate::screens::{NavSection, Screen, shell};
use crate::session::{AppSession, SessionStoreResource};
use crate::{font, theme, ui};

/// Marker on the page root so a rebuild can despawn exactly this tree.
#[derive(Component)]
struct HistoryPageRoot;

#[derive(Component, Clone, Copy)]
struct RangeButton;

#[derive(Component, Clone, Copy)]
struct ExerciseButton;

#[derive(Component)]
struct MonthPrev;

#[derive(Component)]
struct MonthNext;

#[derive(Component, Clone, Copy)]
struct DayButton;

#[derive(Component)]
struct ClearDayButton;

#[derive(Component)]
struct PagePrev;

#[derive(Component)]
struct PageNext;

/// One destructive action waiting for its second confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingDelete {
    /// One record selected in the timeline or inspector.
    Record(RecordKey),
    /// Every record the current filter matches, with that count frozen when
    /// the button was pressed.
    Filtered { count: usize },
}

/// One page-level status line (delete/export results).
#[derive(Debug, Clone, PartialEq, Eq)]
struct PageNotice {
    text: String,
    failed: bool,
}

/// Filter/month/page/selection state of the history page.
#[derive(Resource, Debug)]
struct HistoryPageState {
    today: NaiveDate,
    offset: FixedOffset,
    filter: HistoryFilter,
    month: YearMonth,
    page: usize,
    /// Training-day counts of the plans still present in `plans.json`.
    plan_day_totals: BTreeMap<String, usize>,
    /// Record currently shown in the drill-down inspector.
    selected: Option<RecordKey>,
    /// Destructive action waiting for its second confirmation.
    pending_delete: Option<PendingDelete>,
    /// Latest delete/export result, shown above the filter bar.
    notice: Option<PageNotice>,
    /// `session_group`s the user expanded. Empty = every group folded, which
    /// is the default so one training day reads as one session.
    expanded: BTreeSet<u64>,
}

impl Default for HistoryPageState {
    fn default() -> Self {
        let today = NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch date");
        Self {
            today,
            offset: FixedOffset::east_opt(0).expect("utc"),
            filter: HistoryFilter::default(),
            month: YearMonth::of(today),
            page: 0,
            plan_day_totals: BTreeMap::new(),
            selected: None,
            pending_delete: None,
            notice: None,
            expanded: BTreeSet::new(),
        }
    }
}

/// Set by a click handler; the next update rebuilds the page tree once.
#[derive(Resource, Default)]
struct HistoryRebuild(bool);

/// Latest note-save result shown under the inspector's text input.
#[derive(Resource, Default)]
struct HistoryNoteStatus {
    text: Option<String>,
    failed: bool,
}

/// Marker on the inspector's note-save status line.
#[derive(Component)]
struct HistoryNoteStatusText;

/// Marker on the inspector's note text input.
#[derive(Component)]
struct HistoryNoteInput;

/// Marker on the "close notice" action.
#[derive(Component)]
struct CloseNotice;

pub fn plugin(app: &mut App) {
    app.init_resource::<HistoryPageState>()
        .init_resource::<HistoryRebuild>()
        .init_resource::<HistoryNoteStatus>()
        .init_resource::<HistoryExportDialog>()
        .add_systems(OnEnter(Screen::History), setup)
        .add_systems(
            Update,
            (rebuild_if_dirty, poll_export, sync_note_status, save_note)
                .run_if(in_state(Screen::History)),
        );
}

#[allow(
    clippy::too_many_arguments,
    reason = "Bevy OnEnter setup receives one resource per page concern"
)]
fn setup(
    mut commands: Commands,
    session: Res<AppSession>,
    history: Res<TrainingHistoryResource>,
    custom: Res<CustomExercises>,
    store: Res<SessionStoreResource>,
    mut state: ResMut<HistoryPageState>,
    mut note_status: ResMut<HistoryNoteStatus>,
    mut dirty: ResMut<HistoryRebuild>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if !session.can_start_workout() {
        next_screen.set(Screen::SafetyGate);
        return;
    }
    let (today, offset) = home_data::local_today();
    *state = HistoryPageState {
        today,
        offset,
        filter: HistoryFilter::default(),
        month: YearMonth::of(today),
        page: 0,
        plan_day_totals: plan_day_totals(&store.0),
        selected: None,
        pending_delete: None,
        notice: None,
        expanded: BTreeSet::new(),
    };
    *note_status = HistoryNoteStatus::default();
    dirty.0 = false;
    spawn_history_page(&mut commands, &history.0, &state, &custom);
    info!(
        "历史回顾已就绪：{} 条本机记录，当前筛选 {}。",
        history.0.len(),
        filter_label_with(&state.filter, |exercise| custom.name_zh(exercise))
    );
}

fn rebuild_if_dirty(
    mut commands: Commands,
    state: Res<HistoryPageState>,
    custom: Res<CustomExercises>,
    mut dirty: ResMut<HistoryRebuild>,
    history: Res<TrainingHistoryResource>,
    roots: Query<Entity, With<HistoryPageRoot>>,
) {
    if !dirty.0 {
        return;
    }
    dirty.0 = false;
    for root in &roots {
        commands.entity(root).despawn();
    }
    spawn_history_page(&mut commands, &history.0, &state, &custom);
}

fn plan_day_totals(store: &SessionStore) -> BTreeMap<String, usize> {
    store
        .load_plans()
        .library
        .plans()
        .iter()
        .map(|plan| (plan.id.clone(), plan.days.len()))
        .collect()
}

fn spawn_history_page(
    commands: &mut Commands,
    history: &TrainingHistory,
    state: &HistoryPageState,
    custom: &CustomExercises,
) {
    let filtered = filtered_records(history, &state.filter, state.today, state.offset);
    let stats = summarize(&filtered);
    let progress = plan_day_progress(history, &state.plan_day_totals);
    let calendar = month_calendar(history, state.month, state.filter.exercise, state.offset);
    let page = page_records(&filtered, state.page, PAGE_SESSION_GROUPS);
    let history_empty = history.is_empty();

    let root = shell::spawn_page(commands, NavSection::History, Screen::History, |content| {
        content.spawn(header(&state.filter, custom));
        if let Some(notice) = &state.notice {
            spawn_notice(content, notice);
        }
        spawn_filter_bar(content, &state.filter, filtered.len(), history, custom);
        if state.pending_delete.is_some() {
            spawn_delete_confirm(content, state);
        }
        content
            .spawn(Node {
                width: percent(100),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Stretch,
                column_gap: px(18),
                ..default()
            })
            .with_children(|row| {
                row.spawn(Node {
                    flex_grow: 1.0,
                    flex_basis: px(0.0),
                    min_width: px(0.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(18),
                    ..default()
                })
                .with_children(|main| {
                    spawn_summary_card(main, &stats, &state.filter, custom);
                    spawn_trend_card(main, history, &state.filter, state.offset, custom);
                    spawn_plan_progress_card(main, &progress);
                    spawn_calendar_card(main, &calendar, &state.filter);
                    spawn_timeline_card(
                        main,
                        &page,
                        state.offset,
                        history_empty,
                        state.selected,
                        &state.expanded,
                        custom,
                    );
                });
                row.spawn(Node {
                    width: px(342),
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Column,
                    row_gap: px(18),
                    ..default()
                })
                .with_children(|side| {
                    spawn_detail_card(side, history, state, custom);
                });
            });
        content.spawn((
            ui::text(
                "记录只保存在本机，不设条数上限；时间轴每次只展示一页训练日。",
                12.5,
                theme::TEXT_FAINT,
            ),
            TextLayout::justify(Justify::Center),
            Node {
                width: percent(100),
                ..default()
            },
        ));
    });
    commands.entity(root).insert(HistoryPageRoot);
}

fn spawn_notice(parent: &mut ChildSpawnerCommands<'_>, notice: &PageNotice) {
    let color = if notice.failed {
        theme::DANGER
    } else {
        theme::ACCENT
    };
    parent
        .spawn((
            Node {
                width: percent(100),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: px(12),
                padding: UiRect::axes(px(16), px(10)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(12)),
                ..default()
            },
            BackgroundColor(theme::SURFACE_ALT),
            BorderColor::all(color),
        ))
        .with_children(|row| {
            row.spawn((
                ui::text(notice.text.clone(), 14.0, color),
                TextLayout::new(Justify::Left, LineBreak::AnyCharacter),
            ));
            row.spawn((
                ui::button("知道了", 12.5, ui::ButtonPalette::secondary(), px(92)),
                CloseNotice,
            ))
            .observe(
                |_: On<PointerClick>,
                 mut state: ResMut<HistoryPageState>,
                 mut dirty: ResMut<HistoryRebuild>| {
                    state.notice = None;
                    dirty.0 = true;
                },
            );
        });
}

fn spawn_delete_confirm(parent: &mut ChildSpawnerCommands<'_>, state: &HistoryPageState) {
    let Some(pending) = state.pending_delete else {
        return;
    };
    let message = match pending {
        PendingDelete::Record(_) => DELETE_SINGLE_MESSAGE.to_string(),
        PendingDelete::Filtered { count } => delete_filtered_message(count),
    };
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                padding: UiRect::all(px(18)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(14)),
                ..default()
            },
            BackgroundColor(theme::WARNING_SURFACE),
            BorderColor::all(theme::WARNING),
        ))
        .with_children(|card| {
            card.spawn(ui::text(DELETE_CONFIRM_TITLE, 18.0, theme::WARNING));
            card.spawn(ui::paragraph(
                format!("{message} {DELETE_CONFIRM_HINT}"),
                14.0,
                theme::TEXT_PRIMARY,
            ));
            card.spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: px(8),
                ..default()
            })
            .with_children(|row| {
                row.spawn(ui::button("确认删除", 13.5, danger_palette(), px(120)))
                    .observe(
                        |_: On<PointerClick>,
                         mut history: ResMut<TrainingHistoryResource>,
                         store: Res<SessionStoreResource>,
                         mut state: ResMut<HistoryPageState>,
                         mut dirty: ResMut<HistoryRebuild>| {
                            let Some(pending) = state.pending_delete.take() else {
                                return;
                            };
                            let removed = match pending {
                                PendingDelete::Record(key) => usize::from(history.0.remove(key)),
                                PendingDelete::Filtered { .. } => {
                                    let filter = state.filter;
                                    let today = state.today;
                                    let offset = state.offset;
                                    history.0.remove_where(|record| {
                                        filter.matches(record, today, offset)
                                    })
                                }
                            };
                            if removed == 0 {
                                state.notice = Some(PageNotice {
                                    text: DELETE_MISSING.to_string(),
                                    failed: false,
                                });
                                dirty.0 = true;
                                return;
                            }
                            state.selected = None;
                            let write = persist_history(&history.0, &store);
                            let text = if write.is_failure() {
                                delete_write_failed(removed)
                            } else {
                                delete_done(removed)
                            };
                            state.notice = Some(PageNotice {
                                text,
                                failed: write.is_failure(),
                            });
                            dirty.0 = true;
                        },
                    );
                row.spawn(ui::button(
                    "取消",
                    13.5,
                    ui::ButtonPalette::secondary(),
                    px(100),
                ))
                .observe(
                    |_: On<PointerClick>,
                     mut state: ResMut<HistoryPageState>,
                     mut dirty: ResMut<HistoryRebuild>| {
                        state.pending_delete = None;
                        dirty.0 = true;
                    },
                );
            });
        });
}

fn spawn_trend_card(
    parent: &mut ChildSpawnerCommands<'_>,
    history: &TrainingHistory,
    filter: &HistoryFilter,
    offset: FixedOffset,
    custom: &CustomExercises,
) {
    parent.spawn(card()).with_children(|card| {
        card.spawn((
            Node {
                width: percent(100),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            },
            children![
                ui::text("按动作趋势", 20.0, theme::TEXT_PRIMARY),
                (
                    Node {
                        padding: UiRect::axes(px(10), px(4)),
                        border_radius: BorderRadius::all(px(999)),
                        ..default()
                    },
                    BackgroundColor(theme::SURFACE_ALT),
                    children![ui::text(
                        format!("最近 {TREND_WINDOW_SESSIONS} 次"),
                        12.0,
                        theme::ACCENT
                    )],
                ),
            ],
        ));
        let Some(exercise) = filter.exercise else {
            card.spawn(ui::paragraph(TREND_SELECT_HINT, 14.0, theme::TEXT_MUTED));
            return;
        };
        let spec = exercise.spec();
        let trend = history.exercise_trend_for(exercise, spec);
        if exercise.is_custom() {
            let name = custom.name_zh(exercise);
            let heading = if name == "自定义动作" {
                name
            } else {
                format!("{name} · 自定义")
            };
            card.spawn(ui::text(heading, 13.5, theme::TEXT_MUTED));
            card.spawn(ui::paragraph(
                format!(
                    "自定义动作目前以无识别伴练模式记录，暂无姿态趋势；已记录 {} 次无识别伴练，计入训练总量。",
                    trend.demo_only_sessions
                ),
                14.0,
                theme::TEXT_MUTED,
            ));
            card.spawn(ui::paragraph(TREND_WINDOW_HINT, 12.5, theme::TEXT_FAINT));
            return;
        }
        if let Some(copy) = trend_empty_copy(&trend) {
            card.spawn(ui::paragraph(copy, 14.0, theme::TEXT_MUTED));
        } else {
            card.spawn(ui::text(
                format!("{} · 姿态评估 {} 次", spec.name_zh, trend.assessed_sessions),
                13.5,
                theme::TEXT_MUTED,
            ));
            for index in 0..spec.metrics.len() {
                card.spawn(Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(6),
                    padding: UiRect::vertical(px(6)),
                    ..default()
                })
                .with_children(|row| {
                    row.spawn((
                        Node {
                            width: percent(100),
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            column_gap: px(8),
                            ..default()
                        },
                        children![
                            ui::text(
                                trend.trends.text_for(spec, index),
                                13.5,
                                theme::TEXT_PRIMARY
                            ),
                            ui::text(
                                format!("平均 {}", percent_label(trend.averages.values[index])),
                                12.5,
                                theme::ACCENT,
                            ),
                        ],
                    ));
                    spawn_sparkline(row, &trend.points, index);
                    if index == 2 {
                        let (first_phase, second_phase) = match exercise {
                            raiden_exercise::ExerciseId::BicepsCurl => ("弯举", "下放"),
                            raiden_exercise::ExerciseId::LateralRaise => ("抬臂", "下放"),
                            _ => ("下放", "起身"),
                        };
                        row.spawn(ui::text(
                            format!(
                                "平均{first_phase} {:.1} 秒 · {second_phase} {:.1} 秒",
                                trend.averages.average_phase_seconds[0],
                                trend.averages.average_phase_seconds[1]
                            ),
                            12.0,
                            theme::TEXT_FAINT,
                        ));
                    }
                });
            }
        }
        if trend.demo_only_sessions > 0 {
            card.spawn(ui::paragraph(
                format!(
                    "另有 {} 次无识别伴练记录未进入趋势。",
                    trend.demo_only_sessions
                ),
                12.5,
                theme::WARNING,
            ));
        }
        if let (Some(first), Some(last)) = (trend.points.first(), trend.points.last()) {
            card.spawn(ui::text(
                format!(
                    "{} → {} · 每个点是一次练习的等权平均",
                    format_timestamp(first.finished_at_unix_seconds, offset),
                    format_timestamp(last.finished_at_unix_seconds, offset)
                ),
                12.0,
                theme::TEXT_FAINT,
            ));
        }
        card.spawn(ui::paragraph(TREND_WINDOW_HINT, 12.5, theme::TEXT_FAINT));
    });
}

fn spawn_sparkline(
    parent: &mut ChildSpawnerCommands<'_>,
    points: &[TrendPoint],
    metric_index: usize,
) {
    parent
        .spawn(Node {
            width: percent(100),
            height: px(46),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::End,
            column_gap: px(2),
            padding: UiRect::vertical(px(2)),
            border_radius: BorderRadius::all(px(8)),
            ..default()
        })
        .with_children(|row| {
            for point in points {
                let value = point.values[metric_index].clamp(0.0, 1.0);
                row.spawn((
                    Node {
                        flex_grow: 1.0,
                        flex_basis: px(0.0),
                        height: percent(value * 100.0),
                        min_height: px(2),
                        border_radius: BorderRadius::all(px(2)),
                        ..default()
                    },
                    BackgroundColor(theme::ACCENT_DARK),
                ));
            }
        });
}

fn spawn_detail_card(
    parent: &mut ChildSpawnerCommands<'_>,
    history: &TrainingHistory,
    state: &HistoryPageState,
    custom: &CustomExercises,
) {
    parent.spawn(card()).with_children(|card| {
        card.spawn((
            Node {
                width: percent(100),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            },
            children![
                ui::text("记录详情", 20.0, theme::TEXT_PRIMARY),
                ui::text("本机", 12.0, theme::ACCENT),
            ],
        ));
        let Some(key) = state.selected else {
            card.spawn(ui::paragraph(RECORD_SELECT_HINT, 13.5, theme::TEXT_MUTED));
            return;
        };
        let Some(record) = history.find(key) else {
            card.spawn(ui::paragraph(RECORD_MISSING, 13.5, theme::TEXT_MUTED));
            return;
        };
        let detail = record_detail_for(record, custom.name_zh(record.exercise_id()));
        card.spawn((
            Node {
                width: percent(100),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: px(8),
                ..default()
            },
            children![
                ui::text(detail.exercise_name, 18.0, theme::TEXT_PRIMARY),
                badge(
                    mode_label(record.mode()),
                    if detail.has_metrics {
                        theme::ACCENT
                    } else {
                        theme::WARNING
                    },
                    theme::SURFACE_ALT,
                ),
            ],
        ));
        card.spawn(ui::text(
            format_timestamp(record.finished_at_unix_seconds(), state.offset),
            13.0,
            theme::ACCENT,
        ));
        card.spawn(ui::text(
            format!(
                "{} · 训练 {}",
                record.sets_label(),
                format_duration(record.duration_seconds())
            ),
            13.0,
            theme::TEXT_MUTED,
        ));
        if let Some(plan) = record.plan() {
            card.spawn(ui::text(
                crate::history_view::plan_label(plan),
                12.5,
                theme::TEXT_MUTED,
            ));
        }
        if let Some(note) = detail.demo_note {
            card.spawn(ui::paragraph(note, 12.5, theme::WARNING));
        }
        card.spawn(ui::divider());
        card.spawn(ui::text("逐组指标", 15.0, theme::TEXT_PRIMARY));
        for set in &detail.sets {
            card.spawn(Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(4),
                padding: UiRect::vertical(px(5)),
                ..default()
            })
            .with_children(|row| {
                row.spawn(ui::text(
                    format!(
                        "第 {} 组 · 目标 {} 次 · 完成 {} 次",
                        set.set_number, set.target_reps, set.reps
                    ),
                    12.5,
                    theme::TEXT_MUTED,
                ));
                if set.has_metrics {
                    row.spawn(ui::text(
                        set.metrics_label.clone(),
                        13.0,
                        theme::TEXT_PRIMARY,
                    ));
                    row.spawn(ui::paragraph(set.advice.clone(), 12.0, theme::TEXT_FAINT));
                }
            });
        }
        if detail.has_metrics {
            card.spawn(ui::divider());
            card.spawn(ui::text("本次练习趋势", 15.0, theme::TEXT_PRIMARY));
            for line in &detail.metric_trend_lines {
                card.spawn(ui::text(line.clone(), 12.5, theme::TEXT_MUTED));
            }
        }
        card.spawn(ui::divider());
        card.spawn(ui::paragraph(
            detail.session_advice,
            13.5,
            theme::TEXT_PRIMARY,
        ));

        card.spawn(ui::text("体感", 13.0, theme::TEXT_MUTED));
        card.spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(6),
            row_gap: px(6),
            ..default()
        })
        .with_children(|row| {
            for (feel, label) in [
                (Feel::Easy, "较轻松"),
                (Feel::Good, "刚刚好"),
                (Feel::Hard, "略吃力"),
            ] {
                row.spawn(ui::button(
                    label,
                    12.5,
                    selected_palette(record.feel() == Some(feel)),
                    px(88),
                ))
                .observe(
                    move |_: On<PointerClick>,
                          mut history: ResMut<TrainingHistoryResource>,
                          store: Res<SessionStoreResource>,
                          mut state: ResMut<HistoryPageState>,
                          mut dirty: ResMut<HistoryRebuild>| {
                        if let Some(key) = state.selected {
                            state.notice =
                                Some(apply_feel(&mut history.0, &store, key, Some(feel)));
                            dirty.0 = true;
                        }
                    },
                );
            }
            row.spawn(ui::button(
                "清除",
                12.5,
                ui::ButtonPalette::secondary(),
                px(88),
            ))
            .observe(
                |_: On<PointerClick>,
                 mut history: ResMut<TrainingHistoryResource>,
                 store: Res<SessionStoreResource>,
                 mut state: ResMut<HistoryPageState>,
                 mut dirty: ResMut<HistoryRebuild>| {
                    if let Some(key) = state.selected {
                        state.notice = Some(apply_feel(&mut history.0, &store, key, None));
                        dirty.0 = true;
                    }
                },
            );
        });

        card.spawn(ui::text("个人备注（可选）", 13.0, theme::TEXT_MUTED));
        card.spawn((
            Node {
                width: percent(100),
                min_height: px(48),
                padding: UiRect::axes(px(12), px(10)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(10)),
                ..default()
            },
            BackgroundColor(theme::SURFACE_ALT),
            BorderColor::all(theme::SURFACE_BORDER),
            TextInput,
            EditableText::new(record.note().unwrap_or("")),
            TextFont {
                font: font::ui_font(),
                font_size: FontSize::Px(14.0),
                ..default()
            },
            TextColor(theme::TEXT_PRIMARY),
            TextLayout::new(Justify::Left, LineBreak::AnyCharacter),
            HistoryNoteInput,
        ));
        card.spawn((
            ui::text(NOTE_HINT, 12.0, theme::TEXT_FAINT),
            HistoryNoteStatusText,
        ));

        card.spawn(ui::divider());
        card.spawn(ui::paragraph(RECORD_DELETE_HINT, 11.5, theme::TEXT_FAINT));
        card.spawn(ui::button(
            "删除这条记录",
            13.0,
            danger_palette(),
            percent(100),
        ))
        .observe(
            move |_: On<PointerClick>,
                  mut state: ResMut<HistoryPageState>,
                  mut dirty: ResMut<HistoryRebuild>| {
                state.pending_delete = Some(PendingDelete::Record(key));
                dirty.0 = true;
            },
        );
    });
}

fn apply_feel(
    history: &mut TrainingHistory,
    store: &SessionStoreResource,
    key: RecordKey,
    feel: Option<Feel>,
) -> PageNotice {
    let Some(mut record) = history.find(key).cloned() else {
        return PageNotice {
            text: RECORD_MISSING.to_string(),
            failed: true,
        };
    };
    record.set_feel(feel);
    if !history.replace(record) {
        return PageNotice {
            text: EDIT_RECORD_MISSING.to_string(),
            failed: true,
        };
    }
    let write = persist_history(history, store);
    PageNotice {
        text: if write.is_failure() {
            FEEL_WRITE_FAILED.to_string()
        } else {
            FEEL_SAVED.to_string()
        },
        failed: write.is_failure(),
    }
}

fn poll_export(
    mut dialog: ResMut<HistoryExportDialog>,
    mut state: ResMut<HistoryPageState>,
    mut dirty: ResMut<HistoryRebuild>,
) {
    let ExportPoll::Finished(result) = dialog.poll() else {
        return;
    };
    let notice = match result {
        crate::history_export::ExportDialogResult::Saved(path) => PageNotice {
            text: format!("{EXPORT_SAVED_PREFIX} {}", path.display()),
            failed: false,
        },
        crate::history_export::ExportDialogResult::Cancelled => PageNotice {
            text: EXPORT_CANCELLED.to_string(),
            failed: false,
        },
        crate::history_export::ExportDialogResult::Failed(message) => PageNotice {
            text: format!("{EXPORT_FAILED_PREFIX}{message}"),
            failed: true,
        },
    };
    state.notice = Some(notice);
    dirty.0 = true;
}

/// Persists the note after a short idle pause instead of on every keystroke,
/// exactly like the summary page, so the input keeps focus while typing.
fn save_note(
    time: Res<Time>,
    mut history: ResMut<TrainingHistoryResource>,
    store: Res<SessionStoreResource>,
    state: Res<HistoryPageState>,
    mut status: ResMut<HistoryNoteStatus>,
    input: Query<&EditableText, With<HistoryNoteInput>>,
    mut pending: Local<(String, f32)>,
) {
    let Ok(editable) = input.single() else {
        pending.1 = 0.0;
        return;
    };
    let Some(key) = state.selected else {
        return;
    };
    let Some(record) = history.0.find(key).cloned() else {
        return;
    };
    let text = editable.value().to_string();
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
    let mut edited = record;
    edited.set_note(Some(text));
    let replaced = history.0.replace(edited);
    let write = persist_history(&history.0, &store);
    status.text = Some(if !replaced {
        EDIT_RECORD_MISSING.to_string()
    } else if write.is_failure() {
        NOTE_WRITE_FAILED.to_string()
    } else {
        NOTE_SAVED.to_string()
    });
    status.failed = !replaced || write.is_failure();
    pending.1 = 0.0;
}

fn sync_note_status(
    status: Res<HistoryNoteStatus>,
    mut texts: Query<(&mut Text, &mut TextColor), With<HistoryNoteStatusText>>,
) {
    let message = status.text.as_deref().unwrap_or(NOTE_HINT);
    let color = if status.failed {
        theme::DANGER
    } else {
        theme::TEXT_FAINT
    };
    for (mut text, mut text_color) in &mut texts {
        if text.as_str() != message {
            **text = message.to_string();
        }
        text_color.0 = color;
    }
}

fn danger_palette() -> ui::ButtonPalette {
    ui::ButtonPalette {
        normal: theme::SURFACE_ALT,
        hovered: Color::srgb(0.180, 0.110, 0.110),
        pressed: theme::SURFACE_BORDER,
        border: theme::DANGER,
        text: theme::DANGER,
    }
}

fn header(filter: &HistoryFilter, custom: &CustomExercises) -> impl Bundle {
    let label = filter_label_with(filter, |exercise| custom.name_zh(exercise));
    (
        Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::End,
            ..default()
        },
        children![
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(4),
                    ..default()
                },
                children![
                    ui::text("RAIDEN HEALTH", 13.0, theme::ACCENT),
                    ui::text("历史回顾", 32.0, theme::TEXT_PRIMARY),
                    ui::text(
                        format!("当前范围：{label} · 按自己的节奏回看每一次练习。"),
                        15.0,
                        theme::TEXT_MUTED,
                    ),
                ],
            ),
            (
                Node {
                    padding: UiRect::axes(px(12), px(6)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(999)),
                    ..default()
                },
                BackgroundColor(theme::SURFACE),
                BorderColor::all(theme::SURFACE_BORDER),
                children![ui::text("100% 离线", 13.0, theme::ACCENT)],
            ),
        ],
    )
}

fn card() -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(14),
            padding: UiRect::all(px(22)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(18)),
            ..default()
        },
        BackgroundColor(theme::SURFACE),
        BorderColor::all(theme::SURFACE_BORDER),
    )
}

fn chip_row() -> impl Bundle {
    Node {
        width: percent(100),
        flex_direction: FlexDirection::Row,
        flex_wrap: FlexWrap::Wrap,
        column_gap: px(8),
        row_gap: px(8),
        ..default()
    }
}

fn selected_palette(selected: bool) -> ui::ButtonPalette {
    if selected {
        ui::ButtonPalette::primary()
    } else {
        ui::ButtonPalette::secondary()
    }
}

fn clear_scope(state: &mut HistoryPageState) {
    state.page = 0;
    state.selected = None;
    state.pending_delete = None;
}

fn spawn_filter_bar(
    parent: &mut ChildSpawnerCommands<'_>,
    filter: &HistoryFilter,
    filtered_count: usize,
    history: &TrainingHistory,
    custom: &CustomExercises,
) {
    parent.spawn(card()).with_children(|card| {
        card.spawn((
            Node {
                width: percent(100),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            },
            children![
                ui::text("筛选", 20.0, theme::TEXT_PRIMARY),
                ui::text("默认看近 30 天，可随时切到全部", 12.5, theme::TEXT_FAINT),
            ],
        ));

        card.spawn(ui::text("时间范围", 13.0, theme::TEXT_MUTED));
        card.spawn(chip_row()).with_children(|row| {
            for range in TimeRange::ALL {
                let selected = filter.day.is_none() && filter.range == range;
                row.spawn((
                    ui::button(range.label_zh(), 14.0, selected_palette(selected), px(112)),
                    RangeButton,
                ))
                .observe(
                    move |_: On<PointerClick>,
                          mut state: ResMut<HistoryPageState>,
                          mut dirty: ResMut<HistoryRebuild>| {
                        state.filter.select_range(range);
                        clear_scope(&mut state);
                        dirty.0 = true;
                    },
                );
            }
        });

        card.spawn(ui::text("动作", 13.0, theme::TEXT_MUTED));
        card.spawn(chip_row()).with_children(|row| {
            row.spawn((
                ui::button(
                    "全部动作",
                    13.0,
                    selected_palette(filter.exercise.is_none()),
                    px(116),
                ),
                ExerciseButton,
            ))
            .observe(
                |_: On<PointerClick>,
                 mut state: ResMut<HistoryPageState>,
                 mut dirty: ResMut<HistoryRebuild>| {
                    state.filter.select_exercise(None);
                    clear_scope(&mut state);
                    dirty.0 = true;
                },
            );
            let mut exercise_ids: Vec<ExerciseId> = ExerciseId::ALL.to_vec();
            for record in history.records() {
                let id = record.exercise_id();
                if id.is_custom() && !exercise_ids.contains(&id) {
                    exercise_ids.push(id);
                }
            }
            for loaded in custom.list() {
                let id = loaded.metadata.id;
                if !exercise_ids.contains(&id) {
                    exercise_ids.push(id);
                }
            }
            for exercise in exercise_ids {
                let selected = filter.exercise == Some(exercise);
                row.spawn((
                    ui::button(
                        custom.name_zh(exercise),
                        13.0,
                        selected_palette(selected),
                        px(158),
                    ),
                    ExerciseButton,
                ))
                .observe(
                    move |_: On<PointerClick>,
                          mut state: ResMut<HistoryPageState>,
                          mut dirty: ResMut<HistoryRebuild>| {
                        state.filter.select_exercise(Some(exercise));
                        clear_scope(&mut state);
                        dirty.0 = true;
                    },
                );
            }
        });

        if let Some(day) = filter.day {
            card.spawn((
                Node {
                    width: percent(100),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    padding: UiRect::axes(px(12), px(8)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(10)),
                    ..default()
                },
                BackgroundColor(theme::SURFACE_ALT),
                BorderColor::all(theme::ACCENT_DARK),
                children![
                    ui::text(
                        format!("只看 {} 当天的训练", day.format("%Y-%m-%d")),
                        13.5,
                        theme::ACCENT,
                    ),
                    (
                        ui::button(
                            "取消当天筛选",
                            12.5,
                            ui::ButtonPalette::secondary(),
                            px(120)
                        ),
                        ClearDayButton,
                    ),
                ],
            ))
            .observe(
                |_: On<PointerClick>,
                 mut state: ResMut<HistoryPageState>,
                 mut dirty: ResMut<HistoryRebuild>| {
                    state.filter.day = None;
                    clear_scope(&mut state);
                    dirty.0 = true;
                },
            );
        }

        card.spawn(ui::divider());
        card.spawn((
            Node {
                width: percent(100),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                column_gap: px(10),
                row_gap: px(8),
                ..default()
            },
            children![ui::text(
                format!("当前筛选 {filtered_count} 条记录"),
                14.0,
                theme::TEXT_MUTED,
            )],
        ));
        card.spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(8),
            row_gap: px(8),
            ..default()
        })
        .with_children(|row| {
            for format in ExportFormat::ALL {
                let mut button = row.spawn((ui::button(
                    format.label_zh(),
                    13.0,
                    ui::ButtonPalette::secondary(),
                    px(120),
                ),));
                if filtered_count == 0 {
                    button.insert(InteractionDisabled);
                }
                button.observe(
                    move |_: On<PointerClick>,
                          page: Res<HistoryPageState>,
                          history: Res<TrainingHistoryResource>,
                          custom: Res<CustomExercises>,
                          mut dialog: ResMut<HistoryExportDialog>| {
                        let filtered =
                            filtered_records(&history.0, &page.filter, page.today, page.offset);
                        if filtered.is_empty() {
                            return;
                        }
                        let names: BTreeMap<ExerciseId, String> = custom
                            .list()
                            .iter()
                            .map(|loaded| (loaded.metadata.id, loaded.metadata.name_zh.clone()))
                            .collect();
                        let contents = export_contents_with_names(
                            format,
                            &filtered,
                            page.offset,
                            now_unix_seconds(),
                            &names,
                        );
                        let name = default_file_name(format, page.today, &page.filter);
                        dialog.open(format, name, contents);
                    },
                );
            }
            let mut delete =
                row.spawn((ui::button("删除当前筛选", 13.0, danger_palette(), px(140)),));
            if filtered_count == 0 {
                delete.insert(InteractionDisabled);
            }
            delete.observe(
                |_: On<PointerClick>,
                 history: Res<TrainingHistoryResource>,
                 mut state: ResMut<HistoryPageState>,
                 mut dirty: ResMut<HistoryRebuild>| {
                    let count =
                        filtered_records(&history.0, &state.filter, state.today, state.offset)
                            .len();
                    if count == 0 {
                        return;
                    }
                    state.pending_delete = Some(PendingDelete::Filtered { count });
                    dirty.0 = true;
                },
            );
        });
        card.spawn(ui::paragraph(EXPORT_HINT, 12.5, theme::TEXT_FAINT));
    });
}

fn spawn_summary_card(
    parent: &mut ChildSpawnerCommands<'_>,
    stats: &SummaryStats,
    filter: &HistoryFilter,
    custom: &CustomExercises,
) {
    let filter_label = filter_label_with(filter, |exercise| custom.name_zh(exercise));
    parent.spawn(card()).with_children(|card| {
        card.spawn((
            Node {
                width: percent(100),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::End,
                ..default()
            },
            children![
                ui::text("汇总统计", 20.0, theme::TEXT_PRIMARY),
                ui::text(filter_label, 13.0, theme::ACCENT),
            ],
        ));

        card.spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(18),
            row_gap: px(12),
            ..default()
        })
        .with_children(|row| {
            row.spawn(stat_block(stats.sessions.to_string(), "训练会话"));
            row.spawn(stat_block(stats.completed_sets.to_string(), "累计训练组数"));
            row.spawn(stat_block(stats.effective_reps.to_string(), "累计有效次数"));
            row.spawn(stat_block(stats.duration_label(), "累计训练时长"));
            row.spawn(stat_block(stats.completion_rate_label(), "组完成率"));
        });

        card.spawn((ui::paragraph(COMPLETION_HINT, 12.5, theme::TEXT_FAINT),));
        card.spawn(ui::paragraph(DEMO_ONLY_NOTE, 12.5, theme::TEXT_FAINT));
    });
}

fn stat_block(value: String, label: &'static str) -> impl Bundle {
    (
        Node {
            flex_grow: 1.0,
            flex_basis: px(140.0),
            min_width: px(140),
            flex_direction: FlexDirection::Column,
            row_gap: px(2),
            ..default()
        },
        children![
            ui::text(value, 26.0, theme::ACCENT),
            ui::text(label, 12.5, theme::TEXT_FAINT),
        ],
    )
}

fn spawn_plan_progress_card(parent: &mut ChildSpawnerCommands<'_>, progress: &[PlanDayProgress]) {
    parent.spawn(card()).with_children(|card| {
        card.spawn((
            Node {
                width: percent(100),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            },
            children![
                ui::text("计划训练日进度", 20.0, theme::TEXT_PRIMARY),
                (
                    Node {
                        padding: UiRect::axes(px(10), px(4)),
                        border_radius: BorderRadius::all(px(999)),
                        ..default()
                    },
                    BackgroundColor(theme::SURFACE_ALT),
                    children![ui::text("独立于时间筛选", 12.0, theme::ACCENT)],
                ),
            ],
        ));
        card.spawn(ui::paragraph(PLAN_PROGRESS_HINT, 12.5, theme::TEXT_FAINT));

        if progress.is_empty() {
            card.spawn(ui::paragraph(
                "还没有带计划快照的记录；从运动计划开始训练后，这里会汇总已经完成的训练日。",
                14.0,
                theme::TEXT_MUTED,
            ));
            return;
        }

        for entry in progress {
            card.spawn(Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(6),
                padding: UiRect::vertical(px(6)),
                ..default()
            })
            .with_children(|row| {
                row.spawn((
                    Node {
                        width: percent(100),
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    children![
                        ui::text(entry.plan_name.clone(), 16.0, theme::TEXT_PRIMARY),
                        ui::text(entry.label_zh(), 15.0, theme::ACCENT),
                    ],
                ));
                if let Some(ratio) = entry.ratio() {
                    row.spawn((
                        Node {
                            width: percent(100),
                            height: px(6),
                            border_radius: BorderRadius::all(px(999)),
                            ..default()
                        },
                        BackgroundColor(theme::SURFACE_ALT),
                    ))
                    .with_children(|track| {
                        track.spawn((
                            Node {
                                width: percent(ratio * 100.0),
                                height: px(6),
                                border_radius: BorderRadius::all(px(999)),
                                ..default()
                            },
                            BackgroundColor(theme::ACCENT),
                        ));
                    });
                }
            });
        }
    });
}

fn spawn_calendar_card(
    parent: &mut ChildSpawnerCommands<'_>,
    calendar: &MonthCalendar,
    filter: &HistoryFilter,
) {
    parent.spawn(card()).with_children(|card| {
        card.spawn(Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(8),
            ..default()
        })
        .with_children(|row| {
            row.spawn(ui::text("训练月历", 20.0, theme::TEXT_PRIMARY));
            row.spawn(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: px(8),
                ..default()
            })
            .with_children(|nav| {
                nav.spawn((
                    ui::stepper_button("‹", ui::ButtonPalette::secondary()),
                    MonthPrev,
                    observe(
                        |_: On<PointerClick>,
                         mut state: ResMut<HistoryPageState>,
                         mut dirty: ResMut<HistoryRebuild>| {
                            state.month = state.month.shift(-1);
                            state.filter.day = None;
                            state.selected = None;
                            state.pending_delete = None;
                            dirty.0 = true;
                        },
                    ),
                ));
                nav.spawn((
                    Node {
                        min_width: px(128),
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    children![ui::text(
                        calendar.month.label_zh(),
                        15.0,
                        theme::TEXT_PRIMARY
                    )],
                ));
                nav.spawn((
                    ui::stepper_button("›", ui::ButtonPalette::secondary()),
                    MonthNext,
                    observe(
                        |_: On<PointerClick>,
                         mut state: ResMut<HistoryPageState>,
                         mut dirty: ResMut<HistoryRebuild>| {
                            state.month = state.month.shift(1);
                            state.filter.day = None;
                            state.selected = None;
                            state.pending_delete = None;
                            dirty.0 = true;
                        },
                    ),
                ));
            });
        });
        card.spawn(ui::paragraph(
            format!(
                "{} 本月共 {} 次训练。",
                CALENDAR_HINT,
                calendar.total_sessions()
            ),
            12.5,
            theme::TEXT_FAINT,
        ));

        card.spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            column_gap: px(4),
            ..default()
        })
        .with_children(|row| {
            for label in ["一", "二", "三", "四", "五", "六", "日"] {
                row.spawn((
                    Node {
                        flex_grow: 1.0,
                        flex_basis: px(0.0),
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    children![ui::text(label, 12.0, theme::TEXT_FAINT)],
                ));
            }
        });

        let leading = usize::try_from(calendar.month.leading_blanks()).unwrap_or(0);
        let mut cells: Vec<Option<CalendarDay>> = vec![None; leading];
        cells.extend(calendar.days.iter().copied().map(Some));
        while !cells.len().is_multiple_of(7) {
            cells.push(None);
        }
        for week in cells.chunks(7) {
            card.spawn(Node {
                width: percent(100),
                flex_direction: FlexDirection::Row,
                column_gap: px(4),
                row_gap: px(4),
                ..default()
            })
            .with_children(|row| {
                for cell in week {
                    match cell {
                        Some(day) => {
                            let day = *day;
                            let selected = filter.day == Some(day.date);
                            row.spawn(day_cell(day, selected)).observe(
                                move |_: On<PointerClick>,
                                      mut state: ResMut<HistoryPageState>,
                                      mut dirty: ResMut<HistoryRebuild>| {
                                    state.filter.toggle_day(day.date);
                                    state.page = 0;
                                    state.selected = None;
                                    state.pending_delete = None;
                                    dirty.0 = true;
                                },
                            );
                        }
                        None => {
                            row.spawn(Node {
                                flex_grow: 1.0,
                                flex_basis: px(0.0),
                                height: px(54),
                                ..default()
                            });
                        }
                    }
                }
            });
        }
    });
}

fn day_cell(day: CalendarDay, selected: bool) -> impl Bundle {
    let text_color = if selected {
        theme::BUTTON_TEXT_DARK
    } else {
        theme::TEXT_PRIMARY
    };
    (
        Button,
        Pickable::default(),
        Hovered::default(),
        selected_palette(selected),
        Node {
            flex_grow: 1.0,
            flex_basis: px(0.0),
            height: px(54),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            row_gap: px(3),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(10)),
            ..default()
        },
        BackgroundColor(if selected {
            theme::ACCENT
        } else {
            theme::SURFACE_ALT
        }),
        BorderColor::all(if selected {
            theme::ACCENT
        } else {
            theme::SURFACE_BORDER
        }),
        DayButton,
        children![
            ui::text(day.date.day().to_string(), 13.0, text_color),
            (
                Node {
                    width: px(6),
                    height: px(6),
                    border_radius: BorderRadius::all(px(999)),
                    ..default()
                },
                BackgroundColor(intensity_color(day.level, selected)),
            ),
        ],
    )
}

fn intensity_color(level: u8, selected: bool) -> Color {
    if selected {
        return theme::BUTTON_TEXT_DARK;
    }
    match level {
        INTENSITY_NONE => theme::SURFACE_BORDER,
        INTENSITY_LIGHT => Color::srgb(0.204, 0.365, 0.302),
        INTENSITY_MEDIUM => theme::ACCENT_DARK,
        INTENSITY_STRONG => theme::ACCENT,
        _ => theme::ACCENT,
    }
}

fn spawn_timeline_card(
    parent: &mut ChildSpawnerCommands<'_>,
    page: &RecordPage<'_>,
    offset: FixedOffset,
    history_empty: bool,
    selected: Option<RecordKey>,
    expanded: &BTreeSet<u64>,
    custom: &CustomExercises,
) {
    parent.spawn(card()).with_children(|card| {
        card.spawn((
            Node {
                width: percent(100),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            },
            children![
                ui::text("训练会话", 20.0, theme::TEXT_PRIMARY),
                (
                    Node {
                        padding: UiRect::axes(px(10), px(4)),
                        border_radius: BorderRadius::all(px(999)),
                        ..default()
                    },
                    BackgroundColor(theme::SURFACE_ALT),
                    children![ui::text(
                        format!("共 {} 次训练", page.total_groups),
                        12.0,
                        theme::ACCENT
                    )],
                ),
            ],
        ));

        if page.groups().is_empty() {
            card.spawn(ui::paragraph(
                if history_empty {
                    EMPTY_HISTORY_COPY
                } else {
                    EMPTY_FILTER_COPY
                },
                15.0,
                theme::TEXT_MUTED,
            ));
            return;
        }

        for group in page.groups() {
            spawn_group_card(
                card,
                group,
                offset,
                selected,
                expanded.contains(&group.session_group),
                custom,
            );
        }

        card.spawn(ui::divider());
        card.spawn(Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(12),
            ..default()
        })
        .with_children(|row| {
            row.spawn(ui::text(
                format!(
                    "第 {} / {} 页 · 本页 {} 条 · 每页最多 {} 次训练",
                    page.page + 1,
                    page.page_count,
                    page.rendered_records(),
                    PAGE_SESSION_GROUPS
                ),
                12.5,
                theme::TEXT_FAINT,
            ));
            row.spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: px(8),
                ..default()
            })
            .with_children(|buttons| {
                let mut previous = buttons.spawn((
                    ui::button("上一页", 13.0, ui::ButtonPalette::secondary(), px(104)),
                    PagePrev,
                    observe(
                        |_: On<PointerClick>,
                         mut state: ResMut<HistoryPageState>,
                         mut dirty: ResMut<HistoryRebuild>| {
                            if state.page > 0 {
                                state.page -= 1;
                                dirty.0 = true;
                            }
                        },
                    ),
                ));
                if !page.has_previous() {
                    previous.insert(InteractionDisabled);
                }
                let mut next = buttons.spawn((
                    ui::button("下一页", 13.0, ui::ButtonPalette::secondary(), px(104)),
                    PageNext,
                    observe(
                        |_: On<PointerClick>,
                         mut state: ResMut<HistoryPageState>,
                         mut dirty: ResMut<HistoryRebuild>| {
                            state.page = state.page.saturating_add(1);
                            dirty.0 = true;
                        },
                    ),
                ));
                if !page.has_next() {
                    next.insert(InteractionDisabled);
                }
            });
        });
    });
}

fn spawn_group_card(
    parent: &mut ChildSpawnerCommands<'_>,
    group: &SessionGroupView<'_>,
    offset: FixedOffset,
    selected: Option<RecordKey>,
    expanded: bool,
    custom: &CustomExercises,
) {
    let session_group = group.session_group;
    // Only a multi-exercise day folds: a single record is shown at once and
    // has no toggle.
    let foldable = group.records.len() > 1;
    let expanded = !foldable || expanded;
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(8),
                padding: UiRect::all(px(16)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(14)),
                ..default()
            },
            BackgroundColor(theme::SURFACE_ALT),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|card| {
            card.spawn((
                Node {
                    width: percent(100),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: px(8),
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: px(6),
                    ..default()
                },
                children![
                    ui::text(
                        format_timestamp(group.finished_at_unix_seconds, offset),
                        15.0,
                        theme::ACCENT,
                    ),
                    match group.plan_label() {
                        Some(label) => badge(label, theme::ACCENT, theme::SURFACE_ALT),
                        None => badge(
                            "快速单动作".to_string(),
                            theme::TEXT_MUTED,
                            theme::SURFACE_ALT,
                        ),
                    },
                ],
            ));
            // Folded by default: one training day reads as one session, and
            // the count above ("共 N 次训练") already counts it once.
            if foldable {
                card.spawn(Node {
                    width: percent(100),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: px(10),
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: px(6),
                    ..default()
                })
                .with_children(|row| {
                    row.spawn(ui::text(group.folded_label(), 13.5, theme::TEXT_MUTED));
                    let toggle = if expanded {
                        ui::button("收起", 12.0, ui::ButtonPalette::secondary(), px(80))
                    } else {
                        ui::button("展开", 12.0, ui::ButtonPalette::secondary(), px(80))
                    };
                    row.spawn(toggle).observe(
                        move |_: On<PointerClick>,
                              mut state: ResMut<HistoryPageState>,
                              mut dirty: ResMut<HistoryRebuild>| {
                            if !state.expanded.remove(&session_group) {
                                state.expanded.insert(session_group);
                            }
                            dirty.0 = true;
                        },
                    );
                });
            }

            if !expanded {
                return;
            }
            for record in &group.records {
                card.spawn(ui::divider());
                card.spawn(Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(5),
                    ..default()
                })
                .with_children(|line| {
                    line.spawn((
                        Node {
                            width: percent(100),
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            column_gap: px(10),
                            ..default()
                        },
                        children![
                            ui::text(
                                custom.name_zh(record.exercise_id()),
                                17.0,
                                theme::TEXT_PRIMARY,
                            ),
                            ui::text(
                                SessionGroupView::record_sets_label(record),
                                13.5,
                                theme::TEXT_MUTED,
                            ),
                        ],
                    ));
                    line.spawn(Node {
                        width: percent(100),
                        flex_direction: FlexDirection::Row,
                        column_gap: px(6),
                        row_gap: px(6),
                        flex_wrap: FlexWrap::Wrap,
                        ..default()
                    })
                    .with_children(|tags| {
                        tags.spawn(badge(
                            feel_label(record.feel()),
                            theme::TEXT_MUTED,
                            theme::SURFACE,
                        ));
                        let mode_color = if record.mode() == raiden_history::RecordMode::Assessed {
                            theme::ACCENT
                        } else {
                            theme::WARNING
                        };
                        tags.spawn(badge(mode_label(record.mode()), mode_color, theme::SURFACE));
                        tags.spawn(badge(
                            format!("训练 {}", duration_label(record.duration_seconds())),
                            theme::TEXT_FAINT,
                            theme::SURFACE,
                        ));
                    });
                    let key = record.key();
                    let is_selected = selected == Some(key);
                    line.spawn(Node {
                        width: percent(100),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: px(8),
                        flex_wrap: FlexWrap::Wrap,
                        row_gap: px(6),
                        ..default()
                    })
                    .with_children(|actions| {
                        actions
                            .spawn(ui::button(
                                "查看详情",
                                12.0,
                                selected_palette(is_selected),
                                px(96),
                            ))
                            .observe(
                                move |_: On<PointerClick>,
                                      mut state: ResMut<HistoryPageState>,
                                      mut dirty: ResMut<HistoryRebuild>| {
                                    state.selected = Some(key);
                                    state.pending_delete = None;
                                    dirty.0 = true;
                                },
                            );
                        actions
                            .spawn(ui::button("删除", 12.0, danger_palette(), px(72)))
                            .observe(
                                move |_: On<PointerClick>,
                                      mut state: ResMut<HistoryPageState>,
                                      mut dirty: ResMut<HistoryRebuild>| {
                                    state.pending_delete = Some(PendingDelete::Record(key));
                                    state.notice = None;
                                    dirty.0 = true;
                                },
                            );
                    });
                });
            }
        });
}

fn duration_label(seconds: i64) -> String {
    format_duration(seconds)
}

fn badge(label: impl Into<String>, color: Color, background: Color) -> impl Bundle {
    (
        Node {
            align_self: AlignSelf::FlexStart,
            padding: UiRect::axes(px(9), px(3)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(999)),
            ..default()
        },
        BackgroundColor(background),
        BorderColor::all(theme::SURFACE_BORDER),
        children![ui::text(label, 12.0, color)],
    )
}

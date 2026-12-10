//! History review page: time/exercise filters, the five-stat summary board,
//! independent plan-day progress, the month calendar and the paged timeline.
//!
//! All values come from the pure [`crate::history_view`] module; this file only
//! renders them and turns clicks into filter changes. The page rebuilds its
//! tree after a filter/month/page change instead of diffing dozens of nodes,
//! which keeps the interaction code small and the rendered timeline bounded:
//! at most [`PAGE_SESSION_GROUPS`](crate::history_view::PAGE_SESSION_GROUPS)
//! training-day cards, no matter how long the local history is.

use std::collections::BTreeMap;

use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::picking::events::PointerClick;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::{Button, observe};
use chrono::{Datelike, FixedOffset, NaiveDate};
use raiden_exercise::ExerciseId;
use raiden_history::TrainingHistory;
use raiden_store::SessionStore;

use crate::history::TrainingHistoryResource;
use crate::history_view::{
    CALENDAR_HINT, COMPLETION_HINT, CalendarDay, DEMO_ONLY_NOTE, EMPTY_FILTER_COPY,
    EMPTY_HISTORY_COPY, HistoryFilter, INTENSITY_LIGHT, INTENSITY_MEDIUM, INTENSITY_NONE,
    INTENSITY_STRONG, MonthCalendar, PAGE_SESSION_GROUPS, PLAN_PROGRESS_HINT, PlanDayProgress,
    RecordPage, SessionGroupView, SummaryStats, TimeRange, YearMonth, feel_label, filtered_records,
    format_duration, format_timestamp, mode_label, month_calendar, page_records, plan_day_progress,
    summarize,
};
use crate::home_data;
use crate::screens::{NavSection, Screen, shell};
use crate::session::{AppSession, SessionStoreResource};
use crate::{theme, ui};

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

/// Filter/month/page state of the history page.
#[derive(Resource, Debug)]
struct HistoryPageState {
    today: NaiveDate,
    offset: FixedOffset,
    filter: HistoryFilter,
    month: YearMonth,
    page: usize,
    /// Training-day counts of the plans still present in `plans.json`.
    plan_day_totals: BTreeMap<String, usize>,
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
        }
    }
}

/// Set by a click handler; the next update rebuilds the page tree once.
#[derive(Resource, Default)]
struct HistoryRebuild(bool);

pub fn plugin(app: &mut App) {
    app.init_resource::<HistoryPageState>()
        .init_resource::<HistoryRebuild>()
        .add_systems(OnEnter(Screen::History), setup)
        .add_systems(Update, rebuild_if_dirty.run_if(in_state(Screen::History)));
}

fn setup(
    mut commands: Commands,
    session: Res<AppSession>,
    history: Res<TrainingHistoryResource>,
    store: Res<SessionStoreResource>,
    mut state: ResMut<HistoryPageState>,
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
    };
    dirty.0 = false;
    spawn_history_page(&mut commands, &history.0, &state);
    info!(
        "历史回顾已就绪：{} 条本机记录，当前筛选 {}。",
        history.0.len(),
        state.filter.label_zh()
    );
}

fn rebuild_if_dirty(
    mut commands: Commands,
    state: Res<HistoryPageState>,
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
    spawn_history_page(&mut commands, &history.0, &state);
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
) {
    let filtered = filtered_records(history, &state.filter, state.today, state.offset);
    let stats = summarize(&filtered);
    let progress = plan_day_progress(history, &state.plan_day_totals);
    let calendar = month_calendar(history, state.month, state.filter.exercise, state.offset);
    let page = page_records(&filtered, state.page, PAGE_SESSION_GROUPS);
    let history_empty = history.is_empty();

    let root = shell::spawn_page(commands, NavSection::History, Screen::History, |content| {
        content.spawn(header(&state.filter));
        spawn_filter_bar(content, &state.filter);
        spawn_summary_card(content, &stats, &state.filter);
        spawn_plan_progress_card(content, &progress);
        spawn_calendar_card(content, &calendar, &state.filter);
        spawn_timeline_card(content, &page, state.offset, history_empty);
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

fn header(filter: &HistoryFilter) -> impl Bundle {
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
                        format!(
                            "当前范围：{} · 按自己的节奏回看每一次练习。",
                            filter.label_zh()
                        ),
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

fn spawn_filter_bar(parent: &mut ChildSpawnerCommands<'_>, filter: &HistoryFilter) {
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
                        state.page = 0;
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
                    state.page = 0;
                    dirty.0 = true;
                },
            );
            for exercise in ExerciseId::ALL {
                let selected = filter.exercise == Some(exercise);
                row.spawn((
                    ui::button(
                        exercise.spec().name_zh,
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
                        state.page = 0;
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
                    state.page = 0;
                    dirty.0 = true;
                },
            );
        }
    });
}

fn spawn_summary_card(
    parent: &mut ChildSpawnerCommands<'_>,
    stats: &SummaryStats,
    filter: &HistoryFilter,
) {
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
                ui::text(filter.label_zh(), 13.0, theme::ACCENT),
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
            spawn_group_card(card, group, offset);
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
) {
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
                                record.exercise_id().spec().name_zh,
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

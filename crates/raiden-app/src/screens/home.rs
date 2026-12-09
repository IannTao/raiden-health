use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::ui_widgets::observe;

use crate::history::{TrainingHistoryResource, format_record_line};
use crate::screens::Screen;
use crate::session::{AppSession, SaveStatus, SessionStoreResource, persist};
use crate::voice;
use crate::{theme, ui};
use raiden_domain::{DEFAULT_SETS, Exercise, REST_SECONDS_STEP};
use raiden_history::{HISTORY_CAPACITY, TrainingHistory, history_entry_line};

#[derive(Component)]
struct HomeSummaryText;

#[derive(Component)]
struct HomeRepsValueText;

#[derive(Component)]
struct HomeRestValueText;

#[derive(Component)]
struct HomeSaveStatusText;

#[derive(Component)]
struct HomeHistoryDetails;

#[derive(Component)]
struct HomeHistoryToggleLabel;

/// Whether the recent-record list on the home screen is expanded.
#[derive(Resource, Debug, Default)]
struct HomeHistoryExpanded(bool);

pub fn plugin(app: &mut App) {
    app.init_resource::<HomeHistoryExpanded>()
        .add_systems(OnEnter(Screen::Home), setup)
        .add_systems(
            Update,
            (
                sync_summary,
                sync_reps,
                sync_rest,
                sync_save_status,
                sync_history_expanded,
            ),
        );
}

fn setup(
    mut commands: Commands,
    session: Res<AppSession>,
    save_status: Res<SaveStatus>,
    history: Res<TrainingHistoryResource>,
    mut expanded: ResMut<HomeHistoryExpanded>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if !session.can_start_workout() {
        next_screen.set(Screen::SafetyGate);
        return;
    }

    *expanded = HomeHistoryExpanded(false);
    let preferences = session.preferences();
    let records = &history.0;

    commands
        .spawn((
            ui::scrollable_screen_root(),
            BackgroundColor(theme::BACKGROUND),
            DespawnOnExit(Screen::Home),
        ))
        .with_children(|root| {
            root.spawn(Node {
                width: percent(100),
                max_width: px(1040),
                flex_direction: FlexDirection::Column,
                row_gap: px(20),
                ..default()
            })
            .with_children(|page| {
                page.spawn(header());

                page.spawn(Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    column_gap: px(20),
                    align_items: AlignItems::Stretch,
                    ..default()
                })
                .with_children(|row| {
                    spawn_exercise_card(row, preferences.target_reps(), preferences.rest_seconds());
                    spawn_settings_card(
                        row,
                        preferences.target_reps(),
                        preferences.rest_seconds(),
                        *save_status,
                    );
                });

                spawn_history_card(page, records, expanded.0);

                page.spawn((
                    ui::text(
                        "无账号 · 无云端 · 无外网请求 · 所有数据仅保存在本机",
                        13.0,
                        theme::TEXT_FAINT,
                    ),
                    TextLayout::justify(Justify::Center),
                    Node {
                        width: percent(100),
                        ..default()
                    },
                ));
            });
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
                    row_gap: px(4),
                    ..default()
                },
                children![
                    ui::text("RAIDEN HEALTH", 13.0, theme::ACCENT),
                    ui::text(Exercise::CURRENT.display_name(), 34.0, theme::TEXT_PRIMARY,),
                    ui::text("首个动作 · 下肢力量与稳定性", 16.0, theme::TEXT_MUTED),
                ],
            ),
            (
                Node {
                    align_items: AlignItems::Center,
                    column_gap: px(10),
                    ..default()
                },
                children![
                    voice::mute_button(),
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
            ),
        ],
    )
}

fn spawn_exercise_card(parent: &mut ChildSpawnerCommands<'_>, target_reps: u8, rest_seconds: u16) {
    parent
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_direction: FlexDirection::Column,
                row_gap: px(16),
                padding: UiRect::all(px(26)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|card| {
            card.spawn((
                Node {
                    align_self: AlignSelf::FlexStart,
                    padding: UiRect::axes(px(10), px(4)),
                    border_radius: BorderRadius::all(px(999)),
                    ..default()
                },
                BackgroundColor(theme::SURFACE_ALT),
                children![ui::text("动作 01", 12.0, theme::ACCENT)],
            ));
            card.spawn(ui::text(
                Exercise::CURRENT.display_name(),
                27.0,
                theme::TEXT_PRIMARY,
            ));
            card.spawn(ui::paragraph(
                Exercise::CURRENT.short_description(),
                16.0,
                theme::TEXT_MUTED,
            ));
            card.spawn((
                ui::text(
                    summary_text(target_reps, rest_seconds),
                    15.0,
                    theme::TEXT_MUTED,
                ),
                HomeSummaryText,
            ));
            card.spawn((
                Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(8),
                    padding: UiRect::all(px(16)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(12)),
                    ..default()
                },
                BackgroundColor(theme::WARNING_SURFACE),
                BorderColor::all(Color::srgb(0.29, 0.23, 0.13)),
                children![
                    ui::text("安全提醒", 14.0, theme::WARNING),
                    ui::paragraph(
                        "训练中若感到疼痛、眩晕、胸闷或呼吸异常，请立即停止。\
                         孕期，或有膝、髋、腰伤及疼痛不适的人群请勿使用；\
                         本应用不构成医疗建议。",
                        15.0,
                        theme::TEXT_MUTED,
                    ),
                ],
            ));
            card.spawn(ui::button(
                "开始训练",
                18.0,
                ui::ButtonPalette::primary(),
                percent(100),
            ))
            .observe(
                |_: On<PointerClick>,
                 session: Res<AppSession>,
                 mut next_screen: ResMut<NextState<Screen>>| {
                    if session.can_start_workout() {
                        next_screen.set(Screen::Demonstration);
                    } else {
                        next_screen.set(Screen::SafetyGate);
                    }
                },
            );
        });
}

fn spawn_settings_card(
    parent: &mut ChildSpawnerCommands<'_>,
    target_reps: u8,
    rest_seconds: u16,
    save_status: SaveStatus,
) {
    parent
        .spawn((
            Node {
                width: px(360),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                row_gap: px(14),
                padding: UiRect::all(px(26)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|card| {
            card.spawn(ui::text("训练设置", 22.0, theme::TEXT_PRIMARY));
            card.spawn(ui::text(
                "调整后立即保存，下次启动自动恢复。",
                14.0,
                theme::TEXT_MUTED,
            ));
            card.spawn(ui::divider());
            card.spawn(setting_header(
                "每组目标次数",
                format!("{target_reps} 次"),
                HomeRepsValueText,
            ));
            card.spawn(stepper_row()).with_children(|row| {
                row.spawn(ui::text("范围 8–12 次", 13.0, theme::TEXT_FAINT));
                row.spawn(stepper_buttons()).with_children(|steppers| {
                    steppers
                        .spawn(ui::stepper_button("-", ui::ButtonPalette::secondary()))
                        .observe(
                            |_: On<PointerClick>,
                             mut session: ResMut<AppSession>,
                             store: Res<SessionStoreResource>,
                             mut status: ResMut<SaveStatus>| {
                                session.adjust_target_reps(-1);
                                persist(&session, &store, &mut status);
                            },
                        );
                    steppers
                        .spawn(ui::stepper_button("+", ui::ButtonPalette::secondary()))
                        .observe(
                            |_: On<PointerClick>,
                             mut session: ResMut<AppSession>,
                             store: Res<SessionStoreResource>,
                             mut status: ResMut<SaveStatus>| {
                                session.adjust_target_reps(1);
                                persist(&session, &store, &mut status);
                            },
                        );
                });
            });
            card.spawn(ui::divider());
            card.spawn(setting_header(
                "组间休息",
                format!("{rest_seconds} 秒"),
                HomeRestValueText,
            ));
            card.spawn(stepper_row()).with_children(|row| {
                row.spawn(ui::text(
                    format!("范围 60–90 秒 · 每次 {REST_SECONDS_STEP} 秒"),
                    13.0,
                    theme::TEXT_FAINT,
                ));
                row.spawn(stepper_buttons()).with_children(|steppers| {
                    steppers
                        .spawn(ui::stepper_button("-", ui::ButtonPalette::secondary()))
                        .observe(
                            |_: On<PointerClick>,
                             mut session: ResMut<AppSession>,
                             store: Res<SessionStoreResource>,
                             mut status: ResMut<SaveStatus>| {
                                session.adjust_rest_seconds(-(REST_SECONDS_STEP as i16));
                                persist(&session, &store, &mut status);
                            },
                        );
                    steppers
                        .spawn(ui::stepper_button("+", ui::ButtonPalette::secondary()))
                        .observe(
                            |_: On<PointerClick>,
                             mut session: ResMut<AppSession>,
                             store: Res<SessionStoreResource>,
                             mut status: ResMut<SaveStatus>| {
                                session.adjust_rest_seconds(REST_SECONDS_STEP as i16);
                                persist(&session, &store, &mut status);
                            },
                        );
                });
            });
            card.spawn(Node {
                flex_grow: 1.0,
                min_height: px(4),
                ..default()
            });
            card.spawn((
                ui::paragraph(save_status.message(), 13.0, save_status_color(save_status)),
                HomeSaveStatusText,
            ));
            card.spawn(ui::text(
                "偏好只写入本机文件，不会上传。",
                13.0,
                theme::TEXT_FAINT,
            ));
        });
}

fn spawn_history_card(
    parent: &mut ChildSpawnerCommands<'_>,
    history: &TrainingHistory,
    expanded: bool,
) {
    let summary = history.summary(raiden_exercise::ExerciseId::GobletSquat.spec());
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(12),
                padding: UiRect::all(px(22)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|card| {
            card.spawn(Node {
                width: percent(100),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|header| {
                header.spawn((
                    Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: px(3),
                        ..default()
                    },
                    children![
                        ui::text("最近训练趋势", 22.0, theme::TEXT_PRIMARY),
                        ui::text(
                            format!(
                                "本地滚动保存最近 {HISTORY_CAPACITY} 次 · 本次启动已恢复 {} 次",
                                history.len()
                            ),
                            13.0,
                            theme::TEXT_FAINT,
                        ),
                    ],
                ));
                header.spawn((
                    Node {
                        padding: UiRect::axes(px(10), px(4)),
                        border_radius: BorderRadius::all(px(999)),
                        ..default()
                    },
                    BackgroundColor(theme::SURFACE_ALT),
                    children![ui::text(
                        format!("{} / {HISTORY_CAPACITY} 次", history.len()),
                        12.0,
                        theme::ACCENT
                    )],
                ));
            });

            card.spawn(ui::paragraph(
                history_entry_line(&summary),
                15.0,
                if history.is_empty() {
                    theme::TEXT_MUTED
                } else {
                    theme::TEXT_PRIMARY
                },
            ));

            if history.is_empty() {
                card.spawn(ui::text(
                    "完成至少 1 组后会自动写入；第 1 组未完成即退出不会留下记录。",
                    13.0,
                    theme::TEXT_FAINT,
                ));
                return;
            }

            card.spawn(Node {
                width: percent(100),
                flex_direction: FlexDirection::Row,
                column_gap: px(14),
                ..default()
            })
            .with_children(|row| {
                for line in [
                    summary.trends.depth_text(),
                    summary.trends.knee_text(),
                    summary.trends.tempo_text(),
                ] {
                    row.spawn(ui::flex_paragraph(line, 14.0, theme::TEXT_MUTED));
                }
            });

            card.spawn((
                ui::button_marked(
                    if expanded {
                        "收起明细"
                    } else {
                        "展开最近记录"
                    },
                    14.0,
                    ui::ButtonPalette::secondary(),
                    px(180),
                    HomeHistoryToggleLabel,
                ),
                observe(
                    |_: On<PointerClick>, mut expanded: ResMut<HomeHistoryExpanded>| {
                        expanded.0 = !expanded.0;
                    },
                ),
            ));

            card.spawn((
                Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: px(14),
                    row_gap: px(6),
                    display: if expanded {
                        Display::Flex
                    } else {
                        Display::None
                    },
                    ..default()
                },
                HomeHistoryDetails,
            ))
            .with_children(|details| {
                for record in history.newest_first().take(10) {
                    details.spawn((
                        ui::text(format_record_line(record), 12.5, theme::TEXT_MUTED),
                        Node {
                            width: percent(49),
                            ..default()
                        },
                    ));
                }
            });
            card.spawn(ui::text(
                format!(
                    "明细展示最近 {} 次；全部 {} 次记录都参与上面的趋势计算。",
                    history.len().min(10),
                    history.len()
                ),
                12.0,
                theme::TEXT_FAINT,
            ));
        });
}

fn setting_header(label: &'static str, value: String, marker: impl Component) -> impl Bundle {
    (
        Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        },
        children![
            ui::text(label, 15.0, theme::TEXT_PRIMARY),
            (ui::text(value, 18.0, theme::ACCENT), marker),
        ],
    )
}

fn stepper_row() -> impl Bundle {
    Node {
        width: percent(100),
        justify_content: JustifyContent::SpaceBetween,
        align_items: AlignItems::Center,
        column_gap: px(10),
        ..default()
    }
}

fn stepper_buttons() -> impl Bundle {
    Node {
        flex_direction: FlexDirection::Row,
        column_gap: px(8),
        flex_shrink: 0.0,
        ..default()
    }
}

fn summary_text(target_reps: u8, rest_seconds: u16) -> String {
    format!("{DEFAULT_SETS} 组 × {target_reps} 次/组 · 组间休息 {rest_seconds} 秒")
}

const fn save_status_color(status: SaveStatus) -> Color {
    match status {
        SaveStatus::Idle => theme::TEXT_FAINT,
        SaveStatus::Saved => theme::ACCENT,
        SaveStatus::Failed => theme::DANGER,
    }
}

fn sync_summary(session: Res<AppSession>, mut summaries: Query<&mut Text, With<HomeSummaryText>>) {
    if !session.is_changed() {
        return;
    }
    let preferences = session.preferences();
    for mut text in &mut summaries {
        **text = summary_text(preferences.target_reps(), preferences.rest_seconds());
    }
}

fn sync_reps(session: Res<AppSession>, mut values: Query<&mut Text, With<HomeRepsValueText>>) {
    if !session.is_changed() {
        return;
    }
    for mut text in &mut values {
        **text = format!("{} 次", session.preferences().target_reps());
    }
}

fn sync_rest(session: Res<AppSession>, mut values: Query<&mut Text, With<HomeRestValueText>>) {
    if !session.is_changed() {
        return;
    }
    for mut text in &mut values {
        **text = format!("{} 秒", session.preferences().rest_seconds());
    }
}

fn sync_save_status(
    session: Res<AppSession>,
    save_status: Res<SaveStatus>,
    mut texts: Query<(&mut Text, &mut TextColor), With<HomeSaveStatusText>>,
) {
    if !save_status.is_changed() && !session.is_changed() {
        return;
    }
    for (mut text, mut color) in &mut texts {
        **text = save_status.message().to_string();
        color.0 = save_status_color(*save_status);
    }
}

fn sync_history_expanded(
    expanded: Res<HomeHistoryExpanded>,
    mut details: Query<&mut Node, With<HomeHistoryDetails>>,
    mut labels: Query<&mut Text, With<HomeHistoryToggleLabel>>,
) {
    if !expanded.is_changed() {
        return;
    }
    for mut node in &mut details {
        node.display = if expanded.0 {
            Display::Flex
        } else {
            Display::None
        };
    }
    for mut text in &mut labels {
        **text = if expanded.0 {
            "收起明细".to_string()
        } else {
            "展开最近记录".to_string()
        };
    }
}

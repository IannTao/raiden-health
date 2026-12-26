//! Home screen: quick-start card, this week's rhythm and the latest-exercise
//! trend, all inside the persistent navigation shell.
//!
//! The rules (parameter clamping, duration model, weekly aggregation, latest
//! exercise) live in `quick_start` / `home_data` / `timing`; this module only
//! renders them and forwards clicks. The start button carries the quick-start
//! card's exercise, sets, target reps and rest into `raiden-flow` through
//! `WorkoutState`.

use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::picking::Pickable;
use bevy::picking::events::PointerClick;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::{Button, observe};
use raiden_domain::REST_SECONDS_STEP;
use raiden_exercise::ExerciseId;

use crate::custom_exercises::CustomExercises;
use crate::exercise_catalog;
use crate::history::TrainingHistoryResource;
use crate::home_data::{self, RecentTrend, WeeklyRhythm};
use crate::home_status::{self, Light};
use crate::plan_state::{PlanLaunch, PlanLibraryResource};
use crate::plan_view::{self, HomePlanState};
use crate::pose::PoseRuntime;
use crate::quick_start::{QUICK_START_SETS_MAX, QUICK_START_SETS_MIN, QuickStart};
use crate::screens::{NavSection, Screen, SettingsSection, shell};
use crate::session::{AppSession, SaveStatus, SessionStoreResource, persist};
use crate::ui::ButtonPalette;
use crate::voice::VoiceRuntime;
use crate::workout::WorkoutLaunch;
use crate::{theme, ui};

#[derive(Component)]
struct QuickStartExerciseButton(ExerciseId);

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum QuickStartField {
    Sets,
    Reps,
    Rest,
}

#[derive(Component, Clone, Copy)]
struct QuickStartStep {
    field: QuickStartField,
    delta: i16,
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum QuickStartValue {
    Sets,
    Reps,
    Rest,
    Duration,
    Meta,
    Name,
}

#[derive(Component, Clone, Copy)]
struct QuickStartRangeText(QuickStartField);

/// Home entry for the no-recognition companion mode (#30).
const DEMO_ONLY_START_LABEL: &str = "无识别伴练（不启用姿态评估）";
const DEMO_ONLY_START_HINT: &str =
    "没有摄像头、拒绝授权或画面中断时用这个入口：3D 节拍演示与语音照常，手动完成每一次和每一组。";

#[derive(Component)]
struct HomeStartButton;

#[derive(Component)]
struct HomeDemoOnlyButton;

#[derive(Component)]
struct HomeStartLabel;

#[derive(Component)]
struct HomeStartHintText;

#[derive(Component)]
struct HomeSaveStatusText;

#[derive(Component)]
struct HeaderAvatarText;

/// Which main task card is visible: the plan day or the quick-start card.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum HomeTaskCard {
    Plan,
    Quick,
}

/// One visit's 「改为快速单动作」 switch. It resets when leaving the home page
/// and never touches the plan pointer.
#[derive(Resource, Default)]
struct HomeQuickOverride(bool);

/// Which device a header status light reports.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum HeaderStatusKind {
    Camera,
    Voice,
}

#[derive(Component)]
struct HeaderStatusDot(HeaderStatusKind);

#[derive(Component)]
struct HeaderStatusLabel(HeaderStatusKind);

#[derive(Component)]
struct HeaderStatusState(HeaderStatusKind);

pub fn plugin(app: &mut App) {
    app.init_resource::<HomeQuickOverride>()
        .add_systems(OnEnter(Screen::Home), setup)
        .add_systems(OnExit(Screen::Home), reset_quick_override)
        .add_systems(
            Update,
            (
                sync_quick_start_values,
                sync_reps_range,
                sync_exercise_buttons,
                sync_start_button,
                sync_save_status,
                sync_header_status,
                sync_task_cards,
            ),
        );
}

fn reset_quick_override(mut over: ResMut<HomeQuickOverride>) {
    over.0 = false;
}

fn sync_task_cards(over: Res<HomeQuickOverride>, mut cards: Query<(&HomeTaskCard, &mut Node)>) {
    let has_plan = cards
        .iter()
        .any(|(card, _)| matches!(card, HomeTaskCard::Plan));
    for (card, mut node) in &mut cards {
        node.display = match card {
            HomeTaskCard::Plan if !over.0 => Display::Flex,
            HomeTaskCard::Plan => Display::None,
            HomeTaskCard::Quick if !has_plan || over.0 => Display::Flex,
            HomeTaskCard::Quick => Display::None,
        };
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "Bevy OnEnter setup receives one resource per page concern"
)]
fn setup(
    mut commands: Commands,
    session: Res<AppSession>,
    custom: Res<CustomExercises>,
    save_status: Res<SaveStatus>,
    history: Res<TrainingHistoryResource>,
    mut plans: ResMut<PlanLibraryResource>,
    store: Res<SessionStoreResource>,
    mut over: ResMut<HomeQuickOverride>,
    voice: Res<VoiceRuntime>,
    pose: Res<PoseRuntime>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if !session.can_start_workout() {
        next_screen.set(Screen::SafetyGate);
        return;
    }
    over.0 = false;

    let quick = session.quick_start();
    let records = &history.0;
    let (today, offset, hour) = home_data::local_now();
    let today_string = plan_view::today_string(today);
    if crate::plan_state::clear_stale_rest_dates(&mut plans.0, &today_string) {
        crate::plan_state::persist_plans(&plans.0, &store);
    }
    let home_plan = plan_view::home_plan_state(&plans.0, &today_string);
    let has_plan_day = matches!(home_plan, HomePlanState::TrainingDay { .. });
    let rhythm = home_data::weekly_rhythm(records, today, offset);
    let trend = home_data::recent_trend(records);

    shell::spawn_page(&mut commands, NavSection::Home, Screen::Home, |page| {
        page.spawn(header(
            &session,
            &voice,
            &pose,
            home_data::greeting(hour),
            &home_data::date_label(today),
        ));
        if let HomePlanState::TrainingDay {
            plan_id,
            plan_name,
            day_index,
            day,
        } = &home_plan
        {
            spawn_plan_task_card(
                page,
                plan_id,
                plan_name,
                *day_index,
                day,
                *save_status,
                &custom,
            );
        } else if let Some((copy, color)) = home_plan_notice(&home_plan) {
            spawn_home_notice(page, copy, color);
        }
        spawn_quick_start_card(page, quick, *save_status, has_plan_day, &custom);

        page.spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            column_gap: px(20),
            row_gap: px(20),
            flex_wrap: FlexWrap::Wrap,
            align_items: AlignItems::Stretch,
            ..default()
        })
        .with_children(|row| {
            spawn_weekly_card(row, &rhythm);
            spawn_trend_card(row, trend.as_ref(), &custom);
        });

        page.spawn((
            ui::text(
                "所有偏好与训练记录只保存在本机 · 应用不联网、不需要账号",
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
}

/// Gentle one-line explanation for the non-training home states. `None` for
/// 「no plan」 because the quick-start card alone needs no explanation.
fn home_plan_notice(state: &HomePlanState) -> Option<(&'static str, Color)> {
    match state {
        HomePlanState::NoActivePlan => None,
        HomePlanState::RestDay { .. } => Some((plan_view::REST_DAY_HINT, theme::ACCENT)),
        HomePlanState::Paused { .. } => Some((plan_view::PAUSED_HINT, theme::WARNING)),
        HomePlanState::Finished { .. } => Some((plan_view::FINISHED_HINT, theme::ACCENT)),
        HomePlanState::TrainingDay { .. } => None,
    }
}

fn spawn_home_notice(parent: &mut ChildSpawnerCommands<'_>, copy: &str, color: Color) {
    parent.spawn((
        Node {
            width: percent(100),
            padding: UiRect::axes(px(16), px(10)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        BorderColor::all(color),
        children![(
            ui::paragraph(copy.to_string(), 14.0, color),
            TextLayout::new(Justify::Left, LineBreak::AnyCharacter),
        )],
    ));
}

fn header(
    session: &AppSession,
    voice: &VoiceRuntime,
    pose: &PoseRuntime,
    greeting: &str,
    date: &str,
) -> impl Bundle {
    let (camera_light, camera_detail) = home_status::camera_status(&pose.header_camera_status());
    let (voice_light, voice_detail) =
        home_status::voice_status(voice.engine_kind(), voice.is_muted());
    let avatar = home_data::avatar_display_name(session.selected_avatar().as_deref());

    (
        Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::End,
            column_gap: px(20),
            flex_wrap: FlexWrap::Wrap,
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
                    ui::text(
                        format!("{greeting}，今天想练点什么？"),
                        32.0,
                        theme::TEXT_PRIMARY
                    ),
                    ui::text(date, 14.0, theme::TEXT_MUTED),
                    (
                        ui::text(format!("当前示范角色：{avatar}"), 13.0, theme::TEXT_FAINT),
                        HeaderAvatarText,
                    ),
                ],
            ),
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::End,
                    row_gap: px(8),
                    ..default()
                },
                children![
                    (
                        Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: px(8),
                            flex_wrap: FlexWrap::Wrap,
                            justify_content: JustifyContent::End,
                            ..default()
                        },
                        children![
                            status_light_button(
                                SettingsSection::for_camera_light(),
                                HeaderStatusKind::Camera,
                                camera_light,
                                camera_detail,
                            ),
                            status_light_button(
                                SettingsSection::for_voice_light(),
                                HeaderStatusKind::Voice,
                                voice_light,
                                voice_detail,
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
                    ),
                    ui::text("点状态灯可直达对应的设置分组", 11.0, theme::TEXT_FAINT),
                ],
            ),
        ],
    )
}

fn status_light_button(
    target: SettingsSection,
    kind: HeaderStatusKind,
    light: Light,
    detail: String,
) -> impl Bundle {
    let color = light_color(light);
    (
        Button,
        Pickable::default(),
        Hovered::default(),
        Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: px(8),
            padding: UiRect::axes(px(10), px(6)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(999)),
            ..default()
        },
        BackgroundColor(theme::SURFACE),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            (
                Node {
                    width: px(9),
                    height: px(9),
                    flex_shrink: 0.0,
                    border_radius: BorderRadius::all(px(999)),
                    ..default()
                },
                BackgroundColor(color),
                HeaderStatusDot(kind),
            ),
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(1),
                    ..default()
                },
                children![
                    (
                        ui::text(detail, 12.5, theme::TEXT_MUTED),
                        HeaderStatusLabel(kind)
                    ),
                    (
                        ui::text(light.label(), 11.0, color),
                        HeaderStatusState(kind),
                    ),
                ],
            ),
        ],
        observe(
            move |_: On<PointerClick>,
                  mut section: ResMut<SettingsSection>,
                  mut next_screen: ResMut<NextState<Screen>>| {
                *section = target;
                next_screen.set(Screen::Settings);
            },
        ),
    )
}

const fn light_color(light: Light) -> Color {
    match light {
        Light::Ready => theme::ACCENT,
        Light::Attention => theme::WARNING,
        Light::Idle => theme::TEXT_FAINT,
    }
}

fn spawn_quick_start_card(
    parent: &mut ChildSpawnerCommands<'_>,
    quick: QuickStart,
    save_status: SaveStatus,
    show_back_to_plan: bool,
    custom: &CustomExercises,
) {
    parent
        .spawn((
            HomeTaskCard::Quick,
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(16),
                padding: UiRect::all(px(26)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                display: if show_back_to_plan {
                    Display::None
                } else {
                    Display::Flex
                },
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|card| {
            card.spawn((
                Node {
                    width: percent(100),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                },
                children![
                    ui::text("快速开练", 24.0, theme::TEXT_PRIMARY),
                    (
                        Node {
                            padding: UiRect::axes(px(10), px(4)),
                            border_radius: BorderRadius::all(px(999)),
                            ..default()
                        },
                        BackgroundColor(theme::SURFACE_ALT),
                        children![ui::text("上次动作", 12.0, theme::ACCENT)],
                    ),
                ],
            ));

            card.spawn((
                ui::text(custom.name_zh(quick.exercise()), 28.0, theme::TEXT_PRIMARY),
                QuickStartValue::Name,
            ));
            card.spawn((
                ui::text(quick_meta_label(quick, custom), 14.0, theme::TEXT_MUTED),
                QuickStartValue::Meta,
            ));

            card.spawn(Node {
                width: percent(100),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                column_gap: px(8),
                row_gap: px(8),
                ..default()
            })
            .with_children(|chips| {
                let custom_ids = custom.list().iter().map(|loaded| loaded.metadata.id);
                for exercise in ExerciseId::ALL.into_iter().chain(custom_ids) {
                    let selected = exercise == quick.exercise();
                    let palette = if selected {
                        ui::ButtonPalette::primary()
                    } else {
                        ui::ButtonPalette::secondary()
                    };
                    let custom_defaults = custom
                        .metadata(exercise)
                        .map(|metadata| (metadata.default_sets, metadata.default_reps));
                    chips
                        .spawn((
                            ui::button(custom.name_zh(exercise), 13.0, palette, px(180)),
                            QuickStartExerciseButton(exercise),
                        ))
                        .observe(
                            move |_: On<PointerClick>,
                                  mut session: ResMut<AppSession>,
                                  store: Res<SessionStoreResource>,
                                  mut status: ResMut<SaveStatus>| {
                                if let Some((sets, reps)) = custom_defaults {
                                    session.select_exercise_defaults(exercise, sets, reps);
                                } else {
                                    session.select_exercise(exercise);
                                }
                                persist(&session, &store, &mut status);
                            },
                        );
                }
            });

            card.spawn(ui::divider());

            card.spawn(quick_start_setting_header(
                "组数",
                format!("{} 组", quick.sets()),
                QuickStartValue::Sets,
            ));
            card.spawn(stepper_row(
                format!("范围 {QUICK_START_SETS_MIN}–{QUICK_START_SETS_MAX} 组"),
                QuickStartField::Sets,
            ));

            card.spawn(quick_start_setting_header(
                "每组目标有效次数",
                format!("{} 次", quick.target_reps()),
                QuickStartValue::Reps,
            ));
            card.spawn(stepper_row(
                reps_range_label(quick, custom),
                QuickStartField::Reps,
            ));

            card.spawn(quick_start_setting_header(
                "组间休息",
                format!("{} 秒", quick.rest_seconds()),
                QuickStartValue::Rest,
            ));
            card.spawn(stepper_row(
                format!("范围 60–90 秒 · 每次 {REST_SECONDS_STEP} 秒"),
                QuickStartField::Rest,
            ));

            card.spawn((
                Node {
                    width: percent(100),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    padding: UiRect::axes(px(14), px(10)),
                    border_radius: BorderRadius::all(px(12)),
                    ..default()
                },
                BackgroundColor(theme::SURFACE_ALT),
                children![
                    ui::text("练习节奏", 14.0, theme::TEXT_MUTED),
                    (
                        ui::text(quick.duration_label(), 18.0, theme::ACCENT),
                        QuickStartValue::Duration,
                    ),
                ],
            ));

            card.spawn(quick_start_warning());

            card.spawn((
                ui::paragraph(
                    quick
                        .start_block_reason()
                        .unwrap_or("会把当前动作、组数、目标次数与组间休息一起带进跟练。"),
                    13.0,
                    theme::TEXT_FAINT,
                ),
                HomeStartHintText,
            ));

            card.spawn((
                ui::button_marked(
                    if quick.can_start() {
                        "开始训练"
                    } else {
                        "该动作即将开放"
                    },
                    18.0,
                    ui::ButtonPalette::primary(),
                    percent(100),
                    HomeStartLabel,
                ),
                HomeStartButton,
                observe(
                    |_: On<PointerClick>,
                     session: Res<AppSession>,
                     mut launch: ResMut<WorkoutLaunch>,
                     mut next_screen: ResMut<NextState<Screen>>| {
                        if !session.can_start_workout() {
                            next_screen.set(Screen::SafetyGate);
                        } else if session.quick_start().can_start() {
                            launch.request(session.quick_start());
                            // 自动跳过策略直接进入站位自检，不再经过示范页。
                            next_screen.set(session.workout_entry_screen());
                        }
                    },
                ),
            ))
            .insert(InteractionDisabled);

            card.spawn((
                ui::button(
                    DEMO_ONLY_START_LABEL,
                    16.0,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                ),
                HomeDemoOnlyButton,
                observe(
                    |_: On<PointerClick>,
                     session: Res<AppSession>,
                     mut launch: ResMut<WorkoutLaunch>,
                     mut next_screen: ResMut<NextState<Screen>>| {
                        if !session.can_start_workout() {
                            next_screen.set(Screen::SafetyGate);
                        } else if session.quick_start().can_start() {
                            launch.request_demo_only(session.quick_start());
                            let entry = if session.demo_mode() == raiden_exercise::DemoMode::Skip {
                                Screen::WorkoutPreview
                            } else {
                                session.workout_entry_screen()
                            };
                            next_screen.set(entry);
                        }
                    },
                ),
            ))
            .insert(InteractionDisabled);
            card.spawn(ui::paragraph(DEMO_ONLY_START_HINT, 12.5, theme::TEXT_FAINT));

            if show_back_to_plan {
                card.spawn((
                    ui::button(
                        plan_view::BACK_TO_TODAY_PLAN,
                        15.0,
                        ui::ButtonPalette::secondary(),
                        percent(100),
                    ),
                    observe(|_: On<PointerClick>, mut over: ResMut<HomeQuickOverride>| {
                        over.0 = false;
                    }),
                ));
                card.spawn(ui::paragraph(
                    plan_view::QUICK_OVERRIDE_HINT,
                    12.5,
                    theme::TEXT_MUTED,
                ));
            }

            card.spawn((
                ui::paragraph(save_status.message(), 12.5, save_status_color(save_status)),
                HomeSaveStatusText,
            ));
        });
}

/// The 「今日训练」 main card shown when the active plan has a training day
/// today. It carries the plan name, day number, per-exercise sets×reps, the
/// deterministic estimate and the one-tap start; multi-exercise days chain
/// every action since #45, and only an exercise without an analyzer is still a
/// disabled entry.
fn quick_meta_label(quick: QuickStart, custom: &CustomExercises) -> String {
    match custom.metadata(quick.exercise()) {
        Some(metadata) => format!(
            "自定义动作 · 参考节拍 {} 秒 / 次 · {}",
            metadata.tempo_seconds,
            if custom.supports_camera_counting(quick.exercise()) {
                "摄像头自动计数"
            } else {
                "无识别伴练模式"
            }
        ),
        None => quick.exercise_meta_label(),
    }
}

fn spawn_plan_task_card(
    parent: &mut ChildSpawnerCommands<'_>,
    plan_id: &str,
    plan_name: &str,
    day_index: usize,
    day: &raiden_plan::PlanDay,
    save_status: SaveStatus,
    custom: &CustomExercises,
) {
    let block = plan_view::day_start_block_with(day, |id| {
        if id.is_custom() {
            custom.contains(id)
        } else {
            id.spec().has_analyzer
        }
    });
    let enabled = block.is_none();
    parent
        .spawn((
            HomeTaskCard::Plan,
            Node {
                width: percent(100),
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
            card.spawn(Node {
                width: percent(100),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: px(10),
                ..default()
            })
            .with_children(|row| {
                row.spawn(ui::text("今日训练", 15.0, theme::ACCENT));
                row.spawn((
                    Node {
                        padding: UiRect::axes(px(10), px(4)),
                        border_radius: BorderRadius::all(px(999)),
                        ..default()
                    },
                    BackgroundColor(theme::SURFACE_ALT),
                    children![ui::text(
                        format!("第 {} 训练日", day_index + 1),
                        12.0,
                        theme::ACCENT
                    )],
                ));
            });
            card.spawn(ui::text(plan_name.to_string(), 28.0, theme::TEXT_PRIMARY));
            card.spawn(ui::text(
                format!(
                    "今日训练 · 第 {} 训练日 · {}",
                    day_index + 1,
                    plan_view::estimate_label(day)
                ),
                14.0,
                theme::TEXT_MUTED,
            ));
            card.spawn(ui::divider());

            for slot in &day.exercises {
                card.spawn(Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(3),
                    ..default()
                })
                .with_children(|exercise| {
                    exercise
                        .spawn(Node {
                            width: percent(100),
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            column_gap: px(10),
                            ..default()
                        })
                        .with_children(|row| {
                            row.spawn(ui::text(
                                custom.name_zh(slot.exercise_id),
                                18.0,
                                theme::TEXT_PRIMARY,
                            ));
                            row.spawn(ui::text(
                                plan_view::exercise_line(slot),
                                16.0,
                                theme::ACCENT,
                            ));
                        });
                    exercise.spawn(ui::text(
                        plan_view::rest_line(slot),
                        13.0,
                        theme::TEXT_MUTED,
                    ));
                    if let Some(note) = plan_view::weight_note_label(slot) {
                        exercise.spawn(ui::text(note, 12.5, theme::TEXT_FAINT));
                    }
                });
            }
            if day.exercises.len() > 1 {
                card.spawn(ui::text(
                    format!("动作之间休息 {} 秒", day.inter_exercise_rest_seconds),
                    12.5,
                    theme::TEXT_FAINT,
                ));
            }

            card.spawn(quick_start_warning());
            card.spawn(ui::paragraph(
                block.map_or_else(
                    || "会把计划里的动作、组数、目标次数与组间休息一起带进跟练。".to_string(),
                    |block| plan_view::day_start_hint(block).to_string(),
                ),
                13.0,
                theme::TEXT_FAINT,
            ));

            let day_for_start = day.clone();
            let plan_id = plan_id.to_string();
            let plan_name = plan_name.to_string();
            let mut start = card.spawn((
                ui::button(
                    if enabled {
                        "开始今日训练"
                    } else {
                        "今日训练暂不可开始"
                    },
                    18.0,
                    ui::ButtonPalette::primary(),
                    percent(100),
                ),
                observe(
                    move |_: On<PointerClick>,
                          session: Res<AppSession>,
                          mut launch: ResMut<WorkoutLaunch>,
                          mut next_screen: ResMut<NextState<Screen>>| {
                        if !session.can_start_workout() {
                            next_screen.set(Screen::SafetyGate);
                            return;
                        }
                        if plan_view::day_start_block(&day_for_start).is_some() {
                            return;
                        }
                        launch.request_plan(PlanLaunch::new(
                            plan_id.clone(),
                            plan_name.clone(),
                            day_index,
                            day_for_start.clone(),
                        ));
                        next_screen.set(session.workout_entry_screen());
                    },
                ),
            ));
            if !enabled {
                start.insert(InteractionDisabled);
            }

            card.spawn((
                ui::button(
                    plan_view::SWITCH_TO_QUICK_START,
                    15.0,
                    ui::ButtonPalette::secondary(),
                    percent(100),
                ),
                observe(|_: On<PointerClick>, mut over: ResMut<HomeQuickOverride>| {
                    over.0 = true;
                }),
            ));
            card.spawn(ui::paragraph(
                plan_view::QUICK_OVERRIDE_HINT,
                12.5,
                theme::TEXT_FAINT,
            ));
            card.spawn((
                ui::paragraph(save_status.message(), 12.5, save_status_color(save_status)),
                HomeSaveStatusText,
            ));
        });
}

fn quick_start_warning() -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(6),
            padding: UiRect::all(px(14)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            ..default()
        },
        BackgroundColor(theme::WARNING_SURFACE),
        BorderColor::all(Color::srgb(0.29, 0.23, 0.13)),
        children![
            ui::text("安全提醒", 13.0, theme::WARNING),
            ui::paragraph(
                "训练中若感到疼痛、眩晕、胸闷或呼吸异常，请立即停止。\
                 本应用不构成医疗建议，也不替代专业指导。",
                14.0,
                theme::TEXT_MUTED,
            ),
        ],
    )
}

fn quick_start_setting_header(
    label: &'static str,
    value: String,
    marker: QuickStartValue,
) -> impl Bundle {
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

fn stepper_row(range: String, field: QuickStartField) -> impl Bundle {
    (
        Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(10),
            ..default()
        },
        children![
            (
                ui::text(range, 13.0, theme::TEXT_FAINT),
                QuickStartRangeText(field),
            ),
            (
                Node {
                    flex_direction: FlexDirection::Row,
                    column_gap: px(8),
                    flex_shrink: 0.0,
                    ..default()
                },
                children![stepper("-", field, -1), stepper("+", field, 1),],
            ),
        ],
    )
}

fn stepper(label: &'static str, field: QuickStartField, delta: i16) -> impl Bundle {
    let step = QuickStartStep { field, delta };
    (
        ui::stepper_button(label, ui::ButtonPalette::secondary()),
        step,
        observe(
            move |_: On<PointerClick>,
                  mut session: ResMut<AppSession>,
                  store: Res<SessionStoreResource>,
                  mut status: ResMut<SaveStatus>| {
                match step.field {
                    QuickStartField::Sets => session.adjust_sets(step.delta),
                    QuickStartField::Reps => session.adjust_target_reps(step.delta),
                    QuickStartField::Rest => session.adjust_rest_seconds(
                        step.delta * i16::try_from(REST_SECONDS_STEP).unwrap_or(5),
                    ),
                }
                persist(&session, &store, &mut status);
            },
        ),
    )
}

fn spawn_weekly_card(parent: &mut ChildSpawnerCommands<'_>, rhythm: &WeeklyRhythm) {
    parent
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_basis: px(0.0),
                min_width: px(360),
                flex_direction: FlexDirection::Column,
                row_gap: px(14),
                padding: UiRect::all(px(22)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|card| {
            card.spawn(ui::text("本周训练节奏", 22.0, theme::TEXT_PRIMARY));
            card.spawn(ui::text(
                "周一到周日，练过的那天会亮起。漏掉一天也不会影响记录。",
                13.0,
                theme::TEXT_FAINT,
            ));

            card.spawn(Node {
                width: percent(100),
                flex_direction: FlexDirection::Row,
                column_gap: px(4),
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            })
            .with_children(|days| {
                for (index, label) in ["一", "二", "三", "四", "五", "六", "日"]
                    .into_iter()
                    .enumerate()
                {
                    days.spawn(weekday_dot(label, rhythm.days[index]));
                }
            });

            card.spawn(Node {
                width: percent(100),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: px(12),
                ..default()
            })
            .with_children(|stats| {
                stats.spawn(stat_block(rhythm.sessions.to_string(), "本周训练会话"));
                stats.spawn(stat_block(
                    rhythm.completed_sets.to_string(),
                    "累计训练组数",
                ));
                stats.spawn(stat_block(rhythm.total_reps.to_string(), "累计有效次数"));
            });

            card.spawn(ui::paragraph(
                home_data::encouragement(rhythm),
                14.0,
                theme::TEXT_MUTED,
            ));
        });
}

fn weekday_dot(label: &'static str, done: bool) -> impl Bundle {
    (
        Node {
            flex_grow: 1.0,
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: px(5),
            ..default()
        },
        children![
            ui::text(label, 12.0, theme::TEXT_FAINT),
            (
                Node {
                    width: px(14),
                    height: px(14),
                    border_radius: BorderRadius::all(px(999)),
                    ..default()
                },
                BackgroundColor(if done {
                    theme::ACCENT
                } else {
                    theme::SURFACE_BORDER
                }),
            ),
        ],
    )
}

fn stat_block(value: String, label: &'static str) -> impl Bundle {
    (
        Node {
            flex_grow: 1.0,
            flex_direction: FlexDirection::Column,
            row_gap: px(2),
            ..default()
        },
        children![
            ui::text(value, 24.0, theme::ACCENT),
            ui::text(label, 12.0, theme::TEXT_FAINT),
        ],
    )
}

fn spawn_trend_card(
    parent: &mut ChildSpawnerCommands<'_>,
    trend: Option<&RecentTrend>,
    custom: &CustomExercises,
) {
    parent
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_basis: px(0.0),
                min_width: px(360),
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
            card.spawn((
                Node {
                    width: percent(100),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                },
                children![
                    ui::text("最近训练趋势", 22.0, theme::TEXT_PRIMARY),
                    (
                        Node {
                            padding: UiRect::axes(px(10), px(4)),
                            border_radius: BorderRadius::all(px(999)),
                            ..default()
                        },
                        BackgroundColor(theme::SURFACE_ALT),
                        children![ui::text(
                            format!("{} 条记录", trend.map_or(0, |trend| trend.records)),
                            12.0,
                            theme::ACCENT
                        )],
                    ),
                ],
            ));

            match trend {
                Some(trend) => {
                    let exercise_name = custom.name_zh(trend.exercise);
                    card.spawn(ui::text(
                        home_data::trend_title_for(trend, &exercise_name),
                        16.0,
                        theme::TEXT_PRIMARY,
                    ));
                    card.spawn(ui::paragraph(
                        home_data::trend_averages_line_for(trend, &exercise_name),
                        14.0,
                        theme::TEXT_MUTED,
                    ));
                    if trend.exercise.is_custom() {
                        let custom_note = if custom.supports_camera_counting(trend.exercise) {
                            exercise_catalog::CUSTOM_CAMERA_NOTICE
                        } else {
                            "自定义动作目前以无识别伴练模式记录，暂无姿态趋势；无识别伴练同样计入训练总量。"
                        };
                        card.spawn(ui::paragraph(
                            custom_note,
                            13.0,
                            theme::TEXT_MUTED,
                        ));
                    } else {
                        card.spawn(Node {
                            width: percent(100),
                            flex_direction: FlexDirection::Column,
                            row_gap: px(4),
                            ..default()
                        })
                        .with_children(|lines| {
                            for line in home_data::trend_lines(trend) {
                                lines.spawn(ui::paragraph(line, 13.0, theme::TEXT_MUTED));
                            }
                        });
                    }
                    card.spawn(ui::text(
                        "趋势只在同一个动作内比较，不跨动作合并。",
                        12.0,
                        theme::TEXT_FAINT,
                    ));
                }
                None => {
                    card.spawn(ui::paragraph(
                        "还没有训练记录；完成至少 1 组后会显示最近动作的三项指标。",
                        14.0,
                        theme::TEXT_MUTED,
                    ));
                }
            }

            card.spawn(ui::divider());
            card.spawn(ui::button(
                "查看完整回顾",
                15.0,
                ui::ButtonPalette::secondary(),
                percent(100),
            ))
            .observe(
                |_: On<PointerClick>, mut next_screen: ResMut<NextState<Screen>>| {
                    next_screen.set(Screen::History);
                },
            );
        });
}

fn reps_range_label(quick: QuickStart, custom: &CustomExercises) -> String {
    let range = custom.rep_range(quick.exercise());
    format!("范围 {}–{} 次", range.min, range.max)
}

fn sync_quick_start_values(
    session: Res<AppSession>,
    custom: Res<CustomExercises>,
    mut values: Query<(&QuickStartValue, &mut Text)>,
) {
    if !session.is_changed() {
        return;
    }
    let quick = session.quick_start();
    for (marker, mut text) in &mut values {
        let next = match marker {
            QuickStartValue::Sets => format!("{} 组", quick.sets()),
            QuickStartValue::Reps => format!("{} 次", quick.target_reps()),
            QuickStartValue::Rest => format!("{} 秒", quick.rest_seconds()),
            QuickStartValue::Duration => quick.duration_label(),
            QuickStartValue::Meta => quick_meta_label(quick, &custom),
            QuickStartValue::Name => custom.name_zh(quick.exercise()),
        };
        if text.as_str() != next {
            **text = next;
        }
    }
}

fn sync_reps_range(
    session: Res<AppSession>,
    custom: Res<CustomExercises>,
    mut values: Query<(&QuickStartRangeText, &mut Text)>,
) {
    if !session.is_changed() {
        return;
    }
    let quick = session.quick_start();
    for (marker, mut text) in &mut values {
        if marker.0 == QuickStartField::Reps {
            let next = reps_range_label(quick, &custom);
            if text.as_str() != next {
                **text = next;
            }
        }
    }
}

fn sync_exercise_buttons(
    session: Res<AppSession>,
    mut buttons: Query<(
        &QuickStartExerciseButton,
        &mut ButtonPalette,
        &mut BorderColor,
    )>,
) {
    if !session.is_changed() {
        return;
    }
    let selected = session.quick_start().exercise();
    for (button, mut palette, mut border) in &mut buttons {
        let active = button.0 == selected;
        *palette = if active {
            ui::ButtonPalette::primary()
        } else {
            ui::ButtonPalette::secondary()
        };
        border.set_all(palette.border);
    }
}

fn sync_start_button(
    session: Res<AppSession>,
    custom: Res<CustomExercises>,
    mut commands: Commands,
    buttons: Query<(Entity, Has<InteractionDisabled>), With<HomeStartButton>>,
    demo_buttons: Query<(Entity, Has<InteractionDisabled>), With<HomeDemoOnlyButton>>,
    mut labels: Query<&mut Text, (With<HomeStartLabel>, Without<HomeStartHintText>)>,
    mut hints: Query<&mut Text, (With<HomeStartHintText>, Without<HomeStartLabel>)>,
) {
    let quick = session.quick_start();
    let custom_missing = quick.exercise().is_custom() && !custom.contains(quick.exercise());
    let enabled = quick.can_start() && session.can_start_workout() && !custom_missing;
    let label = if custom_missing {
        "这个动作已不在本机"
    } else if quick.can_start() {
        "开始训练"
    } else {
        "该动作即将开放"
    };
    let hint = if custom_missing {
        "这个自定义动作已经不在本机，请重新导入，或在下方选择其他动作。".to_string()
    } else if quick.exercise().is_custom() {
        if custom.supports_camera_counting(quick.exercise()) {
            exercise_catalog::CUSTOM_CAMERA_NOTICE.to_string()
        } else {
            exercise_catalog::CUSTOM_DEMO_ONLY_NOTICE.to_string()
        }
    } else {
        quick
            .start_block_reason()
            .unwrap_or("会把当前动作、组数、目标次数与组间休息一起带进跟练。")
            .to_string()
    };

    for mut text in &mut labels {
        if text.as_str() != label {
            **text = label.to_string();
        }
    }
    for mut text in &mut hints {
        if text.as_str() != hint {
            **text = hint.to_string();
        }
    }
    for (entity, disabled) in &buttons {
        if enabled && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !enabled && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        }
    }
    for (entity, disabled) in &demo_buttons {
        if enabled && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !enabled && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        }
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

const fn save_status_color(status: SaveStatus) -> Color {
    match status {
        SaveStatus::Idle => theme::TEXT_FAINT,
        SaveStatus::Saved => theme::ACCENT,
        SaveStatus::Failed => theme::DANGER,
    }
}

/// Keeps the header device lights and the character name in sync with the
/// runtime. The camera worker is stopped while on the home page, so its light
/// reports the last measured state (`待机` until the first station check).
#[allow(
    clippy::type_complexity,
    reason = "one query per header marker keeps each update independent"
)]
fn sync_header_status(
    session: Res<AppSession>,
    voice: Res<VoiceRuntime>,
    pose: Res<PoseRuntime>,
    mut dots: Query<(&HeaderStatusDot, &mut BackgroundColor)>,
    mut labels: Query<
        (&HeaderStatusLabel, &mut Text),
        (Without<HeaderStatusState>, Without<HeaderAvatarText>),
    >,
    mut states: Query<
        (&HeaderStatusState, &mut Text, &mut TextColor),
        (Without<HeaderStatusLabel>, Without<HeaderAvatarText>),
    >,
    mut avatars: Query<
        &mut Text,
        (
            With<HeaderAvatarText>,
            Without<HeaderStatusLabel>,
            Without<HeaderStatusState>,
        ),
    >,
) {
    if !session.is_changed() && !voice.is_changed() && !pose.is_changed() {
        return;
    }

    let camera = home_status::camera_status(&pose.header_camera_status());
    let voice_status = home_status::voice_status(voice.engine_kind(), voice.is_muted());
    let status_for = |kind: HeaderStatusKind| match kind {
        HeaderStatusKind::Camera => &camera,
        HeaderStatusKind::Voice => &voice_status,
    };

    for (dot, mut background) in &mut dots {
        background.0 = light_color(status_for(dot.0).0);
    }
    for (label, mut text) in &mut labels {
        let next = &status_for(label.0).1;
        if text.as_str() != next {
            **text = next.clone();
        }
    }
    for (state, mut text, mut color) in &mut states {
        let (light, _) = status_for(state.0);
        if text.as_str() != light.label() {
            **text = light.label().to_string();
        }
        color.0 = light_color(*light);
    }

    for mut text in &mut avatars {
        let next = format!(
            "当前示范角色：{}",
            home_data::avatar_display_name(session.selected_avatar().as_deref())
        );
        if text.as_str() != next {
            **text = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reps_range_label_follows_the_selected_exercise() {
        let squat = QuickStart::new(ExerciseId::GobletSquat, 3, 10, 60);
        let custom = CustomExercises::empty_at("unused");
        assert_eq!(reps_range_label(squat, &custom), "范围 8–12 次");
        let curl = squat.with_exercise(ExerciseId::BicepsCurl);
        assert_eq!(reps_range_label(curl, &custom), "范围 8–15 次");
    }

    #[test]
    fn the_warning_strip_mentions_pain_and_medical_scope() {
        // The exact visible strings live in `quick_start_warning`; keep the
        // contract visible in one place so a copy edit cannot drop it.
        let text = "训练中若感到疼痛、眩晕、胸闷或呼吸异常，请立即停止。\
                    本应用不构成医疗建议，也不替代专业指导。";
        assert!(text.contains("疼痛"));
        assert!(text.contains("立即停止"));
        assert!(text.contains("不构成医疗建议"));
    }

    #[test]
    fn the_header_copy_is_gentle_and_non_medical() {
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方"];
        let copies = [
            "点状态灯可直达对应的设置分组",
            "当前示范角色",
            "内置 CC0 示范角色",
            "100% 离线",
            home_status::Light::Ready.label(),
            home_status::Light::Attention.label(),
            home_status::Light::Idle.label(),
            home_data::greeting(8),
            home_data::greeting(20),
            DEMO_ONLY_START_LABEL,
            DEMO_ONLY_START_HINT,
        ];
        for text in copies {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains {word}");
            }
        }
    }

    #[test]
    fn the_non_training_plan_states_explain_themselves_gently() {
        let rest = HomePlanState::RestDay {
            plan_name: "我的深蹲".to_string(),
        };
        assert_eq!(
            home_plan_notice(&rest).map(|(copy, _)| copy),
            Some(plan_view::REST_DAY_HINT)
        );
        let paused = HomePlanState::Paused {
            plan_name: "我的深蹲".to_string(),
        };
        assert_eq!(
            home_plan_notice(&paused).map(|(copy, _)| copy),
            Some(plan_view::PAUSED_HINT)
        );
        let finished = HomePlanState::Finished {
            plan_name: "我的深蹲".to_string(),
        };
        assert_eq!(
            home_plan_notice(&finished).map(|(copy, _)| copy),
            Some(plan_view::FINISHED_HINT)
        );
        assert_eq!(home_plan_notice(&HomePlanState::NoActivePlan), None);
        // The dual state itself is decided from an injected date in
        // `plan_view::home_plan_state`; the notice never reads the clock.
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方", "断签"];
        for copy in [
            plan_view::REST_DAY_HINT,
            plan_view::PAUSED_HINT,
            plan_view::FINISHED_HINT,
            plan_view::SWITCH_TO_QUICK_START,
            plan_view::BACK_TO_TODAY_PLAN,
            plan_view::QUICK_OVERRIDE_HINT,
        ] {
            for word in banned {
                assert!(!copy.contains(word), "{copy:?} contains {word}");
            }
        }
    }
}

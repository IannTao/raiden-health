//! Workout-plan page (#44): the 「我的计划」 overview, the built-in template
//! shelf, custom-plan CRUD and the in-place day editor; the 「动作清单」 tab
//! from #31 stays unchanged.
//!
//! All scheduling, completion and limit rules live in `raiden-plan`; this file
//! only renders the loaded library, turns clicks into domain calls and
//! persists the result. The page rebuilds its tree after an interaction
//! instead of diffing dozens of nodes, which keeps the interaction code small
//! and is the same pattern the history page uses.

use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::picking::events::PointerClick;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::{Button, TextInput, observe};
use raiden_exercise::ExerciseId;
use raiden_plan::{DayCardStatus, MAX_EXERCISES_PER_DAY, Plan, PlanDay, PlanExercise, PlanLibrary};

use crate::custom_exercises::CustomExercises;
use crate::exercise_catalog::{self, ActionCard, CustomActionCard};
use crate::history::TrainingHistoryResource;
use crate::home_data;
use crate::motion_import::{self, MotionImportPicker, MotionImportState, MotionPickerEvent};
use crate::plan_state::{PlanLaunch, PlanLibraryResource, persist_plans};
use crate::plan_view::{self};
use crate::screens::exercise_detail::ExerciseDetailState;
use crate::screens::{NavSection, Screen, shell};
use crate::session::{AppSession, SessionStoreResource};
use crate::ui::ButtonPalette;
use crate::workout::WorkoutLaunch;
use crate::{theme, ui};

/// Header of the second-level action list.
pub const ACTIONS_INTRO: &str = "内置五个动作现在都可以先了解要点再开始跟练；本机导入的自定义动作也会显示在这里，并以无识别伴练模式运行。";
/// Label of the first second-level tab.
pub const TAB_MY_PLAN: &str = "我的计划";
/// Label of the second second-level tab.
pub const TAB_ACTIONS: &str = "动作清单";
/// Notice after a template copy is activated.
pub const TEMPLATE_ENABLED_NOTICE: &str = "已启用内置模板，从第 1 训练日开始。";
/// Notice after saving a custom plan.
pub const PLAN_SAVED_NOTICE: &str = "自定义计划已保存到本机；在列表里点「启用」就会成为当前计划。";
/// Notice after copying a plan.
pub const PLAN_COPIED_NOTICE: &str = "已复制计划，副本的进度从第 1 天开始。";
/// Notice after pausing.
pub const PLAN_PAUSED_NOTICE: &str = "计划已暂停；进度停在原来的训练日，恢复后接着练。";
/// Notice after resuming.
pub const PLAN_RESUMED_NOTICE: &str = "计划已恢复，仍在原来的训练日继续。";
/// Notice after resetting progress.
pub const PLAN_RESET_NOTICE: &str = "计划进度已重置到第 1 天；本地训练记录没有变化，暂停状态保留。";
/// Notice after deleting a plan.
pub const PLAN_DELETED_NOTICE: &str = "计划已删除；本地训练记录全部保留。";
/// Notice when nothing can be persisted.
pub const PLAN_SAVE_FAILED_NOTICE: &str = "计划修改没能写入磁盘，本次只在当前运行中生效。";
/// Editor hint for a new plan.
pub const NEW_PLAN_HINT: &str = "先给计划起个名字，再为训练日添加动作；每个动作都能单独设置组数、目标次数、组间休息与重量备注。";
/// Editor hint for an existing plan.
pub const EDIT_PLAN_HINT: &str =
    "修改只影响计划本身与后续训练；历史记录、暂停状态和已完成的训练日都不会被删掉。";
/// Editor save label.
pub const SAVE_PLAN_LABEL: &str = "保存计划";
/// Editor hint when the 5-exercise day limit is reached.
pub const DAY_EXERCISE_LIMIT_HINT: &str = "每个训练日最多 5 个动作。";
/// Editor hint when only one day remains.
pub const LAST_DAY_HINT: &str = "计划至少需要一个训练日。";
/// Label of the empty custom-plan list.
pub const NO_CUSTOM_PLANS_COPY: &str =
    "还没有自定义计划。可以从零新建，也可以启用模板后再编辑副本。";

/// Which second-level tab the plan page shows.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlanTab {
    /// Plan overview, templates, custom plans and the day editor (#44).
    #[default]
    MyPlan,
    /// The five-action list delivered by #31.
    Actions,
}

impl PlanTab {
    /// Visible tab label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::MyPlan => TAB_MY_PLAN,
            Self::Actions => TAB_ACTIONS,
        }
    }
}

/// Marks a tab button.
#[derive(Component, Clone, Copy)]
struct PlanTabButton(PlanTab);

/// Marks a tab's content root so the display can be toggled without rebuilding.
#[derive(Component, Clone, Copy)]
struct PlanTabPanel(PlanTab);

/// Marker on the page root so a rebuild can despawn exactly this tree.
#[derive(Component)]
struct PlanPageRoot;

/// One destructive action waiting for its second confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PendingConfirm {
    Delete(String),
    Reset(String),
}

/// One page-level status line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PlanNotice {
    text: String,
    failed: bool,
}

impl PlanNotice {
    fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            failed: false,
        }
    }

    fn failed(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            failed: true,
        }
    }
}

/// The plan editor's working copy. It is only moved into the library on save.
#[derive(Debug, Clone)]
struct PlanEditor {
    plan: Plan,
    is_new: bool,
    error: Option<String>,
}

/// Page state: injected today, pending confirmation, notice and editor draft.
#[derive(Resource, Debug, Default)]
struct PlanPageState {
    today: String,
    pending_confirm: Option<PendingConfirm>,
    pending_custom_delete: Option<ExerciseId>,
    notice: Option<PlanNotice>,
    editor: Option<PlanEditor>,
}

/// Set by a click handler; the next update rebuilds the page tree once.
#[derive(Resource, Default)]
struct PlanPageRebuild(bool);

/// One non-editor page action.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
enum PlanAction {
    NewPlan,
    EnableTemplate(&'static str),
    Activate(String),
    Edit(String),
    Copy(String),
    Delete(String),
    ConfirmDelete,
    Reset(String),
    ConfirmReset,
    TogglePause(String),
    RestToday(String),
    StartDay(usize),
    DeleteCustom(ExerciseId),
    CancelCustomDelete,
    CancelConfirm,
    DismissNotice,
    DismissImportNotice,
}

/// One editor mutation.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
enum EditorAction {
    AddDay,
    RemoveDay(usize),
    AddExercise {
        day: usize,
        exercise: ExerciseId,
    },
    RemoveExercise {
        day: usize,
        exercise: ExerciseId,
    },
    AdjustSets {
        day: usize,
        exercise: ExerciseId,
        delta: i16,
    },
    AdjustReps {
        day: usize,
        exercise: ExerciseId,
        delta: i16,
    },
    AdjustRest {
        day: usize,
        exercise: ExerciseId,
        delta: i16,
    },
    Save,
    Cancel,
}

/// Marker on the plan-name text input.
#[derive(Component)]
struct PlanNameInput;

/// Marker on one exercise's weight-note text input.
#[derive(Component, Clone, Copy)]
struct WeightNoteInput {
    day: usize,
    exercise_id: ExerciseId,
}

pub fn plugin(app: &mut App) {
    app.init_resource::<PlanTab>()
        .init_resource::<PlanPageState>()
        .init_resource::<PlanPageRebuild>()
        .add_systems(OnEnter(Screen::Plan), setup)
        .add_systems(
            Update,
            (
                poll_motion_import_picker,
                rebuild_if_dirty,
                sync_tab_panels,
                sync_tab_buttons,
                sync_editor_inputs,
            )
                .run_if(in_state(Screen::Plan)),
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
    mut plans: ResMut<PlanLibraryResource>,
    custom: Res<CustomExercises>,
    import: Res<MotionImportState>,
    store: Res<SessionStoreResource>,
    mut page_state: ResMut<PlanPageState>,
    mut dirty: ResMut<PlanPageRebuild>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if !session.can_start_workout() {
        next_screen.set(Screen::SafetyGate);
        return;
    }
    let today = plan_view::today_string(home_data::local_today().0);
    if crate::plan_state::clear_stale_rest_dates(&mut plans.0, &today) {
        persist_plans(&plans.0, &store);
    }
    *page_state = PlanPageState {
        today,
        pending_confirm: None,
        pending_custom_delete: None,
        notice: None,
        editor: None,
    };
    dirty.0 = false;
    let root = spawn_plan_page(
        &mut commands,
        &page_state,
        &plans.0,
        &history.0,
        &custom,
        &import,
    );
    commands.entity(root).insert(PlanPageRoot);
}

#[allow(
    clippy::too_many_arguments,
    reason = "the rebuild needs the page state plus every resource the tree reads"
)]
fn rebuild_if_dirty(
    mut commands: Commands,
    mut dirty: ResMut<PlanPageRebuild>,
    mut state: ResMut<PlanPageState>,
    plans: Res<PlanLibraryResource>,
    history: Res<TrainingHistoryResource>,
    custom: Res<CustomExercises>,
    import: Res<MotionImportState>,
    session: Res<AppSession>,
    roots: Query<Entity, With<PlanPageRoot>>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if !dirty.0 {
        return;
    }
    dirty.0 = false;
    if !session.can_start_workout() {
        next_screen.set(Screen::SafetyGate);
        return;
    }
    for root in &roots {
        commands.entity(root).despawn();
    }
    state.today = plan_view::today_string(home_data::local_today().0);
    let root = spawn_plan_page(
        &mut commands,
        &state,
        &plans.0,
        &history.0,
        &custom,
        &import,
    );
    commands.entity(root).insert(PlanPageRoot);
}

fn spawn_plan_page(
    commands: &mut Commands,
    state: &PlanPageState,
    library: &PlanLibrary,
    history: &raiden_history::TrainingHistory,
    custom: &CustomExercises,
    import: &MotionImportState,
) -> Entity {
    let cards = exercise_catalog::action_cards(history);
    let custom_cards = exercise_catalog::custom_action_cards(history, custom);
    shell::spawn_page(commands, NavSection::Plan, Screen::Plan, |page| {
        page.spawn(header());
        page.spawn(tab_bar(PlanTab::MyPlan));
        page.spawn(my_plan_panel(state, library))
            .with_children(|panel| spawn_my_plan_content(panel, state, library, custom));
        page.spawn(actions_panel(custom)).with_children(|panel| {
            spawn_custom_warnings(panel, custom);
            spawn_custom_confirm(panel, state);
            spawn_custom_notice(panel, state);
            spawn_import_notice(panel, import);
            spawn_card_grid(panel, &cards, &custom_cards, state);
        });
        page.spawn(ui::paragraph(
            "所有计划、进度与训练记录只保存在本机；切换或删除计划都不会删除历史记录。",
            13.0,
            theme::TEXT_FAINT,
        ));
    })
}

fn header() -> impl Bundle {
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
                    ui::text("运动计划", 32.0, theme::TEXT_PRIMARY),
                    ui::text(
                        "按自己的节奏安排训练日；漏练就顺延，没有打卡压力。",
                        15.0,
                        theme::TEXT_MUTED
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

fn tab_bar(active: PlanTab) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            column_gap: px(8),
            padding: UiRect::all(px(6)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(14)),
            ..default()
        },
        BackgroundColor(theme::SURFACE),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            tab_button(PlanTab::MyPlan, active),
            tab_button(PlanTab::Actions, active),
        ],
    )
}

fn tab_button(tab: PlanTab, active: PlanTab) -> impl Bundle {
    let palette = if tab == active {
        ui::ButtonPalette::primary()
    } else {
        ui::ButtonPalette::secondary()
    };
    (
        ui::button(tab.label(), 16.0, palette, px(180)),
        PlanTabButton(tab),
        observe(move |_: On<PointerClick>, mut current: ResMut<PlanTab>| {
            if *current != tab {
                *current = tab;
            }
        }),
    )
}

fn my_plan_panel(_state: &PlanPageState, _library: &PlanLibrary) -> impl Bundle {
    (
        PlanTabPanel(PlanTab::MyPlan),
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(18),
            display: Display::Flex,
            ..default()
        },
    )
}

fn actions_panel(custom: &CustomExercises) -> impl Bundle {
    let custom_hint = if custom.list().is_empty() {
        String::new()
    } else {
        format!(
            "本机自定义动作 {} 个：{}",
            custom.list().len(),
            custom
                .list()
                .iter()
                .map(|loaded| loaded.metadata.name_zh.as_str())
                .collect::<Vec<_>>()
                .join("、")
        )
    };
    (
        PlanTabPanel(PlanTab::Actions),
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(16),
            display: Display::None,
            ..default()
        },
        children![(
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(6),
                ..default()
            },
            children![
                ui::text("动作清单", 24.0, theme::TEXT_PRIMARY),
                ui::paragraph(ACTIONS_INTRO, 14.0, theme::TEXT_MUTED),
                ui::paragraph(custom_hint, 13.0, theme::ACCENT),
                (
                    Node {
                        width: percent(100),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: px(12),
                        flex_wrap: FlexWrap::Wrap,
                        row_gap: px(8),
                        padding: UiRect::top(px(4)),
                        ..default()
                    },
                    children![
                        (
                            ui::button(
                                crate::video_import::VIDEO_IMPORT_BUTTON_LABEL,
                                14.0,
                                ui::ButtonPalette::primary(),
                                px(196)
                            ),
                            observe(
                                |_: On<PointerClick>, mut next_screen: ResMut<NextState<Screen>>| {
                                    next_screen.set(Screen::VideoImport);
                                },
                            ),
                        ),
                        (
                            ui::button(
                                motion_import::IMPORT_BUTTON_LABEL,
                                14.0,
                                ui::ButtonPalette::secondary(),
                                px(196)
                            ),
                            observe(
                                |_: On<PointerClick>,
                                 mut picker: ResMut<MotionImportPicker>,
                                 mut import: ResMut<MotionImportState>| {
                                    import.begin_picking();
                                    picker.open();
                                },
                            ),
                        ),
                        ui::flex_paragraph(
                            motion_import::IMPORT_HINT,
                            12.5,
                            theme::TEXT_MUTED
                        ),
                    ],
                ),
            ],
        ),],
    )
}

fn spawn_custom_warnings(parent: &mut ChildSpawnerCommands<'_>, custom: &CustomExercises) {
    for warning in custom.warnings() {
        parent.spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(4),
                padding: UiRect::all(px(12)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(10)),
                ..default()
            },
            BackgroundColor(theme::WARNING_SURFACE),
            BorderColor::all(Color::srgb(0.29, 0.23, 0.13)),
            children![ui::paragraph(warning.clone(), 13.0, theme::WARNING)],
        ));
    }
}

fn spawn_custom_confirm(parent: &mut ChildSpawnerCommands<'_>, state: &PlanPageState) {
    let Some(exercise) = state.pending_custom_delete else {
        return;
    };
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(8),
                padding: UiRect::all(px(14)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(12)),
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::ACCENT_DARK),
        ))
        .with_children(|card| {
            card.spawn(ui::paragraph(
                exercise_catalog::CUSTOM_DELETE_CONFIRM,
                13.5,
                theme::TEXT_PRIMARY,
            ));
            card.spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    column_gap: px(8),
                    ..default()
                },
                children![
                    (
                        ui::button("确认删除", 13.0, ui::ButtonPalette::danger(), px(120),),
                        PlanAction::DeleteCustom(exercise),
                        observe(on_plan_action),
                    ),
                    (
                        ui::button("取消", 13.0, ui::ButtonPalette::secondary(), px(96)),
                        PlanAction::CancelCustomDelete,
                        observe(on_plan_action),
                    ),
                ],
            ));
        });
}

fn spawn_custom_notice(parent: &mut ChildSpawnerCommands<'_>, state: &PlanPageState) {
    if state.editor.is_some() {
        return;
    }
    if let Some(notice) = &state.notice {
        spawn_notice(parent, notice);
    }
}

fn spawn_import_notice(parent: &mut ChildSpawnerCommands<'_>, import: &MotionImportState) {
    let Some(notice) = import.notice() else {
        return;
    };
    let text_color = if notice.is_error {
        theme::DANGER
    } else {
        theme::ACCENT
    };
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: px(10),
                padding: UiRect::all(px(12)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(10)),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(theme::SURFACE_ALT),
            BorderColor::all(text_color),
        ))
        .with_children(|row| {
            row.spawn(ui::flex_paragraph(notice.text.clone(), 13.0, text_color));
            row.spawn((
                ui::button("关闭提示", 12.5, ui::ButtonPalette::secondary(), px(96)),
                PlanAction::DismissImportNotice,
                observe(on_plan_action),
            ));
        });
}

fn spawn_my_plan_content(
    parent: &mut ChildSpawnerCommands<'_>,
    state: &PlanPageState,
    library: &PlanLibrary,
    custom: &CustomExercises,
) {
    if let Some(editor) = &state.editor {
        spawn_editor(parent, editor, custom);
        return;
    }
    spawn_active_card(parent, state, library);
    if state.pending_confirm.is_some() {
        spawn_confirm(parent, state, library);
    }
    if let Some(notice) = &state.notice {
        spawn_notice(parent, notice);
    }
    spawn_templates(parent, library);
    spawn_custom_plans(parent, library);
    spawn_days(parent, library, custom);
}

fn card() -> impl Bundle {
    (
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
    )
}

fn section_header(title: &str, hint: &str) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(4),
            ..default()
        },
        children![
            ui::text(title, 22.0, theme::TEXT_PRIMARY),
            ui::paragraph(hint, 13.0, theme::TEXT_MUTED),
        ],
    )
}

fn pill(label: impl Into<String>, color: Color, surface: Color) -> impl Bundle {
    (
        Node {
            padding: UiRect::axes(px(9), px(3)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(999)),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(surface),
        BorderColor::all(theme::SURFACE_BORDER),
        children![ui::text(label, 12.0, color)],
    )
}

fn spawn_active_card(
    parent: &mut ChildSpawnerCommands<'_>,
    state: &PlanPageState,
    library: &PlanLibrary,
) {
    let Some(plan) = library.active_plan() else {
        parent.spawn(card()).with_children(|card| {
            card.spawn(ui::text("当前计划", 15.0, theme::TEXT_MUTED));
            card.spawn(ui::paragraph(
                plan_view::NO_ACTIVE_PLAN_COPY,
                16.0,
                theme::TEXT_PRIMARY,
            ));
        });
        return;
    };
    let progress = library.progress_for(&plan.id);
    let completed = progress.map_or(0, |progress| progress.completed_count());
    let total = plan.days.len();
    let paused = progress.is_some_and(|progress| progress.paused());
    let rest_today = library.is_rest_day(&plan.id, &state.today);

    parent.spawn(card()).with_children(|card| {
        card.spawn(Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(10),
            ..default()
        })
        .with_children(|row| {
            row.spawn(ui::text(plan.name.clone(), 26.0, theme::TEXT_PRIMARY));
            row.spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: px(8),
                ..default()
            })
            .with_children(|pills| {
                if paused {
                    pills.spawn(pill("已暂停", theme::WARNING, theme::SURFACE_ALT));
                }
                if rest_today {
                    pills.spawn(pill("今天休息", theme::ACCENT, theme::SURFACE_ALT));
                }
                pills.spawn(pill("当前计划", theme::ACCENT, theme::SURFACE_ALT));
            });
        });
        if !plan.description_zh.is_empty() {
            card.spawn(ui::paragraph(
                plan.description_zh.clone(),
                14.0,
                theme::TEXT_MUTED,
            ));
        }
        card.spawn(ui::text(
            plan_view::progress_label(completed, total),
            18.0,
            theme::ACCENT,
        ));
        if let Some(progress) = progress
            && plan.repeats
            && progress.completed_cycles() > 0
        {
            card.spawn(ui::text(
                format!("已完成 {} 个循环", progress.completed_cycles()),
                13.0,
                theme::TEXT_MUTED,
            ));
        }
        card.spawn((
            Node {
                width: percent(100),
                height: px(8),
                border_radius: BorderRadius::all(px(999)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(theme::SURFACE_ALT),
            children![(
                Node {
                    width: percent(plan_view::progress_ratio(completed, total) * 100.0),
                    height: percent(100),
                    border_radius: BorderRadius::all(px(999)),
                    ..default()
                },
                BackgroundColor(theme::ACCENT),
            )],
        ));
        card.spawn(ui::text(
            plan_view::plan_shape_label(plan),
            13.0,
            theme::TEXT_FAINT,
        ));
        card.spawn(ui::divider());
        card.spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(8),
            row_gap: px(8),
            ..default()
        })
        .with_children(|row| {
            let (pause_label, pause_palette) = if paused {
                ("恢复计划", ui::ButtonPalette::primary())
            } else {
                ("暂停计划", ui::ButtonPalette::secondary())
            };
            row.spawn((
                ui::button(pause_label, 14.0, pause_palette, px(150)),
                PlanAction::TogglePause(plan.id.clone()),
                observe(on_plan_action),
            ));
            row.spawn((
                ui::button("重置进度", 14.0, ui::ButtonPalette::secondary(), px(150)),
                PlanAction::Reset(plan.id.clone()),
                observe(on_plan_action),
            ));
            let rest_palette = ui::ButtonPalette::secondary();
            row.spawn((
                ui::button(
                    if rest_today {
                        "今天已是休息日"
                    } else {
                        plan_view::REST_DAY_BUTTON
                    },
                    14.0,
                    rest_palette,
                    px(180),
                ),
                PlanAction::RestToday(plan.id.clone()),
                observe(on_plan_action),
            ));
        });
        if rest_today {
            card.spawn(ui::paragraph(
                plan_view::REST_DAY_HINT,
                13.0,
                theme::TEXT_MUTED,
            ));
        }
        card.spawn(ui::text(
            "暂停、重置或切换计划都不会删除本地训练记录。",
            12.5,
            theme::TEXT_FAINT,
        ));
    });
}

fn spawn_confirm(
    parent: &mut ChildSpawnerCommands<'_>,
    state: &PlanPageState,
    library: &PlanLibrary,
) {
    let Some(pending) = &state.pending_confirm else {
        return;
    };
    let (title, hint, confirm_action, confirm_label) = match pending {
        PendingConfirm::Delete(_id) => (
            plan_view::DELETE_CONFIRM_TITLE,
            plan_view::DELETE_CONFIRM_HINT,
            PlanAction::ConfirmDelete,
            "确认删除",
        ),
        PendingConfirm::Reset(_id) => (
            plan_view::RESET_CONFIRM_TITLE,
            plan_view::RESET_CONFIRM_HINT,
            PlanAction::ConfirmReset,
            "确认重置",
        ),
    };
    let name = match pending {
        PendingConfirm::Delete(id) | PendingConfirm::Reset(id) => library
            .plan(id)
            .map(|plan| plan.name.clone())
            .unwrap_or_default(),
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
            card.spawn(ui::text(
                format!("{title} 「{name}」"),
                18.0,
                theme::TEXT_PRIMARY,
            ));
            card.spawn(ui::paragraph(hint, 13.0, theme::TEXT_MUTED));
            card.spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: px(10),
                ..default()
            })
            .with_children(|row| {
                row.spawn((
                    ui::button(confirm_label, 14.0, ui::ButtonPalette::secondary(), px(140)),
                    confirm_action,
                    observe(on_plan_action),
                ));
                row.spawn((
                    ui::button("先不处理", 14.0, ui::ButtonPalette::secondary(), px(140)),
                    PlanAction::CancelConfirm,
                    observe(on_plan_action),
                ));
            });
        });
}

fn spawn_notice(parent: &mut ChildSpawnerCommands<'_>, notice: &PlanNotice) {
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
                PlanAction::DismissNotice,
                observe(on_plan_action),
            ));
        });
}

fn spawn_templates(parent: &mut ChildSpawnerCommands<'_>, library: &PlanLibrary) {
    parent.spawn(section_header("内置模板", plan_view::TEMPLATE_HINT));
    parent
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(12),
            row_gap: px(12),
            align_items: AlignItems::Stretch,
            ..default()
        })
        .with_children(|grid| {
            let templates = [
                (
                    raiden_plan::BUILTIN_SQUAT_7D_ID,
                    raiden_plan::builtin_template(raiden_plan::BUILTIN_SQUAT_7D_ID),
                ),
                (
                    raiden_plan::BUILTIN_LOWER_WEEKLY_ID,
                    raiden_plan::builtin_template(raiden_plan::BUILTIN_LOWER_WEEKLY_ID),
                ),
                (
                    raiden_plan::BUILTIN_FULLBODY_CIRCUIT_ID,
                    raiden_plan::builtin_template(raiden_plan::BUILTIN_FULLBODY_CIRCUIT_ID),
                ),
            ];
            for (template_id, template) in templates {
                let Some(template) = template else {
                    continue;
                };
                let enabled = library
                    .plans()
                    .iter()
                    .any(|plan| plan.source_template_id.as_deref() == Some(template_id));
                grid.spawn(template_card(template, template_id, enabled));
            }
        });
}

fn template_card(template: Plan, template_id: &'static str, enabled: bool) -> impl Bundle {
    (
        Node {
            flex_grow: 1.0,
            flex_basis: px(300),
            min_width: px(280),
            max_width: px(520),
            flex_direction: FlexDirection::Column,
            row_gap: px(8),
            padding: UiRect::all(px(18)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(16)),
            ..default()
        },
        BackgroundColor(theme::SURFACE),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            (
                Node {
                    width: percent(100),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: px(8),
                    ..default()
                },
                children![
                    ui::text(template.name.clone(), 19.0, theme::TEXT_PRIMARY),
                    pill(
                        if enabled { "已启用" } else { "零配置" },
                        if enabled {
                            theme::ACCENT
                        } else {
                            theme::TEXT_MUTED
                        },
                        theme::SURFACE_ALT
                    ),
                ],
            ),
            ui::paragraph(template.description_zh.clone(), 13.0, theme::TEXT_MUTED),
            ui::text(
                plan_view::plan_shape_label(&template),
                13.0,
                theme::TEXT_FAINT,
            ),
            ui::paragraph(template_day_preview(&template), 12.5, theme::TEXT_FAINT),
            (
                ui::button(
                    if enabled {
                        "再启用一份副本"
                    } else {
                        "一键启用"
                    },
                    14.0,
                    ui::ButtonPalette::primary(),
                    percent(100),
                ),
                PlanAction::EnableTemplate(template_id),
                observe(on_plan_action),
            ),
        ],
    )
}

fn template_day_preview(template: &Plan) -> String {
    let first = template.days.first();
    first.map_or_else(
        || "还没有训练日".to_string(),
        |day| {
            let names: Vec<&str> = day
                .exercises
                .iter()
                .map(|slot| slot.exercise_id.spec().name_zh)
                .collect();
            format!(
                "第 1 训练日：{} · {}",
                names.join(" + "),
                estimate_for_day(day)
            )
        },
    )
}

fn estimate_for_day(day: &PlanDay) -> String {
    plan_view::estimate_label(day)
}

fn spawn_custom_plans(parent: &mut ChildSpawnerCommands<'_>, library: &PlanLibrary) {
    parent
        .spawn(Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::End,
            column_gap: px(12),
            ..default()
        })
        .with_children(|row| {
            row.spawn(Node {
                flex_grow: 1.0,
                flex_direction: FlexDirection::Column,
                row_gap: px(4),
                ..default()
            })
            .with_children(|heading| {
                heading.spawn(ui::text(
                    plan_view::CUSTOM_PLANS_TITLE,
                    22.0,
                    theme::TEXT_PRIMARY,
                ));
                heading.spawn(ui::paragraph(
                    plan_view::CUSTOM_PLANS_HINT,
                    13.0,
                    theme::TEXT_MUTED,
                ));
            });
            row.spawn((
                ui::button("新建计划", 14.0, ui::ButtonPalette::primary(), px(150)),
                PlanAction::NewPlan,
                observe(on_plan_action),
            ));
        });
    if library.is_empty() {
        parent.spawn(ui::paragraph(NO_CUSTOM_PLANS_COPY, 14.0, theme::TEXT_MUTED));
        return;
    }
    parent.spawn(card()).with_children(|list| {
        for (index, plan) in library.plans().iter().enumerate() {
            if index > 0 {
                list.spawn(ui::divider());
            }
            spawn_plan_row(list, plan, library);
        }
    });
}

fn spawn_plan_row(parent: &mut ChildSpawnerCommands<'_>, plan: &Plan, library: &PlanLibrary) {
    let active = library.active_plan_id() == Some(plan.id.as_str());
    let progress = library.progress_for(&plan.id);
    let completed = progress.map_or(0, |progress| progress.completed_count());
    let paused = progress.is_some_and(|progress| progress.paused());
    parent
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(8),
            ..default()
        })
        .with_children(|row| {
            row.spawn(Node {
                width: percent(100),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: px(10),
                ..default()
            })
            .with_children(|title| {
                title.spawn(ui::text(plan.name.clone(), 18.0, theme::TEXT_PRIMARY));
                title
                    .spawn(Node {
                        flex_direction: FlexDirection::Row,
                        column_gap: px(8),
                        ..default()
                    })
                    .with_children(|pills| {
                        if active {
                            pills.spawn(pill("当前计划", theme::ACCENT, theme::SURFACE_ALT));
                        }
                        if paused {
                            pills.spawn(pill("已暂停", theme::WARNING, theme::SURFACE_ALT));
                        }
                    });
            });
            row.spawn(ui::text(
                format!(
                    "{} · {}",
                    plan_view::plan_shape_label(plan),
                    plan_view::progress_label(completed, plan.days.len())
                ),
                13.0,
                theme::TEXT_MUTED,
            ));
            row.spawn(Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                column_gap: px(8),
                row_gap: px(8),
                ..default()
            })
            .with_children(|actions| {
                if !active {
                    actions.spawn((
                        ui::button("启用", 13.0, ui::ButtonPalette::primary(), px(96)),
                        PlanAction::Activate(plan.id.clone()),
                        observe(on_plan_action),
                    ));
                }
                actions.spawn((
                    ui::button("编辑", 13.0, ui::ButtonPalette::secondary(), px(96)),
                    PlanAction::Edit(plan.id.clone()),
                    observe(on_plan_action),
                ));
                actions.spawn((
                    ui::button("复制", 13.0, ui::ButtonPalette::secondary(), px(96)),
                    PlanAction::Copy(plan.id.clone()),
                    observe(on_plan_action),
                ));
                actions.spawn((
                    ui::button("删除", 13.0, ui::ButtonPalette::secondary(), px(96)),
                    PlanAction::Delete(plan.id.clone()),
                    observe(on_plan_action),
                ));
            });
        });
}

fn spawn_days(
    parent: &mut ChildSpawnerCommands<'_>,
    library: &PlanLibrary,
    custom: &CustomExercises,
) {
    let Some(plan) = library.active_plan() else {
        return;
    };
    let paused = library
        .progress_for(&plan.id)
        .is_some_and(|progress| progress.paused());
    parent.spawn(section_header(
        "训练日",
        "已完成 / 今日待练 / 后续 / 已跳过会标在每张卡片上；任意一天都可以补练。",
    ));
    for (day_index, day) in plan.days.iter().enumerate() {
        spawn_day_card(parent, plan, day, day_index, library, paused, custom);
    }
    if library.is_finished(&plan.id) {
        parent.spawn(ui::paragraph(
            "这套计划已经全部完成。可以在顶部重置进度后重新开始。",
            14.0,
            theme::ACCENT,
        ));
    }
}

fn spawn_day_card(
    parent: &mut ChildSpawnerCommands<'_>,
    plan: &Plan,
    day: &PlanDay,
    day_index: usize,
    library: &PlanLibrary,
    paused: bool,
    custom: &CustomExercises,
) {
    let status = library
        .day_card_status(&plan.id, day_index)
        .unwrap_or(DayCardStatus::Upcoming);
    let block = plan_view::day_start_block_with(day, |id| {
        if id.is_custom() {
            custom.contains(id)
        } else {
            id.spec().has_analyzer
        }
    });
    parent.spawn(card()).with_children(|card| {
        card.spawn(Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(10),
            ..default()
        })
        .with_children(|row| {
            row.spawn(ui::text(
                plan_view::day_title(day_index),
                20.0,
                theme::TEXT_PRIMARY,
            ));
            row.spawn(pill(
                plan_view::day_status_label(status),
                status_color(status),
                theme::SURFACE_ALT,
            ));
        });

        for slot in &day.exercises {
            card.spawn(Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(2),
                ..default()
            })
            .with_children(|exercise| {
                exercise.spawn(ui::text(
                    custom.name_zh(slot.exercise_id),
                    16.0,
                    theme::TEXT_PRIMARY,
                ));
                exercise.spawn(ui::text(
                    format!(
                        "{} · {}",
                        plan_view::exercise_line(slot),
                        plan_view::rest_line(slot)
                    ),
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
        card.spawn(ui::text(estimate_for_day(day), 13.0, theme::ACCENT));

        let enabled = block.is_none() && !paused;
        let mut button = card.spawn((
            ui::button(
                if paused {
                    "计划已暂停"
                } else {
                    plan_view::day_start_label(status)
                },
                14.0,
                if enabled {
                    ui::ButtonPalette::primary()
                } else {
                    ui::ButtonPalette::secondary()
                },
                percent(100),
            ),
            PlanAction::StartDay(day_index),
            observe(on_plan_action),
        ));
        if !enabled {
            button.insert(InteractionDisabled);
        }
        if paused {
            card.spawn(ui::paragraph(
                "恢复计划后才能开始训练；恢复后仍在同一训练日。",
                12.5,
                theme::TEXT_MUTED,
            ));
        } else if let Some(block) = block {
            card.spawn(ui::paragraph(
                plan_view::day_start_hint(block),
                12.5,
                theme::TEXT_MUTED,
            ));
        } else if matches!(status, DayCardStatus::Skipped) {
            card.spawn(ui::paragraph(
                plan_view::SKIPPED_DAY_HINT,
                12.5,
                theme::TEXT_MUTED,
            ));
        }
    });
}

const fn status_color(status: DayCardStatus) -> Color {
    match status {
        DayCardStatus::Completed => theme::ACCENT,
        DayCardStatus::Next => theme::WARNING,
        DayCardStatus::Upcoming => theme::TEXT_MUTED,
        DayCardStatus::Skipped => theme::TEXT_FAINT,
    }
}

fn spawn_editor(
    parent: &mut ChildSpawnerCommands<'_>,
    editor: &PlanEditor,
    custom: &CustomExercises,
) {
    parent.spawn(card()).with_children(|card| {
        card.spawn(Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|row| {
            row.spawn(ui::text(
                if editor.is_new {
                    "新建自定义计划"
                } else {
                    "编辑自定义计划"
                },
                24.0,
                theme::TEXT_PRIMARY,
            ));
            row.spawn((
                ui::button("取消", 13.0, ui::ButtonPalette::secondary(), px(96)),
                EditorAction::Cancel,
                observe(on_editor_action),
            ));
        });
        card.spawn(ui::paragraph(
            if editor.is_new {
                NEW_PLAN_HINT
            } else {
                EDIT_PLAN_HINT
            },
            13.0,
            theme::TEXT_MUTED,
        ));

        card.spawn(ui::text("计划名称", 14.0, theme::TEXT_MUTED));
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
            EditableText::new(editor.plan.name.clone()),
            TextFont {
                font: crate::font::ui_font(),
                font_size: FontSize::Px(15.0),
                ..default()
            },
            TextColor(theme::TEXT_PRIMARY),
            TextLayout::new(Justify::Left, LineBreak::AnyCharacter),
            PlanNameInput,
        ));

        for (day_index, day) in editor.plan.days.iter().enumerate() {
            spawn_editor_day(card, editor, day, day_index, custom);
        }
        card.spawn((
            ui::button("添加训练日", 14.0, ui::ButtonPalette::secondary(), px(170)),
            EditorAction::AddDay,
            observe(on_editor_action),
        ));
        if let Some(error) = &editor.error {
            card.spawn((
                ui::paragraph(error.clone(), 13.0, theme::DANGER),
                TextLayout::new(Justify::Left, LineBreak::AnyCharacter),
            ));
        }
        card.spawn(ui::divider());
        card.spawn((
            ui::button(
                SAVE_PLAN_LABEL,
                16.0,
                ui::ButtonPalette::primary(),
                percent(100),
            ),
            EditorAction::Save,
            observe(on_editor_action),
        ));
    });
}

fn spawn_editor_day(
    parent: &mut ChildSpawnerCommands<'_>,
    editor: &PlanEditor,
    day: &PlanDay,
    day_index: usize,
    custom: &CustomExercises,
) {
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                padding: UiRect::all(px(14)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(12)),
                ..default()
            },
            BackgroundColor(theme::SURFACE_ALT),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|block| {
            block
                .spawn(Node {
                    width: percent(100),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|row| {
                    row.spawn(ui::text(
                        plan_view::day_title(day_index),
                        17.0,
                        theme::TEXT_PRIMARY,
                    ));
                    if editor.plan.days.len() > 1 {
                        row.spawn((
                            ui::button(
                                "删除这一训练日",
                                12.5,
                                ui::ButtonPalette::secondary(),
                                px(150),
                            ),
                            EditorAction::RemoveDay(day_index),
                            observe(on_editor_action),
                        ));
                    } else {
                        row.spawn(ui::text(LAST_DAY_HINT, 12.0, theme::TEXT_FAINT));
                    }
                });
            for slot in &day.exercises {
                spawn_editor_slot(block, slot, day_index, custom);
            }
            if day.exercises.len() >= MAX_EXERCISES_PER_DAY {
                block.spawn(ui::text(DAY_EXERCISE_LIMIT_HINT, 12.0, theme::TEXT_FAINT));
            } else {
                block
                    .spawn(Node {
                        flex_direction: FlexDirection::Row,
                        flex_wrap: FlexWrap::Wrap,
                        column_gap: px(6),
                        row_gap: px(6),
                        ..default()
                    })
                    .with_children(|buttons| {
                        let custom_ids = custom.list().iter().map(|loaded| loaded.metadata.id);
                        for exercise in ExerciseId::ALL.into_iter().chain(custom_ids) {
                            if day.exercise(exercise).is_some() {
                                continue;
                            }
                            buttons.spawn((
                                ui::button(
                                    format!("添加 {}", custom.name_zh(exercise)),
                                    12.0,
                                    ui::ButtonPalette::secondary(),
                                    px(190),
                                ),
                                EditorAction::AddExercise {
                                    day: day_index,
                                    exercise,
                                },
                                observe(on_editor_action),
                            ));
                        }
                    });
            }
        });
}

fn spawn_editor_slot(
    parent: &mut ChildSpawnerCommands<'_>,
    slot: &PlanExercise,
    day_index: usize,
    custom: &CustomExercises,
) {
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(6),
                padding: UiRect::all(px(12)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(10)),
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
            .with_children(|row| {
                row.spawn(ui::text(
                    custom.name_zh(slot.exercise_id),
                    16.0,
                    theme::TEXT_PRIMARY,
                ));
                row.spawn((
                    ui::button("移除", 12.0, ui::ButtonPalette::secondary(), px(80)),
                    EditorAction::RemoveExercise {
                        day: day_index,
                        exercise: slot.exercise_id,
                    },
                    observe(on_editor_action),
                ));
            });
            spawn_editor_stepper(
                card,
                "组数",
                format!("{} 组", slot.sets),
                "范围 1–5 组".to_string(),
                EditorAction::AdjustSets {
                    day: day_index,
                    exercise: slot.exercise_id,
                    delta: -1,
                },
                EditorAction::AdjustSets {
                    day: day_index,
                    exercise: slot.exercise_id,
                    delta: 1,
                },
            );
            let range = custom.rep_range(slot.exercise_id);
            spawn_editor_stepper(
                card,
                "目标有效次数",
                format!("{} 次", slot.target_reps),
                format!("范围 {}–{} 次", range.min, range.max),
                EditorAction::AdjustReps {
                    day: day_index,
                    exercise: slot.exercise_id,
                    delta: -1,
                },
                EditorAction::AdjustReps {
                    day: day_index,
                    exercise: slot.exercise_id,
                    delta: 1,
                },
            );
            spawn_editor_stepper(
                card,
                "组间休息",
                format!("{} 秒", slot.rest_seconds),
                "范围 60–90 秒".to_string(),
                EditorAction::AdjustRest {
                    day: day_index,
                    exercise: slot.exercise_id,
                    delta: -5,
                },
                EditorAction::AdjustRest {
                    day: day_index,
                    exercise: slot.exercise_id,
                    delta: 5,
                },
            );
            card.spawn(ui::text(
                "个人哑铃重量备注（可选，例如：当前用 4 kg）",
                12.0,
                theme::TEXT_MUTED,
            ));
            card.spawn((
                Node {
                    width: percent(100),
                    min_height: px(42),
                    padding: UiRect::axes(px(10), px(8)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(8)),
                    ..default()
                },
                BackgroundColor(theme::SURFACE_ALT),
                BorderColor::all(theme::SURFACE_BORDER),
                TextInput,
                EditableText::new(slot.weight_note.clone().unwrap_or_default()),
                TextFont {
                    font: crate::font::ui_font(),
                    font_size: FontSize::Px(13.0),
                    ..default()
                },
                TextColor(theme::TEXT_PRIMARY),
                TextLayout::new(Justify::Left, LineBreak::AnyCharacter),
                WeightNoteInput {
                    day: day_index,
                    exercise_id: slot.exercise_id,
                },
            ));
        });
}

fn spawn_editor_stepper(
    parent: &mut ChildSpawnerCommands<'_>,
    label: &'static str,
    value: String,
    range: String,
    minus: EditorAction,
    plus: EditorAction,
) {
    parent
        .spawn(Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(10),
            ..default()
        })
        .with_children(|row| {
            row.spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(1),
                ..default()
            })
            .with_children(|column| {
                column.spawn(ui::text(label, 13.0, theme::TEXT_MUTED));
                column.spawn(ui::text(range, 11.5, theme::TEXT_FAINT));
            });
            row.spawn(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: px(8),
                ..default()
            })
            .with_children(|controls| {
                controls.spawn((
                    ui::stepper_button("-", ui::ButtonPalette::secondary()),
                    minus,
                    observe(on_editor_action),
                ));
                controls.spawn(ui::text(value, 16.0, theme::ACCENT));
                controls.spawn((
                    ui::stepper_button("+", ui::ButtonPalette::secondary()),
                    plus,
                    observe(on_editor_action),
                ));
            });
        });
}

fn spawn_card_grid(
    parent: &mut ChildSpawnerCommands<'_>,
    cards: &[ActionCard],
    custom_cards: &[CustomActionCard],
    state: &PlanPageState,
) {
    parent
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(14),
            row_gap: px(14),
            align_items: AlignItems::Stretch,
            ..default()
        })
        .with_children(|grid| {
            for card in cards {
                if card.trainable {
                    grid.spawn(available_card(*card));
                } else {
                    grid.spawn(locked_card(*card));
                }
            }
            for card in custom_cards {
                grid.spawn(custom_action_card(
                    card.clone(),
                    state.pending_custom_delete == Some(card.exercise),
                ));
            }
        });
}

fn custom_action_card(card: CustomActionCard, confirming_delete: bool) -> impl Bundle {
    let exercise = card.exercise;
    let name = card.name_zh.clone();
    let meta = exercise_catalog::custom_meta_label(&card);
    let defaults = exercise_catalog::custom_defaults_label(&card);
    let completed = format!("累计完成次数 {}", card.completed_runs);
    let notice = if card.camera_counting {
        exercise_catalog::CUSTOM_CAMERA_NOTICE
    } else {
        exercise_catalog::CUSTOM_DEMO_ONLY_NOTICE
    };
    let tips = if card.tips_zh.is_empty() {
        "暂无要点文案；可以直接打开 3D 详情观看示范。".to_string()
    } else {
        card.tips_zh.join(" · ")
    };
    (
        Node {
            flex_grow: 1.0,
            flex_basis: px(280),
            min_width: px(260),
            max_width: px(480),
            flex_direction: FlexDirection::Column,
            row_gap: px(8),
            padding: UiRect::all(px(18)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(16)),
            ..default()
        },
        BackgroundColor(theme::SURFACE),
        BorderColor::all(if confirming_delete {
            theme::ACCENT_DARK
        } else {
            theme::SURFACE_BORDER
        }),
        children![
            (
                Node {
                    width: percent(100),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: px(8),
                    ..default()
                },
                children![
                    ui::text(name, 20.0, theme::TEXT_PRIMARY),
                    pill(
                        exercise_catalog::CUSTOM_TAG,
                        theme::ACCENT,
                        theme::SURFACE_ALT
                    ),
                ],
            ),
            ui::text(meta, 14.0, theme::TEXT_MUTED),
            ui::text(defaults, 14.0, theme::TEXT_MUTED),
            ui::text(completed, 14.0, theme::ACCENT),
            ui::paragraph(tips, 12.5, theme::TEXT_FAINT),
            ui::paragraph(notice, 12.5, theme::TEXT_MUTED),
            (
                Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    column_gap: px(8),
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: px(8),
                    ..default()
                },
                children![
                    (
                        ui::button(
                            "打开 3D 详情 →",
                            13.0,
                            ui::ButtonPalette::primary(),
                            px(132),
                        ),
                        observe(
                            move |_: On<PointerClick>,
                                  mut detail: ResMut<ExerciseDetailState>,
                                  mut next_screen: ResMut<NextState<Screen>>| {
                                detail.select(exercise);
                                next_screen.set(Screen::ExerciseDetail);
                            },
                        ),
                    ),
                    custom_delete_button(exercise, confirming_delete),
                ],
            ),
        ],
    )
}

fn custom_delete_button(exercise: ExerciseId, confirming_delete: bool) -> impl Bundle {
    let label = if confirming_delete {
        "确认删除"
    } else {
        exercise_catalog::CUSTOM_DELETE_LABEL
    };
    let palette = if confirming_delete {
        ui::ButtonPalette::danger()
    } else {
        ui::ButtonPalette::secondary()
    };
    (
        ui::button(label, 13.0, palette, px(150)),
        PlanAction::DeleteCustom(exercise),
        observe(on_plan_action),
    )
}

fn available_card(card: ActionCard) -> impl Bundle {
    (
        Button,
        Pickable::default(),
        Hovered::default(),
        card_node(),
        BackgroundColor(theme::SURFACE),
        BorderColor::all(theme::SURFACE_BORDER),
        observe(
            move |_: On<PointerClick>,
                  mut detail: ResMut<ExerciseDetailState>,
                  mut next_screen: ResMut<NextState<Screen>>| {
                detail.select(card.exercise);
                next_screen.set(Screen::ExerciseDetail);
            },
        ),
        children![card_body(card)],
    )
}

/// Locked cards keep the shared button shape so the disabled state reads as a
/// button, but `InteractionDisabled` removes hover/press feedback and this
/// card never carries a click observer.
fn locked_card(card: ActionCard) -> impl Bundle {
    (
        Button,
        Pickable::default(),
        Hovered::default(),
        ui::ButtonPalette::secondary(),
        InteractionDisabled,
        card_node(),
        BackgroundColor(theme::SURFACE_ALT),
        BorderColor::all(theme::SURFACE_BORDER),
        children![card_body(card)],
    )
}

fn card_node() -> Node {
    Node {
        flex_grow: 1.0,
        flex_basis: px(280),
        min_width: px(260),
        max_width: px(480),
        flex_direction: FlexDirection::Column,
        row_gap: px(7),
        padding: UiRect::all(px(18)),
        border: UiRect::all(px(1)),
        border_radius: BorderRadius::all(px(16)),
        ..default()
    }
}

fn card_body(card: ActionCard) -> impl Bundle {
    let spec = card.spec();
    let hint = card.block_hint().unwrap_or("");
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(7),
            ..default()
        },
        children![
            (
                Node {
                    width: percent(100),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: px(8),
                    ..default()
                },
                children![
                    ui::text(spec.name_zh, 20.0, theme::TEXT_PRIMARY),
                    status_pill(card),
                ],
            ),
            ui::text(exercise_catalog::meta_label(spec), 14.0, theme::TEXT_MUTED),
            ui::text(
                exercise_catalog::camera_label(spec),
                14.0,
                theme::TEXT_MUTED
            ),
            ui::text(
                exercise_catalog::duration_label(spec),
                14.0,
                theme::TEXT_MUTED
            ),
            ui::text(exercise_catalog::completed_label(card), 14.0, theme::ACCENT),
            (
                ui::text(
                    exercise_catalog::open_label(card),
                    14.0,
                    if card.trainable {
                        theme::ACCENT
                    } else {
                        theme::TEXT_FAINT
                    },
                ),
                Node {
                    margin: UiRect::top(px(4)),
                    ..default()
                },
            ),
            ui::paragraph(hint, 12.5, theme::TEXT_FAINT),
        ],
    )
}

fn status_pill(card: ActionCard) -> impl Bundle {
    let label = exercise_catalog::availability_label(card);
    let (color, surface) = if card.trainable {
        (theme::ACCENT, theme::SURFACE)
    } else {
        (theme::TEXT_FAINT, theme::BACKGROUND)
    };
    (
        Node {
            padding: UiRect::axes(px(9), px(3)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(999)),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(surface),
        BorderColor::all(theme::SURFACE_BORDER),
        children![ui::text(label, 12.0, color)],
    )
}

fn panel_display(active: PlanTab, panel: PlanTab) -> Display {
    match (active, panel) {
        (PlanTab::MyPlan, PlanTab::MyPlan) | (PlanTab::Actions, PlanTab::Actions) => Display::Flex,
        _ => Display::None,
    }
}

fn sync_tab_panels(tab: Res<PlanTab>, mut panels: Query<(&PlanTabPanel, &mut Node)>) {
    for (panel, mut node) in &mut panels {
        node.display = panel_display(*tab, panel.0);
    }
}

fn sync_tab_buttons(tab: Res<PlanTab>, mut buttons: Query<(&PlanTabButton, &mut ButtonPalette)>) {
    if !tab.is_changed() {
        return;
    }
    for (button, mut palette) in &mut buttons {
        *palette = if button.0 == *tab {
            ui::ButtonPalette::primary()
        } else {
            ui::ButtonPalette::secondary()
        };
    }
}

/// Keeps the editor draft in step with the text inputs while typing without
/// rebuilding the page (which would steal focus).
fn sync_editor_inputs(
    mut state: ResMut<PlanPageState>,
    name: Query<&EditableText, With<PlanNameInput>>,
    weights: Query<(&WeightNoteInput, &EditableText)>,
) {
    let Some(editor) = state.editor.as_mut() else {
        return;
    };
    if let Ok(input) = name.single() {
        let value = input.value().to_string();
        if editor.plan.name != value {
            editor.plan.name = value;
        }
    }
    for (marker, input) in &weights {
        let value = input.value().to_string();
        let normalized = if value.trim().is_empty() {
            None
        } else {
            Some(value)
        };
        if let Some(day) = editor.plan.days.get_mut(marker.day)
            && let Some(position) = day
                .exercises
                .iter()
                .position(|candidate| candidate.exercise_id == marker.exercise_id)
        {
            day.exercises[position].weight_note = normalized;
        }
    }
}

fn commit_editor_inputs(
    editor: &mut PlanEditor,
    name: &Query<&EditableText, With<PlanNameInput>>,
    weights: &Query<(&WeightNoteInput, &EditableText)>,
) {
    if let Ok(input) = name.single() {
        editor.plan.name = input.value().to_string();
    }
    for (marker, input) in weights {
        let value = input.value().to_string();
        let normalized = if value.trim().is_empty() {
            None
        } else {
            Some(value)
        };
        if let Some(day) = editor.plan.days.get_mut(marker.day)
            && let Some(position) = day
                .exercises
                .iter()
                .position(|candidate| candidate.exercise_id == marker.exercise_id)
        {
            day.exercises[position].weight_note = normalized;
        }
    }
}

fn poll_motion_import_picker(
    mut picker: ResMut<MotionImportPicker>,
    mut import: ResMut<MotionImportState>,
    mut detail: ResMut<ExerciseDetailState>,
    session: Res<AppSession>,
    mut dirty: ResMut<PlanPageRebuild>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    match picker.poll() {
        MotionPickerEvent::Idle => {}
        MotionPickerEvent::Cancelled => {
            dirty.0 = true;
        }
        MotionPickerEvent::Picked(path) => match import.open_file(&path) {
            Ok(()) => {
                if session.can_start_workout() {
                    detail.begin_import_preview();
                    dirty.0 = false;
                    next_screen.set(Screen::ExerciseDetail);
                } else {
                    next_screen.set(Screen::SafetyGate);
                }
            }
            Err(_) => {
                dirty.0 = true;
            }
        },
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "a single observer receives every resource the plan actions touch"
)]
fn on_plan_action(
    trigger: On<PointerClick>,
    actions: Query<&PlanAction>,
    mut state: ResMut<PlanPageState>,
    mut plans: ResMut<PlanLibraryResource>,
    mut custom: ResMut<CustomExercises>,
    mut import: ResMut<MotionImportState>,
    mut dirty: ResMut<PlanPageRebuild>,
    store: Res<SessionStoreResource>,
    session: Res<AppSession>,
    mut launch: ResMut<WorkoutLaunch>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    let Ok(action) = actions.get(trigger.event().entity) else {
        return;
    };
    let mut persist = false;
    match action.clone() {
        PlanAction::NewPlan => {
            state.pending_custom_delete = None;
            let id = plan_view::mint_plan_id(&plans.0);
            state.editor = Some(PlanEditor {
                plan: plan_view::default_custom_plan(id),
                is_new: true,
                error: None,
            });
            state.notice = None;
        }
        PlanAction::EnableTemplate(template_id) => {
            state.pending_custom_delete = None;
            let id = plan_view::mint_plan_id(&plans.0);
            match plans.0.enable_template(template_id, id) {
                Ok(_) => {
                    state.notice = Some(PlanNotice::ok(TEMPLATE_ENABLED_NOTICE));
                    persist = true;
                }
                Err(error) => {
                    state.notice = Some(PlanNotice::failed(error.to_string()));
                }
            }
        }
        PlanAction::Activate(id) => {
            state.pending_custom_delete = None;
            match plans.0.activate_plan(&id) {
                Ok(plan) => {
                    let name = plan.name.clone();
                    state.notice = Some(PlanNotice::ok(format!(
                        "已切换到「{name}」；另一套计划的进度仍然保留。"
                    )));
                    persist = true;
                }
                Err(error) => state.notice = Some(PlanNotice::failed(error.to_string())),
            }
        }
        PlanAction::Edit(id) => {
            state.pending_custom_delete = None;
            if let Some(plan) = plans.0.plan(&id) {
                state.editor = Some(PlanEditor {
                    plan: plan.clone(),
                    is_new: false,
                    error: None,
                });
                state.notice = None;
            }
        }
        PlanAction::Copy(id) => {
            state.pending_custom_delete = None;
            let new_id = plan_view::mint_plan_id(&plans.0);
            match plans.0.copy_plan(&id, new_id) {
                Ok(_) => {
                    state.notice = Some(PlanNotice::ok(PLAN_COPIED_NOTICE));
                    persist = true;
                }
                Err(error) => state.notice = Some(PlanNotice::failed(error.to_string())),
            }
        }
        PlanAction::Delete(id) => {
            state.pending_confirm = Some(PendingConfirm::Delete(id));
        }
        PlanAction::Reset(id) => {
            state.pending_confirm = Some(PendingConfirm::Reset(id));
        }
        PlanAction::ConfirmDelete => {
            if let Some(PendingConfirm::Delete(id)) = state.pending_confirm.take() {
                match plans.0.delete_plan(&id) {
                    Ok(_) => {
                        state.notice = Some(PlanNotice::ok(PLAN_DELETED_NOTICE));
                        persist = true;
                    }
                    Err(error) => state.notice = Some(PlanNotice::failed(error.to_string())),
                }
            }
        }
        PlanAction::ConfirmReset => {
            if let Some(PendingConfirm::Reset(id)) = state.pending_confirm.take() {
                match plans.0.reset_progress(&id) {
                    Ok(()) => {
                        state.notice = Some(PlanNotice::ok(PLAN_RESET_NOTICE));
                        persist = true;
                    }
                    Err(error) => state.notice = Some(PlanNotice::failed(error.to_string())),
                }
            }
        }
        PlanAction::TogglePause(id) => {
            let paused = plans
                .0
                .progress_for(&id)
                .is_some_and(|progress| progress.paused());
            match plans.0.set_paused(&id, !paused) {
                Ok(()) => {
                    state.notice = Some(PlanNotice::ok(if paused {
                        PLAN_RESUMED_NOTICE
                    } else {
                        PLAN_PAUSED_NOTICE
                    }));
                    persist = true;
                }
                Err(error) => state.notice = Some(PlanNotice::failed(error.to_string())),
            }
        }
        PlanAction::RestToday(id) => {
            if plans.0.is_rest_day(&id, &state.today) {
                state.notice = Some(PlanNotice::ok(plan_view::REST_DAY_HINT));
            } else {
                match plans.0.set_rest_day(&id, &state.today) {
                    Ok(()) => {
                        state.notice = Some(PlanNotice::ok(plan_view::REST_DAY_SET_NOTICE));
                        persist = true;
                    }
                    Err(error) => state.notice = Some(PlanNotice::failed(error.to_string())),
                }
            }
        }
        PlanAction::StartDay(day_index) => match plan_day_launch(&plans.0, day_index, &custom) {
            Ok(plan_launch) => {
                if session.can_start_workout() {
                    launch.request_plan(plan_launch);
                    next_screen.set(session.workout_entry_screen());
                } else {
                    state.notice = Some(PlanNotice::failed("需要先完成安全确认才能开始训练。"));
                }
            }
            Err(notice) => state.notice = Some(notice),
        },
        PlanAction::DeleteCustom(id) => {
            if state.pending_custom_delete == Some(id) {
                state.pending_custom_delete = None;
                match custom.delete(id) {
                    Ok(()) => {
                        state.notice =
                            Some(PlanNotice::ok(exercise_catalog::CUSTOM_DELETED_NOTICE));
                    }
                    Err(error) => {
                        state.notice = Some(PlanNotice::failed(error.to_string()));
                    }
                }
            } else {
                state.pending_custom_delete = Some(id);
                state.notice = None;
            }
        }
        PlanAction::CancelCustomDelete => state.pending_custom_delete = None,
        PlanAction::CancelConfirm => state.pending_confirm = None,
        PlanAction::DismissNotice => state.notice = None,
        PlanAction::DismissImportNotice => import.dismiss_notice(),
    }
    if persist && !persist_plans(&plans.0, &store) {
        state.notice = Some(PlanNotice::failed(PLAN_SAVE_FAILED_NOTICE));
    }
    dirty.0 = true;
}

/// Builds the queued launch for one active-plan training day, or the gentle
/// reason it cannot start. Pure so the disabled entries are testable.
fn plan_day_launch(
    library: &PlanLibrary,
    day_index: usize,
    custom: &CustomExercises,
) -> Result<PlanLaunch, PlanNotice> {
    let Some(plan) = library.active_plan() else {
        return Err(PlanNotice::failed(plan_view::NO_ACTIVE_PLAN_COPY));
    };
    let Some(day) = plan.days.get(day_index) else {
        return Err(PlanNotice::failed("这个训练日已经不存在了，请刷新计划页。"));
    };
    if library
        .progress_for(&plan.id)
        .is_some_and(|progress| progress.paused())
    {
        return Err(PlanNotice::failed(plan_view::PAUSED_HINT));
    }
    if let Some(block) = plan_view::day_start_block_with(day, |id| {
        if id.is_custom() {
            custom.contains(id)
        } else {
            id.spec().has_analyzer
        }
    }) {
        return Err(PlanNotice::failed(plan_view::day_start_hint(block)));
    }
    Ok(PlanLaunch::new(
        plan.id.clone(),
        plan.name.clone(),
        day_index,
        day.clone(),
    ))
}

#[allow(
    clippy::too_many_arguments,
    reason = "a single observer receives every resource the editor actions touch"
)]
fn on_editor_action(
    trigger: On<PointerClick>,
    actions: Query<&EditorAction>,
    custom: Res<CustomExercises>,
    mut state: ResMut<PlanPageState>,
    mut plans: ResMut<PlanLibraryResource>,
    mut dirty: ResMut<PlanPageRebuild>,
    store: Res<SessionStoreResource>,
    name: Query<&EditableText, With<PlanNameInput>>,
    weights: Query<(&WeightNoteInput, &EditableText)>,
) {
    let Ok(action) = actions.get(trigger.event().entity) else {
        return;
    };
    let Some(mut editor) = state.editor.take() else {
        return;
    };
    commit_editor_inputs(&mut editor, &name, &weights);
    let mut keep_editor = true;
    match action.clone() {
        EditorAction::AddDay => {
            let slot = default_exercise_slot();
            editor.plan.days.push(PlanDay::single(slot));
        }
        EditorAction::RemoveDay(index) => {
            if editor.plan.days.len() > 1 && index < editor.plan.days.len() {
                editor.plan.days.remove(index);
            }
        }
        EditorAction::AddExercise { day, exercise } => {
            if let Some(target) = editor.plan.days.get_mut(day)
                && target.exercises.len() < MAX_EXERCISES_PER_DAY
                && target.exercise(exercise).is_none()
            {
                target.exercises.push(PlanExercise::new(
                    exercise,
                    custom.default_sets(exercise),
                    custom.default_reps(exercise),
                    60,
                ));
            }
        }
        EditorAction::RemoveExercise { day, exercise } => {
            if let Some(target) = editor.plan.days.get_mut(day) {
                target.exercises.retain(|slot| slot.exercise_id != exercise);
            }
        }
        EditorAction::AdjustSets {
            day,
            exercise,
            delta,
        } => adjust_slot(&mut editor.plan, day, exercise, |slot| {
            plan_view::adjust_slot_sets(slot, delta)
        }),
        EditorAction::AdjustReps {
            day,
            exercise,
            delta,
        } => adjust_slot(&mut editor.plan, day, exercise, |slot| {
            plan_view::adjust_slot_reps(slot, delta)
        }),
        EditorAction::AdjustRest {
            day,
            exercise,
            delta,
        } => adjust_slot(&mut editor.plan, day, exercise, |slot| {
            plan_view::adjust_slot_rest(slot, delta)
        }),
        EditorAction::Cancel => {
            state.notice = None;
            keep_editor = false;
        }
        EditorAction::Save => {
            editor.plan.name = editor.plan.name.trim().to_string();
            let result = if editor.is_new {
                plans.0.add_plan(editor.plan.clone()).map(|_| ())
            } else {
                let id = editor.plan.id.clone();
                plans.0.update_plan(&id, editor.plan.clone()).map(|_| ())
            };
            match result {
                Ok(()) => {
                    state.notice = Some(PlanNotice::ok(PLAN_SAVED_NOTICE));
                    keep_editor = false;
                    if !persist_plans(&plans.0, &store) {
                        state.notice = Some(PlanNotice::failed(PLAN_SAVE_FAILED_NOTICE));
                    }
                }
                Err(error) => editor.error = Some(error.to_string()),
            }
        }
    }
    if keep_editor {
        state.editor = Some(editor);
    }
    dirty.0 = true;
}

fn default_exercise_slot() -> PlanExercise {
    PlanExercise::new(ExerciseId::GobletSquat, 3, 10, 60)
}

fn adjust_slot(
    plan: &mut Plan,
    day: usize,
    exercise: ExerciseId,
    adjust: impl FnOnce(&PlanExercise) -> PlanExercise,
) {
    let Some(target) = plan.days.get_mut(day) else {
        return;
    };
    let Some(position) = target
        .exercises
        .iter()
        .position(|slot| slot.exercise_id == exercise)
    else {
        return;
    };
    target.exercises[position] = adjust(&target.exercises[position]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_page_has_two_second_level_tabs_and_opens_on_my_plan() {
        assert_eq!(PlanTab::default(), PlanTab::MyPlan);
        assert_eq!(PlanTab::MyPlan.label(), "我的计划");
        assert_eq!(PlanTab::Actions.label(), "动作清单");
        assert_ne!(PlanTab::MyPlan, PlanTab::Actions);
        assert_eq!(
            panel_display(PlanTab::Actions, PlanTab::Actions),
            Display::Flex
        );
        assert_eq!(
            panel_display(PlanTab::Actions, PlanTab::MyPlan),
            Display::None
        );
        assert_eq!(
            panel_display(PlanTab::MyPlan, PlanTab::MyPlan),
            Display::Flex
        );
    }

    fn library_with(plan: Plan) -> PlanLibrary {
        let mut library = PlanLibrary::new();
        let id = plan.id.clone();
        library.add_plan(plan).unwrap();
        library.activate_plan(&id).unwrap();
        library
    }

    #[test]
    fn a_single_exercise_day_queues_the_plan_launch() {
        let library = library_with(
            Plan::new(
                "plan_1",
                "我的深蹲",
                vec![PlanDay::single(PlanExercise::new(
                    ExerciseId::GobletSquat,
                    3,
                    10,
                    75,
                ))],
            )
            .unwrap(),
        );
        let custom = CustomExercises::empty_at("unused");
        let launch = plan_day_launch(&library, 0, &custom).unwrap();
        assert_eq!(launch.plan_id, "plan_1");
        assert_eq!(launch.plan_name, "我的深蹲");
        assert_eq!(launch.day_index, 0);
        assert_eq!(launch.first_exercise(), Some(ExerciseId::GobletSquat));
        assert_eq!(launch.day.exercises.len(), 1);
        let slot = &launch.day.exercises[0];
        assert_eq!(
            (slot.sets, slot.target_reps, slot.rest_seconds),
            (3, 10, 75)
        );
    }

    #[test]
    fn a_multi_exercise_day_queues_the_whole_day_and_unavailable_copy_stays() {
        let multi = library_with(
            Plan::new(
                "multi",
                "多动作",
                vec![PlanDay::new(vec![
                    PlanExercise::new(ExerciseId::GobletSquat, 3, 10, 60),
                    PlanExercise::new(ExerciseId::BicepsCurl, 3, 10, 60),
                ])],
            )
            .unwrap(),
        );
        let custom = CustomExercises::empty_at("unused");
        // #45: the whole day rides along, so the flow can chain both actions.
        let launch = plan_day_launch(&multi, 0, &custom).unwrap();
        assert_eq!(launch.day.exercises.len(), 2);
        assert_eq!(launch.first_exercise(), Some(ExerciseId::GobletSquat));

        let unavailable = library_with(
            Plan::new(
                "raise",
                "侧平举",
                vec![PlanDay::single(PlanExercise::new(
                    ExerciseId::LateralRaise,
                    3,
                    12,
                    60,
                ))],
            )
            .unwrap(),
        );
        // #41: a single-exercise lateral-raise day is now startable too.
        assert!(plan_day_launch(&unavailable, 0, &custom).is_ok());
        // #40: a single-exercise curl day is now startable.
        let curl = library_with(
            Plan::new(
                "curl",
                "弯举",
                vec![PlanDay::single(PlanExercise::new(
                    ExerciseId::BicepsCurl,
                    3,
                    10,
                    60,
                ))],
            )
            .unwrap(),
        );
        assert!(plan_day_launch(&curl, 0, &custom).is_ok());

        let paused = {
            let mut library = library_with(
                Plan::new(
                    "paused",
                    "暂停",
                    vec![PlanDay::single(PlanExercise::new(
                        ExerciseId::GobletSquat,
                        3,
                        10,
                        60,
                    ))],
                )
                .unwrap(),
            );
            library.set_paused("paused", true).unwrap();
            library
        };
        let notice = plan_day_launch(&paused, 0, &custom).unwrap_err();
        assert_eq!(notice.text, plan_view::PAUSED_HINT);
    }

    #[test]
    fn visible_copy_avoids_absolute_and_medical_wording() {
        let banned = [
            "标准",
            "错误",
            "不达标",
            "诊断",
            "治疗",
            "处方",
            "课程",
            "打分",
            "评分",
            "断签",
        ];
        let texts = [
            ACTIONS_INTRO,
            TAB_MY_PLAN,
            TAB_ACTIONS,
            TEMPLATE_ENABLED_NOTICE,
            PLAN_SAVED_NOTICE,
            PLAN_COPIED_NOTICE,
            PLAN_PAUSED_NOTICE,
            PLAN_RESUMED_NOTICE,
            PLAN_RESET_NOTICE,
            PLAN_DELETED_NOTICE,
            PLAN_SAVE_FAILED_NOTICE,
            NEW_PLAN_HINT,
            EDIT_PLAN_HINT,
            SAVE_PLAN_LABEL,
            DAY_EXERCISE_LIMIT_HINT,
            LAST_DAY_HINT,
            NO_CUSTOM_PLANS_COPY,
            "可以练习",
            "尚未提供",
        ];
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains {word}");
            }
            assert!(!text.trim().is_empty());
        }
    }
}

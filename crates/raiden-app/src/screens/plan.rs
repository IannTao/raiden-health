//! Workout-plan page: second-level tabs plus the V1 action list (#31).
//!
//! Only the action-list tab is delivered here; 「我的计划」 keeps the #44
//! placeholder so plan editing is not smuggled into this issue. Every card is
//! generated from `exercise_catalog`, which reads the `raiden-exercise`
//! registry and the local history count, so the page has no duplicated
//! metadata and no per-card special cases.

use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::picking::events::PointerClick;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::{Button, observe};

use crate::exercise_catalog::{self, ActionCard};
use crate::screens::exercise_detail::ExerciseDetailState;
use crate::screens::{NavSection, Screen, shell};
use crate::session::AppSession;
use crate::ui::ButtonPalette;
use crate::{theme, ui};

use crate::history::TrainingHistoryResource;

/// Copy on the 「我的计划」 tab until #44 delivers plan editing.
pub const MY_PLAN_PLACEHOLDER: &str =
    "我的计划与模板库、训练日编辑由后续专票交付。这一页先作为动作清单的入口。";
/// Header of the second-level action list.
pub const ACTIONS_INTRO: &str =
    "V1 共有五个动作。现在可以先了解动作要点，再决定要不要开始；还没有开放的动作会明确标注。";
/// Label of the first second-level tab.
pub const TAB_MY_PLAN: &str = "我的计划";
/// Label of the second second-level tab.
pub const TAB_ACTIONS: &str = "动作清单";

/// Which second-level tab the plan page shows.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlanTab {
    /// Plan overview / editing placeholder (#44).
    MyPlan,
    /// The five-action list delivered by #31. This is the default until #44
    /// fills the first tab, so the page never opens on a placeholder.
    #[default]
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

pub fn plugin(app: &mut App) {
    app.init_resource::<PlanTab>()
        .add_systems(OnEnter(Screen::Plan), setup)
        .add_systems(
            Update,
            (sync_tab_panels, sync_tab_buttons).run_if(in_state(Screen::Plan)),
        );
}

fn setup(
    mut commands: Commands,
    session: Res<AppSession>,
    history: Res<TrainingHistoryResource>,
    tab: Res<PlanTab>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if !session.can_start_workout() {
        next_screen.set(Screen::SafetyGate);
        return;
    }

    let cards = exercise_catalog::action_cards(&history.0);
    shell::spawn_page(&mut commands, NavSection::Plan, Screen::Plan, |page| {
        page.spawn(header());
        page.spawn(tab_bar(*tab));
        page.spawn(my_plan_panel(*tab));
        page.spawn(actions_panel(*tab))
            .with_children(|panel| spawn_card_grid(panel, &cards));
        page.spawn(ui::paragraph(
            "所有动作说明与训练记录只保存在本机；还没有开放的动作不会被当成可以计数的练习。",
            13.0,
            theme::TEXT_FAINT,
        ));
    });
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
                    ui::text("先看动作，再按自己的节奏开始。", 15.0, theme::TEXT_MUTED),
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

fn my_plan_panel(active: PlanTab) -> impl Bundle {
    (
        PlanTabPanel(PlanTab::MyPlan),
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(14),
            padding: UiRect::all(px(28)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(18)),
            display: panel_display(active, PlanTab::MyPlan),
            ..default()
        },
        BackgroundColor(theme::SURFACE),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            ui::text("即将上线", 14.0, theme::ACCENT),
            ui::paragraph(MY_PLAN_PLACEHOLDER, 17.0, theme::TEXT_MUTED),
        ],
    )
}

fn actions_panel(active: PlanTab) -> impl Bundle {
    (
        PlanTabPanel(PlanTab::Actions),
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(16),
            display: panel_display(active, PlanTab::Actions),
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
            ],
        ),],
    )
}

fn spawn_card_grid(parent: &mut ChildSpawnerCommands<'_>, cards: &[ActionCard]) {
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
        });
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

const fn panel_display(active: PlanTab, panel: PlanTab) -> Display {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_page_has_two_second_level_tabs_and_opens_on_the_actions() {
        assert_eq!(PlanTab::default(), PlanTab::Actions);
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
        ];
        let texts = [
            MY_PLAN_PLACEHOLDER,
            ACTIONS_INTRO,
            TAB_MY_PLAN,
            TAB_ACTIONS,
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

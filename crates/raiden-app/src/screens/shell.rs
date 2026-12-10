//! Persistent navigation shell for the non-immersive pages.
//!
//! Home, workout plan, history and settings each render the same left rail so
//! the four first-level entries stay put while the user moves between them.
//! Immersive workout screens (demonstration, station, training, rest and the
//! session summary) never spawn this shell, which is how "auto-hide on
//! workout" is implemented without a second window or overlay.

use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::ui_widgets::observe;

use crate::screens::{NavSection, Screen};
use crate::{theme, ui, voice};

/// Width of the left navigation rail.
pub const SIDEBAR_WIDTH: f32 = 216.0;

/// Spawns the shell plus a scrollable content column, then lets `build` fill
/// the content. The whole tree despawns when `screen` exits.
///
/// Returns the root entity so callers that rebuild their content in place can
/// despawn exactly one page tree without touching the rest of the UI.
pub fn spawn_page(
    commands: &mut Commands,
    active: NavSection,
    screen: Screen,
    build: impl FnOnce(&mut ChildSpawnerCommands<'_>),
) -> Entity {
    debug_assert!(
        screen.shows_shell(),
        "only navigation pages may spawn the shell"
    );
    debug_assert_eq!(
        screen.nav_section(),
        Some(active),
        "the highlighted rail entry must match the page"
    );
    commands
        .spawn((
            Node {
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Row,
                ..default()
            },
            BackgroundColor(theme::BACKGROUND),
            DespawnOnExit(screen),
        ))
        .with_children(|root| {
            root.spawn(sidebar(active));
            root.spawn((
                Node {
                    flex_grow: 1.0,
                    height: percent(100),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    padding: UiRect::all(px(24)),
                    overflow: Overflow::scroll_y(),
                    ..default()
                },
                ScrollPosition::default(),
                ui::ScrollableRoot,
            ))
            .with_children(|content| {
                content
                    .spawn(Node {
                        width: percent(100),
                        max_width: px(1040),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(20),
                        ..default()
                    })
                    .with_children(build);
            });
        })
        .id()
}

fn sidebar(active: NavSection) -> impl Bundle {
    (
        Node {
            width: px(SIDEBAR_WIDTH),
            height: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(8),
            padding: UiRect::all(px(16)),
            border: UiRect::right(px(1)),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(theme::SURFACE),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            ui::text("RAIDEN HEALTH", 13.0, theme::ACCENT),
            (
                ui::text("居家力量跟练", 13.0, theme::TEXT_FAINT),
                Node {
                    margin: UiRect::bottom(px(14)),
                    ..default()
                },
            ),
            nav_button("首页", NavSection::Home, active),
            nav_button("运动计划", NavSection::Plan, active),
            nav_button("历史回顾", NavSection::History, active),
            nav_button("应用设置", NavSection::Settings, active),
            (Node {
                flex_grow: 1.0,
                min_height: px(12),
                ..default()
            },),
            ui::divider(),
            voice::mute_button(),
            (
                Node {
                    align_self: AlignSelf::FlexStart,
                    margin: UiRect::top(px(10)),
                    padding: UiRect::axes(px(10), px(4)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(999)),
                    ..default()
                },
                BackgroundColor(theme::SURFACE_ALT),
                BorderColor::all(theme::SURFACE_BORDER),
                children![ui::text("100% 离线", 13.0, theme::ACCENT)],
            ),
            ui::text("数据只保存在本机", 11.0, theme::TEXT_FAINT),
        ],
    )
}

fn nav_button(label: &'static str, section: NavSection, active: NavSection) -> impl Bundle {
    let palette = if section == active {
        ui::ButtonPalette::primary()
    } else {
        ui::ButtonPalette::secondary()
    };
    let target = section.screen();
    (
        ui::button(label, 15.0, palette, percent(100)),
        observe(
            move |_: On<PointerClick>, mut next_screen: ResMut<NextState<Screen>>| {
                next_screen.set(target);
            },
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rail_has_four_entries_and_stays_off_immersive_pages() {
        for section in [
            NavSection::Home,
            NavSection::Plan,
            NavSection::History,
            NavSection::Settings,
        ] {
            assert_eq!(section.screen().nav_section(), Some(section));
            assert!(section.screen().shows_shell());
        }
        for screen in [
            Screen::Demonstration,
            Screen::StationCheck,
            Screen::WorkoutPreview,
            Screen::Rest,
            Screen::Summary,
        ] {
            assert!(!screen.shows_shell(), "{screen:?} must hide the shell");
            assert!(screen.nav_section().is_none());
        }
    }

    #[test]
    fn returning_home_restores_the_shell() {
        assert!(Screen::Home.shows_shell());
        assert_eq!(
            Screen::Home.nav_section(),
            Some(NavSection::Home),
            "the home entry is highlighted again after a workout"
        );
    }
}

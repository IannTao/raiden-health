//! Navigation skeletons for the screens delivered by later issues.
//!
//! This issue only builds the shell and the four first-level entries; the
//! workout plan (#44), history review (#32/#33) and settings (#34–#37)
//! features are deliberately absent. Each page is a titled placeholder with
//! a return path back to home, so the rail never dead-ends.

use bevy::picking::events::PointerClick;
use bevy::prelude::*;

use crate::screens::{NavSection, Screen, shell};
use crate::session::AppSession;
use crate::{theme, ui};

/// Placeholder copy shown on the plan page.
pub const PLAN_PLACEHOLDER: &str = "运动计划页面由后续专票交付。本期只保留一级入口与返回路径。";
/// Placeholder copy shown on the history page.
pub const HISTORY_PLACEHOLDER: &str =
    "完整历史回顾页面由后续专票交付。本期的首页趋势摘要与最近记录已可用。";
/// Placeholder copy shown on the settings page.
pub const SETTINGS_PLACEHOLDER: &str =
    "应用设置页面由后续专票交付。本期只保留全局静音与离线状态入口。";

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(Screen::Plan), setup_plan)
        .add_systems(OnEnter(Screen::History), setup_history)
        .add_systems(OnEnter(Screen::Settings), setup_settings);
}

fn setup_plan(
    commands: Commands,
    session: Res<AppSession>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    setup_page(
        commands,
        &session,
        &mut next_screen,
        NavSection::Plan,
        Screen::Plan,
        "运动计划",
        PLAN_PLACEHOLDER,
    );
}

fn setup_history(
    commands: Commands,
    session: Res<AppSession>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    setup_page(
        commands,
        &session,
        &mut next_screen,
        NavSection::History,
        Screen::History,
        "历史回顾",
        HISTORY_PLACEHOLDER,
    );
}

fn setup_settings(
    commands: Commands,
    session: Res<AppSession>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    setup_page(
        commands,
        &session,
        &mut next_screen,
        NavSection::Settings,
        Screen::Settings,
        "应用设置",
        SETTINGS_PLACEHOLDER,
    );
}

fn setup_page(
    mut commands: Commands,
    session: &AppSession,
    next_screen: &mut NextState<Screen>,
    nav: NavSection,
    screen: Screen,
    title: &'static str,
    placeholder: &'static str,
) {
    if !session.can_start_workout() {
        next_screen.set(Screen::SafetyGate);
        return;
    }

    shell::spawn_page(&mut commands, nav, screen, |page| {
        page.spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(6),
                ..default()
            },
            children![
                ui::text("RAIDEN HEALTH", 13.0, theme::ACCENT),
                ui::text(title, 32.0, theme::TEXT_PRIMARY),
            ],
        ));
        page.spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(14),
                padding: UiRect::all(px(28)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
        ))
        .with_children(|card| {
            card.spawn(ui::text("即将上线", 14.0, theme::ACCENT));
            card.spawn(ui::paragraph(placeholder, 17.0, theme::TEXT_MUTED));
            card.spawn(ui::button(
                "返回首页",
                16.0,
                ui::ButtonPalette::secondary(),
                px(180),
            ))
            .observe(
                |_: On<PointerClick>, mut next_screen: ResMut<NextState<Screen>>| {
                    next_screen.set(Screen::Home);
                },
            );
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_copy_avoids_absolute_and_medical_wording() {
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方"];
        for text in [PLAN_PLACEHOLDER, HISTORY_PLACEHOLDER, SETTINGS_PLACEHOLDER] {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains {word}");
            }
        }
    }
}

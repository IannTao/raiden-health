use bevy::picking::events::PointerClick;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui_widgets::Button;

use crate::screens::Screen;
use crate::session::{AppSession, SaveStatus, SessionStoreResource, persist};
use crate::{theme, ui};

#[derive(Component)]
struct GateToggleButton;

#[derive(Component)]
struct GateToggleStatus;

#[derive(Component)]
struct GateHintText;

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(Screen::SafetyGate), setup)
        .add_systems(Update, sync_gate_controls);
}

fn setup(
    mut commands: Commands,
    session: Res<AppSession>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if session.can_start_workout() {
        next_screen.set(Screen::Home);
        return;
    }

    let stale = session.needs_reacknowledgement();
    let card_label = if stale {
        "安全门禁 · 条款已更新"
    } else {
        "安全门禁 · 首次使用"
    };
    let title = if stale {
        "安全条款有更新，请重新确认"
    } else {
        "开始前，请先了解安全边界"
    };
    let intro = if stale {
        "我们更新了安全条款。请重新阅读下面的说明，勾选确认后才会进入训练首页。"
    } else {
        "这是一款居家力量练习辅助工具。请先阅读下面的说明，勾选确认后才会进入训练首页。"
    };

    commands
        .spawn((
            ui::screen_root(),
            BackgroundColor(theme::BACKGROUND),
            DespawnOnExit(Screen::SafetyGate),
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: percent(100),
                    max_width: px(840),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(20),
                    padding: UiRect::all(px(36)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(20)),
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
                        ui::text("RAIDEN HEALTH", 13.0, theme::ACCENT),
                        ui::text(card_label, 13.0, theme::TEXT_FAINT),
                    ],
                ));

                card.spawn(ui::paragraph(title, 32.0, theme::TEXT_PRIMARY));

                card.spawn(ui::paragraph(intro, 17.0, theme::TEXT_MUTED));

                card.spawn(ui::divider());

                card.spawn(safety_item(
                    "01",
                    "本应用只提供一般健身动作示范与练习提示，\
                     不构成医疗建议、诊断或治疗方案。",
                ));
                card.spawn(safety_item(
                    "02",
                    "孕期，或存在膝、髋、腰伤及疼痛不适的人群，\
                     请勿使用本应用；如有基础疾病，请先咨询医生。",
                ));
                card.spawn(safety_item(
                    "03",
                    "训练中若感到疼痛、眩晕、胸闷或呼吸异常，\
                     请立即停止，并视情况寻求专业帮助。",
                ));

                card.spawn((
                    Button,
                    bevy::picking::Pickable::default(),
                    Hovered::default(),
                    Node {
                        width: percent(100),
                        min_height: px(64),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::SpaceBetween,
                        column_gap: px(18),
                        padding: UiRect::all(px(16)),
                        border: UiRect::all(px(1)),
                        border_radius: BorderRadius::all(px(12)),
                        ..default()
                    },
                    BackgroundColor(theme::SURFACE_ALT),
                    BorderColor::all(theme::SURFACE_BORDER),
                    GateToggleButton,
                    children![
                        ui::flex_paragraph(
                            "我已阅读并理解以上安全提醒，\
                             确认自己不属于上述不适用人群。",
                            16.0,
                            theme::TEXT_PRIMARY,
                        ),
                        (
                            ui::text("未勾选", 14.0, theme::TEXT_FAINT),
                            TextLayout::no_wrap(),
                            GateToggleStatus,
                        ),
                    ],
                ))
                .observe(
                    |_: On<PointerClick>,
                     mut session: ResMut<AppSession>,
                     mut hints: Query<(&mut Text, &mut TextColor), With<GateHintText>>| {
                        session.toggle_confirmation();
                        for (mut text, mut color) in &mut hints {
                            **text = String::new();
                            color.0 = theme::TEXT_FAINT;
                        }
                    },
                );

                card.spawn((
                    ui::text("", 14.0, theme::TEXT_FAINT),
                    Node {
                        width: percent(100),
                        min_height: px(20),
                        ..default()
                    },
                    GateHintText,
                ));

                card.spawn(ui::button(
                    "确认并进入",
                    18.0,
                    ui::ButtonPalette::primary(),
                    percent(100),
                ))
                .observe(
                    |_: On<PointerClick>,
                     mut session: ResMut<AppSession>,
                     store: Res<SessionStoreResource>,
                     mut status: ResMut<SaveStatus>,
                     mut next_screen: ResMut<NextState<Screen>>,
                     mut hints: Query<(&mut Text, &mut TextColor), With<GateHintText>>| {
                        match session.confirm_safety_gate() {
                            Ok(()) => {
                                persist(&session, &store, &mut status);
                                next_screen.set(Screen::Home);
                            }
                            Err(_) => {
                                for (mut text, mut color) in &mut hints {
                                    **text =
                                        "请先勾选上方确认项，再进入训练首页。".to_string();
                                    color.0 = theme::DANGER;
                                }
                            }
                        }
                    },
                );

                card.spawn((
                    ui::text(
                        "确认状态与偏好仅保存在本机 · 应用不联网",
                        13.0,
                        theme::TEXT_FAINT,
                    ),
                    TextLayout::justify(Justify::Center),
                ));
            });
        });
}

fn safety_item(index: &'static str, body: &'static str) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            column_gap: px(16),
            ..default()
        },
        children![
            (
                ui::text(index, 13.0, theme::ACCENT),
                Node {
                    width: px(24),
                    flex_shrink: 0.0,
                    ..default()
                },
            ),
            ui::flex_paragraph(body, 17.0, theme::TEXT_MUTED),
        ],
    )
}

fn sync_gate_controls(
    session: Res<AppSession>,
    mut toggles: Query<(&mut BackgroundColor, &mut BorderColor), With<GateToggleButton>>,
    mut statuses: Query<(&mut Text, &mut TextColor), With<GateToggleStatus>>,
) {
    if !session.is_changed() {
        return;
    }

    let checked = session.gate().is_confirmation_checked();

    for (mut background, mut border) in &mut toggles {
        background.0 = theme::SURFACE_ALT;
        border.set_all(if checked {
            theme::ACCENT
        } else {
            theme::SURFACE_BORDER
        });
    }

    for (mut text, mut color) in &mut statuses {
        **text = if checked { "已勾选" } else { "未勾选" }.to_string();
        color.0 = if checked {
            theme::ACCENT
        } else {
            theme::TEXT_FAINT
        };
    }
}

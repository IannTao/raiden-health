use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::ui_widgets::observe;

use crate::avatar::{DemoStatus, demo::DemoOutcome};
use crate::screens::Screen;
use crate::session::{AppSession, SaveStatus};
use crate::{theme, ui};
use raiden_domain::{DEFAULT_SETS, Exercise};

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(Screen::WorkoutPreview), setup);
}

fn setup(
    mut commands: Commands,
    session: Res<AppSession>,
    save_status: Res<SaveStatus>,
    demo: Res<DemoStatus>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if !session.can_start_workout() {
        next_screen.set(Screen::SafetyGate);
        return;
    }

    let preferences = session.preferences();
    let (demo_title, demo_body) = match demo.0 {
        DemoOutcome::Completed => (
            "开场示范已完成",
            "示范已自动播放完毕，可以开始跟练。正式跟练、站位自检、摄像头识别与中文语音将在后续里程碑接入。",
        ),
        DemoOutcome::Skipped => (
            "已跳过开场示范",
            "你选择直接进入准备阶段。正式跟练、站位自检、摄像头识别与中文语音将在后续里程碑接入。",
        ),
        DemoOutcome::Playing => (
            "准备阶段",
            "示范尚未播放。可返回观看开场示范，或直接开始后续训练。",
        ),
    };

    commands
        .spawn((
            ui::screen_root(),
            BackgroundColor(theme::BACKGROUND),
            DespawnOnExit(Screen::WorkoutPreview),
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: percent(100),
                    max_width: px(780),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(18),
                    padding: UiRect::all(px(36)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(20)),
                    ..default()
                },
                BackgroundColor(theme::SURFACE),
                BorderColor::all(theme::SURFACE_BORDER),
                children![
                    ui::text("RAIDEN HEALTH", 13.0, theme::ACCENT),
                    ui::text("准备阶段", 32.0, theme::TEXT_PRIMARY),
                    ui::text(demo_title, 18.0, theme::ACCENT),
                    ui::paragraph(demo_body, 16.0, theme::TEXT_MUTED),
                    ui::divider(),
                    ui::text(
                        format!("{} · 当前配置", Exercise::CURRENT.display_name()),
                        18.0,
                        theme::TEXT_PRIMARY,
                    ),
                    ui::text(
                        format!(
                            "{DEFAULT_SETS} 组 × {} 次/组 · 组间休息 {} 秒",
                            preferences.target_reps(),
                            preferences.rest_seconds()
                        ),
                        16.0,
                        theme::ACCENT,
                    ),
                    ui::paragraph(
                        "开练前请再次确认：感到疼痛、眩晕或呼吸异常时立即停止；\
                         孕期及膝、髋、腰伤人群请勿使用。",
                        15.0,
                        theme::WARNING,
                    ),
                    ui::text(save_status.message(), 13.0, theme::TEXT_FAINT),
                    (
                        ui::button(
                            "重新观看开场示范",
                            17.0,
                            ui::ButtonPalette::primary(),
                            percent(100),
                        ),
                        observe(
                            |_: On<PointerClick>, mut next_screen: ResMut<NextState<Screen>>| {
                                next_screen.set(Screen::Demonstration);
                            },
                        ),
                    ),
                    (
                        ui::button(
                            "返回首页",
                            17.0,
                            ui::ButtonPalette::secondary(),
                            percent(100),
                        ),
                        observe(
                            |_: On<PointerClick>, mut next_screen: ResMut<NextState<Screen>>| {
                                next_screen.set(Screen::Home);
                            },
                        ),
                    ),
                ],
            ));
        });
}

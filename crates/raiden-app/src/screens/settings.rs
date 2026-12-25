//! Application settings centre (#34).
//!
//! Three groups are delivered here — training preferences, interface and
//! shortcuts, and safety/about — plus the camera/voice panels the home status
//! lights navigate to (their controls arrive with #36/#37). Every edit is
//! written through [`crate::session::persist`], so the visible save status is
//! the same one the store reports.
//!
//! The pure pieces (which section a status light opens, whether autofullscreen
//! applies, the large-text scale factor) are tested without a window in this
//! module; the Bevy systems only render them.

use bevy::picking::Pickable;
use bevy::picking::events::PointerClick;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui::UiScale;
use bevy::ui_widgets::{Button, observe};
use bevy::window::{MonitorSelection, PrimaryWindow, WindowMode};
use raiden_domain::REST_SECONDS_STEP;
use raiden_exercise::DemoMode;

use crate::safety_copy::SAFETY_CLAUSES;
use crate::screens::{
    NavSection, Screen, SettingsSection, settings_avatar, settings_camera, settings_data,
    settings_voice, shell,
};
use crate::session::{
    AppSession, ConfigNotice, INTER_EXERCISE_REST_MAX, INTER_EXERCISE_REST_MIN,
    INTER_EXERCISE_REST_STEP, SaveStatus, SessionStoreResource, persist,
};
use crate::settings_license::bundled_licenses_from_assets;
use crate::ui::ButtonPalette;
use crate::{theme, ui};

/// Version written into the 「安全与关于」 panel.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// UI multiplier used by the far-reading large-text mode.
pub const LARGE_TEXT_SCALE: f32 = 1.18;

const NORMAL_TEXT_SCALE: f32 = 1.0;
const SAVE_HINT: &str = "修改任意设置后会立即原子写入本机配置。";
const DEMO_HINT: &str = "完整示范约 36 秒；精简示范保留核心要点；自动跳过直接进入站位自检。";
const OFFLINE_PROMISE: &str =
    "应用 100% 离线运行：不联网、不需要账号，偏好、训练记录与安全确认只保存在本机。";
const READ_ONLY_SAFETY_NOTE: &str = "这里只回看条款，不会改变上次的确认状态。";
const SHORTCUTS: [(&str, &str); 2] = [("Space", "暂停 / 继续"), ("Esc", "结束 / 跳过")];

#[derive(Component, Clone, Copy, PartialEq, Eq)]
struct SettingsTabButton(SettingsSection);

#[derive(Component, Clone, Copy, PartialEq, Eq)]
struct SettingsGroupPanel(SettingsSection);

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum SettingsValue {
    Sets,
    Reps,
    Rest,
    InterExerciseRest,
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum StepperKind {
    Sets,
    Reps,
    Rest,
    InterExerciseRest,
}

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum ToggleKind {
    AutoCountdown,
    CompanionWindow,
    Fullscreen,
    FullscreenOnWorkout,
    LargeText,
}

#[derive(Component, Clone, Copy)]
struct ToggleStateText(ToggleKind);

#[derive(Component, Clone, Copy)]
struct DemoModeButton(DemoMode);

#[derive(Component)]
struct SettingsSaveStatusText;

pub fn plugin(app: &mut App) {
    app.init_resource::<SettingsSection>()
        .init_resource::<UiScale>()
        .add_systems(OnEnter(Screen::Settings), setup)
        .add_systems(
            Update,
            (
                sync_group_panels,
                sync_tab_appearance,
                sync_training_values,
                sync_toggle_states,
                sync_demo_buttons,
                sync_save_status,
            )
                .run_if(in_state(Screen::Settings)),
        )
        // These two switches apply outside the settings page: the window mode
        // follows the workout flow and the UI scale is global.
        .add_systems(Update, (apply_window_mode, apply_large_text));
}

fn setup(
    mut commands: Commands,
    session: Res<AppSession>,
    store: Res<SessionStoreResource>,
    save_status: Res<SaveStatus>,
    notice: Res<ConfigNotice>,
    section: Res<SettingsSection>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if !session.can_start_workout() {
        next_screen.set(Screen::SafetyGate);
        return;
    }

    let active = *section;
    let notice = *notice;
    let session = &session;
    let store_path = store.0.path().to_path_buf();
    let save_status = *save_status;

    shell::spawn_page(
        &mut commands,
        NavSection::Settings,
        Screen::Settings,
        |page| {
            page.spawn(page_header());
            page.spawn(Node {
                width: percent(100),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                column_gap: px(8),
                row_gap: px(8),
                ..default()
            })
            .with_children(|row| {
                for group in SettingsSection::ALL {
                    spawn_tab_button(row, group, active);
                }
            });
            if notice.is_problem()
                && let Some(message) = notice.message()
            {
                page.spawn(notice_card(message));
            }
            for group in SettingsSection::ALL {
                spawn_group(page, group, active, session, &store_path);
            }
            page.spawn(save_status_card(save_status));
        },
    );
}

fn spawn_tab_button(
    parent: &mut ChildSpawnerCommands<'_>,
    group: SettingsSection,
    active: SettingsSection,
) {
    let palette = if group == active {
        ui::ButtonPalette::primary()
    } else {
        ui::ButtonPalette::secondary()
    };
    parent
        .spawn((
            ui::button(group.label(), 14.0, palette, px(148)),
            SettingsTabButton(group),
        ))
        .observe(
            move |_: On<PointerClick>, mut section: ResMut<SettingsSection>| {
                *section = group;
            },
        );
}

fn page_header() -> impl Bundle {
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
                    ui::text("应用设置", 32.0, theme::TEXT_PRIMARY),
                    ui::text(
                        "训练偏好、界面与安全信息都只保存在本机。",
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

fn notice_card(message: &'static str) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(6),
            padding: UiRect::all(px(16)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            ..default()
        },
        BackgroundColor(theme::WARNING_SURFACE),
        BorderColor::all(Color::srgb(0.29, 0.23, 0.13)),
        children![
            ui::text("配置已回退到默认值", 14.0, theme::WARNING),
            ui::paragraph(message, 13.5, theme::TEXT_MUTED),
        ],
    )
}

fn spawn_group(
    parent: &mut ChildSpawnerCommands<'_>,
    group: SettingsSection,
    active: SettingsSection,
    session: &AppSession,
    store_path: &std::path::Path,
) {
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(16),
                padding: UiRect::all(px(24)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(18)),
                display: if group == active {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            BackgroundColor(theme::SURFACE),
            BorderColor::all(theme::SURFACE_BORDER),
            SettingsGroupPanel(group),
        ))
        .with_children(|panel| {
            panel.spawn(ui::text(group.label(), 26.0, theme::TEXT_PRIMARY));
            panel.spawn(ui::paragraph(group.subtitle(), 14.0, theme::TEXT_MUTED));
            panel.spawn(ui::divider());
            match group {
                SettingsSection::Training => spawn_training(panel, session),
                SettingsSection::Avatar => settings_avatar::spawn(panel, session),
                SettingsSection::Camera => settings_camera::spawn(panel, session),
                SettingsSection::Voice => settings_voice::spawn(panel, session),
                SettingsSection::Data => settings_data::spawn(panel, session, store_path),
                SettingsSection::Interface => spawn_interface(panel, session),
                SettingsSection::Safety => spawn_safety(panel, session),
            }
        });
}

fn spawn_training(panel: &mut ChildSpawnerCommands<'_>, session: &AppSession) {
    let quick = session.quick_start();
    panel.spawn(section_title("训练强度"));
    panel.spawn(stepper_row(
        "默认组数",
        format!("{} 组", quick.sets()),
        "范围 1–5 组".to_string(),
        StepperKind::Sets,
        SettingsValue::Sets,
    ));
    panel.spawn(stepper_row(
        "每组目标有效次数",
        format!("{} 次", quick.target_reps()),
        format!(
            "范围 {}–{} 次 · 按当前动作安全范围钳制",
            quick.spec().rep_range.min,
            quick.spec().rep_range.max
        ),
        StepperKind::Reps,
        SettingsValue::Reps,
    ));
    panel.spawn(stepper_row(
        "组间休息",
        format!("{} 秒", quick.rest_seconds()),
        format!("范围 60–90 秒 · 每次 {REST_SECONDS_STEP} 秒"),
        StepperKind::Rest,
        SettingsValue::Rest,
    ));
    panel.spawn(stepper_row(
        "动作间休息",
        format!("{} 秒", session.inter_exercise_rest_seconds()),
        format!(
            "默认 90 秒 · 范围 {INTER_EXERCISE_REST_MIN}–{INTER_EXERCISE_REST_MAX} 秒 · 每次 {INTER_EXERCISE_REST_STEP} 秒"
        ),
        StepperKind::InterExerciseRest,
        SettingsValue::InterExerciseRest,
    ));

    panel.spawn(section_title("流程与示范"));
    panel.spawn(ui::text("开场示范策略", 15.0, theme::TEXT_PRIMARY));
    panel
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(8),
            row_gap: px(8),
            ..default()
        })
        .with_children(|row| {
            for mode in [DemoMode::Full, DemoMode::Brief, DemoMode::Skip] {
                spawn_demo_button(row, mode, session.demo_mode());
            }
        });
    panel.spawn(ui::text(DEMO_HINT, 13.0, theme::TEXT_FAINT));
    panel.spawn(toggle_row(
        "站位自动倒数",
        "站位锁定后用 3 秒倒数自动开始；关闭后改为手动点击开始。",
        ToggleKind::AutoCountdown,
        session.auto_countdown(),
    ));
    panel.spawn(toggle_row(
        "3D 伴练小窗",
        "跟练时默认显示按建议节奏循环的伴练小窗；渲染吃力时会自动让路。",
        ToggleKind::CompanionWindow,
        session.companion_window(),
    ));
}

fn spawn_interface(panel: &mut ChildSpawnerCommands<'_>, session: &AppSession) {
    panel.spawn(section_title("窗口与显示"));
    panel.spawn(toggle_row(
        "窗口 / 全屏",
        "切换后立即应用，并作为下次启动的窗口模式。",
        ToggleKind::Fullscreen,
        session.fullscreen(),
    ));
    panel.spawn(toggle_row(
        "进入运动自动全屏",
        "进入示范、站位自检与跟练时自动全屏，返回工作台后恢复。",
        ToggleKind::FullscreenOnWorkout,
        session.fullscreen_on_workout(),
    ));
    panel.spawn(toggle_row(
        "大字号远距模式",
        "放大界面文字与控件，适合在 2–3 米外阅读。",
        ToggleKind::LargeText,
        session.large_text(),
    ));

    panel.spawn(section_title("快捷键速查（只读）"));
    panel
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(8),
            ..default()
        })
        .with_children(|list| {
            for (key, action) in SHORTCUTS {
                list.spawn(shortcut_row(key, action));
            }
        });
    panel.spawn(ui::paragraph(
        "快捷键在跟练、站位自检与休息页面生效；按钮与快捷键使用同一套暂停/结束逻辑。",
        13.0,
        theme::TEXT_FAINT,
    ));
}

fn spawn_safety(panel: &mut ChildSpawnerCommands<'_>, session: &AppSession) {
    let review = session.safety_review();
    panel.spawn(section_title("应用信息"));
    panel.spawn(info_row("应用版本", format!("v{APP_VERSION}")));
    panel.spawn(info_row(
        "条款确认",
        if review.acknowledged {
            format!(
                "已确认 v{} · 当前条款 v{}",
                review.acknowledged_version, review.policy_version
            )
        } else {
            "尚未确认".to_string()
        },
    ));
    panel.spawn(info_row("运行方式", "100% 离线".to_string()));
    panel.spawn(ui::paragraph(OFFLINE_PROMISE, 14.0, theme::TEXT_MUTED));

    panel.spawn(section_title("安全条款（只读回看）"));
    panel.spawn(ui::paragraph(
        READ_ONLY_SAFETY_NOTE,
        13.0,
        theme::TEXT_FAINT,
    ));
    for clause in SAFETY_CLAUSES {
        panel.spawn(safety_item(clause.index, clause.body));
    }

    panel.spawn(section_title("随包模型与开源素材许可"));
    panel.spawn(ui::paragraph(
        "以下清单由随包的 assets/LICENSE.md 直接读取，不重复手写。",
        13.0,
        theme::TEXT_FAINT,
    ));
    panel
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(8),
            ..default()
        })
        .with_children(|list| {
            for entry in bundled_licenses_from_assets() {
                list.spawn(license_row(&entry.asset, &entry.license));
            }
        });
}

fn section_title(label: &'static str) -> impl Bundle {
    (
        ui::text(label, 17.0, theme::ACCENT),
        Node {
            margin: UiRect::top(px(4)),
            ..default()
        },
    )
}

fn stepper_row(
    label: &'static str,
    value: String,
    range: String,
    kind: StepperKind,
    value_marker: SettingsValue,
) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(14),
            padding: UiRect::axes(px(14), px(10)),
            border_radius: BorderRadius::all(px(12)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        children![
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(2),
                    flex_grow: 1.0,
                    ..default()
                },
                children![
                    ui::text(label, 15.0, theme::TEXT_PRIMARY),
                    ui::text(range, 12.0, theme::TEXT_FAINT),
                ],
            ),
            (
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: px(8),
                    flex_shrink: 0.0,
                    ..default()
                },
                children![
                    stepper_button("-", kind, -1),
                    (ui::text(value, 18.0, theme::ACCENT), value_marker),
                    stepper_button("+", kind, 1),
                ],
            ),
        ],
    )
}

fn stepper_button(label: &'static str, kind: StepperKind, delta: i16) -> impl Bundle {
    (
        ui::stepper_button(label, ui::ButtonPalette::secondary()),
        observe(
            move |_: On<PointerClick>,
                  mut session: ResMut<AppSession>,
                  store: Res<SessionStoreResource>,
                  mut status: ResMut<SaveStatus>| {
                apply_step(&mut session, kind, delta);
                persist(&session, &store, &mut status);
            },
        ),
    )
}

fn apply_step(session: &mut AppSession, kind: StepperKind, delta: i16) {
    match kind {
        StepperKind::Sets => session.adjust_sets(delta),
        StepperKind::Reps => session.adjust_target_reps(delta),
        StepperKind::Rest => {
            let step = i16::try_from(REST_SECONDS_STEP).unwrap_or(5);
            session.adjust_rest_seconds(delta.saturating_mul(step));
        }
        StepperKind::InterExerciseRest => session.adjust_inter_exercise_rest(delta),
    }
}

fn toggle_row(label: &'static str, hint: &'static str, kind: ToggleKind, on: bool) -> impl Bundle {
    (
        Button,
        Pickable::default(),
        Hovered::default(),
        Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(16),
            padding: UiRect::axes(px(14), px(12)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(2),
                    flex_grow: 1.0,
                    ..default()
                },
                children![
                    ui::text(label, 15.0, theme::TEXT_PRIMARY),
                    ui::text(hint, 12.0, theme::TEXT_FAINT),
                ],
            ),
            (
                ui::text(toggle_state_label(kind, on), 14.0, toggle_state_color(on)),
                ToggleStateText(kind),
            ),
        ],
        observe(
            move |_: On<PointerClick>,
                  mut session: ResMut<AppSession>,
                  store: Res<SessionStoreResource>,
                  mut status: ResMut<SaveStatus>| {
                apply_toggle(&mut session, kind);
                persist(&session, &store, &mut status);
            },
        ),
    )
}

fn apply_toggle(session: &mut AppSession, kind: ToggleKind) {
    match kind {
        ToggleKind::AutoCountdown => {
            session.set_auto_countdown(!session.auto_countdown());
        }
        ToggleKind::CompanionWindow => {
            session.set_companion_window(!session.companion_window());
        }
        ToggleKind::Fullscreen => session.toggle_fullscreen(),
        ToggleKind::FullscreenOnWorkout => {
            session.set_fullscreen_on_workout(!session.fullscreen_on_workout());
        }
        ToggleKind::LargeText => session.set_large_text(!session.large_text()),
    }
}

fn toggle_state_label(kind: ToggleKind, on: bool) -> &'static str {
    match (kind, on) {
        (ToggleKind::Fullscreen, true) => "全屏",
        (ToggleKind::Fullscreen, false) => "窗口",
        (_, true) => "已开启",
        (_, false) => "已关闭",
    }
}

const fn toggle_state_color(on: bool) -> Color {
    if on { theme::ACCENT } else { theme::TEXT_FAINT }
}

fn demo_mode_label(mode: DemoMode) -> &'static str {
    match mode {
        DemoMode::Full => "完整",
        DemoMode::Brief => "精简",
        DemoMode::Skip => "自动跳过",
    }
}

fn spawn_demo_button(parent: &mut ChildSpawnerCommands<'_>, mode: DemoMode, current: DemoMode) {
    let palette = if mode == current {
        ui::ButtonPalette::primary()
    } else {
        ui::ButtonPalette::secondary()
    };
    parent
        .spawn((
            ui::button(demo_mode_label(mode), 14.0, palette, px(140)),
            DemoModeButton(mode),
        ))
        .observe(
            move |_: On<PointerClick>,
                  mut session: ResMut<AppSession>,
                  store: Res<SessionStoreResource>,
                  mut status: ResMut<SaveStatus>| {
                session.set_demo_mode(mode);
                persist(&session, &store, &mut status);
            },
        );
}

fn shortcut_row(key: &'static str, action: &'static str) -> impl Bundle {
    (
        Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(12),
            padding: UiRect::axes(px(12), px(8)),
            border_radius: BorderRadius::all(px(10)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        children![
            (
                Node {
                    padding: UiRect::axes(px(8), px(3)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(6)),
                    ..default()
                },
                BorderColor::all(theme::SURFACE_BORDER),
                children![ui::text(key, 13.0, theme::TEXT_PRIMARY)],
            ),
            ui::text(action, 14.0, theme::TEXT_MUTED),
        ],
    )
}

fn info_row(label: &'static str, value: String) -> impl Bundle {
    (
        Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(12),
            ..default()
        },
        children![
            ui::text(label, 14.0, theme::TEXT_MUTED),
            ui::text(value, 15.0, theme::TEXT_PRIMARY),
        ],
    )
}

fn safety_item(index: &'static str, body: &'static str) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            column_gap: px(12),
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
            ui::flex_paragraph(body, 15.0, theme::TEXT_MUTED),
        ],
    )
}

fn license_row(asset: &str, license: &str) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(2),
            padding: UiRect::axes(px(12), px(8)),
            border_radius: BorderRadius::all(px(10)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        children![
            ui::text(asset.to_string(), 13.5, theme::TEXT_PRIMARY),
            ui::text(license.to_string(), 12.5, theme::TEXT_FAINT),
        ],
    )
}

fn save_status_card(status: SaveStatus) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(12),
            padding: UiRect::all(px(16)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(2),
                    ..default()
                },
                children![
                    ui::text("保存状态", 13.0, theme::TEXT_FAINT),
                    (
                        ui::text(status.message(), 14.0, save_status_color(status)),
                        SettingsSaveStatusText
                    ),
                ],
            ),
            ui::text(SAVE_HINT, 12.5, theme::TEXT_FAINT),
        ],
    )
}

const fn save_status_color(status: SaveStatus) -> Color {
    match status {
        SaveStatus::Idle => theme::TEXT_FAINT,
        SaveStatus::Saved => theme::ACCENT,
        SaveStatus::Failed => theme::DANGER,
    }
}

fn sync_group_panels(
    section: Res<SettingsSection>,
    mut panels: Query<(&SettingsGroupPanel, &mut Node)>,
) {
    if !section.is_changed() {
        return;
    }
    for (panel, mut node) in &mut panels {
        node.display = if panel.0 == *section {
            Display::Flex
        } else {
            Display::None
        };
    }
}

fn sync_tab_appearance(
    section: Res<SettingsSection>,
    mut tabs: Query<(&SettingsTabButton, &mut ButtonPalette, &mut BorderColor)>,
) {
    if !section.is_changed() {
        return;
    }
    for (tab, mut palette, mut border) in &mut tabs {
        *palette = if tab.0 == *section {
            ui::ButtonPalette::primary()
        } else {
            ui::ButtonPalette::secondary()
        };
        border.set_all(palette.border);
    }
}

fn sync_training_values(session: Res<AppSession>, mut values: Query<(&SettingsValue, &mut Text)>) {
    if !session.is_changed() {
        return;
    }
    let quick = session.quick_start();
    for (marker, mut text) in &mut values {
        let next = match marker {
            SettingsValue::Sets => format!("{} 组", quick.sets()),
            SettingsValue::Reps => format!("{} 次", quick.target_reps()),
            SettingsValue::Rest => format!("{} 秒", quick.rest_seconds()),
            SettingsValue::InterExerciseRest => {
                format!("{} 秒", session.inter_exercise_rest_seconds())
            }
        };
        if text.as_str() != next {
            **text = next;
        }
    }
}

fn sync_toggle_states(
    session: Res<AppSession>,
    mut states: Query<(&ToggleStateText, &mut Text, &mut TextColor)>,
) {
    if !session.is_changed() {
        return;
    }
    for (marker, mut text, mut color) in &mut states {
        let on = match marker.0 {
            ToggleKind::AutoCountdown => session.auto_countdown(),
            ToggleKind::CompanionWindow => session.companion_window(),
            ToggleKind::Fullscreen => session.fullscreen(),
            ToggleKind::FullscreenOnWorkout => session.fullscreen_on_workout(),
            ToggleKind::LargeText => session.large_text(),
        };
        let label = toggle_state_label(marker.0, on);
        if text.as_str() != label {
            **text = label.to_string();
        }
        color.0 = toggle_state_color(on);
    }
}

fn sync_demo_buttons(
    session: Res<AppSession>,
    mut buttons: Query<(&DemoModeButton, &mut ButtonPalette, &mut BorderColor)>,
) {
    if !session.is_changed() {
        return;
    }
    let current = session.demo_mode();
    for (button, mut palette, mut border) in &mut buttons {
        *palette = if button.0 == current {
            ui::ButtonPalette::primary()
        } else {
            ui::ButtonPalette::secondary()
        };
        border.set_all(palette.border);
    }
}

fn sync_save_status(
    save_status: Res<SaveStatus>,
    mut texts: Query<(&mut Text, &mut TextColor), With<SettingsSaveStatusText>>,
) {
    if !save_status.is_changed() {
        return;
    }
    for (mut text, mut color) in &mut texts {
        **text = save_status.message().to_string();
        color.0 = save_status_color(*save_status);
    }
}

/// Whether the window should be fullscreen on the given screen.
pub(crate) fn desired_fullscreen(session: &AppSession, screen: Screen) -> bool {
    let ui = session.ui_settings();
    ui.fullscreen || (screen.is_workout_flow() && ui.fullscreen_on_workout)
}

/// Multiplier applied to fixed UI values by the far-reading mode.
pub(crate) const fn large_text_scale(enabled: bool) -> f32 {
    if enabled {
        LARGE_TEXT_SCALE
    } else {
        NORMAL_TEXT_SCALE
    }
}

fn apply_window_mode(
    session: Res<AppSession>,
    screen: Res<State<Screen>>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    mut last: Local<Option<bool>>,
) {
    let desired = desired_fullscreen(&session, *screen.get());
    if *screen.get() == Screen::Demonstration {
        // The demonstration page owns its window mode (#84): it records the
        // pre-entry mode and restores it on exit. Only remember the persisted
        // preference so leaving the page does not immediately override the
        // restored mode.
        *last = Some(desired);
        return;
    }
    if *last == Some(desired) {
        return;
    }
    let Ok(mut window) = windows.single_mut() else {
        return;
    };
    window.mode = if desired {
        WindowMode::BorderlessFullscreen(MonitorSelection::Primary)
    } else {
        WindowMode::Windowed
    };
    *last = Some(desired);
}

fn apply_large_text(
    session: Res<AppSession>,
    mut scale: ResMut<UiScale>,
    mut last: Local<Option<bool>>,
) {
    let enabled = session.large_text();
    if *last == Some(enabled) {
        return;
    }
    scale.0 = large_text_scale(enabled);
    *last = Some(enabled);
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_domain::WorkoutPreferences;
    use raiden_store::SessionSnapshot;

    fn session() -> AppSession {
        AppSession::from_snapshot(SessionSnapshot::new(true, WorkoutPreferences::default()))
    }

    #[test]
    fn the_auto_fullscreen_switch_only_applies_inside_the_workout_flow() {
        let mut session = session();
        assert!(session.fullscreen_on_workout());
        assert!(!desired_fullscreen(&session, Screen::Home));
        assert!(!desired_fullscreen(&session, Screen::Settings));
        assert!(desired_fullscreen(&session, Screen::WorkoutPreview));
        assert!(desired_fullscreen(&session, Screen::Demonstration));

        session.set_fullscreen_on_workout(false);
        assert!(!desired_fullscreen(&session, Screen::WorkoutPreview));

        session.toggle_fullscreen();
        assert!(desired_fullscreen(&session, Screen::Home));
        assert!(desired_fullscreen(&session, Screen::WorkoutPreview));
    }

    #[test]
    fn the_large_text_switch_has_a_visible_scale() {
        assert_eq!(large_text_scale(false), NORMAL_TEXT_SCALE);
        assert!(large_text_scale(true) > NORMAL_TEXT_SCALE);
        assert_eq!(large_text_scale(true), LARGE_TEXT_SCALE);
    }

    #[test]
    fn the_shortcut_reference_is_complete_and_read_only() {
        let space = SHORTCUTS
            .iter()
            .any(|(key, action)| *key == "Space" && action.contains("暂停"));
        let escape = SHORTCUTS
            .iter()
            .any(|(key, action)| *key == "Esc" && action.contains("结束"));
        assert!(space && escape, "both shortcuts must be documented");
        // The reference is plain copy, never a button the user can rebind.
        assert!(!SHORTCUTS.iter().any(|(_, action)| action.contains("修改")));
    }

    #[test]
    fn the_version_and_licenses_are_present() {
        assert!(!APP_VERSION.trim().is_empty());
        let licenses = bundled_licenses_from_assets();
        assert!(!licenses.is_empty());
    }

    #[test]
    fn every_settings_group_has_its_own_panel() {
        let mut seen = Vec::new();
        for group in SettingsSection::ALL {
            assert!(!group.label().is_empty());
            assert!(!seen.contains(&group.label()));
            seen.push(group.label());
        }
        assert_eq!(seen.len(), SettingsSection::ALL.len());
    }

    #[test]
    fn switching_the_section_shows_exactly_one_panel() {
        let mut app = App::new();
        app.insert_resource(SettingsSection::Training);
        app.add_systems(Update, sync_group_panels);

        let panels: Vec<(SettingsSection, Entity)> = SettingsSection::ALL
            .into_iter()
            .map(|group| {
                let entity = app
                    .world_mut()
                    .spawn((Node::default(), SettingsGroupPanel(group)))
                    .id();
                (group, entity)
            })
            .collect();

        let assert_visible = |app: &App, active: SettingsSection| {
            for (group, entity) in &panels {
                let display = app
                    .world()
                    .entity(*entity)
                    .get::<Node>()
                    .expect("panel node")
                    .display;
                let expected = if *group == active {
                    Display::Flex
                } else {
                    Display::None
                };
                assert_eq!(display, expected, "{group:?}");
            }
        };

        app.update();
        assert_visible(&app, SettingsSection::Training);

        *app.world_mut().resource_mut::<SettingsSection>() = SettingsSection::Safety;
        app.update();
        assert_visible(&app, SettingsSection::Safety);
    }

    #[test]
    fn settings_copy_avoids_absolute_and_medical_wording() {
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方"];
        let mut notes: Vec<&str> =
            vec![SAVE_HINT, DEMO_HINT, OFFLINE_PROMISE, READ_ONLY_SAFETY_NOTE];
        for section in SettingsSection::ALL {
            notes.push(section.label());
            notes.push(section.subtitle());
        }
        for mode in [DemoMode::Full, DemoMode::Brief, DemoMode::Skip] {
            notes.push(demo_mode_label(mode));
        }
        for (key, action) in SHORTCUTS {
            notes.push(key);
            notes.push(action);
        }
        for notice in [
            ConfigNotice::Ok,
            ConfigNotice::Unreadable,
            ConfigNotice::Corrupt,
            ConfigNotice::UnsupportedVersion,
        ] {
            if let Some(message) = notice.message() {
                notes.push(message);
            }
        }
        for text in notes {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains banned word {word}");
            }
        }
    }

    #[test]
    fn invalid_steps_do_not_panic_or_leave_the_range() {
        let mut session = session();
        apply_step(&mut session, StepperKind::Sets, i16::MIN);
        assert_eq!(session.quick_start().sets(), 1);
        apply_step(&mut session, StepperKind::Sets, i16::MAX);
        assert_eq!(session.quick_start().sets(), 5);
        apply_step(&mut session, StepperKind::Reps, i16::MAX);
        assert_eq!(session.quick_start().target_reps(), 12);
        apply_step(&mut session, StepperKind::Rest, i16::MAX);
        assert_eq!(session.quick_start().rest_seconds(), 90);
        apply_step(&mut session, StepperKind::InterExerciseRest, i16::MAX);
        assert_eq!(
            session.inter_exercise_rest_seconds(),
            INTER_EXERCISE_REST_MAX
        );
    }

    #[test]
    fn every_toggle_round_trips_through_the_runtime_view() {
        let mut session = session();
        for kind in [
            ToggleKind::AutoCountdown,
            ToggleKind::CompanionWindow,
            ToggleKind::FullscreenOnWorkout,
            ToggleKind::LargeText,
        ] {
            let before = toggle_value(&session, kind);
            apply_toggle(&mut session, kind);
            assert_ne!(toggle_value(&session, kind), before, "{kind:?}");
            apply_toggle(&mut session, kind);
            assert_eq!(toggle_value(&session, kind), before, "{kind:?}");
        }
        assert!(!session.fullscreen());
        apply_toggle(&mut session, ToggleKind::Fullscreen);
        assert!(session.fullscreen());
    }

    fn toggle_value(session: &AppSession, kind: ToggleKind) -> bool {
        match kind {
            ToggleKind::AutoCountdown => session.auto_countdown(),
            ToggleKind::CompanionWindow => session.companion_window(),
            ToggleKind::Fullscreen => session.fullscreen(),
            ToggleKind::FullscreenOnWorkout => session.fullscreen_on_workout(),
            ToggleKind::LargeText => session.large_text(),
        }
    }

    #[test]
    fn the_settings_page_is_reachable_after_the_safety_gate() {
        let session = session();
        assert!(session.can_start_workout());
        assert_eq!(Screen::Settings.nav_section(), Some(NavSection::Settings));
    }

    #[test]
    fn the_license_source_matches_the_assets_manifest() {
        // The UI never hand-copies the list; it reads the same constant the
        // parser tests use.
        assert!(crate::settings_license::LICENSE_MANIFEST.contains("# Assets"));
        let entries = bundled_licenses_from_assets();
        assert!(entries.iter().all(|entry| !entry.asset.is_empty()));
        assert!(entries.iter().all(|entry| !entry.license.is_empty()));
    }
}

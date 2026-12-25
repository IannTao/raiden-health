//! 「示范角色」settings group (#35).
//!
//! This module owns the settings-side character library: validation before a
//! local `.glb` becomes the current role, the list of previously used local
//! roles, cache deletion and the one-click return to the bundled CC0
//! placeholder.
//!
//! The list is an index, not a copy. Only the user's own path and light
//! metadata are persisted in `session.json`; model bytes stay in the user's
//! folder and the per-run asset cache. The pure selection rules below are
//! exercised without a window, and the Bevy systems only render them.

use std::path::Path;

use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::ui_widgets::observe;
use raiden_avatar::{AvatarError, GlbAvatarLoader};
use raiden_store::MAX_CACHED_AVATARS;

use crate::avatar::{AvatarPicker, AvatarState, request_local_avatar};
use crate::screens::Screen;
use crate::screens::settings_avatar_preview::{
    self, AvatarPreviewNoticeText, AvatarPreviewPlaceholder, AvatarPreviewState,
    AvatarPreviewStatusText, AvatarPreviewToggleLabel, AvatarPreviewViewport,
};
use crate::session::{AppSession, SaveStatus, SessionStoreResource, persist};
use crate::{theme, ui};

/// Label of the native picker button.
pub const LABEL_PICK: &str = "选择本地 .glb";
/// Label of the one-click return to the bundled character.
pub const LABEL_RESTORE_BUILTIN: &str = "恢复内置 CC0 默认角色";
/// Shown under the current-role card when no local file is selected.
pub const BUILTIN_DETAIL: &str = "随包自带的 CC0 占位角色，不需要本地文件。";
/// Hint while the native dialog is open.
pub const PICKER_OPEN_HINT: &str = "请在系统窗口中选择一个 .glb 文件…";
/// Default hint when no action-result notice is shown.
pub const SELECT_HINT: &str =
    "支持 GLB 2.0，单个文件不超过 64 MB，并包含髋部、脊柱、左右大腿与左右小腿等必需骨骼。";
/// Compliance copy required by #35.
pub const COMPLIANCE_NOTE: &str = "角色缓存只记录你本机文件的路径与大小，不复制模型内容、不随安装包分发第三方版权模型；随包分发的只有仓库自研的 CC0 占位角色。";
/// Gentle explanation of what deleting a cache entry does.
pub const DELETE_HINT: &str = "「删除缓存」只会移除这条列表记录，不会删除你本地的原文件。";

const LABEL_SWITCH: &str = "切换";
const LABEL_DELETE: &str = "删除缓存";
const LABEL_EMPTY: &str = "还没有缓存过本地角色。选择一次本地 .glb 后会出现在这里。";
const LABEL_CURRENT: &str = "当前角色";

/// One action result shown under the current-role card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryNotice {
    /// Warning styling for a rejected or failed action.
    pub warning: bool,
    /// User-facing Chinese message.
    pub text: String,
}

/// Latest action result for the settings group.
#[derive(Resource, Debug, Default)]
pub struct AvatarLibraryNotice(pub Option<LibraryNotice>);

impl AvatarLibraryNotice {
    /// Shows an informational result.
    pub fn info(&mut self, text: impl Into<String>) {
        self.0 = Some(LibraryNotice {
            warning: false,
            text: text.into(),
        });
    }

    /// Shows a warning result.
    pub fn warning(&mut self, text: impl Into<String>) {
        self.0 = Some(LibraryNotice {
            warning: true,
            text: text.into(),
        });
    }

    /// Clears the result and falls back to the default hint.
    pub fn clear(&mut self) {
        self.0 = None;
    }
}

/// Result of a settings-side character action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AvatarActionOutcome {
    /// The change was applied (and should be persisted).
    Applied(String),
    /// The change was refused; the current role is unchanged.
    Rejected(String),
}

impl AvatarActionOutcome {
    /// The message to show to the user.
    pub fn message(&self) -> &str {
        match self {
            Self::Applied(message) | Self::Rejected(message) => message,
        }
    }

    /// Whether the outcome needs warning styling.
    pub const fn is_rejection(&self) -> bool {
        matches!(self, Self::Rejected(_))
    }
}

/// Read-only summary of the persisted current role for the settings card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentRoleStatus {
    /// Display name of the active role.
    pub name: String,
    /// Where the role comes from.
    pub detail: String,
    /// Why the persisted file cannot be used right now, if anything.
    pub warning: Option<String>,
}

/// Validates a freshly picked file and makes it the current role.
///
/// A rejected file is non-destructive: the current role stays exactly as it
/// was (acceptance 1). This is the settings half of the same rule the
/// demonstration screen applies to its picker.
pub fn select_local_avatar(
    session: &mut AppSession,
    loader: &GlbAvatarLoader,
    path: &Path,
) -> AvatarActionOutcome {
    match loader.validate_path(path) {
        Ok(_) => {
            session.remember_avatar(Some(path.to_path_buf()));
            AvatarActionOutcome::Applied(format!(
                "已切换到「{}」，当前角色会在下次启动时自动恢复。",
                display_name(path)
            ))
        }
        Err(error) => AvatarActionOutcome::Rejected(select_failure_message(path, &error)),
    }
}

/// Switches to one entry from the cache list.
///
/// A cached file that disappeared or no longer validates falls back to the
/// built-in character with a clear reason (acceptance 4). The list entry is
/// kept so it can be retried when the file comes back.
pub fn switch_cached_avatar(
    session: &mut AppSession,
    loader: &GlbAvatarLoader,
    path: &str,
) -> AvatarActionOutcome {
    let path_buf = Path::new(path);
    match loader.validate_path(path_buf) {
        Ok(_) => {
            session.remember_avatar(Some(path_buf.to_path_buf()));
            AvatarActionOutcome::Applied(format!(
                "已切换到「{}」，当前角色会在下次启动时自动恢复。",
                display_name(path_buf)
            ))
        }
        Err(error) => {
            session.remember_avatar(None);
            AvatarActionOutcome::Rejected(format!(
                "「{}」暂时无法使用：{} 已自动回到内置 CC0 默认角色；文件恢复后可再次切换。",
                display_name(path_buf),
                error.user_message()
            ))
        }
    }
}

/// Removes one entry from the cache list.
///
/// The user's own file is never deleted. Removing the current role falls back
/// to the built-in character.
pub fn delete_cached_avatar(session: &mut AppSession, path: &str) -> AvatarActionOutcome {
    let name = display_name(Path::new(path));
    let was_current = session.current_avatar_is(path);
    if !session.remove_cached_avatar(path) {
        return AvatarActionOutcome::Rejected("这条缓存记录已经不在列表中了。".to_string());
    }
    let suffix = if was_current {
        format!("，当前角色已回到内置 CC0 默认角色。{DELETE_HINT}")
    } else {
        format!("。{DELETE_HINT}")
    };
    AvatarActionOutcome::Applied(format!("已从缓存列表移除「{name}」{suffix}"))
}

/// One-click return to the bundled CC0 placeholder.
///
/// The cache list is deliberately kept so the user can switch back to a local
/// role later.
pub fn restore_builtin_avatar(session: &mut AppSession) -> AvatarActionOutcome {
    session.remember_avatar(None);
    AvatarActionOutcome::Applied(
        "已恢复内置 CC0 默认角色；已缓存的本地角色仍保留在列表中。".to_string(),
    )
}

/// Builds the current-role card, including a startup validation warning.
pub fn current_role_status(session: &AppSession, loader: &GlbAvatarLoader) -> CurrentRoleStatus {
    let Some(path) = session.selected_avatar() else {
        return CurrentRoleStatus {
            name: "内置 CC0 默认角色".to_string(),
            detail: BUILTIN_DETAIL.to_string(),
            warning: None,
        };
    };
    match loader.validate_path(&path) {
        Ok(_) => CurrentRoleStatus {
            name: display_name(&path),
            detail: format!("本地文件：{}", path.display()),
            warning: None,
        },
        Err(error) => CurrentRoleStatus {
            name: display_name(&path),
            detail: format!("本地文件：{}", path.display()),
            warning: Some(format!(
                "「{}」暂时无法使用：{} 进入示范时会自动回退到内置角色。",
                display_name(&path),
                error.user_message()
            )),
        },
    }
}

/// File-name first, full path only as a fallback.
fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn select_failure_message(path: &Path, error: &AvatarError) -> String {
    format!(
        "无法使用「{}」：{} 当前角色保持不变。",
        display_name(path),
        error.user_message()
    )
}

/// Human-readable size used by the cache list.
pub fn format_size(bytes: u64) -> String {
    let kib = bytes as f64 / 1024.0;
    if kib < 1024.0 {
        format!("{kib:.0} KB")
    } else {
        format!("{:.1} MB", kib / 1024.0)
    }
}

#[derive(Component)]
struct CurrentRoleName;

#[derive(Component)]
struct CurrentRoleDetail;

#[derive(Component)]
struct CurrentRoleWarning;

#[derive(Component)]
struct AvatarNoticeText;

#[derive(Component, Clone, Copy)]
struct CacheRow(usize);

#[derive(Component, Clone, Copy)]
struct CacheRowName(usize);

#[derive(Component, Clone, Copy)]
struct CacheRowMeta(usize);

#[derive(Component, Clone, Copy)]
struct CacheRowBadge(usize);

#[derive(Component)]
struct CacheEmptyRow;

pub fn plugin(app: &mut App) {
    app.init_resource::<AvatarLibraryNotice>()
        .add_systems(OnEnter(Screen::Settings), reset_notice)
        .add_systems(
            Update,
            (
                poll_avatar_picker,
                sync_current_role,
                sync_cache_rows,
                sync_notice,
            )
                .run_if(in_state(Screen::Settings)),
        );
}

fn reset_notice(mut notice: ResMut<AvatarLibraryNotice>) {
    notice.clear();
}

/// Applies a settings action, persists it and updates the notice.
fn apply_and_persist(
    session: &mut AppSession,
    store: &SessionStoreResource,
    status: &mut SaveStatus,
    notice: &mut AvatarLibraryNotice,
    outcome: AvatarActionOutcome,
) {
    if outcome.is_rejection() {
        notice.warning(outcome.message().to_string());
    } else {
        notice.info(outcome.message().to_string());
    }
    persist(session, store, status);
}

fn poll_avatar_picker(
    mut picker: ResMut<AvatarPicker>,
    state: Res<AvatarState>,
    mut session: ResMut<AppSession>,
    store: Res<SessionStoreResource>,
    mut status: ResMut<SaveStatus>,
    mut notice: ResMut<AvatarLibraryNotice>,
) {
    match picker.poll() {
        crate::avatar::picker::PickerEvent::Picked(path) => {
            let outcome = select_local_avatar(&mut session, &state.loader, &path);
            apply_and_persist(&mut session, &store, &mut status, &mut notice, outcome);
        }
        crate::avatar::picker::PickerEvent::Cancelled => {
            notice.clear();
        }
        crate::avatar::picker::PickerEvent::Idle => {}
    }
}

/// The settings-page group body.
pub fn spawn(parent: &mut ChildSpawnerCommands<'_>, session: &AppSession) {
    let loader = GlbAvatarLoader::new();
    let status = current_role_status(session, &loader);
    let cache = session.avatar_cache();

    parent.spawn(section_title("当前角色与实时预览"));
    parent
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            align_items: AlignItems::FlexStart,
            column_gap: px(16),
            row_gap: px(16),
            ..default()
        })
        .with_children(|row| {
            row.spawn(Node {
                flex_grow: 1.0,
                flex_basis: px(320),
                min_width: px(300),
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                ..default()
            })
            .with_children(|left| {
                left.spawn(current_role_card(status));
                left.spawn(Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: px(8),
                    row_gap: px(8),
                    ..default()
                })
                .with_children(|buttons| {
                    buttons.spawn(pick_button());
                    buttons.spawn(restore_button());
                });
                left.spawn((
                    ui::paragraph(SELECT_HINT, 13.0, theme::TEXT_FAINT),
                    AvatarNoticeText,
                ));
            });
            row.spawn(preview_card());
        });
    parent.spawn(ui::paragraph(
        settings_avatar_preview::PREVIEW_HINT,
        13.0,
        theme::TEXT_FAINT,
    ));

    parent.spawn(section_title("角色缓存管理"));
    parent.spawn(ui::paragraph(COMPLIANCE_NOTE, 13.5, theme::TEXT_MUTED));
    parent.spawn(ui::paragraph(DELETE_HINT, 13.0, theme::TEXT_FAINT));

    parent.spawn((
        Node {
            width: percent(100),
            padding: UiRect::axes(px(14), px(10)),
            border_radius: BorderRadius::all(px(12)),
            display: if cache.is_empty() {
                Display::Flex
            } else {
                Display::None
            },
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        CacheEmptyRow,
        children![ui::text(LABEL_EMPTY, 14.0, theme::TEXT_MUTED)],
    ));

    for index in 0..MAX_CACHED_AVATARS {
        spawn_cache_row(parent, index, cache.get(index));
    }
}

fn preview_card() -> impl Bundle {
    (
        Node {
            flex_grow: 1.0,
            flex_basis: px(320),
            min_width: px(320),
            flex_direction: FlexDirection::Column,
            row_gap: px(8),
            padding: UiRect::all(px(12)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(16)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            (
                Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: px(8),
                    ..default()
                },
                children![
                    ui::text(
                        settings_avatar_preview::PREVIEW_TITLE,
                        16.0,
                        theme::TEXT_PRIMARY
                    ),
                    preview_toggle_button(),
                ],
            ),
            (
                Node {
                    width: percent(100),
                    height: px(280),
                    position_type: PositionType::Relative,
                    padding: UiRect::all(px(4)),
                    border_radius: BorderRadius::all(px(12)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.02, 0.025, 0.03)),
                children![
                    (
                        Node {
                            width: percent(100),
                            height: percent(100),
                            ..default()
                        },
                        AvatarPreviewViewport,
                    ),
                    (
                        Node {
                            position_type: PositionType::Absolute,
                            left: px(0),
                            top: px(0),
                            width: percent(100),
                            height: percent(100),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        children![(
                            ui::text(
                                settings_avatar_preview::PREVIEW_PLACEHOLDER_PREPARING,
                                14.0,
                                theme::TEXT_MUTED
                            ),
                            AvatarPreviewPlaceholder,
                        )],
                    ),
                ],
            ),
            (
                ui::text(
                    settings_avatar_preview::PREVIEW_STATUS_BUILTIN,
                    13.0,
                    theme::TEXT_MUTED
                ),
                AvatarPreviewStatusText,
            ),
            (
                ui::paragraph("", 13.0, theme::WARNING),
                AvatarPreviewNoticeText,
            ),
        ],
    )
}

fn preview_toggle_button() -> impl Bundle {
    (
        ui::button_marked(
            settings_avatar_preview::PREVIEW_LABEL_TO_REST,
            13.0,
            ui::ButtonPalette::secondary(),
            px(148),
            AvatarPreviewToggleLabel,
        ),
        observe(
            |_: On<PointerClick>, mut preview: ResMut<AvatarPreviewState>| {
                preview.toggle_action();
            },
        ),
    )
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

fn current_role_card(status: CurrentRoleStatus) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(4),
            padding: UiRect::all(px(16)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(14)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            (
                ui::text(status.name, 20.0, theme::TEXT_PRIMARY),
                CurrentRoleName
            ),
            (
                ui::text(status.detail, 13.0, theme::TEXT_MUTED),
                CurrentRoleDetail
            ),
            ((
                ui::text("", 13.0, theme::WARNING),
                Node {
                    display: if status.warning.is_some() {
                        Display::Flex
                    } else {
                        Display::None
                    },
                    ..default()
                },
                CurrentRoleWarning,
            ),),
        ],
    )
}

fn pick_button() -> impl Bundle {
    (
        ui::button(LABEL_PICK, 15.0, ui::ButtonPalette::secondary(), px(172)),
        observe(
            |_: On<PointerClick>,
             mut picker: ResMut<AvatarPicker>,
             mut notice: ResMut<AvatarLibraryNotice>| {
                request_local_avatar(&mut picker);
                notice.info(PICKER_OPEN_HINT);
            },
        ),
    )
}

fn restore_button() -> impl Bundle {
    (
        ui::button(
            LABEL_RESTORE_BUILTIN,
            15.0,
            ui::ButtonPalette::secondary(),
            px(224),
        ),
        observe(
            |_: On<PointerClick>,
             mut session: ResMut<AppSession>,
             store: Res<SessionStoreResource>,
             mut status: ResMut<SaveStatus>,
             mut notice: ResMut<AvatarLibraryNotice>| {
                let outcome = restore_builtin_avatar(&mut session);
                apply_and_persist(&mut session, &store, &mut status, &mut notice, outcome);
            },
        ),
    )
}

fn spawn_cache_row(
    parent: &mut ChildSpawnerCommands<'_>,
    index: usize,
    entry: Option<&raiden_store::CachedAvatar>,
) {
    let name = entry.map(|entry| entry.name.clone()).unwrap_or_default();
    let meta = entry
        .map(|entry| format!("{} · {}", format_size(entry.size_bytes), entry.path))
        .unwrap_or_default();
    parent.spawn((
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(12),
            padding: UiRect::axes(px(14), px(10)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            display: if entry.is_some() {
                Display::Flex
            } else {
                Display::None
            },
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        BorderColor::all(theme::SURFACE_BORDER),
        CacheRow(index),
        children![
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(2),
                    flex_grow: 1.0,
                    min_width: px(0),
                    ..default()
                },
                children![
                    (
                        Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: px(8),
                            ..default()
                        },
                        children![
                            (
                                ui::text(name, 15.0, theme::TEXT_PRIMARY),
                                CacheRowName(index)
                            ),
                            (ui::text("", 12.0, theme::ACCENT), CacheRowBadge(index)),
                        ],
                    ),
                    (ui::text(meta, 12.0, theme::TEXT_FAINT), CacheRowMeta(index)),
                ],
            ),
            (
                Node {
                    flex_direction: FlexDirection::Row,
                    column_gap: px(8),
                    flex_shrink: 0.0,
                    ..default()
                },
                children![cache_switch_button(index), cache_delete_button(index),],
            ),
        ],
    ));
}

fn cache_switch_button(index: usize) -> impl Bundle {
    (
        ui::button(LABEL_SWITCH, 14.0, ui::ButtonPalette::secondary(), px(84)),
        observe(
            move |_: On<PointerClick>,
                  mut session: ResMut<AppSession>,
                  state: Res<AvatarState>,
                  store: Res<SessionStoreResource>,
                  mut status: ResMut<SaveStatus>,
                  mut notice: ResMut<AvatarLibraryNotice>| {
                let Some(path) = session
                    .avatar_cache()
                    .get(index)
                    .map(|entry| entry.path.clone())
                else {
                    return;
                };
                let outcome = switch_cached_avatar(&mut session, &state.loader, &path);
                apply_and_persist(&mut session, &store, &mut status, &mut notice, outcome);
            },
        ),
    )
}

fn cache_delete_button(index: usize) -> impl Bundle {
    (
        ui::button(LABEL_DELETE, 14.0, ui::ButtonPalette::secondary(), px(112)),
        observe(
            move |_: On<PointerClick>,
                  mut session: ResMut<AppSession>,
                  store: Res<SessionStoreResource>,
                  mut status: ResMut<SaveStatus>,
                  mut notice: ResMut<AvatarLibraryNotice>| {
                let Some(path) = session
                    .avatar_cache()
                    .get(index)
                    .map(|entry| entry.path.clone())
                else {
                    return;
                };
                let outcome = delete_cached_avatar(&mut session, &path);
                apply_and_persist(&mut session, &store, &mut status, &mut notice, outcome);
            },
        ),
    )
}

type WarningQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Text, &'static mut Node),
    (
        With<CurrentRoleWarning>,
        Without<CurrentRoleName>,
        Without<CurrentRoleDetail>,
    ),
>;

type BadgeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static CacheRowBadge,
        &'static mut Text,
        &'static mut TextColor,
    ),
    (Without<CacheRowName>, Without<CacheRowMeta>),
>;

fn sync_current_role(
    session: Res<AppSession>,
    state: Res<AvatarState>,
    mut names: Query<&mut Text, With<CurrentRoleName>>,
    mut details: Query<&mut Text, (With<CurrentRoleDetail>, Without<CurrentRoleName>)>,
    mut warnings: WarningQuery,
) {
    if !session.is_changed() {
        return;
    }
    let status = current_role_status(&session, &state.loader);
    for mut text in &mut names {
        if text.as_str() != status.name {
            **text = status.name.clone();
        }
    }
    for mut text in &mut details {
        if text.as_str() != status.detail {
            **text = status.detail.clone();
        }
    }
    for (mut text, mut node) in &mut warnings {
        match &status.warning {
            Some(warning) => {
                if text.as_str() != warning {
                    **text = warning.clone();
                }
                node.display = Display::Flex;
            }
            None => {
                node.display = Display::None;
            }
        }
    }
}

fn sync_cache_rows(
    session: Res<AppSession>,
    mut rows: Query<(&CacheRow, &mut Node)>,
    mut names: Query<(&CacheRowName, &mut Text)>,
    mut metas: Query<(&CacheRowMeta, &mut Text), Without<CacheRowName>>,
    mut badges: BadgeQuery,
    mut empty: Query<&mut Node, (With<CacheEmptyRow>, Without<CacheRow>)>,
) {
    if !session.is_changed() {
        return;
    }
    let cache = session.avatar_cache();
    for (row, mut node) in &mut rows {
        node.display = if row.0 < cache.len() {
            Display::Flex
        } else {
            Display::None
        };
    }
    for mut node in &mut empty {
        node.display = if cache.is_empty() {
            Display::Flex
        } else {
            Display::None
        };
    }
    for (marker, mut text) in &mut names {
        let value = cache
            .get(marker.0)
            .map(|entry| entry.name.as_str())
            .unwrap_or("");
        if text.as_str() != value {
            **text = value.to_string();
        }
    }
    for (marker, mut text) in &mut metas {
        let value = cache
            .get(marker.0)
            .map(|entry| format!("{} · {}", format_size(entry.size_bytes), entry.path))
            .unwrap_or_default();
        if text.as_str() != value {
            **text = value;
        }
    }
    for (marker, mut text, mut color) in &mut badges {
        let current = cache
            .get(marker.0)
            .is_some_and(|entry| session.current_avatar_is(&entry.path));
        let value = if current { LABEL_CURRENT } else { "" };
        if text.as_str() != value {
            **text = value.to_string();
        }
        color.0 = if current {
            theme::ACCENT
        } else {
            theme::TEXT_FAINT
        };
    }
}

fn sync_notice(
    notice: Res<AvatarLibraryNotice>,
    mut texts: Query<(&mut Text, &mut TextColor), With<AvatarNoticeText>>,
) {
    if !notice.is_changed() {
        return;
    }
    for (mut text, mut color) in &mut texts {
        match &notice.0 {
            Some(message) => {
                if text.as_str() != message.text {
                    **text = message.text.clone();
                }
                color.0 = if message.warning {
                    theme::WARNING
                } else {
                    theme::ACCENT
                };
            }
            None => {
                if text.as_str() != SELECT_HINT {
                    **text = SELECT_HINT.to_string();
                }
                color.0 = theme::TEXT_FAINT;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::same_avatar_path;
    use raiden_avatar::synthetic::{MIXAMO_BONES, glb_with_nodes, minimal_glb};
    use raiden_domain::WorkoutPreferences;
    use raiden_store::{SessionSnapshot, SessionStore};
    use tempfile::tempdir;

    fn session() -> AppSession {
        AppSession::from_snapshot(SessionSnapshot::new(true, WorkoutPreferences::default()))
    }

    fn write_valid(path: &Path) {
        std::fs::write(path, glb_with_nodes(MIXAMO_BONES)).unwrap();
    }

    #[test]
    fn a_valid_local_role_becomes_the_shared_current_role() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("coach.glb");
        write_valid(&path);
        let loader = GlbAvatarLoader::new();
        let mut session = session();

        let outcome = select_local_avatar(&mut session, &loader, &path);

        assert!(!outcome.is_rejection(), "{}", outcome.message());
        assert_eq!(session.selected_avatar().as_deref(), Some(path.as_path()));
        assert_eq!(session.avatar_cache()[0].path, path.display().to_string());
        assert!(session.current_avatar_is(&path.display().to_string()));

        // The demonstration screen restores the very same field.
        assert_eq!(
            crate::avatar::avatar_choice_for(session.selected_avatar()),
            crate::avatar::AvatarChoice::External(path)
        );
    }

    #[test]
    fn an_oversized_file_is_rejected_and_the_current_role_is_unchanged() {
        let directory = tempdir().unwrap();
        let current = directory.path().join("current.glb");
        let huge = directory.path().join("huge.glb");
        write_valid(&current);
        write_valid(&huge);
        // Sparse-length fixture: the loader checks metadata before reading.
        let file = std::fs::OpenOptions::new().write(true).open(&huge).unwrap();
        file.set_len(64 * 1024 * 1024 + 1).unwrap();
        drop(file);
        let loader = GlbAvatarLoader::new();
        let mut session = session();
        select_local_avatar(&mut session, &loader, &current);
        let before = session.snapshot();

        let outcome = select_local_avatar(&mut session, &loader, &huge);

        assert!(outcome.is_rejection());
        assert!(outcome.message().contains("上限"), "{}", outcome.message());
        assert!(
            outcome.message().contains("当前角色保持不变"),
            "{}",
            outcome.message()
        );
        assert_eq!(session.snapshot(), before);
    }

    #[test]
    fn a_non_glb2_file_is_rejected_with_its_reason() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("legacy.glb");
        let document = serde_json::json!({
            "asset": { "version": "1.0" },
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "name": "Hips" }],
            "meshes": [{ "primitives": [] }]
        });
        std::fs::write(&path, raiden_avatar::synthetic::glb_from_json(&document)).unwrap();
        let loader = GlbAvatarLoader::new();
        let mut session = session();

        let outcome = select_local_avatar(&mut session, &loader, &path);

        assert!(outcome.is_rejection());
        assert!(
            outcome.message().contains("glTF 版本") || outcome.message().contains("2.x"),
            "{}",
            outcome.message()
        );
        assert!(outcome.message().contains("当前角色保持不变"));
        assert_eq!(session.selected_avatar(), None);
    }

    #[test]
    fn a_file_without_the_required_bones_is_rejected() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("prop.glb");
        std::fs::write(&path, minimal_glb(false)).unwrap();
        let loader = GlbAvatarLoader::new();
        let mut session = session();

        let outcome = select_local_avatar(&mut session, &loader, &path);

        assert!(outcome.is_rejection());
        assert!(
            outcome.message().contains("骨骼不匹配"),
            "{}",
            outcome.message()
        );
        assert!(outcome.message().contains("髋部"), "{}", outcome.message());
        assert_eq!(session.selected_avatar(), None);
    }

    #[test]
    fn switching_a_missing_cached_role_falls_back_to_the_builtin() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("gone.glb");
        write_valid(&path);
        let loader = GlbAvatarLoader::new();
        let mut session = session();
        select_local_avatar(&mut session, &loader, &path);
        std::fs::remove_file(&path).unwrap();

        let outcome = switch_cached_avatar(&mut session, &loader, &path.display().to_string());

        assert!(outcome.is_rejection());
        assert!(
            outcome.message().contains("未找到"),
            "{}",
            outcome.message()
        );
        assert!(
            outcome.message().contains("已自动回到内置"),
            "{}",
            outcome.message()
        );
        assert_eq!(session.selected_avatar(), None);
        assert_eq!(
            session.avatar_cache().len(),
            1,
            "the entry stays so the file can be retried"
        );
    }

    #[test]
    fn deleting_the_current_cache_entry_returns_to_the_builtin() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("coach.glb");
        write_valid(&path);
        let loader = GlbAvatarLoader::new();
        let mut session = session();
        select_local_avatar(&mut session, &loader, &path);

        let outcome = delete_cached_avatar(&mut session, &path.display().to_string());

        assert!(!outcome.is_rejection());
        assert!(outcome.message().contains("不会删除你本地的原文件"));
        assert_eq!(session.selected_avatar(), None);
        assert!(session.avatar_cache().is_empty());
        assert!(path.exists(), "the user's own file is untouched");
    }

    #[test]
    fn restoring_the_builtin_keeps_the_cache_list() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("coach.glb");
        write_valid(&path);
        let loader = GlbAvatarLoader::new();
        let mut session = session();
        select_local_avatar(&mut session, &loader, &path);

        let outcome = restore_builtin_avatar(&mut session);

        assert!(!outcome.is_rejection());
        assert_eq!(session.selected_avatar(), None);
        assert_eq!(session.avatar_cache().len(), 1);
        assert_eq!(session.avatar_cache()[0].path, path.display().to_string());
    }

    #[test]
    fn the_choice_and_cache_survive_a_store_rebuild() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("coach.glb");
        write_valid(&path);
        let session_path = directory.path().join("session.json");
        let loader = GlbAvatarLoader::new();

        {
            let store = SessionStore::new(&session_path);
            let mut session = session();
            select_local_avatar(&mut session, &loader, &path);
            store.save(&session.snapshot()).unwrap();
        }

        let reloaded = AppSession::from_snapshot(SessionStore::new(&session_path).load().session);
        assert_eq!(
            reloaded.selected_avatar().as_deref(),
            Some(path.as_path()),
            "the settings page and the demonstration page share one value"
        );
        assert_eq!(reloaded.avatar_cache().len(), 1);
        assert_eq!(reloaded.avatar_cache()[0].path, path.display().to_string());
    }

    #[test]
    fn the_startup_card_explains_a_missing_persisted_role() {
        let directory = tempdir().unwrap();
        let missing = directory.path().join("gone.glb");
        let mut snapshot = SessionSnapshot::new(true, WorkoutPreferences::default());
        snapshot.avatar.selected_path = Some(missing.display().to_string());
        let session = AppSession::from_snapshot(snapshot);

        let status = current_role_status(&session, &GlbAvatarLoader::new());

        assert_eq!(status.name, "gone.glb");
        let warning = status.warning.expect("a warning is shown");
        assert!(warning.contains("未找到"), "{warning}");
        assert!(warning.contains("自动回退"), "{warning}");
    }

    #[test]
    fn the_size_label_is_readable() {
        assert_eq!(format_size(0), "0 KB");
        assert_eq!(format_size(2_048), "2 KB");
        assert_eq!(format_size(2 * 1024 * 1024), "2.0 MB");
    }

    #[test]
    fn the_avatar_copy_avoids_absolute_and_medical_wording() {
        let mut samples: Vec<String> = vec![
            LABEL_PICK,
            LABEL_RESTORE_BUILTIN,
            BUILTIN_DETAIL,
            PICKER_OPEN_HINT,
            SELECT_HINT,
            COMPLIANCE_NOTE,
            DELETE_HINT,
            LABEL_SWITCH,
            LABEL_DELETE,
            LABEL_EMPTY,
            LABEL_CURRENT,
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        samples.push(restore_builtin_avatar(&mut session()).message().to_string());
        samples.push(
            delete_cached_avatar(&mut session(), "C:\\models\\gone.glb")
                .message()
                .to_string(),
        );

        for text in samples {
            for banned in ["标准", "错误", "不达标", "诊断", "治疗", "处方"] {
                assert!(!text.contains(banned), "{text:?} contains {banned}");
            }
            assert!(!text.trim().is_empty());
        }
        assert!(COMPLIANCE_NOTE.contains("不随安装包分发"));
        assert!(COMPLIANCE_NOTE.contains("CC0"));
    }

    #[test]
    fn the_cache_list_keeps_the_newest_role_first_and_deduplicates() {
        let directory = tempdir().unwrap();
        let first = directory.path().join("first.glb");
        let second = directory.path().join("second.glb");
        write_valid(&first);
        write_valid(&second);
        let loader = GlbAvatarLoader::new();
        let mut session = session();

        select_local_avatar(&mut session, &loader, &first);
        select_local_avatar(&mut session, &loader, &second);
        select_local_avatar(&mut session, &loader, &first);

        let paths: Vec<&str> = session
            .avatar_cache()
            .iter()
            .map(|entry| entry.path.as_str())
            .collect();
        assert_eq!(
            paths,
            vec![first.display().to_string(), second.display().to_string()]
        );
        assert!(same_avatar_path(
            &session.avatar_cache()[0].path,
            &first.display().to_string()
        ));
    }
}

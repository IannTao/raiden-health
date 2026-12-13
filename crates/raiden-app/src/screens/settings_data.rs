//! 「数据与隐私」settings group (#46).
//!
//! Shows where the three data files live, exports one JSON backup, imports a
//! backup in replace style, and offers the two destructive actions behind an
//! explicit second confirmation. All file rules live in `raiden-store` and
//! [`crate::data_backup`]; this module only renders them and routes clicks.

use std::path::Path;

use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use raiden_history::TrainingHistory;
use raiden_plan::PlanLibrary;
use raiden_store::SessionSnapshot;

use crate::avatar::AvatarState;
use crate::data_backup::{
    AppliedImport, BACKUP_CONTENTS_HINT, BackupDialog, BackupDialogResult, DATA_HINT, DataConfirm,
    DataConfirmState, DataNotice, DataNoticeResource, EXPORT_CANCELLED, EXPORT_HINT,
    EXPORT_SAVED_PREFIX, FACTORY_RESET_DONE, FOLDER_OPENED, HISTORY_CLEARED, IMPORT_CANCELLED,
    IMPORT_HINT, RETENTION_HINT, apply_import, backup_stamp, confirm_pending, default_file_name,
    exported_at, open_data_directory,
};
use crate::history::TrainingHistoryResource;
use crate::plan_state::PlanLibraryResource;
use crate::screens::Screen;
use crate::session::{AppSession, ConfigNotice, SaveStatus, SessionStoreResource};
use crate::{theme, ui};

/// Hint shown while the native dialog waits for the user.
pub const DIALOG_WAITING_HINT: &str = "系统文件窗口已打开，请在那里完成选择…";

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum DataActionButton {
    Export,
    Import,
    OpenFolder,
    RequestClear,
    RequestFactory,
    Confirm,
    Cancel,
}

#[derive(Component)]
struct DataNoticeText;

#[derive(Component, Clone, Copy)]
struct DataConfirmCard(DataConfirm);

pub fn plugin(app: &mut App) {
    app.init_resource::<DataNoticeResource>()
        .init_resource::<DataConfirmState>()
        .init_resource::<BackupDialog>()
        .add_systems(OnEnter(Screen::Settings), reset_state)
        .add_systems(
            Update,
            (poll_backup_dialog, sync_notice, sync_confirm_cards)
                .run_if(in_state(Screen::Settings)),
        );
}

fn reset_state(mut notice: ResMut<DataNoticeResource>, mut confirm: ResMut<DataConfirmState>) {
    notice.clear();
    confirm.cancel();
}

fn spawn_action_button(
    parent: &mut ChildSpawnerCommands<'_>,
    label: &'static str,
    action: DataActionButton,
) {
    parent
        .spawn((
            ui::button(label, 14.0, ui::ButtonPalette::secondary(), px(180)),
            action,
        ))
        .observe(on_data_action);
}

/// The settings-page group body.
pub fn spawn(parent: &mut ChildSpawnerCommands<'_>, session: &AppSession, store_path: &Path) {
    let directory = store_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| parent.display().to_string())
        .unwrap_or_else(|| ".".to_string());

    parent.spawn(section_title("本地数据位置"));
    parent.spawn(data_path_card(&directory, session));
    parent
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(8),
            row_gap: px(8),
            ..default()
        })
        .with_children(|row| {
            spawn_action_button(row, "打开本地文件夹", DataActionButton::OpenFolder);
        });

    parent.spawn(section_title("备份与导入"));
    parent.spawn(ui::paragraph(BACKUP_CONTENTS_HINT, 13.5, theme::TEXT_MUTED));
    parent.spawn(ui::paragraph(EXPORT_HINT, 13.0, theme::TEXT_FAINT));
    parent.spawn(ui::paragraph(IMPORT_HINT, 13.0, theme::TEXT_FAINT));
    parent.spawn(ui::paragraph(RETENTION_HINT, 13.0, theme::TEXT_FAINT));
    parent
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(8),
            row_gap: px(8),
            ..default()
        })
        .with_children(|row| {
            spawn_action_button(row, "导出备份", DataActionButton::Export);
            spawn_action_button(row, "导入备份", DataActionButton::Import);
        });
    parent.spawn((ui::text(DATA_HINT, 13.0, theme::TEXT_MUTED), DataNoticeText));

    parent.spawn(section_title("清理数据"));
    parent.spawn(ui::paragraph(
        "清空历史与恢复出厂都只影响本机数据，不会上传或同步到任何地方；执行前都需要再确认一次。",
        13.0,
        theme::TEXT_FAINT,
    ));
    parent
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(8),
            row_gap: px(8),
            ..default()
        })
        .with_children(|row| {
            spawn_action_button(row, "清空历史记录", DataActionButton::RequestClear);
            spawn_action_button(row, "恢复出厂设置", DataActionButton::RequestFactory);
        });
    spawn_confirm_card(parent, DataConfirm::ClearHistory);
    spawn_confirm_card(parent, DataConfirm::FactoryReset);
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

fn data_path_card(directory: &str, session: &AppSession) -> impl Bundle {
    let role = session
        .selected_avatar()
        .map(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string())
        })
        .unwrap_or_else(|| "内置 CC0 默认角色".to_string());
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
            ui::text("数据目录", 13.0, theme::TEXT_FAINT),
            ui::paragraph(directory.to_string(), 14.0, theme::TEXT_PRIMARY),
            ui::paragraph(
                "session.json、plans.json 与 history.json 都保存在这里；角色模型仍留在你自己选择的位置。",
                12.5,
                theme::TEXT_FAINT
            ),
            ui::text(format!("当前示范角色：{role}"), 12.5, theme::TEXT_MUTED),
        ],
    )
}

fn spawn_confirm_card(parent: &mut ChildSpawnerCommands<'_>, kind: DataConfirm) {
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                padding: UiRect::all(px(18)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(14)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(theme::WARNING_SURFACE),
            BorderColor::all(theme::WARNING),
            DataConfirmCard(kind),
        ))
        .with_children(|card| {
            card.spawn(ui::text(kind.title(), 18.0, theme::TEXT_PRIMARY));
            card.spawn(ui::paragraph(kind.consequence(), 13.5, theme::TEXT_MUTED));
            card.spawn(Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                column_gap: px(10),
                row_gap: px(10),
                ..default()
            })
            .with_children(|row| {
                spawn_action_button(row, kind.confirm_label(), DataActionButton::Confirm);
                spawn_action_button(row, "先不处理", DataActionButton::Cancel);
            });
        });
}

#[allow(
    clippy::too_many_arguments,
    reason = "one observer receives every resource the data actions touch"
)]
fn on_data_action(
    trigger: On<PointerClick>,
    actions: Query<&DataActionButton>,
    mut session: ResMut<AppSession>,
    store: Res<SessionStoreResource>,
    mut history: ResMut<TrainingHistoryResource>,
    mut plans: ResMut<PlanLibraryResource>,
    mut notice: ResMut<DataNoticeResource>,
    mut confirm: ResMut<DataConfirmState>,
    mut dialog: ResMut<BackupDialog>,
    mut status: ResMut<SaveStatus>,
    mut config_notice: ResMut<ConfigNotice>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    let Ok(action) = actions.get(trigger.event().entity) else {
        return;
    };
    match *action {
        DataActionButton::Export => {
            let now = chrono::Local::now().fixed_offset();
            match raiden_store::export_backup(
                &session.snapshot(),
                &plans.0,
                &history.0,
                &exported_at(now),
            ) {
                Ok(contents) => {
                    dialog.open_export(default_file_name(now.date_naive()), contents);
                }
                Err(error) => notice.set(DataNotice::warning(format!(
                    "无法生成备份：{}",
                    error.user_message()
                ))),
            }
        }
        DataActionButton::Import => dialog.open_import(),
        DataActionButton::OpenFolder => {
            let directory = store
                .0
                .path()
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            match open_data_directory(&directory) {
                Ok(()) => notice.set(DataNotice::info(FOLDER_OPENED)),
                Err(message) => notice.set(DataNotice::warning(message)),
            }
        }
        DataActionButton::RequestClear => confirm.request(DataConfirm::ClearHistory),
        DataActionButton::RequestFactory => confirm.request(DataConfirm::FactoryReset),
        DataActionButton::Cancel => confirm.cancel(),
        DataActionButton::Confirm => match confirm_pending(&mut confirm, &store.0) {
            Ok(Some(crate::data_backup::ConfirmedData::HistoryCleared)) => {
                history.0 = TrainingHistory::new();
                *status = SaveStatus::Saved;
                notice.set(DataNotice::info(HISTORY_CLEARED));
            }
            Ok(Some(crate::data_backup::ConfirmedData::FactoryReset)) => {
                *session = AppSession::from_snapshot(SessionSnapshot::default());
                history.0 = TrainingHistory::new();
                plans.0 = PlanLibrary::new();
                *status = SaveStatus::Idle;
                *config_notice = ConfigNotice::Ok;
                notice.set(DataNotice::info(FACTORY_RESET_DONE));
                next_screen.set(Screen::SafetyGate);
            }
            Ok(None) => {}
            Err(notice_value) => notice.set(notice_value),
        },
    }
}

/// Applies one finished dialog result on the main thread, where the session,
/// history and plan resources can be replaced together.
#[allow(
    clippy::too_many_arguments,
    reason = "one poller applies the import result to session, history and plans together"
)]
fn poll_backup_dialog(
    mut dialog: ResMut<BackupDialog>,
    mut session: ResMut<AppSession>,
    store: Res<SessionStoreResource>,
    mut history: ResMut<TrainingHistoryResource>,
    mut plans: ResMut<PlanLibraryResource>,
    avatar: Res<AvatarState>,
    mut notice: ResMut<DataNoticeResource>,
    mut status: ResMut<SaveStatus>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    let Some(result) = dialog.poll() else {
        return;
    };
    match result {
        BackupDialogResult::Exported(path) => {
            notice.set(DataNotice::info(format!(
                "{EXPORT_SAVED_PREFIX}「{}」。",
                path.display()
            )));
        }
        BackupDialogResult::Picked(picked) => {
            let now = chrono::Local::now().fixed_offset();
            match apply_import(
                &mut session,
                &store.0,
                &picked.bytes,
                &backup_stamp(now),
                &avatar.loader,
            ) {
                Ok(AppliedImport {
                    data,
                    notice: applied,
                }) => {
                    history.0 = data.history;
                    plans.0 = data.plans;
                    *status = SaveStatus::Saved;
                    notice.set(applied);
                    if !session.can_start_workout() {
                        next_screen.set(Screen::SafetyGate);
                    }
                }
                Err(failure) => notice.set(failure),
            }
        }
        BackupDialogResult::ExportCancelled => {
            notice.set(DataNotice::info(EXPORT_CANCELLED));
        }
        BackupDialogResult::ImportCancelled => {
            notice.set(DataNotice::info(IMPORT_CANCELLED));
        }
        BackupDialogResult::Failed(message) => notice.set(DataNotice::warning(message)),
    }
}

fn sync_notice(
    notice: Res<DataNoticeResource>,
    dialog: Res<BackupDialog>,
    mut texts: Query<(&mut Text, &mut TextColor), With<DataNoticeText>>,
) {
    let (value, color) = match &notice.0 {
        Some(notice) => (
            notice.text.clone(),
            if notice.warning {
                theme::DANGER
            } else {
                theme::ACCENT
            },
        ),
        None if dialog.is_open() => (DIALOG_WAITING_HINT.to_string(), theme::TEXT_MUTED),
        None => (DATA_HINT.to_string(), theme::TEXT_MUTED),
    };
    for (mut text, mut text_color) in &mut texts {
        if text.as_str() != value {
            **text = value.clone();
        }
        text_color.0 = color;
    }
}

fn sync_confirm_cards(
    confirm: Res<DataConfirmState>,
    mut cards: Query<(&DataConfirmCard, &mut Node)>,
) {
    if !confirm.is_changed() {
        return;
    }
    for (card, mut node) in &mut cards {
        node.display = if confirm.0 == Some(card.0) {
            Display::Flex
        } else {
            Display::None
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_backup::{CLEAR_HISTORY_CONSEQUENCE, FACTORY_RESET_CONSEQUENCE};
    use crate::screens::SettingsSection;
    use raiden_domain::WorkoutPreferences;

    #[test]
    fn the_data_group_has_a_visible_label_and_subtitle() {
        assert_eq!(SettingsSection::Data.label(), "数据与隐私");
        assert!(!SettingsSection::Data.subtitle().is_empty());
        assert!(SettingsSection::ALL.contains(&SettingsSection::Data));
    }

    #[test]
    fn the_two_destructive_actions_explain_their_different_scopes() {
        assert!(CLEAR_HISTORY_CONSEQUENCE.contains("只"));
        assert!(FACTORY_RESET_CONSEQUENCE.contains("全部"));
        assert_ne!(CLEAR_HISTORY_CONSEQUENCE, FACTORY_RESET_CONSEQUENCE);
    }

    #[test]
    fn cancelling_the_card_hides_every_confirm_panel() {
        let mut app = App::new();
        app.insert_resource(DataConfirmState(Some(DataConfirm::ClearHistory)))
            .add_systems(Update, sync_confirm_cards);
        let cards: Vec<(DataConfirm, Entity)> =
            [DataConfirm::ClearHistory, DataConfirm::FactoryReset]
                .into_iter()
                .map(|kind| {
                    let entity = app
                        .world_mut()
                        .spawn((Node::default(), DataConfirmCard(kind)))
                        .id();
                    (kind, entity)
                })
                .collect();

        app.update();
        let display = |app: &App, entity: Entity| {
            app.world()
                .entity(entity)
                .get::<Node>()
                .expect("card")
                .display
        };
        assert_eq!(display(&app, cards[0].1), Display::Flex);
        assert_eq!(display(&app, cards[1].1), Display::None);

        app.world_mut().resource_mut::<DataConfirmState>().cancel();
        app.update();
        assert_eq!(display(&app, cards[0].1), Display::None);
        assert_eq!(display(&app, cards[1].1), Display::None);
    }

    #[test]
    fn the_copy_has_no_absolute_or_medical_wording() {
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方"];
        let session =
            AppSession::from_snapshot(SessionSnapshot::new(true, WorkoutPreferences::default()));
        let texts = [
            DIALOG_WAITING_HINT.to_string(),
            SettingsSection::Data.label().to_string(),
            SettingsSection::Data.subtitle().to_string(),
            session.selected_avatar().map_or_else(
                || "内置 CC0 默认角色".to_string(),
                |path| path.display().to_string(),
            ),
        ];
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains {word}");
            }
        }
    }
}

use bevy::prelude::*;
use raiden_store::{LoadStatus, SessionStore};

use crate::screens;
use crate::session::{self, AppSession, SaveStatus, SessionStoreResource};
use crate::{font, theme, ui};

/// Assembles the desktop application and runs Bevy's event loop.
pub fn run() {
    let store = SessionStore::open_default();
    let store_path = store.path().display().to_string();
    let outcome = store.load();
    let app_session = AppSession::from_snapshot(outcome.session);
    let initial_screen = session::initial_screen(&app_session);
    let initial_save_status = if outcome.status == LoadStatus::Loaded {
        SaveStatus::Saved
    } else {
        SaveStatus::Idle
    };

    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "Raiden Health · 哑铃高脚杯深蹲".to_string(),
            resolution: (1180, 820).into(),
            resizable: true,
            ..default()
        }),
        ..default()
    }))
    .insert_resource(ClearColor(theme::BACKGROUND))
    .insert_resource(SessionStoreResource(store))
    .insert_resource(app_session)
    .insert_resource(initial_save_status)
    .insert_state(initial_screen)
    .add_plugins(RaidenUiPlugin)
    .add_systems(Startup, (setup_camera, font::log_font_availability));

    match outcome.status {
        LoadStatus::Loaded => info!("已恢复本地会话：{store_path}"),
        LoadStatus::Missing => info!("未找到本地会话，按首次启动处理"),
        LoadStatus::Unreadable => {
            warn!("本地会话文件无法读取，已回退到默认值：{outcome:?}")
        }
        LoadStatus::Corrupt => warn!("本地会话文件损坏，已回退到默认值：{outcome:?}"),
        LoadStatus::UnsupportedVersion => {
            warn!("本地会话版本过新，已回退到默认值：{outcome:?}")
        }
    }

    app.run();
}

struct RaidenUiPlugin;

impl Plugin for RaidenUiPlugin {
    fn build(&self, app: &mut App) {
        ui::plugin(app);
        screens::plugin(app);
    }
}

fn setup_camera(mut commands: Commands) {
    commands.spawn(Camera2d);
}

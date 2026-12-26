use bevy::asset::AssetPlugin;
use bevy::gltf::GltfPlugin;
use bevy::prelude::*;
use bevy_hoyo_npr::{AnimeCharacterPlugin, SMOOTH_NORMAL_ATTRIBUTE_NAME, smooth_normal_attribute};
use raiden_store::{LoadStatus, SessionStore};

use crate::avatar::npr::{GLOBAL_AMBIENT_BRIGHTNESS, GLOBAL_AMBIENT_COLOR};
use crate::avatar::{AvatarAssetCache, AvatarPlugin, AvatarState};
use crate::custom_exercises::CustomExercises;
use crate::history::{self, SummaryState, TrainingHistoryResource};
use crate::motion_import::{MotionImportPicker, MotionImportState};
use crate::plan_state::{self, PlanLibraryResource};
use crate::screens::exercise_detail::ExerciseDetailState;
use crate::screens::{self, SettingsSection};
use crate::session::{self, AppSession, ConfigNotice, SaveStatus, SessionStoreResource};
use crate::video_import::{VideoImportPicker, VideoImportState};
use crate::{font, perf, theme, ui, video_import, voice};

/// Assembles the desktop application and runs Bevy's event loop.
pub fn run() {
    let store = SessionStore::open_default();
    let store_path = store.path().display().to_string();
    let outcome = store.load();
    let mut app_session = AppSession::from_snapshot(outcome.session.clone());
    let mut initial_screen = std::env::var("RAIDEN_START_SCREEN")
        .ok()
        .and_then(|value| match value.as_str() {
            // Developer switch used by the acceptance record and manual QA;
            // it never bypasses the safety gate.
            "station" if app_session.can_start_workout() => Some(screens::Screen::StationCheck),
            "demo" if app_session.can_start_workout() => Some(screens::Screen::Demonstration),
            "workout" if app_session.can_start_workout() => Some(screens::Screen::WorkoutPreview),
            "history" if app_session.can_start_workout() => Some(screens::Screen::History),
            "home" if app_session.can_start_workout() => Some(screens::Screen::Home),
            // Manual acceptance / smoke-test entry for the one-time device
            // check; like every switch above it never bypasses the gate.
            "onboarding" if app_session.can_start_workout() => Some(screens::Screen::Onboarding),
            "plan" if app_session.can_start_workout() => Some(screens::Screen::Plan),
            "settings" if app_session.can_start_workout() => Some(screens::Screen::Settings),
            "detail" if app_session.can_start_workout() => Some(screens::Screen::ExerciseDetail),
            "video_import" | "import" if app_session.can_start_workout() => {
                Some(screens::Screen::VideoImport)
            }
            _ => None,
        })
        .unwrap_or_else(|| session::initial_screen(&app_session));
    let initial_save_status = if outcome.status == LoadStatus::Loaded {
        SaveStatus::Saved
    } else {
        SaveStatus::Idle
    };
    // Developer switch for the acceptance record: open the settings centre on
    // a specific group without moving the owner's mouse/keyboard. It only
    // selects a tab and never bypasses the safety gate.
    let initial_settings_section = std::env::var("RAIDEN_START_SETTINGS_SECTION")
        .ok()
        .and_then(|value| match value.as_str() {
            "training" => Some(SettingsSection::Training),
            "avatar" => Some(SettingsSection::Avatar),
            "interface" => Some(SettingsSection::Interface),
            "camera" => Some(SettingsSection::Camera),
            "voice" => Some(SettingsSection::Voice),
            "data" => Some(SettingsSection::Data),
            "safety" => Some(SettingsSection::Safety),
            _ => None,
        })
        .unwrap_or_default();

    // Avatar bytes are validated and copied into this directory before Bevy
    // loads them. Making it the asset root means user models never need to be
    // placed inside the installation or source tree.
    let avatar_cache = AvatarAssetCache::prepare();
    let asset_root = avatar_cache
        .as_ref()
        .map(AvatarAssetCache::asset_root_string)
        .unwrap_or_else(|| "assets".to_string());
    if avatar_cache.is_none() {
        warn!("无法创建本地角色缓存，示范将使用内置资源路径。");
    }

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(
                GltfPlugin::default()
                    .add_custom_vertex_attribute(
                        SMOOTH_NORMAL_ATTRIBUTE_NAME,
                        smooth_normal_attribute(),
                    )
                    // gltf-json strips one leading underscore from custom
                    // semantics, so register both the glTF spelling and the
                    // stripped lookup key.
                    .add_custom_vertex_attribute("SMOOTH_NORMAL", smooth_normal_attribute()),
            )
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Raiden Health · 居家力量跟练".to_string(),
                    resolution: (1180, 820).into(),
                    resizable: true,
                    ..default()
                }),
                ..default()
            })
            .set(AssetPlugin {
                file_path: asset_root,
                ..default()
            }),
    );
    app.insert_resource(GlobalAmbientLight {
        color: Color::srgb(
            GLOBAL_AMBIENT_COLOR[0],
            GLOBAL_AMBIENT_COLOR[1],
            GLOBAL_AMBIENT_COLOR[2],
        ),
        brightness: GLOBAL_AMBIENT_BRIGHTNESS,
        ..default()
    });

    // Load after the default plugins install the tracing subscriber so the
    // restore/fallback reason is visible in the log.
    let training_history = history::load_history(&store);
    if let Some(record) = training_history.latest() {
        app_session.remember_last_exercise(record.exercise_id());
    }
    let plan_library = plan_state::load_plans(&store);
    let mut custom_exercises = CustomExercises::load_default();
    if !custom_exercises.warnings().is_empty() {
        for warning in custom_exercises.warnings() {
            warn!("{warning}");
        }
    } else if !custom_exercises.list().is_empty() {
        info!(
            "已加载 {} 个本地自定义动作：{}",
            custom_exercises.list().len(),
            custom_exercises
                .list()
                .iter()
                .map(|loaded| loaded.metadata.name_zh.as_str())
                .collect::<Vec<_>>()
                .join("、")
        );
    }
    // Developer acceptance switch: preselect one exercise (for example a
    // local `custom:demo_move`) so automated smoke runs can open the 3D
    // detail / demonstration / companion screens without mouse input.
    let mut detail_state = ExerciseDetailState::default();
    if let Ok(value) = std::env::var("RAIDEN_START_EXERCISE")
        && let Some(id) = raiden_exercise::ExerciseId::parse(value.trim())
    {
        app_session.select_exercise_defaults(
            id,
            custom_exercises.default_sets(id),
            custom_exercises.default_reps(id),
        );
        detail_state.select(id);
        info!("启动动作已指定：{}", custom_exercises.name_zh(id));
    }

    // Developer acceptance switch: run the exact external `.rmotion` import
    // validation and preview/save path without opening the native dialog. The
    // safety gate still applies before any preview navigation.
    let mut motion_import = MotionImportState::default();
    if app_session.can_start_workout()
        && let Ok(path_value) = std::env::var("RAIDEN_START_RMOTION_IMPORT")
        && !path_value.trim().is_empty()
    {
        let path = std::path::PathBuf::from(path_value.trim());
        match motion_import.open_file(&path) {
            Ok(()) => {
                if let Ok(name) = std::env::var("RAIDEN_IMPORT_NAME")
                    && !name.trim().is_empty()
                {
                    motion_import.set_name(name.trim());
                }
                if let Ok(sets) = std::env::var("RAIDEN_IMPORT_SETS")
                    && let Ok(parsed) = sets.trim().parse::<u8>()
                {
                    motion_import.set_sets(parsed);
                }
                if let Ok(reps) = std::env::var("RAIDEN_IMPORT_REPS")
                    && let Ok(parsed) = reps.trim().parse::<u8>()
                {
                    motion_import.set_reps(parsed);
                }
                if std::env::var("RAIDEN_IMPORT_MIRROR").is_ok_and(|value| value.trim() == "1") {
                    motion_import.set_mirrored(true);
                }
                let auto_save =
                    std::env::var("RAIDEN_IMPORT_AUTO_SAVE").is_ok_and(|value| value.trim() == "1");
                if auto_save {
                    let timestamp = chrono::Local::now().timestamp();
                    match motion_import.save_draft(&mut custom_exercises, timestamp) {
                        Ok(id) => {
                            info!("已导入并保存本地自定义动作：{}", id.as_str());
                            detail_state.select(id);
                            initial_screen = screens::Screen::ExerciseDetail;
                        }
                        Err(error) => warn!("自动保存导入动作未完成：{error}"),
                    }
                } else {
                    detail_state.begin_import_preview();
                    initial_screen = screens::Screen::ExerciseDetail;
                    info!("已进入外部动作导入预览，等待确认保存");
                }
            }
            Err(error) => warn!("{error}"),
        }
    }

    // Developer acceptance switches for the #99 video import flow. They never
    // bypass the safety gate; they only pre-select a local video / slice or an
    // already saved custom clip so automated smoke runs need no mouse input.
    let mut video_import = VideoImportState::default();
    let mut force_video_import_screen = false;
    if app_session.can_start_workout() {
        if let Ok(path_value) = std::env::var("RAIDEN_START_VIDEO_IMPORT")
            && !path_value.trim().is_empty()
        {
            let path = std::path::PathBuf::from(path_value.trim());
            match video_import.choose_video(&path, video_import::probe_local_video) {
                Ok(()) => {
                    if let (Ok(start), Ok(end)) = (
                        std::env::var("RAIDEN_VIDEO_IMPORT_START"),
                        std::env::var("RAIDEN_VIDEO_IMPORT_END"),
                    ) {
                        video_import.set_manual_range_enabled(true);
                        video_import.set_range_texts(start.trim(), end.trim());
                    }
                    if std::env::var("RAIDEN_VIDEO_IMPORT_AUTO_START")
                        .is_ok_and(|value| value.trim() == "1")
                    {
                        match video_import.begin_extraction() {
                            Ok(request) => {
                                video_import.attach_task(
                                    raiden_motion_extract::ExtractionTask::spawn(request),
                                );
                                info!("开发验收：已开始后台视频解析");
                            }
                            Err(error) => warn!("{error}"),
                        }
                    }
                    if std::env::var("RAIDEN_VIDEO_IMPORT_AUTO_SAVE")
                        .is_ok_and(|value| value.trim() == "1")
                    {
                        video_import.enable_auto_save();
                    }
                    if let Some(video) = video_import.video() {
                        info!("已预选本地视频：{}", video.display_name);
                    }
                    force_video_import_screen = true;
                }
                Err(error) => warn!("{error}"),
            }
        }
        if let Ok(id_value) = std::env::var("RAIDEN_VIDEO_IMPORT_PREVIEW_CUSTOM")
            && !id_value.trim().is_empty()
            && let Some(id) = raiden_exercise::ExerciseId::parse(id_value.trim())
        {
            let loaded = custom_exercises
                .get(id)
                .map(|loaded| (loaded.metadata.name_zh.clone(), loaded.clip.clone()));
            if let Some((name, clip)) = loaded {
                match video_import.preview_existing_clip(format!("{name}.mp4"), clip) {
                    Ok(()) => {
                        if let Ok(name) = std::env::var("RAIDEN_VIDEO_IMPORT_NAME")
                            && !name.trim().is_empty()
                        {
                            video_import.set_name(name.trim());
                        }
                        if let Ok(sets) = std::env::var("RAIDEN_VIDEO_IMPORT_SETS")
                            && let Ok(parsed) = sets.trim().parse::<u8>()
                        {
                            video_import.set_sets(parsed);
                        }
                        if let Ok(reps) = std::env::var("RAIDEN_VIDEO_IMPORT_REPS")
                            && let Ok(parsed) = reps.trim().parse::<u8>()
                        {
                            video_import.set_reps(parsed);
                        }
                        if std::env::var("RAIDEN_VIDEO_IMPORT_MIRROR")
                            .is_ok_and(|value| value.trim() == "1")
                        {
                            video_import.set_mirrored(true);
                        }
                        let trim_start = std::env::var("RAIDEN_VIDEO_IMPORT_TRIM_START_FRAME")
                            .ok()
                            .and_then(|value| value.trim().parse::<usize>().ok());
                        let trim_end = std::env::var("RAIDEN_VIDEO_IMPORT_TRIM_END_FRAME")
                            .ok()
                            .and_then(|value| value.trim().parse::<usize>().ok());
                        if let (Some(start), Some(end)) = (trim_start, trim_end)
                            && let Err(error) = video_import.set_loop_range(start, end)
                        {
                            warn!("循环起止帧微调未应用：{error}");
                        }
                        force_video_import_screen = true;
                        info!("开发验收：已载入已保存动作预览：{}", id.as_str());
                    }
                    Err(error) => warn!("{error}"),
                }
            } else {
                warn!("未找到指定的本地自定义动作");
            }
        }
    }
    if force_video_import_screen {
        initial_screen = screens::Screen::VideoImport;
    }

    app.insert_resource(ClearColor(theme::BACKGROUND))
        .insert_resource(SessionStoreResource(store))
        .insert_resource(app_session)
        .insert_resource(TrainingHistoryResource(training_history))
        .insert_resource(PlanLibraryResource(plan_library))
        .insert_resource(custom_exercises)
        .insert_resource(detail_state)
        .insert_resource(motion_import)
        .insert_resource(MotionImportPicker::default())
        .insert_resource(video_import)
        .insert_resource(VideoImportPicker::default())
        .insert_resource(SummaryState::default())
        .insert_resource(initial_save_status)
        .insert_resource(initial_settings_section)
        .insert_resource(ConfigNotice::from_status(outcome.status))
        .insert_resource(AvatarState::with_cache(avatar_cache))
        .insert_state(initial_screen)
        .add_plugins((
            RaidenUiPlugin,
            AvatarPlugin,
            AnimeCharacterPlugin::without_gltf_loader_override(),
            crate::pose::PosePlugin,
            crate::workout::WorkoutPlugin,
            crate::beat::BeatSoundPlugin,
            perf::PerfPlugin,
        ))
        .add_systems(
            Startup,
            (setup_camera, font::log_font_availability, log_start_screen),
        );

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
        voice::plugin(app);
    }
}

/// One line of acceptance evidence for the launch routing: gate, one-time
/// device check or the shell. Logged from `Startup` so the tracing subscriber
/// installed by the default plugins is already listening.
fn log_start_screen(state: Res<State<screens::Screen>>, session: Res<AppSession>) {
    info!(
        "启动界面：{:?}（已通过安全门禁：{}，待完成首次初检：{}）",
        state.get(),
        session.can_start_workout(),
        session.needs_onboarding()
    );
}

fn setup_camera(mut commands: Commands) {
    // Pin the full-screen UI to the 2D camera: the live-workout screen adds a
    // second `Camera3d` for the companion window (#27), and Bevy otherwise
    // picks the highest-order camera as the default UI target.
    commands.spawn((Camera2d, IsDefaultUiCamera));
}

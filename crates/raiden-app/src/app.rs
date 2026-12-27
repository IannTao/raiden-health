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
    // Developer acceptance switch: force a local `.glb` demo character so the
    // 3D preview can be smoke-tested with an external model + spring bones.
    if let Ok(path_value) = std::env::var("RAIDEN_AVATAR_MODEL")
        && !path_value.trim().is_empty()
    {
        let path = std::path::PathBuf::from(path_value.trim());
        app_session.remember_avatar(Some(path.clone()));
        info!("开发验收：已指定外部示范角色 {}", path.display());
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
                    if let Ok(mode) = std::env::var("RAIDEN_VIDEO_IMPORT_MODE") {
                        match mode.trim().to_ascii_lowercase().as_str() {
                            "collection" => video_import.set_collection_mode_enabled(true),
                            "single" => video_import.set_collection_mode_enabled(false),
                            _ => {}
                        }
                    }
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
    if app_session.can_start_workout()
        && std::env::var("RAIDEN_VIDEO_IMPORT_PREVIEW_COLLECTION")
            .is_ok_and(|value| matches!(value.trim(), "1" | "demo" | "yes"))
    {
        let real_clips_dir = std::env::var("RAIDEN_VIDEO_IMPORT_REAL_CLIPS_DIR")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let (output, source_name) = if let Some(dir) = real_clips_dir.as_deref() {
            match dev_collection_output_from_clips(std::path::Path::new(dir)) {
                Some(output) => (output, "真实合集代表周期.mp4".to_string()),
                None => (dev_demo_collection_output(), "合集示例.mp4".to_string()),
            }
        } else {
            (dev_demo_collection_output(), "合集示例.mp4".to_string())
        };
        let unique_count = output.collection.clusters.len();
        match video_import.preview_collection(source_name, output.collection, Some(output.stats)) {
            Ok(()) => {
                if let Ok(index) = std::env::var("RAIDEN_VIDEO_IMPORT_SELECT_CANDIDATE")
                    && let Ok(index) = index.trim().parse::<usize>()
                {
                    video_import.select_candidate(index);
                }
                if let Ok(rank) = std::env::var("RAIDEN_VIDEO_IMPORT_REP_RANK")
                    && let Ok(rank) = rank.trim().parse::<usize>()
                    && let Err(error) = video_import.select_rep_rank(rank)
                {
                    warn!("开发验收：代表周期切换未应用：{error}");
                }
                if let Ok(list) = std::env::var("RAIDEN_VIDEO_IMPORT_UNCHECKED") {
                    for part in list.split(',') {
                        if let Ok(index) = part.trim().parse::<usize>() {
                            video_import.set_candidate_checked(index, false);
                        }
                    }
                }
                video_import.refresh_similar_hints(&custom_exercises);
                if std::env::var("RAIDEN_VIDEO_IMPORT_AUTO_SAVE")
                    .is_ok_and(|value| matches!(value.trim(), "1" | "true"))
                {
                    video_import.enable_auto_save();
                }
                force_video_import_screen = true;
                info!("开发验收：已载入长合集去重候选预览（{unique_count} 个唯一动作）");
            }
            Err(error) => warn!("开发验收：长合集预览未载入：{error}"),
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

/// Deterministic local collection fixture for the developer acceptance switch
/// (`RAIDEN_VIDEO_IMPORT_PREVIEW_COLLECTION=1`). It exercises the real
/// candidate list, Top-K representative switching, batch save and restart
/// persistence without re-running inference during a short UI smoke.
/// Builds a collection preview from real representative `.rmotion` clips
/// written to a temporary directory as `cluster{n}_rep{r}.rmotion`. Never
/// shows the directory path in UI copy; it is only a developer smoke fixture.
fn dev_collection_output_from_clips(
    directory: &std::path::Path,
) -> Option<raiden_motion_extract::CollectionOutput> {
    use std::collections::BTreeMap;

    use raiden_motion::BoneRole;
    use raiden_motion::collection::{
        ActionCluster, ActionOccurrence, ActivityFilterReport, ExerciseCollection,
        ExerciseFingerprint, RepCandidate, RepQuality, fingerprint_from_clip,
    };

    let mut grouped: BTreeMap<usize, Vec<(usize, raiden_motion::clip::MotionClip)>> =
        BTreeMap::new();
    for entry in std::fs::read_dir(directory).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix("cluster") else {
            continue;
        };
        let Some((cluster_text, rank_text)) = rest.split_once("_rep") else {
            continue;
        };
        let Some(rank_text) = rank_text.strip_suffix(".rmotion") else {
            continue;
        };
        let (Ok(cluster), Ok(rank)) = (cluster_text.parse::<usize>(), rank_text.parse::<usize>())
        else {
            continue;
        };
        let Ok(clip) = raiden_motion::clip::MotionClip::read_file(entry.path()) else {
            continue;
        };
        grouped.entry(cluster).or_default().push((rank, clip));
    }
    if grouped.is_empty() {
        return None;
    }
    let mut clusters = Vec::new();
    let mut active_segments = Vec::new();
    let mut segment_index = 0usize;
    for (cluster_number, mut clips) in grouped {
        clips.sort_by_key(|(rank, _)| *rank);
        let mut best_reps = Vec::new();
        for (rank, (_, clip)) in clips.into_iter().enumerate() {
            let quality = 0.92 - 0.05 * rank as f32;
            let seam = 1.2 + 0.9 * rank as f32;
            let cycle_seconds = clip.cycle_seconds;
            best_reps.push(RepCandidate {
                rank,
                segment_index,
                start_frame: 0,
                end_frame: clip.keyframes.len().saturating_sub(1),
                start_sec: 0.0,
                end_sec: cycle_seconds,
                cycle_seconds,
                quality: RepQuality {
                    mean_confidence: 0.92 - 0.01 * rank as f32,
                    min_confidence: 0.86 - 0.02 * rank as f32,
                    amplitude_rad: 1.0,
                    completeness: 0.97,
                    rhythm: 0.9 - 0.02 * rank as f32,
                    seam_angle_degrees: seam,
                    clamp_ratio: 0.0,
                    quality,
                },
                clip,
            });
        }
        let Some(first) = best_reps.first() else {
            continue;
        };
        let fingerprint = fingerprint_from_clip(&first.clip).unwrap_or(ExerciseFingerprint {
            role_weights: [0.0; 9],
            curves: [[0.0; 24]; 9],
        });
        let occurrence = ActionOccurrence {
            segment_index,
            start_frame: 0,
            end_frame: first.end_frame,
            start_sec: 0.0,
            end_sec: first.cycle_seconds,
            rep_count: 1,
        };
        active_segments.push(raiden_motion::collection::ActivitySegment {
            index: segment_index,
            start_frame: 0,
            end_frame: first.end_frame,
            start_sec: 0.0,
            end_sec: first.cycle_seconds,
            mean_energy: 0.5,
            rep_count: 1,
        });
        segment_index += 1;
        clusters.push(ActionCluster {
            index: clusters.len(),
            suggested_name: format!("候选动作 {cluster_number}"),
            fingerprint,
            primary_role: BoneRole::LeftForeArm,
            occurrences: vec![occurrence],
            total_reps_estimate: 1,
            best_reps,
        });
    }
    if clusters.is_empty() {
        return None;
    }
    let unique_action_count = clusters.len();
    let collection = ExerciseCollection {
        clusters,
        activity_report: ActivityFilterReport {
            active_segments,
            active_seconds: 0.0,
            total_frames: 0,
            total_seconds: 0.0,
            filtered_rest_seconds: 0.0,
            filtered_low_confidence_seconds: 0.0,
            filtered_transition_seconds: 0.0,
            smoothed_energy_p20: 0.0,
            smoothed_energy_p90: 0.0,
            energy_threshold: 0.0,
            candidate_segments_before_dedup: unique_action_count,
            unique_action_count,
            total_rep_candidates: unique_action_count,
        },
    };
    let mut stats = dev_demo_collection_output().stats;
    stats.candidate_segments_before_dedup = unique_action_count;
    stats.unique_action_count = unique_action_count;
    stats.total_rep_candidates = unique_action_count;
    Some(raiden_motion_extract::CollectionOutput { collection, stats })
}

pub(crate) fn dev_demo_collection_output() -> raiden_motion_extract::CollectionOutput {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use raiden_avatar::CORE_BONES;
    use raiden_exercise::ExerciseId;
    use raiden_motion::BoneRole;
    use raiden_motion::clip::{MotionClip, MotionKeyframe};
    use raiden_motion::collection::{
        ActionCluster, ActionOccurrence, ActivityFilterReport, ActivitySegment, ExerciseCollection,
        ExerciseFingerprint, RepCandidate, RepQuality, fingerprint_from_clip,
    };
    use raiden_motion::geometry::core_index;
    use raiden_motion_extract::{AccelerationStatus, CollectionStats, VideoMetadata};

    use crate::avatar::pose::{PoseTrack, ProceduralPoseTrack};

    fn procedural_clip(id: ExerciseId, frame_count: usize, fps: f32) -> MotionClip {
        let cycle_seconds = (frame_count.saturating_sub(1)) as f32 / fps;
        let track = ProceduralPoseTrack::with_cycle_seconds(id, cycle_seconds);
        let mut keyframes = Vec::with_capacity(frame_count);
        for index in 0..frame_count {
            let elapsed = cycle_seconds * index as f32 / (frame_count - 1).max(1) as f32;
            let pose = track.sample(elapsed);
            let mut keyframe = MotionKeyframe::rest();
            keyframe.hip_drop = pose.hip_drop;
            for role in CORE_BONES {
                keyframe.rotations[core_index(role)] = pose.rotation(role);
            }
            keyframes.push(keyframe);
        }
        MotionClip {
            schema_version: 1,
            fps,
            cycle_seconds,
            metadata: BTreeMap::from([("generator".to_string(), "raiden-motion".to_string())]),
            keyframes,
            kinematic_template: None,
        }
    }

    let fps = 30.0_f32;
    let specs = [
        (
            ExerciseId::GobletSquat,
            "候选动作 1",
            BoneRole::LeftThigh,
            [61usize, 67, 55],
        ),
        (
            ExerciseId::BicepsCurl,
            "候选动作 2",
            BoneRole::LeftForeArm,
            [55usize, 61, 49],
        ),
        (
            ExerciseId::LateralRaise,
            "候选动作 3",
            BoneRole::LeftUpperArm,
            [61usize, 67, 55],
        ),
    ];
    let mut clusters = Vec::new();
    let mut active_segments = Vec::new();
    let mut segment_index = 0usize;
    for (cluster_index, (exercise, name, primary_role, frame_counts)) in
        specs.into_iter().enumerate()
    {
        let mut occurrences = Vec::new();
        for occurrence in 0..3usize {
            let start = 5.0 + occurrence as f32 * 42.0 + cluster_index as f32 * 12.0;
            let end = start + 30.0;
            occurrences.push(ActionOccurrence {
                segment_index,
                start_frame: (start * fps) as usize,
                end_frame: (end * fps) as usize,
                start_sec: start,
                end_sec: end,
                rep_count: 10,
            });
            active_segments.push(ActivitySegment {
                index: segment_index,
                start_frame: (start * fps) as usize,
                end_frame: (end * fps) as usize,
                start_sec: start,
                end_sec: end,
                mean_energy: 0.45,
                rep_count: 10,
            });
            segment_index += 1;
        }
        let mut best_reps = Vec::new();
        for (rank, frame_count) in frame_counts.into_iter().enumerate() {
            let clip = procedural_clip(exercise, frame_count, fps);
            let quality = 0.94 - 0.05 * rank as f32;
            let seam = 1.2 + 0.9 * rank as f32;
            best_reps.push(RepCandidate {
                rank,
                segment_index: cluster_index * 3,
                start_frame: 150 + rank * 60,
                end_frame: 150 + rank * 60 + frame_count,
                start_sec: 5.0 + rank as f32 * 42.0,
                end_sec: 35.0 + rank as f32 * 42.0,
                cycle_seconds: clip.cycle_seconds,
                quality: RepQuality {
                    mean_confidence: 0.95 - 0.01 * rank as f32,
                    min_confidence: 0.88 - 0.02 * rank as f32,
                    amplitude_rad: 1.2,
                    completeness: 0.98,
                    rhythm: 0.92 - 0.03 * rank as f32,
                    seam_angle_degrees: seam,
                    clamp_ratio: 0.0,
                    quality,
                },
                clip,
            });
        }
        let fingerprint =
            fingerprint_from_clip(&best_reps[0].clip).unwrap_or(ExerciseFingerprint {
                role_weights: [0.0; 9],
                curves: [[0.0; 24]; 9],
            });
        clusters.push(ActionCluster {
            index: cluster_index,
            suggested_name: name.to_string(),
            fingerprint,
            primary_role,
            occurrences,
            total_reps_estimate: 30,
            best_reps,
        });
    }
    let collection = ExerciseCollection {
        clusters,
        activity_report: ActivityFilterReport {
            total_frames: (174.0 * fps) as usize,
            total_seconds: 174.0,
            active_segments,
            active_seconds: 90.0,
            filtered_rest_seconds: 76.0,
            filtered_low_confidence_seconds: 6.0,
            filtered_transition_seconds: 2.0,
            smoothed_energy_p20: 0.02,
            smoothed_energy_p90: 0.61,
            energy_threshold: 0.12,
            candidate_segments_before_dedup: 9,
            unique_action_count: 3,
            total_rep_candidates: 30,
        },
    };
    let stats = CollectionStats {
        metadata: VideoMetadata {
            width: 1920,
            height: 1080,
            duration_sec: 174.0,
            source_fps: 30.0,
        },
        source_start_sec: 0.0,
        source_end_sec: 174.0,
        target_fps: fps,
        extracted_frames: (174.0 * fps) as usize,
        pose_frames: (174.0 * fps) as usize,
        missing_frames: 0,
        average_confidence: 0.93,
        average_required_confidence: 0.94,
        elapsed: Duration::from_millis(8400),
        acceleration: AccelerationStatus::cpu_for_tests(),
        candidate_segments_before_dedup: 9,
        unique_action_count: 3,
        total_rep_candidates: 30,
        active_seconds: 90.0,
        filtered_rest_seconds: 76.0,
        filtered_low_confidence_seconds: 6.0,
        filtered_transition_seconds: 2.0,
    };
    raiden_motion_extract::CollectionOutput { collection, stats }
}

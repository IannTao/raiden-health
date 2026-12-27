//! Video-to-motion import state machine (#99).
//!
//! The three-step flow is kept free of Bevy rendering so every transition
//! (choosing a local video, validating a manual slice, background worker
//! progress, cancellation, failure/retry, 3D preview adjustments, loop trimming
//! and saving into the local custom-exercise library) is covered by
//! window-free unit tests. The screen module only renders this state and
//! forwards user actions to the pure methods here.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use bevy::prelude::Resource;
use crossbeam_channel::TryRecvError as EventTryRecvError;
use raiden_exercise::custom::{
    CUSTOM_NAME_CHARS_MAX, CUSTOM_REPS_MAX, CUSTOM_REPS_MIN, CUSTOM_SETS_MAX, CUSTOM_SETS_MIN,
    CUSTOM_TEMPO_MAX, CUSTOM_TEMPO_MIN, CUSTOM_TIP_CHARS_MAX, CUSTOM_TIPS_MAX,
};
use raiden_exercise::{CustomExercise, ExerciseId, valid_custom_slug};
use raiden_motion::clip::{KinematicTemplate, MotionClip};
use raiden_motion::segment::loop_blend_keyframes;
use raiden_motion_extract::{
    AccelerationStatus, ExtractionError, ExtractionEvent, ExtractionOutput, ExtractionProgress,
    ExtractionRequest, ExtractionStage, ExtractionStats, ExtractionTask, ThroughputEstimate,
    VideoMetadata,
};

use crate::avatar::pose::ClipPoseTrack;
use crate::custom_exercises::CustomExercises;

/// Button label added to the action list beside the `.rmotion` import (#101).
pub const VIDEO_IMPORT_BUTTON_LABEL: &str = "从视频导入动作";
/// One-line explanation under the action list video import button.
pub const VIDEO_IMPORT_BUTTON_HINT: &str = "选择本地 .mp4 / .mov / .mkv 视频，在本机离线解析成 3D 动作并实时预览，全程不需要联网或打开摄像头。";
/// Native dialog title for the local video picker.
pub const VIDEO_DIALOG_TITLE: &str = "选择本地视频文件";
/// Page title used by the import screen.
pub const VIDEO_IMPORT_TITLE: &str = "从视频导入动作";
/// Back-to-action-list label on the import screen.
pub const LABEL_BACK_TO_ACTIONS: &str = "← 返回动作清单";

/// Concise Chinese shooting advice shown on step 1.
pub const SHOOTING_TIPS: [&str; 4] = [
    "优先用 30°–45° 斜拍，让人物全身完整入画。",
    "手机或相机固定在稳定位置，尽量保持机位不动。",
    "单人动作片段建议 5–30 秒；长合集可以手动填写起止秒数切片。",
    "光线均匀、避免遮挡；解析全程离线，只读取本地文件。",
];

/// Labels used across the three steps.
pub const STEP1_TITLE: &str = "第 1 步：选视频与区间";
pub const STEP2_TITLE: &str = "第 2 步：后台解析";
pub const STEP3_TITLE: &str = "第 3 步：3D 实时预览与微调";
pub const LABEL_CHOOSE_VIDEO: &str = "选择本地视频";
pub const LABEL_REPLACE_VIDEO: &str = "更换视频";
pub const LABEL_START_EXTRACTION: &str = "开始后台解析";
pub const LABEL_CANCEL_EXTRACTION: &str = "取消解析";
pub const LABEL_RETRY_EXTRACTION: &str = "重试解析";
pub const LABEL_DISCARD_DRAFT: &str = "放弃导入";
pub const LABEL_SAVE_DRAFT: &str = "保存到自定义动作库";
pub const LABEL_LAUNCH_NOW: &str = "立即开练";
pub const LABEL_RETURN_TO_ACTIONS: &str = "返回动作清单";
pub const LABEL_AUTO_RANGE: &str = "当前：自动单周期切分（整段视频）";
pub const LABEL_MANUAL_RANGE: &str = "当前：手动填写起止秒数";
pub const LABEL_TOGGLE_MANUAL_RANGE: &str = "改为手动填写起止秒数";
pub const LABEL_TOGGLE_AUTO_RANGE: &str = "恢复自动单周期切分";
pub const LABEL_RESET_LOOP: &str = "恢复整段循环";
pub const LABEL_TOGGLE_MIRROR: &str = "切换左右镜像";
pub const LABEL_PAUSE: &str = "暂停";
pub const LABEL_PLAY: &str = "播放";
pub const LABEL_SLOW: &str = "0.75x 慢放";
pub const LABEL_NORMAL_RATE: &str = "回到 1x";
pub const LABEL_RESET_VIEW: &str = "视角复位";
pub const VIEW_HINT: &str = "鼠标左键拖动旋转视角 · 滚轮缩放 · 数字键或下方按钮切换预设机位。";

/// Status copy used inside the page and on the action list.
pub const SAVED_PREFIX: &str = "已保存到本机自定义动作库";
pub const LEFT_PAGE_NOTICE: &str = "已离开视频导入，本机自定义动作库没有变化。";
pub const CANCELLED_NOTICE: &str = "已取消解析，可以调整区间后重新开始。";
pub const DISCARDED_NOTICE: &str = "已放弃这次视频导入预览，本机自定义动作库没有变化。";
pub const EXTRACT_NOT_FINISHED: &str = "解析未完成";

/// Minimum supported manual slice length in seconds.
pub const MIN_SLICE_SECONDS: f32 = 0.5;
/// Minimum number of keyframes a trimmed loop may contain.
pub const MIN_LOOP_FRAMES: usize = 4;

/// MIME-like extension whitelist for the local video picker.
pub const VIDEO_EXTENSIONS: [&str; 3] = ["mp4", "mov", "mkv"];

/// Native file-dialog wrapper running on its own thread so the Bevy loop keeps
/// rendering while Windows shows the picker.
#[derive(Resource, Default)]
pub struct VideoImportPicker {
    receiver: std::sync::Mutex<Option<Receiver<Option<PathBuf>>>>,
}

impl VideoImportPicker {
    /// Opens the local video picker unless one is already open.
    pub fn open(&mut self) {
        let Ok(mut slot) = self.receiver.lock() else {
            return;
        };
        if slot.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let selected = rfd::FileDialog::new()
                .set_title(VIDEO_DIALOG_TITLE)
                .add_filter("本地视频", &VIDEO_EXTENSIONS)
                .pick_file();
            if sender.send(selected).is_err() {
                // The Bevy receiver is already gone; there is no UI to update.
            }
        });
        *slot = Some(receiver);
    }

    /// Polls the dialog thread once.
    pub fn poll(&mut self) -> VideoPickerEvent {
        let Ok(mut slot) = self.receiver.lock() else {
            return VideoPickerEvent::Cancelled;
        };
        let Some(receiver) = slot.as_ref() else {
            return VideoPickerEvent::Idle;
        };
        match receiver.try_recv() {
            Ok(Some(path)) => {
                *slot = None;
                VideoPickerEvent::Picked(path)
            }
            Ok(None) => {
                *slot = None;
                VideoPickerEvent::Cancelled
            }
            Err(TryRecvError::Empty) => VideoPickerEvent::Idle,
            Err(TryRecvError::Disconnected) => {
                *slot = None;
                VideoPickerEvent::Cancelled
            }
        }
    }
}

/// Result of polling the native video dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoPickerEvent {
    Idle,
    Picked(PathBuf),
    Cancelled,
}

/// Lifecycle phase of the video import flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VideoImportPhase {
    /// Step 1: select a local video and optional manual slice.
    #[default]
    Selecting,
    /// Step 2: background extraction worker is running (or failed and waiting
    /// for a retry).
    Extracting,
    /// Step 3: real 3D preview and micro adjustments before saving.
    Previewing,
    /// Saved to the local custom-exercise library; offers 「立即开练」.
    Saved,
}

impl VideoImportPhase {
    /// Short Chinese step indicator shown in the page header.
    pub const fn step_label(self) -> &'static str {
        match self {
            Self::Selecting => "第 1 步 / 共 3 步 · 选视频与区间",
            Self::Extracting => "第 2 步 / 共 3 步 · 后台解析",
            Self::Previewing => "第 3 步 / 共 3 步 · 3D 预览与微调",
            Self::Saved => "已完成 · 已保存到本机",
        }
    }
}

/// Metadata of the selected local video (file name only, never a path in UI).
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedVideoInfo {
    pub display_name: String,
    pub path: PathBuf,
    pub duration_sec: f32,
    pub width: u32,
    pub height: u32,
    pub source_fps: f32,
}

impl ImportedVideoInfo {
    /// Formats a concise Chinese metadata line for step 1.
    pub fn metadata_line(&self) -> String {
        format!(
            "时长 {:.2} 秒 · {}×{} · 源帧率 {:.2} FPS",
            self.duration_sec, self.width, self.height, self.source_fps
        )
    }
}

/// User-facing failure diagnostic from the background worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractionFailure {
    pub code: String,
    pub message: String,
    pub guidance: String,
}

impl ExtractionFailure {
    /// Builds the diagnostic displayed by the failure card.
    pub fn from_error(error: &ExtractionError) -> Self {
        Self {
            code: error.code().to_string(),
            message: error.message_zh(),
            guidance: error.guidance_zh(),
        }
    }

    /// Whether the failure is about a missing or damaged offline model.
    pub fn is_model_issue(&self) -> bool {
        self.code.starts_with("EXTRACT_MODEL")
    }
}

/// Editable preview draft produced from one completed extraction.
#[derive(Debug, Clone)]
pub struct VideoPreviewDraft {
    /// Source video file name only.
    pub source_name: String,
    /// Untrimmed clip produced by the worker (used for loop micro trims).
    pub base_clip: MotionClip,
    /// Current loop-trimmed clip previewed on the 3D stage.
    pub preview_clip: MotionClip,
    /// Editable display name, defaulting to the video file stem.
    pub name_zh: String,
    /// Editable default sets per session (`1..=5`).
    pub default_sets: u8,
    /// Editable default target reps per set (`1..=99`).
    pub default_reps: u8,
    /// Editable reference tempo in seconds per repetition (`1..=30`).
    pub tempo_seconds: u8,
    /// Raw key-point brief text (separated by `；`, `;` or newlines).
    pub tips_raw: String,
    /// Editable left/right mirror flag applied live on the 3D stage.
    pub mirrored: bool,
    /// Inclusive first keyframe index inside [`Self::base_clip`].
    pub loop_start_frame: usize,
    /// Inclusive last keyframe index inside [`Self::base_clip`].
    pub loop_end_frame: usize,
    /// Last loop-trim failure, if any.
    pub trim_error: Option<String>,
    /// Last save validation failure, if any.
    pub save_error: Option<String>,
}

impl VideoPreviewDraft {
    /// Number of keyframes in the original untrimmed clip.
    pub fn base_frame_count(&self) -> usize {
        self.base_clip.keyframes.len()
    }

    /// Last valid inclusive keyframe index.
    pub fn last_frame_index(&self) -> usize {
        self.base_clip.keyframes.len().saturating_sub(1)
    }

    /// Total number of frames in the current preview loop.
    pub fn loop_frame_count(&self) -> usize {
        self.loop_end_frame
            .saturating_sub(self.loop_start_frame)
            .saturating_add(1)
    }

    /// Parsed Chinese key-point lines from [`Self::tips_raw`].
    pub fn parsed_tips(&self) -> Vec<String> {
        parse_tips(&self.tips_raw)
    }
}

/// Three-step video import state machine shared by the import page and tests.
#[derive(Resource)]
pub struct VideoImportState {
    phase: VideoImportPhase,
    video: Option<ImportedVideoInfo>,
    manual_range: bool,
    range_start_sec: f32,
    range_end_sec: f32,
    range_start_text: String,
    range_end_text: String,
    file_error: Option<String>,
    range_error: Option<String>,
    progress: Option<ExtractionProgress>,
    cancelling: bool,
    failure: Option<ExtractionFailure>,
    draft: Option<VideoPreviewDraft>,
    stats: Option<ExtractionStats>,
    preview_track: Option<ClipPoseTrack>,
    preview_revision: u64,
    applied_clock_revision: u64,
    last_saved: Option<ExerciseId>,
    last_saved_name: String,
    notice: Option<String>,
    task: Option<ExtractionTask>,
    auto_save: bool,
    auto_save_done: bool,
}

impl Default for VideoImportState {
    fn default() -> Self {
        Self {
            phase: VideoImportPhase::Selecting,
            video: None,
            manual_range: false,
            range_start_sec: 0.0,
            range_end_sec: 0.0,
            range_start_text: String::new(),
            range_end_text: String::new(),
            file_error: None,
            range_error: None,
            progress: None,
            cancelling: false,
            failure: None,
            draft: None,
            stats: None,
            preview_track: None,
            preview_revision: 0,
            applied_clock_revision: 0,
            last_saved: None,
            last_saved_name: String::new(),
            notice: None,
            task: None,
            auto_save: false,
            auto_save_done: false,
        }
    }
}

impl VideoImportState {
    /// Current lifecycle phase.
    pub fn phase(&self) -> VideoImportPhase {
        self.phase
    }

    /// Selected local video metadata.
    pub fn video(&self) -> Option<&ImportedVideoInfo> {
        self.video.as_ref()
    }

    /// Whether the user chose a manual slice range instead of the whole video.
    pub fn manual_range(&self) -> bool {
        self.manual_range
    }

    /// Raw start text kept in sync with the numeric input.
    pub fn range_start_text(&self) -> &str {
        &self.range_start_text
    }

    /// Raw end text kept in sync with the numeric input.
    pub fn range_end_text(&self) -> &str {
        &self.range_end_text
    }

    /// Latest video-level error shown on step 1.
    pub fn file_error(&self) -> Option<&str> {
        self.file_error.as_deref()
    }

    /// Latest range validation error shown on step 1.
    pub fn range_error(&self) -> Option<&str> {
        self.range_error.as_deref()
    }

    /// Latest worker progress update.
    pub fn progress(&self) -> Option<&ExtractionProgress> {
        self.progress.as_ref()
    }

    /// Whether cancellation has been requested but not yet acknowledged.
    pub fn is_cancelling(&self) -> bool {
        self.cancelling
    }

    /// Latest failure diagnostic, if the worker failed.
    pub fn failure(&self) -> Option<&ExtractionFailure> {
        self.failure.as_ref()
    }

    /// Preview draft while in step 3.
    pub fn draft(&self) -> Option<&VideoPreviewDraft> {
        self.draft.as_ref()
    }

    /// Extraction statistics of the last completed run.
    pub fn stats(&self) -> Option<&ExtractionStats> {
        self.stats.as_ref()
    }

    /// Live pose track consumed by the shared 3D avatar stage.
    pub fn preview_track(&self) -> Option<&ClipPoseTrack> {
        self.preview_track.as_ref()
    }

    /// Revision counter bumped whenever the preview clip duration/loop changes.
    /// Records that the Bevy clock now matches [`Self::preview_revision`].
    pub fn mark_clock_applied(&mut self) {
        self.applied_clock_revision = self.preview_revision;
    }

    /// Whether the Bevy preview clock still needs to pick up a new loop.
    pub fn clock_needs_sync(&self) -> bool {
        self.applied_clock_revision != self.preview_revision
    }

    /// Most recently saved custom exercise id.
    pub fn last_saved(&self) -> Option<ExerciseId> {
        self.last_saved
    }

    /// Most recently saved custom exercise display name.
    pub fn last_saved_name(&self) -> &str {
        &self.last_saved_name
    }

    /// Latest in-page notice.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Last validated or chosen slice bounds `[start_sec, end_sec]`.
    pub fn range_bounds(&self) -> Option<(f32, f32)> {
        let video = self.video.as_ref()?;
        if self.manual_range {
            Some((self.range_start_sec, self.range_end_sec))
        } else {
            Some((0.0, video.duration_sec))
        }
    }

    /// Whether the dev-smoke auto-save hook is enabled.
    pub fn auto_save_enabled(&self) -> bool {
        self.auto_save
    }

    /// Whether the dev-smoke auto-save hook has already run.
    pub fn auto_save_done(&self) -> bool {
        self.auto_save_done
    }

    /// Enables the developer acceptance auto-save hook.
    pub fn enable_auto_save(&mut self) {
        self.auto_save = true;
    }

    /// Marks the developer acceptance auto-save hook as consumed.
    pub fn mark_auto_save_done(&mut self) {
        self.auto_save_done = true;
    }

    /// Whether the user is in the middle of an extraction or preview draft.
    pub fn was_unfinished_before_exit(&self) -> bool {
        matches!(
            self.phase,
            VideoImportPhase::Extracting | VideoImportPhase::Previewing
        )
    }

    /// Step 1: selects a local video and reads its metadata.
    ///
    /// `probe` is injected so unit tests can drive the state machine with
    /// synthetic metadata while the Bevy layer passes the WMF reader.
    pub fn choose_video(
        &mut self,
        path: &Path,
        probe: impl FnOnce(&Path) -> Result<VideoMetadata, ExtractionError>,
    ) -> Result<(), String> {
        let display = display_file_name(path);
        if !supported_video_extension(path) {
            let message =
                format!("「{display}」不是支持的视频格式，请选择 .mp4、.mov 或 .mkv 文件。");
            self.reject_video(message.clone());
            return Err(message);
        }
        let metadata = match probe(path) {
            Ok(metadata) => metadata,
            Err(error) => {
                let message = format!("无法读取「{display}」：{}", error.message_zh());
                self.reject_video(message.clone());
                return Err(message);
            }
        };
        if metadata.width == 0
            || metadata.height == 0
            || !metadata.duration_sec.is_finite()
            || metadata.duration_sec <= 0.0
            || !metadata.source_fps.is_finite()
            || metadata.source_fps <= 0.0
        {
            let message = format!("无法读取「{display}」的时长、分辨率或帧率信息。");
            self.reject_video(message.clone());
            return Err(message);
        }
        let duration = metadata.duration_sec as f32;
        self.discard_runtime_without_task();
        self.phase = VideoImportPhase::Selecting;
        self.video = Some(ImportedVideoInfo {
            display_name: display,
            path: path.to_path_buf(),
            duration_sec: duration,
            width: metadata.width,
            height: metadata.height,
            source_fps: metadata.source_fps,
        });
        self.manual_range = false;
        self.range_start_sec = 0.0;
        self.range_end_sec = duration;
        self.range_start_text = format_seconds_input(0.0);
        self.range_end_text = format_seconds_input(duration);
        self.file_error = None;
        self.range_error = None;
        self.notice = None;
        Ok(())
    }

    /// Toggles automatic single-cycle segmentation vs manual slice seconds.
    pub fn set_manual_range_enabled(&mut self, enabled: bool) {
        self.manual_range = enabled;
        self.range_error = None;
        if enabled
            && let Some(video) = &self.video
            && self.range_start_text.trim().is_empty()
            && self.range_end_text.trim().is_empty()
        {
            self.range_start_text = format_seconds_input(0.0);
            self.range_end_text = format_seconds_input(video.duration_sec);
        }
    }

    /// Updates the raw start-seconds text, clearing any stale range error.
    pub fn set_range_start_text(&mut self, text: impl Into<String>) {
        let next = text.into();
        if next != self.range_start_text {
            self.range_start_text = next;
            self.range_error = None;
        }
    }

    /// Updates the raw end-seconds text, clearing any stale range error.
    pub fn set_range_end_text(&mut self, text: impl Into<String>) {
        let next = text.into();
        if next != self.range_end_text {
            self.range_end_text = next;
            self.range_error = None;
        }
    }

    /// Sets both manual range texts at once (used by tests and dev switches).
    pub fn set_range_texts(&mut self, start: impl Into<String>, end: impl Into<String>) {
        self.range_start_text = start.into();
        self.range_end_text = end.into();
        self.range_error = None;
    }

    /// Validates step 1 inputs and starts step 2.
    ///
    /// Returns the worker request on success. The caller spawns the worker and
    /// attaches the [`ExtractionTask`] with [`Self::attach_task`].
    pub fn begin_extraction(&mut self) -> Result<ExtractionRequest, String> {
        if self.phase != VideoImportPhase::Selecting {
            let message = "当前步骤不能开始解析。".to_string();
            self.notice = Some(message.clone());
            return Err(message);
        }
        let Some(video) = self.video.clone() else {
            let message = "请先选择一个本地视频文件。".to_string();
            self.file_error = Some(message.clone());
            return Err(message);
        };
        let (start_sec, end_sec) = match self.validated_range(&video) {
            Ok(range) => range,
            Err(message) => {
                self.range_error = Some(message.clone());
                return Err(message);
            }
        };
        self.file_error = None;
        self.range_error = None;
        self.range_start_sec = start_sec;
        self.range_end_sec = end_sec;
        self.phase = VideoImportPhase::Extracting;
        self.progress = Some(initial_progress());
        self.cancelling = false;
        self.failure = None;
        self.draft = None;
        self.stats = None;
        self.preview_track = None;
        self.last_saved = None;
        self.last_saved_name.clear();
        self.notice = None;
        self.auto_save_done = false;
        Ok(ExtractionRequest::new(video.path, start_sec, end_sec))
    }

    /// Retries a failed extraction with the same video and validated range.
    pub fn retry_extraction(&mut self) -> Result<ExtractionRequest, String> {
        if self.phase != VideoImportPhase::Extracting {
            let message = "当前没有需要重试的解析任务。".to_string();
            self.notice = Some(message.clone());
            return Err(message);
        }
        self.failure = None;
        self.cancelling = false;
        self.progress = Some(initial_progress());
        self.auto_save_done = false;
        self.build_request()
    }

    /// Provides a preview draft from an already validated clip (developer
    /// acceptance switch and error-free re-open paths).
    pub fn preview_existing_clip(
        &mut self,
        source_name: impl Into<String>,
        clip: MotionClip,
    ) -> Result<(), String> {
        clip.validate()
            .map_err(|error| format!("循环区间校验未通过：{error}。"))?;
        let source_name = source_name.into();
        let name_zh = default_name_for_video(&source_name);
        let last_index = clip.keyframes.len().saturating_sub(1);
        let tempo_seconds =
            clip.cycle_seconds
                .round()
                .clamp(f32::from(CUSTOM_TEMPO_MIN), f32::from(CUSTOM_TEMPO_MAX)) as u8;
        let draft = VideoPreviewDraft {
            source_name: source_name.clone(),
            preview_clip: clip.clone(),
            base_clip: clip,
            name_zh,
            default_sets: 3,
            default_reps: 12,
            tempo_seconds,
            tips_raw: String::new(),
            mirrored: false,
            loop_start_frame: 0,
            loop_end_frame: last_index,
            trim_error: None,
            save_error: None,
        };
        self.phase = VideoImportPhase::Previewing;
        self.file_error = None;
        self.range_error = None;
        self.progress = None;
        self.cancelling = false;
        self.failure = None;
        self.stats = None;
        self.last_saved = None;
        self.last_saved_name.clear();
        self.notice = None;
        self.preview_track = Some(build_preview_track(&draft));
        self.preview_revision = self.preview_revision.wrapping_add(1);
        self.draft = Some(draft);
        Ok(())
    }

    /// Attaches the running worker handle to the state.
    pub fn attach_task(&mut self, task: ExtractionTask) {
        self.task = Some(task);
    }

    /// Drains every queued worker event without blocking and joins a worker
    /// that has emitted a terminal event.
    pub fn poll_worker_events(&mut self) -> Vec<ExtractionEvent> {
        let mut events = Vec::new();
        let mut terminal = false;
        if let Some(task) = self.task.as_ref() {
            loop {
                match task.try_recv() {
                    Ok(event) => {
                        terminal = event.is_terminal();
                        events.push(event);
                        if terminal {
                            break;
                        }
                    }
                    Err(EventTryRecvError::Empty) => break,
                    Err(EventTryRecvError::Disconnected) => {
                        events.push(ExtractionEvent::Failed(ExtractionError::WorkerPanicked(
                            "后台解析任务在返回结果前退出".to_string(),
                        )));
                        terminal = true;
                        break;
                    }
                }
            }
        }
        if terminal && let Some(task) = self.task.take() {
            task.join();
        }
        events
    }

    /// Applies one worker event to the pure state machine.
    pub fn apply_event(&mut self, event: ExtractionEvent) {
        match event {
            ExtractionEvent::Progress(progress) => self.apply_progress(progress),
            ExtractionEvent::Completed(output) => {
                if self.cancelling {
                    self.complete_cancellation();
                } else {
                    self.complete_extraction(*output);
                }
            }
            ExtractionEvent::Cancelled => self.complete_cancellation(),
            ExtractionEvent::Failed(error) => {
                if self.cancelling {
                    self.complete_cancellation();
                } else {
                    self.apply_failure(&error);
                }
            }
        }
    }

    /// Updates the latest progress (ignored outside step 2).
    pub fn apply_progress(&mut self, progress: ExtractionProgress) {
        if self.phase == VideoImportPhase::Extracting && self.failure.is_none() && !self.cancelling
        {
            self.progress = Some(progress);
        }
    }

    /// Stores a worker failure and shows its Chinese guidance.
    pub fn apply_failure(&mut self, error: &ExtractionError) {
        if self.phase != VideoImportPhase::Extracting {
            return;
        }
        let previous = self.progress.as_ref();
        let acceleration = previous
            .map(|progress| progress.acceleration.clone())
            .unwrap_or_else(AccelerationStatus::pending);
        let throughput = previous
            .map(|progress| progress.throughput)
            .unwrap_or_default();
        let overall_fraction = previous.map_or(0.0, |progress| progress.overall_fraction);
        let frame_index = previous.map_or(0, |progress| progress.frame_index);
        let total_frames = previous.map_or(0, |progress| progress.total_frames);
        self.failure = Some(ExtractionFailure::from_error(error));
        self.progress = Some(ExtractionProgress {
            stage: ExtractionStage::Solving,
            overall_fraction,
            stage_fraction: 0.0,
            frame_index,
            total_frames,
            message: EXTRACT_NOT_FINISHED.to_string(),
            acceleration,
            throughput,
        });
        self.cancelling = false;
    }

    /// Builds the preview draft from a completed extraction output.
    pub fn complete_extraction(&mut self, output: ExtractionOutput) {
        if self.phase != VideoImportPhase::Extracting {
            return;
        }
        let source_name = self
            .video
            .as_ref()
            .map(|video| video.display_name.clone())
            .unwrap_or_else(|| "本地视频.mp4".to_string());
        let name_zh = default_name_for_video(&source_name);
        let last_index = output.clip.keyframes.len().saturating_sub(1);
        let tempo_seconds = output
            .clip
            .cycle_seconds
            .round()
            .clamp(f32::from(CUSTOM_TEMPO_MIN), f32::from(CUSTOM_TEMPO_MAX))
            as u8;
        let draft = VideoPreviewDraft {
            source_name,
            preview_clip: output.clip.clone(),
            base_clip: output.clip,
            name_zh,
            default_sets: 3,
            default_reps: 12,
            tempo_seconds,
            tips_raw: String::new(),
            mirrored: false,
            loop_start_frame: 0,
            loop_end_frame: last_index,
            trim_error: None,
            save_error: None,
        };
        self.stats = Some(output.stats);
        self.draft = Some(draft);
        self.preview_track = self.draft.as_ref().map(build_preview_track);
        self.preview_revision = self.preview_revision.wrapping_add(1);
        self.phase = VideoImportPhase::Previewing;
        self.failure = None;
        self.cancelling = false;
        self.last_saved = None;
        self.last_saved_name.clear();
    }

    /// Requests cooperative cancellation of the running worker.
    pub fn request_cancel(&mut self) {
        if self.phase != VideoImportPhase::Extracting {
            return;
        }
        self.cancelling = true;
        if let Some(task) = self.task.as_ref() {
            task.cancel();
        }
        if let Some(progress) = self.progress.as_mut() {
            progress.message = "正在取消解析…".to_string();
        }
    }

    /// Terminal cancellation: releases the draft and returns to step 1.
    pub fn complete_cancellation(&mut self) {
        if self.phase != VideoImportPhase::Extracting {
            return;
        }
        self.phase = VideoImportPhase::Selecting;
        self.progress = None;
        self.cancelling = false;
        self.failure = None;
        self.draft = None;
        self.stats = None;
        self.preview_track = None;
        self.last_saved = None;
        self.last_saved_name.clear();
        self.auto_save_done = false;
        self.notice = Some(CANCELLED_NOTICE.to_string());
    }

    /// Discards the preview draft and returns to step 1 keeping video/range.
    pub fn discard_draft(&mut self) {
        if self.phase != VideoImportPhase::Previewing {
            return;
        }
        self.phase = VideoImportPhase::Selecting;
        self.draft = None;
        self.stats = None;
        self.preview_track = None;
        self.preview_revision = self.preview_revision.wrapping_add(1);
        self.progress = None;
        self.failure = None;
        self.notice = Some(DISCARDED_NOTICE.to_string());
    }

    /// Cancels and joins any unfinished worker and clears the preview state.
    pub fn cleanup_on_exit(&mut self) {
        if let Some(task) = self.task.take() {
            task.cancel();
            drop(task);
        }
        let auto_save = self.auto_save;
        *self = Self {
            auto_save,
            ..Self::default()
        };
    }

    /// Updates the preview draft display name.
    pub fn set_name(&mut self, name: impl Into<String>) {
        if let Some(draft) = self.draft.as_mut() {
            draft.name_zh = name.into();
            draft.save_error = None;
        }
    }

    /// Updates the preview draft key-point text.
    pub fn set_tips_raw(&mut self, tips: impl Into<String>) {
        if let Some(draft) = self.draft.as_mut() {
            draft.tips_raw = tips.into();
            draft.save_error = None;
        }
    }

    /// Adjusts default sets and clamps into `1..=5`.
    pub fn adjust_sets(&mut self, delta: i16) {
        if let Some(draft) = self.draft.as_mut() {
            let next = (i16::from(draft.default_sets) + delta)
                .clamp(i16::from(CUSTOM_SETS_MIN), i16::from(CUSTOM_SETS_MAX));
            draft.default_sets = next as u8;
            draft.save_error = None;
        }
    }

    /// Sets default sets directly with the same clamp.
    pub fn set_sets(&mut self, sets: u8) {
        if let Some(draft) = self.draft.as_mut() {
            draft.default_sets = sets.clamp(CUSTOM_SETS_MIN, CUSTOM_SETS_MAX);
            draft.save_error = None;
        }
    }

    /// Adjusts default target reps and clamps into `1..=99`.
    pub fn adjust_reps(&mut self, delta: i16) {
        if let Some(draft) = self.draft.as_mut() {
            let next = (i16::from(draft.default_reps) + delta)
                .clamp(i16::from(CUSTOM_REPS_MIN), i16::from(CUSTOM_REPS_MAX));
            draft.default_reps = next as u8;
            draft.save_error = None;
        }
    }

    /// Sets default target reps directly with the same clamp.
    pub fn set_reps(&mut self, reps: u8) {
        if let Some(draft) = self.draft.as_mut() {
            draft.default_reps = reps.clamp(CUSTOM_REPS_MIN, CUSTOM_REPS_MAX);
            draft.save_error = None;
        }
    }

    /// Adjusts reference tempo seconds and clamps into `1..=30`.
    pub fn adjust_tempo(&mut self, delta: i16) {
        if let Some(draft) = self.draft.as_mut() {
            let next = (i16::from(draft.tempo_seconds) + delta)
                .clamp(i16::from(CUSTOM_TEMPO_MIN), i16::from(CUSTOM_TEMPO_MAX));
            draft.tempo_seconds = next as u8;
            draft.save_error = None;
        }
    }

    /// Sets reference tempo seconds directly with the same clamp.
    pub fn set_tempo(&mut self, tempo: u8) {
        if let Some(draft) = self.draft.as_mut() {
            draft.tempo_seconds = tempo.clamp(CUSTOM_TEMPO_MIN, CUSTOM_TEMPO_MAX);
            draft.save_error = None;
        }
    }

    /// Toggles left/right mirroring on the live preview stage.
    pub fn toggle_mirror(&mut self) {
        if let Some(draft) = self.draft.as_mut() {
            draft.mirrored = !draft.mirrored;
            draft.save_error = None;
            self.preview_track = Some(build_preview_track(draft));
        }
    }

    /// Sets the mirror flag directly.
    pub fn set_mirrored(&mut self, mirrored: bool) {
        if let Some(draft) = self.draft.as_mut() {
            draft.mirrored = mirrored;
            self.preview_track = Some(build_preview_track(draft));
        }
    }

    /// Moves the loop start frame inside valid bounds and rebuilds the preview.
    pub fn adjust_loop_start(&mut self, delta: i32) {
        let Some(draft) = self.draft.as_ref() else {
            return;
        };
        let max_start = draft
            .loop_end_frame
            .saturating_sub(MIN_LOOP_FRAMES.saturating_sub(1));
        let next = (draft.loop_start_frame as i64 + i64::from(delta))
            .clamp(0, i64::try_from(max_start).unwrap_or(i64::MAX));
        let _ = self.set_loop_range(next as usize, draft.loop_end_frame);
    }

    /// Moves the loop end frame inside valid bounds and rebuilds the preview.
    pub fn adjust_loop_end(&mut self, delta: i32) {
        let Some(draft) = self.draft.as_ref() else {
            return;
        };
        let min_end = draft
            .loop_start_frame
            .saturating_add(MIN_LOOP_FRAMES.saturating_sub(1));
        let max_end = draft.last_frame_index();
        let next =
            (draft.loop_end_frame as i64 + i64::from(delta)).clamp(min_end as i64, max_end as i64);
        let _ = self.set_loop_range(draft.loop_start_frame, next as usize);
    }

    /// Sets an explicit inclusive keyframe loop range and rebuilds the clip.
    pub fn set_loop_range(&mut self, start_frame: usize, end_frame: usize) -> Result<(), String> {
        let Some(draft) = self.draft.as_mut() else {
            return Err("当前没有可微调的预览动作。".to_string());
        };
        let last = draft.last_frame_index();
        if start_frame >= end_frame
            || end_frame > last
            || end_frame - start_frame + 1 < MIN_LOOP_FRAMES
        {
            let message = format!(
                "循环起止帧需满足：{} ≤ 起点 < 终点 ≤ {}，且至少保留 {} 帧。",
                draft.loop_start_frame.min(last),
                last,
                MIN_LOOP_FRAMES
            );
            draft.trim_error = Some(message.clone());
            return Err(message);
        }
        let trimmed = match trim_clip_for_loop(&draft.base_clip, start_frame, end_frame) {
            Ok(clip) => clip,
            Err(message) => {
                draft.trim_error = Some(message.clone());
                return Err(message);
            }
        };
        draft.trim_error = None;
        draft.loop_start_frame = start_frame;
        draft.loop_end_frame = end_frame;
        draft.preview_clip = trimmed;
        draft.tempo_seconds = draft
            .preview_clip
            .cycle_seconds
            .round()
            .clamp(f32::from(CUSTOM_TEMPO_MIN), f32::from(CUSTOM_TEMPO_MAX))
            as u8;
        draft.save_error = None;
        self.preview_track = Some(build_preview_track(draft));
        self.preview_revision = self.preview_revision.wrapping_add(1);
        Ok(())
    }

    /// Resets the loop to the whole clip.
    pub fn reset_loop(&mut self) {
        let Some(draft) = self.draft.as_ref() else {
            return;
        };
        let last = draft.last_frame_index();
        let _ = self.set_loop_range(0, last);
    }

    /// Saves the staged draft atomically into the local custom-exercise library.
    pub fn save_draft(
        &mut self,
        library: &mut CustomExercises,
        created_at_unix_seconds: i64,
    ) -> Result<ExerciseId, String> {
        if self.phase != VideoImportPhase::Previewing {
            let message = "当前没有待保存的导入动作。".to_string();
            self.notice = Some(message.clone());
            return Err(message);
        }
        let Some(draft) = self.draft.as_ref() else {
            let message = "当前没有待保存的导入动作。".to_string();
            self.notice = Some(message.clone());
            return Err(message);
        };
        let id = next_available_id(library, &draft.source_name);
        let metadata = match CustomExercise::new(
            id,
            draft.name_zh.clone(),
            draft.default_sets,
            draft.default_reps,
            draft.tempo_seconds,
            draft.parsed_tips(),
            draft.mirrored,
            created_at_unix_seconds,
        ) {
            Ok(metadata) => metadata,
            Err(reason) => {
                let message = format!("保存前信息校验未通过：{reason}。");
                if let Some(draft) = self.draft.as_mut() {
                    draft.save_error = Some(message.clone());
                }
                self.notice = Some(message.clone());
                return Err(message);
            }
        };
        let mut stored_clip = draft.preview_clip.clone();
        stored_clip
            .metadata
            .insert("exercise_id".to_string(), id.as_str().to_string());
        stored_clip
            .metadata
            .insert("source_video_name".to_string(), draft.source_name.clone());
        if let Err(error) = stored_clip.validate() {
            let message = format!("保存前动作文件校验未通过：{error}。");
            if let Some(draft) = self.draft.as_mut() {
                draft.save_error = Some(message.clone());
            }
            self.notice = Some(message.clone());
            return Err(message);
        }
        match library.save(&metadata, &stored_clip) {
            Ok(()) => {
                self.last_saved = Some(id);
                self.last_saved_name = metadata.name_zh.clone();
                self.draft = None;
                self.phase = VideoImportPhase::Saved;
                let text = format!(
                    "{SAVED_PREFIX}：{}。回到动作清单可以继续查看或安排训练日。",
                    metadata.name_zh
                );
                self.notice = Some(text);
                Ok(id)
            }
            Err(error) => {
                let message = format!("保存到本机自定义动作库未完成：{error}");
                if let Some(draft) = self.draft.as_mut() {
                    draft.save_error = Some(message.clone());
                }
                self.notice = Some(message.clone());
                Err(message)
            }
        }
    }

    fn validated_range(&self, video: &ImportedVideoInfo) -> Result<(f32, f32), String> {
        if !self.manual_range {
            return Ok((0.0, video.duration_sec));
        }
        let start = self
            .range_start_text
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|value| value.is_finite());
        let end = self
            .range_end_text
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|value| value.is_finite());
        let (Some(start), Some(end)) = (start, end) else {
            return Err("请填写有效的起始和结束秒数（例如 1017.0 和 1029.0）。".to_string());
        };
        if start < 0.0 {
            return Err("起始秒数不能小于 0 秒。".to_string());
        }
        if end <= start {
            return Err("结束秒数需要大于起始秒数。".to_string());
        }
        let tolerance = 0.05_f32;
        if end > video.duration_sec + tolerance {
            return Err(format!(
                "结束秒数不能超过视频时长（{:.2} 秒）。",
                video.duration_sec
            ));
        }
        if start >= video.duration_sec {
            return Err(format!(
                "起始秒数需要小于视频时长（{:.2} 秒）。",
                video.duration_sec
            ));
        }
        let clamped_end = end.min(video.duration_sec);
        if clamped_end - start < MIN_SLICE_SECONDS {
            return Err(format!(
                "所选区间太短，至少需要 {MIN_SLICE_SECONDS:.1} 秒才能解析一个动作。"
            ));
        }
        Ok((start, clamped_end))
    }

    fn build_request(&mut self) -> Result<ExtractionRequest, String> {
        let Some(video) = self.video.clone() else {
            let message = "请先选择一个本地视频文件。".to_string();
            self.file_error = Some(message.clone());
            return Err(message);
        };
        let (start_sec, end_sec) = match self.validated_range(&video) {
            Ok(range) => range,
            Err(message) => {
                self.range_error = Some(message.clone());
                return Err(message);
            }
        };
        self.range_start_sec = start_sec;
        self.range_end_sec = end_sec;
        self.phase = VideoImportPhase::Extracting;
        Ok(ExtractionRequest::new(video.path, start_sec, end_sec))
    }

    fn reject_video(&mut self, message: String) {
        self.discard_runtime_without_task();
        self.phase = VideoImportPhase::Selecting;
        self.video = None;
        self.manual_range = false;
        self.range_start_text.clear();
        self.range_end_text.clear();
        self.file_error = Some(message);
        self.range_error = None;
    }

    fn discard_runtime_without_task(&mut self) {
        self.progress = None;
        self.cancelling = false;
        self.failure = None;
        self.draft = None;
        self.stats = None;
        self.preview_track = None;
        self.preview_revision = self.preview_revision.wrapping_add(1);
        self.last_saved = None;
        self.last_saved_name.clear();
        self.notice = None;
        self.auto_save_done = false;
    }
}

fn initial_progress() -> ExtractionProgress {
    ExtractionProgress {
        stage: ExtractionStage::Preparing,
        overall_fraction: 0.0,
        stage_fraction: 0.0,
        frame_index: 0,
        total_frames: 0,
        message: "准备校验离线 3D 姿态模型目录与视频文件…".to_string(),
        acceleration: AccelerationStatus::pending(),
        throughput: ThroughputEstimate::default(),
    }
}

/// Formats the acceleration backend line shown on step 2.
pub fn acceleration_line(status: &AccelerationStatus) -> String {
    format!("加速后端：{} · {}", status.badge_zh(), status.message_zh)
}

/// Formats the live throughput/ETA line shown on step 2.
pub fn throughput_line(throughput: ThroughputEstimate) -> String {
    if !throughput.fps.is_finite() || throughput.fps <= 0.0 {
        return "实时吞吐：计算中… · 预计剩余：--".to_string();
    }
    let eta = match throughput.eta_seconds {
        Some(seconds) if seconds.is_finite() && seconds <= 0.05 => "即将完成".to_string(),
        Some(seconds) if seconds.is_finite() => format!("{seconds:.1} 秒"),
        _ => "--".to_string(),
    };
    format!("实时吞吐：{:.1} 帧/秒 · 预计剩余：{eta}", throughput.fps)
}

fn build_preview_track(draft: &VideoPreviewDraft) -> ClipPoseTrack {
    ClipPoseTrack::from_clip(draft.preview_clip.clone()).with_mirrored(draft.mirrored)
}

/// Trims `base` to `[start_frame, end_frame]`, re-blends the loop seam and
/// regenerates the kinematic template used by #100 generic camera counting.
pub fn trim_clip_for_loop(
    base: &MotionClip,
    start_frame: usize,
    end_frame: usize,
) -> Result<MotionClip, String> {
    let last = base.keyframes.len().saturating_sub(1);
    if start_frame >= end_frame || end_frame > last || end_frame - start_frame + 1 < MIN_LOOP_FRAMES
    {
        return Err(format!(
            "循环起止帧需满足：0 ≤ 起点 < 终点 ≤ {last}，且至少保留 {MIN_LOOP_FRAMES} 帧。"
        ));
    }
    let mut keyframes = base.keyframes[start_frame..=end_frame].to_vec();
    loop_blend_keyframes(&mut keyframes, 0.10)
        .map_err(|error| format!("循环混合未完成：{error}。"))?;
    let cycle_seconds = (keyframes.len().saturating_sub(1)) as f32 / base.fps;
    let mut metadata = base.metadata.clone();
    metadata.insert("trim_start_frame".to_string(), start_frame.to_string());
    metadata.insert("trim_end_frame".to_string(), end_frame.to_string());
    let mut clip = MotionClip {
        schema_version: base.schema_version,
        fps: base.fps,
        cycle_seconds,
        metadata,
        keyframes,
        kinematic_template: None,
    };
    clip.validate()
        .map_err(|error| format!("循环区间校验未通过：{error}。"))?;
    let template = KinematicTemplate::extract(&clip);
    template
        .validate()
        .map_err(|error| format!("循环区间校验未通过：{error}。"))?;
    clip.kinematic_template = Some(template);
    clip.validate()
        .map_err(|error| format!("循环区间校验未通过：{error}。"))?;
    Ok(clip)
}

/// Splits a raw tips string into at most [`CUSTOM_TIPS_MAX`] short lines.
pub fn parse_tips(raw: &str) -> Vec<String> {
    let mut tips = Vec::new();
    for part in raw.split(['；', ';', '\n', '\r']) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let line: String = trimmed.chars().take(CUSTOM_TIP_CHARS_MAX).collect();
        tips.push(line);
        if tips.len() >= CUSTOM_TIPS_MAX {
            break;
        }
    }
    tips
}

fn supported_video_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| {
            let lower = extension.to_ascii_lowercase();
            VIDEO_EXTENSIONS.contains(&lower.as_str())
        })
        .unwrap_or(false)
}

fn display_file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "本地视频".to_string())
}

/// Friendly editable name defaulted from the video file stem.
pub fn default_name_for_video(source_name: &str) -> String {
    let stem = Path::new(source_name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("")
        .trim();
    let spaced: String = stem
        .chars()
        .map(|character| {
            if character == '_' || character == '-' {
                ' '
            } else {
                character
            }
        })
        .collect();
    let collapsed = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = if collapsed.trim().is_empty() {
        "导入的视频动作".to_string()
    } else {
        collapsed.trim().to_string()
    };
    name.chars().take(CUSTOM_NAME_CHARS_MAX).collect()
}

fn slug_from_source(source_name: &str) -> String {
    let stem = Path::new(source_name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(source_name);
    let mut slug = String::new();
    for character in stem.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('_') {
            slug.push('_');
        }
    }
    let trimmed = slug.trim_matches('_');
    let mut base: String = trimmed.chars().take(40).collect();
    if base.is_empty() {
        base = "video_import".to_string();
    }
    base
}

fn next_available_id(library: &CustomExercises, source_name: &str) -> ExerciseId {
    let base = slug_from_source(source_name);
    for suffix in 1..=9999_u32 {
        let candidate = if suffix == 1 {
            base.clone()
        } else {
            let tail = format!("_{suffix}");
            let max_base = 48usize.saturating_sub(tail.len());
            let prefix: String = base.chars().take(max_base).collect();
            format!("{prefix}{tail}")
        };
        if !valid_custom_slug(&candidate) {
            continue;
        }
        if let Some(id) = ExerciseId::custom(&candidate)
            && library.id_available(id)
        {
            return id;
        }
    }
    ExerciseId::custom("video_import_fallback").expect("static fallback slug is valid")
}

fn format_seconds_input(seconds: f32) -> String {
    if (seconds - seconds.round()).abs() < 0.005 {
        format!("{seconds:.1}")
    } else {
        format!("{seconds:.2}")
    }
}

/// Reads metadata from a local video file through the WMF reader.
pub fn probe_local_video(path: &Path) -> Result<VideoMetadata, ExtractionError> {
    raiden_motion_extract::wmf::probe_video(path)
}

/// Reads the in-page failure summary line for a worker failure.
pub fn failure_summary(failure: &ExtractionFailure) -> String {
    format!("{EXTRACT_NOT_FINISHED}（{}）", failure.code)
}

/// Formats the loop range caption for step 3.
pub fn loop_range_caption(draft: &VideoPreviewDraft) -> String {
    format!(
        "循环第 {}-{} 帧 / 原片共 {} 帧（当前 {} 帧）· 当前单周期 {:.2} 秒",
        draft.loop_start_frame + 1,
        draft.loop_end_frame + 1,
        draft.base_frame_count(),
        draft.loop_frame_count(),
        draft.preview_clip.cycle_seconds
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use bevy::prelude::Quat;
    use raiden_motion::clip::MotionKeyframe;
    use raiden_motion_extract::ExtractionError;

    use super::*;

    fn metadata(duration: f64) -> VideoMetadata {
        VideoMetadata {
            width: 1920,
            height: 1080,
            duration_sec: duration,
            source_fps: 25.0,
        }
    }

    fn select_demo(state: &mut VideoImportState) {
        state
            .choose_video(Path::new("demo_clip.mp4"), |_| Ok(metadata(30.0)))
            .expect("video metadata");
    }

    fn synthetic_clip(frame_count: usize) -> MotionClip {
        let mut frames = Vec::with_capacity(frame_count);
        for index in 0..frame_count {
            let phase = index as f32 / (frame_count - 1).max(1) as f32;
            let bend = 0.12 + 0.9 * (0.5 - 0.5 * (std::f32::consts::TAU * phase).cos());
            let mut frame = MotionKeyframe::rest();
            frame.rotations
                [raiden_motion::geometry::core_index(raiden_motion::BoneRole::LeftForeArm)] =
                Quat::from_rotation_x(-bend);
            frame.rotations
                [raiden_motion::geometry::core_index(raiden_motion::BoneRole::RightForeArm)] =
                Quat::from_rotation_x(-bend);
            frame.hip_drop = 0.08 * bend;
            frames.push(frame);
        }
        MotionClip::new(30.0, 2.0, BTreeMap::new(), frames).expect("valid synthetic clip")
    }

    fn synthetic_output() -> ExtractionOutput {
        let clip = synthetic_clip(61);
        let stats = ExtractionStats {
            metadata: metadata(12.0),
            source_start_sec: 0.0,
            source_end_sec: 12.0,
            target_fps: 30.0,
            extracted_frames: 361,
            pose_frames: 361,
            missing_frames: 0,
            average_confidence: 0.91,
            average_required_confidence: 0.93,
            elapsed: std::time::Duration::from_millis(1200),
            primary_joint: "LeftForeArm".to_string(),
            cycle_seconds: clip.cycle_seconds,
            keyframe_count: clip.keyframes.len(),
            max_hip_drop: 0.2,
            loop_seam_angle_degrees: 0.0,
            clamped_elbows: 0,
            clamped_knees: 0,
            filter_coverage: 0.98,
            interpolated_samples: 12,
            acceleration: AccelerationStatus::cpu_for_tests(),
        };
        ExtractionOutput { clip, stats }
    }

    #[test]
    fn choose_video_validates_format_and_metadata() {
        let mut state = VideoImportState::default();
        let path = Path::new("action.MP4").to_path_buf();
        state
            .choose_video(&path, |_| Ok(metadata(18.5)))
            .expect("valid video");
        let video = state.video().expect("video info");
        assert_eq!(video.display_name, "action.MP4");
        assert_eq!(video.width, 1920);
        assert_eq!(video.height, 1080);
        assert!((video.duration_sec - 18.5).abs() < 1e-4);
        assert_eq!(state.phase(), VideoImportPhase::Selecting);
        assert!(!state.manual_range());
        assert_eq!(state.range_start_text(), "0.0");
        assert_eq!(state.range_end_text(), "18.50");

        let bad_ext = Path::new("notes.txt").to_path_buf();
        let error = state
            .choose_video(&bad_ext, |_| Ok(metadata(5.0)))
            .expect_err("unsupported extension");
        assert!(error.contains(".mp4"), "{error}");
        assert!(state.video().is_none());
        assert!(state.file_error().is_some_and(|text| text.contains(".mp4")));

        let broken = Path::new("broken.mov").to_path_buf();
        let error = state
            .choose_video(&broken, |_| {
                Err(ExtractionError::VideoOpenFailed {
                    detail: "文件无法打开".to_string(),
                })
            })
            .expect_err("probe failure");
        assert!(error.contains("无法读取"), "{error}");
        assert!(state.video().is_none());
    }

    #[test]
    fn range_validation_covers_auto_and_manual_slices() {
        let mut state = VideoImportState::default();
        let error = state.begin_extraction().expect_err("no video selected");
        assert!(error.contains("请先选择"), "{error}");

        select_demo(&mut state);
        let auto_request = state.begin_extraction().expect("auto request");
        assert_eq!(auto_request.start_sec, 0.0);
        assert_eq!(auto_request.end_sec, 30.0);
        assert_eq!(state.phase(), VideoImportPhase::Extracting);

        // Reset to step 1 and test manual range validation.
        let mut state = VideoImportState::default();
        select_demo(&mut state);
        state.set_manual_range_enabled(true);
        state.set_range_texts("2", "12.5");
        let request = state.begin_extraction().expect("manual request");
        assert_eq!(request.start_sec, 2.0);
        assert_eq!(request.end_sec, 12.5);
        assert_eq!(state.phase(), VideoImportPhase::Extracting);

        let mut state = VideoImportState::default();
        select_demo(&mut state);
        state.set_manual_range_enabled(true);
        state.set_range_texts("abc", "10");
        assert!(
            state
                .begin_extraction()
                .expect_err("bad number")
                .contains("有效")
        );
        assert!(state.range_error().is_some());
        state.set_range_texts("-1", "10");
        assert!(
            state
                .begin_extraction()
                .expect_err("negative start")
                .contains("不能小于")
        );
        state.set_range_texts("10", "10");
        assert!(
            state
                .begin_extraction()
                .expect_err("empty end")
                .contains("大于起始")
        );
        state.set_range_texts("9.6", "10");
        assert!(
            state
                .begin_extraction()
                .expect_err("too short")
                .contains("太短")
        );
        state.set_range_texts("25", "31");
        assert!(
            state
                .begin_extraction()
                .expect_err("past duration")
                .contains("不能超过")
        );
        state.set_range_texts("28", "30.04");
        let request = state.begin_extraction().expect("clamped end");
        assert!((request.end_sec - 30.0).abs() < 1e-4);
    }

    #[test]
    fn manual_slice_range_works_for_long_compilation_videos() {
        let mut state = VideoImportState::default();
        let path = Path::new("compilation.mp4").to_path_buf();
        state
            .choose_video(&path, |_| Ok(metadata(1181.93)))
            .expect("long video");
        state.set_manual_range_enabled(true);
        state.set_range_texts("1017.0", "1029.0");
        let request = state.begin_extraction().expect("slice request");
        assert_eq!(request.start_sec, 1017.0);
        assert_eq!(request.end_sec, 1029.0);
        assert_eq!(request.video_path, path);
    }

    #[test]
    fn progress_failure_and_retry_keep_the_step_machine_consistent() {
        let mut state = VideoImportState::default();
        select_demo(&mut state);
        let request = state.begin_extraction().expect("request");
        assert_eq!(request.start_sec, 0.0);
        assert_eq!(state.phase(), VideoImportPhase::Extracting);
        state.apply_progress(ExtractionProgress {
            stage: ExtractionStage::PoseInference,
            overall_fraction: 0.52,
            stage_fraction: 0.55,
            frame_index: 120,
            total_frames: 300,
            message: "3D 姿态提取 120/300 帧".to_string(),
            acceleration: AccelerationStatus::cpu_for_tests(),
            throughput: ThroughputEstimate {
                fps: 42.5,
                eta_seconds: Some(4.2),
            },
        });
        let progress = state.progress().expect("progress");
        assert_eq!(progress.stage, ExtractionStage::PoseInference);
        assert!((progress.overall_fraction - 0.52).abs() < 1e-5);
        assert!(acceleration_line(&progress.acceleration).contains("CPU"));
        let throughput = throughput_line(progress.throughput);
        assert!(throughput.contains("42.5 帧/秒"), "{throughput}");
        assert!(throughput.contains("4.2 秒"), "{throughput}");

        let failure = ExtractionError::NoPersonDetected { frames: 300 };
        state.apply_failure(&failure);
        let stored = state.failure().expect("failure");
        assert_eq!(stored.code, "EXTRACT_NO_PERSON");
        assert!(
            stored.message.contains("未检测到完整人体"),
            "{}",
            stored.message
        );
        assert!(!stored.guidance.is_empty());
        assert_eq!(state.phase(), VideoImportPhase::Extracting);

        let retry = state.retry_extraction().expect("retry request");
        assert_eq!(retry.start_sec, 0.0);
        assert!(state.failure().is_none());
        state.apply_event(ExtractionEvent::Completed(Box::new(synthetic_output())));
        assert_eq!(state.phase(), VideoImportPhase::Previewing);
        let draft = state.draft().expect("draft");
        assert_eq!(draft.name_zh, "demo clip");
        assert_eq!(draft.default_sets, 3);
        assert_eq!(draft.default_reps, 12);
        assert!(state.preview_track().is_some());
        assert!(state.clock_needs_sync());

        // Failure diagnostics mention model placement guidance for missing models.
        let missing = ExtractionError::ModelDirNotFound;
        let diagnostic = ExtractionFailure::from_error(&missing);
        assert!(diagnostic.is_model_issue());
        assert!(diagnostic.guidance.contains("pose3d"));
        assert!(diagnostic.guidance.contains("RAIDEN_POSE3D_DIR"));
    }

    #[test]
    fn cancellation_releases_the_draft_and_returns_to_step_one() {
        let mut state = VideoImportState::default();
        select_demo(&mut state);
        state.begin_extraction().expect("start");
        state.request_cancel();
        assert!(state.is_cancelling());
        state.apply_event(ExtractionEvent::Cancelled);
        assert_eq!(state.phase(), VideoImportPhase::Selecting);
        assert!(!state.is_cancelling());
        assert!(state.progress().is_none());
        assert!(state.draft().is_none());
        assert!(state.preview_track().is_none());
        assert!(state.notice().is_some_and(|text| text.contains("已取消")));

        // A completed event racing after a cancel request is discarded.
        let mut state = VideoImportState::default();
        select_demo(&mut state);
        state.begin_extraction().expect("start");
        state.request_cancel();
        state.apply_event(ExtractionEvent::Completed(Box::new(synthetic_output())));
        assert_eq!(state.phase(), VideoImportPhase::Selecting);
        assert!(state.draft().is_none());
    }

    #[test]
    fn preview_micro_adjustments_mirror_and_loop_trim_keep_clip_valid() {
        let mut state = VideoImportState::default();
        select_demo(&mut state);
        state.begin_extraction().expect("start");
        state.apply_event(ExtractionEvent::Completed(Box::new(synthetic_output())));
        let base_frames = state.draft().expect("draft").base_frame_count();
        assert_eq!(base_frames, 61);
        assert_eq!(state.draft().unwrap().loop_frame_count(), 61);

        state.set_name("我的视频动作");
        state.adjust_sets(2);
        state.adjust_reps(-4);
        state.set_tempo(10);
        state.set_tips_raw("先站稳；慢慢完成动作;保持呼吸");
        state.toggle_mirror();
        let draft = state.draft().expect("draft");
        assert_eq!(draft.name_zh, "我的视频动作");
        assert_eq!(draft.default_sets, 5);
        assert_eq!(draft.default_reps, 8);
        assert_eq!(draft.tempo_seconds, 10);
        assert_eq!(
            draft.parsed_tips(),
            vec!["先站稳", "慢慢完成动作", "保持呼吸"]
        );
        assert!(draft.mirrored);
        assert!(state.preview_track().expect("track").is_mirrored());

        // Trim the loop: start +7 frames, end -11 frames.
        state.adjust_loop_start(7);
        state.adjust_loop_end(-11);
        let draft = state.draft().expect("draft");
        assert_eq!((draft.loop_start_frame, draft.loop_end_frame), (7, 49));
        assert_eq!(draft.loop_frame_count(), 43);
        assert!(draft.preview_clip.validate().is_ok());
        assert_eq!(draft.preview_clip.keyframes.len(), 43);
        assert!((draft.preview_clip.cycle_seconds - 42.0 / 30.0).abs() < 1e-4);
        assert!(draft.preview_clip.kinematic_template.is_some());
        assert!(
            draft
                .preview_clip
                .kinematic_template
                .as_ref()
                .is_some_and(KinematicTemplate::is_generic_usable)
        );
        assert_eq!(
            draft
                .preview_clip
                .metadata
                .get("trim_start_frame")
                .map(String::as_str),
            Some("7")
        );
        // Clamping prevents crossing the minimum loop length.
        state.adjust_loop_start(999);
        let draft = state.draft().expect("draft");
        assert_eq!(
            draft.loop_end_frame - draft.loop_start_frame + 1,
            MIN_LOOP_FRAMES
        );
        let error = state.set_loop_range(10, 5).expect_err("invalid loop range");
        assert!(error.contains("循环起止帧"), "{error}");
        assert!(state.draft().unwrap().trim_error.is_some());

        state.reset_loop();
        let draft = state.draft().expect("draft");
        assert_eq!((draft.loop_start_frame, draft.loop_end_frame), (0, 60));
        assert_eq!(draft.preview_clip.keyframes.len(), 61);
    }

    #[test]
    fn save_draft_persists_trimmed_clip_and_survives_restart() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("custom-exercises");
        let mut library = CustomExercises::load_at(&root);
        let mut state = VideoImportState::default();
        select_demo(&mut state);
        state.begin_extraction().expect("start");
        state.apply_event(ExtractionEvent::Completed(Box::new(synthetic_output())));
        state.set_name("视频深蹲");
        state.adjust_sets(1);
        state.adjust_reps(3);
        state.toggle_mirror();
        state.set_tips_raw("先站稳；保持匀速");
        state.adjust_loop_start(5);
        state.adjust_loop_end(-5);

        // Blank names are rejected without losing the draft.
        state.set_name("   ");
        let error = state.save_draft(&mut library, 1_700_000_000).unwrap_err();
        assert!(error.contains("动作名称不能为空"), "{error}");
        assert_eq!(state.phase(), VideoImportPhase::Previewing);
        assert!(state.draft().unwrap().save_error.is_some());
        assert!(library.list().is_empty());

        state.set_name("视频深蹲");
        let id = state
            .save_draft(&mut library, 1_700_000_000)
            .expect("saved");
        assert_eq!(id.as_str(), "custom:demo_clip");
        assert_eq!(state.phase(), VideoImportPhase::Saved);
        assert_eq!(state.last_saved(), Some(id));
        assert_eq!(state.last_saved_name(), "视频深蹲");
        assert!(state.draft().is_none());
        assert!(
            state.preview_track().is_some(),
            "preview keeps looping after save"
        );
        assert!(
            state
                .notice()
                .is_some_and(|text| text.contains(SAVED_PREFIX))
        );

        // Fresh resource/store simulates the next app launch.
        let restarted = CustomExercises::load_at(&root);
        let loaded = restarted.get(id).expect("persisted custom exercise");
        assert_eq!(loaded.metadata.name_zh, "视频深蹲");
        assert_eq!(loaded.metadata.default_sets, 4);
        assert_eq!(loaded.metadata.default_reps, 15);
        assert_eq!(loaded.metadata.tempo_seconds, 2);
        assert!(loaded.metadata.mirrored);
        assert_eq!(loaded.metadata.tips_zh, vec!["先站稳", "保持匀速"]);
        assert_eq!(loaded.clip.keyframes.len(), 51);
        assert_eq!(
            loaded.clip.metadata.get("exercise_id").map(String::as_str),
            Some("custom:demo_clip")
        );
        assert!(restarted.clip_track(id).is_some());
        assert!(restarted.supports_camera_counting(id));
    }

    #[test]
    fn leaving_the_page_cancels_and_clears_preview_state() {
        let mut state = VideoImportState::default();
        select_demo(&mut state);
        state.begin_extraction().expect("start");
        state.apply_event(ExtractionEvent::Completed(Box::new(synthetic_output())));
        assert!(state.was_unfinished_before_exit());
        assert!(state.draft().is_some());
        assert!(state.preview_track().is_some());

        state.cleanup_on_exit();
        assert_eq!(state.phase(), VideoImportPhase::Selecting);
        assert!(state.video().is_none());
        assert!(state.draft().is_none());
        assert!(state.preview_track().is_none());
        assert!(state.progress().is_none());
        assert!(state.failure().is_none());
        assert!(!state.was_unfinished_before_exit());

        // Saved state is not treated as unfinished when leaving.
        let mut state = VideoImportState::default();
        select_demo(&mut state);
        state.begin_extraction().expect("start");
        state.apply_event(ExtractionEvent::Completed(Box::new(synthetic_output())));
        let directory = tempfile::tempdir().unwrap();
        let mut library = CustomExercises::load_at(directory.path().join("custom"));
        state.save_draft(&mut library, 1).expect("saved");
        assert!(!state.was_unfinished_before_exit());
    }

    #[test]
    fn discard_draft_returns_to_step_one_with_video_preserved() {
        let mut state = VideoImportState::default();
        select_demo(&mut state);
        state.begin_extraction().expect("start");
        state.apply_event(ExtractionEvent::Completed(Box::new(synthetic_output())));
        state.discard_draft();
        assert_eq!(state.phase(), VideoImportPhase::Selecting);
        assert!(state.video().is_some());
        assert!(state.draft().is_none());
        assert!(state.preview_track().is_none());
        assert!(state.notice().is_some_and(|text| text.contains("放弃")));
        assert_eq!(state.range_end_text(), "30.0");
    }

    #[test]
    fn unique_ids_are_generated_for_repeated_imports() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("custom-exercises");
        let mut library = CustomExercises::load_at(&root);
        let mut state = VideoImportState::default();
        select_demo(&mut state);
        state.begin_extraction().expect("start");
        state.apply_event(ExtractionEvent::Completed(Box::new(synthetic_output())));
        let first = state.save_draft(&mut library, 1).expect("first");

        let mut state = VideoImportState::default();
        select_demo(&mut state);
        state.begin_extraction().expect("start");
        state.apply_event(ExtractionEvent::Completed(Box::new(synthetic_output())));
        let second = state.save_draft(&mut library, 2).expect("second");
        assert_ne!(first, second);
        assert_eq!(second.as_str(), "custom:demo_clip_2");
        assert_eq!(CustomExercises::load_at(&root).list().len(), 2);
    }

    #[test]
    fn acceleration_and_throughput_lines_cover_gpu_fallback_and_forced_cpu() {
        let gpu = raiden_motion_extract::ort_runtime::build_acceleration_status(
            raiden_motion_extract::AccelerationBackend::DirectMl,
            raiden_motion_extract::ExecutionProviderPreference::Auto,
            None,
            &[],
        );
        let gpu_line = acceleration_line(&gpu);
        assert!(gpu_line.contains("GPU · DirectML"), "{gpu_line}");
        assert!(gpu_line.contains("已启用 GPU 加速"), "{gpu_line}");

        let fallback = raiden_motion_extract::ort_runtime::build_acceleration_status(
            raiden_motion_extract::AccelerationBackend::Cpu,
            raiden_motion_extract::ExecutionProviderPreference::Auto,
            None,
            &["DirectML 执行后端初始化失败：D3D12 不可用".to_string()],
        );
        let fallback_line = acceleration_line(&fallback);
        assert!(fallback_line.contains("CPU"), "{fallback_line}");
        assert!(fallback_line.contains("未检测到可用 GPU 加速，已回退 CPU"));

        let forced = raiden_motion_extract::ort_runtime::build_acceleration_status(
            raiden_motion_extract::AccelerationBackend::Cpu,
            raiden_motion_extract::ExecutionProviderPreference::Cpu,
            None,
            &[],
        );
        assert!(acceleration_line(&forced).contains("RAIDEN_POSE3D_EP=cpu"));

        let warming = throughput_line(ThroughputEstimate::default());
        assert!(warming.contains("计算中"), "{warming}");
        let done = throughput_line(ThroughputEstimate {
            fps: 48.0,
            eta_seconds: Some(0.0),
        });
        assert!(done.contains("48.0 帧/秒"), "{done}");
        assert!(done.contains("即将完成"), "{done}");
    }

    #[test]
    fn copy_is_free_of_banned_medical_and_absolute_wording() {
        let banned = [
            "诊断",
            "治疗",
            "处方",
            "医疗",
            "标准",
            "错误",
            "不达标",
            "及格",
            "打分",
            "评分",
            "得分",
            "比其他动作",
            "别的动作",
        ];
        let mut texts: Vec<String> = vec![
            VIDEO_IMPORT_BUTTON_LABEL,
            VIDEO_IMPORT_BUTTON_HINT,
            VIDEO_DIALOG_TITLE,
            VIDEO_IMPORT_TITLE,
            LABEL_BACK_TO_ACTIONS,
            STEP1_TITLE,
            STEP2_TITLE,
            STEP3_TITLE,
            LABEL_CHOOSE_VIDEO,
            LABEL_REPLACE_VIDEO,
            LABEL_START_EXTRACTION,
            LABEL_CANCEL_EXTRACTION,
            LABEL_RETRY_EXTRACTION,
            LABEL_DISCARD_DRAFT,
            LABEL_SAVE_DRAFT,
            LABEL_LAUNCH_NOW,
            LABEL_RETURN_TO_ACTIONS,
            LABEL_AUTO_RANGE,
            LABEL_MANUAL_RANGE,
            LABEL_TOGGLE_MANUAL_RANGE,
            LABEL_TOGGLE_AUTO_RANGE,
            LABEL_RESET_LOOP,
            LABEL_TOGGLE_MIRROR,
            LABEL_PAUSE,
            LABEL_PLAY,
            LABEL_SLOW,
            LABEL_NORMAL_RATE,
            LABEL_RESET_VIEW,
            VIEW_HINT,
            SAVED_PREFIX,
            LEFT_PAGE_NOTICE,
            CANCELLED_NOTICE,
            DISCARDED_NOTICE,
            EXTRACT_NOT_FINISHED,
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        texts.extend(SHOOTING_TIPS.map(str::to_string));
        texts.push(failure_summary(&ExtractionFailure {
            code: "EXTRACT_MODEL_DIR_NOT_FOUND".to_string(),
            message: String::new(),
            guidance: String::new(),
        }));
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains {word}");
            }
        }
    }
}

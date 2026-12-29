//! Non-blocking background extraction worker.
//!
//! The public API spawns one worker thread and returns an [`ExtractionTask`]
//! whose `crossbeam_channel` receiver streams progress and terminal events to
//! the caller (the future #99 import page). Inside the worker:
//!
//! 1. validate/load the local 3D model (unless a test injects an estimator);
//! 2. spawn a decoder thread that owns the video reader and sends resampled
//!    frames through a bounded `crossbeam_channel`;
//! 3. run 3D pose inference per frame and emit progress;
//! 4. run `raiden-motion` filter → cycle segmentation → solver → loop blend to
//!    produce a validated [`MotionClip`].
//!
//! Cancellation is cooperative and checked between every frame; the decoder
//! channel is dropped, the Media Foundation reader and ONNX sessions are
//! dropped before the terminal `Cancelled` event is sent.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvError, Sender, TryRecvError, bounded, select, unbounded};
use raiden_motion::clip::MotionClip;
use raiden_motion::collection::{CollectionConfig, ExerciseCollection, analyze_collection};
use raiden_motion::geometry::rotation_angle_between;
use raiden_motion::{MotionOptions, Pose3dFrame, Pose3dSequence, build_motion_clip};

use crate::cancel::CancellationToken;
use crate::error::ExtractionError;
use crate::model::{ModelOrigin, require_model_dir};
use crate::ort_runtime::AccelerationStatus;
use crate::pose3d_engine::{FrameEstimator, Pose3dEngine};
use crate::video::{ExtractSpec, ExtractedFrame, RawVideoReader, Resampler, VideoMetadata};

/// Default target frame rate for video extraction.
pub const DEFAULT_TARGET_FPS: f32 = 30.0;
/// Bounded decoder-to-inference frame queue capacity. A small bound caps memory
/// use (4 × 1080p RGB ≈ 25 MiB) while still overlapping WMF decode with GPU
/// inference.
pub const FRAME_QUEUE_CAPACITY: usize = 4;

/// Extraction pipeline mode: one clip or a deduplicated long collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExtractionMode {
    /// Existing single-action clip flow (single repetition cycle).
    #[default]
    SingleClip,
    /// Long compilation flow: multi-action splitting, dedup clustering and
    /// best-repetition selection.
    Collection,
}

/// Request passed to the background extraction worker.
#[derive(Debug, Clone)]
pub struct ExtractionRequest {
    /// Absolute or relative path to the local video file.
    pub video_path: PathBuf,
    /// Inclusive slice start in seconds.
    pub start_sec: f32,
    /// Inclusive slice end in seconds.
    pub end_sec: f32,
    /// Target frame rate (default 30 FPS).
    pub target_fps: f32,
    /// Optional user-chosen model (RTMW3D-X ONNX) directory.
    pub model_dir: Option<PathBuf>,
    /// Motion pipeline options (filter/segmentation/solver/metadata).
    pub motion: MotionOptions,
    /// Single-clip or long-collection pipeline.
    pub mode: ExtractionMode,
    /// Long-collection analysis tuning.
    pub collection: CollectionConfig,
}

impl ExtractionRequest {
    /// Creates a 30 FPS extraction request for `[start_sec, end_sec]`.
    pub fn new(video_path: impl Into<PathBuf>, start_sec: f32, end_sec: f32) -> Self {
        Self {
            video_path: video_path.into(),
            start_sec,
            end_sec,
            target_fps: DEFAULT_TARGET_FPS,
            model_dir: None,
            motion: MotionOptions::default(),
            mode: ExtractionMode::SingleClip,
            collection: CollectionConfig::default(),
        }
    }

    pub fn with_mode(mut self, mode: ExtractionMode) -> Self {
        self.mode = mode;
        self
    }

    pub fn with_collection_config(mut self, collection: CollectionConfig) -> Self {
        self.collection = collection;
        self
    }

    pub fn with_target_fps(mut self, fps: f32) -> Self {
        self.target_fps = fps;
        self
    }

    pub fn with_model_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.model_dir = Some(dir.into());
        self
    }

    pub fn with_motion_options(mut self, motion: MotionOptions) -> Self {
        self.motion = motion;
        self
    }
}

/// Processing stage reported to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractionStage {
    /// Validate/load local models and prepare metadata.
    Preparing,
    /// Decode and resample video frames.
    Decoding,
    /// Run 3D pose inference per extracted frame.
    PoseInference,
    /// Filter, segment, solve and blend the `.rmotion` clip.
    Solving,
}

impl ExtractionStage {
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Preparing => "准备模型",
            Self::Decoding => "解码抽帧",
            Self::PoseInference => "姿态提取",
            Self::Solving => "骨骼求解",
        }
    }
}

/// Live throughput and ETA snapshot reported during pose inference.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ThroughputEstimate {
    /// Processed pose frames per second since pose inference started.
    pub fps: f32,
    /// Estimated remaining seconds for the remaining frames (`None` when unknown
    /// or while still warming up).
    pub eta_seconds: Option<f32>,
}

/// Computes live throughput and ETA from processed frames and elapsed wall time.
pub fn compute_throughput(
    processed_frames: usize,
    total_frames: usize,
    elapsed: Duration,
) -> ThroughputEstimate {
    if processed_frames == 0 || elapsed == Duration::ZERO {
        return ThroughputEstimate::default();
    }
    let seconds = elapsed.as_secs_f64();
    if !seconds.is_finite() || seconds <= 0.0 {
        return ThroughputEstimate::default();
    }
    let fps = processed_frames as f64 / seconds;
    if !fps.is_finite() || fps <= 0.0 {
        return ThroughputEstimate::default();
    }
    let remaining = total_frames.saturating_sub(processed_frames);
    let eta_seconds = Some(if remaining == 0 {
        0.0
    } else {
        (remaining as f64 / fps) as f32
    });
    ThroughputEstimate {
        fps: fps as f32,
        eta_seconds,
    }
}

/// One progress update from the worker.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractionProgress {
    pub stage: ExtractionStage,
    /// Overall completion in `0.0..=1.0`.
    pub overall_fraction: f32,
    /// Completion within the current stage in `0.0..=1.0`.
    pub stage_fraction: f32,
    /// 0-based extracted/output frame index (0 before the first frame).
    pub frame_index: usize,
    /// Total output frames planned for the slice.
    pub total_frames: usize,
    /// Short Chinese progress detail for the UI.
    pub message: String,
    /// Actual inference backend (`GPU · CUDA` / `GPU · DirectML` / `CPU`) and
    /// Chinese status message.
    pub acceleration: AccelerationStatus,
    /// Live processing throughput and ETA.
    pub throughput: ThroughputEstimate,
}

/// Terminal or progress event sent over the worker channel.
#[derive(Debug, Clone)]
pub enum ExtractionEvent {
    Progress(ExtractionProgress),
    Completed(Box<ExtractionOutput>),
    CollectionCompleted(Box<CollectionOutput>),
    Cancelled,
    Failed(ExtractionError),
}

impl ExtractionEvent {
    pub fn is_terminal(&self) -> bool {
        !matches!(self, Self::Progress(_))
    }
}

/// Summary diagnostics accompanying the produced clip.
#[derive(Debug, Clone)]
pub struct ExtractionStats {
    pub metadata: VideoMetadata,
    pub source_start_sec: f32,
    pub source_end_sec: f32,
    pub target_fps: f32,
    /// Number of output frames at the target frame rate.
    pub extracted_frames: usize,
    /// Frames where the estimator found a body.
    pub pose_frames: usize,
    /// Frames without a detected body.
    pub missing_frames: usize,
    /// Pose frames that carried decoded left/right toe points.
    pub poses_with_toes: usize,
    /// Mean confidence over all 17 COCO keypoints across all pose frames.
    pub average_confidence: f32,
    /// Mean confidence over the 13 required skeleton keypoints.
    pub average_required_confidence: f32,
    /// Total wall time from spawning to producing the clip.
    pub elapsed: Duration,
    /// Primary driver joint identified by `raiden-motion` (`primary_joint` metadata).
    pub primary_joint: String,
    /// Single-cycle duration in seconds.
    pub cycle_seconds: f32,
    /// Number of keyframes in the output `.rmotion` clip.
    pub keyframe_count: usize,
    /// Largest downward root translation (`hip_drop`) among keyframes.
    pub max_hip_drop: f32,
    /// Maximum first-vs-last keyframe rotation difference across core bones.
    pub loop_seam_angle_degrees: f32,
    /// Hyperextended elbows clamped by the solver.
    pub clamped_elbows: usize,
    /// Hyperextended knees clamped by the solver.
    pub clamped_knees: usize,
    /// Frames where ankle pitch was clamped to anatomical limits.
    pub clamped_ankles: usize,
    /// Required-keypoint coverage before interpolation (0–1).
    pub filter_coverage: f32,
    /// Keypoint cells filled by interpolation/smoothing.
    pub interpolated_samples: usize,
    /// Actual inference backend and Chinese status used for this extraction.
    pub acceleration: AccelerationStatus,
}

/// Successful extraction result.
#[derive(Debug, Clone)]
pub struct ExtractionOutput {
    pub clip: MotionClip,
    pub stats: ExtractionStats,
}

/// Diagnostics accompanying a long-collection analysis.
#[derive(Debug, Clone)]
pub struct CollectionStats {
    pub metadata: VideoMetadata,
    pub source_start_sec: f32,
    pub source_end_sec: f32,
    pub target_fps: f32,
    pub extracted_frames: usize,
    pub pose_frames: usize,
    pub missing_frames: usize,
    pub average_confidence: f32,
    pub average_required_confidence: f32,
    pub elapsed: Duration,
    pub acceleration: AccelerationStatus,
    pub candidate_segments_before_dedup: usize,
    pub unique_action_count: usize,
    pub total_rep_candidates: usize,
    pub active_seconds: f32,
    pub filtered_rest_seconds: f32,
    pub filtered_low_confidence_seconds: f32,
    pub filtered_transition_seconds: f32,
}

/// Successful long-collection extraction result.
#[derive(Debug, Clone)]
pub struct CollectionOutput {
    pub collection: ExerciseCollection,
    pub stats: CollectionStats,
}

/// Handle to a running background extraction task.
pub struct ExtractionTask {
    token: CancellationToken,
    receiver: Receiver<ExtractionEvent>,
    thread: Option<JoinHandle<()>>,
}

impl ExtractionTask {
    /// Spawns the production pipeline (Windows Media Foundation + RTMW3D-X).
    pub fn spawn(request: ExtractionRequest) -> Self {
        Self::spawn_with_factories(request, production_reader, production_estimator)
    }

    /// Requests cancellation and wakes the worker immediately.
    pub fn cancel(&self) {
        self.token.cancel();
    }

    /// Whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    /// Event channel receiver for progress/terminal events.
    pub fn receiver(&self) -> &Receiver<ExtractionEvent> {
        &self.receiver
    }

    /// Blocking receive of the next event.
    pub fn recv(&self) -> Result<ExtractionEvent, RecvError> {
        self.receiver.recv()
    }

    /// Non-blocking receive of the next event.
    pub fn try_recv(&self) -> Result<ExtractionEvent, TryRecvError> {
        self.receiver.try_recv()
    }

    /// Joins the worker thread, returning the thread's panic payload if any.
    pub fn join(mut self) {
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }

    /// Drains events until the terminal event and joins the worker thread.
    pub fn wait(mut self) -> ExtractionEvent {
        let mut terminal = None;
        while let Ok(event) = self.receiver.recv() {
            if event.is_terminal() {
                terminal = Some(event);
                break;
            }
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        terminal.unwrap_or_else(|| {
            ExtractionEvent::Failed(ExtractionError::WorkerPanicked(
                "后台线程在发送结果前退出".to_string(),
            ))
        })
    }

    pub(crate) fn spawn_with_factories<RF, EF>(
        request: ExtractionRequest,
        reader_factory: RF,
        estimator_factory: EF,
    ) -> Self
    where
        RF: FnOnce(&Path) -> Result<Box<dyn RawVideoReader>, ExtractionError> + Send + 'static,
        EF: FnOnce(&ExtractionRequest) -> Result<Box<dyn FrameEstimator>, ExtractionError>
            + Send
            + 'static,
    {
        let token = CancellationToken::new();
        let (event_tx, event_rx) = unbounded();
        let worker_token = token.clone();
        let worker_events = event_tx.clone();
        let thread = thread::Builder::new()
            .name("raiden-motion-extract".to_string())
            .spawn(move || {
                let result = run_worker(
                    request,
                    reader_factory,
                    estimator_factory,
                    &worker_token,
                    &worker_events,
                );
                match result {
                    WorkerOutcome::Completed(output) => {
                        let _ = worker_events.send(ExtractionEvent::Completed(output));
                    }
                    WorkerOutcome::CollectionCompleted(output) => {
                        let _ = worker_events.send(ExtractionEvent::CollectionCompleted(output));
                    }
                    WorkerOutcome::Cancelled => {
                        let _ = worker_events.send(ExtractionEvent::Cancelled);
                    }
                    WorkerOutcome::Failed(error) => {
                        let _ = worker_events.send(ExtractionEvent::Failed(error));
                    }
                }
            })
            .expect("spawn extraction worker thread");
        Self {
            token,
            receiver: event_rx,
            thread: Some(thread),
        }
    }
}

impl Drop for ExtractionTask {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.token.cancel();
            if let Some(handle) = self.thread.take() {
                let _ = handle.join();
            }
        }
    }
}

/// Convenience blocking helper: spawns the production worker, consumes all
/// progress and returns the terminal event.
pub fn extract_blocking(request: ExtractionRequest) -> ExtractionEvent {
    ExtractionTask::spawn(request).wait()
}

fn production_reader(path: &Path) -> Result<Box<dyn RawVideoReader>, ExtractionError> {
    #[cfg(windows)]
    {
        crate::wmf::WmfVideoReader::open(path)
            .map(|reader| Box::new(reader) as Box<dyn RawVideoReader>)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(ExtractionError::VideoOpenFailed {
            detail: "当前系统不支持 Windows Media Foundation 离线抽帧".to_string(),
        })
    }
}

fn production_estimator(
    request: &ExtractionRequest,
) -> Result<Box<dyn FrameEstimator>, ExtractionError> {
    let (model, origin): (_, ModelOrigin) = require_model_dir(request.model_dir.as_deref())?;
    let engine = Pose3dEngine::load(&model, origin)?;
    Ok(Box::new(engine))
}

enum WorkerOutcome {
    Completed(Box<ExtractionOutput>),
    CollectionCompleted(Box<CollectionOutput>),
    Cancelled,
    Failed(ExtractionError),
}

enum DecoderMessage {
    Started {
        metadata: VideoMetadata,
        total_frames: usize,
    },
    Frame(ExtractedFrame),
    Error(ExtractionError),
    End,
}

type SharedAcceleration = Arc<Mutex<AccelerationStatus>>;

fn read_shared_acceleration(shared: &SharedAcceleration) -> AccelerationStatus {
    shared
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

#[allow(
    clippy::too_many_arguments,
    reason = "progress event carries stage/fractions/frame counts/message/accelerator/throughput"
)]
fn emit_progress(
    events: &Sender<ExtractionEvent>,
    stage: ExtractionStage,
    overall_fraction: f32,
    stage_fraction: f32,
    frame_index: usize,
    total_frames: usize,
    message: impl Into<String>,
    acceleration: &AccelerationStatus,
    throughput: ThroughputEstimate,
) {
    let _ = events.send(ExtractionEvent::Progress(ExtractionProgress {
        stage,
        overall_fraction: overall_fraction.clamp(0.0, 1.0),
        stage_fraction: stage_fraction.clamp(0.0, 1.0),
        frame_index,
        total_frames,
        message: message.into(),
        acceleration: acceleration.clone(),
        throughput,
    }));
}

fn decoder_thread<RF>(
    reader_factory: RF,
    request: ExtractionRequest,
    cancel: CancellationToken,
    events: Sender<ExtractionEvent>,
    frames: Sender<DecoderMessage>,
    shared_acceleration: SharedAcceleration,
) where
    RF: FnOnce(&Path) -> Result<Box<dyn RawVideoReader>, ExtractionError>,
{
    let reader = match reader_factory(&request.video_path) {
        Ok(reader) => reader,
        Err(error) => {
            let _ = frames.send(DecoderMessage::Error(error));
            return;
        }
    };
    let spec = ExtractSpec {
        start_sec: f64::from(request.start_sec),
        end_sec: f64::from(request.end_sec),
        fps: f64::from(request.target_fps),
    };
    let mut resampler = match Resampler::new(reader, spec) {
        Ok(resampler) => resampler,
        Err(error) => {
            let _ = frames.send(DecoderMessage::Error(error));
            return;
        }
    };
    let metadata = resampler.metadata();
    let total_frames = resampler.total_frames();
    if frames
        .send(DecoderMessage::Started {
            metadata,
            total_frames,
        })
        .is_err()
    {
        return;
    }
    let cancel_wake = cancel.wake_receiver();
    loop {
        if cancel.is_cancelled() {
            break;
        }
        let next_result = resampler.next_frame(&cancel);
        if cancel.is_cancelled() {
            break;
        }
        let frame = match next_result {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(error) => {
                let _ = frames.send(DecoderMessage::Error(error));
                return;
            }
        };
        let fraction = resampler.progress_fraction();
        let acceleration = read_shared_acceleration(&shared_acceleration);
        emit_progress(
            &events,
            ExtractionStage::Decoding,
            0.05 + 0.10 * fraction,
            fraction,
            frame.index,
            total_frames,
            format!(
                "解码抽帧 {}/{} 帧（源 {:.2} FPS → 目标 {:.2} FPS）",
                frame.index + 1,
                total_frames,
                metadata.source_fps,
                request.target_fps
            ),
            &acceleration,
            ThroughputEstimate::default(),
        );
        select! {
            send(frames, DecoderMessage::Frame(frame)) -> sent => {
                if sent.is_err() {
                    return;
                }
            }
            recv(cancel_wake) -> _ => {
                return;
            }
        }
    }
    let _ = frames.send(DecoderMessage::End);
}

fn run_worker<RF, EF>(
    request: ExtractionRequest,
    reader_factory: RF,
    estimator_factory: EF,
    cancel: &CancellationToken,
    events: &Sender<ExtractionEvent>,
) -> WorkerOutcome
where
    RF: FnOnce(&Path) -> Result<Box<dyn RawVideoReader>, ExtractionError> + Send + 'static,
    EF: FnOnce(&ExtractionRequest) -> Result<Box<dyn FrameEstimator>, ExtractionError>,
{
    let start = Instant::now();
    let pending_acceleration = AccelerationStatus::pending();
    emit_progress(
        events,
        ExtractionStage::Preparing,
        0.0,
        0.0,
        0,
        0,
        "校验离线 3D 姿态模型目录与文件完整性",
        &pending_acceleration,
        ThroughputEstimate::default(),
    );
    if let Err(error) = (ExtractSpec {
        start_sec: f64::from(request.start_sec),
        end_sec: f64::from(request.end_sec),
        fps: f64::from(request.target_fps),
    })
    .validate()
    {
        return WorkerOutcome::Failed(error);
    }
    if cancel.is_cancelled() {
        return WorkerOutcome::Cancelled;
    }
    let mut estimator = match estimator_factory(&request) {
        Ok(estimator) => estimator,
        Err(error) => return WorkerOutcome::Failed(error),
    };
    if cancel.is_cancelled() {
        return WorkerOutcome::Cancelled;
    }
    let acceleration = estimator.acceleration_status();
    let shared_acceleration: SharedAcceleration = Arc::new(Mutex::new(acceleration.clone()));
    emit_progress(
        events,
        ExtractionStage::Decoding,
        0.05,
        0.0,
        0,
        0,
        "准备视频区间切片与目标帧率调度",
        &acceleration,
        ThroughputEstimate::default(),
    );

    let (frame_tx, frame_rx) = bounded::<DecoderMessage>(FRAME_QUEUE_CAPACITY);
    let decoder_token = cancel.clone();
    let decoder_events = events.clone();
    let decoder_request = request.clone();
    let decoder_shared = Arc::clone(&shared_acceleration);
    let decoder = thread::Builder::new()
        .name("raiden-motion-decode".to_string())
        .spawn(move || {
            decoder_thread(
                reader_factory,
                decoder_request,
                decoder_token,
                decoder_events,
                frame_tx,
                decoder_shared,
            );
        })
        .expect("spawn video decoder thread");
    let pose_started = Instant::now();

    let cancel_wake = cancel.wake_receiver();
    let mut metadata: Option<VideoMetadata> = None;
    let mut total_frames = ExtractSpec {
        start_sec: f64::from(request.start_sec),
        end_sec: f64::from(request.end_sec),
        fps: f64::from(request.target_fps),
    }
    .frame_count();
    let mut poses: Vec<Pose3dFrame> = Vec::new();
    let mut poses_with_toes = 0usize;
    let mut processed_frames = 0usize;
    let mut missing_frames = 0usize;
    let mut confidence_sum = 0.0_f64;
    let mut confidence_count = 0usize;
    let mut required_confidence_sum = 0.0_f64;
    let mut required_confidence_count = 0usize;
    let mut cancelled = false;
    let mut decode_error: Option<ExtractionError> = None;

    loop {
        select! {
            recv(cancel_wake) -> _ => {
                cancelled = true;
                break;
            }
            recv(frame_rx) -> message => {
                match message {
                    Ok(DecoderMessage::Started { metadata: meta, total_frames: total }) => {
                        metadata = Some(meta);
                        total_frames = total;
                        emit_progress(
                            events,
                            ExtractionStage::Decoding,
                            0.05,
                            0.0,
                            0,
                            total_frames,
                            format!(
                                "视频 {}×{}，源 {:.2} FPS，提取 {}–{:.2} 秒共 {} 帧",
                                meta.width,
                                meta.height,
                                meta.source_fps,
                                request.start_sec,
                                request.end_sec,
                                total_frames
                            ),
                            &read_shared_acceleration(&shared_acceleration),
                            ThroughputEstimate::default(),
                        );
                    }
                    Ok(DecoderMessage::Frame(frame)) => {
                        if cancel.is_cancelled() {
                            cancelled = true;
                            break;
                        }
                        let frame_index = frame.index;
                        let result = estimator.estimate(&frame);
                        if cancel.is_cancelled() {
                            cancelled = true;
                            break;
                        }
                        match result {
                            Ok(Some(pose)) => {
                                confidence_sum += pose.confidences.iter().map(|v| f64::from(*v)).sum::<f64>();
                                confidence_count += pose.confidences.len();
                                if pose.toes.is_some() {
                                    poses_with_toes += 1;
                                }
                                for joint in [
                                    raiden_motion::coco::NOSE,
                                    raiden_motion::coco::LEFT_SHOULDER,
                                    raiden_motion::coco::RIGHT_SHOULDER,
                                    raiden_motion::coco::LEFT_ELBOW,
                                    raiden_motion::coco::RIGHT_ELBOW,
                                    raiden_motion::coco::LEFT_WRIST,
                                    raiden_motion::coco::RIGHT_WRIST,
                                    raiden_motion::coco::LEFT_HIP,
                                    raiden_motion::coco::RIGHT_HIP,
                                    raiden_motion::coco::LEFT_KNEE,
                                    raiden_motion::coco::RIGHT_KNEE,
                                    raiden_motion::coco::LEFT_ANKLE,
                                    raiden_motion::coco::RIGHT_ANKLE,
                                ] {
                                    required_confidence_sum += f64::from(pose.confidences[joint]);
                                    required_confidence_count += 1;
                                }
                                poses.push(pose);
                            }
                            Ok(None) => missing_frames += 1,
                            Err(error) => {
                                decode_error = Some(error);
                                break;
                            }
                        }
                        processed_frames += 1;
                        let fraction = processed_frames as f32 / total_frames.max(1) as f32;
                        let status = estimator.acceleration_status();
                        {
                            let mut shared = shared_acceleration
                                .lock()
                                .unwrap_or_else(|poison| poison.into_inner());
                            if *shared != status {
                                *shared = status.clone();
                            }
                        }
                        let throughput = compute_throughput(
                            processed_frames,
                            total_frames,
                            pose_started.elapsed(),
                        );
                        emit_progress(
                            events,
                            ExtractionStage::PoseInference,
                            0.15 + 0.75 * fraction,
                            fraction,
                            frame_index,
                            total_frames,
                            format!(
                                "3D 姿态提取 {}/{} 帧（命中 {} 帧）",
                                processed_frames,
                                total_frames,
                                poses.len()
                            ),
                            &status,
                            throughput,
                        );
                    }
                    Ok(DecoderMessage::Error(error)) => {
                        decode_error = Some(error);
                        break;
                    }
                    Ok(DecoderMessage::End) => break,
                    Err(_) => break,
                }
            }
        }
    }
    drop(frame_rx);
    let _ = decoder.join();

    if let Some(error) = decode_error {
        return WorkerOutcome::Failed(error);
    }
    if cancelled || cancel.is_cancelled() {
        return WorkerOutcome::Cancelled;
    }
    let Some(metadata) = metadata else {
        return WorkerOutcome::Failed(ExtractionError::VideoMetadataFailed {
            detail: "解码线程未返回视频元数据".to_string(),
        });
    };
    if processed_frames == 0 {
        return WorkerOutcome::Failed(ExtractionError::EmptyRange {
            start_sec: request.start_sec,
            end_sec: request.end_sec,
        });
    }
    if poses.is_empty() {
        return WorkerOutcome::Failed(ExtractionError::NoPersonDetected {
            frames: processed_frames,
        });
    }

    let final_acceleration = estimator.acceleration_status();
    emit_progress(
        events,
        ExtractionStage::Solving,
        0.92,
        0.0,
        processed_frames,
        total_frames,
        if request.mode == ExtractionMode::Collection {
            "长合集活动段切分、重复动作聚类去重与最优周期挑选"
        } else {
            "滤波、单周期切分、骨骼求解与循环混合"
        },
        &final_acceleration,
        ThroughputEstimate::default(),
    );
    if cancel.is_cancelled() {
        return WorkerOutcome::Cancelled;
    }
    let mut motion_options = request.motion.clone();
    motion_options
        .metadata
        .entry("source_duration_sec".to_string())
        .or_insert_with(|| format!("{:.3}", metadata.duration_sec));
    motion_options
        .metadata
        .entry("slice_start_sec".to_string())
        .or_insert_with(|| format!("{:.3}", request.start_sec));
    motion_options
        .metadata
        .entry("slice_end_sec".to_string())
        .or_insert_with(|| format!("{:.3}", request.end_sec));
    motion_options
        .metadata
        .entry("target_fps".to_string())
        .or_insert_with(|| format!("{:.3}", request.target_fps));
    let sequence = match Pose3dSequence::new(request.target_fps, poses) {
        Ok(sequence) => sequence,
        Err(error) => return WorkerOutcome::Failed(error.into()),
    };
    if request.mode == ExtractionMode::Collection {
        let collection = match analyze_collection(&sequence, &request.collection) {
            Ok(collection) => collection,
            Err(error) => return WorkerOutcome::Failed(error.into()),
        };
        if cancel.is_cancelled() {
            return WorkerOutcome::Cancelled;
        }
        let stats = CollectionStats {
            metadata,
            source_start_sec: request.start_sec,
            source_end_sec: request.end_sec,
            target_fps: request.target_fps,
            extracted_frames: processed_frames,
            pose_frames: sequence.len(),
            missing_frames,
            average_confidence: if confidence_count > 0 {
                (confidence_sum / confidence_count as f64) as f32
            } else {
                0.0
            },
            average_required_confidence: if required_confidence_count > 0 {
                (required_confidence_sum / required_confidence_count as f64) as f32
            } else {
                0.0
            },
            elapsed: start.elapsed(),
            acceleration: final_acceleration.clone(),
            candidate_segments_before_dedup: collection
                .activity_report
                .candidate_segments_before_dedup,
            unique_action_count: collection.clusters.len(),
            total_rep_candidates: collection.activity_report.total_rep_candidates,
            active_seconds: collection.activity_report.active_seconds,
            filtered_rest_seconds: collection.activity_report.filtered_rest_seconds,
            filtered_low_confidence_seconds: collection
                .activity_report
                .filtered_low_confidence_seconds,
            filtered_transition_seconds: collection.activity_report.filtered_transition_seconds,
        };
        emit_progress(
            events,
            ExtractionStage::Solving,
            1.0,
            1.0,
            processed_frames,
            total_frames,
            format!(
                "长合集解析完成：{} 个动作段，去重后 {} 个唯一动作",
                stats.candidate_segments_before_dedup, stats.unique_action_count
            ),
            &final_acceleration,
            ThroughputEstimate::default(),
        );
        return WorkerOutcome::CollectionCompleted(Box::new(CollectionOutput {
            collection,
            stats,
        }));
    }
    let result = match build_motion_clip(&sequence, &motion_options) {
        Ok(result) => result,
        Err(error) => return WorkerOutcome::Failed(error.into()),
    };
    if cancel.is_cancelled() {
        return WorkerOutcome::Cancelled;
    }
    let clip = result.clip;
    let keyframes = &clip.keyframes;
    let loop_seam_angle_degrees = match (keyframes.first(), keyframes.last()) {
        (Some(first), Some(last)) if keyframes.len() >= 2 => first
            .rotations
            .iter()
            .zip(last.rotations.iter())
            .map(|(a, b)| rotation_angle_between(*a, *b).to_degrees())
            .fold(0.0_f32, f32::max),
        _ => 0.0,
    };
    let max_hip_drop = keyframes
        .iter()
        .map(|frame| frame.hip_drop)
        .fold(0.0_f32, f32::max);
    let stats = ExtractionStats {
        metadata,
        source_start_sec: request.start_sec,
        source_end_sec: request.end_sec,
        target_fps: request.target_fps,
        extracted_frames: processed_frames,
        pose_frames: sequence.len(),
        missing_frames,
        poses_with_toes,
        average_confidence: if confidence_count > 0 {
            (confidence_sum / confidence_count as f64) as f32
        } else {
            0.0
        },
        average_required_confidence: if required_confidence_count > 0 {
            (required_confidence_sum / required_confidence_count as f64) as f32
        } else {
            0.0
        },
        elapsed: start.elapsed(),
        primary_joint: clip
            .metadata
            .get("primary_joint")
            .cloned()
            .unwrap_or_default(),
        cycle_seconds: clip.cycle_seconds,
        keyframe_count: clip.keyframes.len(),
        max_hip_drop,
        loop_seam_angle_degrees,
        clamped_elbows: result.solver_report.clamped_elbows,
        clamped_knees: result.solver_report.clamped_knees,
        clamped_ankles: result.solver_report.clamped_ankles,
        filter_coverage: result.filter_report.coverage,
        interpolated_samples: result.filter_report.interpolated_samples,
        acceleration: final_acceleration.clone(),
    };
    emit_progress(
        events,
        ExtractionStage::Solving,
        1.0,
        1.0,
        processed_frames,
        total_frames,
        format!(
            "已生成 .rmotion：周期 {:.2} 秒，{} 个关键帧",
            stats.cycle_seconds, stats.keyframe_count
        ),
        &final_acceleration,
        ThroughputEstimate::default(),
    );
    WorkerOutcome::Completed(Box::new(ExtractionOutput { clip, stats }))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;
    use glam::Vec3;
    use raiden_motion::{CropRange, coco};

    use crate::ort_runtime::{
        AccelerationBackend, ExecutionProviderPreference, build_acceleration_status,
    };
    use crate::video::{ExtractSpec, MockVideoReader, RawFrame};

    struct SyntheticEstimator {
        mode: MockMode,
        total: usize,
    }

    enum MockMode {
        Good,
        LowConfidence,
        SevereOcclusion,
        NoBody,
    }

    impl SyntheticEstimator {
        fn pose(&self, index: usize, timestamp: f64) -> Option<Pose3dFrame> {
            match self.mode {
                MockMode::NoBody => None,
                MockMode::Good => Some(synthetic_curl_pose(index, timestamp, 0.95)),
                MockMode::LowConfidence => Some(synthetic_curl_pose(index, timestamp, 0.05)),
                MockMode::SevereOcclusion => {
                    let phase = index % 30;
                    let mut pose = synthetic_curl_pose(index, timestamp, 0.95);
                    if (8..26).contains(&phase) {
                        pose.confidences[coco::LEFT_WRIST] = 0.0;
                    }
                    Some(pose)
                }
            }
        }
    }

    impl FrameEstimator for SyntheticEstimator {
        fn estimate(
            &mut self,
            frame: &ExtractedFrame,
        ) -> Result<Option<Pose3dFrame>, ExtractionError> {
            assert!(frame.index < self.total);
            Ok(self.pose(frame.index, frame.timestamp_sec))
        }
    }

    fn synthetic_curl_pose_bend(timestamp: f64, bend: f32, confidence: f32) -> Pose3dFrame {
        let mut positions = [Vec3::new(0.0, 1.0, 0.0); 17];
        let set = |positions: &mut [Vec3; 17], joint: usize, value: Vec3| {
            positions[joint] = value;
        };
        let hip_left = Vec3::new(0.09, 0.95, 0.0);
        let hip_right = Vec3::new(-0.09, 0.95, 0.0);
        let shoulder_left = Vec3::new(0.18, 1.40, 0.0);
        let shoulder_right = Vec3::new(-0.18, 1.40, 0.0);
        set(&mut positions, coco::NOSE, Vec3::new(0.0, 1.65, 0.02));
        set(&mut positions, coco::LEFT_EYE, Vec3::new(0.04, 1.68, 0.02));
        set(
            &mut positions,
            coco::RIGHT_EYE,
            Vec3::new(-0.04, 1.68, 0.02),
        );
        set(&mut positions, coco::LEFT_EAR, Vec3::new(0.08, 1.67, 0.0));
        set(&mut positions, coco::RIGHT_EAR, Vec3::new(-0.08, 1.67, 0.0));
        set(&mut positions, coco::LEFT_SHOULDER, shoulder_left);
        set(&mut positions, coco::RIGHT_SHOULDER, shoulder_right);
        set(&mut positions, coco::LEFT_HIP, hip_left);
        set(&mut positions, coco::RIGHT_HIP, hip_right);
        let elbow_left = shoulder_left + Vec3::new(0.03, -0.29, 0.0);
        let elbow_right = shoulder_right + Vec3::new(-0.03, -0.29, 0.0);
        set(&mut positions, coco::LEFT_ELBOW, elbow_left);
        set(&mut positions, coco::RIGHT_ELBOW, elbow_right);
        let forearm = |elbow: Vec3, side: f32| {
            elbow + Vec3::new(side * 0.03, -0.26 * bend.cos(), 0.26 * bend.sin())
        };
        set(&mut positions, coco::LEFT_WRIST, forearm(elbow_left, 1.0));
        set(
            &mut positions,
            coco::RIGHT_WRIST,
            forearm(elbow_right, -1.0),
        );
        set(
            &mut positions,
            coco::LEFT_KNEE,
            hip_left + Vec3::new(0.01, -0.42, 0.0),
        );
        set(
            &mut positions,
            coco::RIGHT_KNEE,
            hip_right + Vec3::new(-0.01, -0.42, 0.0),
        );
        set(
            &mut positions,
            coco::LEFT_ANKLE,
            hip_left + Vec3::new(0.01, -0.84, 0.0),
        );
        set(
            &mut positions,
            coco::RIGHT_ANKLE,
            hip_right + Vec3::new(-0.01, -0.84, 0.0),
        );
        Pose3dFrame::from_coco17(timestamp, positions, [confidence; 17])
    }

    fn synthetic_curl_pose(index: usize, timestamp: f64, confidence: f32) -> Pose3dFrame {
        let fps = 30.0_f64;
        let time = index as f64 / fps;
        let cycle = 1.5_f64;
        let phase = (time / cycle * std::f64::consts::TAU).sin() as f32;
        let bend = 0.15 + 0.9 * (0.5 - 0.5 * phase);
        let _ = timestamp;
        synthetic_curl_pose_bend(timestamp, bend, confidence)
    }

    struct CollectionEstimator;

    impl FrameEstimator for CollectionEstimator {
        fn estimate(
            &mut self,
            frame: &ExtractedFrame,
        ) -> Result<Option<Pose3dFrame>, ExtractionError> {
            let time = frame.timestamp_sec;
            let in_set = (2.0..8.0).contains(&time) || (10.0..16.0).contains(&time);
            let bend = if in_set {
                let local = if time < 8.0 { time - 2.0 } else { time - 10.0 };
                let phase = (local / 3.0).fract() as f32;
                0.15 + 0.9 * (0.5 - 0.5 * (std::f32::consts::TAU * phase).cos())
            } else {
                0.15
            };
            Ok(Some(synthetic_curl_pose_bend(time, bend, 0.95)))
        }
    }

    fn mock_reader_for_duration(duration_sec: f64) -> Box<dyn RawVideoReader> {
        Box::new(MockVideoReader::uniform(30.0, duration_sec, 4, 4))
    }

    fn request_for(video: &Path, start: f32, end: f32) -> ExtractionRequest {
        let mut request = ExtractionRequest::new(video, start, end);
        request.motion.crop = Some(CropRange::Seconds {
            start_sec: 0.0,
            end_sec: end - start,
        });
        request
    }

    fn run_mock(
        mode: MockMode,
        frames_total: usize,
        request: ExtractionRequest,
    ) -> (Vec<ExtractionEvent>, ExtractionEvent) {
        let task = ExtractionTask::spawn_with_factories(
            request,
            |_path| Ok(mock_reader_for_duration(10.0)),
            move |req| {
                let spec = ExtractSpec {
                    start_sec: f64::from(req.start_sec),
                    end_sec: f64::from(req.end_sec),
                    fps: f64::from(req.target_fps),
                };
                let total = spec.frame_count();
                Ok(Box::new(SyntheticEstimator {
                    mode,
                    total: total.max(frames_total),
                }) as Box<dyn FrameEstimator>)
            },
        );
        let mut events = Vec::new();
        let mut terminal = None;
        while let Ok(event) = task.recv() {
            if event.is_terminal() {
                terminal = Some(event.clone());
                events.push(event);
                break;
            }
            events.push(event);
        }
        task.join();
        let terminal = terminal.unwrap_or_else(|| {
            ExtractionEvent::Failed(ExtractionError::WorkerPanicked(
                "no terminal event".to_string(),
            ))
        });
        (events, terminal)
    }

    #[test]
    fn mock_pipeline_reports_stages_and_produces_validated_clip() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("fake.mp4");
        std::fs::write(&video, b"not read by mock").unwrap();
        let request = request_for(&video, 1.0, 4.0);
        let (events, terminal) = run_mock(MockMode::Good, 0, request);
        let stages: Vec<ExtractionStage> = events
            .iter()
            .filter_map(|event| match event {
                ExtractionEvent::Progress(progress) => Some(progress.stage),
                _ => None,
            })
            .collect();
        assert!(stages.contains(&ExtractionStage::Preparing));
        assert!(stages.contains(&ExtractionStage::Decoding));
        assert!(stages.contains(&ExtractionStage::PoseInference));
        assert!(stages.contains(&ExtractionStage::Solving));
        for stage in &stages {
            assert!(!stage.label_zh().is_empty());
        }
        let ExtractionEvent::Completed(output) = terminal else {
            panic!("expected completed, got {terminal:?}");
        };
        output.clip.validate().expect("valid clip");
        assert_eq!(output.stats.source_start_sec, 1.0);
        assert_eq!(output.stats.source_end_sec, 4.0);
        assert!(output.stats.extracted_frames >= 80);
        assert!(output.stats.pose_frames >= 80);
        assert!(output.stats.average_confidence > 0.9);
        assert!(output.stats.cycle_seconds > 0.5);
        assert!(output.stats.keyframe_count >= 8);
        assert!(output.stats.loop_seam_angle_degrees < 3.0);
        assert!(output.stats.clamped_elbows == 0);
        assert!(output.stats.max_hip_drop >= 0.0 && output.stats.max_hip_drop < 2.0);
        assert!(!output.stats.primary_joint.is_empty());
    }

    #[test]
    fn mock_no_body_low_confidence_and_occlusion_have_chinese_diagnostics() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("fake.mp4");

        let (_, terminal) = run_mock(MockMode::NoBody, 0, request_for(&video, 0.0, 1.0));
        match terminal {
            ExtractionEvent::Failed(error) => {
                assert_eq!(error.code(), "EXTRACT_NO_PERSON");
                let message = error.message_zh();
                assert!(message.contains("未检测到完整人体"), "{message}");
            }
            other => panic!("expected no-body error, got {other:?}"),
        }

        let (_, terminal) = run_mock(MockMode::LowConfidence, 0, request_for(&video, 0.0, 2.0));
        match terminal {
            ExtractionEvent::Failed(error) => {
                assert!(error.code().starts_with("MOTION_"));
                let message = error.message_zh();
                assert!(message.contains("覆盖率过低"), "{message}");
            }
            other => panic!("expected low-confidence motion error, got {other:?}"),
        }

        let (_, terminal) = run_mock(MockMode::SevereOcclusion, 0, request_for(&video, 0.0, 3.0));
        match terminal {
            ExtractionEvent::Failed(error) => {
                let message = error.message_zh();
                assert!(
                    message.contains("遮挡") || message.contains("低置信度"),
                    "{message}"
                );
            }
            other => panic!("expected occlusion error, got {other:?}"),
        }
    }

    #[test]
    fn cancellation_stops_immediately_and_emits_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("fake.mp4");
        // Large range: cancellation must happen long before all frames finish.
        let mut request = ExtractionRequest::new(&video, 0.0, 20.0);
        request.motion.crop = Some(CropRange::Seconds {
            start_sec: 0.0,
            end_sec: 20.0,
        });
        let task = ExtractionTask::spawn_with_factories(
            request,
            |_path| Ok(mock_reader_for_duration(30.0)),
            |_req| {
                Ok(Box::new(SyntheticEstimator {
                    mode: MockMode::Good,
                    total: 100_000,
                }) as Box<dyn FrameEstimator>)
            },
        );
        // Wait until the first inference progress event proves the pipeline is running.
        let started = Instant::now();
        loop {
            match task.recv().unwrap() {
                ExtractionEvent::Progress(progress)
                    if progress.stage == ExtractionStage::PoseInference =>
                {
                    break;
                }
                ExtractionEvent::Failed(error) => panic!("unexpected failure: {error}"),
                _ => {}
            }
        }
        task.cancel();
        let terminal = loop {
            let event = task.recv().expect("worker sends terminal event");
            if event.is_terminal() {
                break event;
            }
        };
        assert!(matches!(terminal, ExtractionEvent::Cancelled));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "cancellation took too long"
        );
        task.join();
    }

    #[test]
    fn missing_and_corrupt_model_and_corrupt_video_have_chinese_errors() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("broken.mp4");
        std::fs::write(&video, b"definitely not a video").unwrap();

        let missing_model = dir.path().join("no-model-here");
        let request = ExtractionRequest::new(&video, 0.0, 2.0).with_model_dir(&missing_model);
        let event = extract_blocking(request);
        match event {
            ExtractionEvent::Failed(error) => {
                assert!(
                    error.message_zh().contains("模型") || error.message_zh().contains("文件夹")
                );
                assert!(error.guidance_zh().contains("RAIDEN_POSE3D_DIR"));
            }
            other => panic!("expected missing-model error, got {other:?}"),
        }

        // Fake model large enough to pass size validation but not a valid ONNX graph.
        let corrupt_dir = dir.path().join("corrupt-model");
        std::fs::create_dir(&corrupt_dir).unwrap();
        std::fs::write(
            corrupt_dir.join(crate::model::POSE_MODEL_FILE),
            vec![0u8; (crate::model::MIN_POSE_MODEL_BYTES + 16) as usize],
        )
        .unwrap();
        let request = ExtractionRequest::new(&video, 0.0, 2.0).with_model_dir(&corrupt_dir);
        let event = extract_blocking(request);
        match event {
            ExtractionEvent::Failed(error) => {
                assert_eq!(error.code(), "EXTRACT_MODEL_LOAD");
                let message = error.message_zh();
                assert!(
                    message.contains("3D 姿态模型") && message.contains("损坏"),
                    "{message}"
                );
            }
            other => panic!("expected corrupt-model error, got {other:?}"),
        }
    }

    #[test]
    fn corrupted_video_reports_chinese_error_through_reader() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("data.bin");
        std::fs::write(&video, b"\x00\x01corrupt").unwrap();
        let request = ExtractionRequest::new(&video, 0.0, 2.0);
        let task = ExtractionTask::spawn_with_factories(
            request,
            |path| {
                Err(ExtractionError::VideoUnsupportedFormat {
                    detail: format!("无法解码 {}", path.file_name().unwrap().to_string_lossy()),
                })
            },
            |_req| {
                Ok(Box::new(SyntheticEstimator {
                    mode: MockMode::Good,
                    total: 1000,
                }) as Box<dyn FrameEstimator>)
            },
        );
        let event = task.wait();
        match event {
            ExtractionEvent::Failed(error) => {
                let message = error.message_zh();
                assert!(
                    message.contains("无法解码") && message.contains("H.264"),
                    "{message}"
                );
            }
            other => panic!("expected unsupported-format error, got {other:?}"),
        }
    }

    #[test]
    fn throughput_fps_and_eta_are_computed_from_processed_frames() {
        let estimate = compute_throughput(100, 300, Duration::from_secs_f32(2.0));
        assert!((estimate.fps - 50.0).abs() < 1e-3, "fps={}", estimate.fps);
        assert!(
            (estimate.eta_seconds.expect("eta") - 4.0).abs() < 1e-3,
            "eta={:?}",
            estimate.eta_seconds
        );
        let done = compute_throughput(300, 300, Duration::from_secs(6));
        assert_eq!(done.eta_seconds, Some(0.0));
        let zero = compute_throughput(0, 300, Duration::from_secs(1));
        assert_eq!(zero, ThroughputEstimate::default());
        assert_eq!(zero.fps, 0.0);
        assert_eq!(zero.eta_seconds, None);
    }

    struct CountingReader {
        inner: Box<dyn RawVideoReader>,
        reads: Arc<AtomicUsize>,
    }

    impl RawVideoReader for CountingReader {
        fn metadata(&self) -> VideoMetadata {
            self.inner.metadata()
        }

        fn seek(&mut self, time_sec: f64) -> Result<(), ExtractionError> {
            self.inner.seek(time_sec)
        }

        fn read_frame(&mut self) -> Result<Option<RawFrame>, ExtractionError> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            self.inner.read_frame()
        }
    }

    struct TimedEstimator {
        status: AccelerationStatus,
        delay: Duration,
        dropped: Arc<AtomicBool>,
    }

    impl Drop for TimedEstimator {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    impl FrameEstimator for TimedEstimator {
        fn estimate(
            &mut self,
            frame: &ExtractedFrame,
        ) -> Result<Option<Pose3dFrame>, ExtractionError> {
            std::thread::sleep(self.delay);
            Ok(Some(synthetic_curl_pose(
                frame.index,
                frame.timestamp_sec,
                0.95,
            )))
        }

        fn acceleration_status(&self) -> AccelerationStatus {
            self.status.clone()
        }
    }

    fn gpu_status() -> AccelerationStatus {
        build_acceleration_status(
            AccelerationBackend::DirectMl,
            ExecutionProviderPreference::Auto,
            None,
            &[],
        )
    }

    #[test]
    fn bounded_pipeline_applies_backpressure_and_reports_gpu_throughput() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("fake.mp4");
        std::fs::write(&video, b"not read by mock").unwrap();
        let mut request = ExtractionRequest::new(&video, 0.0, 10.0);
        request.motion.crop = Some(CropRange::Seconds {
            start_sec: 0.0,
            end_sec: 10.0,
        });
        let reads = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicBool::new(false));
        let reads_for_reader = Arc::clone(&reads);
        let dropped_for_estimator = Arc::clone(&dropped);
        let task = ExtractionTask::spawn_with_factories(
            request,
            move |_path| {
                Ok(Box::new(CountingReader {
                    inner: Box::new(mock_reader_for_duration(30.0)),
                    reads: reads_for_reader,
                }) as Box<dyn RawVideoReader>)
            },
            move |_req| {
                Ok(Box::new(TimedEstimator {
                    status: gpu_status(),
                    delay: Duration::from_millis(25),
                    dropped: dropped_for_estimator,
                }) as Box<dyn FrameEstimator>)
            },
        );
        let mut first_gpu_progress = None;
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(400) {
            match task.try_recv() {
                Ok(ExtractionEvent::Progress(progress))
                    if progress.stage == ExtractionStage::PoseInference =>
                {
                    if first_gpu_progress.is_none() {
                        first_gpu_progress = Some(progress);
                    }
                }
                Ok(ExtractionEvent::Failed(error)) => panic!("unexpected failure: {error}"),
                Ok(_) => {}
                Err(_) => {}
            }
            if first_gpu_progress.is_some() && reads.load(Ordering::SeqCst) >= 8 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let decoded = reads.load(Ordering::SeqCst);
        assert!(
            (1..=64).contains(&decoded),
            "decoder must be blocked by the bounded queue, decoded {decoded} of 300 frames"
        );
        let progress = first_gpu_progress.expect("pose inference progress event");
        assert_eq!(progress.acceleration.backend, AccelerationBackend::DirectMl);
        assert_eq!(progress.acceleration.badge_zh(), "GPU · DirectML");
        assert!(progress.acceleration.message_zh.contains("GPU 加速"));
        assert!(progress.throughput.fps > 0.0);
        assert!(progress.throughput.eta_seconds.is_some());
        task.cancel();
        let terminal = loop {
            let event = task.recv().expect("terminal event");
            if event.is_terminal() {
                break event;
            }
        };
        assert!(matches!(terminal, ExtractionEvent::Cancelled));
        assert!(
            dropped.load(Ordering::SeqCst),
            "estimator must be dropped before cancellation is reported"
        );
        task.join();
    }

    #[test]
    fn cancellation_mid_inference_returns_within_budget_and_drops_estimator() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("fake.mp4");
        std::fs::write(&video, b"not read by mock").unwrap();
        let mut request = ExtractionRequest::new(&video, 0.0, 20.0);
        request.motion.crop = Some(CropRange::Seconds {
            start_sec: 0.0,
            end_sec: 20.0,
        });
        let dropped = Arc::new(AtomicBool::new(false));
        let dropped_for_estimator = Arc::clone(&dropped);
        let task = ExtractionTask::spawn_with_factories(
            request,
            |_path| Ok(Box::new(mock_reader_for_duration(30.0)) as Box<dyn RawVideoReader>),
            move |_req| {
                Ok(Box::new(TimedEstimator {
                    status: AccelerationStatus::cpu_for_tests(),
                    delay: Duration::from_millis(20),
                    dropped: dropped_for_estimator,
                }) as Box<dyn FrameEstimator>)
            },
        );
        loop {
            match task.recv().unwrap() {
                ExtractionEvent::Progress(progress)
                    if progress.stage == ExtractionStage::PoseInference =>
                {
                    break;
                }
                ExtractionEvent::Failed(error) => panic!("unexpected failure: {error}"),
                _ => {}
            }
        }
        let requested_at = Instant::now();
        task.cancel();
        let terminal = loop {
            let event = task.recv().expect("terminal event");
            if event.is_terminal() {
                break event;
            }
        };
        let latency = requested_at.elapsed();
        assert!(matches!(terminal, ExtractionEvent::Cancelled));
        assert!(
            latency < Duration::from_millis(500),
            "cancellation latency {latency:?} exceeded 500 ms"
        );
        assert!(
            dropped.load(Ordering::SeqCst),
            "estimator (and its ONNX session) must be dropped before Cancelled"
        );
        task.join();
    }

    #[test]
    fn collection_mode_dedups_repeated_sets_and_returns_scored_representative_reps() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("collection.mp4");
        std::fs::write(&video, b"not read by mock").unwrap();
        let request =
            ExtractionRequest::new(&video, 0.0, 18.0).with_mode(ExtractionMode::Collection);
        let task = ExtractionTask::spawn_with_factories(
            request,
            |_path| Ok(Box::new(mock_reader_for_duration(18.0)) as Box<dyn RawVideoReader>),
            |_req| Ok(Box::new(CollectionEstimator) as Box<dyn FrameEstimator>),
        );
        let mut stages = Vec::new();
        let terminal = loop {
            let event = task.recv().expect("worker event");
            if let ExtractionEvent::Progress(progress) = &event {
                stages.push(progress.stage);
            }
            if event.is_terminal() {
                break event;
            }
        };
        task.join();
        assert!(stages.contains(&ExtractionStage::PoseInference));
        assert!(stages.contains(&ExtractionStage::Solving));
        let ExtractionEvent::CollectionCompleted(output) = terminal else {
            panic!("expected collection completion, got {terminal:?}");
        };
        assert_eq!(output.stats.candidate_segments_before_dedup, 2);
        assert_eq!(output.stats.unique_action_count, 1);
        assert_eq!(output.collection.clusters.len(), 1);
        let cluster = &output.collection.clusters[0];
        assert_eq!(cluster.occurrences.len(), 2);
        assert!(cluster.total_reps_estimate >= 2);
        assert!(!cluster.best_reps.is_empty());
        assert!(output.stats.active_seconds > 4.0);
        assert!(output.stats.filtered_rest_seconds > 2.0);
        for rep in &cluster.best_reps {
            rep.clip.validate().expect("valid representative clip");
            assert!(rep.quality.quality.is_finite());
            assert!((0.0..=1.0).contains(&rep.quality.quality));
            assert!(rep.quality.seam_angle_degrees.is_finite());
        }
    }
}

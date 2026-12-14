//! Background capture + inference pipeline.
//!
//! Two worker threads keep the Bevy main thread free:
//!
//! 1. **capture** pulls frames from `CameraSource` and publishes the newest
//!    frame to a one-element [`LatestSlot`]. If inference falls behind, the old
//!    frame is dropped instead of queueing.
//! 2. **inference** takes the newest frame, runs the ONNX model, updates the
//!    station self-check with the frame's timestamp and publishes the newest
//!    observation.
//!
//! The main thread only reads the latest preview/observation; it never waits on
//! a camera or the model.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use raiden_pose::camera::{CameraError, CameraSource, VideoFrame};
use raiden_pose::station::{StationCheck, StationSnapshot};
use raiden_pose::{LatestSlot, Pose};

use crate::pose::camera_windows;
use crate::pose::engine::{PoseEngine, default_model_path, has_required_body};

/// A downscaled RGBA preview ready for a Bevy `Image`.
#[derive(Debug, Clone)]
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// One processed frame.
#[derive(Debug, Clone)]
pub struct Observation {
    pub timestamp: Duration,
    pub pose: Option<Pose>,
    pub station: StationSnapshot,
    pub inference_fps: f32,
    pub latency_ms: f32,
}

/// Camera lifecycle, independent from model loading.
#[derive(Debug, Clone, PartialEq)]
pub enum CameraState {
    Starting,
    Running { label: String },
    Failed(CameraError),
    Stopped,
}

/// Offline model lifecycle.
#[derive(Debug, Clone, PartialEq)]
pub enum ModelState {
    Loading,
    Ready,
    Failed(String),
    Stopped,
}

/// Shared status snapshot for the UI.
#[derive(Debug, Clone, PartialEq)]
pub struct PipelineStatus {
    pub camera: CameraState,
    pub model: ModelState,
    pub capture_fps: f32,
    pub inference_fps: f32,
    /// Width of the newest captured frame (0 before the first frame).
    pub capture_width: u32,
    /// Height of the newest captured frame (0 before the first frame).
    pub capture_height: u32,
    pub last_error: Option<String>,
}

impl Default for PipelineStatus {
    fn default() -> Self {
        Self {
            camera: CameraState::Starting,
            model: ModelState::Loading,
            capture_fps: 0.0,
            inference_fps: 0.0,
            capture_width: 0,
            capture_height: 0,
            last_error: None,
        }
    }
}

impl PipelineStatus {
    pub fn can_analyse(&self) -> bool {
        matches!(self.camera, CameraState::Running { .. })
            && matches!(self.model, ModelState::Ready)
    }
}

struct Shared {
    stop: AtomicBool,
    /// Mirror the preview and the published keypoints left-to-right.
    mirror: AtomicBool,
    /// Ask the inference thread to forget the accumulated 1.5-second hold.
    reset_station: AtomicBool,
    preview: LatestSlot<Arc<PreviewFrame>>,
    frame: LatestSlot<VideoFrame>,
    observation: LatestSlot<Observation>,
    status: Mutex<PipelineStatus>,
}

impl Shared {
    fn new(mirror: bool) -> Self {
        Self {
            stop: AtomicBool::new(false),
            mirror: AtomicBool::new(mirror),
            reset_station: AtomicBool::new(false),
            preview: LatestSlot::new(),
            frame: LatestSlot::new(),
            observation: LatestSlot::new(),
            status: Mutex::new(PipelineStatus::default()),
        }
    }

    fn status(&self) -> PipelineStatus {
        self.status
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    fn update_status(&self, change: impl FnOnce(&mut PipelineStatus)) {
        let mut status = self
            .status
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        change(&mut status);
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// Owns the worker threads for one visit to the station self-check.
#[derive(Resource)]
pub struct PoseRuntime {
    shared: Option<Arc<Shared>>,
    threads: Vec<JoinHandle<()>>,
    preview: Option<Arc<PreviewFrame>>,
    observation: Option<Observation>,
    status: PipelineStatus,
    /// The last camera state observed while workers were alive. Kept so the
    /// home header can still say whether the camera worked after the pipeline
    /// is released.
    last_camera: Option<CameraState>,
    mirror: bool,
    /// Persisted camera chosen in the settings centre; `None` = system default.
    device: Option<String>,
    /// Settings-page previews only capture frames; they do not load the model.
    preview_only: bool,
}

impl Default for PoseRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl PoseRuntime {
    pub fn new() -> Self {
        Self {
            shared: None,
            threads: Vec::new(),
            preview: None,
            observation: None,
            // Until a screen actually opens the pipeline, the home header must
            // report「待机」instead of claiming the camera is still starting.
            status: PipelineStatus {
                camera: CameraState::Stopped,
                model: ModelState::Stopped,
                capture_fps: 0.0,
                inference_fps: 0.0,
                capture_width: 0,
                capture_height: 0,
                last_error: None,
            },
            last_camera: None,
            mirror: true,
            device: None,
            preview_only: false,
        }
    }

    /// Sets the persisted camera used by the next capture start. A running
    /// pipeline must be restarted (or [`Self::start_preview_only`] called) to
    /// switch device; mirroring can change live.
    pub fn set_device(&mut self, device: Option<String>) {
        self.device = device.filter(|id| !id.trim().is_empty());
    }

    /// The camera persisted for this runtime.
    pub fn device(&self) -> Option<&str> {
        self.device.as_deref()
    }

    /// Sets left-right mirroring for the preview and published keypoints.
    /// Takes effect immediately on a running pipeline and is kept for the next
    /// [`Self::start`].
    pub fn set_mirror(&mut self, mirror: bool) {
        self.mirror = mirror;
        if let Some(shared) = &self.shared {
            shared.mirror.store(mirror, Ordering::Relaxed);
        }
    }

    /// Whether the preview is mirrored left-to-right.
    pub fn is_mirrored(&self) -> bool {
        self.mirror
    }

    /// Forgets the accumulated 1.5-second station hold. Used when the user
    /// cancels the countdown: the next unlock must hold the full duration
    /// again even when the body never left the frame.
    pub fn reset_station(&mut self) {
        if let Some(shared) = &self.shared {
            shared.reset_station.store(true, Ordering::Release);
        }
        // Drop the local snapshot so the caller cannot see the previous
        // "Ready" for one more frame and immediately restart the countdown.
        self.observation = None;
    }

    /// Starts capture + inference. Safe to call again after [`Self::stop`].
    pub fn start(&mut self) {
        self.start_inner(false);
    }

    /// Starts capture only, for the settings-page live preview (#36). The ONNX
    /// model is not loaded and no pose analysis runs.
    pub fn start_preview_only(&mut self) {
        self.start_inner(true);
    }

    fn start_inner(&mut self, preview_only: bool) {
        self.stop();
        self.preview_only = preview_only;
        let shared = Arc::new(Shared::new(self.mirror));
        if preview_only {
            shared.update_status(|status| status.model = ModelState::Stopped);
        }
        let device = self.device.clone();
        let capture_shared = Arc::clone(&shared);
        let capture = thread::Builder::new()
            .name("raiden-camera".to_string())
            .spawn(move || capture_loop(capture_shared, device))
            .ok();
        let inference = if preview_only {
            None
        } else {
            let inference_shared = Arc::clone(&shared);
            thread::Builder::new()
                .name("raiden-pose".to_string())
                .spawn(move || inference_loop(inference_shared))
                .ok()
        };
        if capture.is_none() || (!preview_only && inference.is_none()) {
            shared.stop.store(true, Ordering::Relaxed);
            warn!("无法启动摄像头或姿态线程");
        }
        self.threads = capture.into_iter().chain(inference).collect();
        self.preview = None;
        self.observation = None;
        self.status = shared.status();
        self.shared = Some(shared);
    }

    /// Whether the running pipeline is the settings-page capture-only preview.
    pub fn is_preview_only(&self) -> bool {
        self.preview_only
    }

    pub fn is_running(&self) -> bool {
        self.shared.is_some()
    }

    /// Starts workers only when they are not already running. Used when moving
    /// from the station self-check into the live workout.
    pub fn start_if_stopped(&mut self) {
        if !self.is_running() {
            self.start();
        }
    }

    /// Stops the workers and joins them. Called when leaving the screen so the
    /// camera is released promptly for the next visit.
    pub fn stop(&mut self) {
        if let Some(shared) = self.shared.take() {
            shared.stop.store(true, Ordering::Relaxed);
        }
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
        self.preview = None;
        self.observation = None;
        if !matches!(self.status.camera, CameraState::Stopped) {
            self.last_camera = Some(self.status.camera.clone());
        }
        self.preview_only = false;
        self.status = PipelineStatus {
            camera: CameraState::Stopped,
            model: ModelState::Stopped,
            capture_fps: 0.0,
            inference_fps: 0.0,
            capture_width: 0,
            capture_height: 0,
            last_error: None,
        };
    }

    /// Pulls the newest preview, observation and status. Called once per frame
    /// from the render thread.
    pub fn poll(&mut self) {
        let Some(shared) = &self.shared else {
            return;
        };
        if let Some(preview) = shared.preview.take() {
            self.preview = Some(preview);
        }
        if let Some(observation) = shared.observation.take() {
            self.observation = Some(observation);
        }
        self.status = shared.status();
        if matches!(
            self.status.camera,
            CameraState::Running { .. } | CameraState::Failed(_)
        ) {
            self.last_camera = Some(self.status.camera.clone());
        }
    }

    pub fn preview(&self) -> Option<&Arc<PreviewFrame>> {
        self.preview.as_ref()
    }

    pub fn observation(&self) -> Option<&Observation> {
        self.observation.as_ref()
    }

    pub fn status(&self) -> &PipelineStatus {
        &self.status
    }

    /// Camera state for the home header: live while workers run, otherwise the
    /// last state observed before the pipeline was released.
    pub fn header_camera_status(&self) -> CameraState {
        if self.is_running() {
            self.status.camera.clone()
        } else {
            self.last_camera.clone().unwrap_or(CameraState::Stopped)
        }
    }

    /// The unlock contract consumed by the UI button.
    pub fn is_unlocked(&self) -> bool {
        self.status.can_analyse()
            && self
                .observation
                .as_ref()
                .is_some_and(|observation| observation.station.is_ready())
    }

    pub fn station(&self) -> Option<&StationSnapshot> {
        self.observation
            .as_ref()
            .map(|observation| &observation.station)
    }
}

impl Drop for PoseRuntime {
    fn drop(&mut self) {
        self.stop();
    }
}

fn capture_loop(shared: Arc<Shared>, device: Option<String>) {
    let mut source: Box<dyn CameraSource> =
        match camera_windows::from_environment_with_device(device.as_deref()) {
            Ok(source) => source,
            Err(error) => {
                warn!(
                    "摄像头不可用：{}（{}）",
                    error.message_zh(),
                    error.guidance_zh()
                );
                shared.update_status(|status| status.camera = CameraState::Failed(error));
                return;
            }
        };

    let label = source.label();
    info!("采集线程已启动：{label}");
    shared.update_status(|status| {
        status.camera = CameraState::Running {
            label: label.clone(),
        }
    });

    let mut meter = RateMeter::default();
    loop {
        if shared.stopping() {
            break;
        }
        match source.next_frame() {
            Ok(frame) => {
                let mirror = shared.mirror.load(Ordering::Relaxed);
                shared
                    .preview
                    .publish(Arc::new(make_preview(&frame, 640, 480, mirror)));
                let (width, height) = (frame.width, frame.height);
                shared.frame.publish(frame);
                let fps = meter.tick();
                shared.update_status(|status| {
                    // Resolution is part of the #36 camera diagnostics; the
                    // capture FPS still comes from the #24 rate meter.
                    if status.capture_width != width || status.capture_height != height {
                        status.capture_width = width;
                        status.capture_height = height;
                    }
                    if let Some(fps) = fps {
                        status.capture_fps = fps;
                    }
                });
            }
            Err(CameraError::EndOfStream) => {
                shared.update_status(|status| {
                    status.camera = CameraState::Failed(CameraError::EndOfStream);
                });
                break;
            }
            Err(error) => {
                warn!(
                    "摄像头采集中断：{}（{}）",
                    error.message_zh(),
                    error.guidance_zh()
                );
                shared.update_status(|status| status.camera = CameraState::Failed(error));
                break;
            }
        }
    }

    shared.update_status(|status| {
        if !matches!(status.camera, CameraState::Failed(_)) {
            status.camera = CameraState::Stopped;
        }
    });
    info!("采集线程已退出");
}

fn inference_loop(shared: Arc<Shared>) {
    let Some(path) = default_model_path() else {
        let reason = "未找到内置姿态模型 assets/pose/rtmpose-s_body7_256x192.onnx".to_string();
        warn!("{reason}");
        shared.update_status(|status| status.model = ModelState::Failed(reason));
        return;
    };
    let mut engine = match PoseEngine::load(&path) {
        Ok(engine) => engine,
        Err(reason) => {
            warn!("姿态模型不可用：{reason}");
            shared.update_status(|status| status.model = ModelState::Failed(reason));
            return;
        }
    };
    let info = format!("离线姿态模型已就绪：{}", path.display());
    info!("{info}");
    shared.update_status(|status| status.model = ModelState::Ready);

    let mut check = StationCheck::default();
    check.reset();
    let mut meter = RateMeter::default();
    let mut last_error_log = Instant::now() - Duration::from_secs(10);

    loop {
        if shared.stopping() {
            break;
        }
        if shared.reset_station.swap(false, Ordering::Acquire) {
            check.reset();
        }
        let Some(frame) = shared.frame.take() else {
            thread::sleep(Duration::from_millis(2));
            continue;
        };
        let started = Instant::now();
        let pose = match engine.estimate(&frame.rgb, frame.width, frame.height) {
            Ok(pose) => {
                // A model always returns 17 keypoints. Treat a frame with no
                // required body point as "no person" so the UI can show the
                // framing guidance instead of listing eight missing joints.
                if has_required_body(&pose, 0.10) {
                    Some(pose)
                } else {
                    None
                }
            }
            Err(reason) => {
                if last_error_log.elapsed() >= Duration::from_secs(2) {
                    warn!("姿态推理失败（本帧丢弃）：{reason}");
                    last_error_log = Instant::now();
                }
                shared.update_status(|status| status.last_error = Some(reason));
                None
            }
        };
        let station = check.update(frame.timestamp, pose.as_ref());
        let latency_ms = started.elapsed().as_secs_f32() * 1_000.0;
        let inference_fps = meter.tick().unwrap_or_else(|| {
            shared
                .status
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .inference_fps
        });
        shared.update_status(|status| status.inference_fps = inference_fps);

        // The station check always sees the raw camera coordinates; the UI
        // gets the mirrored pose so the keypoints line up with the mirrored
        // preview.
        let pose = if shared.mirror.load(Ordering::Relaxed) {
            pose.as_ref().map(mirrored_pose)
        } else {
            pose
        };
        shared.observation.publish(Observation {
            timestamp: frame.timestamp,
            pose,
            station,
            inference_fps,
            latency_ms,
        });
    }

    shared.update_status(|status| status.model = ModelState::Stopped);
    info!("姿态推理线程已退出");
}

/// Converts RGB to RGBA and scales down to fit `max_width × max_height` with a
/// nearest-neighbour sample. Preview quality is cosmetic; inference always uses
/// the full-resolution frame.
fn make_preview(frame: &VideoFrame, max_width: u32, max_height: u32, mirror: bool) -> PreviewFrame {
    let (width, height) = fit(frame.width, frame.height, max_width, max_height);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let source_y = (y as u64 * frame.height as u64 / height.max(1) as u64) as usize;
        for x in 0..width {
            // Mirroring happens here so the whole preview is flipped in the
            // same sample pass, without a second copy per frame.
            let display_x = if mirror { width - 1 - x } else { x };
            let source_x = (display_x as u64 * frame.width as u64 / width.max(1) as u64) as usize;
            let index = (source_y * frame.width as usize + source_x) * 3;
            if index + 2 < frame.rgb.len() {
                rgba.extend_from_slice(&[
                    frame.rgb[index],
                    frame.rgb[index + 1],
                    frame.rgb[index + 2],
                    255,
                ]);
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
    PreviewFrame {
        width,
        height,
        rgba,
    }
}

/// Mirrors a pose horizontally (`x → 1 - x`). Missing keypoints keep their
/// out-of-frame coordinates, so they stay invisible.
fn mirrored_pose(pose: &Pose) -> Pose {
    let mut keypoints = *pose.keypoints();
    for keypoint in &mut keypoints {
        if (0.0..=1.0).contains(&keypoint.x) {
            keypoint.x = 1.0 - keypoint.x;
        }
    }
    Pose::new(keypoints)
}

fn fit(width: u32, height: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (1, 1);
    }
    let scale = (max_width as f32 / width as f32).min(max_height as f32 / height as f32);
    if scale >= 1.0 {
        return (width, height);
    }
    (
        ((width as f32 * scale).round() as u32).max(1),
        ((height as f32 * scale).round() as u32).max(1),
    )
}

/// Smoothed per-second rate. Returns a new estimate twice a second.
#[derive(Default)]
struct RateMeter {
    frames: u32,
    window_started: Option<Instant>,
    average: f32,
}

impl RateMeter {
    fn tick(&mut self) -> Option<f32> {
        let now = Instant::now();
        let started = *self.window_started.get_or_insert(now);
        self.frames += 1;
        let elapsed = now.duration_since(started).as_secs_f32();
        if elapsed < 0.5 {
            return None;
        }
        let instantaneous = self.frames as f32 / elapsed;
        self.average = if self.average <= f32::EPSILON {
            instantaneous
        } else {
            self.average + (instantaneous - self.average) * 0.4
        };
        self.frames = 0;
        self.window_started = Some(now);
        Some(self.average)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_scales_and_keeps_aspect_ratio() {
        let frame = VideoFrame::new(Duration::ZERO, 1920, 1080, vec![7; 1920 * 1080 * 3]);
        let preview = make_preview(&frame, 640, 480, false);
        assert_eq!(preview.width, 640);
        assert_eq!(preview.height, 360);
        assert_eq!(preview.rgba.len(), 640 * 360 * 4);
        assert_eq!(&preview.rgba[0..4], &[7, 7, 7, 255]);
    }

    #[test]
    fn mirroring_flips_the_preview_left_to_right() {
        let mut rgb = vec![0u8; 2 * 2 * 3];
        // Left pixel red, right pixel blue (the second row stays black).
        rgb[0..3].copy_from_slice(&[255, 0, 0]);
        rgb[3..6].copy_from_slice(&[0, 0, 255]);
        let frame = VideoFrame::new(Duration::ZERO, 2, 2, rgb);

        let plain = make_preview(&frame, 2, 2, false);
        assert_eq!(&plain.rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&plain.rgba[4..8], &[0, 0, 255, 255]);

        let mirrored = make_preview(&frame, 2, 2, true);
        assert_eq!(&mirrored.rgba[0..4], &[0, 0, 255, 255]);
        assert_eq!(&mirrored.rgba[4..8], &[255, 0, 0, 255]);
    }

    #[test]
    fn mirrored_pose_flips_keypoints_and_keeps_missing_points_missing() {
        let mut keypoints = [raiden_pose::Keypoint::missing(); 17];
        keypoints[raiden_pose::KeypointKind::LeftShoulder.coco_index()] =
            raiden_pose::Keypoint::new(0.2, 0.3, 0.9);
        let pose = Pose::new(keypoints);
        let mirrored = mirrored_pose(&pose);
        assert!((mirrored.get(raiden_pose::KeypointKind::LeftShoulder).x - 0.8).abs() < 1e-6);
        assert_eq!(
            mirrored.get(raiden_pose::KeypointKind::RightShoulder),
            raiden_pose::Keypoint::missing()
        );
    }

    #[test]
    fn fit_never_upscales() {
        assert_eq!(fit(320, 240, 640, 480), (320, 240));
        assert_eq!(fit(1280, 720, 640, 480), (640, 360));
    }

    #[test]
    fn a_fresh_runtime_reports_an_idle_camera_in_the_home_header() {
        let runtime = PoseRuntime::new();
        assert_eq!(runtime.header_camera_status(), CameraState::Stopped);
        assert!(!runtime.is_running());
    }
}

//! Offline ONNX Runtime pose inference.
//!
//! The bundled model is RTMPose-s (COCO-17, 256×192, Apache-2.0). This module
//! owns the only ONNX Runtime session in the application. It runs on the
//! inference worker thread; the Bevy render thread never calls into it.
//!
//! Verified against `ort 2.0.0-rc.15` (2026-12-07): `ort::init().build()`,
//! `Session::builder(&environment)`, `Tensor::from_array((shape, data))`,
//! `session.run(ort::inputs![...])` and
//! `Value::try_extract_tensor::<f32>() -> (&Shape, &[f32])`.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use ort::session::Session;
use ort::value::Tensor;
use raiden_pose::{Pose, decode_simcc, unletterbox};

/// Bundled model relative to the repository/install root.
pub const MODEL_RELATIVE_PATH: &str = "assets/pose/rtmpose-s_body7_256x192.onnx";
pub const MODEL_INPUT_WIDTH: usize = 192;
pub const MODEL_INPUT_HEIGHT: usize = 256;

/// BGR means used by MMPose's RTMPose preprocessing.
const MEAN_BGR: [f32; 3] = [123.675, 116.28, 103.53];
const STD_BGR: [f32; 3] = [58.395, 57.12, 57.375];

/// Finds the bundled model without assuming a working directory. The
/// `RAIDEN_POSE_MODEL` environment variable wins, matching the voice model's
/// replacement path.
pub fn default_model_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RAIDEN_POSE_MODEL") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let mut candidates = Vec::new();
    candidates.push(PathBuf::from(MODEL_RELATIVE_PATH));
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        candidates.push(directory.join(MODEL_RELATIVE_PATH));
        candidates.push(directory.join("pose").join("rtmpose-s_body7_256x192.onnx"));
        if let Some(parent) = directory.parent() {
            candidates.push(parent.join(MODEL_RELATIVE_PATH));
            candidates.push(parent.join("pose").join("rtmpose-s_body7_256x192.onnx"));
        }
    }
    candidates.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(MODEL_RELATIVE_PATH),
    );
    candidates.into_iter().find(|path| path.is_file())
}

/// Finds `onnxruntime.dll`. `load-dynamic` keeps our ONNX Runtime separate from
/// sherpa-onnx's vendored copy, which would otherwise duplicate runtime
/// symbols in the same process. `ort`'s build script copies the DLL next to the
/// executable (or one level up for examples).
pub fn runtime_library_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RAIDEN_ORT_DYLIB") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let mut candidates = vec![
        PathBuf::from("onnxruntime.dll"),
        PathBuf::from("assets/runtime/onnxruntime.dll"),
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/runtime/onnxruntime.dll"),
    ];
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        candidates.push(directory.join("onnxruntime.dll"));
        candidates.push(directory.join("runtime").join("onnxruntime.dll"));
        candidates.push(directory.join("assets/runtime/onnxruntime.dll"));
        if let Some(parent) = directory.parent() {
            candidates.push(parent.join("onnxruntime.dll"));
            candidates.push(parent.join("runtime").join("onnxruntime.dll"));
            candidates.push(parent.join("assets/runtime/onnxruntime.dll"));
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

/// Distortion-free letterbox mapping used to undo model coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Letterbox {
    pub scale: f32,
    pub content_width: f32,
    pub content_height: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

/// Process-wide ONNX Runtime environment.
///
/// `ort` allows exactly one environment per process, and its global slot is
/// never cleared even after every [`Environment`] handle is dropped. The pose
/// worker is stopped and restarted whenever the camera is retried or a second
/// workout starts, so creating a new environment per thread would make the
/// second load fail with「only one environment is allowed per process」.
/// Keeping the one environment alive for the whole process lets the worker
/// rebuild its session without touching the runtime setup.
static ENVIRONMENT: OnceLock<ort::environment::Environment> = OnceLock::new();
static ENVIRONMENT_INIT: Mutex<()> = Mutex::new(());

fn shared_environment() -> Result<ort::environment::Environment, String> {
    if let Some(environment) = ENVIRONMENT.get() {
        return Ok(environment.clone());
    }
    let _guard = ENVIRONMENT_INIT
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if let Some(environment) = ENVIRONMENT.get() {
        return Ok(environment.clone());
    }
    let dynamic_library = runtime_library_path().ok_or_else(|| {
        "未找到 onnxruntime.dll；请将 ONNX Runtime 运行时放在程序目录".to_string()
    })?;
    let environment = ort::init_from(&dynamic_library)
        .map_err(|error| {
            format!(
                "加载 ONNX Runtime {} 失败：{error}",
                dynamic_library.display()
            )
        })?
        .with_name("raiden-pose")
        .build()
        .map_err(|error| format!("ONNX Runtime 初始化失败：{error}"))?;
    if ENVIRONMENT.set(environment).is_err() {
        return Err("ONNX Runtime 环境初始化失败：进程环境已被占用".to_string());
    }
    ENVIRONMENT
        .get()
        .cloned()
        .ok_or_else(|| "ONNX Runtime 环境初始化失败：环境不可用".to_string())
}

/// RTMPose SimCC session.
pub struct PoseEngine {
    session: Session,
    _environment: ort::environment::Environment,
    input_width: usize,
    input_height: usize,
}

impl PoseEngine {
    pub fn load(path: &Path) -> Result<Self, String> {
        let environment = shared_environment()?;
        let session = Session::builder(&environment)
            .map_err(|error| format!("创建 ONNX Runtime 会话失败：{error}"))?
            .with_intra_threads(2)
            .map_err(|error| format!("配置姿态模型线程失败：{error}"))?
            .commit_from_file(path)
            .map_err(|error| format!("无法加载姿态模型 {}：{error}", path.display()))?;
        Ok(Self {
            session,
            _environment: environment,
            input_width: MODEL_INPUT_WIDTH,
            input_height: MODEL_INPUT_HEIGHT,
        })
    }

    /// Runs inference and maps keypoints back to the source frame.
    ///
    /// A malformed tensor or a transient runtime error returns `Err`; the
    /// worker logs it and keeps consuming frames instead of panicking.
    pub fn estimate(&mut self, rgb: &[u8], width: u32, height: u32) -> Result<Pose, String> {
        let (input, letterbox) =
            letterbox_input(rgb, width, height, self.input_width, self.input_height);
        let tensor = Tensor::from_array(([1usize, 3, self.input_height, self.input_width], input))
            .map_err(|error| format!("创建输入张量失败：{error}"))?;
        let outputs = self
            .session
            .run(ort::inputs!["input" => tensor])
            .map_err(|error| format!("姿态推理失败：{error}"))?;
        let (shape_x, simcc_x) = outputs["simcc_x"]
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("simcc_x 输出无效：{error}"))?;
        let (shape_y, simcc_y) = outputs["simcc_y"]
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("simcc_y 输出无效：{error}"))?;
        if shape_x.len() != 3 || shape_y.len() != 3 {
            return Err("姿态模型输出维度异常".to_string());
        }
        let pose = decode_simcc(
            simcc_x,
            simcc_y,
            self.input_width as f32,
            self.input_height as f32,
        )
        .map_err(|error| error.message_zh().to_string())?;
        Ok(unletterbox(
            &pose,
            raiden_pose::simcc::SourceMapping::new(
                self.input_width as f32,
                self.input_height as f32,
                letterbox.offset_x,
                letterbox.offset_y,
                letterbox.scale,
                width as f32,
                height as f32,
            ),
        ))
    }
}

/// Converts packed RGB8 into a normalised CHW tensor buffer and records the
/// inverse letterbox transform.
pub fn letterbox_input(
    rgb: &[u8],
    width: u32,
    height: u32,
    target_width: usize,
    target_height: usize,
) -> (Vec<f32>, Letterbox) {
    let width = width.max(1) as f32;
    let height = height.max(1) as f32;
    let scale = (target_width as f32 / width).min(target_height as f32 / height);
    let content_width = (width * scale).clamp(1.0, target_width as f32);
    let content_height = (height * scale).clamp(1.0, target_height as f32);
    let offset_x = (target_width as f32 - content_width) * 0.5;
    let offset_y = (target_height as f32 - content_height) * 0.5;

    let pixel_count = target_width * target_height;
    let mut tensor = vec![0.0f32; 3 * pixel_count];
    for target_y in 0..target_height {
        for target_x in 0..target_width {
            let local_x = target_x as f32 + 0.5 - offset_x;
            let local_y = target_y as f32 + 0.5 - offset_y;
            let index = target_y * target_width + target_x;
            if local_x < 0.0
                || local_y < 0.0
                || local_x >= content_width
                || local_y >= content_height
            {
                // MMPose pads in pixel space and then normalises, so black
                // padding becomes a large negative value, not zero.
                for channel in 0..3 {
                    tensor[channel * pixel_count + index] =
                        (0.0 - MEAN_BGR[channel]) / STD_BGR[channel];
                }
                continue;
            }

            let source_x = (local_x / scale).clamp(0.0, width - 1.0);
            let source_y = (local_y / scale).clamp(0.0, height - 1.0);
            let (r, g, b) =
                sample_bilinear(rgb, width as usize, height as usize, source_x, source_y);
            let bgr = [b, g, r];
            for channel in 0..3 {
                tensor[channel * pixel_count + index] =
                    (bgr[channel] - MEAN_BGR[channel]) / STD_BGR[channel];
            }
        }
    }

    (
        tensor,
        Letterbox {
            scale,
            content_width,
            content_height,
            offset_x,
            offset_y,
        },
    )
}

fn sample_bilinear(rgb: &[u8], width: usize, height: usize, x: f32, y: f32) -> (f32, f32, f32) {
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(width - 1);
    let y1 = (y0 + 1).min(height - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;

    let at = |x: usize, y: usize| {
        let index = (y * width + x) * 3;
        if index + 2 < rgb.len() {
            (
                rgb[index] as f32,
                rgb[index + 1] as f32,
                rgb[index + 2] as f32,
            )
        } else {
            (0.0, 0.0, 0.0)
        }
    };
    let (r00, g00, b00) = at(x0, y0);
    let (r10, g10, b10) = at(x1, y0);
    let (r01, g01, b01) = at(x0, y1);
    let (r11, g11, b11) = at(x1, y1);
    let blend = |a: f32, b: f32, c: f32, d: f32| {
        let top = a + (b - a) * fx;
        let bottom = c + (d - c) * fx;
        top + (bottom - top) * fy
    };
    (
        blend(r00, r10, r01, r11),
        blend(g00, g10, g01, g11),
        blend(b00, b10, b01, b11),
    )
}

/// Whether the model found any required body keypoint above `threshold`.
pub fn has_required_body(pose: &Pose, threshold: f32) -> bool {
    raiden_pose::KeypointKind::REQUIRED
        .iter()
        .any(|kind| pose.get(*kind).confidence >= threshold)
}

/// The SimCC x/y bin counts the bundled model returns; used by the ignored
/// integration test and documentation.
#[cfg(test)]
pub fn bundled_output_bins() -> (usize, usize) {
    (
        (MODEL_INPUT_WIDTH as f32 * raiden_pose::SIMCC_SPLIT_RATIO) as usize,
        (MODEL_INPUT_HEIGHT as f32 * raiden_pose::SIMCC_SPLIT_RATIO) as usize,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letterbox_preserves_aspect_ratio_and_centres_the_image() {
        let rgb = vec![128; 16 * 9 * 3];
        let (tensor, letterbox) = letterbox_input(&rgb, 16, 9, 192, 256);
        assert_eq!(tensor.len(), 3 * 192 * 256);
        assert!((letterbox.content_width - 192.0).abs() < 1.0);
        assert!((letterbox.content_height - 108.0).abs() < 1.0);
        assert!((letterbox.offset_x - 0.0).abs() < 1.0);
        assert!((letterbox.offset_y - 74.0).abs() < 1.0);
    }

    #[test]
    fn letterbox_uses_bgr_channel_order() {
        let rgb = vec![255, 0, 0];
        let (tensor, _) = letterbox_input(&rgb, 1, 1, 4, 4);
        let pixel_count = 16;
        // Red input: B channel is the smallest (most negative).
        assert!(tensor[0] < tensor[2 * pixel_count]);
        assert!(
            (tensor[pixel_count] - (0.0 - MEAN_BGR[1]) / STD_BGR[1]).abs() < 1e-4,
            "green channel should be zero"
        );
    }

    #[test]
    fn bundled_bins_match_the_shipped_model() {
        assert_eq!(bundled_output_bins(), (384, 512));
    }

    /// Regression for the V1.0 acceptance bug where stopping and restarting the
    /// pose worker (camera retry, second workout, or the developer workout
    /// entry) failed with「only one environment is allowed per process」.
    #[test]
    fn a_restarted_worker_reuses_the_process_environment() {
        let path = default_model_path().expect("bundled pose model");
        let first = PoseEngine::load(&path).expect("first engine load");
        drop(first);
        let second = PoseEngine::load(&path).expect("engine load after a worker restart");
        drop(second);
    }
}

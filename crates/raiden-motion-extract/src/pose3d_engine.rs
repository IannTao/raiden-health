//! Offline RTMPose3D (RTMW3D-X) ONNX inference and single-person proposal.
//!
//! The 3D model is the Apache-2.0 OpenMMLab RTMW3D-X export with input
//! `input [1, 3, 384, 288]` (NCHW RGB crop) and SimCC outputs `simcc_x`,
//! `simcc_y`, `simcc_z` for 133 COCO-WholeBody keypoints. We use the first 17
//! COCO body keypoints plus the six foot keypoints (indices 17–22) to recover
//! ankle/foot pitch and convert them to canonical humanoid coordinates:
//!
//! 1. Decode SimCC peaks to crop pixels (`x/2`, `y/2`) and root-relative depth
//!    `z = (z_bin / (288/2) - 1) * 2.1744869` metres.
//! 2. Map crop pixels back to the source frame using the same 1.25× padded,
//!    aspect-corrected bbox transform as MMPose's top-down pipeline.
//! 3. Recover camera-space metric points using the model card's default
//!    intrinsics (`f = [1145.05, 1143.78]`, root depth `5.14388 m`), then map
//!    camera axes (x right, y down, z forward) to `raiden-motion` canonical
//!    axes (+X subject left, +Y up, +Z subject forward).
//!
//! A bundled Apache-2.0 RTMPose-s 2D model proposes person boxes on the full
//! frame and two overlapping horizontal windows. The [`PersonTracker`] selects
//! the main subject by area + centre + temporal continuity.

use std::path::{Path, PathBuf};

use glam::Vec3;
use ort::session::Session;
use ort::value::TensorRef;
use raiden_motion::{KEYPOINT_COUNT, Pose3dFrame};
use raiden_pose::Pose;
use raiden_pose::simcc::{SourceMapping, decode_simcc, unletterbox};
use tracing::warn;

use crate::error::ExtractionError;
use crate::model::{ModelOrigin, TWO_D_POSE_MODEL_FILE, ValidatedModel, locate_two_d_pose_model};
use crate::ort_runtime::{
    AccelerationStatus, EpPreferenceResolution, build_cpu_session, create_accelerated_session,
    ep_preference_from_env, runtime_fallback_status, shared_environment,
};
use crate::tracker::{BBox, Candidate, PersonTracker, candidate_from_pose};
use crate::video::ExtractedFrame;

/// RTMW3D-X input width.
pub const POSE3D_INPUT_WIDTH: usize = 288;
/// RTMW3D-X input height.
pub const POSE3D_INPUT_HEIGHT: usize = 384;
/// RTMW3D-X depth SimCC input size.
pub const POSE3D_INPUT_DEPTH: usize = 288;
/// COCO-WholeBody keypoint count emitted by RTMW3D-X.
pub const WHOLEBODY_KEYPOINT_COUNT: usize = 133;
/// SimCC split ratio (2 bins per input pixel).
pub const SIMCC3D_SPLIT_RATIO: f32 = 2.0;
/// Root-relative depth range in metres used by the official codec.
pub const Z_RANGE_METERS: f32 = 2.1744869;
/// Mean root depth from the official RTMW3D evaluation config.
pub const ROOT_DEPTH_METERS: f32 = 5.14388;
/// Default pinhole focal lengths from the official RTMW3D evaluator.
pub const CAMERA_FOCAL_X: f32 = 1_145.049_4;
pub const CAMERA_FOCAL_Y: f32 = 1_143.781_1;

/// Bundled 2D RTMPose-s input size (width × height).
const TWO_D_INPUT_WIDTH: usize = 192;
const TWO_D_INPUT_HEIGHT: usize = 256;
/// MMPose RTMPose preprocessing constants (BGR channel order, matching
/// `raiden-app::pose::engine`).
const TWO_D_MEAN_BGR: [f32; 3] = [123.675, 116.28, 103.53];
const TWO_D_STD_BGR: [f32; 3] = [58.395, 57.12, 57.375];
/// RTMW3D preprocessing constants (RGB channel order, 0–255 pixels).
const POSE3D_MEAN_RGB: [f32; 3] = [123.675, 116.28, 103.53];
const POSE3D_STD_RGB: [f32; 3] = [58.395, 57.12, 57.375];

/// Top-down crop mapping from source-frame bbox to model input pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropTransform {
    pub center_x: f32,
    pub center_y: f32,
    pub scale_w: f32,
    pub scale_h: f32,
    pub source_width: f32,
    pub source_height: f32,
}

impl CropTransform {
    /// Builds a 1.25× padded, aspect-corrected crop transform for a bbox.
    pub fn from_bbox(bbox: BBox, source_width: u32, source_height: u32) -> Self {
        let frame_w = source_width.max(1) as f32;
        let frame_h = source_height.max(1) as f32;
        let clamped = bbox.clamp_to(frame_w, frame_h);
        let (center_x, center_y) = clamped.center();
        let padding = 1.25_f32;
        let width = (clamped.width() * padding).max(4.0);
        let height = (clamped.height() * padding).max(4.0);
        let aspect = POSE3D_INPUT_WIDTH as f32 / POSE3D_INPUT_HEIGHT as f32;
        let (scale_w, scale_h) = if width > height * aspect {
            (width, width / aspect)
        } else {
            (height * aspect, height)
        };
        Self {
            center_x,
            center_y,
            scale_w,
            scale_h,
            source_width: frame_w,
            source_height: frame_h,
        }
    }

    /// Maps a model-input pixel back to source-frame pixel coordinates.
    pub fn input_to_source(&self, x_pix: f32, y_pix: f32) -> (f32, f32) {
        let x =
            x_pix / POSE3D_INPUT_WIDTH as f32 * self.scale_w + self.center_x - 0.5 * self.scale_w;
        let y =
            y_pix / POSE3D_INPUT_HEIGHT as f32 * self.scale_h + self.center_y - 0.5 * self.scale_h;
        (x, y)
    }
}

/// One decoded RTMW3D keypoint in crop-pixel + root-relative-depth space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecodedKeypoint3d {
    /// Crop pixel x in `0..288` (before mapping to source frame).
    pub x_pix: f32,
    /// Crop pixel y in `0..384` (before mapping to source frame).
    pub y_pix: f32,
    /// Root-relative depth offset in metres.
    pub z_rel_m: f32,
    /// Per-keypoint score (minimum of x/y SimCC peak values, matching rtmlib).
    pub confidence: f32,
}

/// Argmax peak and value in one SimCC 1-D row.
fn argmax_row(row: &[f32]) -> (usize, f32) {
    let mut best_index = 0usize;
    let mut best_value = f32::NEG_INFINITY;
    for (index, value) in row.iter().enumerate() {
        if value.is_finite() && *value > best_value {
            best_index = index;
            best_value = *value;
        }
    }
    if best_value == f32::NEG_INFINITY {
        (0, 0.0)
    } else {
        (best_index, best_value)
    }
}

/// COCO-WholeBody foot keypoint indices emitted by RTMW3D-X after the 17 body
/// points (left/right big toe, small toe and heel).
pub mod wholebody {
    pub const LEFT_BIG_TOE: usize = 17;
    pub const LEFT_SMALL_TOE: usize = 18;
    pub const LEFT_HEEL: usize = 19;
    pub const RIGHT_BIG_TOE: usize = 20;
    pub const RIGHT_SMALL_TOE: usize = 21;
    pub const RIGHT_HEEL: usize = 22;
}

/// Minimum confidence for all six foot keypoints before a frame's toes are
/// passed to the solver. Low-confidence feet cleanly fall back to `toes: None`.
pub const FOOT_KEYPOINT_CONFIDENCE: f32 = 0.30;
/// Plausible ankle-to-toe distance as a fraction of the detected shin length.
/// Using a body-relative ratio keeps the check scale-invariant across crops
/// whose metric projection varies with subject distance.
const MIN_FOOT_TO_SHIN_RATIO: f32 = 0.12;
const MAX_FOOT_TO_SHIN_RATIO: f32 = 0.85;
/// Fallback shin length when the knee point is unavailable.
const FALLBACK_SHIN_LENGTH_M: f32 = 0.40;

/// Decodes flattened RTMW3D SimCC outputs into COCO-WholeBody keypoints.
///
/// `simcc_x`/`simcc_y`/`simcc_z` are `[1, K, bins]` flattened rows. Their
/// lengths must be multiples of the expected bin counts
/// (`288*2`, `384*2`, `288*2`) and contain at least 17 body keypoints. Missing
/// rows beyond the supplied count stay zero-confidence so malformed/truncated
/// outputs cannot fabricate foot points.
pub fn decode_rtmw3d_simcc(
    simcc_x: &[f32],
    simcc_y: &[f32],
    simcc_z: &[f32],
) -> Result<[DecodedKeypoint3d; WHOLEBODY_KEYPOINT_COUNT], ExtractionError> {
    let bins_x = POSE3D_INPUT_WIDTH * SIMCC3D_SPLIT_RATIO as usize;
    let bins_y = POSE3D_INPUT_HEIGHT * SIMCC3D_SPLIT_RATIO as usize;
    let bins_z = POSE3D_INPUT_DEPTH * SIMCC3D_SPLIT_RATIO as usize;
    if simcc_x.is_empty() || simcc_y.is_empty() || simcc_z.is_empty() {
        return Err(ExtractionError::InferenceFailed {
            detail: "3D 姿态模型没有返回 SimCC 输出".to_string(),
        });
    }
    if !simcc_x.len().is_multiple_of(bins_x)
        || !simcc_y.len().is_multiple_of(bins_y)
        || !simcc_z.len().is_multiple_of(bins_z)
    {
        return Err(ExtractionError::InferenceFailed {
            detail: format!(
                "3D SimCC 输出维度异常：x={} y={} z={}（预期为 {}×{}、{}×{}、{}×{}）",
                simcc_x.len(),
                simcc_y.len(),
                simcc_z.len(),
                WHOLEBODY_KEYPOINT_COUNT,
                bins_x,
                WHOLEBODY_KEYPOINT_COUNT,
                bins_y,
                WHOLEBODY_KEYPOINT_COUNT,
                bins_z
            ),
        });
    }
    let count_x = simcc_x.len() / bins_x;
    let count_y = simcc_y.len() / bins_y;
    let count_z = simcc_z.len() / bins_z;
    if count_x.min(count_y).min(count_z) < KEYPOINT_COUNT {
        return Err(ExtractionError::InferenceFailed {
            detail: format!(
                "3D SimCC 关键点数量不足：x={count_x} y={count_y} z={count_z}，至少需要 {KEYPOINT_COUNT}"
            ),
        });
    }
    let available = count_x
        .min(count_y)
        .min(count_z)
        .min(WHOLEBODY_KEYPOINT_COUNT);
    let mut decoded = [DecodedKeypoint3d {
        x_pix: 0.0,
        y_pix: 0.0,
        z_rel_m: 0.0,
        confidence: 0.0,
    }; WHOLEBODY_KEYPOINT_COUNT];
    for (index, slot) in decoded.iter_mut().enumerate().take(available) {
        let row_x = &simcc_x[index * bins_x..(index + 1) * bins_x];
        let row_y = &simcc_y[index * bins_y..(index + 1) * bins_y];
        let row_z = &simcc_z[index * bins_z..(index + 1) * bins_z];
        let (x_bin, max_x) = argmax_row(row_x);
        let (y_bin, max_y) = argmax_row(row_y);
        let (z_bin, _) = argmax_row(row_z);
        let confidence = max_x.min(max_y);
        let x_pix = x_bin as f32 / SIMCC3D_SPLIT_RATIO;
        let y_pix = y_bin as f32 / SIMCC3D_SPLIT_RATIO;
        let z_pix = z_bin as f32 / SIMCC3D_SPLIT_RATIO;
        let z_rel_m = (z_pix / (POSE3D_INPUT_DEPTH as f32 / 2.0) - 1.0) * Z_RANGE_METERS;
        *slot = DecodedKeypoint3d {
            x_pix,
            y_pix,
            z_rel_m: if z_rel_m.is_finite() { z_rel_m } else { 0.0 },
            confidence: if confidence.is_finite() {
                confidence.max(0.0)
            } else {
                0.0
            },
        };
    }
    Ok(decoded)
}

/// Converts one decoded crop keypoint into canonical `raiden-motion` metres.
fn project_point(point: &DecodedKeypoint3d, crop: &CropTransform) -> Vec3 {
    let center_x = crop.source_width * 0.5;
    let center_y = crop.source_height * 0.5;
    let (x_img, y_img) = crop.input_to_source(point.x_pix, point.y_pix);
    let z_cam = point.z_rel_m + ROOT_DEPTH_METERS;
    let x_cam = (x_img - center_x) / CAMERA_FOCAL_X * z_cam;
    let y_cam = (y_img - center_y) / CAMERA_FOCAL_Y * z_cam;
    // Camera axes: +x image right, +y down, +z away from camera.
    // Canonical axes: +X subject left, +Y up, +Z subject forward.
    Vec3::new(x_cam, -y_cam, -z_cam)
}

/// Converts decoded crop keypoints into canonical `raiden-motion` metres.
///
/// The returned positions/confidences cover the first 17 COCO body points;
/// use [`extract_toes`] for the six COCO-WholeBody foot points.
pub fn project_to_canonical(
    decoded: &[DecodedKeypoint3d],
    crop: CropTransform,
) -> ([Vec3; KEYPOINT_COUNT], [f32; KEYPOINT_COUNT]) {
    let mut positions = [Vec3::ZERO; KEYPOINT_COUNT];
    let mut confidences = [0.0_f32; KEYPOINT_COUNT];
    for index in 0..KEYPOINT_COUNT {
        let Some(point) = decoded.get(index) else {
            break;
        };
        positions[index] = project_point(point, &crop);
        confidences[index] = point.confidence;
    }
    (positions, confidences)
}

fn foot_keypoint_valid(point: &DecodedKeypoint3d) -> bool {
    point.confidence.is_finite() && point.confidence >= FOOT_KEYPOINT_CONFIDENCE
}

/// Extracts confidence-gated `[left_toe, right_toe]` midpoints from the six
/// COCO-WholeBody foot keypoints (indices 17–22). Returns `None` when any foot
/// keypoint is missing/low-confidence or the toe midpoint is an implausible
/// distance from its ankle so monocular depth noise cannot explode the feet.
pub fn extract_toes(
    decoded: &[DecodedKeypoint3d],
    positions: &[Vec3; KEYPOINT_COUNT],
    crop: &CropTransform,
) -> Option<[Vec3; 2]> {
    let foot_indices = [
        wholebody::LEFT_BIG_TOE,
        wholebody::LEFT_SMALL_TOE,
        wholebody::LEFT_HEEL,
        wholebody::RIGHT_BIG_TOE,
        wholebody::RIGHT_SMALL_TOE,
        wholebody::RIGHT_HEEL,
    ];
    let mut points = [Vec3::ZERO; 6];
    for (slot, index) in foot_indices.into_iter().enumerate() {
        let point = decoded.get(index)?;
        if !foot_keypoint_valid(point) {
            return None;
        }
        let projected = project_point(point, crop);
        if !projected.is_finite() {
            return None;
        }
        points[slot] = projected;
    }
    let left_toe = (points[0] + points[1]) * 0.5;
    let right_toe = (points[3] + points[4]) * 0.5;
    let plausible = |toe: Vec3, ankle: Vec3, knee: Vec3| {
        if !ankle.is_finite() || !toe.is_finite() || !knee.is_finite() {
            return false;
        }
        let shin = (ankle - knee).length();
        let shin = if shin.is_finite() && shin > 1e-3 {
            shin
        } else {
            FALLBACK_SHIN_LENGTH_M
        };
        let ratio = (toe - ankle).length() / shin;
        ratio.is_finite() && (MIN_FOOT_TO_SHIN_RATIO..=MAX_FOOT_TO_SHIN_RATIO).contains(&ratio)
    };
    if !plausible(
        left_toe,
        positions[raiden_motion::coco::LEFT_ANKLE],
        positions[raiden_motion::coco::LEFT_KNEE],
    ) || !plausible(
        right_toe,
        positions[raiden_motion::coco::RIGHT_ANKLE],
        positions[raiden_motion::coco::RIGHT_KNEE],
    ) {
        return None;
    }
    Some([left_toe, right_toe])
}

#[derive(Debug, Clone, Copy, Default)]
struct AxisTap {
    low: usize,
    high: usize,
    frac: f32,
    valid: bool,
}

/// Reusable top-down crop + bilinear resize + CHW normalisation buffer for the
/// RTMW3D-X `[1, 3, 384, 288]` input.
///
/// The per-frame allocations of the original path were 1.3 MiB of `f32` plus
/// 110k bilinear coordinate transforms. This struct precomputes separable
/// x/y taps per crop and writes into one reused tensor buffer that is passed
/// to ONNX Runtime as a borrowed `TensorRef` (no copy).
pub struct Pose3dPreprocessor {
    tensor: Vec<f32>,
    x_taps: [AxisTap; POSE3D_INPUT_WIDTH],
    y_taps: [AxisTap; POSE3D_INPUT_HEIGHT],
    prepared_crop: Option<CropTransform>,
    prepared_size: (u32, u32),
}

impl Default for Pose3dPreprocessor {
    fn default() -> Self {
        Self::new()
    }
}

impl Pose3dPreprocessor {
    pub fn new() -> Self {
        Self {
            tensor: vec![0.0_f32; 3 * POSE3D_INPUT_WIDTH * POSE3D_INPUT_HEIGHT],
            x_taps: [AxisTap::default(); POSE3D_INPUT_WIDTH],
            y_taps: [AxisTap::default(); POSE3D_INPUT_HEIGHT],
            prepared_crop: None,
            prepared_size: (0, 0),
        }
    }

    fn prepare(&mut self, source_width: u32, source_height: u32, crop: CropTransform) {
        if self.prepared_crop == Some(crop) && self.prepared_size == (source_width, source_height) {
            return;
        }
        let max_x = source_width.saturating_sub(1) as f32;
        let max_y = source_height.saturating_sub(1) as f32;
        for (out_x, tap) in self.x_taps.iter_mut().enumerate() {
            let local_x = out_x as f32 + 0.5;
            let source_x =
                crop.center_x + (local_x / POSE3D_INPUT_WIDTH as f32 - 0.5) * crop.scale_w;
            if source_x < -0.5 || source_x > source_width as f32 + 0.5 {
                *tap = AxisTap {
                    valid: false,
                    ..AxisTap::default()
                };
                continue;
            }
            let clamped = source_x.clamp(0.0, max_x);
            let low = clamped.floor() as usize;
            let high = (low + 1).min(max_x as usize);
            *tap = AxisTap {
                low,
                high,
                frac: clamped - low as f32,
                valid: true,
            };
        }
        for (out_y, tap) in self.y_taps.iter_mut().enumerate() {
            let local_y = out_y as f32 + 0.5;
            let source_y =
                crop.center_y + (local_y / POSE3D_INPUT_HEIGHT as f32 - 0.5) * crop.scale_h;
            if source_y < -0.5 || source_y > source_height as f32 + 0.5 {
                *tap = AxisTap {
                    valid: false,
                    ..AxisTap::default()
                };
                continue;
            }
            let clamped = source_y.clamp(0.0, max_y);
            let low = clamped.floor() as usize;
            let high = (low + 1).min(max_y as usize);
            *tap = AxisTap {
                low,
                high,
                frac: clamped - low as f32,
                valid: true,
            };
        }
        self.prepared_crop = Some(crop);
        self.prepared_size = (source_width, source_height);
    }

    /// Fills the reused CHW tensor for one frame and returns a borrow of it.
    pub fn fill(
        &mut self,
        rgb: &[u8],
        source_width: u32,
        source_height: u32,
        crop: CropTransform,
    ) -> Result<&[f32], ExtractionError> {
        let width = source_width as usize;
        let height = source_height as usize;
        if width == 0 || height == 0 || rgb.len() != width * height * 3 {
            return Err(ExtractionError::VideoDecodeFailed {
                detail: "3D 姿态预处理输入尺寸不匹配".to_string(),
            });
        }
        self.prepare(source_width, source_height, crop);
        let pixel_count = POSE3D_INPUT_WIDTH * POSE3D_INPUT_HEIGHT;
        let inv_std = [
            1.0 / POSE3D_STD_RGB[0],
            1.0 / POSE3D_STD_RGB[1],
            1.0 / POSE3D_STD_RGB[2],
        ];
        let offset = [
            -POSE3D_MEAN_RGB[0] / POSE3D_STD_RGB[0],
            -POSE3D_MEAN_RGB[1] / POSE3D_STD_RGB[1],
            -POSE3D_MEAN_RGB[2] / POSE3D_STD_RGB[2],
        ];
        let Self {
            tensor,
            x_taps,
            y_taps,
            ..
        } = self;
        for (out_y, y_tap) in y_taps.iter().enumerate() {
            let row = out_y * POSE3D_INPUT_WIDTH;
            if !y_tap.valid {
                for x in 0..POSE3D_INPUT_WIDTH {
                    let index = row + x;
                    tensor[index] = offset[0];
                    tensor[pixel_count + index] = offset[1];
                    tensor[2 * pixel_count + index] = offset[2];
                }
                continue;
            }
            let row_low = y_tap.low * width * 3;
            let row_high = y_tap.high * width * 3;
            let fy = y_tap.frac;
            let one_minus_fy = 1.0 - fy;
            for (out_x, x_tap) in x_taps.iter().enumerate() {
                let index = row + out_x;
                if !x_tap.valid {
                    tensor[index] = offset[0];
                    tensor[pixel_count + index] = offset[1];
                    tensor[2 * pixel_count + index] = offset[2];
                    continue;
                }
                let low_x = x_tap.low * 3;
                let high_x = x_tap.high * 3;
                let i00 = row_low + low_x;
                let i10 = row_low + high_x;
                let i01 = row_high + low_x;
                let i11 = row_high + high_x;
                let fx = x_tap.frac;
                let one_minus_fx = 1.0 - fx;
                let w00 = one_minus_fx * one_minus_fy;
                let w10 = fx * one_minus_fy;
                let w01 = one_minus_fx * fy;
                let w11 = fx * fy;
                for channel in 0..3 {
                    let sample = rgb[i00 + channel] as f32 * w00
                        + rgb[i10 + channel] as f32 * w10
                        + rgb[i01 + channel] as f32 * w01
                        + rgb[i11 + channel] as f32 * w11;
                    tensor[channel * pixel_count + index] =
                        sample * inv_std[channel] + offset[channel];
                }
            }
        }
        Ok(&self.tensor)
    }
}

/// Crop and normalise an RGB frame into a `[1, 3, 384, 288]` CHW tensor.
///
/// Convenience allocating wrapper around [`Pose3dPreprocessor`] retained for
/// tests and one-off callers; the hot engine loop reuses one preprocessor.
pub fn crop_and_normalize_pose3d(
    rgb: &[u8],
    source_width: u32,
    source_height: u32,
    crop: CropTransform,
) -> Result<Vec<f32>, ExtractionError> {
    let mut preprocessor = Pose3dPreprocessor::new();
    Ok(preprocessor
        .fill(rgb, source_width, source_height, crop)?
        .to_vec())
}

/// Letterbox mapping used for the 2D RTMPose-s candidate model.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Letterbox {
    offset_x: f32,
    offset_y: f32,
    scale: f32,
}

struct TwoDLetterboxPlan {
    width: u32,
    height: u32,
    letterbox: Letterbox,
    x_taps: [AxisTap; TWO_D_INPUT_WIDTH],
    y_taps: [AxisTap; TWO_D_INPUT_HEIGHT],
}

struct TwoDPoseEngine {
    session: Session,
    input_name: String,
    buffer: Vec<f32>,
    plan: Option<TwoDLetterboxPlan>,
}

impl TwoDPoseEngine {
    fn load(
        path: &Path,
        environment: &ort::environment::Environment,
    ) -> Result<Self, ExtractionError> {
        let session = build_cpu_session(environment, path, 2).map_err(|error| {
            ExtractionError::ModelLoadFailed {
                detail: format!(
                    "无法加载 2D 人体检测模型 {}（可能损坏）：{error}",
                    path.display()
                ),
            }
        })?;
        let input_name = session
            .inputs()
            .first()
            .map(|input| input.name().to_string())
            .unwrap_or_else(|| "input".to_string());
        Ok(Self {
            session,
            input_name,
            buffer: vec![0.0_f32; 3 * TWO_D_INPUT_WIDTH * TWO_D_INPUT_HEIGHT],
            plan: None,
        })
    }

    fn prepare_letterbox(&mut self, width: u32, height: u32) {
        if self
            .plan
            .as_ref()
            .is_some_and(|plan| plan.width == width && plan.height == height)
        {
            return;
        }
        let width_f = width.max(1) as f32;
        let height_f = height.max(1) as f32;
        let target_width = TWO_D_INPUT_WIDTH as f32;
        let target_height = TWO_D_INPUT_HEIGHT as f32;
        let scale = (target_width / width_f).min(target_height / height_f);
        let content_width = (width_f * scale).clamp(1.0, target_width);
        let content_height = (height_f * scale).clamp(1.0, target_height);
        let offset_x = (target_width - content_width) * 0.5;
        let offset_y = (target_height - content_height) * 0.5;
        let max_x = width.saturating_sub(1) as f32;
        let max_y = height.saturating_sub(1) as f32;
        let mut x_taps = [AxisTap::default(); TWO_D_INPUT_WIDTH];
        for (x, tap) in x_taps.iter_mut().enumerate() {
            let local_x = x as f32 + 0.5 - offset_x;
            if local_x < 0.0 || local_x >= content_width {
                *tap = AxisTap {
                    valid: false,
                    ..AxisTap::default()
                };
                continue;
            }
            let source_x = (local_x / scale).clamp(0.0, max_x);
            let low = source_x.floor() as usize;
            let high = (low + 1).min(max_x as usize);
            *tap = AxisTap {
                low,
                high,
                frac: source_x - low as f32,
                valid: true,
            };
        }
        let mut y_taps = [AxisTap::default(); TWO_D_INPUT_HEIGHT];
        for (y, tap) in y_taps.iter_mut().enumerate() {
            let local_y = y as f32 + 0.5 - offset_y;
            if local_y < 0.0 || local_y >= content_height {
                *tap = AxisTap {
                    valid: false,
                    ..AxisTap::default()
                };
                continue;
            }
            let source_y = (local_y / scale).clamp(0.0, max_y);
            let low = source_y.floor() as usize;
            let high = (low + 1).min(max_y as usize);
            *tap = AxisTap {
                low,
                high,
                frac: source_y - low as f32,
                valid: true,
            };
        }
        self.plan = Some(TwoDLetterboxPlan {
            width,
            height,
            letterbox: Letterbox {
                offset_x,
                offset_y,
                scale,
            },
            x_taps,
            y_taps,
        });
    }

    fn fill_letterbox(
        &mut self,
        rgb: &[u8],
        width: u32,
        height: u32,
    ) -> Result<Letterbox, ExtractionError> {
        if width == 0 || height == 0 || rgb.len() != width as usize * height as usize * 3 {
            return Err(ExtractionError::VideoDecodeFailed {
                detail: "2D 人体检测预处理输入尺寸不匹配".to_string(),
            });
        }
        self.prepare_letterbox(width, height);
        let source_width = width as usize;
        let pixel_count = TWO_D_INPUT_WIDTH * TWO_D_INPUT_HEIGHT;
        let inv_std = [
            1.0 / TWO_D_STD_BGR[0],
            1.0 / TWO_D_STD_BGR[1],
            1.0 / TWO_D_STD_BGR[2],
        ];
        let offset = [
            -TWO_D_MEAN_BGR[0] / TWO_D_STD_BGR[0],
            -TWO_D_MEAN_BGR[1] / TWO_D_STD_BGR[1],
            -TWO_D_MEAN_BGR[2] / TWO_D_STD_BGR[2],
        ];
        let plan = self.plan.as_ref().expect("letterbox plan prepared above");
        let buffer = &mut self.buffer;
        for (out_y, y_tap) in plan.y_taps.iter().enumerate() {
            let row = out_y * TWO_D_INPUT_WIDTH;
            if !y_tap.valid {
                for x in 0..TWO_D_INPUT_WIDTH {
                    let index = row + x;
                    buffer[index] = offset[0];
                    buffer[pixel_count + index] = offset[1];
                    buffer[2 * pixel_count + index] = offset[2];
                }
                continue;
            }
            let row_low = y_tap.low * source_width * 3;
            let row_high = y_tap.high * source_width * 3;
            let fy = y_tap.frac;
            let one_minus_fy = 1.0 - fy;
            for (out_x, x_tap) in plan.x_taps.iter().enumerate() {
                let index = row + out_x;
                if !x_tap.valid {
                    buffer[index] = offset[0];
                    buffer[pixel_count + index] = offset[1];
                    buffer[2 * pixel_count + index] = offset[2];
                    continue;
                }
                let low_x = x_tap.low * 3;
                let high_x = x_tap.high * 3;
                let i00 = row_low + low_x;
                let i10 = row_low + high_x;
                let i01 = row_high + low_x;
                let i11 = row_high + high_x;
                let fx = x_tap.frac;
                let one_minus_fx = 1.0 - fx;
                let w00 = one_minus_fx * one_minus_fy;
                let w10 = fx * one_minus_fy;
                let w01 = one_minus_fx * fy;
                let w11 = fx * fy;
                // BGR channel order matches MMPose RTMPose preprocessing.
                for channel in 0..3 {
                    let source_offset = 2 - channel;
                    let sample = rgb[i00 + source_offset] as f32 * w00
                        + rgb[i10 + source_offset] as f32 * w10
                        + rgb[i01 + source_offset] as f32 * w01
                        + rgb[i11 + source_offset] as f32 * w11;
                    buffer[channel * pixel_count + index] =
                        sample * inv_std[channel] + offset[channel];
                }
            }
        }
        Ok(plan.letterbox)
    }

    fn estimate(&mut self, rgb: &[u8], width: u32, height: u32) -> Result<Pose, ExtractionError> {
        let letterbox = self.fill_letterbox(rgb, width, height)?;
        let tensor = TensorRef::from_array_view((
            [1usize, 3, TWO_D_INPUT_HEIGHT, TWO_D_INPUT_WIDTH],
            self.buffer.as_slice(),
        ))
        .map_err(|error| ExtractionError::InferenceFailed {
            detail: format!("创建 2D 姿态输入张量失败：{error}"),
        })?;
        let outputs = self
            .session
            .run(ort::inputs![self.input_name.as_str() => tensor])
            .map_err(|error| ExtractionError::InferenceFailed {
                detail: format!("2D 人体检测推理失败：{error}"),
            })?;
        if outputs.len() < 2 {
            return Err(ExtractionError::InferenceFailed {
                detail: format!(
                    "2D 姿态模型输出数量异常：仅 {} 个（预期 simcc_x/simcc_y）",
                    outputs.len()
                ),
            });
        }
        let value_x = outputs.get("simcc_x").unwrap_or(&outputs[0]);
        let value_y = outputs.get("simcc_y").unwrap_or(&outputs[1]);
        let (_, simcc_x) = value_x.try_extract_tensor::<f32>().map_err(|error| {
            ExtractionError::InferenceFailed {
                detail: format!("2D simcc_x 输出无效：{error}"),
            }
        })?;
        let (_, simcc_y) = value_y.try_extract_tensor::<f32>().map_err(|error| {
            ExtractionError::InferenceFailed {
                detail: format!("2D simcc_y 输出无效：{error}"),
            }
        })?;
        let pose = decode_simcc(
            simcc_x,
            simcc_y,
            TWO_D_INPUT_WIDTH as f32,
            TWO_D_INPUT_HEIGHT as f32,
        )
        .map_err(|error| ExtractionError::InferenceFailed {
            detail: error.message_zh().to_string(),
        })?;
        Ok(unletterbox(
            &pose,
            SourceMapping::new(
                TWO_D_INPUT_WIDTH as f32,
                TWO_D_INPUT_HEIGHT as f32,
                letterbox.offset_x,
                letterbox.offset_y,
                letterbox.scale,
                width as f32,
                height as f32,
            ),
        ))
    }

    /// Full-frame + left/right overlapping window proposals.
    fn detect_candidates(
        &mut self,
        rgb: &[u8],
        width: u32,
        height: u32,
    ) -> Result<Vec<Candidate>, ExtractionError> {
        let frame_w = width as f32;
        let frame_h = height as f32;
        let mut candidates = Vec::new();
        let full = self.estimate(rgb, width, height)?;
        if let Some(candidate) = candidate_from_pose(&full, frame_w, frame_h, 0.25) {
            candidates.push(candidate);
        }
        if width >= 320 {
            let window_width = ((width as f32) * 0.62).round().clamp(160.0, width as f32) as u32;
            let window_width = window_width.min(width);
            for start_x in [0u32, width.saturating_sub(window_width)] {
                let Some(sub_rgb) = horizontal_crop(rgb, width, height, start_x, window_width)
                else {
                    continue;
                };
                let pose = self.estimate(&sub_rgb, window_width, height)?;
                let mapped = map_pose_to_full(&pose, start_x, window_width, width);
                if let Some(candidate) = candidate_from_pose(&mapped, frame_w, frame_h, 0.25) {
                    candidates.push(candidate);
                }
            }
        }
        Ok(deduplicate_candidates(candidates))
    }
}

fn horizontal_crop(
    rgb: &[u8],
    width: u32,
    height: u32,
    start_x: u32,
    crop_width: u32,
) -> Option<Vec<u8>> {
    if crop_width == 0 || start_x + crop_width > width {
        return None;
    }
    let source_stride = width as usize * 3;
    let target_stride = crop_width as usize * 3;
    let row_offset = start_x as usize * 3;
    let mut cropped = Vec::with_capacity(target_stride * height as usize);
    for row in 0..height as usize {
        let start = row * source_stride + row_offset;
        cropped.extend_from_slice(&rgb[start..start + target_stride]);
    }
    Some(cropped)
}

fn map_pose_to_full(pose: &Pose, start_x: u32, crop_width: u32, full_width: u32) -> Pose {
    let mut keypoints = *pose.keypoints();
    for keypoint in &mut keypoints {
        if keypoint.confidence > 0.0 {
            let full_x = (start_x as f32 + keypoint.x * crop_width as f32) / full_width as f32;
            keypoint.x = full_x;
        }
    }
    Pose::new(keypoints)
}

fn deduplicate_candidates(mut candidates: Vec<Candidate>) -> Vec<Candidate> {
    candidates.sort_by(|left, right| right.score.total_cmp(&left.score));
    let mut kept: Vec<Candidate> = Vec::new();
    for candidate in candidates {
        if kept
            .iter()
            .any(|existing| existing.bbox.iou(&candidate.bbox) > 0.5)
        {
            continue;
        }
        kept.push(candidate);
    }
    kept
}

/// How often the 2D proposal model refreshes the tracked bounding box.
///
/// Detection runs three 192×256 inferences (full frame + two horizontal
/// windows). Running it on every frame was pure CPU overhead once the 3D model
/// moved to DirectML; refreshing every 6 frames (0.2 s at 30 FPS) keeps the
/// crop stable while eliminating ~83% of proposal work. The smoothed tracker
/// box is reused for the intervening frames.
pub const POSE2D_DETECTION_INTERVAL_FRAMES: usize = 6;

struct Rtmw3dSession {
    session: Session,
    status: AccelerationStatus,
    model_path: PathBuf,
    threads: usize,
    input_name: String,
    output_names: (String, String, String),
    use_indices: bool,
}

impl Rtmw3dSession {
    fn load(
        path: &Path,
        environment: &ort::environment::Environment,
        preference: &EpPreferenceResolution,
    ) -> Result<Self, ExtractionError> {
        let threads = 2;
        let (session, status) = create_accelerated_session(
            environment,
            path,
            threads,
            preference.preference,
            preference.notice_zh.as_deref(),
            true,
        )
        .map_err(|error| ExtractionError::ModelLoadFailed {
            detail: format!(
                "无法加载 3D 姿态模型 {}（文件可能损坏或已被截断）：{error}",
                path.display()
            ),
        })?;
        Self::from_parts(session, status, path.to_path_buf(), threads)
    }

    fn from_parts(
        session: Session,
        status: AccelerationStatus,
        model_path: PathBuf,
        threads: usize,
    ) -> Result<Self, ExtractionError> {
        let input_name = session
            .inputs()
            .first()
            .map(|input| input.name().to_string())
            .unwrap_or_else(|| "input".to_string());
        let names: Vec<String> = session
            .outputs()
            .iter()
            .map(|output| output.name().to_string())
            .collect();
        let named = names.iter().any(|name| name == "simcc_x")
            && names.iter().any(|name| name == "simcc_y")
            && names.iter().any(|name| name == "simcc_z");
        let output_names = if named {
            (
                "simcc_x".to_string(),
                "simcc_y".to_string(),
                "simcc_z".to_string(),
            )
        } else if names.len() >= 3 {
            (names[0].clone(), names[1].clone(), names[2].clone())
        } else {
            return Err(ExtractionError::ModelLoadFailed {
                detail: format!(
                    "3D 姿态模型输出数量异常：仅 {} 个（预期 simcc_x/simcc_y/simcc_z 三个输出）",
                    names.len()
                ),
            });
        };
        Ok(Self {
            session,
            status,
            model_path,
            threads,
            input_name,
            output_names,
            use_indices: !named,
        })
    }

    fn status(&self) -> AccelerationStatus {
        self.status.clone()
    }

    fn estimate(
        &mut self,
        tensor_data: &[f32],
        crop: CropTransform,
    ) -> Result<Pose3dFrame, ExtractionError> {
        match self.run_once(tensor_data, crop) {
            Ok(frame) => Ok(frame),
            Err(error) if self.status.backend.is_gpu() => {
                warn!(
                    "3D 姿态 GPU 推理失败，正在自动回退 CPU：{}",
                    error.message_zh()
                );
                self.demote_to_cpu(&error.message_zh())?;
                self.run_once(tensor_data, crop)
            }
            Err(error) => Err(error),
        }
    }

    fn demote_to_cpu(&mut self, failure_detail: &str) -> Result<(), ExtractionError> {
        let environment =
            shared_environment().map_err(|detail| ExtractionError::ModelLoadFailed { detail })?;
        let cpu_session =
            build_cpu_session(&environment, &self.model_path, self.threads).map_err(|detail| {
                ExtractionError::ModelLoadFailed {
                    detail: format!("GPU 回退 CPU 会话创建失败：{detail}"),
                }
            })?;
        let next_status = runtime_fallback_status(&self.status, failure_detail);
        warn!("{}", next_status.message_zh);
        let rebuilt = Self::from_parts(
            cpu_session,
            next_status,
            self.model_path.clone(),
            self.threads,
        )?;
        *self = rebuilt;
        Ok(())
    }

    fn run_once(
        &mut self,
        tensor_data: &[f32],
        crop: CropTransform,
    ) -> Result<Pose3dFrame, ExtractionError> {
        let tensor = TensorRef::from_array_view((
            [1usize, 3, POSE3D_INPUT_HEIGHT, POSE3D_INPUT_WIDTH],
            tensor_data,
        ))
        .map_err(|error| ExtractionError::InferenceFailed {
            detail: format!("创建 3D 姿态输入张量失败：{error}"),
        })?;
        let outputs = self
            .session
            .run(ort::inputs![self.input_name.as_str() => tensor])
            .map_err(|error| ExtractionError::InferenceFailed {
                detail: format!("3D 姿态推理失败：{error}"),
            })?;
        if outputs.len() < 3 {
            return Err(ExtractionError::InferenceFailed {
                detail: format!(
                    "3D 姿态模型输出数量异常：仅 {} 个（预期 simcc_x/simcc_y/simcc_z）",
                    outputs.len()
                ),
            });
        }
        let x_value = if self.use_indices {
            &outputs[0]
        } else {
            outputs.get(self.output_names.0.as_str()).ok_or_else(|| {
                ExtractionError::InferenceFailed {
                    detail: "缺少 simcc_x 输出".to_string(),
                }
            })?
        };
        let y_value = if self.use_indices {
            &outputs[1]
        } else {
            outputs.get(self.output_names.1.as_str()).ok_or_else(|| {
                ExtractionError::InferenceFailed {
                    detail: "缺少 simcc_y 输出".to_string(),
                }
            })?
        };
        let z_value = if self.use_indices {
            &outputs[2]
        } else {
            outputs.get(self.output_names.2.as_str()).ok_or_else(|| {
                ExtractionError::InferenceFailed {
                    detail: "缺少 simcc_z 输出".to_string(),
                }
            })?
        };
        let (_, simcc_x) = x_value.try_extract_tensor::<f32>().map_err(|error| {
            ExtractionError::InferenceFailed {
                detail: format!("simcc_x 输出无效：{error}"),
            }
        })?;
        let (_, simcc_y) = y_value.try_extract_tensor::<f32>().map_err(|error| {
            ExtractionError::InferenceFailed {
                detail: format!("simcc_y 输出无效：{error}"),
            }
        })?;
        let (_, simcc_z) = z_value.try_extract_tensor::<f32>().map_err(|error| {
            ExtractionError::InferenceFailed {
                detail: format!("simcc_z 输出无效：{error}"),
            }
        })?;
        let decoded = decode_rtmw3d_simcc(simcc_x, simcc_y, simcc_z)?;
        let (positions, confidences) = project_to_canonical(&decoded, crop);
        let mut frame = Pose3dFrame::from_coco17(0.0, positions, confidences);
        if let Some([left_toe, right_toe]) = extract_toes(&decoded, &positions, &crop) {
            frame = frame.with_toes(left_toe, right_toe);
        }
        Ok(frame)
    }
}

/// Production 3D pose estimator combining 2D person proposals, tracking and
/// RTMW3D-X inference.
pub struct Pose3dEngine {
    pose3d: Rtmw3dSession,
    pose2d: Option<TwoDPoseEngine>,
    tracker: PersonTracker,
    preprocessor: Pose3dPreprocessor,
    frames_since_detection: usize,
    _environment: ort::environment::Environment,
}

impl Pose3dEngine {
    /// Loads the validated Apache-2.0 3D model plus the bundled 2D proposal
    /// model. Both are local files; nothing is downloaded.
    pub fn load(model: &ValidatedModel, origin: ModelOrigin) -> Result<Self, ExtractionError> {
        let _ = origin;
        let environment =
            shared_environment().map_err(|detail| ExtractionError::ModelLoadFailed { detail })?;
        let preference = ep_preference_from_env();
        let pose3d = Rtmw3dSession::load(model.pose_file(), &environment, &preference)?;
        let pose2d_path = locate_two_d_pose_model(Some(model.dir()));
        let pose2d = match pose2d_path {
            Some(path) => Some(TwoDPoseEngine::load(&path, &environment)?),
            None => None,
        };
        Ok(Self {
            pose3d,
            pose2d,
            tracker: PersonTracker::default(),
            preprocessor: Pose3dPreprocessor::new(),
            frames_since_detection: 0,
            _environment: environment,
        })
    }

    /// Exposes how the 3D model was discovered (for diagnostics/UI).
    pub fn two_d_model_available(&self) -> bool {
        self.pose2d.is_some()
    }

    /// Actual inference backend and Chinese status for logs/UI.
    pub fn accelerator_status(&self) -> AccelerationStatus {
        self.pose3d.status()
    }

    /// Runs single-person proposal + tracking + 3D inference for one frame.
    pub fn estimate_frame(
        &mut self,
        rgb: &[u8],
        width: u32,
        height: u32,
        timestamp_sec: f64,
    ) -> Result<Option<Pose3dFrame>, ExtractionError> {
        let detect_now = self.pose2d.is_some()
            && (self.tracker.current().is_none()
                || self.frames_since_detection >= POSE2D_DETECTION_INTERVAL_FRAMES);
        if self.pose2d.is_some() {
            self.frames_since_detection = if detect_now {
                1
            } else {
                self.frames_since_detection + 1
            };
        }
        let candidates = if detect_now {
            match &mut self.pose2d {
                Some(pose2d) => pose2d.detect_candidates(rgb, width, height)?,
                None => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let selected = if candidates.is_empty() && self.tracker.current().is_none() {
            // Last-resort full-frame proposal when the 2D helper model is
            // unavailable or finds no box on the first frame. The 3D model's
            // confidence + motion filter still reject a personless clip.
            let full = BBox::new(0.0, 0.0, width as f32, height as f32);
            self.tracker.select(
                &[Candidate {
                    bbox: full,
                    score: 0.5,
                }],
                width as f32,
                height as f32,
            )
        } else if !detect_now && let Some(current) = self.tracker.current() {
            Some(current)
        } else {
            self.tracker
                .select(&candidates, width as f32, height as f32)
        };
        let Some(bbox) = selected else {
            return Ok(None);
        };
        let crop = CropTransform::from_bbox(bbox, width, height);
        let tensor_data = self.preprocessor.fill(rgb, width, height, crop)?;
        let mut frame = self.pose3d.estimate(tensor_data, crop)?;
        frame.timestamp = timestamp_sec;
        Ok(Some(frame))
    }
}

/// Trait implemented by the real ONNX engine and deterministic mock test
/// estimators, consumed by the background worker.
pub trait FrameEstimator: Send {
    fn estimate(&mut self, frame: &ExtractedFrame) -> Result<Option<Pose3dFrame>, ExtractionError>;

    /// Actual inference backend + Chinese status shown in progress events/UI.
    fn acceleration_status(&self) -> AccelerationStatus {
        AccelerationStatus::cpu_for_tests()
    }
}

impl FrameEstimator for Pose3dEngine {
    fn estimate(&mut self, frame: &ExtractedFrame) -> Result<Option<Pose3dFrame>, ExtractionError> {
        self.estimate_frame(&frame.rgb, frame.width, frame.height, frame.timestamp_sec)
    }

    fn acceleration_status(&self) -> AccelerationStatus {
        Pose3dEngine::accelerator_status(self)
    }
}

/// Human-readable table of the expected model file for logs/errors.
pub fn expected_model_help() -> String {
    format!(
        "需要 Apache-2.0 RTMW3D-X ONNX（如 `rtmw3d-x_8xb64_cocktail14-384x288-b0a0eab7_20240626.onnx`）\
         以及可选的 2D 候选模型 `{TWO_D_POSE_MODEL_FILE}`"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_motion::coco;
    use raiden_pose::{Keypoint, KeypointKind};

    fn empty_simcc(keypoints: usize) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
        let bins_x = POSE3D_INPUT_WIDTH * 2;
        let bins_y = POSE3D_INPUT_HEIGHT * 2;
        let bins_z = POSE3D_INPUT_DEPTH * 2;
        (
            vec![0.0; keypoints * bins_x],
            vec![0.0; keypoints * bins_y],
            vec![0.0; keypoints * bins_z],
        )
    }

    #[test]
    fn simcc_decode_peaks_and_depth_conversion_match_rtmlib() {
        let (mut x, mut y, mut z) = empty_simcc(WHOLEBODY_KEYPOINT_COUNT);
        let bins_x = POSE3D_INPUT_WIDTH * 2;
        let bins_y = POSE3D_INPUT_HEIGHT * 2;
        let bins_z = POSE3D_INPUT_DEPTH * 2;
        // Nose at crop pixel (144, 60), z bin at 216 -> z_pix=108 -> (108/144 - 1)*range.
        x[coco::NOSE * bins_x + 288] = 0.9;
        y[coco::NOSE * bins_y + 120] = 0.7;
        z[coco::NOSE * bins_z + 216] = 0.5;
        // Left shoulder near right side of image, higher pixel confidence.
        x[coco::LEFT_SHOULDER * bins_x + 400] = 0.8;
        y[coco::LEFT_SHOULDER * bins_y + 200] = 0.6;
        z[coco::LEFT_SHOULDER * bins_z + 144] = 0.3;
        let decoded = decode_rtmw3d_simcc(&x, &y, &z).expect("decode");
        assert!((decoded[coco::NOSE].x_pix - 144.0).abs() < 1e-4);
        assert!((decoded[coco::NOSE].y_pix - 60.0).abs() < 1e-4);
        assert!((decoded[coco::NOSE].confidence - 0.7).abs() < 1e-5);
        assert!(
            (decoded[coco::NOSE].z_rel_m - (-0.25 * Z_RANGE_METERS)).abs() < 1e-4,
            "z={}",
            decoded[coco::NOSE].z_rel_m
        );
        assert!((decoded[coco::LEFT_SHOULDER].x_pix - 200.0).abs() < 1e-4);
        assert!((decoded[coco::LEFT_SHOULDER].confidence - 0.6).abs() < 1e-5);
        assert_eq!(decoded[coco::LEFT_ELBOW].confidence, 0.0);
    }

    #[test]
    fn simcc_decode_reads_wholebody_foot_points() {
        let (mut x, mut y, mut z) = empty_simcc(WHOLEBODY_KEYPOINT_COUNT);
        let bins_x = POSE3D_INPUT_WIDTH * 2;
        let bins_y = POSE3D_INPUT_HEIGHT * 2;
        let bins_z = POSE3D_INPUT_DEPTH * 2;
        for (index, (x_bin, y_bin, z_bin, confidence)) in [
            (wholebody::LEFT_BIG_TOE, (300, 430, 144, 0.8)),
            (wholebody::LEFT_SMALL_TOE, (280, 432, 140, 0.7)),
            (wholebody::LEFT_HEEL, (260, 400, 150, 0.6)),
            (wholebody::RIGHT_BIG_TOE, (340, 440, 144, 0.9)),
            (wholebody::RIGHT_SMALL_TOE, (320, 442, 140, 0.75)),
            (wholebody::RIGHT_HEEL, (300, 410, 150, 0.65)),
        ] {
            x[index * bins_x + x_bin] = confidence;
            y[index * bins_y + y_bin] = confidence;
            z[index * bins_z + z_bin] = 0.5;
        }
        let decoded = decode_rtmw3d_simcc(&x, &y, &z).expect("decode");
        assert_eq!(decoded.len(), WHOLEBODY_KEYPOINT_COUNT);
        assert!((decoded[wholebody::LEFT_BIG_TOE].x_pix - 150.0).abs() < 1e-4);
        assert!((decoded[wholebody::LEFT_BIG_TOE].y_pix - 215.0).abs() < 1e-4);
        assert!((decoded[wholebody::LEFT_BIG_TOE].confidence - 0.8).abs() < 1e-5);
        assert!((decoded[wholebody::RIGHT_SMALL_TOE].x_pix - 160.0).abs() < 1e-4);
        assert!((decoded[wholebody::RIGHT_SMALL_TOE].confidence - 0.75).abs() < 1e-5);
        assert_eq!(decoded[wholebody::RIGHT_HEEL].confidence, 0.65);
    }

    #[test]
    fn foot_keypoints_are_confidence_gated_and_averaged_into_toe_midpoints() {
        let mut decoded = [DecodedKeypoint3d {
            x_pix: 144.0,
            y_pix: 192.0,
            z_rel_m: 0.0,
            confidence: 0.9,
        }; WHOLEBODY_KEYPOINT_COUNT];
        // Ankles higher in the crop than the toe/heel points (smaller y_pix).
        decoded[coco::LEFT_ANKLE] = DecodedKeypoint3d {
            x_pix: 130.0,
            y_pix: 300.0,
            z_rel_m: 0.0,
            confidence: 0.95,
        };
        decoded[coco::RIGHT_ANKLE] = DecodedKeypoint3d {
            x_pix: 160.0,
            y_pix: 300.0,
            z_rel_m: 0.0,
            confidence: 0.95,
        };
        decoded[coco::LEFT_KNEE] = DecodedKeypoint3d {
            x_pix: 130.0,
            y_pix: 280.0,
            z_rel_m: 0.0,
            confidence: 0.95,
        };
        decoded[coco::RIGHT_KNEE] = DecodedKeypoint3d {
            x_pix: 160.0,
            y_pix: 280.0,
            z_rel_m: 0.0,
            confidence: 0.95,
        };
        let foot_points = [
            (wholebody::LEFT_BIG_TOE, 126.0, 312.0),
            (wholebody::LEFT_SMALL_TOE, 134.0, 311.0),
            (wholebody::LEFT_HEEL, 131.0, 304.0),
            (wholebody::RIGHT_BIG_TOE, 164.0, 312.0),
            (wholebody::RIGHT_SMALL_TOE, 156.0, 311.0),
            (wholebody::RIGHT_HEEL, 159.0, 304.0),
        ];
        for (index, x_pix, y_pix) in foot_points {
            decoded[index] = DecodedKeypoint3d {
                x_pix,
                y_pix,
                z_rel_m: 0.0,
                confidence: 0.8,
            };
        }
        let crop = CropTransform::from_bbox(BBox::new(0.0, 0.0, 1280.0, 720.0), 1280, 720);
        let (positions, _confidences) = project_to_canonical(&decoded, crop);
        let toes = extract_toes(&decoded, &positions, &crop).expect("valid foot points");
        let left_midpoint = (project_point(&decoded[wholebody::LEFT_BIG_TOE], &crop)
            + project_point(&decoded[wholebody::LEFT_SMALL_TOE], &crop))
            * 0.5;
        assert!((toes[0] - left_midpoint).length() < 1e-5);

        // Low confidence on any toe or heel point drops the frame's toes.
        for index in [
            wholebody::LEFT_BIG_TOE,
            wholebody::LEFT_SMALL_TOE,
            wholebody::LEFT_HEEL,
            wholebody::RIGHT_BIG_TOE,
            wholebody::RIGHT_SMALL_TOE,
            wholebody::RIGHT_HEEL,
        ] {
            let mut gated = decoded;
            gated[index].confidence = 0.05;
            assert_eq!(
                extract_toes(&gated, &positions, &crop),
                None,
                "low confidence foot index {index} must fall back to no toes"
            );
        }

        // An implausible depth spike far from the ankle also falls back safely.
        let mut outlier = decoded;
        outlier[wholebody::LEFT_BIG_TOE].z_rel_m = 2.0;
        assert_eq!(extract_toes(&outlier, &positions, &crop), None);
        // A toe collapsed onto the ankle is rejected as well.
        let mut collapsed = decoded;
        for index in [wholebody::LEFT_BIG_TOE, wholebody::LEFT_SMALL_TOE] {
            collapsed[index].x_pix = decoded[coco::LEFT_ANKLE].x_pix;
            collapsed[index].y_pix = decoded[coco::LEFT_ANKLE].y_pix;
            collapsed[index].z_rel_m = decoded[coco::LEFT_ANKLE].z_rel_m;
        }
        assert_eq!(extract_toes(&collapsed, &positions, &crop), None);
    }

    #[test]
    fn malformed_simcc_outputs_return_chinese_errors() {
        let bins_x = POSE3D_INPUT_WIDTH * 2;
        let bins_y = POSE3D_INPUT_HEIGHT * 2;
        let bins_z = POSE3D_INPUT_DEPTH * 2;
        let x = vec![0.0; 17 * bins_x + 1];
        let y = vec![0.0; 17 * bins_y];
        let z = vec![0.0; 17 * bins_z];
        let error = decode_rtmw3d_simcc(&x, &y, &z).unwrap_err();
        assert!(matches!(error, ExtractionError::InferenceFailed { .. }));
        assert!(error.message_zh().contains("维度异常"));

        let (x, y, z) = empty_simcc(5);
        let error = decode_rtmw3d_simcc(&x, &y, &z).unwrap_err();
        assert!(error.message_zh().contains("关键点数量不足"));
    }

    #[test]
    fn projection_uses_pinhole_geometry_and_canonical_axes() {
        let mut decoded = [DecodedKeypoint3d {
            x_pix: 144.0,
            y_pix: 192.0,
            z_rel_m: 0.0,
            confidence: 0.9,
        }; KEYPOINT_COUNT];
        // Left shoulder appears on viewer right (+x image). Nose is above
        // centre (-y image). Forward depth is root depth times scale.
        decoded[coco::LEFT_SHOULDER] = DecodedKeypoint3d {
            x_pix: 230.0,
            y_pix: 160.0,
            z_rel_m: 0.2,
            confidence: 0.8,
        };
        decoded[coco::NOSE] = DecodedKeypoint3d {
            x_pix: 144.0,
            y_pix: 80.0,
            z_rel_m: 0.0,
            confidence: 0.7,
        };
        let crop = CropTransform::from_bbox(BBox::new(240.0, 60.0, 720.0, 660.0), 1280, 720);
        let (positions, confidences) = project_to_canonical(&decoded, crop);
        let shoulder = positions[coco::LEFT_SHOULDER];
        let nose = positions[coco::NOSE];
        assert!(shoulder.is_finite() && nose.is_finite());
        assert!(confidences[coco::NOSE] > 0.69);
        // Nose above centre has +Y up after canonical mapping.
        assert!(nose.y > 0.0 && shoulder.x > 0.0);
        // Person forward (+Z) points toward camera (-camera z), hence negative
        // numeric z around -5.14m.
        assert!(nose.z < -4.0 && nose.z > -6.5);
        assert!(shoulder.z < nose.z, "closer to camera is less negative");
        // All coordinates are finite in metres.
        assert!(
            positions
                .iter()
                .all(|point| point.is_finite() && point.length() < 20.0)
        );
    }

    #[test]
    fn crop_transform_maps_input_centre_back_to_bbox_centre() {
        let bbox = BBox::new(200.0, 100.0, 600.0, 700.0);
        let crop = CropTransform::from_bbox(bbox, 1280, 720);
        let (x, y) = crop.input_to_source(144.0, 192.0);
        assert!((x - 400.0).abs() < 1e-3);
        assert!((y - 400.0).abs() < 1e-3);
    }

    #[test]
    fn preprocessor_reuses_tensor_buffer_and_matches_allocating_wrapper() {
        let width = 64u32;
        let height = 48u32;
        let mut rgb = vec![0u8; (width * height * 3) as usize];
        for (index, byte) in rgb.iter_mut().enumerate() {
            *byte = (index * 37 % 251) as u8;
        }
        let first_crop = CropTransform::from_bbox(BBox::new(8.0, 4.0, 48.0, 40.0), width, height);
        let second_crop = CropTransform::from_bbox(BBox::new(0.0, 0.0, 64.0, 48.0), width, height);
        let mut preprocessor = Pose3dPreprocessor::new();
        let buffer_ptr = preprocessor
            .fill(&rgb, width, height, first_crop)
            .unwrap()
            .as_ptr();
        let expected = crop_and_normalize_pose3d(&rgb, width, height, first_crop).unwrap();
        let actual = preprocessor.fill(&rgb, width, height, first_crop).unwrap();
        assert_eq!(buffer_ptr, actual.as_ptr(), "tensor buffer must be reused");
        assert_eq!(actual.len(), 3 * POSE3D_INPUT_WIDTH * POSE3D_INPUT_HEIGHT);
        assert_eq!(actual, expected.as_slice());

        let expected_second = crop_and_normalize_pose3d(&rgb, width, height, second_crop).unwrap();
        let actual_second = preprocessor.fill(&rgb, width, height, second_crop).unwrap();
        assert_eq!(buffer_ptr, actual_second.as_ptr());
        assert_eq!(actual_second, expected_second.as_slice());
    }

    #[test]
    fn crop_and_normalize_rejects_mismatched_buffers_in_chinese() {
        let crop = CropTransform::from_bbox(BBox::new(0.0, 0.0, 10.0, 10.0), 10, 10);
        let error = crop_and_normalize_pose3d(&[0u8; 8], 10, 10, crop).unwrap_err();
        assert!(matches!(error, ExtractionError::VideoDecodeFailed { .. }));
        assert!(error.message_zh().contains("3D 姿态预处理"));
    }

    #[test]
    fn candidate_mapping_and_deduplication_keeps_one_box_for_overlapping_views() {
        let mut keypoints = [Keypoint::missing(); 17];
        for kind in KeypointKind::ALL {
            let i = kind.coco_index();
            keypoints[i] = Keypoint::new(0.4 + 0.01 * i as f32, 0.2 + 0.03 * i as f32, 0.85);
        }
        let pose = Pose::new(keypoints);
        let mapped = map_pose_to_full(&pose, 200, 500, 1000);
        let candidate = candidate_from_pose(&mapped, 1000.0, 720.0, 0.25).unwrap();
        assert!(candidate.bbox.center().0 > 400.0);
        let deduped = deduplicate_candidates(vec![
            Candidate {
                bbox: BBox::new(300.0, 100.0, 600.0, 650.0),
                score: 0.8,
            },
            Candidate {
                bbox: BBox::new(305.0, 102.0, 603.0, 648.0),
                score: 0.9,
            },
        ]);
        assert_eq!(deduped.len(), 1);
        assert!(deduped[0].score > 0.89);
    }
}

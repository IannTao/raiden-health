//! Pure SimCC decoding for RTMPose-style ONNX outputs.
//!
//! RTMPose's head turns each keypoint coordinate into a 1-D classification
//! problem. For a 256×192 input the model emits `simcc_x` with 384 bins and
//! `simcc_y` with 512 bins; the values are divided by
//! [`SIMCC_SPLIT_RATIO`] to recover pixel coordinates. This module has no ONNX
//! Runtime dependency, so the contract is testable on any machine.

use crate::keypoint::{Keypoint, KeypointKind, Pose};

/// RTMPose's default SimCC split ratio.
pub const SIMCC_SPLIT_RATIO: f32 = 2.0;

/// Number of keypoints in the COCO body layout.
pub const COCO_KEYPOINT_COUNT: usize = 17;

/// Decoding error for malformed model output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimccError {
    /// Output length is not `17 × bins`.
    WrongShape,
    /// The x and y outputs disagree on keypoint count.
    KeypointCountMismatch,
    /// No bins at all.
    Empty,
}

impl SimccError {
    pub const fn message_zh(self) -> &'static str {
        match self {
            Self::WrongShape => "姿态模型输出维度异常",
            Self::KeypointCountMismatch => "姿态模型坐标轴输出不一致",
            Self::Empty => "姿态模型没有返回关键点",
        }
    }
}

/// Decodes flattened `[17, bins]` SimCC tensors into normalised keypoints.
///
/// `input_width` and `input_height` are the model input dimensions in pixels
/// (192×256 for the bundled RTMPose-s model). The resulting coordinates are
/// `0..1` relative to that input. Preprocessing must map them back to the
/// source frame.
pub fn decode_simcc(
    simcc_x: &[f32],
    simcc_y: &[f32],
    input_width: f32,
    input_height: f32,
) -> Result<Pose, SimccError> {
    if simcc_x.is_empty() || simcc_y.is_empty() {
        return Err(SimccError::Empty);
    }
    if input_width <= 0.0 || input_height <= 0.0 {
        return Err(SimccError::WrongShape);
    }
    let count = COCO_KEYPOINT_COUNT;
    if !simcc_x.len().is_multiple_of(count) || !simcc_y.len().is_multiple_of(count) {
        return Err(SimccError::WrongShape);
    }
    let bins_x = simcc_x.len() / count;
    let bins_y = simcc_y.len() / count;
    if bins_x == 0 || bins_y == 0 {
        return Err(SimccError::Empty);
    }

    let mut keypoints = [Keypoint::missing(); COCO_KEYPOINT_COUNT];
    for (index, slot) in keypoints.iter_mut().enumerate() {
        let row_x = &simcc_x[index * bins_x..(index + 1) * bins_x];
        let row_y = &simcc_y[index * bins_y..(index + 1) * bins_y];
        let (x_bin, x_score) = argmax(row_x);
        let (y_bin, y_score) = argmax(row_y);
        // MMPose combines the two axis responses with their mean and marks the
        // coordinate invalid only when that value is non-positive.
        let confidence = 0.5 * (x_score + y_score);
        if confidence <= 0.0 {
            *slot = Keypoint::missing();
            continue;
        }
        let x = (x_bin as f32 / SIMCC_SPLIT_RATIO) / input_width;
        let y = (y_bin as f32 / SIMCC_SPLIT_RATIO) / input_height;
        *slot = Keypoint::new(x, y, confidence);
    }

    Ok(Pose::new(keypoints))
}

fn argmax(values: &[f32]) -> (usize, f32) {
    let mut best_index = 0;
    let mut best_value = values[0];
    for (index, value) in values.iter().enumerate().skip(1) {
        if *value > best_value {
            best_index = index;
            best_value = *value;
        }
    }
    (best_index, best_value)
}

/// Letterbox transform used to map model keypoints back to the source frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourceMapping {
    pub model_width: f32,
    pub model_height: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub scale: f32,
    pub frame_width: f32,
    pub frame_height: f32,
}

impl SourceMapping {
    pub const fn new(
        model_width: f32,
        model_height: f32,
        offset_x: f32,
        offset_y: f32,
        scale: f32,
        frame_width: f32,
        frame_height: f32,
    ) -> Self {
        Self {
            model_width,
            model_height,
            offset_x,
            offset_y,
            scale,
            frame_width,
            frame_height,
        }
    }

    fn valid(self) -> bool {
        self.model_width > 0.0
            && self.model_height > 0.0
            && self.scale > 0.0
            && self.frame_width > 0.0
            && self.frame_height > 0.0
    }
}

/// Maps keypoints from letterboxed model coordinates back to the source frame.
///
/// `model_width`/`model_height` are the network input size, `offset_x`/
/// `offset_y` the padding in model pixels and `scale` the uniform resize factor
/// used before padding. Coordinates that land outside the source frame are kept
/// as-is; the station self-check rejects them through its margin rule.
pub fn unletterbox(pose: &Pose, mapping: SourceMapping) -> Pose {
    if !mapping.valid() {
        return pose.clone();
    }
    let mut mapped = Pose::default();
    for kind in KeypointKind::ALL {
        let mut keypoint = pose.get(kind);
        if keypoint.confidence > 0.0 {
            keypoint.x = (keypoint.x * mapping.model_width - mapping.offset_x)
                / mapping.scale
                / mapping.frame_width;
            keypoint.y = (keypoint.y * mapping.model_height - mapping.offset_y)
                / mapping.scale
                / mapping.frame_height;
        }
        mapped.set(kind, keypoint);
    }
    mapped
}

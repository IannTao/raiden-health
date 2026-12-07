//! Device-free pose and camera contracts for raiden-health.
//!
//! This crate deliberately has no Bevy, window, audio or hardware dependency:
//!
//! - [`keypoint`] defines the COCO-17 body keypoints and normalised coordinates;
//! - [`simcc`] decodes RTMPose SimCC output, so model output handling is
//!   unit-testable without ONNX Runtime;
//! - [`station`] is the station self-check state machine (visibility, framing,
//!   30–45° front-oblique check and the 1.5 second continuous hold);
//! - [`camera`] defines `CameraSource` plus the fault-injection and
//!   benchmark-video sources;
//! - [`backpressure`] is the bounded latest-only slot used between the worker
//!   and the render thread.
//!
//! The Windows `nokhwa` implementation and the ONNX Runtime session live in
//! `raiden-app`, behind these contracts.

pub mod backpressure;
pub mod camera;
pub mod keypoint;
pub mod simcc;
pub mod station;

pub use camera::{
    CameraError, CameraSource, FaultyCameraSource, VideoFileCameraSource, VideoFrame,
};
pub use keypoint::{Keypoint, KeypointKind, Pose};
pub use simcc::{
    COCO_KEYPOINT_COUNT, SIMCC_SPLIT_RATIO, SimccError, SourceMapping, decode_simcc, unletterbox,
};
pub use station::{
    StationCheck, StationConfig, StationIssue, StationSnapshot, StationState, estimate_yaw_degrees,
    synthetic_pose,
};

pub use backpressure::LatestSlot;

//! Offline video motion extraction engine for `raiden-health` (#98).
//!
//! Pipeline: Windows Media Foundation interval/fps frame extraction →
//! Apache-2.0 RTMW3D-X ONNX 3D pose inference (single-person proposal +
//! tracking) → `raiden-motion` filtering, single-cycle segmentation, skeleton
//! solving and `.rmotion` serialisation.
//!
//! Everything runs locally: no Python runtime, no camera access during offline
//! video parsing and no network requests at runtime.

pub mod cancel;
pub mod error;
pub mod model;
pub mod ort_runtime;
pub mod pose3d_engine;
pub mod tracker;
pub mod video;
pub mod wmf;
pub mod worker;

pub use cancel::CancellationToken;
pub use error::ExtractionError;
pub use model::{
    ModelCandidate, ModelOrigin, ModelResolution, POSE_MODEL_FILE, ValidatedModel,
    locate_model_dir, model_place_guidance, require_model_dir, validate_model_dir,
};
pub use ort_runtime::{
    AccelerationBackend, AccelerationStatus, EpAvailability, EpPreferenceResolution,
    ExecutionProviderPreference,
};
pub use pose3d_engine::{FrameEstimator, Pose3dEngine};
pub use tracker::{BBox, Candidate, PersonTracker, TrackerConfig};
pub use video::{ExtractSpec, ExtractedFrame, RawFrame, RawVideoReader, Resampler, VideoMetadata};
pub use worker::{
    CollectionOutput, CollectionStats, DEFAULT_TARGET_FPS, ExtractionEvent, ExtractionMode,
    ExtractionOutput, ExtractionProgress, ExtractionRequest, ExtractionStage, ExtractionStats,
    ExtractionTask, FRAME_QUEUE_CAPACITY, ThroughputEstimate, compute_throughput, extract_blocking,
};

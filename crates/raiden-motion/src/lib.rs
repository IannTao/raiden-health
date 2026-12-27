//! Pure-Rust motion foundation for video-derived exercise clips.
//!
//! The crate is intentionally free of Bevy, UI, camera and system-device
//! dependencies: it takes standard 3D keypoint sequences, filters them, finds a
//! single repetition cycle, solves the canonical 17-bone humanoid pose used by
//! `raiden-health`, blends a seamless loop and serialises a versioned `.rmotion`
//! clip with an embedded [`clip::KinematicTemplate`].

use std::collections::BTreeMap;

use crate::clip::{MotionClip, MotionKeyframe, SCHEMA_VERSION};
use crate::error::{MotionError, role_name};
use crate::filter::{FilterConfig, FilterReport, filter_sequence};
use crate::segment::{
    CycleSelection, SegmentConfig, SegmentReport, loop_blend_keyframes, segment_sequence,
};
use crate::solver::{SolverConfig, SolverReport, solve_sequence};

pub mod clip;
pub mod collection;
pub mod error;
pub mod filter;
pub mod geometry;
pub mod pose3d;
pub mod segment;
pub mod solver;

pub use clip::KinematicTemplate as MotionTemplate;
pub use clip::{
    GENERIC_2D_ROLES, GENERIC_MAX_CYCLE_SECONDS, GENERIC_MIN_AMPLITUDE_RAD,
    GENERIC_MIN_CYCLE_SECONDS, GENERIC_MIN_HYSTERESIS_GAP_RAD, KinematicDriver, KinematicTemplate,
    PHASE_SAMPLE_COUNT, has_generic_2d_mapping,
};
pub use collection::{
    ActionCluster, ActionOccurrence, ActivityFilterReport, ActivitySegment, CollectionConfig,
    ExerciseCollection, ExerciseFingerprint, LibraryMatch, RepCandidate, RepQuality,
    analyze_collection, best_library_match, fingerprint_from_clip, fingerprint_from_template,
};
pub use error::{MotionError as Error, OcclusionInterval};
pub use geometry::CORE_BONE_COUNT;
pub use pose3d::{KEYPOINT_COUNT, Pose3dFrame, Pose3dSequence, coco, h36m};
pub use raiden_avatar::BoneRole;

/// Explicit crop applied before filtering and segmentation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CropRange {
    /// Inclusive frame range `[start_frame, end_frame]`.
    Frames {
        start_frame: usize,
        end_frame: usize,
    },
    /// Inclusive time range `[start_sec, end_sec]`, relative to the first frame.
    Seconds { start_sec: f32, end_sec: f32 },
}

/// Full configuration for [`build_motion_clip`].
#[derive(Debug, Clone)]
pub struct MotionOptions {
    /// Optional pre-crop for long compilation videos.
    pub crop: Option<CropRange>,
    /// Automatic single-cycle detection or explicit cycle override.
    pub cycle: CycleSelection,
    /// Confidence gate, interpolation and One-Euro filter settings.
    pub filter: FilterConfig,
    /// Cycle detection and loop blending settings.
    pub segmentation: SegmentConfig,
    /// Canonical skeleton solver settings.
    pub solver: SolverConfig,
    /// Free-form clip metadata.
    pub metadata: BTreeMap<String, String>,
}

impl Default for MotionOptions {
    fn default() -> Self {
        Self {
            crop: None,
            cycle: CycleSelection::Auto,
            filter: FilterConfig::default(),
            segmentation: SegmentConfig::default(),
            solver: SolverConfig::default(),
            metadata: BTreeMap::new(),
        }
    }
}

/// Pipeline reports and output clip.
#[derive(Debug, Clone)]
pub struct MotionResult {
    /// Validated `.rmotion` clip with embedded kinematic template.
    pub clip: MotionClip,
    /// Extracted kinematic template (also stored in `clip.kinematic_template`).
    pub template: KinematicTemplate,
    /// Filter diagnostics.
    pub filter_report: FilterReport,
    /// Segmentation diagnostics.
    pub segment_report: SegmentReport,
    /// Solver diagnostics.
    pub solver_report: SolverReport,
}

/// Runs the complete filter → segment → solve → loop-blend → clip pipeline.
pub fn build_motion_clip(
    sequence: &Pose3dSequence,
    options: &MotionOptions,
) -> Result<MotionResult, MotionError> {
    if sequence.is_empty() {
        return Err(MotionError::EmptySequence);
    }
    if !sequence.fps.is_finite() || sequence.fps <= 0.0 {
        return Err(MotionError::InvalidFps { fps: sequence.fps });
    }
    let min_frames = options.segmentation.min_frames.max(2);
    if sequence.len() < min_frames {
        return Err(MotionError::TooShort {
            frames: sequence.len(),
            min_frames,
        });
    }
    let cropped = match options.crop {
        None => sequence.clone(),
        Some(CropRange::Frames {
            start_frame,
            end_frame,
        }) => sequence.crop_frames(start_frame, end_frame)?,
        Some(CropRange::Seconds { start_sec, end_sec }) => {
            sequence.crop_seconds(start_sec, end_sec)?
        }
    };
    if cropped.len() < min_frames {
        return Err(MotionError::TooShort {
            frames: cropped.len(),
            min_frames,
        });
    }

    let filtered = filter_sequence(&cropped, &options.filter)?;
    let segment_report = segment_sequence(
        &filtered.frames,
        filtered.fps,
        options.cycle,
        &options.segmentation,
    )?;
    let segment_frames = &filtered.frames[segment_report.start_frame..=segment_report.end_frame];
    let solved = solve_sequence(segment_frames, &options.solver)?;
    let mut keyframes: Vec<MotionKeyframe> =
        solved.poses.into_iter().map(MotionKeyframe::from).collect();
    if keyframes.len() < min_frames {
        return Err(MotionError::TooShort {
            frames: keyframes.len(),
            min_frames,
        });
    }
    loop_blend_keyframes(&mut keyframes, options.segmentation.blend_fraction)?;
    let cycle_seconds = (keyframes.len().saturating_sub(1)) as f32 / filtered.fps;

    let mut metadata = options.metadata.clone();
    metadata
        .entry("generator".to_string())
        .or_insert_with(|| "raiden-motion".to_string());
    metadata
        .entry("primary_joint".to_string())
        .or_insert_with(|| role_name(segment_report.primary_role).to_string());
    let mut clip = MotionClip {
        schema_version: SCHEMA_VERSION,
        fps: filtered.fps,
        cycle_seconds,
        metadata,
        keyframes,
        kinematic_template: None,
    };
    clip.validate()?;
    let template = KinematicTemplate::extract(&clip);
    template.validate()?;
    clip.kinematic_template = Some(template.clone());
    clip.validate()?;
    Ok(MotionResult {
        clip,
        template,
        filter_report: filtered.report,
        segment_report,
        solver_report: solved.report,
    })
}

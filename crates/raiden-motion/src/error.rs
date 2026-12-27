//! Structured Chinese diagnostics for the motion pipeline and `.rmotion` files.

use std::fmt;

use raiden_avatar::BoneRole;

/// One contiguous invalid/occluded keypoint interval, in frame indices of the
/// sequence being processed.
#[derive(Debug, Clone, PartialEq)]
pub struct OcclusionInterval {
    /// Stable machine-readable joint name (for example `left_wrist`).
    pub joint: &'static str,
    /// Chinese joint label shown to the user.
    pub joint_label: &'static str,
    /// First invalid frame (inclusive).
    pub start_frame: usize,
    /// Last invalid frame (inclusive).
    pub end_frame: usize,
    /// Duration of the interval in seconds.
    pub seconds: f32,
}

impl fmt::Display for OcclusionInterval {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}（{}）第 {}–{} 帧（{:.2} 秒）",
            self.joint_label, self.joint, self.start_frame, self.end_frame, self.seconds
        )
    }
}

/// Every recoverable or fatal problem the motion crate reports.
///
/// Error messages are user-facing Chinese sentences so the upper layer can
/// surface them without reinterpreting internal codes. Structured variants keep
/// coverage ratios, frame intervals and offending bone names inspectable.
#[derive(Debug, Clone, PartialEq)]
pub enum MotionError {
    /// The input sequence contains no frames.
    EmptySequence,
    /// The input or cropped sequence is too short to form a cycle.
    TooShort { frames: usize, min_frames: usize },
    /// Sequence fps is missing, non-positive or non-finite.
    InvalidFps { fps: f32 },
    /// Frame timestamps are not finite or go backwards.
    InvalidTimestamp { frame: usize },
    /// An explicit inclusive frame crop is out of bounds.
    InvalidCrop {
        start_frame: usize,
        end_frame: usize,
        frame_count: usize,
    },
    /// An explicit time crop is invalid or selects no frames.
    InvalidCropSeconds {
        start_sec: f32,
        end_sec: f32,
        reason: String,
    },
    /// An explicit cycle override is out of bounds or too short.
    InvalidCycleRange {
        start_frame: usize,
        end_frame: usize,
        frame_count: usize,
        min_frames: usize,
    },
    /// Overall required-keypoint coverage is below the configured minimum.
    LowCoverage {
        coverage: f32,
        required: f32,
        intervals: Vec<OcclusionInterval>,
    },
    /// Long-video collection analysis found too few confident frames.
    CollectionLowConfidence { coverage: f32, required: f32 },
    /// Long-video collection analysis found no sustained periodic motion.
    CollectionNoActiveSegments {
        frames: usize,
        filtered_rest_seconds: f32,
    },
    /// A keypoint is occluded/low-confidence for longer than interpolation can
    /// safely bridge, so no malformed skeleton is produced.
    OcclusionTooLong {
        max_gap_seconds: f32,
        intervals: Vec<OcclusionInterval>,
    },
    /// Skeleton geometry is degenerate (zero-length bone, no periodic motion).
    DegenerateSkeleton { frame: usize, reason: String },
    /// The solver produced a non-finite or non-unit quaternion.
    NonFinitePose { frame: usize, role: BoneRole },
    /// `.rmotion` JSON could not be parsed at all.
    ClipJson(String),
    /// `.rmotion` top-level or typed field is malformed.
    ClipFormat(String),
    /// `.rmotion` schema version is unsupported.
    ClipUnsupportedVersion { found: String },
    /// `.rmotion` keyframe array is empty.
    ClipEmptyKeyframes,
    /// `.rmotion` keyframe array has too few frames for a loop clip.
    ClipTooFewKeyframes { count: usize },
    /// `.rmotion` fps is non-positive, non-finite or unreasonably large.
    ClipInvalidFps { value: String },
    /// `.rmotion` `cycle_seconds` is non-positive or non-finite.
    ClipInvalidCycleSeconds { value: String },
    /// A keyframe is missing one of the 17 required core bones.
    ClipMissingCoreBone { frame: usize, role: BoneRole },
    /// A keyframe contains a bone name outside the 17 core roles.
    ClipUnknownBone { frame: usize, name: String },
    /// A keyframe quaternion is non-finite or not unit length.
    ClipInvalidQuaternion { frame: usize, role: BoneRole },
    /// A keyframe numeric field is non-finite or not a number.
    ClipNonFiniteNumber { frame: usize, field: String },
    /// `cycle_seconds` does not match the keyframe spacing implied by fps.
    ClipTimingMismatch { cycle_seconds: f32, expected: f32 },
    /// The embedded kinematic template is malformed.
    ClipInvalidTemplate(String),
    /// File I/O failed while loading or saving a clip.
    ClipIo(String),
}

impl MotionError {
    /// Stable error code for logs and tests that should not match on prose.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::EmptySequence => "MOTION_EMPTY_SEQUENCE",
            Self::TooShort { .. } => "MOTION_TOO_SHORT",
            Self::InvalidFps { .. } => "MOTION_INVALID_FPS",
            Self::InvalidTimestamp { .. } => "MOTION_INVALID_TIMESTAMP",
            Self::InvalidCrop { .. } => "MOTION_INVALID_CROP",
            Self::InvalidCropSeconds { .. } => "MOTION_INVALID_CROP_SECONDS",
            Self::InvalidCycleRange { .. } => "MOTION_INVALID_CYCLE_RANGE",
            Self::LowCoverage { .. } => "MOTION_LOW_COVERAGE",
            Self::CollectionLowConfidence { .. } => "MOTION_COLLECTION_LOW_CONFIDENCE",
            Self::CollectionNoActiveSegments { .. } => "MOTION_COLLECTION_NO_ACTIVE",
            Self::OcclusionTooLong { .. } => "MOTION_OCCLUSION_TOO_LONG",
            Self::DegenerateSkeleton { .. } => "MOTION_DEGENERATE_SKELETON",
            Self::NonFinitePose { .. } => "MOTION_NON_FINITE_POSE",
            Self::ClipJson(_) => "CLIP_JSON",
            Self::ClipFormat(_) => "CLIP_FORMAT",
            Self::ClipUnsupportedVersion { .. } => "CLIP_UNSUPPORTED_VERSION",
            Self::ClipEmptyKeyframes => "CLIP_EMPTY_KEYFRAMES",
            Self::ClipTooFewKeyframes { .. } => "CLIP_TOO_FEW_KEYFRAMES",
            Self::ClipInvalidFps { .. } => "CLIP_INVALID_FPS",
            Self::ClipInvalidCycleSeconds { .. } => "CLIP_INVALID_CYCLE_SECONDS",
            Self::ClipMissingCoreBone { .. } => "CLIP_MISSING_CORE_BONE",
            Self::ClipUnknownBone { .. } => "CLIP_UNKNOWN_BONE",
            Self::ClipInvalidQuaternion { .. } => "CLIP_INVALID_QUATERNION",
            Self::ClipNonFiniteNumber { .. } => "CLIP_NON_FINITE_NUMBER",
            Self::ClipTimingMismatch { .. } => "CLIP_TIMING_MISMATCH",
            Self::ClipInvalidTemplate(_) => "CLIP_INVALID_TEMPLATE",
            Self::ClipIo(_) => "CLIP_IO",
        }
    }
}

fn format_intervals(intervals: &[OcclusionInterval]) -> String {
    if intervals.is_empty() {
        return "无具体区间".to_string();
    }
    intervals
        .iter()
        .take(6)
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("；")
}

impl fmt::Display for MotionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptySequence => write!(formatter, "动作序列为空，没有可解析的 3D 关节点帧。"),
            Self::TooShort { frames, min_frames } => write!(
                formatter,
                "动作序列过短：仅 {frames} 帧，至少需要 {min_frames} 帧才能切出并求解一个完整动作周期。"
            ),
            Self::InvalidFps { fps } => {
                write!(formatter, "动作序列帧率无效：fps={fps}（必须为有限正数）。")
            }
            Self::InvalidTimestamp { frame } => write!(
                formatter,
                "第 {frame} 帧时间戳无效或早于上一帧（必须为有限且单调不减的秒数）。"
            ),
            Self::InvalidCrop {
                start_frame,
                end_frame,
                frame_count,
            } => write!(
                formatter,
                "显式裁剪区间无效：[{start_frame}, {end_frame}]（序列共 {frame_count} 帧，需满足 start ≤ end < 帧数）。"
            ),
            Self::InvalidCropSeconds {
                start_sec,
                end_sec,
                reason,
            } => write!(
                formatter,
                "按时间裁剪区间无效：[{start_sec}, {end_sec}] 秒（{reason}）。"
            ),
            Self::InvalidCycleRange {
                start_frame,
                end_frame,
                frame_count,
                min_frames,
            } => write!(
                formatter,
                "显式循环区间无效：[{start_frame}, {end_frame}]（序列共 {frame_count} 帧，需满足 start < end < 帧数且至少包含 {min_frames} 帧）。"
            ),
            Self::LowCoverage {
                coverage,
                required,
                intervals,
            } => write!(
                formatter,
                "动作序列关键点覆盖率过低：实际覆盖 {:.1}%，要求至少 {:.1}%。问题区间：{}。",
                coverage * 100.0,
                required * 100.0,
                format_intervals(intervals)
            ),
            Self::CollectionLowConfidence { coverage, required } => write!(
                formatter,
                "整段视频的关键点置信度过低：有效帧占比 {:.1}%，低于所需的 {:.1}%，未能切出可用动作段。请确认人物全身入镜、光线充足且未被遮挡。",
                coverage * 100.0,
                required * 100.0
            ),
            Self::CollectionNoActiveSegments {
                frames,
                filtered_rest_seconds,
            } => write!(
                formatter,
                "整段视频里没有检测到持续的动作周期（共 {frames} 帧，约 {:.1} 秒可能为站立讲解、组间休息或转场画面），未能生成动作候选。请确认视频中包含清晰的重复动作。",
                filtered_rest_seconds
            ),
            Self::OcclusionTooLong {
                max_gap_seconds,
                intervals,
            } => write!(
                formatter,
                "关键点高遮挡/低置信度持续时间过长，超过可安全插值恢复的 {:.2} 秒上限，已拒绝生成畸形骨骼。问题区间：{}。",
                max_gap_seconds,
                format_intervals(intervals)
            ),
            Self::DegenerateSkeleton { frame, reason } => write!(
                formatter,
                "第 {frame} 帧骨骼几何退化，无法可靠求解：{reason}。"
            ),
            Self::NonFinitePose { frame, role } => write!(
                formatter,
                "第 {frame} 帧求解得到的「{}」四元数或根骨位移出现 NaN/Inf 或非单位长度，已拒绝输出。",
                role.label()
            ),
            Self::ClipJson(message) => {
                write!(
                    formatter,
                    "无法解析 .rmotion 文件：不是合法 JSON（{message}）。"
                )
            }
            Self::ClipFormat(message) => write!(formatter, ".rmotion 文件格式无效：{message}。"),
            Self::ClipUnsupportedVersion { found } => write!(
                formatter,
                "不支持的 .rmotion 版本：schema_version={found}（仅支持 1）。"
            ),
            Self::ClipEmptyKeyframes => {
                write!(formatter, ".rmotion 文件关键帧序列为空，没有可用的动作帧。")
            }
            Self::ClipTooFewKeyframes { count } => write!(
                formatter,
                ".rmotion 文件关键帧过少：仅 {count} 帧，至少需要 2 帧才能表示循环动作。"
            ),
            Self::ClipInvalidFps { value } => write!(
                formatter,
                ".rmotion 文件帧率 fps 无效：{value}（必须为有限正数且不超过 1000）。"
            ),
            Self::ClipInvalidCycleSeconds { value } => write!(
                formatter,
                ".rmotion 文件 cycle_seconds 无效：{value}（必须为有限正数）。"
            ),
            Self::ClipMissingCoreBone { frame, role } => write!(
                formatter,
                "第 {frame} 帧关键帧缺少核心骨骼「{}」（{}）。",
                role.label(),
                role_name(*role)
            ),
            Self::ClipUnknownBone { frame, name } => write!(
                formatter,
                "第 {frame} 帧关键帧包含未知或非核心骨骼「{name}」（仅允许 17 块核心骨）。"
            ),
            Self::ClipInvalidQuaternion { frame, role } => write!(
                formatter,
                "第 {frame} 帧关键帧骨骼「{}」的四元数无效：必须为 4 个有限数值且单位长度。",
                role.label()
            ),
            Self::ClipNonFiniteNumber { frame, field } => write!(
                formatter,
                "第 {frame} 帧关键帧字段「{field}」不是有限数值（不允许 NaN/Inf）。"
            ),
            Self::ClipTimingMismatch {
                cycle_seconds,
                expected,
            } => write!(
                formatter,
                ".rmotion 文件 cycle_seconds 与关键帧/帧率不匹配：cycle_seconds={cycle_seconds:.4}，按 {expected:.4} 秒校验失败。"
            ),
            Self::ClipInvalidTemplate(reason) => {
                write!(formatter, ".rmotion 运动学模板无效：{reason}。")
            }
            Self::ClipIo(message) => {
                write!(formatter, "读写 .rmotion 文件失败：{message}。")
            }
        }
    }
}

impl std::error::Error for MotionError {}

/// Canonical core bone serialization name.
pub(crate) const fn role_name(role: BoneRole) -> &'static str {
    match role {
        BoneRole::Hips => "Hips",
        BoneRole::Spine => "Spine",
        BoneRole::Chest => "Chest",
        BoneRole::Neck => "Neck",
        BoneRole::Head => "Head",
        BoneRole::LeftUpperArm => "LeftUpperArm",
        BoneRole::LeftForeArm => "LeftForeArm",
        BoneRole::LeftHand => "LeftHand",
        BoneRole::RightUpperArm => "RightUpperArm",
        BoneRole::RightForeArm => "RightForeArm",
        BoneRole::RightHand => "RightHand",
        BoneRole::LeftThigh => "LeftThigh",
        BoneRole::LeftShin => "LeftShin",
        BoneRole::LeftFoot => "LeftFoot",
        BoneRole::RightThigh => "RightThigh",
        BoneRole::RightShin => "RightShin",
        BoneRole::RightFoot => "RightFoot",
        _ => "Unknown",
    }
}

/// Parses a core bone serialization name.
pub(crate) fn role_from_name(name: &str) -> Option<BoneRole> {
    raiden_avatar::CORE_BONES
        .into_iter()
        .find(|role| role_name(*role) == name)
}

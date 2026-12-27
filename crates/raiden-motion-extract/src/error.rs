//! User-facing Chinese diagnostics for offline video motion extraction.
//!
//! Every failure path (video container/codec, model discovery/validation,
//! missing body, low confidence/occlusion, motion pipeline rejection and
//! cancellation) has a stable machine code plus a concise Chinese explanation
//! and an actionable hint for the import UI.

use std::fmt;

use raiden_motion::error::MotionError;

/// Failure reported by the extraction engine or its background worker.
#[derive(Debug, Clone, PartialEq)]
pub enum ExtractionError {
    /// Request parameters are missing or nonsensical.
    InvalidRequest(String),
    /// The video file could not be opened by Media Foundation.
    VideoOpenFailed { detail: String },
    /// Media Foundation could not produce RGB frames for the container/codec.
    VideoUnsupportedFormat { detail: String },
    /// A sample could not be decoded or returned malformed pixels.
    VideoDecodeFailed { detail: String },
    /// Video metadata (duration/size/fps) was unavailable or invalid.
    VideoMetadataFailed { detail: String },
    /// The requested time slice contains no decodable frames.
    EmptyRange { start_sec: f32, end_sec: f32 },
    /// The requested range falls outside the video duration.
    RangeOutOfBounds {
        start_sec: f32,
        end_sec: f32,
        duration_sec: f32,
    },
    /// No candidate offline 3D model directory validated.
    ModelDirNotFound,
    /// The explicit model path exists but is not a directory.
    ModelNotADirectory,
    /// A required model file is absent.
    ModelMissingFile { file: &'static str },
    /// A required model file is suspiciously small (LFS pointer, stub or
    /// truncated download).
    ModelTooSmall {
        file: &'static str,
        actual: u64,
        minimum: u64,
    },
    /// ONNX Runtime or the 3D model could not be loaded (for example a
    /// corrupted file or missing runtime DLL).
    ModelLoadFailed { detail: String },
    /// A required ONNX output tensor or runtime response was malformed.
    InferenceFailed { detail: String },
    /// No full human body was found in any extracted frame.
    NoPersonDetected { frames: usize },
    /// The motion pipeline rejected the pose sequence with its own structured
    /// Chinese diagnostic (coverage, occlusion, degeneracy, ...).
    Motion(MotionError),
    /// The background worker thread panicked.
    WorkerPanicked(String),
}

impl ExtractionError {
    /// Stable machine-readable code for tests and logs.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest(_) => "EXTRACT_INVALID_REQUEST",
            Self::VideoOpenFailed { .. } => "EXTRACT_VIDEO_OPEN",
            Self::VideoUnsupportedFormat { .. } => "EXTRACT_VIDEO_UNSUPPORTED",
            Self::VideoDecodeFailed { .. } => "EXTRACT_VIDEO_DECODE",
            Self::VideoMetadataFailed { .. } => "EXTRACT_VIDEO_METADATA",
            Self::EmptyRange { .. } => "EXTRACT_EMPTY_RANGE",
            Self::RangeOutOfBounds { .. } => "EXTRACT_RANGE_OUT_OF_BOUNDS",
            Self::ModelDirNotFound => "EXTRACT_MODEL_DIR_NOT_FOUND",
            Self::ModelNotADirectory => "EXTRACT_MODEL_NOT_DIR",
            Self::ModelMissingFile { .. } => "EXTRACT_MODEL_MISSING_FILE",
            Self::ModelTooSmall { .. } => "EXTRACT_MODEL_TOO_SMALL",
            Self::ModelLoadFailed { .. } => "EXTRACT_MODEL_LOAD",
            Self::InferenceFailed { .. } => "EXTRACT_INFERENCE",
            Self::NoPersonDetected { .. } => "EXTRACT_NO_PERSON",
            Self::Motion(error) => error.code(),
            Self::WorkerPanicked(_) => "EXTRACT_WORKER_PANICKED",
        }
    }

    /// Primary Chinese message suitable for a toast or error card.
    pub fn message_zh(&self) -> String {
        match self {
            Self::InvalidRequest(reason) => format!("视频解析请求无效：{reason}。"),
            Self::VideoOpenFailed { detail } => {
                format!("无法打开本地视频文件：{detail}。请确认文件存在且未被其他程序占用。")
            }
            Self::VideoUnsupportedFormat { detail } => format!(
                "当前视频的封装或编码无法解码：{detail}。请使用 Windows Media Foundation 支持的\
                 编码（例如 H.264 / HEVC MP4）；必要时可先用系统或常用工具转为 H.264 MP4 后重试。"
            ),
            Self::VideoDecodeFailed { detail } => {
                format!("视频解码过程中出现问题：{detail}。请确认视频文件完整无损。")
            }
            Self::VideoMetadataFailed { detail } => {
                format!("无法读取视频元数据（时长/分辨率/帧率）：{detail}。")
            }
            Self::EmptyRange { start_sec, end_sec } => format!(
                "所选区间 [{start_sec:.2}, {end_sec:.2}] 秒内没有可解码的视频帧，请调整起止时间。"
            ),
            Self::RangeOutOfBounds {
                start_sec,
                end_sec,
                duration_sec,
            } => format!(
                "所选区间 [{start_sec:.2}, {end_sec:.2}] 秒超出视频时长（{duration_sec:.2} 秒）。"
            ),
            Self::ModelDirNotFound => "未找到离线 3D 姿态模型目录（RTMW3D-X ONNX）。".to_string(),
            Self::ModelNotADirectory => "所选模型路径不是可用的文件夹。".to_string(),
            Self::ModelMissingFile { file } => {
                format!("离线 3D 姿态模型缺少必需文件：{file}。")
            }
            Self::ModelTooSmall {
                file,
                actual,
                minimum,
            } => format!(
                "离线 3D 姿态模型文件不完整：{file} 仅 {actual} 字节，至少需要 {minimum} 字节\
                 （可能是 LFS 指针、占位文件或下载被截断）。"
            ),
            Self::ModelLoadFailed { detail } => {
                format!("无法加载离线 3D 姿态模型：{detail}。")
            }
            Self::InferenceFailed { detail } => {
                format!("3D 姿态推理输出异常：{detail}。")
            }
            Self::NoPersonDetected { frames } => format!(
                "未检测到完整人体：共抽取 {frames} 帧，但没有找到包含全身关键点的主目标。\
                 请确保人物完整入镜、光线充足且未被遮挡。"
            ),
            Self::Motion(error) => error.to_string(),
            Self::WorkerPanicked(detail) => {
                format!("后台视频解析线程异常退出：{detail}。")
            }
        }
    }

    /// Actionable Chinese hint shown underneath the primary message.
    pub fn guidance_zh(&self) -> String {
        match self {
            Self::InvalidRequest(_) => "请检查视频路径、起止时间和目标帧率是否有效。".to_string(),
            Self::VideoOpenFailed { .. } => {
                "请确认视频文件存在、未被移动或删除，并且当前账号有读取权限。".to_string()
            }
            Self::VideoUnsupportedFormat { .. } => {
                "建议将视频转为 H.264 编码的 MP4（例如 1080p / 30fps），再导入解析。".to_string()
            }
            Self::VideoDecodeFailed { .. } | Self::VideoMetadataFailed { .. } => {
                "视频可能损坏或只下载了一部分，请重新获取完整视频后重试。".to_string()
            }
            Self::EmptyRange { .. } | Self::RangeOutOfBounds { .. } => {
                "请把区间起点和终点调整到视频时长以内，并确保区间长度足够完成一个动作。"
                    .to_string()
            }
            Self::ModelDirNotFound => crate::model::model_place_guidance(),
            Self::ModelNotADirectory => {
                "请在设置中选择包含 RTMW3D-X ONNX 文件的文件夹，或设置环境变量 RAIDEN_POSE3D_DIR。"
                    .to_string()
            }
            Self::ModelMissingFile { .. } | Self::ModelTooSmall { .. } => {
                crate::model::model_place_guidance()
            }
            Self::ModelLoadFailed { detail } if detail.contains("onnxruntime.dll") => {
                "请将 assets/runtime/onnxruntime.dll 放到程序目录或 assets/runtime/，\
                 或设置 RAIDEN_ORT_DYLIB 指向运行时 DLL。"
                    .to_string()
            }
            Self::ModelLoadFailed { .. } => {
                "模型文件可能损坏；请重新下载 Apache-2.0 RTMW3D-X ONNX 并覆盖原文件。\
                 本程序运行期不会联网下载模型。"
                    .to_string()
            }
            Self::InferenceFailed { .. } => {
                "请确认模型为 RTMW3D-X（输入 1×3×384×288、输出 simcc_x/y/z 的 COCO-WholeBody-133 版本）。"
                    .to_string()
            }
            Self::NoPersonDetected { .. } => {
                "建议从视频中裁剪出单人、全身、正面或前斜 30°–45° 的清晰片段（8–15 秒）再解析。"
                    .to_string()
            }
            Self::Motion(error) => match error {
                MotionError::LowCoverage { .. } => {
                    "请选择人物全身清晰、主体占画面比例更大的片段，避免严重遮挡或远景。".to_string()
                }
                MotionError::OcclusionTooLong { .. } => {
                    "某段时间关键点被遮挡过久；请避开换动作、擦汗或走出画面的部分。".to_string()
                }
                MotionError::CollectionLowConfidence { .. } => {
                    "请确认人物全身入镜、光线充足且没有被长时间遮挡，再重新解析长合集。"
                        .to_string()
                }
                MotionError::CollectionNoActiveSegments { .. } => {
                    "请确认视频中包含清晰的重复动作片段；如果只是站立讲解或休息，可以换一段视频。"
                        .to_string()
                }
                _ => "请尝试换一段动作更完整、更稳定的视频片段。".to_string(),
            },
            Self::WorkerPanicked(_) => "请重试；如仍失败请重启应用后再试。".to_string(),
        }
    }
}

impl fmt::Display for ExtractionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.message_zh())
    }
}

impl std::error::Error for ExtractionError {}

impl From<MotionError> for ExtractionError {
    fn from(error: MotionError) -> Self {
        Self::Motion(error)
    }
}

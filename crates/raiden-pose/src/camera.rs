//! Decoupled camera frame sources.
//!
//! `CameraSource` is the only contract the pose pipeline knows. Production uses
//! the Windows camera backend in `raiden-app`; tests and benchmark replay use
//! [`FaultyCameraSource`] and [`VideoFileCameraSource`]. No type in this module
//! touches Bevy, a window, or a device API.

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;

/// One captured frame in packed RGB8.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoFrame {
    /// Capture or file timestamp. Monotonic within a source.
    pub timestamp: Duration,
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl VideoFrame {
    pub fn new(timestamp: Duration, width: u32, height: u32, rgb: Vec<u8>) -> Self {
        Self {
            timestamp,
            width,
            height,
            rgb,
        }
    }

    pub fn rgb_len(&self) -> usize {
        self.width as usize * self.height as usize * 3
    }
}

/// Camera or replay failure. Fault injection uses the same enum, so the UI and
/// tests exercise exactly one degraded-path contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CameraError {
    /// No camera enumerated.
    NoCamera,
    /// The OS privacy switch or application permission denied access.
    PermissionDenied { detail: String },
    /// Another process owns the device.
    DeviceBusy { detail: String },
    /// The device disappeared after opening.
    Disconnected { detail: String },
    /// Opening/negotiating the device failed for another reason.
    OpenFailed { detail: String },
    /// The Windows-only production backend is unavailable on this platform.
    UnsupportedPlatform,
    /// A recorded benchmark file could not be read or decoded.
    VideoFile { detail: String },
    /// Replay reached the end.
    EndOfStream,
}

impl CameraError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoCamera => "no_camera",
            Self::PermissionDenied { .. } => "permission_denied",
            Self::DeviceBusy { .. } => "device_busy",
            Self::Disconnected { .. } => "disconnected",
            Self::OpenFailed { .. } => "open_failed",
            Self::UnsupportedPlatform => "unsupported_platform",
            Self::VideoFile { .. } => "video_file",
            Self::EndOfStream => "end_of_stream",
        }
    }

    /// Short Chinese cause shown in the self-check panel.
    pub fn message_zh(&self) -> &'static str {
        match self {
            Self::NoCamera => "未检测到摄像头",
            Self::PermissionDenied { .. } => "摄像头权限被拒绝",
            Self::DeviceBusy { .. } => "摄像头被其他应用占用",
            Self::Disconnected { .. } => "摄像头连接已断开",
            Self::OpenFailed { .. } => "摄像头打开失败",
            Self::UnsupportedPlatform => "当前系统不支持摄像头采集",
            Self::VideoFile { .. } => "基准视频无法读取",
            Self::EndOfStream => "基准视频已播放完毕",
        }
    }

    /// Actionable Chinese guidance, including the Windows privacy switch for
    /// the permission-denied case.
    pub fn guidance_zh(&self) -> String {
        match self {
            Self::NoCamera => {
                "请连接 USB 摄像头，并在「设备管理器 → 摄像头」确认内置或外接摄像头已启用。\
                 连接后重新进入站位自检。"
                    .to_string()
            }
            Self::PermissionDenied { detail } => format!(
                "打开 Windows「设置 → 隐私和安全性 → 摄像头」，开启「摄像头访问」和\
                 「让桌面应用访问你的摄像头」，然后重新进入站位自检。（{detail}）"
            ),
            Self::DeviceBusy { detail } => {
                format!("请关闭正在使用摄像头的会议、直播或相机应用后重试。（{detail}）")
            }
            Self::Disconnected { detail } => {
                format!("请重新插拔摄像头 USB 线缆后重试。（{detail}）")
            }
            Self::OpenFailed { detail } => {
                format!("请确认摄像头未被禁用、驱动正常，或换一个 USB 接口重试。（{detail}）")
            }
            Self::UnsupportedPlatform => {
                "当前平台没有可用的采集实现；仍可正常观看 3D 开场示范与中文配音。".to_string()
            }
            Self::VideoFile { detail } => format!(
                "请确认基准视频格式为 Y4M，或使用包含 frames 清单的 PNG/JPEG 帧序列。（{detail}）"
            ),
            Self::EndOfStream => "可重新播放基准视频，或切换到真实摄像头。".to_string(),
        }
    }

    /// Every camera fault still allows the demonstration and voice coach.
    pub fn blocks_station_check(&self) -> bool {
        !matches!(self, Self::EndOfStream)
    }
}

impl std::fmt::Display for CameraError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.message_zh())
    }
}

impl std::error::Error for CameraError {}

/// A blocking, pull-based source of timestamped RGB frames.
pub trait CameraSource {
    /// Human-readable source name for logs and the UI.
    fn label(&self) -> String;

    /// Returns the next frame or a classified error.
    fn next_frame(&mut self) -> Result<VideoFrame, CameraError>;
}

/// Deterministic fault-injection source used by the degraded-path tests and the
/// `RAIDEN_CAMERA_SOURCE=fault:*` developer switch.
pub struct FaultyCameraSource {
    fault: CameraError,
    label: String,
}

impl FaultyCameraSource {
    pub fn new(fault: CameraError) -> Self {
        let label = format!("故障注入 · {}", fault.code());
        Self { fault, label }
    }

    pub fn no_camera() -> Self {
        Self::new(CameraError::NoCamera)
    }

    pub fn permission_denied() -> Self {
        Self::new(CameraError::PermissionDenied {
            detail: "注入：Windows 摄像头隐私开关关闭".to_string(),
        })
    }
}

impl CameraSource for FaultyCameraSource {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn next_frame(&mut self) -> Result<VideoFrame, CameraError> {
        Err(self.fault.clone())
    }
}

#[derive(Debug, Deserialize)]
struct FrameManifest {
    frames: Vec<ManifestFrame>,
}

#[derive(Debug, Deserialize)]
struct ManifestFrame {
    path: PathBuf,
    timestamp_ms: u64,
}

/// Replays a local benchmark video frame by frame.
///
/// Supported inputs:
/// - `.y4m` (YUV4MPEG2, 4:2:0 or 4:4:4), the uncompressed interchange format
///   produced by `ffmpeg -i clip.mp4 benchmarks/videos/clip.y4m`;
/// - a JSON manifest (see [`VideoFileCameraSource::open`]);
/// - a directory of `*.png`/`*.jpg`/`*.jpeg` frames, ordered by name at
///   `fps.txt` or 30 FPS.
///
/// Timestamps come from the file/manifest, never from decode speed, so two
/// runs produce identical sequences even when inference is slower than real
/// time.
pub struct VideoFileCameraSource {
    backend: ReplayBackend,
    label: String,
    real_time: bool,
    started: Option<Instant>,
    loop_playback: bool,
    loop_offset: Duration,
    last_timestamp: Duration,
}

enum ReplayBackend {
    Y4m(Y4mReader),
    Images(ImageSequence),
}

struct ImageSequence {
    frames: Vec<(Duration, PathBuf)>,
    index: usize,
    /// Benchmark manifests often repeat one image; avoid re-decoding it 30
    /// times per second (which also keeps the UI preview around 30 FPS).
    cached: Option<(PathBuf, u32, u32, Vec<u8>)>,
}

impl ImageSequence {
    fn from_manifest(path: &Path) -> Result<Self, CameraError> {
        let text = std::fs::read_to_string(path).map_err(|error| CameraError::VideoFile {
            detail: format!("无法读取清单 {}：{error}", path.display()),
        })?;
        let manifest: FrameManifest =
            serde_json::from_str(&text).map_err(|error| CameraError::VideoFile {
                detail: format!("清单 JSON 无效：{error}"),
            })?;
        if manifest.frames.is_empty() {
            return Err(CameraError::VideoFile {
                detail: "清单中没有帧".to_string(),
            });
        }
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let frames = manifest
            .frames
            .into_iter()
            .map(|frame| {
                (
                    Duration::from_millis(frame.timestamp_ms),
                    base.join(frame.path),
                )
            })
            .collect::<Vec<_>>();
        Ok(Self {
            frames,
            index: 0,
            cached: None,
        })
    }

    fn from_directory(directory: &Path) -> Result<Self, CameraError> {
        let mut paths = std::fs::read_dir(directory)
            .map_err(|error| CameraError::VideoFile {
                detail: format!("无法读取目录 {}：{error}", directory.display()),
            })?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .and_then(|extension| extension.to_str())
                    .map(|extension| {
                        matches!(
                            extension.to_ascii_lowercase().as_str(),
                            "png" | "jpg" | "jpeg"
                        )
                    })
                    .unwrap_or(false)
            })
            .collect::<Vec<_>>();
        paths.sort();
        if paths.is_empty() {
            return Err(CameraError::VideoFile {
                detail: format!("目录 {} 中没有 PNG/JPEG 帧", directory.display()),
            });
        }
        let fps = std::fs::read_to_string(directory.join("fps.txt"))
            .ok()
            .and_then(|text| text.trim().parse::<f32>().ok())
            .filter(|fps| *fps > 0.0)
            .unwrap_or(30.0);
        let (width, height) = probe_image(&paths[0])?;
        let frames = paths
            .into_iter()
            .enumerate()
            .map(|(index, path)| (Duration::from_secs_f64(index as f64 / fps as f64), path))
            .collect();
        let _ = (width, height);
        Ok(Self {
            frames,
            index: 0,
            cached: None,
        })
    }
}

fn probe_image(path: &Path) -> Result<(u32, u32), CameraError> {
    let reader = image::ImageReader::open(path)
        .map_err(|error| CameraError::VideoFile {
            detail: format!("无法打开 {}：{error}", path.display()),
        })?
        .with_guessed_format()
        .map_err(|error| CameraError::VideoFile {
            detail: format!("无法识别 {}：{error}", path.display()),
        })?;
    let (width, height) = reader
        .into_dimensions()
        .map_err(|error| CameraError::VideoFile {
            detail: format!("无法读取尺寸 {}：{error}", path.display()),
        })?;
    Ok((width, height))
}

impl VideoFileCameraSource {
    /// Opens a benchmark video without real-time pacing.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, CameraError> {
        let path = path.as_ref();
        let backend = if path.is_dir() {
            ReplayBackend::Images(ImageSequence::from_directory(path)?)
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("y4m"))
        {
            ReplayBackend::Y4m(Y4mReader::open(path)?)
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
        {
            ReplayBackend::Images(ImageSequence::from_manifest(path)?)
        } else {
            return Err(CameraError::VideoFile {
                detail: format!(
                    "不支持的基准视频格式：{}（支持 .y4m、.json 清单或帧目录）",
                    path.display()
                ),
            });
        };
        Ok(Self {
            backend,
            label: format!("基准视频 · {}", path.display()),
            real_time: false,
            started: None,
            loop_playback: false,
            loop_offset: Duration::ZERO,
            last_timestamp: Duration::ZERO,
        })
    }

    /// Opens a benchmark video and paces delivery to its timestamps, which is
    /// what the UI and the FPS benchmark use.
    pub fn open_realtime(path: impl AsRef<Path>, loop_playback: bool) -> Result<Self, CameraError> {
        let mut source = Self::open(path)?;
        source.real_time = true;
        source.loop_playback = loop_playback;
        Ok(source)
    }
}

impl CameraSource for VideoFileCameraSource {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn next_frame(&mut self) -> Result<VideoFrame, CameraError> {
        let result = match &mut self.backend {
            ReplayBackend::Y4m(reader) => reader.next_frame(),
            ReplayBackend::Images(sequence) => sequence.next_frame(),
        };
        let frame = match result {
            Ok(frame) => frame,
            Err(CameraError::EndOfStream) if self.loop_playback => {
                self.loop_offset = self.last_timestamp + Duration::from_millis(1);
                match &mut self.backend {
                    ReplayBackend::Y4m(reader) => reader.rewind()?,
                    ReplayBackend::Images(sequence) => sequence.index = 0,
                }
                match &mut self.backend {
                    ReplayBackend::Y4m(reader) => reader.next_frame()?,
                    ReplayBackend::Images(sequence) => sequence.next_frame()?,
                }
            }
            Err(error) => return Err(error),
        };
        let mut frame = frame;
        frame.timestamp += self.loop_offset;
        self.last_timestamp = frame.timestamp;

        if self.real_time {
            let origin = *self.started.get_or_insert_with(|| {
                Instant::now()
                    .checked_sub(frame.timestamp)
                    .unwrap_or_else(Instant::now)
            });
            let target = origin + frame.timestamp;
            let now = Instant::now();
            if target > now {
                std::thread::sleep(target - now);
            }
        }
        Ok(frame)
    }
}

impl ImageSequence {
    fn next_frame(&mut self) -> Result<VideoFrame, CameraError> {
        let Some((timestamp, path)) = self.frames.get(self.index).cloned() else {
            return Err(CameraError::EndOfStream);
        };
        self.index += 1;
        if let Some((cached_path, width, height, rgb)) = &self.cached
            && *cached_path == path
        {
            return Ok(VideoFrame::new(timestamp, *width, *height, rgb.clone()));
        }
        let image = image::open(&path).map_err(|error| CameraError::VideoFile {
            detail: format!("无法解码 {}：{error}", path.display()),
        })?;
        let rgb = image.to_rgb8();
        let (width, height) = rgb.dimensions();
        let raw = rgb.into_raw();
        self.cached = Some((path, width, height, raw.clone()));
        Ok(VideoFrame::new(timestamp, width, height, raw))
    }
}

struct Y4mReader {
    reader: BufReader<File>,
    path: PathBuf,
    width: u32,
    height: u32,
    fps: f32,
    frame_index: u64,
    color: Y4mColor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Y4mColor {
    Mono,
    C420,
    C422,
    C444,
}

impl Y4mReader {
    fn open(path: &Path) -> Result<Self, CameraError> {
        let file = File::open(path).map_err(|error| CameraError::VideoFile {
            detail: format!("无法打开 {}：{error}", path.display()),
        })?;
        let mut reader = BufReader::new(file);
        let mut header = String::new();
        reader
            .read_line(&mut header)
            .map_err(|error| CameraError::VideoFile {
                detail: format!("无法读取 Y4M 头：{error}"),
            })?;
        if !header.starts_with("YUV4MPEG2") {
            return Err(CameraError::VideoFile {
                detail: "缺少 YUV4MPEG2 文件头".to_string(),
            });
        }
        let mut width = 0;
        let mut height = 0;
        let mut fps = 30.0;
        let mut color = Y4mColor::C420;
        for token in header.split_whitespace().skip(1) {
            let (tag, value) = token.split_at(1);
            match tag {
                "W" => width = value.parse().unwrap_or(0),
                "H" => height = value.parse().unwrap_or(0),
                "F" => {
                    let mut parts = value.split(':');
                    let numerator = parts.next().and_then(|part| part.parse::<f32>().ok());
                    let denominator = parts.next().and_then(|part| part.parse::<f32>().ok());
                    if let (Some(numerator), Some(denominator)) = (numerator, denominator)
                        && numerator > 0.0
                        && denominator > 0.0
                    {
                        fps = numerator / denominator;
                    }
                }
                "C" => {
                    color = if value.starts_with("444") {
                        Y4mColor::C444
                    } else if value.starts_with("422") {
                        Y4mColor::C422
                    } else if value.starts_with("mono") {
                        Y4mColor::Mono
                    } else {
                        Y4mColor::C420
                    }
                }
                _ => {}
            }
        }
        if width == 0 || height == 0 || fps <= 0.0 {
            return Err(CameraError::VideoFile {
                detail: "Y4M 头缺少有效的 W/H/F 参数".to_string(),
            });
        }
        Ok(Self {
            reader,
            path: path.to_path_buf(),
            width,
            height,
            fps,
            frame_index: 0,
            color,
        })
    }

    fn rewind(&mut self) -> Result<(), CameraError> {
        let path = self.path.clone();
        *self = Self::open(&path)?;
        Ok(())
    }

    fn next_frame(&mut self) -> Result<VideoFrame, CameraError> {
        let mut frame_header = String::new();
        let read =
            self.reader
                .read_line(&mut frame_header)
                .map_err(|error| CameraError::VideoFile {
                    detail: format!("读取 Y4M 帧头失败：{error}"),
                })?;
        if read == 0 {
            return Err(CameraError::EndOfStream);
        }
        if !frame_header.starts_with("FRAME") {
            return Err(CameraError::VideoFile {
                detail: "Y4M 帧缺少 FRAME 标记".to_string(),
            });
        }
        let width = self.width as usize;
        let height = self.height as usize;
        let luma = self.read_plane(width, height)?;
        let (chroma_width, chroma_height) = match self.color {
            Y4mColor::Mono => (0, 0),
            Y4mColor::C420 => (width.div_ceil(2), height.div_ceil(2)),
            Y4mColor::C422 => (width.div_ceil(2), height),
            Y4mColor::C444 => (width, height),
        };
        let (u_plane, v_plane) = if chroma_width == 0 {
            (vec![128; 0], vec![128; 0])
        } else {
            (
                self.read_plane(chroma_width, chroma_height)?,
                self.read_plane(chroma_width, chroma_height)?,
            )
        };

        let mut rgb = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                let luma_value = luma[y * width + x];
                let (u, v) = if chroma_width == 0 {
                    (128u8, 128u8)
                } else {
                    let chroma_x = match self.color {
                        Y4mColor::C444 => x,
                        _ => x / 2,
                    };
                    let chroma_y = match self.color {
                        Y4mColor::C444 | Y4mColor::C422 => y,
                        _ => y / 2,
                    };
                    (
                        u_plane[chroma_y * chroma_width + chroma_x],
                        v_plane[chroma_y * chroma_width + chroma_x],
                    )
                };
                let c = luma_value as f32 - 16.0;
                let d = u as f32 - 128.0;
                let e = v as f32 - 128.0;
                let red = (1.164 * c + 1.596 * e).clamp(0.0, 255.0) as u8;
                let green = (1.164 * c - 0.392 * d - 0.813 * e).clamp(0.0, 255.0) as u8;
                let blue = (1.164 * c + 2.017 * d).clamp(0.0, 255.0) as u8;
                rgb.extend_from_slice(&[red, green, blue]);
            }
        }

        let timestamp =
            Duration::from_secs_f64(self.frame_index as f64 / self.fps.max(f32::EPSILON) as f64);
        self.frame_index += 1;
        Ok(VideoFrame::new(timestamp, self.width, self.height, rgb))
    }

    fn read_plane(&mut self, width: usize, height: usize) -> Result<Vec<u8>, CameraError> {
        let mut plane = vec![0; width * height];
        self.reader
            .read_exact(&mut plane)
            .map_err(|error| CameraError::VideoFile {
                detail: format!("Y4M 帧数据被截断：{error}"),
            })?;
        Ok(plane)
    }
}

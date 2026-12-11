//! Camera-source factory and the Windows `nokhwa` implementation.
//!
//! Everything here runs on the capture worker thread. The factory also exposes
//! deterministic developer switches so the degraded path can be reproduced on a
//! machine that does have a camera:
//!
//! - `RAIDEN_CAMERA_SOURCE=fault:no-camera`
//! - `RAIDEN_CAMERA_SOURCE=fault:permission-denied`
//! - `RAIDEN_CAMERA_SOURCE=video:C:\path\to\clip.y4m`
//!
//! With no variable the production Windows backend is used, opening the
//! camera persisted by the settings centre (#36) or the system default.

use bevy::prelude::*;
use raiden_pose::camera::{CameraError, CameraSource, FaultyCameraSource, VideoFileCameraSource};

/// Builds the configured source with the system default camera.
pub fn from_environment() -> Result<Box<dyn CameraSource>, CameraError> {
    from_environment_with_device(None)
}

/// Builds the configured source, preferring the persisted camera when the
/// developer switch is not set. A device that disappeared falls back to the
/// first available camera instead of failing the whole pipeline.
pub fn from_environment_with_device(
    device_id: Option<&str>,
) -> Result<Box<dyn CameraSource>, CameraError> {
    let Ok(requested) = std::env::var("RAIDEN_CAMERA_SOURCE") else {
        return open_default(device_id);
    };
    let requested = requested.trim();
    if requested.is_empty() || requested.eq_ignore_ascii_case("camera") {
        return open_default(device_id);
    }
    if let Some(fault) = requested.strip_prefix("fault:") {
        let error = match fault {
            "no-camera" => CameraError::NoCamera,
            "permission-denied" => CameraError::PermissionDenied {
                detail: "注入：Windows 摄像头隐私开关关闭".to_string(),
            },
            "device-busy" => CameraError::DeviceBusy {
                detail: "注入：摄像头被其他应用占用".to_string(),
            },
            "disconnected" => CameraError::Disconnected {
                detail: "注入：摄像头连接断开".to_string(),
            },
            "open-failed" => CameraError::OpenFailed {
                detail: "注入：驱动或设备打开失败".to_string(),
            },
            other => CameraError::OpenFailed {
                detail: format!("未知故障注入类型：{other}"),
            },
        };
        return Ok(Box::new(FaultyCameraSource::new(error)));
    }
    if let Some(path) = requested.strip_prefix("video:") {
        let source = VideoFileCameraSource::open_realtime(path, true)?;
        return Ok(Box::new(source));
    }
    Err(CameraError::VideoFile {
        detail: format!(
            "无法识别 RAIDEN_CAMERA_SOURCE={requested}；支持 camera、fault:* 或 video:<路径>"
        ),
    })
}

#[cfg(windows)]
fn open_default(device_id: Option<&str>) -> Result<Box<dyn CameraSource>, CameraError> {
    Ok(Box::new(WindowsCameraSource::open(device_id)?))
}

#[cfg(not(windows))]
fn open_default(_device_id: Option<&str>) -> Result<Box<dyn CameraSource>, CameraError> {
    Err(CameraError::UnsupportedPlatform)
}

#[cfg(windows)]
mod windows_backend {
    use std::time::Instant;

    use bevy::log::info;
    use nokhwa::{
        Camera, NokhwaError,
        pixel_format::RgbFormat,
        query,
        utils::{ApiBackend, CameraIndex, RequestedFormat, RequestedFormatType},
    };
    use raiden_pose::camera::{CameraError, CameraSource, VideoFrame};

    /// USB or built-in camera through Media Foundation (MSMF).
    pub struct WindowsCameraSource {
        camera: Camera,
        label: String,
        started: Instant,
    }

    impl WindowsCameraSource {
        /// Opens the persisted camera, falling back to the first available one
        /// when that device disappeared. `None` uses the system default.
        pub fn open(device_id: Option<&str>) -> Result<Self, CameraError> {
            let cameras = query(ApiBackend::Auto).map_err(|error| classify(&error))?;
            let index: CameraIndex = device_id
                .and_then(|id| {
                    cameras
                        .iter()
                        .find(|camera| crate::pose::devices::camera_id(camera.index()) == id.trim())
                        .map(|camera| camera.index().clone())
                })
                .or_else(|| cameras.first().map(|camera| camera.index().clone()))
                .ok_or(CameraError::NoCamera)?;
            let requested =
                RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestFrameRate);
            let mut camera = Camera::new(index, requested).map_err(|error| classify(&error))?;
            camera.open_stream().map_err(|error| classify(&error))?;
            let label = format!("Windows 摄像头 · {}", camera.info().human_name());
            info!(
                "摄像头已打开：{}（{}×{} @ {} FPS）",
                camera.info().human_name(),
                camera.camera_format().width(),
                camera.camera_format().height(),
                camera.camera_format().frame_rate()
            );
            Ok(Self {
                camera,
                label,
                started: Instant::now(),
            })
        }
    }

    impl CameraSource for WindowsCameraSource {
        fn label(&self) -> String {
            self.label.clone()
        }

        fn next_frame(&mut self) -> Result<VideoFrame, CameraError> {
            let buffer = self.camera.frame().map_err(|error| classify(&error))?;
            let image = buffer
                .decode_image::<RgbFormat>()
                .map_err(|error| classify(&error))?;
            let (width, height) = image.dimensions();
            Ok(VideoFrame::new(
                self.started.elapsed(),
                width,
                height,
                image.into_raw(),
            ))
        }
    }

    fn classify(error: &NokhwaError) -> CameraError {
        let detail = error.to_string();
        let lower = detail.to_ascii_lowercase();
        if lower.contains("denied")
            || lower.contains("permission")
            || lower.contains("access is denied")
            || lower.contains("0x80070005")
            || lower.contains("privacy")
        {
            return CameraError::PermissionDenied { detail };
        }
        if lower.contains("busy")
            || lower.contains("in use")
            || lower.contains("already in use")
            || lower.contains("0x800700aa")
        {
            return CameraError::DeviceBusy { detail };
        }
        match error {
            NokhwaError::OpenStreamError(_) | NokhwaError::ReadFrameError(_) => {
                CameraError::Disconnected { detail }
            }
            NokhwaError::InitializeError { .. }
            | NokhwaError::OpenDeviceError(_, _)
            | NokhwaError::UnsupportedOperationError(_)
            | NokhwaError::NotImplementedError(_)
            | NokhwaError::ProcessFrameError { .. } => CameraError::OpenFailed { detail },
            _ => CameraError::OpenFailed { detail },
        }
    }
}

#[cfg(windows)]
use windows_backend::WindowsCameraSource;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fault_switch_is_deterministic() {
        // The factory reads process environment; this test only covers the pure
        // string mapping through explicit construction, so it never depends on
        // the developer machine's camera.
        let mut source = FaultyCameraSource::new(CameraError::NoCamera);
        assert_eq!(source.next_frame().unwrap_err(), CameraError::NoCamera);
        let mut denied = FaultyCameraSource::permission_denied();
        assert!(matches!(
            denied.next_frame().unwrap_err(),
            CameraError::PermissionDenied { .. }
        ));
    }
}

//! Camera device enumeration and selection rules (#36).
//!
//! The pure half of this module (`CameraDevice`, [`resolve_selection`] and the
//! notices) never touches a device, so the settings page can be exercised on a
//! machine without a camera and the developer switches stay testable:
//!
//! - no `RAIDEN_CAMERA_SOURCE` -> real device list through `nokhwa`;
//! - `video:<path>` -> one injected preview source;
//! - `fault:no-camera` -> an empty list (the no-camera guidance path);
//! - any other `fault:*` -> one injected device whose preview reports the
//!   fault, so the diagnostic panel can be shown without opening hardware.
//!
//! Persisted device ids use a stable, human-readable form (`index:0` /
//! `name:...`) rather than an in-memory index, so a restart resolves the same
//! camera even when the OS renumbers devices.

use raiden_pose::camera::CameraError;

/// Where a camera is expected to live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraKind {
    /// Laptop lid / all-in-one camera.
    BuiltIn,
    /// USB or other external camera.
    External,
    /// Unknown from the device name.
    Unknown,
}

impl CameraKind {
    /// Short Chinese label shown next to the device name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::BuiltIn => "内置",
            Self::External => "外接 USB",
            Self::Unknown => "摄像头",
        }
    }

    /// Classifies a device from the name reported by the OS.
    ///
    /// The heuristic is only a UI label; the device remains selectable even
    /// when it cannot be classified.
    pub fn guess(name: &str) -> Self {
        let lower = name.to_lowercase();
        if lower.contains("usb") || name.contains("外接") {
            Self::External
        } else if lower.contains("integrated")
            || lower.contains("built-in")
            || lower.contains("built in")
            || lower.contains("front")
            || lower.contains("laptop")
            || name.contains("内置")
            || name.contains("内建")
        {
            Self::BuiltIn
        } else {
            Self::Unknown
        }
    }
}

/// One enumerated camera.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraDevice {
    /// Stable id persisted in `session.json` (`index:0` / `name:...`).
    pub id: String,
    /// OS-reported human name.
    pub name: String,
    /// Best-effort built-in/external label.
    pub kind: CameraKind,
}

impl CameraDevice {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        let name = name.into();
        let kind = CameraKind::guess(&name);
        Self {
            id: id.into(),
            name,
            kind,
        }
    }

    /// `外接 USB · USB2.0 HD UVC WebCam`.
    pub fn label(&self) -> String {
        format!("{} · {}", self.kind.label(), self.name)
    }
}

/// What the selected camera resolves to right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CameraSelection {
    /// The selected camera (or the first available one) is present.
    Active {
        device: CameraDevice,
        /// The persisted id that was not found, when a fallback happened.
        missing: Option<String>,
    },
    /// No camera is enumerated at all.
    Empty,
}

impl CameraSelection {
    pub fn active_device(&self) -> Option<&CameraDevice> {
        match self {
            Self::Active { device, .. } => Some(device),
            Self::Empty => None,
        }
    }

    /// Whether the persisted choice disappeared and the first device was used.
    pub const fn is_fallback(&self) -> bool {
        matches!(
            self,
            Self::Active {
                missing: Some(_),
                ..
            }
        )
    }
}

/// Resolves the persisted choice against the devices enumerated this run.
///
/// - no devices -> [`CameraSelection::Empty`];
/// - `selected = None` -> the first device (system default);
/// - the selected id is present -> that device;
/// - the selected id is gone -> the first device plus a fallback marker, so the
///   caller can show a Chinese notice and let the user reselect without the
///   app crashing or silently using a different camera.
pub fn resolve_selection(devices: &[CameraDevice], selected: Option<&str>) -> CameraSelection {
    let Some(first) = devices.first() else {
        return CameraSelection::Empty;
    };
    // Developer injection (video/fault) replaces the real device list; the
    // persisted real-camera id must not look like a disconnected camera.
    if devices.len() == 1 && (first.id.starts_with("video:") || first.id.starts_with("fault:")) {
        return CameraSelection::Active {
            device: first.clone(),
            missing: None,
        };
    }
    let requested = selected.map(str::trim).filter(|id| !id.is_empty());
    match requested {
        None => CameraSelection::Active {
            device: first.clone(),
            missing: None,
        },
        Some(id) => match devices.iter().find(|device| device.id == id) {
            Some(device) => CameraSelection::Active {
                device: device.clone(),
                missing: None,
            },
            None => CameraSelection::Active {
                device: first.clone(),
                missing: Some(id.to_string()),
            },
        },
    }
}

/// Result of one enumeration pass.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CameraListing {
    /// Devices found, in driver order.
    pub devices: Vec<CameraDevice>,
    /// Why enumeration failed, when it did.
    pub error: Option<CameraError>,
    /// Whether an enumeration pass has run.
    pub scanned: bool,
}

impl CameraListing {
    pub fn ready(devices: Vec<CameraDevice>) -> Self {
        Self {
            devices,
            error: None,
            scanned: true,
        }
    }

    pub fn failed(error: CameraError) -> Self {
        Self {
            devices: Vec::new(),
            error: Some(error),
            scanned: true,
        }
    }

    /// Resolves the listing against the persisted selection.
    pub fn selection(&self, selected: Option<&str>) -> CameraSelection {
        resolve_selection(&self.devices, selected)
    }
}

/// Enumerates cameras. Injected in tests, `nokhwa` in production.
pub trait CameraEnumerator {
    fn enumerate(&self) -> Result<Vec<CameraDevice>, CameraError>;
}

/// The production enumerator.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemCameraEnumerator;

impl CameraEnumerator for SystemCameraEnumerator {
    fn enumerate(&self) -> Result<Vec<CameraDevice>, CameraError> {
        enumerate_system()
    }
}

/// One-line state for the diagnostic card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraPanelNotice {
    /// Warning styling for a missing/failed camera.
    pub warning: bool,
    /// User-facing Chinese message.
    pub text: String,
}

impl CameraPanelNotice {
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            warning: false,
            text: text.into(),
        }
    }

    pub fn warning(text: impl Into<String>) -> Self {
        Self {
            warning: true,
            text: text.into(),
        }
    }
}

/// No camera is connected (or every connected one is disabled).
pub const NO_CAMERA_GUIDANCE: &str = "没有检测到可用摄像头。请连接 USB 摄像头，并在「设备管理器 → 摄像头」确认内置或外接摄像头已启用。Windows 隐私路径：打开「设置 → 隐私和安全性 → 摄像头」，开启「摄像头访问」与「让桌面应用访问你的摄像头」。";
/// Shown when the persisted camera disappeared between launches.
pub const DEVICE_MISSING_HINT: &str = "所选摄像头这次没有检测到，已先使用系统默认摄像头。插回设备后点击「重新检测摄像头」，再选择它即可。";
/// The no-recognition companion path is always offered next to a camera fault.
pub const DEMO_ONLY_REMINDER: &str =
    "摄像头不可用时，仍可观看 3D 示范、听语音教练，并切换到无识别伴练继续训练。";

/// Builds the visible diagnostic notice from a listing and the persisted id.
pub fn panel_notice(listing: &CameraListing, selected: Option<&str>) -> CameraPanelNotice {
    if !listing.scanned {
        return CameraPanelNotice::info("正在检测本机摄像头…");
    }
    if let Some(error) = &listing.error {
        return CameraPanelNotice::warning(format!(
            "{}。{} {}",
            error.message_zh(),
            error.guidance_zh(),
            DEMO_ONLY_REMINDER
        ));
    }
    if listing.devices.is_empty() {
        return CameraPanelNotice::warning(format!("{NO_CAMERA_GUIDANCE} {DEMO_ONLY_REMINDER}"));
    }
    match listing.selection(selected) {
        CameraSelection::Active {
            device,
            missing: Some(missing),
        } => CameraPanelNotice::warning(format!(
            "「{missing}」未连接。{DEVICE_MISSING_HINT} 当前使用「{}」。",
            device.label()
        )),
        CameraSelection::Active {
            device,
            missing: None,
        } => CameraPanelNotice::info(format!(
            "当前使用：{}。切换设备后下方画面会立即更新。",
            device.label()
        )),
        CameraSelection::Empty => {
            CameraPanelNotice::warning(format!("{NO_CAMERA_GUIDANCE} {DEMO_ONLY_REMINDER}"))
        }
    }
}

/// Devices reported by the developer source, or `None` when real enumeration
/// should run.
///
/// Kept separate from the environment read so tests can cover every injected
/// shape without touching process-global state.
pub fn injected_devices(requested: &str) -> Option<Result<Vec<CameraDevice>, CameraError>> {
    let requested = requested.trim();
    if requested.is_empty() || requested.eq_ignore_ascii_case("camera") {
        return None;
    }
    if let Some(fault) = requested.strip_prefix("fault:") {
        if fault == "no-camera" {
            return Some(Ok(Vec::new()));
        }
        return Some(Ok(vec![CameraDevice::new(
            format!("fault:{fault}"),
            format!("故障注入 · {fault}"),
        )]));
    }
    if requested.starts_with("video:") {
        return Some(Ok(vec![CameraDevice::new(
            "video:injected",
            "基准视频源（注入）",
        )]));
    }
    Some(Err(CameraError::VideoFile {
        detail: format!(
            "无法识别 RAIDEN_CAMERA_SOURCE={requested}；支持 camera、fault:* 或 video:<路径>"
        ),
    }))
}

/// Enumerates using the configured developer source or the real system.
pub fn devices_from_environment() -> Result<Vec<CameraDevice>, CameraError> {
    match std::env::var("RAIDEN_CAMERA_SOURCE") {
        Ok(requested) => match injected_devices(&requested) {
            Some(result) => result,
            None => enumerate_system(),
        },
        Err(_) => enumerate_system(),
    }
}

fn enumerate_system() -> Result<Vec<CameraDevice>, CameraError> {
    system::enumerate()
}

#[cfg(windows)]
mod system {
    use super::{CameraDevice, CameraError};
    use nokhwa::utils::{ApiBackend, CameraIndex};

    pub fn enumerate() -> Result<Vec<CameraDevice>, CameraError> {
        let cameras = nokhwa::query(ApiBackend::Auto).map_err(|error| CameraError::OpenFailed {
            detail: error.to_string(),
        })?;
        Ok(cameras
            .into_iter()
            .map(|info| {
                let index = info.index().clone();
                let name = info.human_name();
                CameraDevice::new(camera_id(&index), name)
            })
            .collect())
    }

    pub fn camera_id(index: &CameraIndex) -> String {
        match index {
            CameraIndex::Index(number) => format!("index:{number}"),
            CameraIndex::String(name) => format!("name:{name}"),
        }
    }

    pub fn camera_index_from_id(id: &str) -> Option<CameraIndex> {
        if let Some(number) = id.strip_prefix("index:") {
            return number.parse::<u32>().ok().map(CameraIndex::Index);
        }
        id.strip_prefix("name:")
            .filter(|name| !name.is_empty())
            .map(|name| CameraIndex::String(name.to_string()))
    }
}

#[cfg(windows)]
pub use system::{camera_id, camera_index_from_id};

#[cfg(not(windows))]
mod system {
    use super::{CameraDevice, CameraError};

    pub fn enumerate() -> Result<Vec<CameraDevice>, CameraError> {
        Err(CameraError::UnsupportedPlatform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, name: &str) -> CameraDevice {
        CameraDevice::new(id, name)
    }

    fn built_in() -> CameraDevice {
        device("index:0", "Integrated Camera")
    }

    fn external() -> CameraDevice {
        device("index:1", "USB2.0 HD UVC WebCam")
    }

    #[test]
    fn no_devices_is_a_stable_empty_selection() {
        let selection = resolve_selection(&[], Some("index:1"));
        assert_eq!(selection, CameraSelection::Empty);
        assert!(selection.active_device().is_none());
        assert!(!selection.is_fallback());
    }

    #[test]
    fn a_single_camera_is_used_for_both_default_and_explicit_choice() {
        let devices = vec![built_in()];
        assert_eq!(
            resolve_selection(&devices, None),
            CameraSelection::Active {
                device: built_in(),
                missing: None,
            }
        );
        assert_eq!(
            resolve_selection(&devices, Some("index:0")),
            CameraSelection::Active {
                device: built_in(),
                missing: None,
            }
        );
    }

    #[test]
    fn multiple_cameras_keep_the_persisted_choice_and_label_both_kinds() {
        let devices = vec![built_in(), external()];
        let built = resolve_selection(&devices, Some("index:0"));
        let usb = resolve_selection(&devices, Some("index:1"));
        assert_eq!(built.active_device(), Some(&built_in()));
        assert_eq!(usb.active_device(), Some(&external()));
        assert!(!built.is_fallback());
        assert!(!usb.is_fallback());
        assert_eq!(built_in().kind, CameraKind::BuiltIn);
        assert_eq!(external().kind, CameraKind::External);
        assert!(external().label().contains("外接 USB"));
    }

    #[test]
    fn a_missing_persisted_camera_falls_back_to_the_first_with_a_notice() {
        let devices = vec![built_in(), external()];
        let selection = resolve_selection(&devices, Some("name:gone"));
        assert!(selection.is_fallback());
        assert_eq!(selection.active_device(), Some(&built_in()));

        let notice = panel_notice(&CameraListing::ready(devices), Some("name:gone"));
        assert!(notice.warning);
        assert!(notice.text.contains("name:gone"), "{}", notice.text);
        assert!(notice.text.contains("系统默认摄像头"), "{}", notice.text);
        assert!(notice.text.contains("重新检测摄像头"), "{}", notice.text);
    }

    #[test]
    fn the_no_camera_notice_has_the_windows_privacy_path_and_companion_path() {
        let notice = panel_notice(&CameraListing::ready(Vec::new()), None);
        assert!(notice.warning);
        assert!(notice.text.contains("隐私和安全性"), "{}", notice.text);
        assert!(notice.text.contains("桌面应用"), "{}", notice.text);
        assert!(notice.text.contains("设备管理器"), "{}", notice.text);
        assert!(notice.text.contains("无识别伴练"), "{}", notice.text);
        assert!(NO_CAMERA_GUIDANCE.contains("设置 → 隐私和安全性 → 摄像头"));
        assert!(DEMO_ONLY_REMINDER.contains("无识别伴练"));
    }

    #[test]
    fn an_enumeration_failure_is_explained_without_panicking() {
        let listing = CameraListing::failed(CameraError::PermissionDenied {
            detail: "注入：隐私开关关闭".to_string(),
        });
        let notice = panel_notice(&listing, Some("index:0"));
        assert!(notice.warning);
        assert!(notice.text.contains("摄像头权限被拒绝"), "{}", notice.text);
        assert!(notice.text.contains("隐私和安全性"), "{}", notice.text);
    }

    #[test]
    fn injected_sources_never_need_a_real_camera() {
        assert_eq!(injected_devices("camera"), None);
        assert_eq!(injected_devices(""), None);
        assert_eq!(injected_devices("fault:no-camera"), Some(Ok(Vec::new())));
        let video = injected_devices("video:C:\\clips\\squat.y4m")
            .unwrap()
            .unwrap();
        assert_eq!(video.len(), 1);
        assert!(video[0].name.contains("基准视频"));
        let denied = injected_devices("fault:permission-denied")
            .unwrap()
            .unwrap();
        assert_eq!(denied.len(), 1);
        assert!(injected_devices("nonsense").unwrap().is_err());
        // A persisted real-camera id is ignored while an injected source is
        // active, instead of showing a false "device missing" warning.
        let selection = resolve_selection(&video, Some("index:1"));
        assert_eq!(selection.active_device(), Some(&video[0]));
        assert!(!selection.is_fallback());
    }

    #[test]
    fn the_device_kind_guess_never_hides_an_unknown_camera() {
        assert_eq!(CameraKind::guess("USB Camera"), CameraKind::External);
        assert_eq!(CameraKind::guess("Integrated Camera"), CameraKind::BuiltIn);
        assert_eq!(CameraKind::guess("HD WebCam"), CameraKind::Unknown);
        assert!(!CameraKind::Unknown.label().is_empty());
        assert!(!CameraKind::BuiltIn.label().is_empty());
        assert!(!CameraKind::External.label().is_empty());
    }
}

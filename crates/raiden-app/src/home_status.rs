//! Home-header device status lights (camera and voice coach).
//!
//! The home page never opens the camera or starts speech on its own; it only
//! reports the last known state. Deriving the light from the same status
//! snapshots the workout pages use keeps the header honest, and the pure
//! mapping is testable without a device.

use crate::pose::worker::CameraState;
use crate::voice::VoiceEngineKind;

/// Green / yellow / grey state of one status light.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Light {
    /// Ready to use.
    Ready,
    /// Available but needs attention (starting, permission, fallback).
    Attention,
    /// Nothing measured yet, or deliberately switched off.
    Idle,
}

impl Light {
    /// Short state word shown next to the dot.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ready => "就绪",
            Self::Attention => "需留意",
            Self::Idle => "待机",
        }
    }
}

/// Maps the camera pipeline state onto the header light plus a detail line.
pub fn camera_status(camera: &CameraState) -> (Light, String) {
    match camera {
        CameraState::Running { label } => (Light::Ready, format!("摄像头 · {label}")),
        CameraState::Starting => (Light::Attention, "摄像头 · 正在启动".to_string()),
        CameraState::Failed(error) => {
            (Light::Attention, format!("摄像头 · {}", error.message_zh()))
        }
        CameraState::Stopped => (Light::Idle, "摄像头 · 下次站位自检时检测".to_string()),
    }
}

/// Maps the voice engine onto the header light plus a detail line.
pub fn voice_status(kind: VoiceEngineKind, muted: bool) -> (Light, String) {
    if muted {
        return (Light::Idle, "语音教练 · 已静音".to_string());
    }
    match kind {
        VoiceEngineKind::Neural { .. } => (Light::Ready, "语音教练 · 离线神经网络".to_string()),
        VoiceEngineKind::System => (Light::Ready, "语音教练 · 系统中文语音".to_string()),
        VoiceEngineKind::Initializing => (Light::Attention, "语音教练 · 正在加载".to_string()),
        VoiceEngineKind::Unavailable => (Light::Attention, "语音教练 · 当前不可用".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_pose::camera::CameraError;

    #[test]
    fn the_camera_light_turns_green_yellow_or_grey() {
        let (light, detail) = camera_status(&CameraState::Running {
            label: "内置摄像头".to_string(),
        });
        assert_eq!(light, Light::Ready);
        assert!(detail.contains("内置摄像头"));

        assert_eq!(camera_status(&CameraState::Starting).0, Light::Attention);
        assert_eq!(
            camera_status(&CameraState::Failed(CameraError::NoCamera)).0,
            Light::Attention
        );
        assert_eq!(camera_status(&CameraState::Stopped).0, Light::Idle);
    }

    #[test]
    fn the_voice_light_turns_green_yellow_or_grey() {
        assert_eq!(
            voice_status(VoiceEngineKind::Neural { sample_rate: 8_000 }, false).0,
            Light::Ready
        );
        assert_eq!(voice_status(VoiceEngineKind::System, false).0, Light::Ready);
        assert_eq!(
            voice_status(VoiceEngineKind::Initializing, false).0,
            Light::Attention
        );
        assert_eq!(
            voice_status(VoiceEngineKind::Unavailable, false).0,
            Light::Attention
        );
        assert_eq!(
            voice_status(VoiceEngineKind::System, true).0,
            Light::Idle,
            "muting is a deliberate state, not an alert"
        );
    }

    #[test]
    fn every_light_has_a_gentle_label() {
        for light in [Light::Ready, Light::Attention, Light::Idle] {
            assert!(!light.label().is_empty());
        }
    }
}

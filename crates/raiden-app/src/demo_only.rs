//! Copy and small pure helpers for the no-recognition companion mode (#30).
//!
//! The camera-fault card, the companion workout/rest/summary badges and the
//! retry/switch buttons share these strings so the wording test covers exactly
//! what the user sees. Nothing here reads a clock, a device or the file system.

use raiden_pose::camera::CameraError;

/// Mode badge shown for the whole companion session.
pub const DEMO_ONLY_BADGE: &str = "未启用姿态评估 · 无识别伴练模式";
/// Button that retries camera capture after a fault.
pub const RETRY_CAMERA_LABEL: &str = "重试摄像头";
/// Button that continues without a camera.
pub const SWITCH_TO_DEMO_LABEL: &str = "切换到无识别伴练";
/// HUD caption for the manually counted completion number.
pub const DEMO_ONLY_COUNTER_LABEL: &str = "完成次数 / 目标次数";
/// Manual +1 button.
pub const DEMO_ONLY_ADD_REP_LABEL: &str = "完成一次";
/// Manual set-end button. Space stays the global pause safety control.
pub const DEMO_ONLY_FINISH_SET_LABEL: &str = "完成本组（Enter）";
/// Beat-sound toggle (off by default; the user opts in).
pub const BEAT_SOUND_ON_LABEL: &str = "节拍提示音：开";
/// Beat-sound toggle when off.
pub const BEAT_SOUND_OFF_LABEL: &str = "节拍提示音：关";
/// Rest-page explanation in companion mode.
pub const DEMO_ONLY_REST_NOTE: &str =
    "这一组只记录完成次数和完成组数，未启用姿态评估，因此没有姿态质量建议。";
/// Live guidance under the manual controls.
pub const DEMO_ONLY_TRAINING_HINT: &str =
    "未启用姿态评估：每完成一次点一次「完成一次」，做完这一组点「完成本组」。";
/// Live-cue banner placeholder in companion mode.
pub const DEMO_ONLY_LIVE_CUE: &str = "跟着 3D 节拍完成动作，按自己的节奏计数。";
/// Summary-page explanation in companion mode.
pub const DEMO_ONLY_SUMMARY_NOTE: &str = "本次为无识别伴练：只记录完成组数、完成次数、训练时长、体感与备注；不生成任何姿态质量指标，也不参与三项趋势。";
/// One-line explanation on the camera-fault card that the demo and voice stay
/// available.
pub const FAULT_STILL_AVAILABLE: &str =
    "3D 开场示范与语音教练始终可用；也可以直接切换到无识别伴练继续本次训练。";
/// The Windows privacy route, repeated for every camera fault so a first-time
/// user always has an actionable path.
pub const WINDOWS_PRIVACY_PATH: &str =
    "Windows「设置 → 隐私和安全性 → 摄像头」：开启「摄像头访问」与「让桌面应用访问你的摄像头」。";

/// Short Chinese cause with the fault category.
pub fn fault_title(error: &CameraError) -> String {
    format!("摄像头不可用：{}", error.message_zh())
}

/// Full actionable guidance: the camera-specific hint, the Windows privacy
/// path and the reminder that the demonstration and companion mode still work.
pub fn fault_guidance(error: &CameraError) -> String {
    format!(
        "{}\n{}\n{FAULT_STILL_AVAILABLE}",
        error.guidance_zh(),
        WINDOWS_PRIVACY_PATH
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_pose::camera::CameraSource;

    fn injected_faults() -> Vec<CameraError> {
        let mut faults = Vec::new();
        for mut source in [
            raiden_pose::camera::FaultyCameraSource::no_camera(),
            raiden_pose::camera::FaultyCameraSource::permission_denied(),
            raiden_pose::camera::FaultyCameraSource::new(CameraError::Disconnected {
                detail: "注入：USB 线缆断开".to_string(),
            }),
        ] {
            faults.push(source.next_frame().expect_err("injected fault"));
        }
        faults
    }

    #[test]
    fn every_camera_fault_names_a_cause_and_the_windows_privacy_path() {
        let faults = injected_faults();
        assert_eq!(faults.len(), 3);
        assert!(matches!(faults[0], CameraError::NoCamera));
        assert!(matches!(faults[1], CameraError::PermissionDenied { .. }));
        assert!(matches!(faults[2], CameraError::Disconnected { .. }));
        for error in faults {
            let title = fault_title(&error);
            let guidance = fault_guidance(&error);
            assert!(!title.trim().is_empty(), "{error:?}");
            assert!(title.contains("摄像头"), "{error:?}: {title}");
            assert!(guidance.contains("隐私和安全性"), "{error:?}: {guidance}");
            assert!(guidance.contains("桌面应用"), "{error:?}: {guidance}");
            assert!(guidance.contains("3D"), "{error:?}: {guidance}");
        }
    }

    #[test]
    fn retry_and_switch_copy_is_visible_and_gentle() {
        let copy = [
            DEMO_ONLY_BADGE,
            RETRY_CAMERA_LABEL,
            SWITCH_TO_DEMO_LABEL,
            DEMO_ONLY_COUNTER_LABEL,
            DEMO_ONLY_ADD_REP_LABEL,
            DEMO_ONLY_FINISH_SET_LABEL,
            BEAT_SOUND_ON_LABEL,
            BEAT_SOUND_OFF_LABEL,
            DEMO_ONLY_REST_NOTE,
            DEMO_ONLY_TRAINING_HINT,
            DEMO_ONLY_LIVE_CUE,
            DEMO_ONLY_SUMMARY_NOTE,
            FAULT_STILL_AVAILABLE,
            WINDOWS_PRIVACY_PATH,
        ];
        for line in copy {
            assert!(!line.trim().is_empty());
            for banned in ["标准", "错误", "不达标", "诊断", "治疗", "处方", "打分"]
            {
                assert!(!line.contains(banned), "{line:?} contains {banned}");
            }
        }
        for label in [RETRY_CAMERA_LABEL, SWITCH_TO_DEMO_LABEL] {
            assert!(label.chars().count() >= 4, "{label}");
        }
    }
}

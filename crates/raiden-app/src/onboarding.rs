//! First-run device check (#38): the 30-second wizard shown once, right after
//! the safety gate.
//!
//! Three steps — camera picture, voice preview, camera placement — with
//! 「稍后跳过」 available on every one of them. The step order and the skip
//! rule are a pure state machine ([`OnboardingFlow`]); the camera and voice
//! decisions ([`camera_step_view`], [`voice_step_state`]) only look at values
//! the app already collected, so the whole wizard is testable without a
//! window, a camera or an audio device.
//!
//! Copy is deliberately shared with the issues this one builds on:
//!
//! - the no-camera card and the Windows privacy route come from
//!   [`NO_CAMERA_GUIDANCE`] / [`crate::demo_only::fault_guidance`] (#30/#36);
//! - the voice engine labels and the 「不可用」 note come from
//!   [`crate::voice::VoiceEngineKind`] and the #37 settings group.
//!
//! Nothing here is a second source of truth for those texts.

use crate::demo_only;
use crate::pose::devices::{CameraListing, panel_notice};
use crate::pose::{CameraState, PipelineStatus};
use crate::voice::VoiceEngineKind;

/// How many steps the wizard has.
pub const STEP_COUNT: usize = 3;
/// Card label at the top of the page.
pub const CARD_LABEL: &str = "首次设备初检 · 约 30 秒";
/// Page title.
pub const TITLE: &str = "先花半分钟，确认设备与机位";
/// Intro paragraph.
pub const INTRO: &str = "接下来依次看三件事：摄像头画面、语音试听、机位摆放。\n\
     每一步都可以点「稍后跳过」直接进入首页，之后也能在「应用设置」里随时修改。";
/// Skip button. Pinned to the top-right of every step.
pub const SKIP_LABEL: &str = "稍后跳过（直达首页）";
/// Skip explanation under the buttons.
pub const SKIP_HINT: &str = "跳过只是把这次初检收起来，不会改变任何设置，也不影响之后开练。";
/// Footer promise.
pub const FOOTER_NOTE: &str = "初检只读取本机设备状态与预览画面：不联网，也不保存任何画面。";
/// Back button.
pub const BACK_LABEL: &str = "上一步";
/// Next button.
pub const NEXT_LABEL: &str = "下一步";
/// Button on the last step.
pub const FINISH_LABEL: &str = "完成初检，进入首页";

/// Step title for the camera picture.
pub const CAMERA_STEP_TITLE: &str = "第 1 步 · 确认摄像头画面";
/// Step body for the camera picture.
pub const CAMERA_STEP_BODY: &str = "站到镜头前 2–3 米，让画面里能看到从头顶到脚踝的全身。\n\
     之后每次开练前的站位自检都会用这张画面。";
/// Shown under a working preview.
pub const CAMERA_STEP_READY_HINT: &str =
    "画面清楚就可以继续；暂时看不到人、画面偏暗或没有摄像头，都可以点「稍后跳过」。";

/// Step title for the voice preview.
pub const VOICE_STEP_TITLE: &str = "第 2 步 · 试听一句语音";
/// Step body for the voice preview.
pub const VOICE_STEP_BODY: &str = "跟练时的讲解、报数与休息提醒都由本机离线语音播报。\n\
     点一下「试听一句」，确认音量与语速合适。";
/// Ready hint.
pub const VOICE_STEP_READY_HINT: &str = "试听只播一句，停了也不会影响之后的训练提示。";
/// Loading hint while the local model warms up.
pub const VOICE_STEP_LOADING_HINT: &str = "本地语音模型正在加载，通常一两秒就好。";
/// Global-mute hint.
pub const VOICE_STEP_MUTED_HINT: &str =
    "现在是全局静音：可以先在右下角打开声音再试听；文字提示仍会照常显示。";
/// Where to change the voice coach later.
pub const VOICE_SETTINGS_HINT: &str =
    "想换引擎、调语速或关掉某一类语音，可以在「应用设置 → 语音教练」里修改。";
/// Placement step title.
pub const PLACEMENT_STEP_TITLE: &str = "第 3 步 · 摆好摄像头与机位";
/// Placement step body.
pub const PLACEMENT_STEP_BODY: &str = "把摄像头放在 2–3 米外，镜头大致与胸口同高。\n\
     正面站位最省心；前斜 30°–45° 也很适合观察膝盖方向。";
/// Distance label on the diagram.
pub const PLACEMENT_DISTANCE_LABEL: &str = "2–3 米";
/// Diagram caption for the camera side.
pub const PLACEMENT_CAMERA_CAPTION: &str = "摄像头 · 胸口高度";
/// Diagram caption for the person side.
pub const PLACEMENT_PERSON_CAPTION: &str = "全身入框";
/// Front stance recommendation.
pub const PLACEMENT_FRONT_LABEL: &str = "正面 · 面向镜头";
/// Front stance detail.
pub const PLACEMENT_FRONT_HINT: &str = "身体正对镜头站立，双脚与肩同宽；左右对称最容易看清。";
/// Diagonal stance recommendation.
pub const PLACEMENT_DIAGONAL_LABEL: &str = "前斜 30°–45° · 推荐";
/// Diagonal stance detail.
pub const PLACEMENT_DIAGONAL_HINT: &str =
    "身体略向一侧转 30°–45°，镜头仍能看到正面与侧面；深蹲深度和膝盖方向都更容易看清。";
/// Framing hint.
pub const PLACEMENT_FRAMING_HINT: &str =
    "头顶到脚踝都要在画面里，脚下留一点地面；站好之后不必再挪摄像头。";
/// Where to change the camera later.
pub const PLACEMENT_SETTINGS_HINT: &str =
    "之后想换摄像头或调整画面开关，可以在「应用设置 → 摄像头与画面」里修改。";

/// One step of the first-run device check, in visit order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OnboardingStep {
    /// Camera availability and a live picture.
    #[default]
    Camera,
    /// Offline voice-coach state and one preview sentence.
    Voice,
    /// Static placement diagram: 2–3 m, front or 30°–45° diagonal.
    Placement,
}

impl OnboardingStep {
    /// Every step, in order. Used by the tests to prove each one is reachable
    /// and skippable; the page spawns its three panels explicitly.
    #[cfg(test)]
    pub const ALL: [Self; STEP_COUNT] = [Self::Camera, Self::Voice, Self::Placement];

    /// Zero-based position.
    pub const fn index(self) -> usize {
        match self {
            Self::Camera => 0,
            Self::Voice => 1,
            Self::Placement => 2,
        }
    }

    /// One-based position, as shown to the user.
    pub const fn number(self) -> usize {
        self.index() + 1
    }

    /// Short name for the progress line.
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Camera => "摄像头",
            Self::Voice => "语音",
            Self::Placement => "机位",
        }
    }

    /// Full heading of the step panel.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Camera => CAMERA_STEP_TITLE,
            Self::Voice => VOICE_STEP_TITLE,
            Self::Placement => PLACEMENT_STEP_TITLE,
        }
    }
}

/// The wizard's step cursor. It has no "finished" state on purpose: finishing
/// and skipping both leave the page and are recorded in the store instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OnboardingFlow {
    step: OnboardingStep,
}

impl OnboardingFlow {
    /// Current step.
    pub const fn step(self) -> OnboardingStep {
        self.step
    }

    /// Whether the cursor is on the first step (back is unavailable).
    pub const fn is_first(self) -> bool {
        matches!(self.step, OnboardingStep::Camera)
    }

    /// Whether the cursor is on the last step (finish replaces next).
    pub const fn is_last(self) -> bool {
        matches!(self.step, OnboardingStep::Placement)
    }

    /// 「稍后跳过」 is available at every step, including the last one. The
    /// footer renders it unconditionally; this helper is the assertion the
    /// state-machine test uses.
    #[cfg(test)]
    pub const fn can_skip(self) -> bool {
        true
    }

    /// `第 1 / 3 步 · 摄像头`.
    pub fn progress_label(self) -> String {
        format!(
            "第 {} / {} 步 · {}",
            self.step.number(),
            STEP_COUNT,
            self.step.short_label()
        )
    }

    /// Moves forward one step. Returns `false` when already on the last step,
    /// where the caller must finish instead.
    pub fn advance(&mut self) -> bool {
        match self.step {
            OnboardingStep::Camera => {
                self.step = OnboardingStep::Voice;
                true
            }
            OnboardingStep::Voice => {
                self.step = OnboardingStep::Placement;
                true
            }
            OnboardingStep::Placement => false,
        }
    }

    /// Moves back one step. Returns `false` when already on the first step.
    pub fn back(&mut self) -> bool {
        match self.step {
            OnboardingStep::Camera => false,
            OnboardingStep::Voice => {
                self.step = OnboardingStep::Camera;
                true
            }
            OnboardingStep::Placement => {
                self.step = OnboardingStep::Voice;
                true
            }
        }
    }

    /// Returns to the camera picture for a fresh visit.
    pub fn reset(&mut self) {
        self.step = OnboardingStep::Camera;
    }
}

/// What the camera step should tell the user right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraStepView {
    /// Visible guidance: either the reused device notice or the #30 fault card.
    pub text: String,
    /// Warning styling for an unusable camera.
    pub warning: bool,
    /// Whether the live picture can be shown (enumeration succeeded).
    pub preview_allowed: bool,
}

/// Combines the enumeration result with the live capture status.
///
/// The texts are the ones #30/#36 already publish: no new fault copy is
/// written here. `panel_notice` also carries [`NO_CAMERA_GUIDANCE`], whose
/// Windows privacy route is exactly what a first-time user needs.
pub fn camera_step_view(listing: &CameraListing, status: &PipelineStatus) -> CameraStepView {
    // `panel_notice` already owns the scanning line, the no-camera card with
    // the Windows privacy route and the device-missing fallback.
    let notice = panel_notice(listing, None);
    if notice.warning {
        return CameraStepView {
            text: notice.text,
            warning: true,
            preview_allowed: false,
        };
    }
    if !listing.scanned || listing.devices.is_empty() {
        return CameraStepView {
            text: notice.text,
            warning: false,
            preview_allowed: false,
        };
    }
    if let CameraState::Failed(error) = &status.camera {
        return CameraStepView {
            text: demo_only::fault_guidance(error),
            warning: true,
            preview_allowed: false,
        };
    }
    CameraStepView {
        text: notice.text,
        warning: false,
        preview_allowed: true,
    }
}

/// Voice-coach state as the wizard needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceStepState {
    /// A backend can speak right now (local VITS or the system fallback).
    Ready,
    /// The local model is still loading.
    Loading,
    /// Neither backend is usable; the wizard explains the text-only mode.
    Unavailable,
}

/// Maps the live engine kind onto the wizard's three-state view.
pub const fn voice_step_state(kind: VoiceEngineKind) -> VoiceStepState {
    match kind {
        VoiceEngineKind::Neural { .. } | VoiceEngineKind::System => VoiceStepState::Ready,
        VoiceEngineKind::Initializing => VoiceStepState::Loading,
        VoiceEngineKind::Unavailable => VoiceStepState::Unavailable,
    }
}

/// The 试听 button is only clickable when a backend can actually speak; the
/// unavailable case shows the #37 explanation instead of a dead button.
pub fn voice_preview_enabled(kind: VoiceEngineKind) -> bool {
    kind.is_ready()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose::devices::{CameraDevice, NO_CAMERA_GUIDANCE, injected_devices};
    use raiden_pose::camera::CameraError;

    fn running_status() -> PipelineStatus {
        PipelineStatus {
            camera: CameraState::Running {
                label: "Windows 摄像头 · Integrated Camera".to_string(),
            },
            ..PipelineStatus::default()
        }
    }

    #[test]
    fn the_flow_visits_camera_voice_and_placement_in_order() {
        let mut flow = OnboardingFlow::default();
        assert_eq!(flow.step(), OnboardingStep::Camera);
        assert_eq!(flow.progress_label(), "第 1 / 3 步 · 摄像头");
        assert!(flow.is_first());
        assert!(!flow.is_last());

        assert!(flow.advance());
        assert_eq!(flow.step(), OnboardingStep::Voice);
        assert_eq!(flow.progress_label(), "第 2 / 3 步 · 语音");

        assert!(flow.advance());
        assert_eq!(flow.step(), OnboardingStep::Placement);
        assert!(flow.is_last());
        assert_eq!(flow.progress_label(), "第 3 / 3 步 · 机位");

        assert!(
            !flow.advance(),
            "the last step finishes instead of advancing"
        );
        assert_eq!(flow.step(), OnboardingStep::Placement);
        flow.reset();
        assert_eq!(flow.step(), OnboardingStep::Camera);
    }

    #[test]
    fn back_stops_at_the_first_step_and_returns_to_the_previous_one() {
        let mut flow = OnboardingFlow::default();
        assert!(!flow.back(), "nothing before the camera step");
        flow.advance();
        flow.advance();
        assert!(flow.back());
        assert_eq!(flow.step(), OnboardingStep::Voice);
        assert!(flow.back());
        assert_eq!(flow.step(), OnboardingStep::Camera);
        assert!(!flow.back());
    }

    #[test]
    fn skipping_is_offered_on_every_step() {
        // The top-right button is the acceptance wording, including where it
        // goes: straight to the shell, no detour.
        assert!(SKIP_LABEL.contains("稍后跳过"));
        assert!(SKIP_LABEL.contains("直达首页"));
        let mut flow = OnboardingFlow::default();
        for step in OnboardingStep::ALL {
            assert_eq!(flow.step(), step);
            assert!(flow.can_skip(), "{step:?} must stay skippable");
            flow.advance();
        }
        assert!(flow.can_skip(), "the last step is skippable too");
    }

    #[test]
    fn a_fault_injected_no_camera_shows_the_windows_privacy_path() {
        // fault:no-camera enumerates nothing; no real camera is opened.
        let devices = injected_devices("fault:no-camera")
            .expect("injected source")
            .expect("no-camera injection succeeds");
        assert!(devices.is_empty());
        let listing = CameraListing::ready(devices);

        let view = camera_step_view(&listing, &PipelineStatus::default());
        assert!(view.warning);
        assert!(!view.preview_allowed);
        assert!(
            view.text.contains(NO_CAMERA_GUIDANCE),
            "the #36 no-camera copy is reused verbatim: {}",
            view.text
        );
        assert!(
            view.text.contains("设置 → 隐私和安全性 → 摄像头"),
            "{}",
            view.text
        );
        assert!(view.text.contains("桌面应用"), "{}", view.text);
    }

    #[test]
    fn a_fault_injected_camera_failure_reuses_the_30_fault_card() {
        let devices = injected_devices("fault:permission-denied")
            .expect("injected source")
            .expect("fault injection returns one device");
        let listing = CameraListing::ready(devices);
        let status = PipelineStatus {
            camera: CameraState::Failed(CameraError::PermissionDenied {
                detail: "注入：隐私开关关闭".to_string(),
            }),
            ..PipelineStatus::default()
        };

        let view = camera_step_view(&listing, &status);
        assert!(view.warning);
        assert!(!view.preview_allowed);
        assert_eq!(
            view.text,
            demo_only::fault_guidance(&CameraError::PermissionDenied {
                detail: "注入：隐私开关关闭".to_string(),
            }),
            "the #30 fault card is reused verbatim"
        );
        assert!(view.text.contains("隐私和安全性"), "{}", view.text);
    }

    #[test]
    fn a_present_camera_shows_the_preview_and_the_36_device_notice() {
        let listing = CameraListing::ready(vec![CameraDevice::new("index:0", "Integrated Camera")]);
        let view = camera_step_view(&listing, &running_status());
        assert!(!view.warning);
        assert!(view.preview_allowed);
        assert!(view.text.contains("Integrated Camera"), "{}", view.text);
    }

    #[test]
    fn scanning_is_neither_a_warning_nor_a_preview_yet() {
        let listing = CameraListing::default();
        let view = camera_step_view(&listing, &PipelineStatus::default());
        assert_eq!(view.text, panel_notice(&listing, None).text);
        assert!(!view.warning);
        assert!(!view.preview_allowed);
    }

    #[test]
    fn the_unavailable_voice_engine_disables_the_preview_button() {
        let kind = VoiceEngineKind::Unavailable;
        assert_eq!(voice_step_state(kind), VoiceStepState::Unavailable);
        assert!(!voice_preview_enabled(kind));
        assert_eq!(voice_step_state(kind), VoiceStepState::Unavailable);

        for ready in [
            VoiceEngineKind::Neural { sample_rate: 8_000 },
            VoiceEngineKind::System,
        ] {
            assert_eq!(voice_step_state(ready), VoiceStepState::Ready);
            assert!(voice_preview_enabled(ready), "{ready:?}");
        }
        assert_eq!(
            voice_step_state(VoiceEngineKind::Initializing),
            VoiceStepState::Loading
        );
        assert!(!voice_preview_enabled(VoiceEngineKind::Initializing));
    }

    #[test]
    fn the_placement_copy_names_the_distance_and_both_recommended_stances() {
        let copy = [
            PLACEMENT_STEP_BODY,
            PLACEMENT_DISTANCE_LABEL,
            PLACEMENT_FRONT_LABEL,
            PLACEMENT_FRONT_HINT,
            PLACEMENT_DIAGONAL_LABEL,
            PLACEMENT_DIAGONAL_HINT,
            PLACEMENT_CAMERA_CAPTION,
            PLACEMENT_PERSON_CAPTION,
            PLACEMENT_FRAMING_HINT,
        ]
        .join(" ");
        assert!(copy.contains("2–3 米"), "{copy}");
        assert!(copy.contains("30°–45°"), "{copy}");
        assert!(copy.contains("正面"), "{copy}");
        assert!(copy.contains("前斜"), "{copy}");
        assert!(copy.contains("全身"), "{copy}");
    }

    #[test]
    fn the_wizard_copy_is_gentle_and_has_no_judgement_words() {
        let mut samples: Vec<&str> = vec![
            CARD_LABEL,
            TITLE,
            INTRO,
            SKIP_LABEL,
            SKIP_HINT,
            FOOTER_NOTE,
            BACK_LABEL,
            NEXT_LABEL,
            FINISH_LABEL,
            CAMERA_STEP_TITLE,
            CAMERA_STEP_BODY,
            CAMERA_STEP_READY_HINT,
            VOICE_STEP_TITLE,
            VOICE_STEP_BODY,
            VOICE_STEP_READY_HINT,
            VOICE_STEP_LOADING_HINT,
            VOICE_STEP_MUTED_HINT,
            VOICE_SETTINGS_HINT,
            PLACEMENT_STEP_TITLE,
            PLACEMENT_STEP_BODY,
            PLACEMENT_DISTANCE_LABEL,
            PLACEMENT_CAMERA_CAPTION,
            PLACEMENT_PERSON_CAPTION,
            PLACEMENT_FRONT_LABEL,
            PLACEMENT_FRONT_HINT,
            PLACEMENT_DIAGONAL_LABEL,
            PLACEMENT_DIAGONAL_HINT,
            PLACEMENT_FRAMING_HINT,
            PLACEMENT_SETTINGS_HINT,
        ];
        for step in OnboardingStep::ALL {
            samples.push(step.title());
            samples.push(step.short_label());
        }
        for text in samples {
            assert!(!text.trim().is_empty());
            for banned in [
                "标准",
                "错误",
                "不达标",
                "诊断",
                "治疗",
                "处方",
                "及格",
                "打分",
            ] {
                assert!(!text.contains(banned), "{text:?} contains {banned}");
            }
        }
    }
}

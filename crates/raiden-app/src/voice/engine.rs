//! Engine selection: the local VITS model first, Windows system TTS as
//! fallback, plain text as the last resort (#37).
//!
//! Which directory is tried, and in what order, is decided by
//! [`raiden_voice::model`]. This module turns that resolution into a real
//! backend and keeps the Chinese explanation the settings page shows.

use std::path::Path;

use bevy::log::{info, warn};
use crossbeam_channel::Receiver;
use raiden_voice::model::{self, ModelError, ModelResolution};
use raiden_voice::{CueId, SpeechCue, VoiceCoach};

use crate::voice::sapi::SapiCoach;
use crate::voice::sherpa::{SherpaCoach, WorkerEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceEngineKind {
    /// The neural model is still loading.
    Initializing,
    /// sherpa-onnx is ready; the rate is the model's native output rate.
    Neural { sample_rate: u32 },
    /// Windows system TTS (offline installed Chinese voice).
    System,
    /// Neither backend is usable; the demo continues silently.
    Unavailable,
}

#[cfg(test)]
/// Which backend the app should use for the current configuration.
///
/// Kept separate from the real engines so the fallback order is testable
/// without a model, a sound card or a Chinese Windows voice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineDecision {
    /// The local VITS model validated.
    Neural,
    /// No model, but the Windows Chinese voice is usable.
    System,
    /// No model and no Chinese system voice: captions only.
    TextOnly,
}

/// The documented fallback chain: VITS → Windows Chinese voice → plain text.
#[cfg(test)]
pub const fn engine_decision(has_model: bool, has_system_voice: bool) -> EngineDecision {
    if has_model {
        EngineDecision::Neural
    } else if has_system_voice {
        EngineDecision::System
    } else {
        EngineDecision::TextOnly
    }
}

impl VoiceEngineKind {
    pub fn is_ready(self) -> bool {
        matches!(self, Self::Neural { .. } | Self::System)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Initializing => "离线语音正在加载…",
            Self::Neural { .. } => "离线语音 · 本地 VITS",
            Self::System => "离线语音 · 系统中文语音兜底",
            Self::Unavailable => "离线语音不可用",
        }
    }
}

pub struct VoiceEngine {
    neural: Option<SherpaCoach>,
    sapi: Option<SapiCoach>,
    kind: VoiceEngineKind,
    detail: String,
    /// Directory this engine was built from, for the settings page.
    model_dir: Option<String>,
}

impl VoiceEngine {
    /// Chooses the local VITS engine when its model validates, otherwise the
    /// system voice, otherwise plain text. Returns the worker event stream when
    /// neural synthesis is in use.
    pub fn bootstrap(setting: Option<&Path>) -> (Self, Option<Receiver<WorkerEvent>>) {
        let resolution = model::locate_model_dir(setting);
        if let Some(model) = resolution.model.clone() {
            let (coach, events) = SherpaCoach::spawn(model.dir().to_path_buf());
            info!(
                "使用离线 VITS 模型：{}（{}）",
                model.dir().display(),
                resolution
                    .origin
                    .map_or("未知来源", model::ModelOrigin::label_zh)
            );
            let detail = model_notice(&resolution);
            (
                Self {
                    neural: Some(coach),
                    sapi: None,
                    kind: VoiceEngineKind::Initializing,
                    detail,
                    model_dir: Some(model.dir().display().to_string()),
                },
                Some(events),
            )
        } else {
            warn!("没有可用的离线 VITS 模型，尝试系统中文语音");
            Self::system_only(neural_reason(&resolution), None)
        }
    }

    fn system_only(
        reason: String,
        model_dir: Option<String>,
    ) -> (Self, Option<Receiver<WorkerEvent>>) {
        match SapiCoach::new() {
            Ok(sapi) => (
                Self {
                    neural: None,
                    sapi: Some(sapi),
                    kind: VoiceEngineKind::System,
                    detail: system_detail(&reason, None),
                    model_dir,
                },
                None,
            ),
            Err(error) => {
                warn!("系统语音也不可用：{error}");
                (
                    Self {
                        neural: None,
                        sapi: None,
                        kind: VoiceEngineKind::Unavailable,
                        detail: system_detail(&reason, Some(&error)),
                        model_dir,
                    },
                    None,
                )
            }
        }
    }

    pub fn kind(&self) -> VoiceEngineKind {
        self.kind
    }

    /// Chinese explanation for the settings page: why this engine is active
    /// and what was rejected.
    pub fn detail(&self) -> &str {
        &self.detail
    }

    /// Directory the neural engine was built from, if any.
    pub fn model_dir(&self) -> Option<&str> {
        self.model_dir.as_deref()
    }

    pub fn mark_neural_ready(&mut self, sample_rate: u32) {
        self.kind = VoiceEngineKind::Neural { sample_rate };
    }

    /// Switches to the system voice after a neural failure. Returns whether a
    /// usable backend remains.
    pub fn fallback_to_system(&mut self) -> bool {
        self.neural = None;
        if self.sapi.is_none() {
            self.sapi = SapiCoach::new().ok();
        }
        if self.sapi.is_some() {
            self.kind = VoiceEngineKind::System;
            self.detail = "神经网络语音不可用，已切换到系统中文语音".to_string();
            true
        } else {
            self.kind = VoiceEngineKind::Unavailable;
            self.detail = "没有可用的离线中文语音，训练将以纯文字继续".to_string();
            false
        }
    }
}

impl VoiceCoach for VoiceEngine {
    fn speak(&mut self, cue: &SpeechCue) {
        match self.kind {
            VoiceEngineKind::Neural { .. } | VoiceEngineKind::Initializing => {
                if let Some(coach) = self.neural.as_mut() {
                    coach.speak(cue);
                }
            }
            VoiceEngineKind::System => {
                if let Some(coach) = self.sapi.as_mut() {
                    coach.speak(cue);
                }
            }
            VoiceEngineKind::Unavailable => {}
        }
    }

    fn stop(&mut self) {
        if let Some(coach) = self.neural.as_mut() {
            coach.stop();
        }
        if let Some(coach) = self.sapi.as_mut() {
            coach.stop();
        }
    }

    fn poll_finished(&mut self) -> Option<CueId> {
        if self.kind == VoiceEngineKind::System {
            self.sapi.as_mut().and_then(VoiceCoach::poll_finished)
        } else {
            None
        }
    }
}

/// Why the local model was not used, in the user's words.
fn neural_reason(resolution: &ModelResolution) -> String {
    match &resolution.setting_error {
        Some(error) => format!("所选模型目录不可用：{}", error.user_message()),
        None => ModelError::NotFound.user_message(),
    }
}

/// Detail line while running on the local model. Usually empty; when the
/// chosen folder was rejected we still say why the packaged model is speaking.
fn model_notice(resolution: &ModelResolution) -> String {
    match &resolution.setting_error {
        Some(error) => format!(
            "所选模型目录不可用：{}，已使用随包模型",
            error.user_message()
        ),
        None => String::new(),
    }
}

/// Detail line for the system fallback / plain-text mode.
fn system_detail(reason: &str, system_error: Option<&str>) -> String {
    match system_error {
        Some(error) => format!("{reason}；{error}，训练将以纯文字继续"),
        None => format!("{reason}，已改用系统中文语音"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_voice::model::{ModelOrigin, TtsModel};

    fn valid_model() -> TtsModel {
        let directory = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            ("model.onnx", 1_200_000),
            ("lexicon.txt", 2_000),
            ("tokens.txt", 200),
            ("phone.fst", 10),
            ("date.fst", 10),
            ("number.fst", 10),
            ("new_heteronym.fst", 10),
        ] {
            std::fs::write(directory.path().join(name), vec![0u8; bytes]).unwrap();
        }
        model::validate_model_dir(directory.path()).expect("valid model")
    }

    fn valid_resolution() -> ModelResolution {
        ModelResolution {
            model: Some(valid_model()),
            origin: Some(ModelOrigin::Setting),
            setting_error: None,
        }
    }

    #[test]
    fn the_engine_falls_back_in_the_documented_order() {
        assert_eq!(engine_decision(true, true), EngineDecision::Neural);
        assert_eq!(engine_decision(true, false), EngineDecision::Neural);
        assert_eq!(engine_decision(false, true), EngineDecision::System);
        assert_eq!(engine_decision(false, false), EngineDecision::TextOnly);
    }

    #[test]
    fn an_invalid_model_folder_is_explained_before_the_fallback() {
        let resolution = ModelResolution {
            model: None,
            origin: None,
            setting_error: Some(ModelError::MissingFile("model.onnx")),
        };
        let reason = neural_reason(&resolution);
        assert!(reason.contains("所选模型目录不可用"), "{reason}");
        assert!(reason.contains("model.onnx"), "{reason}");

        let with_system = system_detail(&reason, None);
        assert!(with_system.contains("已改用系统中文语音"), "{with_system}");

        let without_system = system_detail(&reason, Some("系统没有安装中文语音包"));
        assert!(
            without_system.contains("系统没有安装中文语音包"),
            "{without_system}"
        );
        assert!(without_system.contains("纯文字"), "{without_system}");
    }

    #[test]
    fn a_valid_model_needs_no_notice_and_a_rejected_one_does() {
        assert!(model_notice(&valid_resolution()).is_empty());
        let rejected = ModelResolution {
            model: Some(valid_model()),
            origin: Some(ModelOrigin::Checkout),
            setting_error: Some(ModelError::NotADirectory),
        };
        let notice = model_notice(&rejected);
        assert!(notice.contains("所选模型目录不可用"), "{notice}");
        assert!(notice.contains("已使用随包模型"), "{notice}");
    }

    #[test]
    fn the_unavailable_label_is_the_documented_copy() {
        assert_eq!(VoiceEngineKind::Unavailable.label(), "离线语音不可用");
        assert!(
            VoiceEngineKind::Neural { sample_rate: 8_000 }
                .label()
                .contains("VITS")
        );
        assert!(VoiceEngineKind::System.label().contains("系统中文语音"));
    }
}

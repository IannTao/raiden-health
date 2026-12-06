//! Engine selection: bundled neural TTS first, Windows system TTS as fallback.

use bevy::log::{info, warn};
use crossbeam_channel::Receiver;
use raiden_voice::model::{self, ModelError};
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

impl VoiceEngineKind {
    pub fn is_ready(self) -> bool {
        matches!(self, Self::Neural { .. } | Self::System)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Initializing => "离线语音正在加载…",
            Self::Neural { .. } => "离线语音 · 神经网络",
            Self::System => "离线语音 · 系统中文语音",
            Self::Unavailable => "离线语音不可用",
        }
    }
}

pub struct VoiceEngine {
    neural: Option<SherpaCoach>,
    sapi: Option<SapiCoach>,
    kind: VoiceEngineKind,
    detail: String,
}

impl VoiceEngine {
    /// Chooses the neural engine when its model is present, otherwise the
    /// system voice. Returns the worker event stream when neural synthesis is
    /// in use.
    pub fn bootstrap() -> (Self, Option<Receiver<WorkerEvent>>) {
        match model::locate_model_dir() {
            Ok(model) => {
                let (coach, events) = SherpaCoach::spawn(model.dir().to_path_buf());
                info!("使用内置离线神经网络语音：{}", model.dir().display());
                (
                    Self {
                        neural: Some(coach),
                        sapi: None,
                        kind: VoiceEngineKind::Initializing,
                        detail: String::new(),
                    },
                    Some(events),
                )
            }
            Err(error) => {
                warn!(
                    "未启用内置神经网络语音（{}），尝试系统中文语音",
                    error.user_message()
                );
                Self::system_only(system_detail(&error))
            }
        }
    }

    fn system_only(detail: String) -> (Self, Option<Receiver<WorkerEvent>>) {
        match SapiCoach::new() {
            Ok(sapi) => (
                Self {
                    neural: None,
                    sapi: Some(sapi),
                    kind: VoiceEngineKind::System,
                    detail,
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
                        detail: format!("{detail}；{error}"),
                    },
                    None,
                )
            }
        }
    }

    pub fn kind(&self) -> VoiceEngineKind {
        self.kind
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }

    pub fn mark_neural_ready(&mut self, sample_rate: u32) {
        self.kind = VoiceEngineKind::Neural { sample_rate };
    }

    /// Switches to the system voice after a neural failure. Returns whether a
    /// usable backend remains.
    pub fn fallback_to_system(&mut self) -> bool {
        if self.sapi.is_none() {
            self.sapi = SapiCoach::new().ok();
        }
        if self.sapi.is_some() {
            self.kind = VoiceEngineKind::System;
            self.detail = "神经网络语音不可用，已切换到系统中文语音".to_string();
            true
        } else {
            self.kind = VoiceEngineKind::Unavailable;
            self.detail = "没有可用的离线中文语音".to_string();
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

fn system_detail(error: &ModelError) -> String {
    format!("{}，已改用系统中文语音", error.user_message())
}

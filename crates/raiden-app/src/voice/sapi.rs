//! Windows system-TTS fallback (WinRT speech synthesis, offline voices).
//!
//! This is the safety net when the bundled neural model is missing or cannot
//! be created. It uses the Chinese voice installed with Windows (Huihui,
//! Yaoyao or Kangkang on a typical Chinese Windows install) and never touches
//! the network. The app's arbiter still owns all mute/stop/preemption rules;
//! this backend only speaks or stops on request.

#[cfg(windows)]
mod platform {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use bevy::log::{debug, info, warn};
    use raiden_voice::{CueId, SpeechCue, SpeechProfile, VoiceCoach};
    use tts::Tts;

    struct Inner {
        tts: Tts,
        active: Option<CueId>,
        started: Instant,
        cap: Duration,
    }

    /// Thin wrapper that keeps WinRT's `Tts` on one thread and exposes the
    /// backend through the pure `VoiceCoach` trait.
    pub struct SapiCoach {
        inner: Mutex<Inner>,
    }

    impl SapiCoach {
        pub fn new() -> Result<Self, String> {
            let mut tts = Tts::default().map_err(|error| format!("无法初始化系统语音：{error}"))?;
            let voices = tts
                .voices()
                .map_err(|error| format!("无法枚举系统语音：{error}"))?;
            let voice = voices
                .iter()
                .find(|voice| {
                    voice
                        .language()
                        .to_string()
                        .to_ascii_lowercase()
                        .starts_with("zh")
                })
                .ok_or_else(|| "系统没有安装中文语音包".to_string())?;
            tts.set_voice(voice)
                .map_err(|error| format!("无法选择中文系统语音：{error}"))?;
            info!("系统中文语音兜底已就绪：{}", voice.name());
            Ok(Self {
                inner: Mutex::new(Inner {
                    tts,
                    active: None,
                    started: Instant::now(),
                    cap: Duration::ZERO,
                }),
            })
        }
    }

    impl VoiceCoach for SapiCoach {
        fn speak(&mut self, cue: &SpeechCue) {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            // Apply the user's rate and volume to the system voice too, so the
            // settings page is honest about the fallback engine (#37).
            apply_profile(&mut inner.tts, cue.profile());
            // `interrupt = true` is a second line of defence: the arbiter
            // never starts a cue while another is speaking, but the system
            // voice must never queue a late utterance either.
            match inner.tts.speak(cue.text.clone(), true) {
                Ok(_) => {
                    inner.active = Some(cue.id);
                    inner.started = Instant::now();
                    inner.cap = estimate_duration(&cue.text);
                }
                Err(error) => {
                    warn!("系统语音播报失败：{error}");
                    // Report this cue as finished on the next poll so the
                    // arbiter does not stay "speaking" forever after a
                    // backend failure.
                    inner.active = Some(cue.id);
                    inner.started = Instant::now();
                    inner.cap = Duration::ZERO;
                }
            }
        }

        fn stop(&mut self) {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            if let Err(error) = inner.tts.stop() {
                warn!("停止系统语音失败：{error}");
            }
            inner.active = None;
        }

        fn poll_finished(&mut self) -> Option<CueId> {
            let Ok(mut inner) = self.inner.lock() else {
                return None;
            };
            let id = inner.active?;
            let finished = match inner.tts.is_speaking() {
                Ok(speaking) => !speaking,
                Err(_) => true,
            } || inner.started.elapsed() > inner.cap;
            if finished {
                inner.active = None;
                Some(id)
            } else {
                None
            }
        }
    }

    /// Rough worst-case duration so a stuck WinRT state can never block the
    /// coach forever. Used only as a safety cap, not as the normal completion
    /// signal.
    fn estimate_duration(text: &str) -> Duration {
        let characters = text.chars().count() as f32;
        Duration::from_secs_f32((characters * 0.24 + 1.5).clamp(2.0, 20.0))
    }

    /// Maps the rate tier and volume onto the WinRT backend's own range.
    ///
    /// Some backends report `UnsupportedFeature`; the sentence is still spoken,
    /// so the only consequence is that this backend keeps its previous value.
    fn apply_profile(tts: &mut Tts, profile: SpeechProfile) {
        let rate =
            (tts.normal_rate() * profile.rate.speed_factor()).clamp(tts.min_rate(), tts.max_rate());
        if let Err(error) = tts.set_rate(rate) {
            debug!("系统语音不支持自定义语速：{error}");
        }
        let volume = profile.volume.clamp(tts.min_volume(), tts.max_volume());
        if let Err(error) = tts.set_volume(volume) {
            debug!("系统语音不支持自定义音量：{error}");
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use raiden_voice::{CueId, SpeechCue, VoiceCoach};

    /// Non-Windows builds have no system-TTS backend; the neural model is the
    /// only option there.
    pub struct SapiCoach;

    impl SapiCoach {
        pub fn new() -> Result<Self, String> {
            Err("当前平台没有系统语音兜底".to_string())
        }
    }

    impl VoiceCoach for SapiCoach {
        fn speak(&mut self, _cue: &SpeechCue) {}

        fn stop(&mut self) {}

        fn poll_finished(&mut self) -> Option<CueId> {
            None
        }
    }
}

pub use platform::SapiCoach;

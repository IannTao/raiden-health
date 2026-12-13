//! Bridge from the persisted `voice` partition to the pure voice rules (#37).
//!
//! `raiden-store` owns what is written to `session.json`; `raiden-voice` owns
//! the mute/gate/rate rules. This module is the single conversion point, so the
//! settings page, the runtime and the tests all read the same numbers.

use raiden_store::{VoiceRate, VoiceSettings};
use raiden_voice::{CueArbiter, SpeechProfile, SpeechRate, VoiceCoach, VoiceGates};

/// Everything the runtime needs to apply a settings edit immediately.
#[derive(Debug, Clone, PartialEq)]
pub struct VoicePreferences {
    /// Global mute.
    pub muted: bool,
    /// The four independent category switches.
    pub gates: VoiceGates,
    /// Rate and volume stamped on every new cue.
    pub profile: SpeechProfile,
    /// Local VITS model directory, `None` for the packaged model.
    pub vits_dir: Option<String>,
}

impl VoicePreferences {
    /// Reads the persisted partition.
    pub fn from_store(settings: &VoiceSettings) -> Self {
        Self {
            muted: settings.muted,
            gates: VoiceGates {
                demo_narration: settings.demo_voice,
                live_cue: settings.live_cue_voice,
                rep_count: settings.rep_count_voice,
                rest_reminder: settings.rest_voice,
            },
            profile: SpeechProfile::new(speech_rate(settings.rate), settings.volume),
            vits_dir: settings.vits_dir.clone(),
        }
    }
}

/// Maps the persisted rate tier onto the arbiter's vocabulary.
pub const fn speech_rate(rate: VoiceRate) -> SpeechRate {
    match rate {
        VoiceRate::Slow => SpeechRate::Slow,
        VoiceRate::Normal => SpeechRate::Normal,
        VoiceRate::Fast => SpeechRate::Fast,
    }
}

/// Maps the arbiter's rate tier back to the stored value.
pub const fn store_rate(rate: SpeechRate) -> VoiceRate {
    match rate {
        SpeechRate::Slow => VoiceRate::Slow,
        SpeechRate::Normal => VoiceRate::Normal,
        SpeechRate::Fast => VoiceRate::Fast,
    }
}

/// Applies the persisted values to the live arbiter.
///
/// Returns whether the transition just muted the coach, so the caller can
/// despawn the active audio entity immediately while the caption stays on
/// screen. The current sentence keeps the profile it started with; the new
/// volume/rate apply to the next cue.
pub fn apply_to<C: VoiceCoach>(
    arbiter: &mut CueArbiter<C>,
    preferences: &VoicePreferences,
) -> bool {
    let became_muted = preferences.muted && !arbiter.is_muted();
    if arbiter.is_muted() != preferences.muted {
        arbiter.set_muted(preferences.muted);
    }
    arbiter.set_gates(preferences.gates);
    arbiter.set_profile(preferences.profile);
    became_muted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_persisted_field_reaches_the_runtime_profile() {
        let settings = VoiceSettings {
            muted: true,
            volume: 0.35,
            rate: VoiceRate::Slow,
            demo_voice: false,
            live_cue_voice: true,
            rep_count_voice: false,
            rest_voice: true,
            vits_dir: Some("D:\\models\\vits".to_string()),
        };
        let preferences = VoicePreferences::from_store(&settings);
        assert!(preferences.muted);
        assert_eq!(
            preferences.profile,
            SpeechProfile::new(SpeechRate::Slow, 0.35)
        );
        assert_eq!(
            preferences.gates,
            VoiceGates {
                demo_narration: false,
                live_cue: true,
                rep_count: false,
                rest_reminder: true,
            }
        );
        assert_eq!(preferences.vits_dir.as_deref(), Some("D:\\models\\vits"));
    }

    #[test]
    fn the_three_rate_tiers_round_trip_both_ways() {
        for rate in [VoiceRate::Slow, VoiceRate::Normal, VoiceRate::Fast] {
            assert_eq!(store_rate(speech_rate(rate)), rate);
        }
        for rate in SpeechRate::ALL {
            assert_eq!(speech_rate(store_rate(rate)), rate);
        }
    }

    #[test]
    fn an_out_of_range_volume_is_clamped_before_reaching_the_backend() {
        let settings = VoiceSettings {
            volume: 4.0,
            ..VoiceSettings::default()
        };
        assert_eq!(VoicePreferences::from_store(&settings).profile.volume, 1.0);
    }

    #[test]
    fn persisted_rate_and_volume_reach_the_spoken_cue() {
        use raiden_voice::{CuePriority, RecordingCoach, SubmitOutcome};

        let settings = VoiceSettings {
            volume: 0.35,
            rate: VoiceRate::Fast,
            ..VoiceSettings::default()
        };
        let preferences = VoicePreferences::from_store(&settings);
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);

        assert!(!apply_to(&mut arbiter, &preferences));
        assert!(matches!(
            arbiter.submit("提示", CuePriority::Narration),
            SubmitOutcome::Started(_)
        ));
        assert_eq!(
            recorder.last_profile(),
            Some(SpeechProfile::new(SpeechRate::Fast, 0.35)),
            "the persisted volume and rate are stamped on the spoken cue"
        );
    }

    #[test]
    fn a_gated_category_never_reaches_the_backend_and_the_others_still_do() {
        use raiden_voice::{CuePriority, DropReason, RecordingCoach, SubmitOutcome};

        let settings = VoiceSettings {
            live_cue_voice: false,
            ..VoiceSettings::default()
        };
        let preferences = VoicePreferences::from_store(&settings);
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);
        apply_to(&mut arbiter, &preferences);

        assert_eq!(
            arbiter.submit("膝盖方向再稳一点", CuePriority::Correction),
            SubmitOutcome::Dropped(DropReason::CategoryOff(raiden_voice::CueCategory::LiveCue))
        );
        assert_eq!(recorder.speak_count(), 0);
        assert!(matches!(
            arbiter.submit("八次", CuePriority::RepCount),
            SubmitOutcome::Started(_)
        ));
        assert_eq!(recorder.speak_count(), 1);
    }

    #[test]
    fn muting_through_the_settings_stops_speech_and_reports_the_transition() {
        use raiden_voice::{CuePriority, DropReason, RecordingCoach, SubmitOutcome};

        let preferences = VoicePreferences::from_store(&VoiceSettings {
            muted: true,
            ..VoiceSettings::default()
        });
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);
        assert!(matches!(
            arbiter.submit("正在播报", CuePriority::Narration),
            SubmitOutcome::Started(_)
        ));

        assert!(apply_to(&mut arbiter, &preferences), "became muted");
        assert_eq!(arbiter.current_id(), None);
        assert_eq!(
            recorder.calls().last(),
            Some(&raiden_voice::CoachCall::Stop)
        );
        assert_eq!(
            arbiter.submit("静音期间", CuePriority::Emergency),
            SubmitOutcome::Dropped(DropReason::Muted)
        );
        assert_eq!(recorder.speak_count(), 1);
        // Idempotent: re-applying the same settings is not a second transition.
        assert!(!apply_to(&mut arbiter, &preferences));
    }
}

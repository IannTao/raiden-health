//! Voice-coach engine boundary and cue vocabulary.

use crate::settings::SpeechProfile;

/// Monotonic identifier for one spoken cue.
///
/// The identifier lets the app ignore a late synthesis result or a stale
/// "playback finished" event after the user muted, skipped or preempted it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CueId(u64);

impl CueId {
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// How important a cue is relative to the one already speaking.
///
/// The order is owned by `raiden-cue` so the on-screen live-cue table and the
/// voice arbiter can never drift apart. It is total, from the most to the
/// least important source:
///
/// `Emergency > Correction > StationGuidance > RestReminder > RepCount >
/// Narration`. A cue is dropped while a same-or-higher-priority one speaks; a
/// strictly higher one stops the current sentence and starts immediately.
/// Nothing is ever queued or replayed.
pub use raiden_cue::SpeechPriority as CuePriority;

/// One piece of text the coach may speak.
///
/// The profile travels with the cue so every backend applies the same volume
/// and rate, and a recording stub can prove the settings reached the audio
/// path without an audio device (#37).
#[derive(Debug, Clone, PartialEq)]
pub struct SpeechCue {
    pub id: CueId,
    pub text: String,
    pub priority: CuePriority,
    profile: SpeechProfile,
}

impl SpeechCue {
    pub fn new(id: CueId, text: impl Into<String>, priority: CuePriority) -> Self {
        Self {
            id,
            text: text.into(),
            priority,
            profile: SpeechProfile::default(),
        }
    }

    /// Rate and volume to apply to this cue.
    pub fn profile(&self) -> SpeechProfile {
        self.profile
    }

    /// Stamps the user's current rate and volume on the cue.
    pub fn with_profile(mut self, profile: SpeechProfile) -> Self {
        self.profile = SpeechProfile::new(profile.rate, profile.volume);
        self
    }
}

/// A real TTS/audio backend.
///
/// Implementations must start a cue immediately and must stop immediately;
/// they must never queue a second utterance. The arbiter guarantees that
/// [`VoiceCoach::speak`] is not called while another cue is speaking.
pub trait VoiceCoach {
    /// Starts speaking `cue`. Called only when the arbiter is idle and
    /// unmuted.
    fn speak(&mut self, cue: &SpeechCue);

    /// Stops the current utterance as fast as the backend allows. Called for
    /// mute, skip, emergency stop and engine fallback.
    fn stop(&mut self);

    /// Returns the cue that just finished, if the backend reports completion
    /// itself (the Windows system-TTS fallback does; the Bevy audio path
    /// reports completion through its own resource instead).
    fn poll_finished(&mut self) -> Option<CueId> {
        None
    }
}

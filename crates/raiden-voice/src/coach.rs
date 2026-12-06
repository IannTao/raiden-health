//! Voice-coach engine boundary and cue vocabulary.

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
/// The opening demonstration only submits [`CuePriority::Low`] tips. Safety
/// messages from later milestones can use [`CuePriority::Critical`] to
/// interrupt a low-priority tip, but nothing is ever queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum CuePriority {
    /// Optional coaching tip. Dropped while anything else is speaking.
    #[default]
    Low,
    /// Useful correction. Preempts a low-priority tip.
    Normal,
    /// Safety-relevant message. Preempts anything less important.
    Critical,
}

/// One piece of text the coach may speak.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeechCue {
    pub id: CueId,
    pub text: String,
    pub priority: CuePriority,
}

impl SpeechCue {
    pub fn new(id: CueId, text: impl Into<String>, priority: CuePriority) -> Self {
        Self {
            id,
            text: text.into(),
            priority,
        }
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

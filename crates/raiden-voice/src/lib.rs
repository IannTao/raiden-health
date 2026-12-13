//! Offline Chinese voice-coach rules for raiden-health.
//!
//! This crate deliberately has no Bevy, audio-device, TTS-engine or UI
//! dependency. It owns the parts that must be provably correct:
//!
//! - [`CueArbiter`] decides whether a new spoken cue starts, preempts or is
//!   dropped, and owns the mute/stop state. A recording stub ([`RecordingCoach`])
//!   makes overlapping or queued speech impossible to miss in tests.
//! - [`FULL_NARRATION`] / [`BRIEF_NARRATION`] are the single place where the
//!   opening-demonstration scripts live, kept short and timed to the
//!   four-second squat loop. [`DemoNarration`] pairs the script cursor with the
//!   on-screen subtitle so speech and captions never diverge.
//! - [`pcm`] resamples model output, up-mixes it to the output channel layout
//!   and encodes a WAV buffer without another large allocation per play.
//! - [`model`] locates and validates the bundled sherpa-onnx model files.
//!
//! The real neural and system TTS backends live in `raiden-app`; they only
//! implement [`VoiceCoach`] and wire the produced audio to Bevy/rodio.

pub mod model;
pub mod pcm;

mod arbiter;
mod coach;
mod narration;
mod recording;
pub mod settings;

pub use arbiter::{CueArbiter, DropReason, PREVIEW_CUE_ID, StopReason, SubmitOutcome};
pub use coach::{CueId, CuePriority, SpeechCue, VoiceCoach};
pub use narration::{
    BICEPS_CURL_BRIEF_NARRATION, BICEPS_CURL_FULL_NARRATION, BRIEF_DEMO_DURATION_SECONDS,
    BRIEF_NARRATION, DEMO_DURATION_SECONDS, DEMO_NARRATION, DemoNarration, EMPTY_NARRATION,
    FULL_NARRATION, LATERAL_RAISE_BRIEF_NARRATION, LATERAL_RAISE_FULL_NARRATION, NarrationCursor,
    NarrationLine, NarrationStep, REVERSE_LUNGE_BRIEF_NARRATION, REVERSE_LUNGE_FULL_NARRATION,
    STANDING_PRESS_BRIEF_NARRATION, STANDING_PRESS_FULL_NARRATION,
};
pub use raiden_cue::SpeechPriority;
pub use recording::{CoachCall, RecordingCoach};
pub use settings::{CueCategory, SpeechProfile, SpeechRate, VoiceGates};

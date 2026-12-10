//! Offline Chinese voice-coach rules for raiden-health.
//!
//! This crate deliberately has no Bevy, audio-device, TTS-engine or UI
//! dependency. It owns the parts that must be provably correct:
//!
//! - [`CueArbiter`] decides whether a new spoken cue starts, preempts or is
//!   dropped, and owns the mute/stop state. A recording stub ([`RecordingCoach`])
//!   makes overlapping or queued speech impossible to miss in tests.
//! - [`DEMO_NARRATION`] is the single place where the opening-demonstration
//!   script lives, kept short and timed to the four-second squat loop.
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

pub use arbiter::{CueArbiter, DropReason, StopReason, SubmitOutcome};
pub use coach::{CueId, CuePriority, SpeechCue, VoiceCoach};
pub use narration::{DEMO_NARRATION, NarrationCursor, NarrationLine};
pub use raiden_cue::SpeechPriority;
pub use recording::{CoachCall, RecordingCoach};

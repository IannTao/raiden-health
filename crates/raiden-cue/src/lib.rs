//! Deterministic live-cue rules for raiden-health.
//!
//! During a workout at most one lightweight cue may be on screen. The same
//! decision event feeds the screen and the voice coach, so the two channels
//! can never show/say different things.
//!
//! This crate has no dependency on Bevy, audio, cameras or the system clock:
//!
//! - [`LiveCueArbitrator`] decides show / cooldown / drop from a frame
//!   timestamp, the current squat-cycle id, the detected issue set, whether a
//!   cue is still visible and the mute state.
//! - [`LiveIssue::ALL`] is the arbitration order:
//!   full-body lost > descent too fast > knee inward > insufficient depth.
//! - [`CueDisplay`] gives "is a cue visible?" one definition shared by the app
//!   and the tests.
//!
//! See `docs/adr/0007-live-cue-arbitration-and-rest-flow.md` for the full
//! decision matrix.

mod arbiter;
mod catalog;
mod issue;

pub use arbiter::{
    CueDecision, CueDisplay, CueDropReason, CueObservation, DEFAULT_COOLDOWN, DEFAULT_DISPLAY_HOLD,
    DisplayedCue, LiveCueArbitrator, LiveCueConfig,
};
pub use catalog::LiveCue;
pub use issue::{IssueFlags, LiveIssue};

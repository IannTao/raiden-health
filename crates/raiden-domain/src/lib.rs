//! Pure domain rules for raiden-health.
//!
//! This crate deliberately has no UI, rendering, file-system or Bevy
//! dependencies. It can be unit-tested without a window and reused by the
//! future camera, pose and workout-session layers.

mod exercise;
mod preferences;
mod rest;
mod safety;

pub use exercise::Exercise;
pub use preferences::{
    REST_SECONDS_DEFAULT, REST_SECONDS_MAX, REST_SECONDS_MIN, REST_SECONDS_STEP,
    TARGET_REPS_DEFAULT, TARGET_REPS_MAX, TARGET_REPS_MIN, WorkoutPreferences,
};
pub use rest::{REST_EXTEND_SECONDS, RestTimer};
pub use safety::{GateError, SafetyGate};

/// The MVP only contains a single exercise, but the default number of sets is
/// already part of the workout configuration shown on the home screen.
pub const DEFAULT_SETS: u8 = 3;

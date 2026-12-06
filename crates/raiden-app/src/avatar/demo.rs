//! Demonstration clock and completion outcome.
//!
//! Kept free of Bevy types so the "auto advance after the demo" rule can be
//! unit-tested without opening a window.

use std::time::Duration;

/// How long the opening demonstration runs before advancing to preparation.
///
/// The squat cycle itself is four seconds, so this shows nine full repetitions
/// and lands inside the 30–45 second range from the product spec.
pub const DEMO_DURATION_SECONDS: f32 = 36.0;

/// Length of one procedural squat repetition.
pub const SQUAT_CYCLE_SECONDS: f32 = 4.0;

/// Why the demonstration screen was left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DemoOutcome {
    /// Still playing.
    #[default]
    Playing,
    /// The full demonstration played to the end.
    Completed,
    /// The user pressed "跳过示范".
    Skipped,
}

/// Monotonic clock for one visit to the demonstration screen.
#[derive(Debug, Clone)]
pub struct DemoTimeline {
    duration: f32,
    elapsed: f32,
    finished: bool,
}

impl Default for DemoTimeline {
    fn default() -> Self {
        Self::new(DEMO_DURATION_SECONDS)
    }
}

impl DemoTimeline {
    /// Creates a timeline with an explicit duration in seconds.
    pub fn new(duration: f32) -> Self {
        Self {
            duration: duration.max(0.0),
            elapsed: 0.0,
            finished: false,
        }
    }

    /// Restarts the clock.
    pub fn reset(&mut self) {
        self.elapsed = 0.0;
        self.finished = false;
    }

    /// Advances the clock and returns `true` exactly once when it completes.
    pub fn tick(&mut self, delta: Duration) -> bool {
        if self.finished {
            return false;
        }
        self.elapsed = (self.elapsed + delta.as_secs_f32()).min(self.duration);
        if self.elapsed >= self.duration {
            self.finished = true;
            return true;
        }
        false
    }

    /// Seconds played so far.
    pub fn elapsed(&self) -> f32 {
        self.elapsed
    }

    /// Total duration in seconds.
    pub fn duration(&self) -> f32 {
        self.duration
    }

    /// Remaining seconds, clamped at zero.
    #[cfg(test)]
    pub fn remaining(&self) -> f32 {
        (self.duration - self.elapsed).max(0.0)
    }

    /// Fraction played, from 0 to 1.
    pub fn progress(&self) -> f32 {
        if self.duration <= f32::EPSILON {
            1.0
        } else {
            (self.elapsed / self.duration).clamp(0.0, 1.0)
        }
    }

    /// Whether the timeline already completed.
    #[cfg(test)]
    pub fn is_finished(&self) -> bool {
        self.finished
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advances_once_after_the_duration() {
        let mut timeline = DemoTimeline::new(36.0);
        assert!(!timeline.tick(Duration::from_secs(35)));
        assert!(timeline.tick(Duration::from_secs(1)));
        assert!(timeline.is_finished());
        assert!(!timeline.tick(Duration::from_secs(1)));
        assert_eq!(timeline.progress(), 1.0);
        assert_eq!(timeline.remaining(), 0.0);
    }

    #[test]
    fn progress_is_clamped_and_reset_restarts() {
        let mut timeline = DemoTimeline::new(10.0);
        timeline.tick(Duration::from_secs(20));
        assert_eq!(timeline.elapsed(), 10.0);
        timeline.reset();
        assert_eq!(timeline.elapsed(), 0.0);
        assert_eq!(timeline.progress(), 0.0);
        assert!(!timeline.is_finished());
    }

    #[test]
    fn a_zero_duration_finishes_immediately() {
        let mut timeline = DemoTimeline::new(0.0);
        assert!(timeline.tick(Duration::ZERO));
    }

    #[test]
    fn squat_cycle_divides_the_demo_evenly() {
        let cycles = DEMO_DURATION_SECONDS / SQUAT_CYCLE_SECONDS;
        assert!((cycles - 9.0).abs() < f32::EPSILON);
    }
}

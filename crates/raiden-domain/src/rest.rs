//! Pure between-set rest countdown.
//!
//! The timer never reads a clock. The app calls [`RestTimer::tick`] with the
//! Bevy frame delta, and tests call it with explicit durations. Paused means
//! the remaining value does not change.

use std::time::Duration;

use crate::preferences::{REST_SECONDS_MAX, REST_SECONDS_MIN};

/// Extra time added by the "+15 秒" button.
pub const REST_EXTEND_SECONDS: u64 = 15;

/// Deterministic rest countdown between sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestTimer {
    remaining: Duration,
    paused: bool,
    finished: bool,
}

impl Default for RestTimer {
    fn default() -> Self {
        Self::new(crate::preferences::REST_SECONDS_DEFAULT)
    }
}

impl RestTimer {
    /// Starts a countdown, clamping the configured interval to 60–90 seconds.
    pub fn new(seconds: u16) -> Self {
        let seconds = seconds.clamp(REST_SECONDS_MIN, REST_SECONDS_MAX);
        Self {
            remaining: Duration::from_secs(u64::from(seconds)),
            paused: false,
            finished: false,
        }
    }

    pub fn remaining(&self) -> Duration {
        self.remaining
    }

    /// Whole seconds left, rounded up so the UI never shows "0" while time
    /// remains.
    pub fn remaining_seconds(&self) -> u64 {
        self.remaining.as_secs()
            + if self.remaining.subsec_nanos() > 0 {
                1
            } else {
                0
            }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Advances the countdown and returns `true` when it has reached zero.
    ///
    /// A paused or already-finished timer is not advanced. Overshooting the
    /// remaining time clamps at zero.
    pub fn tick(&mut self, delta: Duration) -> bool {
        if self.paused || self.finished {
            return self.finished;
        }
        self.remaining = self.remaining.saturating_sub(delta);
        if self.remaining.is_zero() {
            self.finished = true;
        }
        self.finished
    }

    /// Adds 15 seconds. Repeated calls stack; adding after the timer finished
    /// re-opens it (the UI normally transitions away before this can happen).
    pub fn extend(&mut self) {
        self.remaining += Duration::from_secs(REST_EXTEND_SECONDS);
        self.finished = false;
    }

    /// Adds an arbitrary duration, used by [`Self::extend`] and tests.
    pub fn add(&mut self, extra: Duration) {
        self.remaining += extra;
        self.finished = false;
    }

    /// Pauses the countdown; [`Self::tick`] becomes a no-op.
    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Resumes a paused countdown.
    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// "提前开始下一组": ends the countdown immediately.
    pub fn finish_early(&mut self) {
        self.remaining = Duration::ZERO;
        self.finished = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_sixty_seconds_and_construction_clamps_to_60_90() {
        assert_eq!(RestTimer::default().remaining(), Duration::from_secs(60));
        assert_eq!(RestTimer::new(0).remaining(), Duration::from_secs(60));
        assert_eq!(RestTimer::new(30).remaining(), Duration::from_secs(60));
        assert_eq!(RestTimer::new(60).remaining(), Duration::from_secs(60));
        assert_eq!(RestTimer::new(90).remaining(), Duration::from_secs(90));
        assert_eq!(RestTimer::new(200).remaining(), Duration::from_secs(90));
    }

    #[test]
    fn ticking_reaches_zero_exactly_and_never_goes_negative() {
        let mut timer = RestTimer::new(60);
        assert!(!timer.tick(Duration::from_secs(59)));
        assert_eq!(timer.remaining(), Duration::from_secs(1));
        assert!(!timer.tick(Duration::from_millis(999)));
        assert!(timer.tick(Duration::from_millis(1)));
        assert!(timer.is_finished());
        assert_eq!(timer.remaining(), Duration::ZERO);
        // Further ticks keep reporting finished and stay at zero.
        assert!(timer.tick(Duration::from_secs(10)));
        assert_eq!(timer.remaining(), Duration::ZERO);
    }

    #[test]
    fn overshooting_a_tick_clamps_to_zero() {
        let mut timer = RestTimer::new(60);
        assert!(timer.tick(Duration::from_secs(120)));
        assert_eq!(timer.remaining(), Duration::ZERO);
    }

    #[test]
    fn repeated_plus_15_stacks() {
        let mut timer = RestTimer::new(60);
        timer.tick(Duration::from_secs(20));
        assert_eq!(timer.remaining(), Duration::from_secs(40));
        timer.extend();
        timer.extend();
        timer.extend();
        assert_eq!(timer.remaining(), Duration::from_secs(85));
        assert_eq!(timer.remaining_seconds(), 85);
        assert!(!timer.is_finished());
    }

    #[test]
    fn early_start_finishes_immediately() {
        let mut timer = RestTimer::new(90);
        timer.finish_early();
        assert!(timer.is_finished());
        assert_eq!(timer.remaining(), Duration::ZERO);
        assert!(timer.tick(Duration::from_secs(1)));
    }

    #[test]
    fn a_paused_timer_does_not_advance() {
        let mut timer = RestTimer::new(60);
        timer.tick(Duration::from_secs(10));
        timer.pause();
        assert!(!timer.tick(Duration::from_secs(300)));
        assert_eq!(timer.remaining(), Duration::from_secs(50));
        assert!(timer.is_paused());
        timer.resume();
        assert!(!timer.tick(Duration::from_secs(49)));
        assert!(timer.tick(Duration::from_secs(1)));
    }

    #[test]
    fn the_remaining_seconds_rounds_up_for_the_ui() {
        let mut timer = RestTimer::new(60);
        timer.tick(Duration::from_millis(1));
        assert_eq!(timer.remaining_seconds(), 60);
        timer.tick(Duration::from_millis(999));
        assert_eq!(timer.remaining_seconds(), 59);
    }
}

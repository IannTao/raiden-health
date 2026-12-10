//! Deterministic default-session duration model.
//!
//! The end-to-end budget is computed from fixed, reviewable parts instead of a
//! stopwatch: one opening demonstration, three sets of the same rep cadence as
//! the committed `standard` benchmark, two configured rests and the three
//! station checks. The integration test `session_timing` replaces the rep
//! cadence constant with timestamps taken from the real benchmark.
//!
//! Word needed for the acceptance record: the budget is 4.5–6.0 minutes, i.e.
//! 270–360 seconds.

use std::fmt;

/// The demonstration timeline is 9 × 4 s = 36 s, inside the 30–45 s product
/// range.
pub const DEMONSTRATION_SECONDS: f32 = 36.0;
/// A station self-check needs 1.5 s of continuously visible required joints.
pub const STATION_SECONDS: f32 = 1.5;
/// Default between-set rest.
pub const REST_SECONDS: u16 = 60;
/// Number of sets in a default session.
pub const SETS: u8 = 3;
/// Default reps per set.
pub const TARGET_REPS: u8 = 10;
/// Rep-cycle seconds measured from the committed `standard` benchmark
/// (86 frames at 15 FPS). The home quick-start estimate uses this fixed,
/// deterministic cadence so changing sets/reps/rest is the only thing that
/// moves the number.
pub const DEFAULT_REP_CYCLE_SECONDS: f32 = 5.733;
/// Products acceptance window.
pub const MIN_SESSION_SECONDS: f32 = 270.0;
/// Products acceptance window.
pub const MAX_SESSION_SECONDS: f32 = 360.0;

/// The parts of the deterministic estimate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimingBreakdown {
    pub demonstration: f32,
    pub sets: f32,
    pub rests: f32,
    pub stations: f32,
}

impl TimingBreakdown {
    /// Sum of all parts, in seconds.
    pub fn total(self) -> f32 {
        self.demonstration + self.sets + self.rests + self.stations
    }

    /// Whether the total lands inside the 4.5–6 minute acceptance window.
    pub fn is_within_acceptance(self) -> bool {
        (MIN_SESSION_SECONDS..=MAX_SESSION_SECONDS).contains(&self.total())
    }

    /// Whole-minute clock form used by the home-screen estimate, e.g.
    /// `5:32`.
    pub fn clock_label(self) -> String {
        let total_seconds = self.total().round().max(0.0) as u32;
        format!("{}:{:02}", total_seconds / 60, total_seconds % 60)
    }
}

impl fmt::Display for TimingBreakdown {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let total = self.total();
        let total_seconds = total.round() as u32;
        write!(
            formatter,
            "示范 {:.1}s + 动作 {:.1}s + 休息 {:.1}s + 站位 {:.1}s = {:.1}s（{}:{:02}）",
            self.demonstration,
            self.sets,
            self.rests,
            self.stations,
            total,
            total_seconds / 60,
            total_seconds % 60
        )
    }
}

/// Estimate from the measured rep-cycle duration of the standard benchmark.
pub fn default_session_estimate(rep_cycle_seconds: f32) -> TimingBreakdown {
    session_estimate(rep_cycle_seconds, SETS, TARGET_REPS, REST_SECONDS)
}

/// Deterministic estimate for arbitrary quick-start parameters.
///
/// The same parts and cadence as the default model: one opening
/// demonstration, `sets × target_reps` reps at `rep_cycle_seconds`, one rest
/// between every two sets, and one station check per set.
pub fn session_estimate(
    rep_cycle_seconds: f32,
    sets: u8,
    target_reps: u8,
    rest_seconds: u16,
) -> TimingBreakdown {
    let set_count = f32::from(sets.max(1));
    TimingBreakdown {
        demonstration: DEMONSTRATION_SECONDS,
        sets: rep_cycle_seconds * f32::from(target_reps) * set_count,
        rests: f32::from(rest_seconds) * (set_count - 1.0),
        stations: STATION_SECONDS * set_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_model_is_inside_the_acceptance_window() {
        // 86 frames at 15 FPS = 5.733 s per full standard rep.
        let estimate = default_session_estimate(5.733);
        assert!(estimate.is_within_acceptance(), "{estimate}");
        assert_eq!(estimate.demonstration, DEMONSTRATION_SECONDS);
        assert!((estimate.sets - 171.99).abs() < 0.01);
        assert!((estimate.total() - 332.49).abs() < 0.01);
        assert!(estimate.to_string().contains("5:32"));
    }

    #[test]
    fn the_demonstration_stays_in_the_product_range() {
        assert!((30.0..=45.0).contains(&DEMONSTRATION_SECONDS));
    }

    #[test]
    fn a_slower_rep_cadence_can_leave_the_window() {
        assert!(!default_session_estimate(8.0).is_within_acceptance());
        assert!(default_session_estimate(4.0).is_within_acceptance());
    }

    #[test]
    fn parameterized_estimates_follow_the_same_deterministic_parts() {
        let short = session_estimate(DEFAULT_REP_CYCLE_SECONDS, 1, 8, 60);
        let long = session_estimate(DEFAULT_REP_CYCLE_SECONDS, 5, 12, 90);
        assert!(long.total() > short.total());
        assert_eq!(short.rests, 0.0, "one set has no between-set rest");
        assert_eq!(long.rests, 90.0 * 4.0);
        assert_eq!(short.stations, STATION_SECONDS);
        assert_eq!(long.stations, STATION_SECONDS * 5.0);
        assert_eq!(
            default_session_estimate(DEFAULT_REP_CYCLE_SECONDS),
            session_estimate(DEFAULT_REP_CYCLE_SECONDS, SETS, TARGET_REPS, REST_SECONDS)
        );
        assert_eq!(
            default_session_estimate(DEFAULT_REP_CYCLE_SECONDS).clock_label(),
            "5:32"
        );
    }
}

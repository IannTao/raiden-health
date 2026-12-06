/// Smallest allowed number of reps per set.
pub const TARGET_REPS_MIN: u8 = 8;
/// Largest allowed number of reps per set.
pub const TARGET_REPS_MAX: u8 = 12;
/// Default number of reps per set.
pub const TARGET_REPS_DEFAULT: u8 = 10;
/// Smallest allowed rest interval, in seconds.
pub const REST_SECONDS_MIN: u16 = 60;
/// Largest allowed rest interval, in seconds.
pub const REST_SECONDS_MAX: u16 = 90;
/// Default rest interval, in seconds.
pub const REST_SECONDS_DEFAULT: u16 = 60;
/// Step used by the rest-interval controls.
pub const REST_SECONDS_STEP: u16 = 5;

/// User-adjustable workout preferences.
///
/// Values are always clamped to the supported ranges. Constructors and
/// setters are total functions, so neither persisted files nor UI input can
/// create an invalid configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkoutPreferences {
    target_reps: u8,
    rest_seconds: u16,
}

impl WorkoutPreferences {
    /// Creates preferences, clamping both values into their supported range.
    pub fn new(target_reps: u16, rest_seconds: u16) -> Self {
        Self {
            target_reps: target_reps.clamp(u16::from(TARGET_REPS_MIN), u16::from(TARGET_REPS_MAX))
                as u8,
            rest_seconds: rest_seconds.clamp(REST_SECONDS_MIN, REST_SECONDS_MAX),
        }
    }

    /// Target reps per set, always in `8..=12`.
    pub const fn target_reps(self) -> u8 {
        self.target_reps
    }

    /// Rest between sets, always in `60..=90` seconds.
    pub const fn rest_seconds(self) -> u16 {
        self.rest_seconds
    }

    /// Returns a copy with the target reps clamped into range.
    pub fn with_target_reps(self, target_reps: u16) -> Self {
        Self::new(target_reps, self.rest_seconds)
    }

    /// Returns a copy with the rest interval clamped into range.
    pub fn with_rest_seconds(self, rest_seconds: u16) -> Self {
        Self::new(u16::from(self.target_reps), rest_seconds)
    }

    /// Moves the target reps by `delta`, clamping at the range boundaries.
    pub fn adjust_target_reps(self, delta: i16) -> Self {
        let next = (i32::from(self.target_reps) + i32::from(delta))
            .clamp(i32::from(TARGET_REPS_MIN), i32::from(TARGET_REPS_MAX));
        Self::new(next as u16, self.rest_seconds)
    }

    /// Moves the rest interval by `delta`, clamping at the range boundaries.
    pub fn adjust_rest_seconds(self, delta: i16) -> Self {
        let next = (i32::from(self.rest_seconds) + i32::from(delta))
            .clamp(i32::from(REST_SECONDS_MIN), i32::from(REST_SECONDS_MAX));
        Self::new(u16::from(self.target_reps), next as u16)
    }
}

impl Default for WorkoutPreferences {
    fn default() -> Self {
        Self::new(TARGET_REPS_DEFAULT.into(), REST_SECONDS_DEFAULT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_product_spec() {
        let preferences = WorkoutPreferences::default();
        assert_eq!(preferences.target_reps(), 10);
        assert_eq!(preferences.rest_seconds(), 60);
    }

    #[test]
    fn construction_clamps_both_ranges() {
        assert_eq!(
            WorkoutPreferences::new(0, 0),
            WorkoutPreferences::new(TARGET_REPS_MIN.into(), REST_SECONDS_MIN)
        );
        assert_eq!(
            WorkoutPreferences::new(99, 999),
            WorkoutPreferences::new(TARGET_REPS_MAX.into(), REST_SECONDS_MAX)
        );
    }

    #[test]
    fn setters_clamp_both_ranges() {
        let preferences = WorkoutPreferences::default();
        assert_eq!(preferences.with_target_reps(1).target_reps(), 8);
        assert_eq!(preferences.with_target_reps(42).target_reps(), 12);
        assert_eq!(preferences.with_rest_seconds(10).rest_seconds(), 60);
        assert_eq!(preferences.with_rest_seconds(300).rest_seconds(), 90);
    }

    #[test]
    fn adjusting_stops_at_boundaries() {
        let mut preferences = WorkoutPreferences::default();

        for _ in 0..10 {
            preferences = preferences.adjust_target_reps(1);
        }
        assert_eq!(preferences.target_reps(), TARGET_REPS_MAX);

        for _ in 0..20 {
            preferences = preferences.adjust_target_reps(-1);
        }
        assert_eq!(preferences.target_reps(), TARGET_REPS_MIN);

        for _ in 0..20 {
            preferences = preferences.adjust_rest_seconds(REST_SECONDS_STEP as i16);
        }
        assert_eq!(preferences.rest_seconds(), REST_SECONDS_MAX);

        for _ in 0..20 {
            preferences = preferences.adjust_rest_seconds(-(REST_SECONDS_STEP as i16));
        }
        assert_eq!(preferences.rest_seconds(), REST_SECONDS_MIN);
    }

    #[test]
    fn extreme_adjustments_do_not_overflow() {
        let preferences = WorkoutPreferences::default();
        assert_eq!(preferences.adjust_target_reps(i16::MIN).target_reps(), 8);
        assert_eq!(preferences.adjust_target_reps(i16::MAX).target_reps(), 12);
        assert_eq!(preferences.adjust_rest_seconds(i16::MIN).rest_seconds(), 60);
        assert_eq!(preferences.adjust_rest_seconds(i16::MAX).rest_seconds(), 90);
    }
}

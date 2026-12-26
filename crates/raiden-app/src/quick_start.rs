//! Home quick-start parameters.
//!
//! The quick-start card is a small, pure value object: one exercise plus the
//! set/rep/rest trio shown on the home screen. Every setter clamps through the
//! exercise registry's safe range, the shared 1–5 set range and the shared
//! 60–90 second rest range with its 5-second step, so neither UI input nor a
//! restored preference can create an unsafe configuration. The estimated
//! duration reuses the deterministic `timing` model used by the acceptance
//! test; nothing here reads a clock or a render frame.

use raiden_domain::{REST_SECONDS_MAX, REST_SECONDS_MIN, REST_SECONDS_STEP};
use raiden_exercise::{ExerciseId, ExerciseSpec};
use raiden_store::TrainingSettings;

use crate::timing::{DEFAULT_REP_CYCLE_SECONDS, TimingBreakdown, session_estimate};

/// Smallest number of sets offered by the quick-start card.
pub const QUICK_START_SETS_MIN: u8 = 1;
/// Largest number of sets offered by the quick-start card.
pub const QUICK_START_SETS_MAX: u8 = 5;

/// One exercise plus its quick-start parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickStart {
    exercise: ExerciseId,
    sets: u8,
    target_reps: u8,
    rest_seconds: u16,
}

impl QuickStart {
    /// Builds a quick start, clamping every value into its supported range.
    pub fn new(exercise: ExerciseId, sets: u8, target_reps: u8, rest_seconds: u16) -> Self {
        Self {
            exercise,
            sets: sets.clamp(QUICK_START_SETS_MIN, QUICK_START_SETS_MAX),
            target_reps: exercise.spec().rep_range.clamp(target_reps),
            rest_seconds: clamp_rest_seconds(rest_seconds),
        }
    }

    /// Restores the persisted training defaults for the given exercise.
    pub fn from_training(exercise: ExerciseId, training: TrainingSettings) -> Self {
        Self::new(
            exercise,
            training.sets,
            training.target_reps,
            training.rest_seconds,
        )
    }

    /// Selected exercise.
    pub const fn exercise(self) -> ExerciseId {
        self.exercise
    }

    /// Registry metadata for the selected exercise.
    pub fn spec(self) -> &'static ExerciseSpec {
        self.exercise.spec()
    }

    /// Sets per session, always `1..=5`.
    pub const fn sets(self) -> u8 {
        self.sets
    }

    /// Target effective reps per set, always inside the exercise range.
    pub const fn target_reps(self) -> u8 {
        self.target_reps
    }

    /// Between-set rest in seconds, always `60..=90` in 5-second steps.
    pub const fn rest_seconds(self) -> u16 {
        self.rest_seconds
    }

    /// Whether the current build can actually assess this exercise. Every V1
    /// exercise has an analyzer after #41; local custom exercises run in the
    /// no-recognition companion mode, so they are always startable.
    pub fn can_start(self) -> bool {
        self.exercise.is_custom() || self.spec().has_analyzer
    }

    /// Selects another exercise, keeping the current numbers but clamping the
    /// target into that exercise's safe range.
    pub fn with_exercise(self, exercise: ExerciseId) -> Self {
        Self::new(
            exercise,
            self.sets,
            exercise.spec().rep_range.clamp(self.target_reps),
            self.rest_seconds,
        )
    }

    /// Moves the set count, clamping at 1 and 5.
    pub fn adjust_sets(self, delta: i16) -> Self {
        let next = (i32::from(self.sets) + i32::from(delta)).clamp(
            i32::from(QUICK_START_SETS_MIN),
            i32::from(QUICK_START_SETS_MAX),
        );
        Self::new(
            self.exercise,
            next as u8,
            self.target_reps,
            self.rest_seconds,
        )
    }

    /// Moves the target reps, clamping at the exercise's safe range.
    pub fn adjust_target_reps(self, delta: i16) -> Self {
        let range = self.spec().rep_range;
        let next = (i32::from(self.target_reps) + i32::from(delta))
            .clamp(i32::from(range.min), i32::from(range.max));
        Self::new(self.exercise, self.sets, next as u8, self.rest_seconds)
    }

    /// Moves the rest interval by `delta` and snaps it to the 5-second grid.
    pub fn adjust_rest_seconds(self, delta: i16) -> Self {
        let next = i32::from(self.rest_seconds) + i32::from(delta);
        Self::new(
            self.exercise,
            self.sets,
            self.target_reps,
            snap_rest_seconds(next),
        )
    }

    /// Deterministic duration estimate for the current parameters.
    pub fn estimated_duration(self) -> TimingBreakdown {
        session_estimate(
            DEFAULT_REP_CYCLE_SECONDS,
            self.sets,
            self.target_reps,
            self.rest_seconds,
        )
    }

    /// Home-screen estimate label, e.g. `预估总时长 5:32`.
    pub fn duration_label(self) -> String {
        format!("预估总时长 {}", self.estimated_duration().clock_label())
    }

    /// Equipment / stance line shown under the exercise name.
    pub fn exercise_meta_label(self) -> String {
        if self.exercise.is_custom() {
            return "本地自定义动作 · 无识别伴练模式".to_string();
        }
        let spec = self.spec();
        format!(
            "{} · {} · 推荐机位 {}",
            spec.muscle_group_zh,
            spec.equipment.label_zh(),
            spec.camera_position.label_zh()
        )
    }

    /// Why starting is unavailable, or `None` when it is available.
    pub fn start_block_reason(self) -> Option<&'static str> {
        if self.can_start() {
            None
        } else {
            Some("这个动作的跟练分析器还在准备中，稍后版本会开放。")
        }
    }
}

fn clamp_rest_seconds(rest_seconds: u16) -> u16 {
    snap_rest_seconds(i32::from(rest_seconds))
}

fn snap_rest_seconds(value: i32) -> u16 {
    let step = i32::from(REST_SECONDS_STEP);
    let clamped = value.clamp(i32::from(REST_SECONDS_MIN), i32::from(REST_SECONDS_MAX));
    // Nearest grid point, so a restored odd value (for example 63) still
    // renders a step the buttons can move from.
    let snapped = ((clamped + step / 2) / step) * step;
    snapped.clamp(i32::from(REST_SECONDS_MIN), i32::from(REST_SECONDS_MAX)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_exercise::ExerciseId;

    fn quick(exercise: ExerciseId) -> QuickStart {
        QuickStart::from_training(exercise, TrainingSettings::default())
    }

    fn rest_step() -> i16 {
        i16::try_from(REST_SECONDS_STEP).expect("rest step fits in i16")
    }

    #[test]
    fn sets_are_clamped_to_the_quick_start_range() {
        let start = quick(ExerciseId::GobletSquat);
        assert_eq!(start.adjust_sets(i16::MIN).sets(), 1);
        assert_eq!(start.adjust_sets(i16::MAX).sets(), 5);
        assert_eq!(
            QuickStart::new(ExerciseId::GobletSquat, 0, 10, 60).sets(),
            1
        );
        assert_eq!(
            QuickStart::new(ExerciseId::GobletSquat, 99, 10, 60).sets(),
            5
        );
    }

    #[test]
    fn target_reps_are_clamped_to_each_exercises_safe_range() {
        let goblet = QuickStart::new(ExerciseId::GobletSquat, 3, 0, 60);
        assert_eq!(goblet.target_reps(), 8);
        let goblet = QuickStart::new(ExerciseId::GobletSquat, 3, 99, 60);
        assert_eq!(goblet.target_reps(), 12);

        let lunge = QuickStart::new(ExerciseId::ReverseLunge, 3, 99, 60);
        assert_eq!(lunge.target_reps(), 12);

        let curl = quick(ExerciseId::BicepsCurl).adjust_target_reps(99);
        assert_eq!(curl.target_reps(), 15);
        let curl = quick(ExerciseId::BicepsCurl).adjust_target_reps(i16::MIN);
        assert_eq!(curl.target_reps(), 8);

        let raise = quick(ExerciseId::LateralRaise).adjust_target_reps(i16::MIN);
        assert_eq!(raise.target_reps(), 10);
        let raise = quick(ExerciseId::LateralRaise).adjust_target_reps(99);
        assert_eq!(raise.target_reps(), 15);
    }

    #[test]
    fn switching_exercises_reclamps_the_target_without_losing_the_other_values() {
        let start = QuickStart::new(ExerciseId::BicepsCurl, 4, 15, 75)
            .with_exercise(ExerciseId::LateralRaise);
        assert_eq!(start.exercise(), ExerciseId::LateralRaise);
        assert_eq!(start.sets(), 4);
        assert_eq!(start.target_reps(), 15);
        assert_eq!(start.rest_seconds(), 75);
    }

    #[test]
    fn rest_moves_in_five_second_steps_and_clamps_at_both_ends() {
        let start = quick(ExerciseId::GobletSquat);
        assert_eq!(start.rest_seconds(), 60);
        assert_eq!(start.adjust_rest_seconds(rest_step()).rest_seconds(), 65);
        assert_eq!(
            start.adjust_rest_seconds(rest_step() * 20).rest_seconds(),
            90
        );
        assert_eq!(
            start
                .adjust_rest_seconds(-(rest_step() * 20))
                .rest_seconds(),
            60
        );
        assert_eq!(
            QuickStart::new(ExerciseId::GobletSquat, 3, 10, 63).rest_seconds(),
            65,
            "odd persisted values snap to the visible step grid"
        );
    }

    #[test]
    fn the_estimate_moves_with_every_parameter() {
        let base = QuickStart::new(ExerciseId::GobletSquat, 3, 10, 60);
        let more_sets = base.adjust_sets(1);
        let more_reps = base.adjust_target_reps(1);
        let more_rest = base.adjust_rest_seconds(rest_step());

        assert!(more_sets.estimated_duration().total() > base.estimated_duration().total());
        assert!(more_reps.estimated_duration().total() > base.estimated_duration().total());
        assert!(more_rest.estimated_duration().total() > base.estimated_duration().total());
        assert_eq!(
            base.estimated_duration(),
            crate::timing::default_session_estimate(DEFAULT_REP_CYCLE_SECONDS)
        );
        assert_eq!(base.duration_label(), "预估总时长 5:32");
    }

    #[test]
    fn only_exercises_with_an_analyzer_are_startable() {
        assert!(quick(ExerciseId::GobletSquat).can_start());
        assert!(quick(ExerciseId::BicepsCurl).can_start());
        assert!(quick(ExerciseId::BicepsCurl).start_block_reason().is_none());
        assert!(quick(ExerciseId::StandingPress).can_start());
        assert!(
            quick(ExerciseId::StandingPress)
                .start_block_reason()
                .is_none()
        );
        assert!(quick(ExerciseId::ReverseLunge).can_start());
        assert!(
            quick(ExerciseId::ReverseLunge)
                .start_block_reason()
                .is_none()
        );
        {
            let exercise = ExerciseId::LateralRaise;
            let start = quick(exercise);
            assert!(start.can_start(), "#41 delivers the raise analyzer");
            assert!(start.start_block_reason().is_none());
            assert_eq!(start.target_reps(), 10, "clamped into the 10–15 range");
        }
        assert!(
            quick(ExerciseId::GobletSquat)
                .start_block_reason()
                .is_none()
        );
    }

    #[test]
    fn custom_exercise_quick_start_is_trainable_in_companion_mode() {
        let id = ExerciseId::custom("demo_move").expect("custom id");
        let start = QuickStart::new(id, 3, 15, 60);
        assert_eq!(start.exercise(), id);
        assert_eq!(start.target_reps(), 15);
        assert!(start.can_start());
        assert!(start.start_block_reason().is_none());
        assert!(start.exercise_meta_label().contains("无识别伴练"));
        assert!(start.exercise_meta_label().contains("自定义"));
    }

    #[test]
    fn visible_copy_avoids_absolute_and_medical_wording() {
        let banned = ["标准", "错误", "不达标", "诊断", "治疗", "处方"];
        let goblet = quick(ExerciseId::GobletSquat);
        let mut texts = vec![goblet.duration_label(), goblet.exercise_meta_label()];
        for exercise in ExerciseId::ALL {
            let start = quick(exercise);
            texts.push(start.duration_label());
            texts.push(start.exercise_meta_label());
            if let Some(reason) = start.start_block_reason() {
                texts.push(reason.to_string());
            }
        }
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains banned word {word}");
            }
        }
    }
}

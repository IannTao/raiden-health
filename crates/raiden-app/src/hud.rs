//! Pure model for the far-reading live-workout HUD (#27).
//!
//! The screen used to format the rep counter, the set header and the progress
//! bars inline, which made "does the big number match the flow?" a pixel
//! question. This module turns the `WorkoutState` accessors into one plain
//! value that both the layout and the unit tests read, so the large HUD can be
//! asserted against the flow without opening a window:
//!
//! ```text
//! raiden-flow ──► WorkoutState ──► WorkoutHud ──► sync_live (render only)
//! ```
//!
//! It never decides anything: reps, targets, set indices and completion all
//! come from the flow through `WorkoutState`.

use crate::workout::WorkoutState;

/// One frame's worth of HUD values.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkoutHud {
    /// Effective reps in the current set.
    pub reps: u8,
    /// Target effective reps for this set.
    pub target_reps: u8,
    /// `"3 / 10"` — the super-sized rep counter.
    pub rep_label: String,
    /// Rep progress in `0.0..=1.0` (0 when the target is unknown).
    pub rep_progress: f32,
    /// 1-based set index shown while training / resting.
    pub current_set: u8,
    /// Total sets in this session.
    pub total_sets: u8,
    /// Finished sets.
    pub completed_sets: u8,
    /// `"第 2 / 3 组"`.
    pub set_label: String,
    /// `"已完成 1 / 3 组"`.
    pub group_label: String,
    /// Group progress in `0.0..=1.0`.
    pub group_progress: f32,
}

impl WorkoutHud {
    /// Reads the current values from the shared workout state.
    pub fn new(state: &WorkoutState) -> Self {
        let reps = state.reps();
        let target_reps = state.target_reps();
        let current_set = state.current_set();
        let total_sets = state.total_sets();
        let completed_sets = state.completed_sets();
        Self {
            reps,
            target_reps,
            rep_label: format!("{reps} / {target_reps}"),
            rep_progress: ratio(reps, target_reps),
            current_set,
            total_sets,
            completed_sets,
            set_label: format!("第 {current_set} / {total_sets} 组"),
            group_label: format!("已完成 {completed_sets} / {total_sets} 组"),
            group_progress: ratio(completed_sets, total_sets),
        }
    }
}

fn ratio(done: u8, total: u8) -> f32 {
    if total == 0 {
        0.0
    } else {
        (f32::from(done) / f32::from(total)).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_exercise::ExerciseId;

    fn new_session() -> WorkoutState {
        let mut state = WorkoutState::default();
        state.begin_session(10, 60);
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        state
    }

    #[test]
    fn the_hud_values_track_the_flow_from_the_first_set_to_the_last() {
        let mut state = new_session();
        let hud = WorkoutHud::new(&state);
        assert_eq!(hud.reps, state.reps());
        assert_eq!(hud.target_reps, state.target_reps());
        assert_eq!(hud.rep_label, "0 / 10");
        assert_eq!(hud.rep_progress, 0.0);
        assert_eq!(hud.set_label, "第 1 / 3 组");
        assert_eq!(hud.group_label, "已完成 0 / 3 组");
        assert_eq!(hud.group_progress, 0.0);

        state.end_set().expect("the first set ends");
        let hud = WorkoutHud::new(&state);
        assert_eq!(state.completed_sets(), 1);
        assert!(state.is_resting());
        assert_eq!(hud.current_set, 1, "rest shows the set that just finished");
        assert_eq!(hud.group_label, "已完成 1 / 3 组");
        assert!((hud.group_progress - 1.0 / 3.0).abs() < f32::EPSILON);

        state.skip_rest();
        state.mark_station_ready();
        state.start_set();
        let hud = WorkoutHud::new(&state);
        assert_eq!(hud.set_label, "第 2 / 3 组");
        assert_eq!(hud.reps, 0);
        assert_eq!(hud.group_label, "已完成 1 / 3 组");
        assert_eq!(state.exercise_id(), ExerciseId::GobletSquat);
    }

    #[test]
    fn the_last_set_fills_both_bars() {
        let mut state = new_session();
        for set in 1..=3 {
            state.end_set().expect("set ends");
            if set < 3 {
                state.skip_rest();
                state.mark_station_ready();
                state.start_set();
            }
        }
        let hud = WorkoutHud::new(&state);
        assert_eq!(hud.completed_sets, 3);
        assert_eq!(hud.group_label, "已完成 3 / 3 组");
        assert_eq!(hud.group_progress, 1.0);
        assert!(state.is_awaiting_save());
    }

    #[test]
    fn a_zero_target_never_divides_by_zero() {
        let state = WorkoutState::default();
        let hud = WorkoutHud::new(&state);
        assert_eq!(hud.rep_progress, 0.0);
        assert_eq!(hud.group_progress, 0.0);
    }
}

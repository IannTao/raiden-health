use bevy::prelude::*;

mod demonstration;
mod home;
mod safety_gate;
mod station_check;
mod workout_preview;

/// Top-level UI screens. The workout session state machine (sets, rests,
/// reps) will be added inside `Screen::WorkoutPreview` in later milestones.
#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Screen {
    #[default]
    SafetyGate,
    Home,
    Demonstration,
    StationCheck,
    WorkoutPreview,
}

pub fn plugin(app: &mut App) {
    safety_gate::plugin(app);
    home::plugin(app);
    demonstration::plugin(app);
    station_check::plugin(app);
    workout_preview::plugin(app);
}

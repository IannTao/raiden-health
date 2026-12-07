use bevy::prelude::*;

mod demonstration;
mod home;
mod rest;
mod safety_gate;
mod station_check;
mod summary;
mod workout_preview;

/// Top-level UI screens. `WorkoutPreview` is the live three-set workout (rep
/// counter, live cue, pause state), `Rest` is the between-set countdown with
/// the finished set's three-part summary, and `Summary` is the end-of-session
/// page backed by the rolling local history.
#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Screen {
    #[default]
    SafetyGate,
    Home,
    Demonstration,
    StationCheck,
    WorkoutPreview,
    Rest,
    Summary,
}

pub fn plugin(app: &mut App) {
    safety_gate::plugin(app);
    home::plugin(app);
    demonstration::plugin(app);
    station_check::plugin(app);
    workout_preview::plugin(app);
    rest::plugin(app);
    summary::plugin(app);
}

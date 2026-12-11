use bevy::prelude::*;

mod demonstration;
mod exercise_detail;
mod history;
mod home;
mod plan;
mod rest;
mod safety_gate;
mod shell;
mod skeleton;
mod station_check;
mod summary;
mod workout_companion;
mod workout_preview;

/// Top-level UI screens. `Home`, `Plan`, `History` and `Settings` share the
/// persistent left navigation shell; `Demonstration`, `StationCheck`,
/// `WorkoutPreview`, `Rest` and `Summary` are the immersive workout flow and
/// deliberately have no shell.
#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Screen {
    #[default]
    SafetyGate,
    Home,
    /// Navigation skeleton for the workout-plan feature (#44).
    Plan,
    /// Navigation skeleton for the full history feature (#32/#33).
    History,
    /// Navigation skeleton for the settings feature (#34–#37 and #38).
    Settings,
    /// Full-page 3D exercise detail opened from the plan page's action list
    /// (#31). Immersive: the demonstration stage fills the page and the copy
    /// panel sits on the right, so the shell is hidden.
    ExerciseDetail,
    Demonstration,
    StationCheck,
    WorkoutPreview,
    Rest,
    Summary,
}

/// One of the four first-level entries in the persistent shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavSection {
    Home,
    Plan,
    History,
    Settings,
}

impl NavSection {
    pub const fn screen(self) -> Screen {
        match self {
            Self::Home => Screen::Home,
            Self::Plan => Screen::Plan,
            Self::History => Screen::History,
            Self::Settings => Screen::Settings,
        }
    }
}

impl Screen {
    /// Which rail entry is active, or `None` when the shell must be hidden.
    pub const fn nav_section(self) -> Option<NavSection> {
        match self {
            Self::Home => Some(NavSection::Home),
            Self::Plan => Some(NavSection::Plan),
            Self::History => Some(NavSection::History),
            Self::Settings => Some(NavSection::Settings),
            Self::SafetyGate
            | Self::ExerciseDetail
            | Self::Demonstration
            | Self::StationCheck
            | Self::WorkoutPreview
            | Self::Rest
            | Self::Summary => None,
        }
    }

    /// Whether this page renders the persistent left rail.
    pub const fn shows_shell(self) -> bool {
        self.nav_section().is_some()
    }

    /// Whether this page shows the shared 3D demonstration stage (camera,
    /// lighting, floor and animated character). Both pages reuse the same
    /// `avatar` systems; only their UI and clock behaviour differ.
    pub const fn shows_3d_stage(self) -> bool {
        matches!(self, Self::ExerciseDetail | Self::Demonstration)
    }
}

/// Run condition: the shared 3D stage systems are active.
pub fn in_3d_stage(state: Res<State<Screen>>) -> bool {
    state.get().shows_3d_stage()
}

pub fn plugin(app: &mut App) {
    safety_gate::plugin(app);
    home::plugin(app);
    plan::plugin(app);
    history::plugin(app);
    skeleton::plugin(app);
    demonstration::plugin(app);
    exercise_detail::plugin(app);
    station_check::plugin(app);
    workout_companion::plugin(app);
    workout_preview::plugin(app);
    rest::plugin(app);
    summary::plugin(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_first_level_entries_are_distinct_and_reachable() {
        let sections = [
            NavSection::Home,
            NavSection::Plan,
            NavSection::History,
            NavSection::Settings,
        ];
        for section in sections {
            assert_eq!(section.screen().nav_section(), Some(section));
        }
        assert_ne!(NavSection::Home.screen(), NavSection::Plan.screen());
        assert_ne!(NavSection::Plan.screen(), NavSection::History.screen());
        assert_ne!(NavSection::History.screen(), NavSection::Settings.screen());
    }

    #[test]
    fn the_shell_is_visible_on_navigation_pages_and_hidden_while_working_out() {
        for screen in [
            Screen::Home,
            Screen::Plan,
            Screen::History,
            Screen::Settings,
        ] {
            assert!(screen.shows_shell(), "{screen:?}");
        }
        for screen in [
            Screen::SafetyGate,
            Screen::ExerciseDetail,
            Screen::Demonstration,
            Screen::StationCheck,
            Screen::WorkoutPreview,
            Screen::Rest,
            Screen::Summary,
        ] {
            assert!(!screen.shows_shell(), "{screen:?}");
        }
    }

    #[test]
    fn only_the_two_3d_pages_share_the_demo_stage() {
        assert!(Screen::Demonstration.shows_3d_stage());
        assert!(Screen::ExerciseDetail.shows_3d_stage());
        for screen in [
            Screen::SafetyGate,
            Screen::Home,
            Screen::Plan,
            Screen::History,
            Screen::Settings,
            Screen::StationCheck,
            Screen::WorkoutPreview,
            Screen::Rest,
            Screen::Summary,
        ] {
            assert!(!screen.shows_3d_stage(), "{screen:?}");
        }
    }
}

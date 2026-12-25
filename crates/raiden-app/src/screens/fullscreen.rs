//! Opening-demonstration fullscreen state management (#84).
//!
//! Entering [`Screen::Demonstration`] records the window mode that was in use
//! before the visit and switches the primary window to a borderless fullscreen
//! on the current monitor. Leaving the page restores the recorded mode, even
//! when the user skipped, went back home, or closed the workout flow.
//!
//! The decision logic is a plain state machine with no Bevy system or window
//! dependency, so every transition is testable without opening a window. The
//! Bevy systems below only apply the machine's target mode to the primary
//! window. Automated smoke tests can set `RAIDEN_NO_FULLSCREEN=1` (or run an
//! invisible window) to keep the OS-level window untouched.

use bevy::prelude::*;
use bevy::window::{MonitorSelection, PrimaryWindow, WindowMode};

use crate::avatar::{DemoEntrySet, DemoProgramState};
use crate::screens::Screen;
use crate::session::AppSession;

/// Environment variable that opts out of OS-level fullscreen switching.
pub const ENV_NO_FULLSCREEN: &str = "RAIDEN_NO_FULLSCREEN";

/// Borderless fullscreen target used while the demonstration page is open.
pub fn demo_fullscreen_target() -> WindowMode {
    WindowMode::BorderlessFullscreen(MonitorSelection::Current)
}

/// Whether a window mode fills the monitor.
pub fn is_fullscreen_mode(mode: WindowMode) -> bool {
    matches!(
        mode,
        WindowMode::BorderlessFullscreen(_) | WindowMode::Fullscreen(_, _)
    )
}

/// Whether OS-level fullscreen switching is allowed in this process.
///
/// `RAIDEN_NO_FULLSCREEN` accepts the usual truthy spellings (`1`, `true`,
/// `yes`, `on`). An invisible window is also treated as a test/headless run
/// and never mutates the OS window mode.
pub fn os_fullscreen_allowed(env_value: Option<&str>, window_visible: bool) -> bool {
    if !window_visible {
        return false;
    }
    !env_value.is_some_and(|value| {
        let value = value.trim();
        value.eq_ignore_ascii_case("1")
            || value.eq_ignore_ascii_case("true")
            || value.eq_ignore_ascii_case("yes")
            || value.eq_ignore_ascii_case("on")
    })
}

/// Runtime opt-out decision captured once when the plugin starts.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DemoFullscreenPolicy {
    pub os_enabled: bool,
}

impl Default for DemoFullscreenPolicy {
    fn default() -> Self {
        Self {
            os_enabled: os_fullscreen_allowed(
                std::env::var(ENV_NO_FULLSCREEN).ok().as_deref(),
                true,
            ),
        }
    }
}

impl DemoFullscreenPolicy {
    /// Whether this window may be switched at the OS level.
    pub const fn allows(&self, window_visible: bool) -> bool {
        self.os_enabled && window_visible
    }
}

/// Pure state machine for the demonstration page's window mode.
///
/// `previous` is only captured on an inactive -> active transition. Calling
/// [`Self::enter`] again while active is idempotent, so a re-entry or an
/// already-fullscreen window can never overwrite the mode to restore later.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DemoFullscreenState {
    active: bool,
    previous: Option<WindowMode>,
    target: Option<WindowMode>,
}

impl DemoFullscreenState {
    /// Whether the demonstration page currently owns the window mode.
    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// The window mode recorded right before the demonstration opened.
    pub const fn previous_mode(&self) -> Option<WindowMode> {
        self.previous
    }

    /// The window mode the demonstration wants right now.
    pub const fn target_mode(&self) -> Option<WindowMode> {
        self.target
    }

    /// Whether the demonstration is currently in a fullscreen mode.
    pub fn is_fullscreen(&self) -> bool {
        self.active && self.target.is_some_and(is_fullscreen_mode)
    }

    /// Records `current` as the mode to restore and switches to fullscreen.
    ///
    /// Returns the target mode. Repeating the call while active returns the
    /// existing target without changing the recorded previous mode.
    pub fn enter(&mut self, current: WindowMode) -> WindowMode {
        if self.active {
            return self.target.unwrap_or_else(demo_fullscreen_target);
        }
        let target = demo_fullscreen_target();
        self.active = true;
        self.previous = Some(current);
        self.target = Some(target);
        target
    }

    /// Toggles fullscreen/windowed while the demonstration is active.
    ///
    /// Returns the new target, or `None` when the demonstration is inactive.
    pub fn toggle(&mut self) -> Option<WindowMode> {
        if !self.active {
            return None;
        }
        let next = if self.is_fullscreen() {
            WindowMode::Windowed
        } else {
            demo_fullscreen_target()
        };
        self.target = Some(next);
        Some(next)
    }

    /// Leaves the demonstration and returns the mode to restore.
    ///
    /// Repeated calls after leaving return `None` (idempotent).
    pub fn exit(&mut self) -> Option<WindowMode> {
        if !self.active {
            return None;
        }
        self.active = false;
        self.target = None;
        self.previous.take()
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<DemoFullscreenState>()
        .init_resource::<DemoFullscreenPolicy>()
        .add_systems(
            OnEnter(Screen::Demonstration),
            enter_demo_fullscreen.after(DemoEntrySet),
        )
        .add_systems(OnExit(Screen::Demonstration), exit_demo_fullscreen)
        .add_systems(
            Update,
            (toggle_demo_fullscreen_with_f11, apply_demo_fullscreen_mode)
                .chain()
                .run_if(in_state(Screen::Demonstration)),
        );
}

fn enter_demo_fullscreen(
    session: Res<AppSession>,
    program: Res<DemoProgramState>,
    policy: Res<DemoFullscreenPolicy>,
    mut state: ResMut<DemoFullscreenState>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
) {
    // A blocked gate or an 自动跳过 strategy never shows the demonstration;
    // the setup system redirects immediately, so do not flash fullscreen.
    if !session.can_start_workout() || program.0.is_none() {
        return;
    }
    let Ok(mut window) = windows.single_mut() else {
        return;
    };
    if !policy.allows(window.visible) {
        return;
    }
    let previous = window.mode;
    let target = state.enter(previous);
    if window.mode != target {
        window.mode = target;
    }
    info!("开场示范：进入无边框全屏（原窗口模式：{previous:?}）");
}

fn exit_demo_fullscreen(
    mut state: ResMut<DemoFullscreenState>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
) {
    let previous = state.previous_mode();
    let Some(restore) = state.exit() else {
        return;
    };
    debug_assert_eq!(previous, Some(restore));
    let Ok(mut window) = windows.single_mut() else {
        return;
    };
    if window.mode != restore {
        window.mode = restore;
    }
    info!("离开开场示范：恢复原窗口模式（{restore:?}）");
}

fn toggle_demo_fullscreen_with_f11(
    keys: Res<ButtonInput<KeyCode>>,
    mut state: ResMut<DemoFullscreenState>,
) {
    if !keys.just_pressed(KeyCode::F11) {
        return;
    }
    if let Some(target) = state.toggle() {
        info!("开场示范：F11 切换窗口模式（{target:?}）");
    }
}

fn apply_demo_fullscreen_mode(
    policy: Res<DemoFullscreenPolicy>,
    state: Res<DemoFullscreenState>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
) {
    if !state.is_active() {
        return;
    }
    let Some(target) = state.target_mode() else {
        return;
    };
    let Ok(mut window) = windows.single_mut() else {
        return;
    };
    if !policy.allows(window.visible) {
        return;
    }
    if window.mode != target {
        window.mode = target;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fullscreen_current() -> WindowMode {
        WindowMode::BorderlessFullscreen(MonitorSelection::Current)
    }

    #[test]
    fn entering_demo_records_the_previous_mode_and_goes_borderless_current() {
        let mut state = DemoFullscreenState::default();
        let target = state.enter(WindowMode::Windowed);

        assert_eq!(target, fullscreen_current());
        assert_eq!(state.target_mode(), Some(fullscreen_current()));
        assert_eq!(state.previous_mode(), Some(WindowMode::Windowed));
        assert!(state.is_active());
        assert!(state.is_fullscreen());
    }

    #[test]
    fn entering_from_another_fullscreen_mode_restores_that_exact_mode() {
        let original = WindowMode::BorderlessFullscreen(MonitorSelection::Primary);
        let mut state = DemoFullscreenState::default();
        let target = state.enter(original);

        assert_eq!(target, fullscreen_current());
        assert_eq!(state.previous_mode(), Some(original));
        assert_eq!(state.exit(), Some(original));
        assert!(!state.is_active());
        assert!(!state.is_fullscreen());
    }

    #[test]
    fn repeated_entries_are_idempotent_and_keep_the_original_mode() {
        let mut state = DemoFullscreenState::default();
        assert_eq!(state.enter(WindowMode::Windowed), fullscreen_current());
        // A second entry after already being fullscreen must neither replace
        // the saved previous mode with fullscreen nor change the target.
        assert_eq!(state.enter(fullscreen_current()), fullscreen_current());
        assert_eq!(state.previous_mode(), Some(WindowMode::Windowed));
        assert_eq!(state.exit(), Some(WindowMode::Windowed));
    }

    #[test]
    fn entering_when_already_borderless_current_is_a_no_op_and_restores_it() {
        let mut state = DemoFullscreenState::default();
        let target = state.enter(fullscreen_current());
        assert_eq!(target, fullscreen_current());
        assert_eq!(state.previous_mode(), Some(fullscreen_current()));
        assert_eq!(state.exit(), Some(fullscreen_current()));
    }

    #[test]
    fn toggle_switches_between_windowed_and_fullscreen_and_keeps_the_saved_mode() {
        let mut state = DemoFullscreenState::default();
        state.enter(WindowMode::Windowed);

        assert_eq!(state.toggle(), Some(WindowMode::Windowed));
        assert!(!state.is_fullscreen());
        assert_eq!(state.target_mode(), Some(WindowMode::Windowed));
        assert_eq!(state.previous_mode(), Some(WindowMode::Windowed));

        assert_eq!(state.toggle(), Some(fullscreen_current()));
        assert!(state.is_fullscreen());
        assert_eq!(state.exit(), Some(WindowMode::Windowed));
    }

    #[test]
    fn toggling_outside_the_demo_is_ignored() {
        let mut state = DemoFullscreenState::default();
        assert_eq!(state.toggle(), None);
        assert!(!state.is_active());
    }

    #[test]
    fn exiting_restores_the_pre_demo_mode_and_is_idempotent() {
        let mut state = DemoFullscreenState::default();
        state.enter(WindowMode::Windowed);
        state.toggle();
        assert_eq!(state.exit(), Some(WindowMode::Windowed));
        assert_eq!(state.exit(), None);
        assert_eq!(state.target_mode(), None);

        // A fresh visit records whatever mode is current now.
        let original = WindowMode::BorderlessFullscreen(MonitorSelection::Primary);
        assert_eq!(state.enter(original), fullscreen_current());
        assert_eq!(state.exit(), Some(original));
    }

    #[test]
    fn f11_toggles_the_demonstration_window_mode() {
        let mut app = App::new();
        app.insert_resource(ButtonInput::<KeyCode>::default())
            .insert_resource(DemoFullscreenState::default())
            .add_systems(Update, toggle_demo_fullscreen_with_f11);
        let mut initial = DemoFullscreenState::default();
        initial.enter(WindowMode::Windowed);
        app.world_mut().insert_resource(initial);

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::F11);
        app.update();
        assert_eq!(
            app.world().resource::<DemoFullscreenState>().target_mode(),
            Some(WindowMode::Windowed),
            "F11 leaves fullscreen for windowed mode"
        );

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::F11);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::F11);
        app.update();
        assert_eq!(
            app.world().resource::<DemoFullscreenState>().target_mode(),
            Some(fullscreen_current()),
            "F11 returns to borderless fullscreen on the current monitor"
        );
    }

    #[test]
    fn no_fullscreen_env_or_invisible_window_skips_os_fullscreen() {
        assert!(os_fullscreen_allowed(None, true));
        assert!(os_fullscreen_allowed(Some("0"), true));
        assert!(os_fullscreen_allowed(Some("false"), true));
        assert!(os_fullscreen_allowed(Some(""), true));
        for disabled in ["1", "true", "TRUE", "yes", "on", " 1 "] {
            assert!(
                !os_fullscreen_allowed(Some(disabled), true),
                "{disabled:?} must disable OS fullscreen"
            );
        }
        assert!(!os_fullscreen_allowed(None, false));

        let policy = DemoFullscreenPolicy { os_enabled: false };
        assert!(!policy.allows(true));
        let policy = DemoFullscreenPolicy { os_enabled: true };
        assert!(policy.allows(true));
        assert!(!policy.allows(false));
    }
}

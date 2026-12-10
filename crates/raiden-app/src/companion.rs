//! 3D rhythm companion window state and its performance guard (#27).
//!
//! Everything in this module is pure. The caller injects frame time from Bevy
//! [`Time`](bevy::time::Time) and the measured render / inference rates; no
//! system clock or wall time is read, so the guard and the tempo clock can be
//! driven with synthetic frame sequences in `cargo test`.
//!
//! Rules (acceptance #27):
//!
//! - the window is on by default and its default comes from
//!   `session.json` (`training.companion_window`); the runtime toggle is
//!   ephemeral and owned by the settings centre (#34) for persistence;
//! - it plays one full cycle per the exercise's suggested tempo, so the
//!   timeline is the metadata, not the user's clock;
//! - three continuous seconds below **30 render FPS** or **15 inference FPS**
//!   close it once, with one notice; it never reopens by itself and the guard
//!   never fires a second time in the same session;
//! - a manual close never shows the performance notice;
//! - nothing here touches `raiden-flow`: reps, sets, rest and the record keep
//!   working with the window closed.

use std::time::Duration;

use bevy::prelude::Resource;

/// Rendering floor: below this the companion gives way.
pub const RENDER_FPS_FLOOR: f32 = 30.0;
/// Pose-inference floor: below this the companion gives way.
pub const INFERENCE_FPS_FLOOR: f32 = 15.0;
/// How long the floor must be missed *continuously* before it closes.
pub const LOW_FPS_GRACE: Duration = Duration::from_secs(3);

/// Start-up grace before the guard starts judging: the first frames of a new
/// set compile the 3D pipeline and load the avatar scene, which is a burst of
/// work, not a sustained low frame rate. The window stays visible during it.
pub const GUARD_WARMUP: Duration = Duration::from_secs(3);

/// One-time message shown when the guard closes the window.
pub const COMPANION_CLOSED_NOTICE: &str =
    "为优先保证计数与流畅度，伴练小窗已自动关闭，本次训练不会自动重开；需要时仍可手动打开。";

/// Why the window is currently closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanionClose {
    /// The user pressed the toggle.
    User,
    /// The performance guard gave it up to protect counting.
    Performance,
}

/// Tempo clock: one full cycle equals one suggested repetition.
///
/// `tick` is fed the Bevy `Time` delta; the elapsed value wraps implicitly
/// through [`Self::phase`] / [`Self::phase_seconds`], so the 3D rig can drive
/// any number of cycles from the same monotonic value.
#[derive(Debug, Clone, PartialEq)]
pub struct TempoClock {
    cycle_seconds: f32,
    elapsed: f32,
}

impl TempoClock {
    /// A clock for one repetition every `tempo_seconds` seconds.
    pub fn new(tempo_seconds: u8) -> Self {
        Self {
            cycle_seconds: f32::from(tempo_seconds.max(1)),
            elapsed: 0.0,
        }
    }

    /// Advances the clock. Negative or zero deltas are ignored.
    pub fn tick(&mut self, delta: Duration) {
        self.elapsed += delta.as_secs_f32().max(0.0);
    }

    /// Restarts at the top of a repetition.
    pub fn reset(&mut self) {
        self.elapsed = 0.0;
    }

    /// Seconds per repetition.
    pub fn cycle_seconds(&self) -> f32 {
        self.cycle_seconds
    }

    /// Position inside the current repetition, in `0.0..cycle_seconds`.
    pub fn phase_seconds(&self) -> f32 {
        self.elapsed % self.cycle_seconds
    }

    /// Completed repetitions on the companion timeline.
    pub fn beats(&self) -> u32 {
        let beats = (self.elapsed / self.cycle_seconds).floor();
        if beats.is_finite() && beats >= 0.0 {
            beats as u32
        } else {
            0
        }
    }
}

/// Closes the window at most once when the machine cannot keep up.
#[derive(Debug, Clone, Default)]
pub struct PerformanceGuard {
    low_for: f32,
    triggered: bool,
}

impl PerformanceGuard {
    /// Feeds one frame. Returns `true` exactly once, when three continuous
    /// seconds were below either floor.
    ///
    /// `inference_fps` is `None` while the pose pipeline is not analysing
    /// (camera stopped, model loading, or the no-camera fallback); an unknown
    /// inference rate must never masquerade as `0 FPS` and close the window.
    pub fn observe(
        &mut self,
        delta: Duration,
        render_fps: f32,
        inference_fps: Option<f32>,
    ) -> bool {
        if self.triggered {
            return false;
        }
        let low = render_fps < RENDER_FPS_FLOOR
            || inference_fps.is_some_and(|fps| fps < INFERENCE_FPS_FLOOR);
        if !low {
            self.low_for = 0.0;
            return false;
        }
        self.low_for += delta.as_secs_f32().max(0.0);
        if self.low_for >= LOW_FPS_GRACE.as_secs_f32() {
            self.triggered = true;
            return true;
        }
        false
    }

    /// Whether the guard already gave the window up in this session.
    #[cfg(test)]
    pub fn has_triggered(&self) -> bool {
        self.triggered
    }

    /// Drops the accumulated low period (the window was closed or hidden);
    /// the one-shot trigger is *not* cleared.
    pub fn reset_accumulator(&mut self) {
        self.low_for = 0.0;
    }
}

/// Whether the companion window is currently visible and which reason closed
/// it last.
#[derive(Debug, Clone)]
pub struct CompanionWindow {
    enabled: bool,
    close_reason: Option<CompanionClose>,
    notice: Option<&'static str>,
    notice_shown: bool,
    tempo: TempoClock,
}

impl CompanionWindow {
    /// A closed window; the workout screen replaces it through
    /// [`CompanionRuntime::begin_session`] before rendering.
    pub fn closed() -> Self {
        Self::new(false, 4)
    }

    /// Starts in the configured default state.
    pub fn new(default_enabled: bool, tempo_seconds: u8) -> Self {
        Self {
            enabled: default_enabled,
            close_reason: if default_enabled {
                None
            } else {
                Some(CompanionClose::User)
            },
            notice: None,
            notice_shown: false,
            tempo: TempoClock::new(tempo_seconds),
        }
    }

    /// Whether the 3D window should render.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Why the window is closed, if it is.
    pub fn close_reason(&self) -> Option<CompanionClose> {
        self.close_reason
    }

    /// The one-time performance notice, until the user re-opens the window.
    pub fn notice(&self) -> Option<&'static str> {
        self.notice
    }

    /// Flips the window and returns the new state. Closing it by hand never
    /// produces the performance notice.
    pub fn toggle(&mut self) -> bool {
        self.notice = None;
        if self.enabled {
            self.enabled = false;
            self.close_reason = Some(CompanionClose::User);
        } else {
            self.enabled = true;
            self.close_reason = None;
            self.tempo.reset();
        }
        self.enabled
    }

    /// The guard gave the window up. Returns `true` when this is the one
    /// notice for the session.
    pub fn close_for_performance(&mut self) -> bool {
        self.enabled = false;
        self.close_reason = Some(CompanionClose::Performance);
        if self.notice_shown {
            return false;
        }
        self.notice_shown = true;
        self.notice = Some(COMPANION_CLOSED_NOTICE);
        true
    }

    /// Advances the tempo while the window is visible.
    pub fn tick_tempo(&mut self, delta: Duration) {
        if self.enabled {
            self.tempo.tick(delta);
        }
    }

    /// The tempo clock.
    pub fn tempo(&self) -> &TempoClock {
        &self.tempo
    }
}

impl Default for CompanionWindow {
    fn default() -> Self {
        Self::closed()
    }
}

/// Bevy resource combining the window state, the guard and the session the
/// state belongs to.
///
/// The workout screen is re-entered for every set, so `begin_session` only
/// resets when the flow reports a new session serial. A guard close in set 1
/// therefore survives the station check and the next set instead of popping
/// the window back up.
#[derive(Resource, Debug, Default)]
pub struct CompanionRuntime {
    window: CompanionWindow,
    guard: PerformanceGuard,
    session_serial: Option<u64>,
    /// Seconds left before the guard starts judging this session/visibility.
    warmup: f32,
}

impl CompanionRuntime {
    /// Creates the window state for a new training session; a no-op for a set
    /// of the session that is already active.
    pub fn begin_session(&mut self, serial: u64, default_enabled: bool, tempo_seconds: u8) {
        if self.session_serial == Some(serial) {
            return;
        }
        self.session_serial = Some(serial);
        self.window = CompanionWindow::new(default_enabled, tempo_seconds);
        self.guard = PerformanceGuard::default();
        self.warmup = GUARD_WARMUP.as_secs_f32();
    }

    /// The current window state.
    pub fn window(&self) -> &CompanionWindow {
        &self.window
    }

    /// The performance guard (read-only view for tests and logs).
    #[cfg(test)]
    pub fn guard(&self) -> &PerformanceGuard {
        &self.guard
    }

    /// Manual toggle from the workout screen.
    pub fn toggle(&mut self) -> bool {
        let enabled = self.window.toggle();
        self.guard.reset_accumulator();
        if enabled {
            // A manual re-open also gets the start-up grace.
            self.warmup = GUARD_WARMUP.as_secs_f32();
        }
        enabled
    }

    /// Feeds one frame's performance sample. Returns `true` when this frame
    /// just auto-closed the window.
    pub fn observe_performance(
        &mut self,
        delta: Duration,
        render_fps: f32,
        inference_fps: Option<f32>,
    ) -> bool {
        if !self.window.enabled() {
            self.guard.reset_accumulator();
            return false;
        }
        if self.warmup > 0.0 {
            self.warmup = (self.warmup - delta.as_secs_f32().max(0.0)).max(0.0);
            self.guard.reset_accumulator();
            return false;
        }
        if self.guard.observe(delta, render_fps, inference_fps) {
            self.window.close_for_performance();
            return true;
        }
        false
    }

    /// Drops the current low-performance streak (pause, closed window or
    /// leaving the screen). The one-shot trigger stays latched.
    pub fn reset_guard_accumulator(&mut self) {
        self.guard.reset_accumulator();
    }

    /// Advances the companion tempo (Bevy frame time injected by the caller).
    pub fn tick_tempo(&mut self, delta: Duration) {
        self.window.tick_tempo(delta);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quick_start::QuickStart;
    use crate::workout::WorkoutState;
    use raiden_exercise::ExerciseId;

    fn seconds(seconds: u32) -> Duration {
        Duration::from_secs(u64::from(seconds))
    }

    fn warm_up(runtime: &mut CompanionRuntime) {
        assert!(!runtime.observe_performance(GUARD_WARMUP, 60.0, Some(30.0)));
    }

    #[test]
    fn the_tempo_follows_the_suggested_seconds_per_repetition() {
        let mut clock = TempoClock::new(4);
        assert_eq!(clock.cycle_seconds(), 4.0);
        clock.tick(Duration::from_secs(1));
        assert!((clock.phase_seconds() - 1.0).abs() < f32::EPSILON);
        assert_eq!(clock.beats(), 0);
        clock.tick(Duration::from_secs(3));
        assert_eq!(clock.beats(), 1);
        assert!(clock.phase_seconds() < f32::EPSILON);
        clock.tick(Duration::from_secs(8));
        assert_eq!(clock.beats(), 3);
        clock.tick(Duration::from_secs(2));
        assert!((clock.phase_seconds() - 2.0).abs() < f32::EPSILON);
        assert_eq!(
            clock.cycle_seconds(),
            ExerciseId::GobletSquat.spec().tempo_seconds as f32
        );
    }

    #[test]
    fn three_continuous_seconds_below_the_render_floor_close_the_window_once() {
        let mut guard = PerformanceGuard::default();
        assert!(!guard.observe(seconds(1), 29.0, Some(15.0)));
        assert!(!guard.observe(seconds(1), 20.0, Some(30.0)));
        assert!(!guard.has_triggered());
        assert!(guard.observe(seconds(1), 12.0, Some(30.0)));
        assert!(guard.has_triggered());
        assert!(
            !guard.observe(seconds(10), 5.0, Some(5.0)),
            "the guard must fire at most once"
        );
    }

    #[test]
    fn a_recovery_before_three_seconds_resets_the_streak() {
        let mut guard = PerformanceGuard::default();
        assert!(!guard.observe(Duration::from_millis(1_500), 10.0, None));
        assert!(!guard.observe(Duration::from_millis(100), 60.0, None));
        assert!(!guard.observe(seconds(2), 10.0, None));
        assert!(
            !guard.has_triggered(),
            "the streak restarted after recovery"
        );
        assert!(guard.observe(seconds(1), 10.0, None));
        assert!(guard.has_triggered());
    }

    #[test]
    fn low_inference_fps_closes_the_window_even_when_rendering_is_fine() {
        let mut guard = PerformanceGuard::default();
        assert!(!guard.observe(seconds(2), 60.0, Some(14.0)));
        assert!(guard.observe(seconds(1), 60.0, Some(14.0)));
    }

    #[test]
    fn an_unknown_inference_rate_never_counts_as_zero() {
        let mut guard = PerformanceGuard::default();
        for _ in 0..10 {
            assert!(!guard.observe(seconds(1), 60.0, None));
        }
        assert!(!guard.has_triggered());
    }

    #[test]
    fn the_startup_stall_does_not_count_towards_the_guard() {
        // The first frames of a set compile the 3D pipeline and load the
        // avatar; a low rate there is a burst, not a sustained drop.
        let mut runtime = CompanionRuntime::default();
        runtime.begin_session(1, true, 4);
        assert!(!runtime.observe_performance(seconds(1), 5.0, Some(1.0)));
        assert!(!runtime.observe_performance(seconds(1), 5.0, Some(1.0)));
        assert!(!runtime.observe_performance(seconds(1), 5.0, Some(1.0)));
        assert!(
            runtime.window().enabled(),
            "the warm-up window ignores the start-up burst"
        );
        warm_up(&mut runtime);
        assert!(runtime.observe_performance(seconds(3), 10.0, None));
    }

    #[test]
    fn a_guard_close_shows_one_notice_and_never_reopens_by_itself() {
        let mut runtime = CompanionRuntime::default();
        runtime.begin_session(1, true, 4);
        assert!(runtime.window().enabled());
        warm_up(&mut runtime);
        assert!(!runtime.observe_performance(seconds(1), 20.0, None));
        assert!(!runtime.observe_performance(seconds(1), 20.0, None));
        assert!(runtime.observe_performance(seconds(1), 20.0, None));
        assert!(!runtime.observe_performance(seconds(1), 20.0, None));
        assert!(!runtime.window().enabled());
        assert_eq!(
            runtime.window().close_reason(),
            Some(CompanionClose::Performance)
        );
        assert_eq!(runtime.window().notice(), Some(COMPANION_CLOSED_NOTICE));

        // "恢复后不自动重开": plenty of good frames must not reopen it.
        for _ in 0..120 {
            assert!(!runtime.observe_performance(seconds(1), 144.0, Some(60.0)));
        }
        assert!(!runtime.window().enabled());

        // A second low streak in the same session must not fire again (and so
        // cannot produce a second notice) even after a manual re-open.
        assert!(runtime.toggle());
        assert!(runtime.window().enabled());
        assert_eq!(runtime.window().notice(), None);
        for _ in 0..120 {
            assert!(!runtime.observe_performance(seconds(1), 10.0, None));
        }
        assert!(
            runtime.window().enabled(),
            "the one-shot guard never closes the window a second time"
        );
        assert_eq!(runtime.window().notice(), None);
    }

    #[test]
    fn a_manual_close_never_shows_the_performance_notice() {
        let mut runtime = CompanionRuntime::default();
        runtime.begin_session(7, true, 4);
        assert!(!runtime.toggle());
        assert_eq!(runtime.window().close_reason(), Some(CompanionClose::User));
        assert_eq!(runtime.window().notice(), None);
        for _ in 0..120 {
            assert!(!runtime.observe_performance(seconds(1), 5.0, Some(1.0)));
        }
        assert!(!runtime.window().enabled());
        assert_eq!(runtime.window().notice(), None);
        assert!(!runtime.guard().has_triggered());
    }

    #[test]
    fn the_default_state_comes_from_the_configuration() {
        let mut off = CompanionRuntime::default();
        off.begin_session(1, false, 4);
        assert!(!off.window().enabled());

        let mut on = CompanionRuntime::default();
        on.begin_session(1, true, 4);
        assert!(on.window().enabled());
        on.tick_tempo(Duration::from_secs(4));
        assert_eq!(on.window().tempo().beats(), 1);
    }

    #[test]
    fn a_new_set_of_the_same_session_keeps_the_guard_state() {
        let mut runtime = CompanionRuntime::default();
        runtime.begin_session(3, true, 4);
        warm_up(&mut runtime);
        assert!(runtime.observe_performance(seconds(3), 10.0, None));
        // Workout screen re-entry for set 2 uses the same serial.
        runtime.begin_session(3, true, 4);
        assert!(!runtime.window().enabled());
        assert!(runtime.window().notice().is_some());
        // A brand new training session starts from the configured default.
        runtime.begin_session(4, true, 4);
        assert!(runtime.window().enabled());
        assert_eq!(runtime.window().notice(), None);
        assert!(!runtime.guard().has_triggered());
    }

    #[test]
    fn reps_sets_and_the_record_are_unaffected_by_a_closed_window() {
        // Companion closes itself before the first set, then the pure flow
        // runs a full three-set session: reps, sets and the record must be
        // exactly what a normal session produces.
        let mut runtime = CompanionRuntime::default();
        runtime.begin_session(1, true, 4);
        warm_up(&mut runtime);
        assert!(runtime.observe_performance(seconds(3), 10.0, None));
        assert!(!runtime.window().enabled());

        let mut state = WorkoutState::default();
        state.begin_quick_start_with(QuickStart::new(ExerciseId::GobletSquat, 3, 10, 60), false);
        state.finish_demonstration();
        state.mark_station_ready();
        state.start_set();
        for set in 1..=3 {
            let summary = state.end_set().expect("every set ends");
            assert_eq!(summary.exercise_id, ExerciseId::GobletSquat);
            if set < 3 {
                assert!(state.is_resting());
                state.skip_rest();
                state.mark_station_ready();
                state.start_set();
            }
        }
        assert!(state.is_awaiting_save());
        let record = state.training_record(1, 10, 20).expect("record");
        assert_eq!(record.sets_label(), "3/3 组");
        assert_eq!(record.sets().len(), 3);
    }
}

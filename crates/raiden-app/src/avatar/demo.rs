//! Demonstration programme resolution, clock and playback controls.
//!
//! Kept free of Bevy types so the "which demonstration plays (and how long)"
//! rule and the pause / slow-motion timeline can be unit-tested without
//! opening a window.
//!
//! The strategy comes from [`raiden_exercise::DemoMode`], persisted in
//! `session.json` (`training.demo_mode`, see the settings centre issue #34 for
//! the UI). This module only reads it:
//!
//! - [`DemoMode::Full`] → 36-second demonstration with the seven-line script;
//! - [`DemoMode::Brief`] → 12-second core demonstration with two lines;
//! - [`DemoMode::Skip`] → no programme at all; the caller routes straight to
//!   the station check.
//!
//! "完整重看" always plays [`DemoProgram::full_review`], whatever the stored
//! strategy is, and never writes the strategy back.

use raiden_exercise::{DemoMode, ExerciseId};
use raiden_voice::{
    BICEPS_CURL_BRIEF_NARRATION, BICEPS_CURL_FULL_NARRATION, BRIEF_DEMO_DURATION_SECONDS,
    BRIEF_NARRATION, DEMO_DURATION_SECONDS, FULL_NARRATION, LATERAL_RAISE_BRIEF_NARRATION,
    LATERAL_RAISE_FULL_NARRATION, NarrationLine, REVERSE_LUNGE_BRIEF_NARRATION,
    REVERSE_LUNGE_FULL_NARRATION, STANDING_PRESS_BRIEF_NARRATION, STANDING_PRESS_FULL_NARRATION,
};

/// Length of one procedural squat repetition.
pub const SQUAT_CYCLE_SECONDS: f32 = 4.0;

/// Length of one procedural biceps-curl repetition; matches
/// [`raiden_exercise::ExerciseSpec::tempo_seconds`].
pub const BICEPS_CURL_CYCLE_SECONDS: f32 = 3.0;

/// Length of one procedural standing-press repetition; matches
/// [`raiden_exercise::ExerciseSpec::tempo_seconds`].
pub const STANDING_PRESS_CYCLE_SECONDS: f32 = 3.0;

/// Length of one procedural reverse-lunge repetition (one leg per cycle);
/// matches [`raiden_exercise::ExerciseSpec::tempo_seconds`].
pub const REVERSE_LUNGE_CYCLE_SECONDS: f32 = 4.0;

/// Length of one procedural lateral-raise repetition; matches
/// [`raiden_exercise::ExerciseSpec::tempo_seconds`].
pub const LATERAL_RAISE_CYCLE_SECONDS: f32 = 3.0;

/// Generic opening lines for a locally imported custom action, kept in the
/// same 36-second / 12-second rhythm as the built-in scripts. The clip itself
/// loops inside the demonstration, so a custom action's own metadata tips are
/// shown on the 3D detail page while these lines guide the 0.75x review.
const CUSTOM_FULL_NARRATION: &[NarrationLine] = &[
    NarrationLine {
        at_seconds: 0.8,
        text: "先跟着 3D 示范熟悉这个自定义动作的整体节奏。",
    },
    NarrationLine {
        at_seconds: 8.8,
        text: "留意示范里的身体姿态，把动作做稳、做充分。",
    },
    NarrationLine {
        at_seconds: 16.8,
        text: "可以随时暂停，也可以切到 0.75x 慢放细看。",
    },
    NarrationLine {
        at_seconds: 24.8,
        text: "准备好后跳过示范，就会开始本次无识别伴练。",
    },
];

const CUSTOM_BRIEF_NARRATION: &[NarrationLine] = &[
    NarrationLine {
        at_seconds: 0.8,
        text: "跟着 3D 示范熟悉这个自定义动作的节奏。",
    },
    NarrationLine {
        at_seconds: 5.8,
        text: "准备好后开始无识别伴练，按自己的节奏完成。",
    },
];

/// Procedural demo / companion cycle length for an exercise.
pub const fn cycle_seconds(exercise: ExerciseId) -> f32 {
    match exercise {
        ExerciseId::BicepsCurl => BICEPS_CURL_CYCLE_SECONDS,
        ExerciseId::StandingPress => STANDING_PRESS_CYCLE_SECONDS,
        ExerciseId::ReverseLunge => REVERSE_LUNGE_CYCLE_SECONDS,
        ExerciseId::LateralRaise => LATERAL_RAISE_CYCLE_SECONDS,
        _ => SQUAT_CYCLE_SECONDS,
    }
}

/// Full opening script for an exercise. All five V1 exercises have their own
/// script; custom exercises use the generic custom script and the goblet squat
/// remains the final fallback.
pub const fn full_narration(exercise: ExerciseId) -> &'static [NarrationLine] {
    match exercise {
        ExerciseId::BicepsCurl => BICEPS_CURL_FULL_NARRATION,
        ExerciseId::StandingPress => STANDING_PRESS_FULL_NARRATION,
        ExerciseId::ReverseLunge => REVERSE_LUNGE_FULL_NARRATION,
        ExerciseId::LateralRaise => LATERAL_RAISE_FULL_NARRATION,
        ExerciseId::Custom(_) => CUSTOM_FULL_NARRATION,
        _ => FULL_NARRATION,
    }
}

/// Two-line brief script for an exercise.
pub const fn brief_narration(exercise: ExerciseId) -> &'static [NarrationLine] {
    match exercise {
        ExerciseId::BicepsCurl => BICEPS_CURL_BRIEF_NARRATION,
        ExerciseId::StandingPress => STANDING_PRESS_BRIEF_NARRATION,
        ExerciseId::ReverseLunge => REVERSE_LUNGE_BRIEF_NARRATION,
        ExerciseId::LateralRaise => LATERAL_RAISE_BRIEF_NARRATION,
        ExerciseId::Custom(_) => CUSTOM_BRIEF_NARRATION,
        _ => BRIEF_NARRATION,
    }
}

/// Playback speed of the 0.75x breakdown.
pub const SLOW_MOTION_RATE: f32 = 0.75;

/// Why the demonstration screen was left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DemoOutcome {
    /// Still playing.
    #[default]
    Playing,
    /// The full demonstration played to the end.
    Completed,
    /// The user pressed "跳过示范" or Esc.
    Skipped,
}

/// Which demonstration programme is playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoProgramKind {
    /// Full 36-second demonstration (first practice or 完整重看).
    Full,
    /// 12-second core demonstration for repeat users.
    Brief,
}

impl DemoProgramKind {
    /// Short Chinese label for the demonstration header.
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Full => "完整示范",
            Self::Brief => "精简示范",
        }
    }
}

/// One resolved demonstration: duration plus the exact narration script that
/// drives both the voice and the on-screen subtitles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DemoProgram {
    kind: DemoProgramKind,
    duration: f32,
    script: &'static [NarrationLine],
    review: bool,
}

impl DemoProgram {
    /// Resolves the stored strategy for `exercise`. `None` means the 自动跳过
    /// strategy: no demonstration, go straight to the station check.
    pub fn resolve(exercise: ExerciseId, stored: DemoMode) -> Option<Self> {
        match stored {
            DemoMode::Full => Some(Self {
                kind: DemoProgramKind::Full,
                duration: DEMO_DURATION_SECONDS,
                script: full_narration(exercise),
                review: false,
            }),
            DemoMode::Brief => Some(Self {
                kind: DemoProgramKind::Brief,
                duration: BRIEF_DEMO_DURATION_SECONDS,
                script: brief_narration(exercise),
                review: false,
            }),
            DemoMode::Skip => None,
        }
    }

    /// The 完整重看 programme: always the full script, regardless of the
    /// stored strategy.
    pub fn full_review(exercise: ExerciseId) -> Self {
        Self {
            kind: DemoProgramKind::Full,
            duration: DEMO_DURATION_SECONDS,
            script: full_narration(exercise),
            review: true,
        }
    }

    /// Full or brief.
    pub fn kind(self) -> DemoProgramKind {
        self.kind
    }

    /// Programme length in seconds.
    pub fn duration(self) -> f32 {
        self.duration
    }

    /// Narration script shared by the voice and the subtitles.
    pub fn script(self) -> &'static [NarrationLine] {
        self.script
    }

    /// Number of narration lines (7 for full, 2 for brief).
    pub fn line_count(self) -> usize {
        self.script.len()
    }

    /// Whether this run was started by 完整重看.
    pub fn is_review(self) -> bool {
        self.review
    }
}

/// Monotonic clock for one visit to the demonstration screen, with playback
/// controls.
///
/// `playing` gates the clock (pausing leaves the timeline untouched) and
/// `rate` scales the wall-clock delta so 0.75x慢放 actually slows the 3D
/// animation, the narration and the progress bar together.
#[derive(Debug, Clone)]
pub struct DemoTimeline {
    duration: f32,
    elapsed: f32,
    finished: bool,
    playing: bool,
    rate: f32,
}

impl Default for DemoTimeline {
    fn default() -> Self {
        Self::for_program(
            DemoProgram::resolve(ExerciseId::GobletSquat, DemoMode::Full)
                .expect("full has a programme"),
        )
    }
}

impl DemoTimeline {
    /// Creates a playing timeline with an explicit duration in seconds.
    pub fn new(duration: f32) -> Self {
        Self {
            duration: duration.max(0.0),
            elapsed: 0.0,
            finished: false,
            playing: true,
            rate: 1.0,
        }
    }

    /// Creates a playing timeline matching `program`.
    pub fn for_program(program: DemoProgram) -> Self {
        Self::new(program.duration())
    }

    /// Restarts at zero with the same duration and speed, playing again.
    pub fn reset(&mut self) {
        self.elapsed = 0.0;
        self.finished = false;
        self.playing = true;
    }

    /// Restarts with a new duration (switching between full and brief, or
    /// 完整重看) and the normal speed.
    pub fn restart_with(&mut self, duration: f32) {
        self.duration = duration.max(0.0);
        self.rate = 1.0;
        self.reset();
    }

    /// Advances the clock and returns `true` exactly once when it completes.
    ///
    /// A paused or finished timeline returns `false` without moving.
    pub fn tick(&mut self, delta: std::time::Duration) -> bool {
        if self.finished || !self.playing {
            return false;
        }
        self.elapsed = (self.elapsed + delta.as_secs_f32() * self.rate).min(self.duration);
        if self.elapsed >= self.duration {
            self.finished = true;
            return true;
        }
        false
    }

    /// Advances a looping timeline and restarts it at zero when it completes,
    /// keeping the playback speed. Returns `true` on the wrap.
    ///
    /// The 3D exercise detail loops the squat cycle this way; pausing still
    /// freezes the clock exactly like [`Self::tick`].
    pub fn tick_looping(&mut self, delta: std::time::Duration) -> bool {
        if !self.tick(delta) {
            return false;
        }
        self.reset();
        true
    }

    /// Seconds played so far.
    pub fn elapsed(&self) -> f32 {
        self.elapsed
    }

    /// Total duration in seconds.
    pub fn duration(&self) -> f32 {
        self.duration
    }

    /// Remaining seconds, clamped at zero.
    #[cfg(test)]
    pub fn remaining(&self) -> f32 {
        (self.duration - self.elapsed).max(0.0)
    }

    /// Fraction played, from 0 to 1.
    pub fn progress(&self) -> f32 {
        if self.duration <= f32::EPSILON {
            1.0
        } else {
            (self.elapsed / self.duration).clamp(0.0, 1.0)
        }
    }

    /// Whether the timeline already completed.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Whether the clock currently advances.
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Freezes the clock (the narration and camera still work).
    pub fn pause(&mut self) {
        self.playing = false;
    }

    /// Continues from the current position; never backfills paused time.
    pub fn resume(&mut self) {
        self.playing = true;
    }

    /// Flips play/pause and returns the new playing state.
    pub fn toggle_playing(&mut self) -> bool {
        if self.playing {
            self.pause();
        } else {
            self.resume();
        }
        self.playing
    }

    /// Sets the playback speed, clamped to `0.25..=2.0`.
    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate.clamp(0.25, 2.0);
    }

    /// Current playback speed (`1.0` normal, `0.75` slow motion).
    pub fn rate(&self) -> f32 {
        self.rate
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_full_strategy_plays_thirty_six_seconds_and_seven_lines() {
        let program =
            DemoProgram::resolve(ExerciseId::GobletSquat, DemoMode::Full).expect("full programme");
        assert_eq!(program.kind(), DemoProgramKind::Full);
        assert_eq!(program.duration(), 36.0);
        assert_eq!(program.line_count(), 7);
        assert_eq!(program.script(), FULL_NARRATION);
        assert!(!program.is_review());
    }

    #[test]
    fn the_brief_strategy_plays_twelve_seconds_and_two_lines() {
        let program = DemoProgram::resolve(ExerciseId::GobletSquat, DemoMode::Brief)
            .expect("brief programme");
        assert_eq!(program.kind(), DemoProgramKind::Brief);
        assert_eq!(program.duration(), 12.0);
        assert_eq!(program.line_count(), 2);
        assert_eq!(program.script(), BRIEF_NARRATION);
        assert!(!program.is_review());
    }

    #[test]
    fn the_skip_strategy_has_no_demonstration() {
        assert!(DemoProgram::resolve(ExerciseId::GobletSquat, DemoMode::Skip).is_none());
    }

    #[test]
    fn the_biceps_curl_resolves_its_own_seven_line_programme() {
        let program = DemoProgram::resolve(ExerciseId::BicepsCurl, DemoMode::Full)
            .expect("full curl programme");
        assert_eq!(program.duration(), 36.0);
        assert_eq!(program.line_count(), 7);
        assert_eq!(program.script(), raiden_voice::BICEPS_CURL_FULL_NARRATION);
        let brief = DemoProgram::resolve(ExerciseId::BicepsCurl, DemoMode::Brief)
            .expect("brief curl programme");
        assert_eq!(brief.line_count(), 2);
        assert_eq!(brief.script(), raiden_voice::BICEPS_CURL_BRIEF_NARRATION);
        assert_eq!(cycle_seconds(ExerciseId::BicepsCurl), 3.0);
        assert!(
            (DEMO_DURATION_SECONDS / cycle_seconds(ExerciseId::BicepsCurl) - 12.0).abs()
                < f32::EPSILON
        );
    }

    #[test]
    fn the_standing_press_resolves_its_own_seven_line_programme() {
        let program = DemoProgram::resolve(ExerciseId::StandingPress, DemoMode::Full)
            .expect("full press programme");
        assert_eq!(program.duration(), 36.0);
        assert_eq!(program.line_count(), 7);
        assert_eq!(
            program.script(),
            raiden_voice::STANDING_PRESS_FULL_NARRATION
        );
        let brief = DemoProgram::resolve(ExerciseId::StandingPress, DemoMode::Brief)
            .expect("brief press programme");
        assert_eq!(brief.line_count(), 2);
        assert_eq!(brief.script(), raiden_voice::STANDING_PRESS_BRIEF_NARRATION);
        assert_eq!(cycle_seconds(ExerciseId::StandingPress), 3.0);
        assert!(
            (DEMO_DURATION_SECONDS / cycle_seconds(ExerciseId::StandingPress) - 12.0).abs()
                < f32::EPSILON
        );
        assert_eq!(
            DemoProgram::full_review(ExerciseId::StandingPress).script(),
            raiden_voice::STANDING_PRESS_FULL_NARRATION
        );
    }

    #[test]
    fn the_reverse_lunge_resolves_its_own_seven_line_programme() {
        let program = DemoProgram::resolve(ExerciseId::ReverseLunge, DemoMode::Full)
            .expect("full lunge programme");
        assert_eq!(program.duration(), 36.0);
        assert_eq!(program.line_count(), 7);
        assert_eq!(program.script(), raiden_voice::REVERSE_LUNGE_FULL_NARRATION);
        let brief = DemoProgram::resolve(ExerciseId::ReverseLunge, DemoMode::Brief)
            .expect("brief lunge programme");
        assert_eq!(brief.line_count(), 2);
        assert_eq!(brief.script(), raiden_voice::REVERSE_LUNGE_BRIEF_NARRATION);
        assert_eq!(cycle_seconds(ExerciseId::ReverseLunge), 4.0);
        assert!(
            (DEMO_DURATION_SECONDS / cycle_seconds(ExerciseId::ReverseLunge) - 9.0).abs()
                < f32::EPSILON
        );
        assert_eq!(
            DemoProgram::full_review(ExerciseId::ReverseLunge).script(),
            raiden_voice::REVERSE_LUNGE_FULL_NARRATION
        );
    }

    #[test]
    fn the_lateral_raise_resolves_its_own_seven_line_programme() {
        let program = DemoProgram::resolve(ExerciseId::LateralRaise, DemoMode::Full)
            .expect("full raise programme");
        assert_eq!(program.duration(), 36.0);
        assert_eq!(program.line_count(), 7);
        assert_eq!(program.script(), raiden_voice::LATERAL_RAISE_FULL_NARRATION);
        let brief = DemoProgram::resolve(ExerciseId::LateralRaise, DemoMode::Brief)
            .expect("brief raise programme");
        assert_eq!(brief.line_count(), 2);
        assert_eq!(brief.script(), raiden_voice::LATERAL_RAISE_BRIEF_NARRATION);
        assert_eq!(cycle_seconds(ExerciseId::LateralRaise), 3.0);
        assert!(
            (DEMO_DURATION_SECONDS / cycle_seconds(ExerciseId::LateralRaise) - 12.0).abs()
                < f32::EPSILON
        );
        assert_eq!(
            DemoProgram::full_review(ExerciseId::LateralRaise).script(),
            raiden_voice::LATERAL_RAISE_FULL_NARRATION
        );
    }

    #[test]
    fn full_review_always_plays_the_full_script_and_never_changes_the_strategy() {
        let review = DemoProgram::full_review(ExerciseId::GobletSquat);
        assert_eq!(review.duration(), 36.0);
        assert_eq!(review.line_count(), 7);
        assert!(review.is_review());
        // The stored strategy is a read-only input: resolving it again after
        // a review still yields exactly what session.json says.
        assert_eq!(
            DemoProgram::resolve(ExerciseId::GobletSquat, DemoMode::Brief).map(DemoProgram::kind),
            Some(DemoProgramKind::Brief)
        );
        assert!(DemoProgram::resolve(ExerciseId::GobletSquat, DemoMode::Skip).is_none());
    }

    #[test]
    fn the_timeline_completes_once_and_reports_progress() {
        let mut timeline = DemoTimeline::new(36.0);
        assert!(!timeline.tick(Duration::from_secs(35)));
        assert!(timeline.tick(Duration::from_secs(1)));
        assert!(timeline.is_finished());
        assert!(!timeline.tick(Duration::from_secs(1)));
        assert_eq!(timeline.progress(), 1.0);
        assert_eq!(timeline.remaining(), 0.0);
    }

    #[test]
    fn pausing_freezes_the_timeline_and_resuming_does_not_backfill() {
        let mut timeline = DemoTimeline::new(36.0);
        assert!(!timeline.tick(Duration::from_secs(5)));
        timeline.pause();
        assert!(!timeline.is_playing());
        assert!(!timeline.tick(Duration::from_secs(30)));
        assert_eq!(timeline.elapsed(), 5.0, "a paused clock must not move");
        assert!(timeline.toggle_playing());
        assert!(timeline.is_playing());
        assert!(!timeline.tick(Duration::from_secs(5)));
        assert_eq!(timeline.elapsed(), 10.0, "paused time is never backfilled");
    }

    #[test]
    fn slow_motion_runs_the_timeline_at_three_quarters_speed() {
        let mut timeline = DemoTimeline::new(36.0);
        timeline.set_rate(SLOW_MOTION_RATE);
        assert!(!timeline.tick(Duration::from_secs(12)));
        assert!(
            (timeline.elapsed() - 9.0).abs() < f32::EPSILON,
            "12 s of wall-clock at 0.75x is 9 s of demonstration, got {}",
            timeline.elapsed()
        );
        timeline.set_rate(1.0);
        assert!(!timeline.tick(Duration::from_secs(3)));
        assert!((timeline.elapsed() - 12.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_rate_is_clamped_to_the_supported_range() {
        let mut timeline = DemoTimeline::new(36.0);
        timeline.set_rate(0.0);
        assert_eq!(timeline.rate(), 0.25);
        timeline.set_rate(10.0);
        assert_eq!(timeline.rate(), 2.0);
    }

    #[test]
    fn switching_programme_restarts_the_clock_at_normal_speed() {
        let mut timeline = DemoTimeline::for_program(
            DemoProgram::resolve(ExerciseId::GobletSquat, DemoMode::Brief)
                .expect("brief programme"),
        );
        timeline.tick(Duration::from_secs(6));
        timeline.pause();
        timeline.set_rate(SLOW_MOTION_RATE);
        timeline.restart_with(DemoProgram::full_review(ExerciseId::GobletSquat).duration());
        assert_eq!(timeline.duration(), 36.0);
        assert_eq!(timeline.elapsed(), 0.0);
        assert_eq!(timeline.rate(), 1.0);
        assert!(timeline.is_playing());
        assert!(!timeline.is_finished());
    }

    #[test]
    fn a_zero_duration_finishes_immediately() {
        let mut timeline = DemoTimeline::new(0.0);
        assert!(timeline.tick(Duration::ZERO));
    }

    #[test]
    fn the_detail_loops_the_squat_cycle_and_keeps_the_slow_rate() {
        let mut timeline = DemoTimeline::new(SQUAT_CYCLE_SECONDS);
        timeline.set_rate(SLOW_MOTION_RATE);
        // 4 s of wall-clock at 0.75x is 3 s of animation: not done yet.
        assert!(!timeline.tick_looping(Duration::from_secs(4)));
        assert!((timeline.elapsed() - 3.0).abs() < f32::EPSILON);
        // The next 4 s wall-clock crosses the cycle and wraps to 0.
        assert!(timeline.tick_looping(Duration::from_secs(4)));
        assert_eq!(timeline.elapsed(), 0.0);
        assert!(timeline.is_playing());
        assert!((timeline.rate() - SLOW_MOTION_RATE).abs() < f32::EPSILON);
        // Pausing still freezes the looping detail clock.
        timeline.pause();
        assert!(!timeline.tick_looping(Duration::from_secs(30)));
        assert_eq!(timeline.elapsed(), 0.0);
    }

    #[test]
    fn squat_cycle_divides_both_programmes_evenly() {
        assert!((DEMO_DURATION_SECONDS / SQUAT_CYCLE_SECONDS - 9.0).abs() < f32::EPSILON);
        assert!((BRIEF_DEMO_DURATION_SECONDS / SQUAT_CYCLE_SECONDS - 3.0).abs() < f32::EPSILON);
    }
}

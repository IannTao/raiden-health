//! Pure live-cue arbitration.
//!
//! The arbitrator owns five decisions that must be identical in the app, in
//! synthetic high-density tests and in any future replay tool:
//!
//! 1. at most one live cue may be visible at a time;
//! 2. one squat cycle may trigger at most one cue;
//! 3. two cues are separated by at least [`LiveCueConfig::cooldown`];
//! 4. simultaneous issues are resolved by [`LiveIssue::ALL`];
//! 5. muting silences the voice but never changes display, cycle accounting or
//!    cooldown accounting, so unmuting can never replay a backlog.
//!
//! It never reads a system clock. `timestamp` is the capture/replay frame
//! timestamp handed in by the caller; the same input sequence always produces
//! the same decisions.

use std::time::Duration;

use crate::catalog::LiveCue;
use crate::issue::{IssueFlags, LiveIssue};

/// Default minimum gap between two visible live cues.
pub const DEFAULT_COOLDOWN: Duration = Duration::from_secs(5);
/// Default time a live cue stays on screen.
pub const DEFAULT_DISPLAY_HOLD: Duration = Duration::from_secs(4);

/// Tunables for [`LiveCueArbitrator`] and [`CueDisplay`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveCueConfig {
    /// Minimum time between two displayed cues.
    pub cooldown: Duration,
    /// How long a displayed cue stays visible.
    pub display_hold: Duration,
}

impl Default for LiveCueConfig {
    fn default() -> Self {
        Self {
            cooldown: DEFAULT_COOLDOWN,
            display_hold: DEFAULT_DISPLAY_HOLD,
        }
    }
}

impl LiveCueConfig {
    fn sanitized(mut self) -> Self {
        // Zero is a valid "no cooldown" test setting; nothing else needs
        // clamping because `Duration` cannot be negative.
        self.display_hold = self.display_hold.max(Duration::from_millis(1));
        self
    }
}

/// One frame of input to the arbitrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CueObservation {
    /// Frame timestamp from the capture/replay stream.
    pub timestamp: Duration,
    /// Identifier of the current squat cycle. The caller increments it when a
    /// rep finishes or the analyzer resumes after a long keypoint loss.
    pub cycle: u32,
    /// Every issue detected in this frame or this just-finished rep.
    pub issues: IssueFlags,
    /// Whether a cue from an earlier decision is still visible on screen.
    pub cue_visible: bool,
    /// Global mute state. Muting suppresses speech only; the visual cue still
    /// respects the same cycle and cooldown rules.
    pub muted: bool,
}

impl CueObservation {
    pub fn new(timestamp: Duration, cycle: u32) -> Self {
        Self {
            timestamp,
            cycle,
            issues: IssueFlags::empty(),
            cue_visible: false,
            muted: false,
        }
    }

    pub fn with_issues(mut self, issues: impl IntoIterator<Item = LiveIssue>) -> Self {
        self.issues = issues.into_iter().collect();
        self
    }

    pub fn with_visible(mut self, visible: bool) -> Self {
        self.cue_visible = visible;
        self
    }

    pub fn with_muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }
}

/// Why an observation did not produce a cue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueDropReason {
    /// The frame contained no issue.
    NoIssue,
    /// The previous cue is still on screen; a second line is never stacked.
    CueVisible,
    /// This squat cycle already spent its one cue.
    CycleAlreadyUsed,
}

/// Result of one [`LiveCueArbitrator::observe`] call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueDecision {
    /// Show this cue now. `speak` is `false` while muted.
    Show { cue: LiveCue, speak: bool },
    /// Suppressed because the cooldown has not elapsed.
    CoolingDown { remaining: Duration },
    /// Suppressed for a non-time reason.
    Dropped(CueDropReason),
    /// Nothing to do.
    Idle,
}

/// Deterministic live-cue arbitrator.
#[derive(Debug, Clone)]
pub struct LiveCueArbitrator {
    config: LiveCueConfig,
    last_timestamp: Option<Duration>,
    last_shown_at: Option<Duration>,
    last_shown_cycle: Option<u32>,
    shown: u64,
    dropped: u64,
}

impl Default for LiveCueArbitrator {
    fn default() -> Self {
        Self::new(LiveCueConfig::default())
    }
}

impl LiveCueArbitrator {
    pub fn new(config: LiveCueConfig) -> Self {
        Self {
            config: config.sanitized(),
            last_timestamp: None,
            last_shown_at: None,
            last_shown_cycle: None,
            shown: 0,
            dropped: 0,
        }
    }

    pub fn config(&self) -> &LiveCueConfig {
        &self.config
    }

    /// Number of cues actually displayed.
    pub fn shown_count(&self) -> u64 {
        self.shown
    }

    /// Number of observations suppressed for a reason other than `Idle`.
    pub fn dropped_count(&self) -> u64 {
        self.dropped
    }

    /// Decides what to show for one frame.
    pub fn observe(&mut self, observation: CueObservation) -> CueDecision {
        if let Some(previous) = self.last_timestamp
            && observation.timestamp < previous
        {
            // A non-monotonic timestamp means a new timeline (replay restart);
            // reset temporal state instead of inventing a negative cooldown.
            self.last_timestamp = None;
            self.last_shown_at = None;
            self.last_shown_cycle = None;
        }
        self.last_timestamp = Some(observation.timestamp);

        if observation.issues.is_empty() {
            return CueDecision::Idle;
        }
        if observation.cue_visible {
            self.dropped += 1;
            return CueDecision::Dropped(CueDropReason::CueVisible);
        }
        if self.last_shown_cycle == Some(observation.cycle) {
            self.dropped += 1;
            return CueDecision::Dropped(CueDropReason::CycleAlreadyUsed);
        }
        if let Some(last_shown_at) = self.last_shown_at {
            let elapsed = observation.timestamp.saturating_sub(last_shown_at);
            if elapsed < self.config.cooldown {
                self.dropped += 1;
                return CueDecision::CoolingDown {
                    remaining: self.config.cooldown - elapsed,
                };
            }
        }

        let Some(issue) = observation.issues.highest() else {
            return CueDecision::Idle;
        };
        self.last_shown_at = Some(observation.timestamp);
        self.last_shown_cycle = Some(observation.cycle);
        self.shown += 1;
        CueDecision::Show {
            cue: LiveCue::for_issue(issue),
            speak: !observation.muted,
        }
    }
}

/// One cue currently on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayedCue {
    pub cue: LiveCue,
    pub shown_at: Duration,
}

/// Small deterministic display buffer used together with the arbitrator.
///
/// It exists so "is a cue visible?" has one definition shared by the app and
/// the tests instead of a per-screen timer.
#[derive(Debug, Clone)]
pub struct CueDisplay {
    hold: Duration,
    current: Option<DisplayedCue>,
}

impl Default for CueDisplay {
    fn default() -> Self {
        Self::new(DEFAULT_DISPLAY_HOLD)
    }
}

impl CueDisplay {
    pub fn new(hold: Duration) -> Self {
        Self {
            hold: hold.max(Duration::from_millis(1)),
            current: None,
        }
    }

    pub fn hold(&self) -> Duration {
        self.hold
    }

    /// Applies a decision, replacing the visible cue when it says `Show`.
    pub fn apply(&mut self, timestamp: Duration, decision: CueDecision) {
        if let CueDecision::Show { cue, .. } = decision {
            self.current = Some(DisplayedCue {
                cue,
                shown_at: timestamp,
            });
        }
    }

    /// The cue that should be visible at `timestamp`, if any.
    pub fn current(&self, timestamp: Duration) -> Option<LiveCue> {
        let displayed = self.current?;
        if timestamp < displayed.shown_at {
            // A replay restart rewound the timeline; never hold a cue from the
            // old timeline in front of the new one.
            return None;
        }
        let elapsed = timestamp.saturating_sub(displayed.shown_at);
        (elapsed < self.hold).then_some(displayed.cue)
    }

    pub fn is_visible(&self, timestamp: Duration) -> bool {
        self.current(timestamp).is_some()
    }

    pub fn clear(&mut self) {
        self.current = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_priority_order_is_the_documented_one() {
        assert_eq!(
            LiveIssue::ALL,
            [
                LiveIssue::FullBodyLost,
                LiveIssue::DescentTooFast,
                LiveIssue::KneeInward,
                LiveIssue::ShallowDepth,
            ]
        );
        for (priority, issue) in LiveIssue::ALL.into_iter().enumerate() {
            assert_eq!(issue.priority(), priority as u8);
        }
    }

    #[test]
    fn issue_flags_pick_the_highest_priority() {
        let flags: IssueFlags = [
            LiveIssue::ShallowDepth,
            LiveIssue::KneeInward,
            LiveIssue::FullBodyLost,
        ]
        .into_iter()
        .collect();
        assert_eq!(flags.highest(), Some(LiveIssue::FullBodyLost));
        assert_eq!(
            flags.iter().collect::<Vec<_>>(),
            vec![
                LiveIssue::FullBodyLost,
                LiveIssue::KneeInward,
                LiveIssue::ShallowDepth
            ]
        );
    }

    #[test]
    fn display_expires_exactly_at_the_hold_boundary() {
        let mut display = CueDisplay::new(Duration::from_secs(4));
        let cue = LiveCue::for_issue(LiveIssue::KneeInward);
        display.apply(Duration::ZERO, CueDecision::Show { cue, speak: true });
        assert!(display.is_visible(Duration::from_millis(3_999)));
        assert!(!display.is_visible(Duration::from_secs(4)));
        display.clear();
        assert!(!display.is_visible(Duration::ZERO));
    }
}

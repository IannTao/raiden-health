//! Total order shared by every spoken cue in the app.
//!
//! V1 has more than one voice source: emergency/framing messages during a set,
//! movement corrections, station guidance before a set, rest reminders and rep
//! counts. They all go through one [`crate::LiveCueArbitrator`]-style voice
//! arbiter (`raiden_voice::CueArbiter`), so the order below is the single
//! contract:
//!
//! ```text
//! 急停 / 失框 > 动作纠偏 > 站位引导 > 休息收尾提醒 > 报数 > 开场讲解
//! ```
//!
//! The order is total: for any two different priorities one is strictly more
//! important, so a higher-priority cue may preempt a speaking lower-priority
//! one and a same-or-lower cue is dropped. Nothing is ever queued or replayed.
//!
//! Variants are declared from the least to the most important so the derived
//! [`Ord`] agrees with the arbiter (`a > b` means `a` outranks `b`).
//! [`SpeechPriority::rank`] still counts down from the highest.

use crate::issue::LiveIssue;

/// How important a spoken cue is relative to every other cue source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SpeechPriority {
    /// Opening demonstration narration. Always the first to give way.
    Narration,
    /// Milestone rep counts.
    RepCount,
    /// "Ten seconds / five seconds of rest left" reminders.
    RestReminder,
    /// Standing-position guidance and the automatic countdown.
    StationGuidance,
    /// Movement correction: tempo, knee tracking, depth.
    Correction,
    /// Emergency stop and the full-body-lost message.
    Emergency,
}

impl SpeechPriority {
    /// Highest priority first.
    pub const ALL: [Self; 6] = [
        Self::Emergency,
        Self::Correction,
        Self::StationGuidance,
        Self::RestReminder,
        Self::RepCount,
        Self::Narration,
    ];

    /// `0` is the highest priority. Strictly increasing down [`Self::ALL`].
    pub const fn rank(self) -> u8 {
        match self {
            Self::Emergency => 0,
            Self::Correction => 1,
            Self::StationGuidance => 2,
            Self::RestReminder => 3,
            Self::RepCount => 4,
            Self::Narration => 5,
        }
    }

    /// Short Chinese label used in logs and tests.
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Emergency => "急停/失框",
            Self::Correction => "动作纠偏",
            Self::StationGuidance => "站位引导",
            Self::RestReminder => "休息收尾提醒",
            Self::RepCount => "报数",
            Self::Narration => "开场讲解",
        }
    }
}

impl LiveIssue {
    /// The voice priority of this live issue: losing the full body is an
    /// emergency, every movement correction sits one level below it.
    pub const fn speech_priority(self) -> SpeechPriority {
        match self {
            Self::FullBodyLost => SpeechPriority::Emergency,
            Self::DescentTooFast | Self::KneeInward | Self::ShallowDepth => {
                SpeechPriority::Correction
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_total_order_is_the_documented_one() {
        assert_eq!(
            SpeechPriority::ALL.map(SpeechPriority::label_zh),
            [
                "急停/失框",
                "动作纠偏",
                "站位引导",
                "休息收尾提醒",
                "报数",
                "开场讲解",
            ]
        );
        for (rank, priority) in SpeechPriority::ALL.into_iter().enumerate() {
            assert_eq!(priority.rank(), rank as u8);
        }
        for (index, lower) in SpeechPriority::ALL.into_iter().enumerate() {
            for higher in &SpeechPriority::ALL[..index] {
                assert!(higher > &lower, "{higher:?} must outrank {lower:?}");
            }
        }
    }

    #[test]
    fn live_issues_map_to_emergency_or_correction() {
        assert_eq!(
            LiveIssue::FullBodyLost.speech_priority(),
            SpeechPriority::Emergency
        );
        for issue in [
            LiveIssue::DescentTooFast,
            LiveIssue::KneeInward,
            LiveIssue::ShallowDepth,
        ] {
            assert_eq!(issue.speech_priority(), SpeechPriority::Correction);
        }
    }

    #[test]
    fn every_priority_pair_has_a_strict_winner() {
        for first in SpeechPriority::ALL {
            for second in SpeechPriority::ALL {
                if first == second {
                    assert_eq!(first.cmp(&second), std::cmp::Ordering::Equal);
                } else if first.rank() < second.rank() {
                    assert!(first > second, "{first:?} should outrank {second:?}");
                } else {
                    assert!(first < second, "{first:?} should yield to {second:?}");
                }
            }
        }
    }
}

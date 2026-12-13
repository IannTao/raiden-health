//! The single Chinese copy deck for live cues.
//!
//! The same text is shown on screen and spoken, so the two channels cannot
//! drift apart. Wording stays non-judgemental and contains no medical advice.

use raiden_exercise::ExerciseId;

use crate::issue::LiveIssue;

/// One live cue: what to show and what to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveCue {
    pub issue: LiveIssue,
    pub text: &'static str,
}

impl LiveCue {
    pub const fn for_issue(issue: LiveIssue) -> Self {
        Self {
            issue,
            text: issue.text_zh(),
        }
    }

    /// Cue for the exercise currently being practised. Priority classes stay
    /// global; only the copy changes.
    pub const fn for_exercise_issue(exercise: ExerciseId, issue: LiveIssue) -> Self {
        Self {
            issue,
            text: issue.text_zh_for(exercise),
        }
    }
}

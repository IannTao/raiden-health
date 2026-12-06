//! Opening-demonstration narration script.
//!
//! Keep every spoken line in this module so timing and wording can be changed
//! without touching the audio engine or the Bevy screen. Lines are short,
//! spoken-Chinese tips rather than a text-book description, and are spaced
//! roughly five seconds apart so they follow the four-second squat loop
//! without overlapping.

/// One line of the opening demonstration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NarrationLine {
    /// Seconds after entering the demonstration screen.
    pub at_seconds: f32,
    pub text: &'static str,
}

/// Narration for the 36-second opening demonstration.
///
/// The line at 30.8 s finishes before the demo advances at 36 s; if synthesis
/// is unusually slow, the arbiter drops a late tip instead of stacking it.
pub const DEMO_NARRATION: &[NarrationLine] = &[
    NarrationLine {
        at_seconds: 0.8,
        text: "双脚略宽于肩，哑铃竖抱在胸前。",
    },
    NarrationLine {
        at_seconds: 5.8,
        text: "吸气，臀部向后，慢慢下蹲。",
    },
    NarrationLine {
        at_seconds: 10.8,
        text: "膝盖对准脚尖，不要向内扣。",
    },
    NarrationLine {
        at_seconds: 15.8,
        text: "蹲到大腿接近平行，背部保持挺直。",
    },
    NarrationLine {
        at_seconds: 20.8,
        text: "呼气，脚掌发力，站回直立。",
    },
    NarrationLine {
        at_seconds: 25.8,
        text: "全程收紧核心，动作放慢。",
    },
    NarrationLine {
        at_seconds: 30.8,
        text: "准备开始训练，保持均匀呼吸。",
    },
];

/// Cursor over [`DEMO_NARRATION`].
#[derive(Debug, Clone, Default)]
pub struct NarrationCursor {
    next: usize,
}

impl NarrationCursor {
    pub fn reset(&mut self) {
        self.next = 0;
    }

    /// Returns the newest line whose time has arrived.
    ///
    /// Any older lines skipped by a frame hitch are discarded rather than
    /// submitted late; this keeps a stalled frame from replaying outdated
    /// coaching tips on top of each other.
    pub fn take_due(&mut self, elapsed_seconds: f32) -> Option<&'static NarrationLine> {
        let mut latest = None;
        while self.next < DEMO_NARRATION.len() {
            let line = &DEMO_NARRATION[self.next];
            if line.at_seconds > elapsed_seconds {
                break;
            }
            latest = Some(line);
            self.next += 1;
        }
        latest
    }

    pub fn is_finished(&self) -> bool {
        self.next >= DEMO_NARRATION.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_due_before_the_first_line() {
        let mut cursor = NarrationCursor::default();
        assert_eq!(cursor.take_due(0.0), None);
        assert_eq!(cursor.take_due(0.79), None);
    }

    #[test]
    fn each_line_is_returned_once_in_order() {
        let mut cursor = NarrationCursor::default();
        for line in DEMO_NARRATION {
            let due = cursor
                .take_due(line.at_seconds)
                .expect("line should be due at its timestamp");
            assert_eq!(due.text, line.text);
        }
        assert!(cursor.is_finished());
        assert_eq!(cursor.take_due(100.0), None);
    }

    #[test]
    fn a_frame_hitch_returns_only_the_latest_due_line() {
        let mut cursor = NarrationCursor::default();
        let due = cursor.take_due(12.0).expect("a line should be due");
        assert_eq!(due.text, DEMO_NARRATION[2].text);
        assert_eq!(
            cursor.take_due(12.0),
            None,
            "older missed lines must not be replayed"
        );
    }

    #[test]
    fn reset_starts_the_script_again() {
        let mut cursor = NarrationCursor::default();
        cursor.take_due(40.0);
        assert!(cursor.is_finished());
        cursor.reset();
        assert!(!cursor.is_finished());
        assert_eq!(
            cursor.take_due(0.8).map(|line| line.text),
            Some(DEMO_NARRATION[0].text)
        );
    }

    #[test]
    fn script_is_short_and_stays_inside_the_demo() {
        let mut previous = -1.0;
        for line in DEMO_NARRATION {
            assert!(line.at_seconds > previous, "timestamps must increase");
            previous = line.at_seconds;
            assert!(!line.text.trim().is_empty());
            assert!(
                line.text.chars().count() <= 24,
                "spoken line is too long for a five-second gap: {}",
                line.text
            );
        }
        assert!(previous < 36.0);
    }
}

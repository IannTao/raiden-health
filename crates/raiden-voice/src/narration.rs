//! Opening-demonstration narration scripts and playback state.
//!
//! Keep every spoken line in this module so timing and wording can be changed
//! without touching the audio engine or the Bevy screen. Two scripts exist:
//!
//! - [`FULL_NARRATION`] — seven lines over the 36-second opening demonstration
//!   (the first-practice default);
//! - [`BRIEF_NARRATION`] — the two core lines of a 12-second rerun for repeat
//!   users who chose 精简示范.
//!
//! The brief script reuses the exact text constants of the full script, so a
//! sentence can never exist in two wordings. [`DemoNarration`] pairs the script
//! cursor with the subtitle currently shown at the bottom of the screen: the
//! spoken line and the caption always come from the same [`NarrationLine`].

/// Length of the full opening demonstration in seconds.
pub const DEMO_DURATION_SECONDS: f32 = 36.0;

/// Length of the brief (精简) opening demonstration in seconds.
pub const BRIEF_DEMO_DURATION_SECONDS: f32 = 12.0;

/// One line of the opening demonstration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NarrationLine {
    /// Seconds after entering the demonstration screen.
    pub at_seconds: f32,
    pub text: &'static str,
}

/// Stance before the first repetition.
const SETUP_LINE: &str = "双脚略宽于肩，哑铃竖抱在胸前。";
/// Starting the descent.
const DESCEND_LINE: &str = "吸气，臀部向后，慢慢下蹲。";
/// Knee tracking.
const KNEES_LINE: &str = "膝盖对准脚尖，不要向内扣。";
/// Bottom position.
const DEPTH_LINE: &str = "蹲到大腿接近平行，背部保持挺直。";
/// Standing back up.
const STAND_LINE: &str = "呼气，脚掌发力，站回直立。";
/// Tempo reminder.
const CORE_LINE: &str = "全程收紧核心，动作放慢。";
/// Hand-off to the first set.
const READY_LINE: &str = "准备开始训练，保持均匀呼吸。";

/// Narration for the 36-second opening demonstration.
///
/// The last line at 30.8 s finishes before the demo advances at 36 s; if
/// synthesis is unusually slow, the arbiter drops a late tip instead of
/// stacking it.
pub const FULL_NARRATION: &[NarrationLine] = &[
    NarrationLine {
        at_seconds: 0.8,
        text: SETUP_LINE,
    },
    NarrationLine {
        at_seconds: 5.8,
        text: DESCEND_LINE,
    },
    NarrationLine {
        at_seconds: 10.8,
        text: KNEES_LINE,
    },
    NarrationLine {
        at_seconds: 15.8,
        text: DEPTH_LINE,
    },
    NarrationLine {
        at_seconds: 20.8,
        text: STAND_LINE,
    },
    NarrationLine {
        at_seconds: 25.8,
        text: CORE_LINE,
    },
    NarrationLine {
        at_seconds: 30.8,
        text: READY_LINE,
    },
];

/// The two core lines of the 12-second brief demonstration.
///
/// Both entries point at the same text constants as [`FULL_NARRATION`], so the
/// subtitle and the speech always match the full script word for word.
pub const BRIEF_NARRATION: &[NarrationLine] = &[
    NarrationLine {
        at_seconds: 0.8,
        text: SETUP_LINE,
    },
    NarrationLine {
        at_seconds: 5.8,
        text: KNEES_LINE,
    },
];

/// 哑铃弯举 stance: one dumbbell hanging at the side.
const CURL_SETUP_LINE: &str = "双脚自然分开，单手持哑铃垂在体侧。";
/// Upper-arm placement.
const CURL_UPPER_ARM_LINE: &str = "大臂贴住身体，肘部保持不动。";
/// Curling up.
const CURL_RAISE_LINE: &str = "呼气，前臂绕肘慢慢向上弯举。";
/// Top position.
const CURL_TOP_LINE: &str = "举到前臂靠近上臂，在顶部停一下。";
/// Lowering under control.
const CURL_LOWER_LINE: &str = "吸气，慢慢把哑铃放回起始位置。";
/// Torso stability, the item the V1 analyzer explicitly does not assess.
const CURL_STABLE_LINE: &str = "全程保持躯干稳定，不要借力摆动。";
/// Hand-off to the first set.
const CURL_READY_LINE: &str = "准备开始训练，每次动作做完整。";

/// Seven-line 哑铃弯举 opening narration, sharing the squat programme clock.
pub const BICEPS_CURL_FULL_NARRATION: &[NarrationLine] = &[
    NarrationLine {
        at_seconds: 0.8,
        text: CURL_SETUP_LINE,
    },
    NarrationLine {
        at_seconds: 5.8,
        text: CURL_UPPER_ARM_LINE,
    },
    NarrationLine {
        at_seconds: 10.8,
        text: CURL_RAISE_LINE,
    },
    NarrationLine {
        at_seconds: 15.8,
        text: CURL_TOP_LINE,
    },
    NarrationLine {
        at_seconds: 20.8,
        text: CURL_LOWER_LINE,
    },
    NarrationLine {
        at_seconds: 25.8,
        text: CURL_STABLE_LINE,
    },
    NarrationLine {
        at_seconds: 30.8,
        text: CURL_READY_LINE,
    },
];

/// Two core 哑铃弯举 lines for the 12-second brief demonstration.
pub const BICEPS_CURL_BRIEF_NARRATION: &[NarrationLine] = &[
    NarrationLine {
        at_seconds: 0.8,
        text: CURL_SETUP_LINE,
    },
    NarrationLine {
        at_seconds: 5.8,
        text: CURL_UPPER_ARM_LINE,
    },
];

/// 站姿哑铃推举 stance: a pair of dumbbells at shoulder height.
const PRESS_SETUP_LINE: &str = "双脚与肩同宽站稳，一对哑铃举到肩膀两侧。";
/// Trunk position, the item the V1 analyzer explicitly does not assess.
const PRESS_TRUNK_LINE: &str = "收紧腹部，肋骨保持向下，身体不要向后再仰。";
/// Pressing up.
const PRESS_RAISE_LINE: &str = "呼气，两侧一起把哑铃向上推起。";
/// Top position.
const PRESS_TOP_LINE: &str = "推到手臂自然伸展，哑铃稳定在头顶上方。";
/// Lowering under control.
const PRESS_LOWER_LINE: &str = "吸气，慢慢把哑铃放回肩膀两侧。";
/// Symmetry and tempo reminder.
const PRESS_PACE_LINE: &str = "全程保持匀速，左右两侧尽量一样高。";
/// Hand-off to the first set.
const PRESS_READY_LINE: &str = "准备开始训练，每次推举都把动作做完整。";

/// Seven-line 站姿哑铃推举 opening narration, sharing the squat programme
/// clock.
pub const STANDING_PRESS_FULL_NARRATION: &[NarrationLine] = &[
    NarrationLine {
        at_seconds: 0.8,
        text: PRESS_SETUP_LINE,
    },
    NarrationLine {
        at_seconds: 5.8,
        text: PRESS_TRUNK_LINE,
    },
    NarrationLine {
        at_seconds: 10.8,
        text: PRESS_RAISE_LINE,
    },
    NarrationLine {
        at_seconds: 15.8,
        text: PRESS_TOP_LINE,
    },
    NarrationLine {
        at_seconds: 20.8,
        text: PRESS_LOWER_LINE,
    },
    NarrationLine {
        at_seconds: 25.8,
        text: PRESS_PACE_LINE,
    },
    NarrationLine {
        at_seconds: 30.8,
        text: PRESS_READY_LINE,
    },
];

/// Two core 站姿哑铃推举 lines for the 12-second brief demonstration.
pub const STANDING_PRESS_BRIEF_NARRATION: &[NarrationLine] = &[
    NarrationLine {
        at_seconds: 0.8,
        text: PRESS_SETUP_LINE,
    },
    NarrationLine {
        at_seconds: 5.8,
        text: PRESS_RAISE_LINE,
    },
];

/// 哑铃反向箭步蹲 stance: a pair of dumbbells at the sides (or one at the chest).
const LUNGE_SETUP_LINE: &str = "双脚站稳，双手持哑铃自然垂在身体两侧。";
/// The trailing step.
const LUNGE_STEP_LINE: &str = "重心放在前脚，另一只脚向后撤一步。";
/// Lowering straight down.
const LUNGE_LOWER_LINE: &str = "呼气，重心垂直向下，前腿慢慢弯曲。";
/// Knee tracking, the item the knee-inward metric watches.
const LUNGE_KNEE_LINE: &str = "前膝对准脚尖，不要向内扣。";
/// Bottom position.
const LUNGE_DEPTH_LINE: &str = "下到前腿弯得比较深、身体仍然稳定的位置。";
/// Standing back up.
const LUNGE_STAND_LINE: &str = "吸气，前脚踩稳，慢慢站回直立。";
/// Hand-off to the first set.
const LUNGE_READY_LINE: &str = "准备开始训练，左右各做几次，动作放稳。";

/// Seven-line 哑铃反向箭步蹲 opening narration, sharing the squat programme
/// clock.
pub const REVERSE_LUNGE_FULL_NARRATION: &[NarrationLine] = &[
    NarrationLine {
        at_seconds: 0.8,
        text: LUNGE_SETUP_LINE,
    },
    NarrationLine {
        at_seconds: 5.8,
        text: LUNGE_STEP_LINE,
    },
    NarrationLine {
        at_seconds: 10.8,
        text: LUNGE_LOWER_LINE,
    },
    NarrationLine {
        at_seconds: 15.8,
        text: LUNGE_KNEE_LINE,
    },
    NarrationLine {
        at_seconds: 20.8,
        text: LUNGE_DEPTH_LINE,
    },
    NarrationLine {
        at_seconds: 25.8,
        text: LUNGE_STAND_LINE,
    },
    NarrationLine {
        at_seconds: 30.8,
        text: LUNGE_READY_LINE,
    },
];

/// Two core 哑铃反向箭步蹲 lines for the 12-second brief demonstration.
pub const REVERSE_LUNGE_BRIEF_NARRATION: &[NarrationLine] = &[
    NarrationLine {
        at_seconds: 0.8,
        text: LUNGE_SETUP_LINE,
    },
    NarrationLine {
        at_seconds: 5.8,
        text: LUNGE_KNEE_LINE,
    },
];

/// 哑铃侧平举 stance: a pair of dumbbells hanging at the sides.
const RAISE_SETUP_LINE: &str = "双脚与肩同宽站稳，一对哑铃垂在身体两侧。";
/// Shoulder position, the item the shrug metric watches.
const RAISE_SHOULDER_LINE: &str = "肩膀放平，不要耸肩，手臂保持微屈。";
/// Lifting out to the sides.
const RAISE_LIFT_LINE: &str = "呼气，两侧手臂慢慢向身体两侧抬起。";
/// Top position.
const RAISE_TOP_LINE: &str = "抬到接近肩高即可，手心朝向地面。";
/// Pausing at the top.
const RAISE_HOLD_LINE: &str = "在最高点停一下，感受肩膀侧面发力。";
/// Lowering under control.
const RAISE_LOWER_LINE: &str = "吸气，慢慢把哑铃放回身体两侧。";
/// Torso stability, the item the V1 analyzer explicitly does not assess.
const RAISE_STABLE_LINE: &str = "全程保持身体稳定，不要用摆动借力。";

/// Seven-line 哑铃侧平举 opening narration, sharing the squat programme clock.
pub const LATERAL_RAISE_FULL_NARRATION: &[NarrationLine] = &[
    NarrationLine {
        at_seconds: 0.8,
        text: RAISE_SETUP_LINE,
    },
    NarrationLine {
        at_seconds: 5.8,
        text: RAISE_SHOULDER_LINE,
    },
    NarrationLine {
        at_seconds: 10.8,
        text: RAISE_LIFT_LINE,
    },
    NarrationLine {
        at_seconds: 15.8,
        text: RAISE_TOP_LINE,
    },
    NarrationLine {
        at_seconds: 20.8,
        text: RAISE_HOLD_LINE,
    },
    NarrationLine {
        at_seconds: 25.8,
        text: RAISE_LOWER_LINE,
    },
    NarrationLine {
        at_seconds: 30.8,
        text: RAISE_STABLE_LINE,
    },
];

/// Two core 哑铃侧平举 lines for the 12-second brief demonstration.
pub const LATERAL_RAISE_BRIEF_NARRATION: &[NarrationLine] = &[
    NarrationLine {
        at_seconds: 0.8,
        text: RAISE_SETUP_LINE,
    },
    NarrationLine {
        at_seconds: 5.8,
        text: RAISE_LIFT_LINE,
    },
];

/// Historical name of the full script, kept so existing callers and tests keep
/// compiling. New code should pick [`FULL_NARRATION`] or [`BRIEF_NARRATION`]
/// explicitly (or the matching exercise script).
pub const DEMO_NARRATION: &[NarrationLine] = FULL_NARRATION;

/// No narration at all (the 自动跳过 strategy never enters the demo screen).
pub const EMPTY_NARRATION: &[NarrationLine] = &[];

/// Cursor over one narration script.
#[derive(Debug, Clone)]
pub struct NarrationCursor {
    script: &'static [NarrationLine],
    next: usize,
}

impl Default for NarrationCursor {
    fn default() -> Self {
        Self::new(FULL_NARRATION)
    }
}

impl NarrationCursor {
    /// Starts a cursor at the beginning of `script`.
    pub fn new(script: &'static [NarrationLine]) -> Self {
        Self { script, next: 0 }
    }

    /// The script this cursor walks.
    pub fn script(&self) -> &'static [NarrationLine] {
        self.script
    }

    /// Swaps the script and starts over from its first line.
    pub fn set_script(&mut self, script: &'static [NarrationLine]) {
        self.script = script;
        self.next = 0;
    }

    /// Restarts the current script from its first line.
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
        while self.next < self.script.len() {
            let line = &self.script[self.next];
            if line.at_seconds > elapsed_seconds {
                break;
            }
            latest = Some(line);
            self.next += 1;
        }
        latest
    }

    /// Whether every line of the script already played.
    pub fn is_finished(&self) -> bool {
        self.next >= self.script.len()
    }
}

/// What one advance step produced: the caption to show and, separately, the
/// sentence the voice may speak.
///
/// `subtitle` is independent of mute state, a missing voice backend or a stale
/// line, which is what keeps the demonstration readable in silence. `speech`
/// is `None` when the line is already older than the permitted lateness.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NarrationStep {
    /// Current caption for the bottom of the screen.
    pub subtitle: Option<&'static str>,
    /// Line the voice may speak now, if any.
    pub speech: Option<&'static NarrationLine>,
}

/// Playback state of one demonstration narration: script cursor plus the
/// caption currently on screen.
///
/// Speech and subtitle both read from [`Self::current_line`], so a screen can
/// never show a sentence the voice is not about to speak (or vice versa).
#[derive(Debug, Clone)]
pub struct DemoNarration {
    cursor: NarrationCursor,
    current: Option<&'static NarrationLine>,
}

impl Default for DemoNarration {
    fn default() -> Self {
        Self::new(FULL_NARRATION)
    }
}

impl DemoNarration {
    /// Starts `script` from its first line with no caption yet.
    pub fn new(script: &'static [NarrationLine]) -> Self {
        Self {
            cursor: NarrationCursor::new(script),
            current: None,
        }
    }

    /// The script being played.
    pub fn script(&self) -> &'static [NarrationLine] {
        self.cursor.script()
    }

    /// Whether this playback already runs `script` (same slice).
    pub fn is_playing_script(&self, script: &'static [NarrationLine]) -> bool {
        std::ptr::eq(self.cursor.script().as_ptr(), script.as_ptr())
            && self.cursor.script().len() == script.len()
    }

    /// Swaps to another script and clears the caption.
    pub fn set_script(&mut self, script: &'static [NarrationLine]) {
        self.cursor.set_script(script);
        self.current = None;
    }

    /// Restarts the current script (the 完整重看 button).
    pub fn restart(&mut self) {
        self.cursor.reset();
        self.current = None;
    }

    /// Advances to the newest due line and reports caption plus speech.
    pub fn advance(&mut self, elapsed_seconds: f32, max_lateness_seconds: f32) -> NarrationStep {
        if let Some(line) = self.cursor.take_due(elapsed_seconds) {
            self.current = Some(line);
            let late = elapsed_seconds - line.at_seconds > max_lateness_seconds;
            return NarrationStep {
                subtitle: self.subtitle(),
                speech: if late { None } else { Some(line) },
            };
        }
        NarrationStep {
            subtitle: self.subtitle(),
            speech: None,
        }
    }

    /// The line currently shown as the subtitle, if any.
    pub fn current_line(&self) -> Option<&'static NarrationLine> {
        self.current
    }

    /// Caption text for the bottom of the screen.
    pub fn subtitle(&self) -> Option<&'static str> {
        self.current.map(|line| line.text)
    }

    /// Clears the caption (skip, Esc or leaving the demonstration).
    ///
    /// The cursor keeps its position so pausing keeps the current line on
    /// screen; a skip leaves the screen in the same frame.
    pub fn clear(&mut self) {
        self.current = None;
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
        for line in FULL_NARRATION {
            assert!(line.at_seconds > previous, "timestamps must increase");
            previous = line.at_seconds;
            assert!(!line.text.trim().is_empty());
            assert!(
                line.text.chars().count() <= 24,
                "spoken line is too long for a five-second gap: {}",
                line.text
            );
        }
        assert!(previous < DEMO_DURATION_SECONDS);
    }

    #[test]
    fn the_full_script_has_seven_lines_over_thirty_six_seconds() {
        assert_eq!(FULL_NARRATION.len(), 7);
        assert_eq!(DEMO_DURATION_SECONDS, 36.0);
        assert_eq!(DEMO_NARRATION.len(), FULL_NARRATION.len());
    }

    #[test]
    fn the_brief_script_has_two_core_lines_over_twelve_seconds() {
        assert_eq!(BRIEF_NARRATION.len(), 2);
        assert_eq!(BRIEF_DEMO_DURATION_SECONDS, 12.0);
        let mut previous = -1.0;
        for line in BRIEF_NARRATION {
            assert!(line.at_seconds > previous);
            assert!(line.at_seconds < BRIEF_DEMO_DURATION_SECONDS);
            previous = line.at_seconds;
            assert!(!line.text.trim().is_empty());
            assert!(line.text.chars().count() <= 24);
        }
    }

    #[test]
    fn the_biceps_curl_has_seven_independent_lines_and_a_two_line_brief() {
        assert_eq!(BICEPS_CURL_FULL_NARRATION.len(), 7);
        assert_eq!(BICEPS_CURL_BRIEF_NARRATION.len(), 2);
        let mut previous = -1.0;
        for line in BICEPS_CURL_FULL_NARRATION {
            assert!(line.at_seconds > previous);
            previous = line.at_seconds;
            assert!(line.at_seconds < DEMO_DURATION_SECONDS);
            assert!(!line.text.trim().is_empty());
            assert!(
                line.text.chars().count() <= 24,
                "spoken line is too long: {}",
                line.text
            );
        }
        for brief in BICEPS_CURL_BRIEF_NARRATION {
            assert!(
                BICEPS_CURL_FULL_NARRATION
                    .iter()
                    .any(|full| full.text == brief.text),
                "brief curl line must reuse the full wording: {}",
                brief.text
            );
        }
        // The curl script must not silently reuse squat sentences.
        assert!(
            BICEPS_CURL_FULL_NARRATION
                .iter()
                .all(|line| !FULL_NARRATION.iter().any(|squat| squat.text == line.text))
        );
    }

    #[test]
    fn biceps_curl_narration_avoids_absolute_and_medical_wording() {
        for line in BICEPS_CURL_FULL_NARRATION {
            for banned in ["标准", "错误", "不达标", "诊断", "治疗", "处方", "医疗"]
            {
                assert!(
                    !line.text.contains(banned),
                    "{:?} contains {banned}",
                    line.text
                );
            }
        }
    }

    #[test]
    fn the_standing_press_has_seven_independent_lines_and_a_two_line_brief() {
        assert_eq!(STANDING_PRESS_FULL_NARRATION.len(), 7);
        assert_eq!(STANDING_PRESS_BRIEF_NARRATION.len(), 2);
        let mut previous = -1.0;
        for line in STANDING_PRESS_FULL_NARRATION {
            assert!(line.at_seconds > previous);
            previous = line.at_seconds;
            assert!(line.at_seconds < DEMO_DURATION_SECONDS);
            assert!(!line.text.trim().is_empty());
            assert!(
                line.text.chars().count() <= 24,
                "spoken line is too long: {}",
                line.text
            );
        }
        for brief in STANDING_PRESS_BRIEF_NARRATION {
            assert!(
                STANDING_PRESS_FULL_NARRATION
                    .iter()
                    .any(|full| full.text == brief.text),
                "brief press line must reuse the full wording: {}",
                brief.text
            );
        }
        // The press script must not silently reuse squat or curl sentences.
        for line in STANDING_PRESS_FULL_NARRATION {
            assert!(!FULL_NARRATION.iter().any(|squat| squat.text == line.text));
            assert!(
                !BICEPS_CURL_FULL_NARRATION
                    .iter()
                    .any(|curl| curl.text == line.text)
            );
        }
    }

    #[test]
    fn standing_press_narration_avoids_absolute_and_medical_wording() {
        for line in STANDING_PRESS_FULL_NARRATION {
            for banned in ["标准", "错误", "不达标", "诊断", "治疗", "处方", "医疗"]
            {
                assert!(
                    !line.text.contains(banned),
                    "{:?} contains {banned}",
                    line.text
                );
            }
        }
    }

    #[test]
    fn the_reverse_lunge_has_seven_independent_lines_and_a_two_line_brief() {
        assert_eq!(REVERSE_LUNGE_FULL_NARRATION.len(), 7);
        assert_eq!(REVERSE_LUNGE_BRIEF_NARRATION.len(), 2);
        let mut previous = -1.0;
        for line in REVERSE_LUNGE_FULL_NARRATION {
            assert!(line.at_seconds > previous);
            previous = line.at_seconds;
            assert!(line.at_seconds < DEMO_DURATION_SECONDS);
            assert!(!line.text.trim().is_empty());
            assert!(
                line.text.chars().count() <= 24,
                "spoken line is too long: {}",
                line.text
            );
        }
        for brief in REVERSE_LUNGE_BRIEF_NARRATION {
            assert!(
                REVERSE_LUNGE_FULL_NARRATION
                    .iter()
                    .any(|full| full.text == brief.text),
                "brief lunge line must reuse the full wording: {}",
                brief.text
            );
        }
        // The lunge script must not silently reuse another movement's copy.
        for line in REVERSE_LUNGE_FULL_NARRATION {
            assert!(!FULL_NARRATION.iter().any(|other| other.text == line.text));
            assert!(
                !BICEPS_CURL_FULL_NARRATION
                    .iter()
                    .any(|other| other.text == line.text)
            );
            assert!(
                !STANDING_PRESS_FULL_NARRATION
                    .iter()
                    .any(|other| other.text == line.text)
            );
        }
        for line in REVERSE_LUNGE_FULL_NARRATION {
            for banned in ["标准", "错误", "不达标", "诊断", "治疗", "处方", "医疗"]
            {
                assert!(
                    !line.text.contains(banned),
                    "{:?} contains {banned}",
                    line.text
                );
            }
        }
    }

    #[test]
    fn the_lateral_raise_has_seven_independent_lines_and_a_two_line_brief() {
        assert_eq!(LATERAL_RAISE_FULL_NARRATION.len(), 7);
        assert_eq!(LATERAL_RAISE_BRIEF_NARRATION.len(), 2);
        let mut previous = -1.0;
        for line in LATERAL_RAISE_FULL_NARRATION {
            assert!(line.at_seconds > previous);
            previous = line.at_seconds;
            assert!(line.at_seconds < DEMO_DURATION_SECONDS);
            assert!(!line.text.trim().is_empty());
            assert!(
                line.text.chars().count() <= 24,
                "spoken line is too long: {}",
                line.text
            );
        }
        for brief in LATERAL_RAISE_BRIEF_NARRATION {
            assert!(
                LATERAL_RAISE_FULL_NARRATION
                    .iter()
                    .any(|full| full.text == brief.text),
                "brief raise line must reuse the full wording: {}",
                brief.text
            );
        }
        for line in LATERAL_RAISE_FULL_NARRATION {
            assert!(!FULL_NARRATION.iter().any(|other| other.text == line.text));
            assert!(
                !BICEPS_CURL_FULL_NARRATION
                    .iter()
                    .any(|other| other.text == line.text)
            );
            assert!(
                !STANDING_PRESS_FULL_NARRATION
                    .iter()
                    .any(|other| other.text == line.text)
            );
            assert!(
                !REVERSE_LUNGE_FULL_NARRATION
                    .iter()
                    .any(|other| other.text == line.text)
            );
            for banned in ["标准", "错误", "不达标", "诊断", "治疗", "处方", "医疗"]
            {
                assert!(
                    !line.text.contains(banned),
                    "{:?} contains {banned}",
                    line.text
                );
            }
        }
    }

    #[test]
    fn brief_lines_reuse_the_full_script_text_verbatim() {
        // The same sentence must never be written twice: every brief line
        // appears word for word in the full script.
        for brief in BRIEF_NARRATION {
            assert!(
                FULL_NARRATION.iter().any(|full| full.text == brief.text),
                "brief line not present in the full script: {}",
                brief.text
            );
        }
    }

    #[test]
    fn the_subtitle_is_always_the_sentence_that_was_just_spoken() {
        let mut narration = DemoNarration::new(BRIEF_NARRATION);
        for line in BRIEF_NARRATION {
            let step = narration.advance(line.at_seconds, 2.0);
            assert_eq!(step.speech.map(|spoken| spoken.text), Some(line.text));
            assert_eq!(step.subtitle, Some(line.text));
            assert_eq!(narration.subtitle(), Some(line.text));
            assert_eq!(narration.current_line(), Some(line));
        }
    }

    #[test]
    fn a_stale_line_is_still_shown_as_a_subtitle_but_not_spoken() {
        // A slow voice cold start must never hide the caption: the user can
        // still read along in silence. The newest due line (0.8 s here, with
        // 9 s already elapsed) is older than the lateness budget, so it is
        // dropped from speech but kept as the caption.
        let mut narration = DemoNarration::new(FULL_NARRATION);
        let step = narration.advance(9.0, 0.5);
        assert_eq!(
            step.speech, None,
            "a line older than the lateness budget is dropped from speech"
        );
        assert_eq!(step.subtitle, Some(FULL_NARRATION[1].text));
        assert_eq!(narration.subtitle(), Some(FULL_NARRATION[1].text));
    }

    #[test]
    fn clear_removes_the_caption_for_skip_and_escape() {
        let mut narration = DemoNarration::new(FULL_NARRATION);
        narration.advance(5.8, 2.0);
        assert!(narration.subtitle().is_some());
        narration.clear();
        assert_eq!(narration.subtitle(), None);
        // No new line is announced without the timeline advancing.
        let step = narration.advance(5.8, 2.0);
        assert_eq!(step.subtitle, None);
        assert_eq!(step.speech, None);
    }

    #[test]
    fn restart_clears_the_caption_and_replays_from_the_first_line() {
        let mut narration = DemoNarration::new(FULL_NARRATION);
        narration.advance(30.8, 2.0);
        narration.restart();
        assert_eq!(narration.subtitle(), None);
        let step = narration.advance(0.8, 2.0);
        assert_eq!(step.subtitle, Some(FULL_NARRATION[0].text));
    }

    #[test]
    fn switching_script_starts_the_new_one_and_clears_the_caption() {
        let mut narration = DemoNarration::new(BRIEF_NARRATION);
        narration.advance(5.8, 2.0);
        assert!(!narration.is_playing_script(FULL_NARRATION));
        narration.set_script(FULL_NARRATION);
        assert!(narration.is_playing_script(FULL_NARRATION));
        assert_eq!(narration.subtitle(), None);
    }
}

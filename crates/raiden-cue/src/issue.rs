//! The four live issues the workout screen is allowed to surface.
//!
//! The variant order is the arbitration order. [`LiveIssue::ALL`] is sorted
//! from the most important issue to the least important one, and every
//! arbitration path uses that single list instead of repeating a priority
//! table.

use std::fmt;

use raiden_exercise::ExerciseId;

/// A problem detected from the current pose / rep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LiveIssue {
    /// The body left the frame; nothing else can be judged reliably.
    FullBodyLost,
    /// The lowering phase was shorter than the configured tempo.
    DescentTooFast,
    /// The knees drifted towards the midline during the bottom part.
    KneeInward,
    /// The rep did not reach the configured depth.
    ShallowDepth,
}

impl LiveIssue {
    /// All issues, most important first.
    pub const ALL: [Self; 4] = [
        Self::FullBodyLost,
        Self::DescentTooFast,
        Self::KneeInward,
        Self::ShallowDepth,
    ];

    /// 0 is the highest priority.
    pub const fn priority(self) -> u8 {
        match self {
            Self::FullBodyLost => 0,
            Self::DescentTooFast => 1,
            Self::KneeInward => 2,
            Self::ShallowDepth => 3,
        }
    }

    /// A short, non-judgemental label for the UI and the speech path.
    ///
    /// This is the goblet-squat wording, kept for the pre-#40 call sites.
    /// Exercise-aware screens should use [`Self::text_zh_for`] so the same
    /// priority class speaks the current movement's copy.
    pub const fn text_zh(self) -> &'static str {
        match self {
            Self::FullBodyLost => "看不到完整身体了：请让肩膀、髋部、膝盖和脚踝重新回到画面。",
            Self::DescentTooFast => "这次下放有点快，下一次试着数两秒慢慢下。",
            Self::KneeInward => "膝盖有点向内靠，留意让膝盖朝向脚尖。",
            Self::ShallowDepth => "这次还可以再坐低一点，在稳定前提下慢慢加深。",
        }
    }

    /// Non-judgemental cue copy for `exercise`.
    ///
    /// The four priority classes and their order never change; only the words
    /// follow the movement. The biceps curl maps its tempo / upper-arm drift /
    /// amplitude issues onto the same classes, the standing press maps its
    /// tempo / left-right height / amplitude issues onto them, and everything
    /// not yet delivered keeps the goblet-squat wording.
    pub const fn text_zh_for(self, exercise: ExerciseId) -> &'static str {
        match (exercise, self) {
            (ExerciseId::BicepsCurl, Self::FullBodyLost) => {
                "看不到完整身体了：请退后半步，让肩膀、肘部和手腕重新回到画面。"
            }
            (ExerciseId::BicepsCurl, Self::DescentTooFast) => {
                "这次弯举有点快，下一次试着慢慢放下。"
            }
            (ExerciseId::BicepsCurl, Self::KneeInward) => {
                "上臂有点向前移，留意让肘部贴近身体两侧。"
            }
            (ExerciseId::BicepsCurl, Self::ShallowDepth) => {
                "这次弯举还可以再收紧一点，在舒适范围内把动作做完整。"
            }
            (ExerciseId::StandingPress, Self::FullBodyLost) => {
                "看不到完整身体了：请退后半步，让肩膀、手臂和手腕重新回到画面。"
            }
            (ExerciseId::StandingPress, Self::DescentTooFast) => {
                "这次推举有点快，下一次试着慢慢放下。"
            }
            (ExerciseId::StandingPress, Self::KneeInward) => {
                "左右手的高度有点不一样，留意让两侧一起向上推。"
            }
            (ExerciseId::StandingPress, Self::ShallowDepth) => {
                "这次推举还可以再举高一点，在舒适范围内把手臂伸展开。"
            }
            (ExerciseId::ReverseLunge, Self::FullBodyLost) => {
                "看不到完整身体了：请退后半步，让肩膀、髋部、前膝和双脚重新回到画面。"
            }
            (ExerciseId::ReverseLunge, Self::DescentTooFast) => {
                "这次下蹲有点快，下一次试着慢慢下蹲、再慢慢起身。"
            }
            (ExerciseId::ReverseLunge, Self::KneeInward) => {
                "前腿膝盖有点向内靠，留意让前膝朝向脚尖。"
            }
            (ExerciseId::ReverseLunge, Self::ShallowDepth) => {
                "这次前腿还可以再弯深一点，在稳定前提下慢慢往下坐。"
            }
            (ExerciseId::LateralRaise, Self::FullBodyLost) => {
                "看不到完整身体了：请退后半步，让肩膀、手臂和耳朵重新回到画面。"
            }
            (ExerciseId::LateralRaise, Self::DescentTooFast) => {
                "这次抬臂有点快，下一次试着慢慢抬起、再慢慢放下。"
            }
            (ExerciseId::LateralRaise, Self::KneeInward) => {
                "抬臂时肩膀有点向耳朵靠拢，留意让肩膀保持放松。"
            }
            (ExerciseId::LateralRaise, Self::ShallowDepth) => {
                "这次侧平举还可以再抬高一点，在舒适范围内抬到接近肩高。"
            }
            (ExerciseId::Custom(_), Self::FullBodyLost) => {
                "全身请保持在画面内：请让肩膀、髋部、膝盖和脚踝都留在画面里。"
            }
            (ExerciseId::Custom(_), Self::DescentTooFast) => {
                "节奏偏快，试着放慢控制，把动作做完整。"
            }
            (ExerciseId::Custom(_), Self::KneeInward) => {
                "动作起落还可以更贴近示范曲线，试着跟随 3D 示范的节奏。"
            }
            (ExerciseId::Custom(_), Self::ShallowDepth) => "动作幅度略小，可以再充分一点。",
            _ => self.text_zh(),
        }
    }
}

impl fmt::Display for LiveIssue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::FullBodyLost => "全身失框",
            Self::DescentTooFast => "下放过快",
            Self::KneeInward => "膝盖内扣",
            Self::ShallowDepth => "深度不足",
        })
    }
}

/// A compact set of issues detected in one frame or one finished rep.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IssueFlags(u8);

impl IssueFlags {
    pub const fn empty() -> Self {
        Self(0)
    }

    pub fn insert(&mut self, issue: LiveIssue) {
        self.0 |= 1 << issue.priority();
    }

    pub fn contains(self, issue: LiveIssue) -> bool {
        self.0 & (1 << issue.priority()) != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Highest-priority issue in the set.
    pub fn highest(self) -> Option<LiveIssue> {
        LiveIssue::ALL
            .into_iter()
            .find(|issue| self.contains(*issue))
    }

    /// Iterates from highest to lowest priority.
    pub fn iter(self) -> impl Iterator<Item = LiveIssue> {
        LiveIssue::ALL
            .into_iter()
            .filter(move |issue| self.contains(*issue))
    }
}

impl FromIterator<LiveIssue> for IssueFlags {
    fn from_iter<T: IntoIterator<Item = LiveIssue>>(iter: T) -> Self {
        let mut flags = Self::empty();
        for issue in iter {
            flags.insert(issue);
        }
        flags
    }
}

impl Extend<LiveIssue> for IssueFlags {
    fn extend<T: IntoIterator<Item = LiveIssue>>(&mut self, iter: T) {
        for issue in iter {
            self.insert(issue);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_biceps_curl_keeps_the_global_priority_but_speaks_its_own_copy() {
        for issue in LiveIssue::ALL {
            let squat = issue.text_zh_for(ExerciseId::GobletSquat);
            let curl = issue.text_zh_for(ExerciseId::BicepsCurl);
            assert_eq!(squat, issue.text_zh());
            assert!(!curl.trim().is_empty());
            if issue != LiveIssue::FullBodyLost {
                assert_ne!(squat, curl);
            }
        }
        assert!(
            LiveIssue::KneeInward
                .text_zh_for(ExerciseId::BicepsCurl)
                .contains("上臂")
        );
        assert!(
            LiveIssue::ShallowDepth
                .text_zh_for(ExerciseId::BicepsCurl)
                .contains("收紧")
        );
    }

    #[test]
    fn the_standing_press_keeps_the_global_priority_but_speaks_its_own_copy() {
        for issue in LiveIssue::ALL {
            let squat = issue.text_zh_for(ExerciseId::GobletSquat);
            let press = issue.text_zh_for(ExerciseId::StandingPress);
            assert_eq!(squat, issue.text_zh());
            assert!(!press.trim().is_empty());
            if issue != LiveIssue::FullBodyLost {
                assert_ne!(squat, press);
            }
        }
        for issue in LiveIssue::ALL {
            assert_ne!(
                issue.text_zh_for(ExerciseId::BicepsCurl),
                issue.text_zh_for(ExerciseId::StandingPress),
                "{issue} must follow the movement"
            );
        }
        assert!(
            LiveIssue::KneeInward
                .text_zh_for(ExerciseId::StandingPress)
                .contains("两侧")
        );
        assert!(
            LiveIssue::ShallowDepth
                .text_zh_for(ExerciseId::StandingPress)
                .contains("举高")
        );
    }

    #[test]
    fn the_reverse_lunge_keeps_the_global_priority_but_speaks_its_own_copy() {
        for issue in LiveIssue::ALL {
            let squat = issue.text_zh_for(ExerciseId::GobletSquat);
            let lunge = issue.text_zh_for(ExerciseId::ReverseLunge);
            assert_eq!(squat, issue.text_zh());
            assert!(!lunge.trim().is_empty());
            if issue != LiveIssue::FullBodyLost {
                assert_ne!(squat, lunge);
                assert_ne!(
                    issue.text_zh_for(ExerciseId::BicepsCurl),
                    lunge,
                    "{issue} must follow the movement"
                );
                assert_ne!(
                    issue.text_zh_for(ExerciseId::StandingPress),
                    lunge,
                    "{issue} must follow the movement"
                );
            }
        }
        assert!(
            LiveIssue::KneeInward
                .text_zh_for(ExerciseId::ReverseLunge)
                .contains("前膝")
        );
        assert!(
            LiveIssue::ShallowDepth
                .text_zh_for(ExerciseId::ReverseLunge)
                .contains("前腿")
        );
        assert!(
            LiveIssue::DescentTooFast
                .text_zh_for(ExerciseId::ReverseLunge)
                .contains("下蹲")
        );
    }

    #[test]
    fn the_lateral_raise_keeps_the_global_priority_but_speaks_its_own_copy() {
        for issue in LiveIssue::ALL {
            let squat = issue.text_zh_for(ExerciseId::GobletSquat);
            let raise = issue.text_zh_for(ExerciseId::LateralRaise);
            assert_eq!(squat, issue.text_zh());
            assert!(!raise.trim().is_empty());
            if issue != LiveIssue::FullBodyLost {
                assert_ne!(squat, raise);
                assert_ne!(
                    issue.text_zh_for(ExerciseId::BicepsCurl),
                    raise,
                    "{issue} must follow the movement"
                );
                assert_ne!(
                    issue.text_zh_for(ExerciseId::ReverseLunge),
                    raise,
                    "{issue} must follow the movement"
                );
            }
        }
        assert!(
            LiveIssue::KneeInward
                .text_zh_for(ExerciseId::LateralRaise)
                .contains("肩膀")
        );
        assert!(
            LiveIssue::ShallowDepth
                .text_zh_for(ExerciseId::LateralRaise)
                .contains("肩高")
        );
        assert!(
            LiveIssue::DescentTooFast
                .text_zh_for(ExerciseId::LateralRaise)
                .contains("抬臂")
        );
    }

    #[test]
    fn a_custom_exercise_keeps_the_global_priority_and_speaks_gentle_generic_copy() {
        let custom = ExerciseId::custom("demo_move").expect("valid custom id");
        let full_body = LiveIssue::FullBodyLost.text_zh_for(custom);
        let fast = LiveIssue::DescentTooFast.text_zh_for(custom);
        let amplitude = LiveIssue::ShallowDepth.text_zh_for(custom);
        assert!(full_body.contains("全身请保持在画面内"));
        assert!(fast.contains("节奏偏快，试着放慢控制"));
        assert!(amplitude.contains("动作幅度略小"));
        for issue in LiveIssue::ALL {
            let text = issue.text_zh_for(custom);
            assert!(!text.trim().is_empty());
            for banned in ["标准", "错误", "不达标", "诊断", "治疗", "处方", "医疗"]
            {
                assert!(!text.contains(banned), "{text:?} contains {banned}");
            }
        }
    }

    #[test]
    fn every_cue_text_stays_gentle() {
        for exercise in ExerciseId::ALL {
            for issue in LiveIssue::ALL {
                let text = issue.text_zh_for(exercise);
                for banned in ["标准", "错误", "不达标", "诊断", "治疗", "处方", "医疗"]
                {
                    assert!(!text.contains(banned), "{text:?} contains {banned}");
                }
            }
        }
    }
}

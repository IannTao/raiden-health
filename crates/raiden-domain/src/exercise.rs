/// The exercise supported by the MVP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exercise {
    /// Dumbbell goblet squat.
    GobletSquat,
}

impl Exercise {
    /// The only exercise available in the first release.
    pub const CURRENT: Self = Self::GobletSquat;

    /// User-facing Chinese name. Kept in the domain so tests and future
    /// screens use one shared term.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::GobletSquat => "哑铃高脚杯深蹲",
        }
    }

    /// One-line description used on the home screen.
    pub const fn short_description(self) -> &'static str {
        match self {
            Self::GobletSquat => "双手托住一只哑铃，在稳定的下蹲与起身中练习下肢力量。",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_exercise_has_a_chinese_name() {
        assert_eq!(Exercise::CURRENT.display_name(), "哑铃高脚杯深蹲");
        assert!(!Exercise::CURRENT.short_description().is_empty());
    }
}

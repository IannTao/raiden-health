//! The safety-gate clauses in one place.
//!
//! The gate requires the user to read them before training; the settings
//! centre's 「安全与关于」 group lets them read the same text again without
//! touching the acknowledgement. Keeping a single array is what makes the
//! read-only review and the gate impossible to drift apart.

/// One numbered safety clause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SafetyClause {
    /// Two-digit display index (`01`, `02`, `03`).
    pub index: &'static str,
    /// Body shown on the gate and in the read-only review.
    pub body: &'static str,
}

/// The three clauses shipped by this build, in display order.
pub const SAFETY_CLAUSES: [SafetyClause; 3] = [
    SafetyClause {
        index: "01",
        body: "本应用只提供一般健身动作示范与练习提示，\
               不构成医疗建议、诊断或治疗方案。",
    },
    SafetyClause {
        index: "02",
        body: "孕期，或存在膝、髋、腰伤及疼痛不适的人群，\
               请勿使用本应用；如有基础疾病，请先咨询医生。",
    },
    SafetyClause {
        index: "03",
        body: "训练中若感到疼痛、眩晕、胸闷或呼吸异常，\
               请立即停止，并视情况寻求专业帮助。",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_clause_is_numbered_and_has_body_copy() {
        for (position, clause) in SAFETY_CLAUSES.iter().enumerate() {
            assert_eq!(clause.index, format!("{:02}", position + 1));
            assert!(!clause.body.trim().is_empty());
        }
    }

    #[test]
    fn the_clauses_still_carry_the_pain_stop_and_medical_scope_lines() {
        let all: String = SAFETY_CLAUSES.iter().map(|clause| clause.body).collect();
        assert!(all.contains("不构成医疗建议"));
        assert!(all.contains("请立即停止"));
        assert!(all.contains("请先咨询医生"));
    }
}

use std::fmt;

/// Why a safety-gate confirmation was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateError {
    /// The user has not explicitly ticked the confirmation checkbox yet.
    ConfirmationRequired,
}

impl fmt::Display for GateError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConfirmationRequired => {
                formatter.write_str("the safety confirmation must be checked first")
            }
        }
    }
}

impl std::error::Error for GateError {}

/// State machine for the safety gate.
///
/// Two facts are tracked separately:
///
/// * `confirmation_checked` is the checkbox draft on the safety-gate screen.
/// * `acknowledged` is the persisted permission to enter the training home.
///
/// Only [`SafetyGate::confirm`] can move from locked to acknowledged, and it
/// refuses while the checkbox is unchecked. A restored acknowledgement skips
/// the checkbox on later launches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SafetyGate {
    acknowledged: bool,
    confirmation_checked: bool,
}

impl SafetyGate {
    /// A brand-new gate: no acknowledgement and an unchecked checkbox.
    pub const fn locked() -> Self {
        Self {
            acknowledged: false,
            confirmation_checked: false,
        }
    }

    /// Restores the persisted acknowledgement flag.
    pub const fn restored(acknowledged: bool) -> Self {
        Self {
            acknowledged,
            confirmation_checked: false,
        }
    }

    /// Whether the user may enter the home screen and start a workout.
    pub const fn is_acknowledged(self) -> bool {
        self.acknowledged
    }

    /// Whether the checkbox is currently ticked.
    pub const fn is_confirmation_checked(self) -> bool {
        self.confirmation_checked
    }

    /// Updates the checkbox draft. This never acknowledges the gate by itself.
    pub fn set_confirmation_checked(&mut self, checked: bool) {
        self.confirmation_checked = checked;
    }

    /// Acknowledges the gate if the checkbox is ticked.
    ///
    /// Calling this on an already-acknowledged gate is a harmless no-op so
    /// retries after a failed save cannot lock the user out.
    pub fn confirm(&mut self) -> Result<(), GateError> {
        if self.acknowledged {
            return Ok(());
        }
        if !self.confirmation_checked {
            return Err(GateError::ConfirmationRequired);
        }
        self.acknowledged = true;
        Ok(())
    }

    /// The single source of truth for "can start a workout".
    pub const fn can_start_workout(self) -> bool {
        self.acknowledged
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_gate_is_locked_and_unchecked() {
        let gate = SafetyGate::locked();
        assert!(!gate.is_acknowledged());
        assert!(!gate.is_confirmation_checked());
        assert!(!gate.can_start_workout());
    }

    #[test]
    fn confirming_without_checking_is_refused() {
        let mut gate = SafetyGate::locked();
        assert_eq!(gate.confirm(), Err(GateError::ConfirmationRequired));
        assert!(!gate.can_start_workout());
    }

    #[test]
    fn checking_then_confirming_unlocks_the_gate() {
        let mut gate = SafetyGate::locked();
        gate.set_confirmation_checked(true);
        assert!(gate.confirm().is_ok());
        assert!(gate.is_acknowledged());
        assert!(gate.can_start_workout());
    }

    #[test]
    fn unchecking_before_confirming_keeps_the_gate_locked() {
        let mut gate = SafetyGate::locked();
        gate.set_confirmation_checked(true);
        gate.set_confirmation_checked(false);
        assert_eq!(gate.confirm(), Err(GateError::ConfirmationRequired));
        assert!(!gate.can_start_workout());
    }

    #[test]
    fn a_restored_acknowledgement_can_start_without_a_new_checkbox() {
        let gate = SafetyGate::restored(true);
        assert!(!gate.is_confirmation_checked());
        assert!(gate.can_start_workout());
    }

    #[test]
    fn a_restored_decline_stays_locked() {
        let gate = SafetyGate::restored(false);
        assert!(!gate.can_start_workout());
    }

    #[test]
    fn confirming_twice_is_idempotent() {
        let mut gate = SafetyGate::locked();
        gate.set_confirmation_checked(true);
        assert!(gate.confirm().is_ok());
        assert!(gate.confirm().is_ok());
        assert!(gate.can_start_workout());
    }
}

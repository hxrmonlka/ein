use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalRequirement {
    NotRequired,
    Required(ApprovalReason),
}

impl ApprovalRequirement {
    pub const fn is_required(&self) -> bool {
        matches!(self, Self::Required(_))
    }

    pub const fn reason(&self) -> Option<ApprovalReason> {
        match self {
            Self::NotRequired => None,
            Self::Required(reason) => Some(*reason),
        }
    }
}

impl fmt::Display for ApprovalRequirement {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRequired => formatter.write_str("no approval"),
            Self::Required(reason) => write!(formatter, "{reason} approval"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalReason {
    StorageDestruction,
    SystemChange,
    OperatorRequested,
}

impl ApprovalReason {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::StorageDestruction => "storage-destruction",
            Self::SystemChange => "system-change",
            Self::OperatorRequested => "operator-requested",
        }
    }
}

impl fmt::Display for ApprovalReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The operator's decision for a required approval. Recording a decision
/// is a domain transition, not an authentication or authorization act.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalDecision {
    Granted,
    Rejected,
}

impl ApprovalDecision {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Granted => "granted",
            Self::Rejected => "rejected",
        }
    }
}

impl fmt::Display for ApprovalDecision {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ApprovalTransitionError {
    #[error("this plan does not require approval")]
    NotRequired,
    #[error("approval was already recorded as {decision}")]
    AlreadyRecorded { decision: ApprovalDecision },
    #[error("this plan requires {required} approval, but the decision names {supplied}")]
    ReasonMismatch {
        required: ApprovalReason,
        supplied: ApprovalReason,
    },
}

/// The approval state of a plan execution. A state carrying a reason
/// always carries the exact reason of the requirement it was created
/// from, so the decision can never drift onto a different approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalState {
    NotRequired,
    Pending(ApprovalReason),
    Granted(ApprovalReason),
    Rejected(ApprovalReason),
}

impl ApprovalState {
    pub const fn requirement(&self) -> ApprovalRequirement {
        match self {
            Self::NotRequired => ApprovalRequirement::NotRequired,
            Self::Pending(reason) | Self::Granted(reason) | Self::Rejected(reason) => {
                ApprovalRequirement::Required(*reason)
            }
        }
    }

    pub const fn permits_execution(&self) -> bool {
        matches!(self, Self::NotRequired | Self::Granted(_))
    }

    pub fn record(
        self,
        reason: ApprovalReason,
        decision: ApprovalDecision,
    ) -> Result<Self, ApprovalTransitionError> {
        match self {
            Self::NotRequired => Err(ApprovalTransitionError::NotRequired),
            Self::Granted(_) => Err(ApprovalTransitionError::AlreadyRecorded {
                decision: ApprovalDecision::Granted,
            }),
            Self::Rejected(_) => Err(ApprovalTransitionError::AlreadyRecorded {
                decision: ApprovalDecision::Rejected,
            }),
            Self::Pending(required) => {
                if required != reason {
                    return Err(ApprovalTransitionError::ReasonMismatch {
                        required,
                        supplied: reason,
                    });
                }
                Ok(match decision {
                    ApprovalDecision::Granted => Self::Granted(required),
                    ApprovalDecision::Rejected => Self::Rejected(required),
                })
            }
        }
    }
}

impl fmt::Display for ApprovalState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRequired => formatter.write_str("no approval"),
            Self::Pending(reason) => write!(formatter, "pending {reason} approval"),
            Self::Granted(reason) => write!(formatter, "granted {reason} approval"),
            Self::Rejected(reason) => write!(formatter, "rejected {reason} approval"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_reasons_are_stable() {
        assert_eq!(
            ApprovalReason::StorageDestruction.as_str(),
            "storage-destruction"
        );
        assert_eq!(ApprovalReason::SystemChange.as_str(), "system-change");
        assert_eq!(
            ApprovalReason::OperatorRequested.as_str(),
            "operator-requested"
        );
    }

    #[test]
    fn requirement_exposes_its_reason() {
        assert!(!ApprovalRequirement::NotRequired.is_required());
        assert_eq!(ApprovalRequirement::NotRequired.reason(), None);

        let required = ApprovalRequirement::Required(ApprovalReason::StorageDestruction);
        assert!(required.is_required());
        assert_eq!(required.reason(), Some(ApprovalReason::StorageDestruction));
    }

    #[test]
    fn decisions_are_stable() {
        assert_eq!(ApprovalDecision::Granted.as_str(), "granted");
        assert_eq!(ApprovalDecision::Rejected.as_str(), "rejected");
    }

    #[test]
    fn pending_state_retains_its_requirement() {
        for reason in [
            ApprovalReason::StorageDestruction,
            ApprovalReason::SystemChange,
            ApprovalReason::OperatorRequested,
        ] {
            let state = ApprovalState::Pending(reason);
            assert_eq!(state.requirement(), ApprovalRequirement::Required(reason));
            assert!(!state.permits_execution(), "{state}");
        }
    }

    #[test]
    fn not_required_state_keeps_normal_execution() {
        let state = ApprovalState::NotRequired;
        assert_eq!(state.requirement(), ApprovalRequirement::NotRequired);
        assert!(state.permits_execution());
        assert_eq!(state.to_string(), "no approval");
    }

    #[test]
    fn recording_a_grant_permits_execution_exactly_once() {
        let state = ApprovalState::Pending(ApprovalReason::SystemChange);
        let granted = state
            .record(ApprovalReason::SystemChange, ApprovalDecision::Granted)
            .unwrap();
        assert_eq!(
            granted,
            ApprovalState::Granted(ApprovalReason::SystemChange)
        );
        assert!(granted.permits_execution());
        assert_eq!(granted.to_string(), "granted system-change approval");
        assert_eq!(
            granted.requirement(),
            ApprovalRequirement::Required(ApprovalReason::SystemChange)
        );
        assert_eq!(
            granted.record(ApprovalReason::SystemChange, ApprovalDecision::Granted),
            Err(ApprovalTransitionError::AlreadyRecorded {
                decision: ApprovalDecision::Granted
            })
        );
        assert_eq!(
            granted.record(ApprovalReason::SystemChange, ApprovalDecision::Rejected),
            Err(ApprovalTransitionError::AlreadyRecorded {
                decision: ApprovalDecision::Granted
            })
        );
    }

    #[test]
    fn already_recorded_reports_the_stored_decision() {
        let granted = ApprovalState::Granted(ApprovalReason::OperatorRequested);
        for decision in [ApprovalDecision::Granted, ApprovalDecision::Rejected] {
            assert_eq!(
                granted.record(ApprovalReason::OperatorRequested, decision),
                Err(ApprovalTransitionError::AlreadyRecorded {
                    decision: ApprovalDecision::Granted
                }),
                "{decision}"
            );
        }
        let rejected = ApprovalState::Rejected(ApprovalReason::OperatorRequested);
        for decision in [ApprovalDecision::Granted, ApprovalDecision::Rejected] {
            assert_eq!(
                rejected.record(ApprovalReason::OperatorRequested, decision),
                Err(ApprovalTransitionError::AlreadyRecorded {
                    decision: ApprovalDecision::Rejected
                }),
                "{decision}"
            );
        }
    }

    #[test]
    fn recording_a_rejection_blocks_execution_exactly_once() {
        let state = ApprovalState::Pending(ApprovalReason::StorageDestruction);
        let rejected = state
            .record(
                ApprovalReason::StorageDestruction,
                ApprovalDecision::Rejected,
            )
            .unwrap();
        assert_eq!(
            rejected,
            ApprovalState::Rejected(ApprovalReason::StorageDestruction)
        );
        assert!(!rejected.permits_execution());
        assert_eq!(
            rejected.to_string(),
            "rejected storage-destruction approval"
        );
        assert_eq!(
            rejected.record(
                ApprovalReason::StorageDestruction,
                ApprovalDecision::Granted
            ),
            Err(ApprovalTransitionError::AlreadyRecorded {
                decision: ApprovalDecision::Rejected
            })
        );
    }

    #[test]
    fn mismatched_reasons_are_rejected() {
        let state = ApprovalState::Pending(ApprovalReason::StorageDestruction);
        for supplied in [
            ApprovalReason::SystemChange,
            ApprovalReason::OperatorRequested,
        ] {
            assert_eq!(
                state.record(supplied, ApprovalDecision::Granted),
                Err(ApprovalTransitionError::ReasonMismatch {
                    required: ApprovalReason::StorageDestruction,
                    supplied,
                }),
                "{supplied}"
            );
        }
        assert_eq!(
            state,
            ApprovalState::Pending(ApprovalReason::StorageDestruction)
        );
    }

    #[test]
    fn approval_cannot_be_recorded_without_a_requirement() {
        for reason in [
            ApprovalReason::StorageDestruction,
            ApprovalReason::SystemChange,
            ApprovalReason::OperatorRequested,
        ] {
            assert_eq!(
                ApprovalState::NotRequired.record(reason, ApprovalDecision::Granted),
                Err(ApprovalTransitionError::NotRequired),
                "{reason}"
            );
            assert_eq!(
                ApprovalState::NotRequired.record(reason, ApprovalDecision::Rejected),
                Err(ApprovalTransitionError::NotRequired),
                "{reason}"
            );
        }
    }

    #[test]
    fn approval_states_round_trip_through_json() {
        let states = [
            ApprovalState::NotRequired,
            ApprovalState::Pending(ApprovalReason::StorageDestruction),
            ApprovalState::Granted(ApprovalReason::SystemChange),
            ApprovalState::Rejected(ApprovalReason::OperatorRequested),
        ];
        for state in states {
            let json = serde_json::to_string(&state).unwrap();
            let parsed: ApprovalState = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, state, "{json}");
        }
        assert_eq!(
            serde_json::to_string(&ApprovalState::NotRequired).unwrap(),
            "\"not-required\""
        );
        assert_eq!(
            serde_json::to_string(&ApprovalState::Pending(ApprovalReason::SystemChange)).unwrap(),
            "{\"pending\":\"system-change\"}"
        );
        assert!(serde_json::from_str::<ApprovalState>("\"granted\"").is_err());
        assert!(serde_json::from_str::<ApprovalState>("{\"granted\":\"bogus\"}").is_err());
    }
}

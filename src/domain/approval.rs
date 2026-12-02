use serde::{Deserialize, Serialize};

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
}

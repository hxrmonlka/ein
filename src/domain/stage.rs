use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StageKind {
    PrepareStorage,
    InstallNixos,
    AdoptNixos,
    ActivateHomeManager,
}

impl StageKind {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::PrepareStorage => "prepare-storage",
            Self::InstallNixos => "install-nixos",
            Self::AdoptNixos => "adopt-nixos",
            Self::ActivateHomeManager => "activate-home-manager",
        }
    }

    pub const fn is_destructive(&self) -> bool {
        matches!(self, Self::PrepareStorage)
    }
}

impl fmt::Display for StageKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageStatus {
    NotStarted,
    Running,
    AwaitingVerification,
    Verified,
    Completed,
    Failed,
}

impl StageStatus {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::NotStarted => "not-started",
            Self::Running => "running",
            Self::AwaitingVerification => "awaiting-verification",
            Self::Verified => "verified",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }
}

impl fmt::Display for StageStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageFailure {
    detail: String,
}

impl StageFailure {
    pub fn new(detail: impl Into<String>) -> Self {
        Self {
            detail: detail.into(),
        }
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageResult {
    Success,
    Failure(StageFailure),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationFailure {
    detail: String,
}

impl VerificationFailure {
    pub fn new(detail: impl Into<String>) -> Self {
        Self {
            detail: detail.into(),
        }
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerificationResult {
    Passed,
    Failed(VerificationFailure),
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum StageTransitionError {
    #[error("cannot begin a stage that is {0}")]
    Begin(StageStatus),
    #[error("cannot record a result for a stage that is {0}")]
    Record(StageStatus),
    #[error("cannot record verification for a stage that is {0}")]
    Verify(StageStatus),
    #[error("cannot complete a stage that is {0}")]
    Complete(StageStatus),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stage {
    kind: StageKind,
    status: StageStatus,
    result: Option<StageResult>,
    verification: Option<VerificationResult>,
}

impl Stage {
    pub fn new(kind: StageKind) -> Self {
        Self {
            kind,
            status: StageStatus::NotStarted,
            result: None,
            verification: None,
        }
    }

    pub const fn kind(&self) -> StageKind {
        self.kind
    }

    pub const fn status(&self) -> StageStatus {
        self.status
    }

    pub const fn result(&self) -> Option<&StageResult> {
        self.result.as_ref()
    }

    pub const fn verification(&self) -> Option<&VerificationResult> {
        self.verification.as_ref()
    }

    pub fn begin(&mut self) -> Result<(), StageTransitionError> {
        if self.status != StageStatus::NotStarted {
            return Err(StageTransitionError::Begin(self.status));
        }
        self.status = StageStatus::Running;
        Ok(())
    }

    pub fn record(&mut self, result: StageResult) -> Result<(), StageTransitionError> {
        if self.status != StageStatus::Running {
            return Err(StageTransitionError::Record(self.status));
        }
        match result {
            StageResult::Success => self.status = StageStatus::AwaitingVerification,
            StageResult::Failure(_) => self.status = StageStatus::Failed,
        }
        self.result = Some(result);
        Ok(())
    }

    pub fn record_verification(
        &mut self,
        verification: VerificationResult,
    ) -> Result<(), StageTransitionError> {
        if self.status != StageStatus::AwaitingVerification {
            return Err(StageTransitionError::Verify(self.status));
        }
        match verification {
            VerificationResult::Passed => self.status = StageStatus::Verified,
            VerificationResult::Failed(_) => self.status = StageStatus::Failed,
        }
        self.verification = Some(verification);
        Ok(())
    }

    pub fn complete(&mut self) -> Result<(), StageTransitionError> {
        if self.status != StageStatus::Verified {
            return Err(StageTransitionError::Complete(self.status));
        }
        self.status = StageStatus::Completed;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage() -> Stage {
        Stage::new(StageKind::InstallNixos)
    }

    fn run_to_awaiting_verification() -> Stage {
        let mut stage = stage();
        stage.begin().unwrap();
        stage.record(StageResult::Success).unwrap();
        stage
    }

    #[test]
    fn stage_kinds_are_stable() {
        assert_eq!(StageKind::PrepareStorage.as_str(), "prepare-storage");
        assert_eq!(StageKind::InstallNixos.as_str(), "install-nixos");
        assert_eq!(StageKind::AdoptNixos.as_str(), "adopt-nixos");
        assert_eq!(
            StageKind::ActivateHomeManager.as_str(),
            "activate-home-manager"
        );
    }

    #[test]
    fn only_storage_preparation_is_destructive() {
        assert!(StageKind::PrepareStorage.is_destructive());
        assert!(!StageKind::InstallNixos.is_destructive());
        assert!(!StageKind::AdoptNixos.is_destructive());
        assert!(!StageKind::ActivateHomeManager.is_destructive());
    }

    #[test]
    fn new_stages_start_not_started() {
        let stage = stage();
        assert_eq!(stage.status(), StageStatus::NotStarted);
        assert!(stage.result().is_none());
        assert!(stage.verification().is_none());
    }

    #[test]
    fn successful_stages_require_verification_before_completion() {
        let mut stage = run_to_awaiting_verification();
        assert_eq!(stage.status(), StageStatus::AwaitingVerification);
        assert_eq!(stage.result(), Some(&StageResult::Success));

        assert_eq!(
            stage.complete(),
            Err(StageTransitionError::Complete(
                StageStatus::AwaitingVerification
            ))
        );

        stage
            .record_verification(VerificationResult::Passed)
            .unwrap();
        assert_eq!(stage.status(), StageStatus::Verified);
        assert_eq!(stage.verification(), Some(&VerificationResult::Passed));

        stage.complete().unwrap();
        assert_eq!(stage.status(), StageStatus::Completed);
    }

    #[test]
    fn failed_operations_reject_the_stage() {
        let mut stage = stage();
        stage.begin().unwrap();
        stage
            .record(StageResult::Failure(StageFailure::new(
                "partitioning failed",
            )))
            .unwrap();
        assert_eq!(stage.status(), StageStatus::Failed);
        assert_eq!(
            stage.result(),
            Some(&StageResult::Failure(StageFailure::new(
                "partitioning failed"
            )))
        );

        assert_eq!(
            stage.begin(),
            Err(StageTransitionError::Begin(StageStatus::Failed))
        );
        assert_eq!(
            stage.record(StageResult::Success),
            Err(StageTransitionError::Record(StageStatus::Failed))
        );
        assert_eq!(
            stage.record_verification(VerificationResult::Passed),
            Err(StageTransitionError::Verify(StageStatus::Failed))
        );
        assert_eq!(
            stage.complete(),
            Err(StageTransitionError::Complete(StageStatus::Failed))
        );
    }

    #[test]
    fn failed_verification_rejects_the_stage() {
        let mut stage = run_to_awaiting_verification();
        stage
            .record_verification(VerificationResult::Failed(VerificationFailure::new(
                "mount check failed",
            )))
            .unwrap();
        assert_eq!(stage.status(), StageStatus::Failed);
        assert_eq!(
            stage.verification(),
            Some(&VerificationResult::Failed(VerificationFailure::new(
                "mount check failed"
            )))
        );
        assert_eq!(
            stage.complete(),
            Err(StageTransitionError::Complete(StageStatus::Failed))
        );
    }

    #[test]
    fn transitions_out_of_order_are_rejected() {
        let mut stage = stage();
        assert_eq!(
            stage.record(StageResult::Success),
            Err(StageTransitionError::Record(StageStatus::NotStarted))
        );
        assert_eq!(
            stage.record_verification(VerificationResult::Passed),
            Err(StageTransitionError::Verify(StageStatus::NotStarted))
        );
        assert_eq!(
            stage.complete(),
            Err(StageTransitionError::Complete(StageStatus::NotStarted))
        );

        stage.begin().unwrap();
        assert_eq!(
            stage.begin(),
            Err(StageTransitionError::Begin(StageStatus::Running))
        );
        assert_eq!(
            stage.record_verification(VerificationResult::Passed),
            Err(StageTransitionError::Verify(StageStatus::Running))
        );
        assert_eq!(
            stage.complete(),
            Err(StageTransitionError::Complete(StageStatus::Running))
        );
    }

    #[test]
    fn completed_stages_accept_no_further_transitions() {
        let mut stage = run_to_awaiting_verification();
        stage
            .record_verification(VerificationResult::Passed)
            .unwrap();
        stage.complete().unwrap();

        assert_eq!(
            stage.begin(),
            Err(StageTransitionError::Begin(StageStatus::Completed))
        );
        assert_eq!(
            stage.record(StageResult::Success),
            Err(StageTransitionError::Record(StageStatus::Completed))
        );
    }
}

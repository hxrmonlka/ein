use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::approval::{
    ApprovalDecision, ApprovalReason, ApprovalRequirement, ApprovalState, ApprovalTransitionError,
};
use super::environment::EnvironmentKind;
use super::host::HostIdentity;
use super::stage::{
    Stage, StageKind, StageResult, StageStatus, StageTransitionError, VerificationResult,
};
use super::storage::StoragePreparationPlan;
use super::target::DeploymentTarget;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PlanError {
    #[error("serialized plan must contain an explicit storage field (null for none)")]
    MissingStorageField,
    #[error("{target} plans must not include storage preparation")]
    StorageNotAllowed { target: DeploymentTarget },
    #[error("{target} plans require {expected}, but the plan declares {actual}")]
    ApprovalMismatch {
        target: DeploymentTarget,
        expected: ApprovalReason,
        actual: ApprovalRequirement,
    },
    #[error("approval for {reason} is not applicable to this plan")]
    UnjustifiedApproval { reason: ApprovalReason },
    #[error("{environment} cannot deploy to {target}")]
    IncompatibleEnvironment {
        environment: EnvironmentKind,
        target: DeploymentTarget,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DeploymentPlanData")]
pub struct DeploymentPlan {
    host: HostIdentity,
    environment: EnvironmentKind,
    target: DeploymentTarget,
    approval: ApprovalRequirement,
    storage: Option<StoragePreparationPlan>,
    stages: Vec<StageKind>,
}

impl Serialize for DeploymentPlan {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;

        // Only the plan's intent is serialized. The stage list is derived
        // from target and storage by the validating constructor and is
        // recomputed on load, so a supplied stage list can never drift
        // from the intent it claims to describe.
        let mut state = serializer.serialize_struct("DeploymentPlan", 5)?;
        state.serialize_field("host", &self.host)?;
        state.serialize_field("environment", &self.environment)?;
        state.serialize_field("target", &self.target)?;
        state.serialize_field("approval", &self.approval)?;
        state.serialize_field("storage", &self.storage)?;
        state.end()
    }
}

impl DeploymentPlan {
    pub fn new(
        host: HostIdentity,
        environment: EnvironmentKind,
        target: DeploymentTarget,
        approval: ApprovalRequirement,
        storage: Option<StoragePreparationPlan>,
    ) -> Result<Self, PlanError> {
        if !environment.supports_target(&target) {
            return Err(PlanError::IncompatibleEnvironment {
                environment,
                target,
            });
        }
        if storage.is_some() && target != DeploymentTarget::NixosFreshInstall {
            return Err(PlanError::StorageNotAllowed { target });
        }

        let required_reason = match target {
            // Mode B switches the running system and always needs an
            // explicit approval before that happens.
            DeploymentTarget::NixosExistingAdoption => Some(ApprovalReason::SystemChange),
            // Storage preparation destroys existing partitions and
            // filesystems, so it is only representable alongside its
            // dedicated approval.
            DeploymentTarget::NixosFreshInstall if storage.is_some() => {
                Some(ApprovalReason::StorageDestruction)
            }
            _ => None,
        };
        match (required_reason, approval) {
            (Some(expected), actual) if actual != ApprovalRequirement::Required(expected) => {
                return Err(PlanError::ApprovalMismatch {
                    target,
                    expected,
                    actual: approval,
                });
            }
            (
                None,
                ApprovalRequirement::Required(
                    reason @ (ApprovalReason::StorageDestruction | ApprovalReason::SystemChange),
                ),
            ) => {
                return Err(PlanError::UnjustifiedApproval { reason });
            }
            _ => {}
        }

        let mut stages = Vec::new();
        if storage.is_some() {
            stages.push(StageKind::PrepareStorage);
        }
        stages.push(match target {
            DeploymentTarget::NixosFreshInstall => StageKind::InstallNixos,
            DeploymentTarget::NixosExistingAdoption => StageKind::AdoptNixos,
            DeploymentTarget::HomeManagerStandalone => StageKind::ActivateHomeManager,
        });

        Ok(Self {
            host,
            environment,
            target,
            approval,
            storage,
            stages,
        })
    }

    pub const fn host(&self) -> &HostIdentity {
        &self.host
    }

    pub const fn environment(&self) -> EnvironmentKind {
        self.environment
    }

    pub const fn target(&self) -> DeploymentTarget {
        self.target
    }

    pub const fn approval(&self) -> ApprovalRequirement {
        self.approval
    }

    pub const fn storage(&self) -> Option<&StoragePreparationPlan> {
        self.storage.as_ref()
    }

    pub fn stages(&self) -> &[StageKind] {
        &self.stages
    }

    pub fn into_progress(self) -> PlanProgress {
        PlanProgress::from_plan(&self)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeploymentPlanData {
    host: HostIdentity,
    environment: EnvironmentKind,
    target: DeploymentTarget,
    approval: ApprovalRequirement,
    #[serde(default, deserialize_with = "deserialize_some")]
    storage: Option<Option<StoragePreparationPlan>>,
}

/// Deserializes `T` and wraps it in an additional `Some`, so that an
/// absent field (which falls back to the outer `None` via `default`)
/// stays distinguishable from a present explicit `null` (`Some(None)`).
fn deserialize_some<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

impl TryFrom<DeploymentPlanData> for DeploymentPlan {
    type Error = PlanError;

    fn try_from(value: DeploymentPlanData) -> Result<Self, Self::Error> {
        let storage = match value.storage {
            Some(Some(storage)) => Some(storage),
            Some(None) => None,
            // An omitted storage key must never silently become "no
            // storage": the serialized format requires an explicit
            // field, with null for none.
            None => return Err(PlanError::MissingStorageField),
        };
        Self::new(
            value.host,
            value.environment,
            value.target,
            value.approval,
            storage,
        )
    }
}

impl fmt::Display for DeploymentPlan {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.host.name(), self.target)
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PlanProgressError {
    #[error("stage index {index} is out of range")]
    OutOfRange { index: usize },
    #[error("stage {index} cannot begin while stage {blocked} is {status}")]
    Blocked {
        index: usize,
        blocked: usize,
        status: StageStatus,
    },
    #[error(transparent)]
    Stage(#[from] StageTransitionError),
    #[error(transparent)]
    Approval(#[from] ApprovalTransitionError),
    #[error("approval for {reason} is pending and blocks stage execution")]
    ApprovalPending { reason: ApprovalReason },
    #[error("approval for {reason} was rejected and blocks stage execution")]
    ApprovalRejected { reason: ApprovalReason },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanProgress {
    approval: ApprovalState,
    stages: Vec<Stage>,
}

impl PlanProgress {
    pub fn from_plan(plan: &DeploymentPlan) -> Self {
        Self {
            approval: match plan.approval() {
                ApprovalRequirement::NotRequired => ApprovalState::NotRequired,
                ApprovalRequirement::Required(reason) => ApprovalState::Pending(reason),
            },
            stages: plan.stages().iter().map(|kind| Stage::new(*kind)).collect(),
        }
    }

    pub const fn approval(&self) -> ApprovalState {
        self.approval
    }

    pub const fn approval_requirement(&self) -> ApprovalRequirement {
        self.approval.requirement()
    }

    pub fn record_approval(
        &mut self,
        reason: ApprovalReason,
        decision: ApprovalDecision,
    ) -> Result<(), PlanProgressError> {
        self.approval = self.approval.record(reason, decision)?;
        Ok(())
    }

    pub fn stages(&self) -> &[Stage] {
        &self.stages
    }

    pub fn stage(&self, index: usize) -> Option<&Stage> {
        self.stages.get(index)
    }

    /// Returns the index of the next runnable stage: one that has not
    /// started while every predecessor is completed and the plan's
    /// required approval, if any, is granted. A stage that is running,
    /// awaiting verification, or failed blocks all later stages, and a
    /// pending or rejected approval blocks every stage, so none of them
    /// are ever presented as runnable.
    pub fn next_runnable(&self) -> Option<usize> {
        if !self.approval.permits_execution() {
            return None;
        }
        let blocked = self
            .stages
            .iter()
            .position(|stage| stage.status() != StageStatus::Completed)?;
        (self.stages[blocked].status() == StageStatus::NotStarted).then_some(blocked)
    }

    pub fn is_complete(&self) -> bool {
        self.stages
            .iter()
            .all(|stage| stage.status() == StageStatus::Completed)
    }

    pub fn begin(&mut self, index: usize) -> Result<(), PlanProgressError> {
        if index >= self.stages.len() {
            return Err(PlanProgressError::OutOfRange { index });
        }
        match self.approval {
            ApprovalState::Pending(reason) => {
                return Err(PlanProgressError::ApprovalPending { reason });
            }
            ApprovalState::Rejected(reason) => {
                return Err(PlanProgressError::ApprovalRejected { reason });
            }
            ApprovalState::NotRequired | ApprovalState::Granted(_) => {}
        }
        for (blocked, prior) in self.stages[..index].iter().enumerate() {
            if prior.status() != StageStatus::Completed {
                return Err(PlanProgressError::Blocked {
                    index,
                    blocked,
                    status: prior.status(),
                });
            }
        }
        self.stages[index].begin()?;
        Ok(())
    }

    pub fn record_result(
        &mut self,
        index: usize,
        result: StageResult,
    ) -> Result<(), PlanProgressError> {
        if index >= self.stages.len() {
            return Err(PlanProgressError::OutOfRange { index });
        }
        self.stages[index].record(result)?;
        Ok(())
    }

    pub fn record_verification(
        &mut self,
        index: usize,
        verification: VerificationResult,
    ) -> Result<(), PlanProgressError> {
        if index >= self.stages.len() {
            return Err(PlanProgressError::OutOfRange { index });
        }
        self.stages[index].record_verification(verification)?;
        Ok(())
    }

    pub fn complete(&mut self, index: usize) -> Result<(), PlanProgressError> {
        if index >= self.stages.len() {
            return Err(PlanProgressError::OutOfRange { index });
        }
        self.stages[index].complete()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::host::HostName;
    use super::super::stage::{StageFailure, VerificationFailure};
    use super::super::storage::{
        ByteSize, FilesystemKind, PartitionNumber, PartitionPlan, PlannedFilesystem, WholeDiskPath,
    };
    use super::*;

    fn host() -> HostIdentity {
        HostIdentity::new(HostName::try_from("ekpyrosis").unwrap())
    }

    fn esp_partition() -> PartitionPlan {
        PartitionPlan::new(
            PartitionNumber::try_from(1).unwrap(),
            Some(ByteSize::try_from(1_073_741_824).unwrap()),
            None,
            None,
            Some(PlannedFilesystem::new(FilesystemKind::Vfat, Some("ESP"), None).unwrap()),
        )
        .unwrap()
    }

    fn root_partition() -> PartitionPlan {
        PartitionPlan::new(
            PartitionNumber::try_from(2).unwrap(),
            None,
            None,
            None,
            Some(PlannedFilesystem::new(FilesystemKind::Ext4, Some("nixos"), None).unwrap()),
        )
        .unwrap()
    }

    fn storage_plan() -> StoragePreparationPlan {
        StoragePreparationPlan::new(
            WholeDiskPath::try_from("/dev/nvme0n1").unwrap(),
            vec![esp_partition(), root_partition()],
        )
        .unwrap()
    }

    fn environment_for(target: DeploymentTarget) -> EnvironmentKind {
        match target {
            DeploymentTarget::NixosFreshInstall => EnvironmentKind::NixosInstallerLive,
            DeploymentTarget::NixosExistingAdoption => EnvironmentKind::NixosInstalledSystem,
            DeploymentTarget::HomeManagerStandalone => EnvironmentKind::NonNixosHomeManagerCapable,
        }
    }

    fn fresh_plan_with_storage() -> DeploymentPlan {
        DeploymentPlan::new(
            host(),
            EnvironmentKind::NixosInstallerLive,
            DeploymentTarget::NixosFreshInstall,
            ApprovalRequirement::Required(ApprovalReason::StorageDestruction),
            Some(storage_plan()),
        )
        .unwrap()
    }

    fn granted_progress(plan: &DeploymentPlan) -> PlanProgress {
        let mut progress = PlanProgress::from_plan(plan);
        if let ApprovalRequirement::Required(reason) = progress.approval_requirement() {
            progress
                .record_approval(reason, ApprovalDecision::Granted)
                .unwrap();
        }
        progress
    }

    #[test]
    fn fresh_install_with_storage_prepares_storage_first() {
        let plan = fresh_plan_with_storage();
        assert_eq!(
            plan.stages(),
            &[StageKind::PrepareStorage, StageKind::InstallNixos]
        );
        assert_eq!(plan.environment(), EnvironmentKind::NixosInstallerLive);
        assert_eq!(plan.target(), DeploymentTarget::NixosFreshInstall);
        assert!(plan.storage().is_some());
        assert_eq!(
            plan.approval(),
            ApprovalRequirement::Required(ApprovalReason::StorageDestruction)
        );
    }

    #[test]
    fn fresh_install_without_storage_has_one_stage() {
        let plan = DeploymentPlan::new(
            host(),
            EnvironmentKind::NixosInstallerLive,
            DeploymentTarget::NixosFreshInstall,
            ApprovalRequirement::NotRequired,
            None,
        )
        .unwrap();
        assert_eq!(plan.stages(), &[StageKind::InstallNixos]);
        assert!(plan.storage().is_none());
    }

    #[test]
    fn adoption_plans_have_a_single_adoption_stage() {
        let plan = DeploymentPlan::new(
            host(),
            EnvironmentKind::NixosInstalledSystem,
            DeploymentTarget::NixosExistingAdoption,
            ApprovalRequirement::Required(ApprovalReason::SystemChange),
            None,
        )
        .unwrap();
        assert_eq!(plan.stages(), &[StageKind::AdoptNixos]);
    }

    #[test]
    fn home_manager_plans_have_a_single_activation_stage() {
        let plan = DeploymentPlan::new(
            host(),
            EnvironmentKind::NonNixosHomeManagerCapable,
            DeploymentTarget::HomeManagerStandalone,
            ApprovalRequirement::NotRequired,
            None,
        )
        .unwrap();
        assert_eq!(plan.stages(), &[StageKind::ActivateHomeManager]);
    }

    #[test]
    fn incompatible_environment_target_pairs_are_rejected() {
        let environments = [
            EnvironmentKind::NixosInstallerLive,
            EnvironmentKind::NixosInstalledSystem,
            EnvironmentKind::NonNixosHomeManagerCapable,
            EnvironmentKind::Unsupported,
            EnvironmentKind::Unknown,
        ];
        let targets = [
            DeploymentTarget::NixosFreshInstall,
            DeploymentTarget::NixosExistingAdoption,
            DeploymentTarget::HomeManagerStandalone,
        ];
        for environment in environments {
            for target in targets {
                let approval = match target {
                    DeploymentTarget::NixosExistingAdoption => {
                        ApprovalRequirement::Required(ApprovalReason::SystemChange)
                    }
                    _ => ApprovalRequirement::NotRequired,
                };
                let result = DeploymentPlan::new(host(), environment, target, approval, None);
                if environment.supports_target(&target) {
                    assert!(result.is_ok(), "{environment} against {target}");
                } else {
                    assert_eq!(
                        result,
                        Err(PlanError::IncompatibleEnvironment {
                            environment,
                            target
                        }),
                        "{environment} against {target}"
                    );
                }
            }
        }
    }

    #[test]
    fn environment_compatibility_is_checked_before_storage_and_approval() {
        assert_eq!(
            DeploymentPlan::new(
                host(),
                EnvironmentKind::NonNixosHomeManagerCapable,
                DeploymentTarget::NixosFreshInstall,
                ApprovalRequirement::Required(ApprovalReason::StorageDestruction),
                Some(storage_plan()),
            ),
            Err(PlanError::IncompatibleEnvironment {
                environment: EnvironmentKind::NonNixosHomeManagerCapable,
                target: DeploymentTarget::NixosFreshInstall,
            })
        );
        assert_eq!(
            DeploymentPlan::new(
                host(),
                EnvironmentKind::Unsupported,
                DeploymentTarget::NixosExistingAdoption,
                ApprovalRequirement::NotRequired,
                None,
            ),
            Err(PlanError::IncompatibleEnvironment {
                environment: EnvironmentKind::Unsupported,
                target: DeploymentTarget::NixosExistingAdoption,
            })
        );
    }

    #[test]
    fn storage_preparation_is_rejected_outside_fresh_install() {
        assert_eq!(
            DeploymentPlan::new(
                host(),
                EnvironmentKind::NixosInstalledSystem,
                DeploymentTarget::NixosExistingAdoption,
                ApprovalRequirement::Required(ApprovalReason::SystemChange),
                Some(storage_plan()),
            ),
            Err(PlanError::StorageNotAllowed {
                target: DeploymentTarget::NixosExistingAdoption
            })
        );
        assert_eq!(
            DeploymentPlan::new(
                host(),
                EnvironmentKind::NonNixosHomeManagerCapable,
                DeploymentTarget::HomeManagerStandalone,
                ApprovalRequirement::NotRequired,
                Some(storage_plan()),
            ),
            Err(PlanError::StorageNotAllowed {
                target: DeploymentTarget::HomeManagerStandalone
            })
        );
    }

    #[test]
    fn storage_preparation_requires_storage_destruction_approval() {
        assert_eq!(
            DeploymentPlan::new(
                host(),
                EnvironmentKind::NixosInstallerLive,
                DeploymentTarget::NixosFreshInstall,
                ApprovalRequirement::NotRequired,
                Some(storage_plan()),
            ),
            Err(PlanError::ApprovalMismatch {
                target: DeploymentTarget::NixosFreshInstall,
                expected: ApprovalReason::StorageDestruction,
                actual: ApprovalRequirement::NotRequired,
            })
        );
        // An unrelated reason must not satisfy the specific requirement.
        assert_eq!(
            DeploymentPlan::new(
                host(),
                EnvironmentKind::NixosInstallerLive,
                DeploymentTarget::NixosFreshInstall,
                ApprovalRequirement::Required(ApprovalReason::SystemChange),
                Some(storage_plan()),
            ),
            Err(PlanError::ApprovalMismatch {
                target: DeploymentTarget::NixosFreshInstall,
                expected: ApprovalReason::StorageDestruction,
                actual: ApprovalRequirement::Required(ApprovalReason::SystemChange),
            })
        );
        assert_eq!(
            DeploymentPlan::new(
                host(),
                EnvironmentKind::NixosInstallerLive,
                DeploymentTarget::NixosFreshInstall,
                ApprovalRequirement::Required(ApprovalReason::OperatorRequested),
                Some(storage_plan()),
            ),
            Err(PlanError::ApprovalMismatch {
                target: DeploymentTarget::NixosFreshInstall,
                expected: ApprovalReason::StorageDestruction,
                actual: ApprovalRequirement::Required(ApprovalReason::OperatorRequested),
            })
        );
    }

    #[test]
    fn adoption_requires_system_change_approval() {
        assert_eq!(
            DeploymentPlan::new(
                host(),
                EnvironmentKind::NixosInstalledSystem,
                DeploymentTarget::NixosExistingAdoption,
                ApprovalRequirement::NotRequired,
                None,
            ),
            Err(PlanError::ApprovalMismatch {
                target: DeploymentTarget::NixosExistingAdoption,
                expected: ApprovalReason::SystemChange,
                actual: ApprovalRequirement::NotRequired,
            })
        );
        // Unrelated reasons do not satisfy the system-change requirement.
        for reason in [
            ApprovalReason::StorageDestruction,
            ApprovalReason::OperatorRequested,
        ] {
            assert_eq!(
                DeploymentPlan::new(
                    host(),
                    EnvironmentKind::NixosInstalledSystem,
                    DeploymentTarget::NixosExistingAdoption,
                    ApprovalRequirement::Required(reason),
                    None,
                ),
                Err(PlanError::ApprovalMismatch {
                    target: DeploymentTarget::NixosExistingAdoption,
                    expected: ApprovalReason::SystemChange,
                    actual: ApprovalRequirement::Required(reason),
                }),
                "{reason}"
            );
        }

        let plan = DeploymentPlan::new(
            host(),
            EnvironmentKind::NixosInstalledSystem,
            DeploymentTarget::NixosExistingAdoption,
            ApprovalRequirement::Required(ApprovalReason::SystemChange),
            None,
        )
        .unwrap();
        assert_eq!(plan.stages(), &[StageKind::AdoptNixos]);
        assert_eq!(
            plan.approval(),
            ApprovalRequirement::Required(ApprovalReason::SystemChange)
        );
    }

    #[test]
    fn unjustified_specific_approvals_are_rejected() {
        for reason in [
            ApprovalReason::StorageDestruction,
            ApprovalReason::SystemChange,
        ] {
            assert_eq!(
                DeploymentPlan::new(
                    host(),
                    EnvironmentKind::NixosInstallerLive,
                    DeploymentTarget::NixosFreshInstall,
                    ApprovalRequirement::Required(reason),
                    None,
                ),
                Err(PlanError::UnjustifiedApproval { reason }),
                "fresh install without storage with {reason}"
            );
            assert_eq!(
                DeploymentPlan::new(
                    host(),
                    EnvironmentKind::NonNixosHomeManagerCapable,
                    DeploymentTarget::HomeManagerStandalone,
                    ApprovalRequirement::Required(reason),
                    None,
                ),
                Err(PlanError::UnjustifiedApproval { reason }),
                "home manager with {reason}"
            );
        }
    }

    #[test]
    fn operator_requested_approval_stays_available_on_unrestricted_plans() {
        for target in [
            DeploymentTarget::NixosFreshInstall,
            DeploymentTarget::HomeManagerStandalone,
        ] {
            let plan = DeploymentPlan::new(
                host(),
                environment_for(target),
                target,
                ApprovalRequirement::Required(ApprovalReason::OperatorRequested),
                None,
            )
            .unwrap();
            assert_eq!(
                plan.approval(),
                ApprovalRequirement::Required(ApprovalReason::OperatorRequested)
            );
        }
    }

    #[test]
    fn plan_display_names_host_and_target() {
        assert_eq!(
            fresh_plan_with_storage().to_string(),
            "ekpyrosis: nixos-fresh-install"
        );
    }

    #[test]
    fn progress_runs_stages_in_order_to_completion() {
        let mut progress = granted_progress(&fresh_plan_with_storage());
        assert_eq!(progress.stages().len(), 2);
        assert_eq!(progress.next_runnable(), Some(0));
        assert!(!progress.is_complete());

        progress.begin(0).unwrap();
        assert_eq!(progress.stage(0).unwrap().status(), StageStatus::Running);
        progress.record_result(0, StageResult::Success).unwrap();
        progress
            .record_verification(0, VerificationResult::Passed)
            .unwrap();
        progress.complete(0).unwrap();
        assert_eq!(progress.stage(0).unwrap().status(), StageStatus::Completed);
        assert_eq!(progress.next_runnable(), Some(1));

        progress.begin(1).unwrap();
        progress.record_result(1, StageResult::Success).unwrap();
        progress
            .record_verification(1, VerificationResult::Passed)
            .unwrap();
        progress.complete(1).unwrap();

        assert!(progress.is_complete());
        assert_eq!(progress.next_runnable(), None);
    }

    #[test]
    fn next_runnable_follows_the_sequence() {
        let mut progress = granted_progress(&fresh_plan_with_storage());
        assert_eq!(progress.next_runnable(), Some(0));

        // A completed predecessor releases the next stage.
        progress.begin(0).unwrap();
        progress.record_result(0, StageResult::Success).unwrap();
        progress
            .record_verification(0, VerificationResult::Passed)
            .unwrap();
        progress.complete(0).unwrap();
        assert_eq!(progress.next_runnable(), Some(1));

        progress.begin(1).unwrap();
        progress.record_result(1, StageResult::Success).unwrap();
        progress
            .record_verification(1, VerificationResult::Passed)
            .unwrap();
        progress.complete(1).unwrap();
        assert_eq!(progress.next_runnable(), None);
    }

    #[test]
    fn next_runnable_is_none_while_a_stage_is_in_flight() {
        let mut progress = granted_progress(&fresh_plan_with_storage());
        progress.begin(0).unwrap();
        assert_eq!(progress.next_runnable(), None);

        progress.record_result(0, StageResult::Success).unwrap();
        assert_eq!(progress.next_runnable(), None);

        progress
            .record_verification(0, VerificationResult::Passed)
            .unwrap();
        assert_eq!(progress.next_runnable(), None);

        // Completing the in-flight stage unblocks the successor.
        progress.complete(0).unwrap();
        assert_eq!(progress.next_runnable(), Some(1));
    }

    #[test]
    fn next_runnable_is_none_after_a_failed_operation() {
        let mut progress = granted_progress(&fresh_plan_with_storage());
        progress.begin(0).unwrap();
        progress
            .record_result(
                0,
                StageResult::Failure(StageFailure::new("partitioning failed")),
            )
            .unwrap();
        assert_eq!(progress.next_runnable(), None);

        // The later stage stays not started but must never be presented
        // as runnable while the failure stands.
        assert_eq!(progress.stage(1).unwrap().status(), StageStatus::NotStarted);
        assert_eq!(progress.next_runnable(), None);
        assert_eq!(
            progress.begin(1),
            Err(PlanProgressError::Blocked {
                index: 1,
                blocked: 0,
                status: StageStatus::Failed
            })
        );
    }

    #[test]
    fn next_runnable_is_none_after_failed_verification() {
        let mut progress = granted_progress(&fresh_plan_with_storage());
        progress.begin(0).unwrap();
        progress.record_result(0, StageResult::Success).unwrap();
        progress
            .record_verification(
                0,
                VerificationResult::Failed(VerificationFailure::new("filesystem check failed")),
            )
            .unwrap();
        assert_eq!(progress.stage(0).unwrap().status(), StageStatus::Failed);
        assert_eq!(progress.next_runnable(), None);
    }

    #[test]
    fn progress_rejects_out_of_order_begin() {
        let mut progress = granted_progress(&fresh_plan_with_storage());
        assert_eq!(
            progress.begin(1),
            Err(PlanProgressError::Blocked {
                index: 1,
                blocked: 0,
                status: StageStatus::NotStarted
            })
        );

        progress.begin(0).unwrap();
        assert_eq!(
            progress.begin(1),
            Err(PlanProgressError::Blocked {
                index: 1,
                blocked: 0,
                status: StageStatus::Running
            })
        );
    }

    #[test]
    fn progress_rejects_out_of_range_indexes() {
        let mut progress = granted_progress(&fresh_plan_with_storage());
        assert_eq!(
            progress.begin(2),
            Err(PlanProgressError::OutOfRange { index: 2 })
        );
        assert_eq!(
            progress.record_result(7, StageResult::Success),
            Err(PlanProgressError::OutOfRange { index: 7 })
        );
        assert_eq!(
            progress.record_verification(7, VerificationResult::Passed),
            Err(PlanProgressError::OutOfRange { index: 7 })
        );
        assert_eq!(
            progress.complete(7),
            Err(PlanProgressError::OutOfRange { index: 7 })
        );
    }

    #[test]
    fn progress_delegates_stage_transition_rules() {
        let mut progress = granted_progress(&fresh_plan_with_storage());
        assert_eq!(
            progress.record_result(0, StageResult::Success),
            Err(PlanProgressError::Stage(StageTransitionError::Record(
                StageStatus::NotStarted
            )))
        );
        assert_eq!(
            progress.complete(0),
            Err(PlanProgressError::Stage(StageTransitionError::Complete(
                StageStatus::NotStarted
            )))
        );
    }

    #[test]
    fn required_approval_starts_pending_and_blocks_execution() {
        let plan = fresh_plan_with_storage();
        let mut progress = PlanProgress::from_plan(&plan);
        assert_eq!(
            progress.approval(),
            ApprovalState::Pending(ApprovalReason::StorageDestruction)
        );
        assert_eq!(progress.approval_requirement(), plan.approval());
        assert_eq!(progress.next_runnable(), None);
        for index in 0..progress.stages().len() {
            assert_eq!(
                progress.begin(index),
                Err(PlanProgressError::ApprovalPending {
                    reason: ApprovalReason::StorageDestruction
                }),
                "stage {index}"
            );
        }
        assert_eq!(progress.stage(0).unwrap().status(), StageStatus::NotStarted);
        assert!(!progress.is_complete());
    }

    #[test]
    fn granting_the_required_reason_releases_the_stage_sequence() {
        let plan = fresh_plan_with_storage();
        let mut progress = PlanProgress::from_plan(&plan);
        progress
            .record_approval(
                ApprovalReason::StorageDestruction,
                ApprovalDecision::Granted,
            )
            .unwrap();
        assert_eq!(
            progress.approval(),
            ApprovalState::Granted(ApprovalReason::StorageDestruction)
        );
        assert_eq!(progress.approval_requirement(), plan.approval());
        assert_eq!(progress.next_runnable(), Some(0));

        progress.begin(0).unwrap();
        progress.record_result(0, StageResult::Success).unwrap();
        progress
            .record_verification(0, VerificationResult::Passed)
            .unwrap();
        progress.complete(0).unwrap();
        assert_eq!(progress.next_runnable(), Some(1));

        progress.begin(1).unwrap();
        progress.record_result(1, StageResult::Success).unwrap();
        progress
            .record_verification(1, VerificationResult::Passed)
            .unwrap();
        progress.complete(1).unwrap();

        assert!(progress.is_complete());
        assert_eq!(progress.next_runnable(), None);
    }

    #[test]
    fn a_rejected_approval_blocks_every_stage() {
        let plan = fresh_plan_with_storage();
        let mut progress = plan.into_progress();
        progress
            .record_approval(
                ApprovalReason::StorageDestruction,
                ApprovalDecision::Rejected,
            )
            .unwrap();
        assert_eq!(
            progress.approval(),
            ApprovalState::Rejected(ApprovalReason::StorageDestruction)
        );
        assert_eq!(progress.next_runnable(), None);
        for index in 0..progress.stages().len() {
            assert_eq!(
                progress.begin(index),
                Err(PlanProgressError::ApprovalRejected {
                    reason: ApprovalReason::StorageDestruction
                }),
                "stage {index}"
            );
        }
        assert_eq!(progress.stage(1).unwrap().status(), StageStatus::NotStarted);
    }

    #[test]
    fn mismatched_approval_reasons_are_rejected() {
        let plan = fresh_plan_with_storage();
        let mut progress = plan.into_progress();
        for supplied in [
            ApprovalReason::SystemChange,
            ApprovalReason::OperatorRequested,
        ] {
            assert_eq!(
                progress.record_approval(supplied, ApprovalDecision::Granted),
                Err(PlanProgressError::Approval(
                    ApprovalTransitionError::ReasonMismatch {
                        required: ApprovalReason::StorageDestruction,
                        supplied,
                    }
                )),
                "{supplied}"
            );
            assert_eq!(
                progress.approval(),
                ApprovalState::Pending(ApprovalReason::StorageDestruction)
            );
            assert_eq!(progress.next_runnable(), None);
            assert_eq!(
                progress.begin(0),
                Err(PlanProgressError::ApprovalPending {
                    reason: ApprovalReason::StorageDestruction
                })
            );
        }
    }

    #[test]
    fn repeated_decisions_are_rejected() {
        let plan = fresh_plan_with_storage();
        let mut progress = plan.into_progress();
        progress
            .record_approval(
                ApprovalReason::StorageDestruction,
                ApprovalDecision::Granted,
            )
            .unwrap();
        for decision in [ApprovalDecision::Granted, ApprovalDecision::Rejected] {
            assert_eq!(
                progress.record_approval(ApprovalReason::StorageDestruction, decision),
                Err(PlanProgressError::Approval(
                    ApprovalTransitionError::AlreadyRecorded {
                        decision: ApprovalDecision::Granted
                    }
                )),
                "{decision}"
            );
        }
        assert_eq!(
            progress.approval(),
            ApprovalState::Granted(ApprovalReason::StorageDestruction)
        );
        assert_eq!(progress.next_runnable(), Some(0));
    }

    #[test]
    fn approval_cannot_be_recorded_when_not_required() {
        let plan = DeploymentPlan::new(
            host(),
            EnvironmentKind::NixosInstallerLive,
            DeploymentTarget::NixosFreshInstall,
            ApprovalRequirement::NotRequired,
            None,
        )
        .unwrap();
        let mut progress = plan.into_progress();
        for reason in [
            ApprovalReason::StorageDestruction,
            ApprovalReason::SystemChange,
            ApprovalReason::OperatorRequested,
        ] {
            assert_eq!(
                progress.record_approval(reason, ApprovalDecision::Granted),
                Err(PlanProgressError::Approval(
                    ApprovalTransitionError::NotRequired
                )),
                "{reason}"
            );
            assert_eq!(
                progress.record_approval(reason, ApprovalDecision::Rejected),
                Err(PlanProgressError::Approval(
                    ApprovalTransitionError::NotRequired
                )),
                "{reason}"
            );
        }
        assert_eq!(progress.approval(), ApprovalState::NotRequired);
        assert_eq!(
            progress.approval_requirement(),
            ApprovalRequirement::NotRequired
        );
    }

    #[test]
    fn plans_without_approval_requirements_keep_normal_behavior() {
        let plan = DeploymentPlan::new(
            host(),
            EnvironmentKind::NonNixosHomeManagerCapable,
            DeploymentTarget::HomeManagerStandalone,
            ApprovalRequirement::NotRequired,
            None,
        )
        .unwrap();
        let mut progress = plan.into_progress();
        assert_eq!(progress.approval(), ApprovalState::NotRequired);
        assert_eq!(progress.next_runnable(), Some(0));
        progress.begin(0).unwrap();
        assert_eq!(progress.stage(0).unwrap().status(), StageStatus::Running);
        progress.record_result(0, StageResult::Success).unwrap();
        progress
            .record_verification(0, VerificationResult::Passed)
            .unwrap();
        progress.complete(0).unwrap();
        assert!(progress.is_complete());
    }

    #[test]
    fn adoption_progress_releases_after_the_system_change_grant() {
        let plan = DeploymentPlan::new(
            host(),
            EnvironmentKind::NixosInstalledSystem,
            DeploymentTarget::NixosExistingAdoption,
            ApprovalRequirement::Required(ApprovalReason::SystemChange),
            None,
        )
        .unwrap();
        let mut progress = plan.into_progress();
        assert_eq!(
            progress.approval(),
            ApprovalState::Pending(ApprovalReason::SystemChange)
        );
        assert_eq!(progress.next_runnable(), None);
        assert_eq!(
            progress.begin(0),
            Err(PlanProgressError::ApprovalPending {
                reason: ApprovalReason::SystemChange
            })
        );
        progress
            .record_approval(ApprovalReason::SystemChange, ApprovalDecision::Granted)
            .unwrap();
        assert_eq!(progress.next_runnable(), Some(0));
        progress.begin(0).unwrap();
    }
}

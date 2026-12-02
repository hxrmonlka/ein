use std::fs;

use ein::domain::approval::{ApprovalReason, ApprovalRequirement};
use ein::domain::host::{HostIdentity, HostName};
use ein::domain::plan::DeploymentPlan;
use ein::domain::stage::StageKind;
use ein::domain::storage::{
    ByteSize, DevicePath, FilesystemKind, FilesystemLabel, PartitionNumber, PartitionPlan,
    PlannedFilesystem, StoragePreparationPlan,
};
use ein::domain::target::{DeploymentMode, DeploymentTarget};

fn host() -> HostIdentity {
    HostIdentity::new(HostName::try_from("ekpyrosis").unwrap())
}

fn storage_plan() -> StoragePreparationPlan {
    let esp = PartitionPlan::new(
        PartitionNumber::try_from(1).unwrap(),
        Some(ByteSize::try_from(1_073_741_824).unwrap()),
        None,
        None,
        Some(PlannedFilesystem::new(
            FilesystemKind::Vfat,
            Some(FilesystemLabel::try_from("ESP").unwrap()),
            None,
        )),
    );
    let root = PartitionPlan::new(
        PartitionNumber::try_from(2).unwrap(),
        None,
        None,
        None,
        Some(PlannedFilesystem::new(
            FilesystemKind::Ext4,
            Some(FilesystemLabel::try_from("nixos").unwrap()),
            None,
        )),
    );
    StoragePreparationPlan::new(
        DevicePath::try_from("/dev/nvme0n1").unwrap(),
        vec![esp, root],
    )
    .unwrap()
}

fn fresh_plan() -> DeploymentPlan {
    DeploymentPlan::new(
        host(),
        DeploymentTarget::NixosFreshInstall,
        DeploymentMode::Install,
        ApprovalRequirement::Required(ApprovalReason::StorageDestruction),
        Some(storage_plan()),
    )
    .unwrap()
}

fn adoption_plan() -> DeploymentPlan {
    DeploymentPlan::new(
        host(),
        DeploymentTarget::NixosExistingAdoption,
        DeploymentMode::Adopt,
        ApprovalRequirement::NotRequired,
        None,
    )
    .unwrap()
}

fn home_manager_plan() -> DeploymentPlan {
    DeploymentPlan::new(
        HostIdentity::new(HostName::try_from("kobo").unwrap()),
        DeploymentTarget::HomeManagerStandalone,
        DeploymentMode::Activate,
        ApprovalRequirement::NotRequired,
        None,
    )
    .unwrap()
}

#[test]
fn fresh_install_plan_round_trips_through_json() {
    let plan = fresh_plan();
    let json = serde_json::to_string(&plan).unwrap();
    let parsed: DeploymentPlan = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, plan);
}

#[test]
fn adoption_plan_round_trips_through_json() {
    let plan = adoption_plan();
    let json = serde_json::to_string(&plan).unwrap();
    assert!(json.contains("\"target\":\"nixos-existing-adoption\""));
    assert!(json.contains("\"approval\":\"not-required\""));
    assert!(json.contains("\"storage\":null"));
    let parsed: DeploymentPlan = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, plan);
}

#[test]
fn home_manager_plan_round_trips_through_json() {
    let plan = home_manager_plan();
    let json = serde_json::to_string(&plan).unwrap();
    let parsed: DeploymentPlan = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, plan);
    assert_eq!(parsed.stages(), &[StageKind::ActivateHomeManager][..]);
}

#[test]
fn fixture_plan_round_trips_without_loss() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/plans/nixos-fresh-install.json"
    );
    let raw = fs::read_to_string(path).unwrap();
    let original: serde_json::Value = serde_json::from_str(&raw).unwrap();

    let plan: DeploymentPlan = serde_json::from_value(original.clone()).unwrap();
    assert_eq!(plan.host().name().as_ref(), "ekpyrosis");
    assert_eq!(plan.target(), DeploymentTarget::NixosFreshInstall);
    assert_eq!(plan.mode(), DeploymentMode::Install);
    assert_eq!(
        plan.approval(),
        ApprovalRequirement::Required(ApprovalReason::StorageDestruction)
    );
    assert_eq!(
        plan.stages(),
        &[StageKind::PrepareStorage, StageKind::InstallNixos][..]
    );

    let storage = plan.storage().unwrap();
    assert_eq!(storage.device().as_ref(), "/dev/nvme0n1");
    assert_eq!(storage.partitions().len(), 2);
    assert_eq!(storage.partitions()[0].number().get(), 1);
    assert_eq!(storage.partitions()[0].size().unwrap().get(), 1_073_741_824);
    assert_eq!(
        storage.partitions()[0]
            .part_uuid()
            .map(AsRef::<str>::as_ref),
        Some("c6d9e55b-2d3a-4a4e-9b1f-2f9d6b1f1a01")
    );
    assert_eq!(
        storage.partitions()[0].filesystem().unwrap().kind(),
        FilesystemKind::Vfat
    );
    assert_eq!(
        storage.partitions()[1]
            .filesystem()
            .unwrap()
            .label()
            .map(AsRef::as_ref),
        Some("nixos")
    );

    let reserialized = serde_json::to_value(&plan).unwrap();
    assert_eq!(reserialized, original);
}

#[test]
fn incompatible_target_mode_json_is_rejected() {
    let raw = r#"{"host":{"name":"tanuki"},"target":"home-manager-standalone","mode":"adopt","approval":"not-required","storage":null,"stages":["activate-home-manager"]}"#;
    assert!(serde_json::from_str::<DeploymentPlan>(raw).is_err());
}

#[test]
fn storage_on_non_fresh_install_json_is_rejected() {
    let raw = r#"{"host":{"name":"tanuki"},"target":"nixos-existing-adoption","mode":"adopt","approval":"not-required","storage":{"device":"/dev/sda","partitions":[{"number":1,"size":null,"label":null,"filesystem":null}]},"stages":["adopt-nixos"]}"#;
    assert!(serde_json::from_str::<DeploymentPlan>(raw).is_err());
}

#[test]
fn unordered_partitions_json_is_rejected() {
    let raw = r#"{"host":{"name":"tanuki"},"target":"nixos-fresh-install","mode":"install","approval":{"required":"storage-destruction"},"storage":{"device":"/dev/sda","partitions":[{"number":2,"size":null,"label":null,"filesystem":null},{"number":1,"size":null,"label":null,"filesystem":null}]},"stages":["prepare-storage","install-nixos"]}"#;
    assert!(serde_json::from_str::<DeploymentPlan>(raw).is_err());
}

#[test]
fn invalid_hostname_json_is_rejected() {
    let raw = r#"{"host":{"name":"-bad-"},"target":"nixos-existing-adoption","mode":"adopt","approval":"not-required","storage":null,"stages":["adopt-nixos"]}"#;
    assert!(serde_json::from_str::<DeploymentPlan>(raw).is_err());
}

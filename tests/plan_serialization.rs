use std::fs;

use ein::domain::approval::{ApprovalReason, ApprovalRequirement};
use ein::domain::environment::EnvironmentKind;
use ein::domain::host::{HostIdentity, HostName};
use ein::domain::plan::{DeploymentPlan, PlanError};
use ein::domain::stage::StageKind;
use ein::domain::storage::{
    ByteSize, FilesystemKind, PartitionNumber, PartitionPlan, PlannedFilesystem,
    StoragePreparationPlan, WholeDiskPath,
};
use ein::domain::target::DeploymentTarget;

fn host() -> HostIdentity {
    HostIdentity::new(HostName::try_from("ekpyrosis").unwrap())
}

fn storage_plan() -> StoragePreparationPlan {
    let esp = PartitionPlan::new(
        PartitionNumber::try_from(1).unwrap(),
        Some(ByteSize::try_from(1_073_741_824).unwrap()),
        None,
        None,
        Some(PlannedFilesystem::new(FilesystemKind::Vfat, Some("ESP"), None).unwrap()),
    )
    .unwrap();
    let root = PartitionPlan::new(
        PartitionNumber::try_from(2).unwrap(),
        None,
        None,
        None,
        Some(PlannedFilesystem::new(FilesystemKind::Ext4, Some("nixos"), None).unwrap()),
    )
    .unwrap();
    StoragePreparationPlan::new(
        WholeDiskPath::try_from("/dev/nvme0n1").unwrap(),
        vec![esp, root],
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

fn fresh_plan() -> DeploymentPlan {
    DeploymentPlan::new(
        host(),
        EnvironmentKind::NixosInstallerLive,
        DeploymentTarget::NixosFreshInstall,
        ApprovalRequirement::Required(ApprovalReason::StorageDestruction),
        Some(storage_plan()),
    )
    .unwrap()
}

fn adoption_plan() -> DeploymentPlan {
    DeploymentPlan::new(
        host(),
        EnvironmentKind::NixosInstalledSystem,
        DeploymentTarget::NixosExistingAdoption,
        ApprovalRequirement::Required(ApprovalReason::SystemChange),
        None,
    )
    .unwrap()
}

fn home_manager_plan() -> DeploymentPlan {
    DeploymentPlan::new(
        HostIdentity::new(HostName::try_from("kobo").unwrap()),
        EnvironmentKind::NonNixosHomeManagerCapable,
        DeploymentTarget::HomeManagerStandalone,
        ApprovalRequirement::NotRequired,
        None,
    )
    .unwrap()
}

#[test]
fn fresh_install_plan_round_trips_through_json() {
    let plan = fresh_plan();
    let json = serde_json::to_string(&plan).unwrap();
    assert!(json.contains("\"environment\":\"nixos-installer-live\""));
    let parsed: DeploymentPlan = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, plan);
}

#[test]
fn adoption_plan_round_trips_through_json() {
    let plan = adoption_plan();
    let json = serde_json::to_string(&plan).unwrap();
    assert!(json.contains("\"environment\":\"nixos-installed-system\""));
    assert!(json.contains("\"target\":\"nixos-existing-adoption\""));
    assert!(json.contains("\"approval\":{\"required\":\"system-change\"}"));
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
    assert_eq!(plan.environment(), EnvironmentKind::NixosInstallerLive);
    assert_eq!(plan.target(), DeploymentTarget::NixosFreshInstall);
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
fn all_supported_pairings_round_trip_with_environment_identity() {
    for target in [
        DeploymentTarget::NixosFreshInstall,
        DeploymentTarget::NixosExistingAdoption,
        DeploymentTarget::HomeManagerStandalone,
    ] {
        let approval = match target {
            DeploymentTarget::NixosExistingAdoption => {
                ApprovalRequirement::Required(ApprovalReason::SystemChange)
            }
            _ => ApprovalRequirement::NotRequired,
        };
        let plan =
            DeploymentPlan::new(host(), environment_for(target), target, approval, None).unwrap();
        let json = serde_json::to_string(&plan).unwrap();
        let parsed: DeploymentPlan = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, plan);
        assert_eq!(parsed.environment(), plan.environment());
        assert_eq!(
            parsed.environment().as_str(),
            environment_for(target).as_str()
        );
    }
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
fn supplied_stage_lists_are_rejected() {
    let mut value = serde_json::json!({
        "host": {"name": "tanuki"},
        "environment": "nixos-installer-live",
        "target": "nixos-fresh-install",
        "approval": {"required": "storage-destruction"},
        "storage": {
            "device": "/dev/sda",
            "partitions": [{
                "number": 1,
                "size": null,
                "partuuid": null,
                "label": null,
                "filesystem": null,
            }],
        },
    });
    let object = value.as_object_mut().unwrap();
    object.insert(
        "stages".to_owned(),
        serde_json::json!(["prepare-storage", "install-nixos"]),
    );
    let raw = serde_json::to_string(&value).unwrap();
    let error = serde_json::from_str::<DeploymentPlan>(&raw).unwrap_err();
    assert!(error.to_string().contains("stages"), "{error}");

    let object = value.as_object_mut().unwrap();
    object.insert(
        "stages".to_owned(),
        serde_json::json!(["install-nixos", "prepare-storage"]),
    );
    let raw = serde_json::to_string(&value).unwrap();
    let error = serde_json::from_str::<DeploymentPlan>(&raw).unwrap_err();
    assert!(error.to_string().contains("stages"), "{error}");
}

#[test]
fn unknown_fields_are_rejected() {
    let raw = r#"{"host":{"name":"tanuki"},"environment":"nixos-installer-live","target":"nixos-fresh-install","approval":"not-required","storage":null,"bogus":true}"#;
    let error = serde_json::from_str::<DeploymentPlan>(raw).unwrap_err();
    assert!(error.to_string().contains("bogus"), "{error}");

    let raw = r#"{"host":{"name":"tanuki","extra":1},"environment":"nixos-installer-live","target":"nixos-fresh-install","approval":"not-required","storage":null}"#;
    let error = serde_json::from_str::<DeploymentPlan>(raw).unwrap_err();
    assert!(error.to_string().contains("extra"), "{error}");

    let raw = r#"{"host":{"name":"tanuki"},"environment":"nixos-installer-live","target":"nixos-fresh-install","approval":"not-required","storage":{"device":"/dev/sda","partitions":[{"number":1,"size":null,"partuuid":null,"label":null,"filesystem":null,"surprise":2}]}}"#;
    let error = serde_json::from_str::<DeploymentPlan>(raw).unwrap_err();
    assert!(error.to_string().contains("surprise"), "{error}");

    let raw = r#"{"host":{"name":"tanuki"},"environment":"nixos-installer-live","target":"nixos-fresh-install","approval":"not-required","storage":{"device":"/dev/sda","partitions":[{"number":1,"size":null,"partuuid":null,"label":null,"filesystem":null}],"bogus":1}}"#;
    let error = serde_json::from_str::<DeploymentPlan>(raw).unwrap_err();
    assert!(error.to_string().contains("bogus"), "{error}");
}

#[test]
fn missing_required_fields_are_rejected() {
    let raw = r#"{"environment":"nixos-installer-live","target":"nixos-fresh-install","approval":"not-required","storage":null}"#;
    let error = serde_json::from_str::<DeploymentPlan>(raw).unwrap_err();
    assert!(error.to_string().contains("host"), "{error}");

    let raw = r#"{"host":{"name":"tanuki"},"environment":"nixos-installer-live","target":"nixos-fresh-install","storage":null}"#;
    let error = serde_json::from_str::<DeploymentPlan>(raw).unwrap_err();
    assert!(error.to_string().contains("approval"), "{error}");

    // An omitted storage key must not silently become "no storage".
    let raw = r#"{"host":{"name":"tanuki"},"environment":"nixos-installer-live","target":"nixos-fresh-install","approval":"not-required"}"#;
    let error = serde_json::from_str::<DeploymentPlan>(raw).unwrap_err();
    assert!(
        error.to_string().contains("explicit storage field"),
        "{error}"
    );

    // An omitted environment key must not silently default to a supported
    // environment.
    let raw = r#"{"host":{"name":"tanuki"},"target":"nixos-fresh-install","approval":"not-required","storage":null}"#;
    let error = serde_json::from_str::<DeploymentPlan>(raw).unwrap_err();
    assert!(error.to_string().contains("environment"), "{error}");
}

#[test]
fn unknown_environment_json_is_rejected() {
    let raw = r#"{"host":{"name":"tanuki"},"environment":"arch-linux","target":"nixos-fresh-install","approval":"not-required","storage":null}"#;
    assert!(serde_json::from_str::<DeploymentPlan>(raw).is_err());

    let raw = r#"{"host":{"name":"tanuki"},"environment":"nixos","target":"nixos-fresh-install","approval":"not-required","storage":null}"#;
    assert!(serde_json::from_str::<DeploymentPlan>(raw).is_err());
}

#[test]
fn incompatible_pairings_in_json_are_rejected() {
    let raw = r#"{"host":{"name":"tanuki"},"environment":"nixos-installed-system","target":"nixos-fresh-install","approval":"not-required","storage":null}"#;
    let error = serde_json::from_str::<DeploymentPlan>(raw).unwrap_err();
    assert!(
        error.to_string().contains("nixos-installed-system"),
        "{error}"
    );
    assert!(error.to_string().contains("nixos-fresh-install"), "{error}");

    let raw = r#"{"host":{"name":"tanuki"},"environment":"non-nixos-home-manager-capable","target":"nixos-existing-adoption","approval":{"required":"system-change"},"storage":null}"#;
    let error = serde_json::from_str::<DeploymentPlan>(raw).unwrap_err();
    assert!(error.to_string().contains("cannot deploy"), "{error}");

    let raw = r#"{"host":{"name":"tanuki"},"environment":"unknown","target":"home-manager-standalone","approval":"not-required","storage":null}"#;
    let error = serde_json::from_str::<DeploymentPlan>(raw).unwrap_err();
    assert!(error.to_string().contains("unknown"), "{error}");
}

#[test]
fn invalid_nested_storage_values_are_rejected() {
    let raw = r#"{"host":{"name":"tanuki"},"environment":"nixos-installer-live","target":"nixos-fresh-install","approval":{"required":"storage-destruction"},"storage":{"device":"/dev/../etc","partitions":[{"number":1,"size":null,"partuuid":null,"label":null,"filesystem":null}]}}"#;
    assert!(serde_json::from_str::<DeploymentPlan>(raw).is_err());

    let raw = r#"{"host":{"name":"tanuki"},"environment":"nixos-installer-live","target":"nixos-fresh-install","approval":{"required":"storage-destruction"},"storage":{"device":"/dev/sda","partitions":[{"number":0,"size":null,"partuuid":null,"label":null,"filesystem":null}]}}"#;
    assert!(serde_json::from_str::<DeploymentPlan>(raw).is_err());
}

#[test]
fn storage_devices_must_be_whole_disks_in_json() {
    for device in ["/dev/sda1", "/dev/null", "/dev/disk/by-id/ata-X-part1"] {
        let raw = format!(
            r#"{{"host":{{"name":"tanuki"}},"environment":"nixos-installer-live","target":"nixos-fresh-install","approval":{{"required":"storage-destruction"}},"storage":{{"device":"{device}","partitions":[{{"number":1,"size":null,"partuuid":null,"label":null,"filesystem":null}}]}}}}"#
        );
        assert!(
            serde_json::from_str::<DeploymentPlan>(&raw).is_err(),
            "{device}"
        );
    }
}

#[test]
fn serialization_is_deterministic_and_carries_intent_only() {
    let plan = fresh_plan();
    let first = serde_json::to_string(&plan).unwrap();
    let second = serde_json::to_string(&plan).unwrap();
    assert_eq!(first, second);

    // Serialized key order is fixed by the manual Serialize impl.
    let host = first.find("\"host\"").unwrap();
    let environment = first.find("\"environment\"").unwrap();
    let target = first.find("\"target\"").unwrap();
    let approval = first.find("\"approval\"").unwrap();
    let storage = first.find("\"storage\"").unwrap();
    assert!(host < environment && environment < target && target < approval && approval < storage);

    let value: serde_json::Value = serde_json::from_str(&first).unwrap();
    let mut keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        ["approval", "environment", "host", "storage", "target"]
    );

    // The stage list is derived by the validating constructor, not stored.
    assert_eq!(
        plan.stages(),
        &[StageKind::PrepareStorage, StageKind::InstallNixos][..]
    );
}

#[test]
fn adoption_json_without_system_change_approval_is_rejected() {
    let raw = r#"{"host":{"name":"tanuki"},"environment":"nixos-installed-system","target":"nixos-existing-adoption","approval":"not-required","storage":null}"#;
    let error = serde_json::from_str::<DeploymentPlan>(raw).unwrap_err();
    assert!(error.to_string().contains("system-change"), "{error}");

    let raw = r#"{"host":{"name":"tanuki"},"environment":"nixos-installed-system","target":"nixos-existing-adoption","approval":{"required":"storage-destruction"},"storage":null}"#;
    assert!(serde_json::from_str::<DeploymentPlan>(raw).is_err());
}

#[test]
fn fresh_install_with_wrong_approval_json_is_rejected() {
    let raw = r#"{"host":{"name":"tanuki"},"environment":"nixos-installer-live","target":"nixos-fresh-install","approval":{"required":"system-change"},"storage":{"device":"/dev/sda","partitions":[{"number":1,"size":null,"partuuid":null,"label":null,"filesystem":null}]}}"#;
    let error = serde_json::from_str::<DeploymentPlan>(raw).unwrap_err();
    assert!(error.to_string().contains("storage-destruction"), "{error}");
}

#[test]
fn storage_on_non_fresh_install_json_is_rejected() {
    let raw = r#"{"host":{"name":"tanuki"},"environment":"nixos-installed-system","target":"nixos-existing-adoption","approval":{"required":"system-change"},"storage":{"device":"/dev/sda","partitions":[{"number":1,"size":null,"partuuid":null,"label":null,"filesystem":null}]}}"#;
    assert!(serde_json::from_str::<DeploymentPlan>(raw).is_err());
}

#[test]
fn unordered_partitions_json_is_rejected() {
    let raw = r#"{"host":{"name":"tanuki"},"environment":"nixos-installer-live","target":"nixos-fresh-install","approval":{"required":"storage-destruction"},"storage":{"device":"/dev/sda","partitions":[{"number":2,"size":null,"partuuid":null,"label":null,"filesystem":null},{"number":1,"size":null,"partuuid":null,"label":null,"filesystem":null}]}}"#;
    assert!(serde_json::from_str::<DeploymentPlan>(raw).is_err());
}

#[test]
fn invalid_hostname_json_is_rejected() {
    let raw = r#"{"host":{"name":"-bad-"},"environment":"nixos-installed-system","target":"nixos-existing-adoption","approval":{"required":"system-change"},"storage":null}"#;
    assert!(serde_json::from_str::<DeploymentPlan>(raw).is_err());
}

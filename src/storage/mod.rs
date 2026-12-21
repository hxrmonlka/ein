use std::time::Duration;

use crate::domain::environment::Observation;
use crate::domain::inventory::{
    Availability, DeviceKind, DeviceObservation, MountObservation, StorageInventory,
};
use crate::exec::{CommandRequest, ExecutionContext, Executor};

use crate::environment::probe::{Presence, SystemProbe};

const MOUNTS_PATH: &str = "/proc/self/mounts";
const LSBLK_COLUMNS: &str =
    "NAME,PATH,TYPE,SIZE,FSTYPE,LABEL,UUID,PARTUUID,PARTLABEL,PKNAME,MOUNTPOINTS";
const STORAGE_CONTEXT: &str = "storage";
const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

/// The storage manager owns storage inspection. For this milestone it
/// performs a strictly read-only inventory: block devices and their
/// parent relationships through `lsblk`, and current mounts through
/// `/proc/self/mounts`. Partitioning, formatting, identity assignment
/// and mounting belong to later milestones and are not reachable from
/// here.
pub struct StorageManager<'a> {
    executor: &'a dyn Executor,
    probe: &'a dyn SystemProbe,
}

impl<'a> StorageManager<'a> {
    pub fn new(executor: &'a dyn Executor, probe: &'a dyn SystemProbe) -> Self {
        Self { executor, probe }
    }

    /// Collects the read-only storage inventory. Each source carries an
    /// explicit availability so missing or incomplete information stays
    /// visible instead of being silently dropped.
    pub fn inventory(&self) -> StorageInventory {
        let (devices, device_source) = self.collect_devices();
        let (mounts, mount_source) = self.collect_mounts();
        StorageInventory::new(devices, device_source, mounts, mount_source)
    }

    /// The filesystem type the root directory is mounted from. This is
    /// the storage signal environment discovery needs to recognize
    /// live media, so the storage manager owns the read and the
    /// application layer hands it to the environment manager.
    pub fn root_filesystem(&self) -> Observation<String> {
        match self.probe.read_file(MOUNTS_PATH) {
            Presence::Found(content) => match parse_mounts(&content)
                .into_iter()
                .find(|mount| mount.mountpoint() == "/")
            {
                Some(mount) => match mount.filesystem() {
                    Some(filesystem) => Observation::detected(filesystem.clone()),
                    None => Observation::unavailable("the root mount has no filesystem type"),
                },
                None => Observation::unavailable("no root mount was found in /proc/self/mounts"),
            },
            Presence::Missing => Observation::unavailable(format!("{MOUNTS_PATH} is absent")),
            Presence::Failed { reason } => {
                Observation::unavailable(format!("could not read {MOUNTS_PATH}: {reason}"))
            }
        }
    }

    fn collect_devices(&self) -> (Vec<DeviceObservation>, Availability) {
        let request = lsblk_request();
        let report = self.executor.run(&request);
        if report.is_success() {
            return match parse_lsblk_devices(&report.stdout_lossy()) {
                Ok(devices) => (devices, Availability::available()),
                Err(reason) => (Vec::new(), Availability::unavailable(reason)),
            };
        }
        let reason = report
            .failure_description()
            .unwrap_or_else(|| "lsblk did not run successfully".to_owned());
        (Vec::new(), Availability::unavailable(reason))
    }

    fn collect_mounts(&self) -> (Vec<MountObservation>, Availability) {
        match self.probe.read_file(MOUNTS_PATH) {
            Presence::Found(content) => (parse_mounts(&content), Availability::available()),
            Presence::Missing => (
                Vec::new(),
                Availability::unavailable(format!("{MOUNTS_PATH} is absent")),
            ),
            Presence::Failed { reason } => (
                Vec::new(),
                Availability::unavailable(format!("could not read {MOUNTS_PATH}: {reason}")),
            ),
        }
    }
}

fn lsblk_request() -> CommandRequest {
    CommandRequest::new("lsblk", ExecutionContext::new(STORAGE_CONTEXT))
        .arg_value("--bytes")
        .arg_value("--json")
        .arg_value("--output")
        .arg_value(LSBLK_COLUMNS)
        .with_timeout(COMMAND_TIMEOUT)
}

/// Parses lsblk JSON output into observations. The mapping is
/// deliberately defensive: lsblk versions differ in which fields they
/// emit and whether they are null, so every field is optional.
fn parse_lsblk_devices(output: &str) -> Result<Vec<DeviceObservation>, String> {
    let value: serde_json::Value = serde_json::from_str(output)
        .map_err(|error| format!("lsblk output is not valid JSON: {error}"))?;
    let devices = value
        .get("blockdevices")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "lsblk JSON has no blockdevices array".to_owned())?;
    let mut observations = Vec::new();
    for device in devices {
        map_device_tree(device, None, &mut observations)?;
    }
    Ok(observations)
}

fn map_device_tree(
    value: &serde_json::Value,
    tree_parent: Option<&str>,
    observations: &mut Vec<DeviceObservation>,
) -> Result<(), String> {
    let name = value
        .get("name")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "lsblk device without a name".to_owned())?
        .to_owned();
    let parent = value
        .get("pkname")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .or_else(|| tree_parent.map(str::to_owned));
    let kind = DeviceKind::from_lsblk_type(
        value
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("other"),
    );
    let mountpoints = value
        .get("mountpoints")
        .and_then(serde_json::Value::as_array)
        .map(|points| {
            points
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    observations.push(DeviceObservation::new(
        name.clone(),
        optional_string(value, "path"),
        kind,
        size_bytes(value),
        parent,
        optional_string(value, "fstype"),
        optional_string(value, "label"),
        optional_string(value, "uuid"),
        optional_string(value, "partuuid"),
        optional_string(value, "partlabel"),
        mountpoints,
    ));
    if let Some(children) = value.get("children").and_then(serde_json::Value::as_array) {
        for child in children {
            map_device_tree(child, Some(&name), observations)?;
        }
    }
    Ok(())
}

fn optional_string(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

fn size_bytes(value: &serde_json::Value) -> Option<u64> {
    let size = value.get("size")?;
    if let Some(bytes) = size.as_u64() {
        return Some(bytes);
    }
    size.as_str().and_then(|text| text.parse().ok())
}

/// Parses `/proc/self/mounts`. Fields are separated by whitespace and
/// special characters are octal escapes, so decoding happens after
/// splitting.
fn parse_mounts(content: &str) -> Vec<MountObservation> {
    content
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let device = decode_mounts_field(fields.next()?);
            let mountpoint = decode_mounts_field(fields.next()?);
            let filesystem = decode_mounts_field(fields.next()?);
            let options = fields
                .next()
                .map(|raw| {
                    decode_mounts_field(raw)
                        .split(',')
                        .filter(|option| !option.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            Some(MountObservation::new(
                device,
                mountpoint,
                Some(filesystem),
                options,
            ))
        })
        .collect()
}

fn decode_mounts_field(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let octal_digits = bytes[index..].len() >= 4
            && bytes[index] == b'\\'
            && (index + 1..index + 4).all(|position| matches!(bytes[position], b'0'..=b'7'));
        if octal_digits {
            let value = ((bytes[index + 1] - b'0') as u32) << 6
                | ((bytes[index + 2] - b'0') as u32) << 3
                | ((bytes[index + 3] - b'0') as u32);
            decoded.push(value as u8);
            index += 4;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environment::probe::FixtureProbe;
    use crate::exec::{FakeExecutor, LaunchFailure, PlannedOutcome};

    const LSBLK_INSTALLER: &str =
        include_str!("../../tests/fixtures/environment/lsblk-installer.json");
    const LSBLK_INSTALLED: &str =
        include_str!("../../tests/fixtures/environment/lsblk-installed.json");
    const LSBLK_NON_NIXOS: &str =
        include_str!("../../tests/fixtures/environment/lsblk-non-nixos.json");

    fn installed_probe() -> FixtureProbe {
        FixtureProbe::default().file(
            "/proc/self/mounts",
            "/dev/nvme0n1p1 /boot vfat rw,relatime 0 0\n\
             /dev/nvme0n1p2 / btrfs rw,relatime,ssd 0 0\n",
        )
    }

    fn installer_mounts() -> String {
        "tmpfs / tmpfs rw,seclabel 0 0\n\
         proc /proc proc nosuid,noexec 0 0\n\
         /dev/sdz1 /mnt/boot vfat rw 0 0\n"
            .to_owned()
    }

    #[test]
    fn inventory_collects_devices_with_parent_relationships() {
        let executor = FakeExecutor::new();
        executor.plan(PlannedOutcome::success().stdout(LSBLK_INSTALLED));
        let probe = installed_probe();
        let manager = StorageManager::new(&executor, &probe);

        let inventory = manager.inventory();

        assert!(inventory.device_source().is_available());
        assert_eq!(inventory.devices().len(), 3);
        let disk = &inventory.devices()[0];
        assert_eq!(disk.name(), "nvme0n1");
        assert_eq!(disk.kind(), &DeviceKind::Disk);
        assert_eq!(disk.size_bytes(), Some(1000204886016));
        assert!(disk.parent().is_none());
        let boot_partition = &inventory.devices()[1];
        assert_eq!(boot_partition.name(), "nvme0n1p1");
        assert_eq!(boot_partition.parent().map(String::as_str), Some("nvme0n1"));
        assert_eq!(
            boot_partition.filesystem().map(String::as_str),
            Some("vfat")
        );
        assert_eq!(
            boot_partition.fs_uuid().map(String::as_str),
            Some("ABCD-EF01")
        );
        assert_eq!(
            boot_partition.partition_uuid().map(String::as_str),
            Some("aaaa1111-2222-3333-4444-555566667777")
        );
        assert_eq!(boot_partition.mountpoints(), ["/boot"]);
        let root_partition = &inventory.devices()[2];
        assert_eq!(
            root_partition.filesystem().map(String::as_str),
            Some("btrfs")
        );
    }

    #[test]
    fn inventory_collects_mount_entries() {
        let executor = FakeExecutor::new();
        executor.plan(PlannedOutcome::success().stdout(LSBLK_INSTALLED));
        let probe = installed_probe();
        let manager = StorageManager::new(&executor, &probe);

        let inventory = manager.inventory();

        assert!(inventory.mount_source().is_available());
        assert_eq!(inventory.mounts().len(), 2);
        let boot = &inventory.mounts()[0];
        assert_eq!(boot.device(), "/dev/nvme0n1p1");
        assert_eq!(boot.mountpoint(), "/boot");
        assert_eq!(boot.filesystem().map(String::as_str), Some("vfat"));
        assert_eq!(boot.options(), ["rw", "relatime"]);
    }

    #[test]
    fn inventory_reports_filesystem_signatures_from_the_installer_fixture() {
        let executor = FakeExecutor::new();
        executor.plan(PlannedOutcome::success().stdout(LSBLK_INSTALLER));
        let probe = FixtureProbe::default().file("/proc/self/mounts", &installer_mounts());
        let manager = StorageManager::new(&executor, &probe);

        let inventory = manager.inventory();

        assert!(inventory.device_source().is_available());
        let efi = &inventory.devices()[1];
        assert_eq!(efi.name(), "sdz1");
        assert_eq!(efi.fs_label().map(String::as_str), Some("NIXOS-BOOT"));
        assert_eq!(efi.partition_label().map(String::as_str), Some("ESP"));
        assert_eq!(efi.mountpoints(), ["/mnt/boot"]);
    }

    #[test]
    fn missing_lsblk_is_reported_as_unavailable() {
        let executor = FakeExecutor::new();
        executor.plan(PlannedOutcome::launch_failed(LaunchFailure::NotFound));
        let probe = installed_probe();
        let manager = StorageManager::new(&executor, &probe);

        let inventory = manager.inventory();

        assert!(!inventory.device_source().is_available());
        assert!(inventory.devices().is_empty());
        assert!(
            inventory
                .device_source()
                .reason()
                .expect("unavailable reason")
                .contains("executable not found")
        );
    }

    #[test]
    fn a_failing_lsblk_run_is_reported_with_the_failure() {
        let executor = FakeExecutor::new();
        executor.plan(PlannedOutcome::exit(32).stderr("lsblk: unknown column\n"));
        let probe = installed_probe();
        let manager = StorageManager::new(&executor, &probe);

        let inventory = manager.inventory();

        assert!(!inventory.device_source().is_available());
        assert!(
            inventory
                .device_source()
                .reason()
                .expect("unavailable reason")
                .contains("exited with status 32")
        );
    }

    #[test]
    fn invalid_lsblk_output_is_reported_as_unavailable() {
        let executor = FakeExecutor::new();
        executor.plan(PlannedOutcome::success().stdout("not json"));
        let probe = installed_probe();
        let manager = StorageManager::new(&executor, &probe);

        let inventory = manager.inventory();

        assert!(!inventory.device_source().is_available());
        assert!(
            inventory
                .device_source()
                .reason()
                .expect("unavailable reason")
                .contains("not valid JSON")
        );
    }

    #[test]
    fn incomplete_lsblk_entries_keep_the_fields_they_have() {
        let executor = FakeExecutor::new();
        executor.plan(PlannedOutcome::success().stdout(
            r#"{"blockdevices":[{"name":"sda","type":"disk","size":"123","children":[{"name":"sda1"}]}]}"#,
        ));
        let probe = FixtureProbe::default();
        let manager = StorageManager::new(&executor, &probe);

        let inventory = manager.inventory();

        assert!(inventory.device_source().is_available());
        assert_eq!(inventory.devices().len(), 2);
        let disk = &inventory.devices()[0];
        assert_eq!(disk.size_bytes(), Some(123));
        assert!(disk.filesystem().is_none());
        let partition = &inventory.devices()[1];
        assert_eq!(partition.name(), "sda1");
        assert_eq!(partition.parent().map(String::as_str), Some("sda"));
        assert!(partition.filesystem().is_none());
        assert!(partition.mountpoints().is_empty());
    }

    #[test]
    fn missing_mount_information_is_reported_as_unavailable() {
        let executor = FakeExecutor::new();
        executor.plan(PlannedOutcome::success().stdout(LSBLK_NON_NIXOS));
        let probe = FixtureProbe::default();
        let manager = StorageManager::new(&executor, &probe);

        let inventory = manager.inventory();

        assert!(inventory.device_source().is_available());
        assert!(!inventory.mount_source().is_available());
        assert!(inventory.mounts().is_empty());
        assert_eq!(
            inventory.mount_source().reason(),
            Some("/proc/self/mounts is absent")
        );
    }

    #[test]
    fn repeated_inventory_is_deterministic() {
        let executor = FakeExecutor::new();
        executor.plan(PlannedOutcome::success().stdout(LSBLK_NON_NIXOS));
        executor.plan(PlannedOutcome::success().stdout(LSBLK_NON_NIXOS));
        let probe = installed_probe();
        let manager = StorageManager::new(&executor, &probe);

        assert_eq!(manager.inventory(), manager.inventory());
    }

    #[test]
    fn inventory_only_runs_the_read_only_lsblk_command() {
        let executor = FakeExecutor::new();
        executor.plan(PlannedOutcome::success().stdout(LSBLK_NON_NIXOS));
        let probe = installed_probe();
        let manager = StorageManager::new(&executor, &probe);
        manager.inventory();

        let requests = executor.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].program(), "lsblk");
        assert_eq!(
            requests[0]
                .arguments()
                .iter()
                .map(|argument| argument.value())
                .collect::<Vec<_>>(),
            ["--bytes", "--json", "--output", LSBLK_COLUMNS]
        );
        assert_eq!(requests[0].context().subsystem(), "storage");
    }

    #[test]
    fn root_filesystem_is_read_from_the_mount_table() {
        let probe = installed_probe();
        let executor = FakeExecutor::new();
        let manager = StorageManager::new(&executor, &probe);

        assert_eq!(
            manager.root_filesystem(),
            Observation::detected("btrfs".to_owned())
        );
    }

    #[test]
    fn a_missing_root_mount_is_reported_as_unavailable() {
        let probe =
            FixtureProbe::default().file("/proc/self/mounts", "/dev/sda1 /boot vfat rw 0 0\n");
        let executor = FakeExecutor::new();
        let manager = StorageManager::new(&executor, &probe);

        assert!(matches!(
            manager.root_filesystem(),
            Observation::Unavailable { .. }
        ));
    }

    #[test]
    fn mount_fields_are_octal_decoded() {
        let executor = FakeExecutor::new();
        executor.plan(PlannedOutcome::success().stdout(LSBLK_NON_NIXOS));
        let probe = FixtureProbe::default().file(
            "/proc/self/mounts",
            "/dev/sda1 /mnt/white\\040space ext4 rw 0 0\n",
        );
        let manager = StorageManager::new(&executor, &probe);

        let inventory = manager.inventory();

        assert_eq!(inventory.mounts()[0].mountpoint(), "/mnt/white space");
    }
}

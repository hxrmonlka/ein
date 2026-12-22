use std::fmt::Write as _;

use crate::cli::{Cli, EnvironmentCommand, Subcommands};
use crate::domain::environment::{EnvironmentReport, Observation, OsRelease, UserIdentity};
use crate::domain::inventory::{
    Availability, DeviceObservation, MountObservation, StorageInventory,
};
use crate::domain::readiness::ReadinessReport;
use crate::environment::EnvironmentManager;
use crate::environment::probe::HostProbe;
use crate::error::EinError;
use crate::exec::ProcessExecutor;
use crate::logging;
use crate::storage::StorageManager;

pub fn run(cli: Cli) -> Result<(), EinError> {
    logging::init()?;
    tracing::debug!(version = version(), "starting ein");
    match cli.command {
        Subcommands::Version => {
            println!("ein {}", version());
            Ok(())
        }
        Subcommands::Environment {
            command: EnvironmentCommand::Inspect,
        } => run_inspect(),
        Subcommands::Environment {
            command: EnvironmentCommand::Doctor,
        } => run_doctor(),
    }
}

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn run_inspect() -> Result<(), EinError> {
    let executor = ProcessExecutor;
    let probe = HostProbe;
    let storage = StorageManager::new(&executor, &probe);
    let environment = EnvironmentManager::new(&executor, &probe);
    let root_filesystem = storage.root_filesystem();
    let report = environment.inspect(&root_filesystem);
    let inventory = storage.inventory();
    print!("{}", render_inspect(&report, &inventory));
    Ok(())
}

fn run_doctor() -> Result<(), EinError> {
    let executor = ProcessExecutor;
    let probe = HostProbe;
    let storage = StorageManager::new(&executor, &probe);
    let environment = EnvironmentManager::new(&executor, &probe);
    let root_filesystem = storage.root_filesystem();
    let readiness = environment.doctor(&root_filesystem);
    print!("{}", render_doctor(&readiness));
    readiness_exit(&readiness)
}

fn readiness_exit(report: &ReadinessReport) -> Result<(), EinError> {
    if report.is_ready() {
        return Ok(());
    }
    Err(EinError::Readiness {
        summary: report.preventing_areas().join(", "),
    })
}

fn render_inspect(report: &EnvironmentReport, inventory: &StorageInventory) -> String {
    let facts = report.facts();
    let mut out = String::new();
    let _ = writeln!(out, "environment facts:");
    fact_line(
        &mut out,
        "operating system",
        facts.operating_system().status(),
        &operating_system_text(facts.operating_system()),
    );
    fact_line(
        &mut out,
        "architecture",
        facts.architecture().status(),
        &observation_text(facts.architecture(), |architecture| {
            architecture.as_str().to_owned()
        }),
    );
    fact_line(
        &mut out,
        "kernel",
        facts.kernel().status(),
        &observation_text(facts.kernel(), |kernel| kernel.clone()),
    );
    fact_line(
        &mut out,
        "hostname",
        facts.hostname().status(),
        &observation_text(facts.hostname(), |name| name.clone()),
    );
    fact_line(
        &mut out,
        "user",
        facts.user().status(),
        &user_text(facts.user()),
    );
    fact_line(&mut out, "nix", facts.nix().status(), facts.nix().detail());

    let classification = report.classification();
    let _ = writeln!(out, "environment classification (inferred):");
    let _ = writeln!(out, "  {:<18} {}", "kind:", classification.kind());
    let _ = writeln!(out, "  {:<18} {}", "status:", classification.status());
    let _ = writeln!(out, "  {:<18} {}", "summary:", classification.summary());

    let _ = writeln!(out, "classification evidence (detected signals):");
    for evidence in report.evidence() {
        let _ = writeln!(
            out,
            "  {:<18} {:<34} {:<12} {}",
            evidence.signal(),
            evidence.source(),
            evidence.outcome().status(),
            evidence.outcome().describe()
        );
    }

    render_inventory(&mut out, inventory);
    out
}

fn render_doctor(report: &ReadinessReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "environment readiness:");
    for item in report.items() {
        let _ = writeln!(
            out,
            "  {:<18} {:<12} {}",
            item.area(),
            item.severity().as_str(),
            item.detail()
        );
    }
    let _ = writeln!(out, "summary: {}", report.summary());
    out
}

fn fact_line(out: &mut String, name: &str, status: &str, detail: &str) {
    let _ = writeln!(out, "  {:<18} {:<12} {}", name, status, detail);
}

fn operating_system_text(operating_system: &Observation<OsRelease>) -> String {
    match operating_system {
        Observation::Detected(os) => {
            let mut text = format!("id={}", os.id());
            if let Some(name) = os.name() {
                let _ = write!(text, " name={name}");
            }
            if let Some(version) = os.version() {
                let _ = write!(text, " version={version}");
            }
            text
        }
        Observation::Unavailable { reason } => reason.clone(),
    }
}

fn observation_text<T>(observation: &Observation<T>, render: impl Fn(&T) -> String) -> String {
    match observation {
        Observation::Detected(value) => render(value),
        Observation::Unavailable { reason } => reason.clone(),
    }
}

fn user_text(user: &Observation<UserIdentity>) -> String {
    match user {
        Observation::Detected(identity) => {
            let uid = identity
                .uid()
                .map(|uid| uid.to_string())
                .unwrap_or_else(|| "unknown".to_owned());
            let name = identity
                .name()
                .cloned()
                .unwrap_or_else(|| "unknown".to_owned());
            let home = identity
                .home()
                .cloned()
                .unwrap_or_else(|| "unknown".to_owned());
            format!("uid={uid} name={name} home={home}")
        }
        Observation::Unavailable { reason } => reason.clone(),
    }
}

fn render_inventory(out: &mut String, inventory: &StorageInventory) {
    let _ = writeln!(out, "storage inventory (read-only):");
    match inventory.device_source() {
        Availability::Available => {
            let devices = inventory.devices();
            let _ = writeln!(
                out,
                "  block devices: available ({} devices)",
                devices.len()
            );
            for device in devices {
                let _ = writeln!(out, "{}", device_line(device));
            }
        }
        Availability::Unavailable { reason } => {
            let _ = writeln!(out, "  block devices: unavailable ({reason})");
        }
    }
    match inventory.mount_source() {
        Availability::Available => {
            let mounts = inventory.mounts();
            let _ = writeln!(out, "  mounts: available ({} entries)", mounts.len());
            for mount in mounts {
                let _ = writeln!(out, "    - {}", mount_line(mount));
            }
        }
        Availability::Unavailable { reason } => {
            let _ = writeln!(out, "  mounts: unavailable ({reason})");
        }
    }
}

fn device_line(device: &DeviceObservation) -> String {
    let mut line = format!("    - {} {}", device.name(), device.kind());
    if let Some(path) = device.path() {
        let _ = write!(line, " path={path}");
    }
    if let Some(size) = device.size_bytes() {
        let _ = write!(line, " size={size}");
    }
    if let Some(parent) = device.parent() {
        let _ = write!(line, " parent={parent}");
    }
    if let Some(filesystem) = device.filesystem() {
        let _ = write!(line, " fstype={filesystem}");
    }
    if let Some(label) = device.fs_label() {
        let _ = write!(line, " label={label}");
    }
    if let Some(uuid) = device.fs_uuid() {
        let _ = write!(line, " fs-uuid={uuid}");
    }
    if let Some(uuid) = device.partition_uuid() {
        let _ = write!(line, " part-uuid={uuid}");
    }
    if let Some(label) = device.partition_label() {
        let _ = write!(line, " part-label={label}");
    }
    if !device.mountpoints().is_empty() {
        let _ = write!(line, " mounts={}", device.mountpoints().join(","));
    }
    line
}

fn mount_line(mount: &MountObservation) -> String {
    let mut line = format!("{} on {}", mount.device(), mount.mountpoint());
    if let Some(filesystem) = mount.filesystem() {
        let _ = write!(line, " type {filesystem}");
    }
    if !mount.options().is_empty() {
        let _ = write!(line, " options {}", mount.options().join(","));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::environment::{
        Architecture, ClassificationStatus, EnvironmentClassification, EnvironmentFacts,
        EnvironmentKind, Evidence, ToolStatus,
    };
    use crate::domain::inventory::{DeviceKind, MountObservation};
    use crate::domain::readiness::{ReadinessItem, ReadinessSummary};

    fn fixture_report() -> EnvironmentReport {
        let facts = EnvironmentFacts::new(
            Observation::detected(OsRelease::new(
                "nixos",
                Some("NixOS".to_owned()),
                Some("25.05".to_owned()),
            )),
            Observation::detected(Architecture::X86_64),
            Observation::detected("6.6.53".to_owned()),
            Observation::detected("nixos".to_owned()),
            Observation::detected(UserIdentity::new(
                Some(0),
                Some("root".to_owned()),
                Some("/root".to_owned()),
            )),
            ToolStatus::Usable {
                version: "nix (Nix) 2.24.10".to_owned(),
            },
        );
        let classification = EnvironmentClassification::new(
            EnvironmentKind::NixosInstallerLive,
            ClassificationStatus::Confirmed,
            "live-media markers were found",
        );
        let evidence = vec![
            Evidence::detected("os-release", "/etc/os-release", "id=nixos"),
            Evidence::inferred(
                "root-filesystem",
                "/proc/self/mounts",
                "a memory-backed root filesystem is characteristic of live media",
            ),
        ];
        EnvironmentReport::new(facts, classification, evidence)
    }

    fn fixture_inventory() -> StorageInventory {
        let device = DeviceObservation::new(
            "nvme0n1p1",
            Some("/dev/nvme0n1p1".to_owned()),
            DeviceKind::Partition,
            Some(1073741824),
            Some("nvme0n1".to_owned()),
            Some("vfat".to_owned()),
            Some("BOOT".to_owned()),
            Some("ABCD-EF01".to_owned()),
            Some("aaaa1111".to_owned()),
            Some("ESP".to_owned()),
            vec!["/boot".to_owned()],
        );
        let mount = MountObservation::new(
            "/dev/nvme0n1p1",
            "/boot",
            Some("vfat".to_owned()),
            vec!["rw".to_owned()],
        );
        StorageInventory::new(
            vec![device],
            Availability::available(),
            vec![mount],
            Availability::available(),
        )
    }

    #[test]
    fn inspect_rendering_lists_facts_classification_evidence_and_inventory() {
        let rendered = render_inspect(&fixture_report(), &fixture_inventory());

        assert!(rendered.starts_with("environment facts:\n"), "{rendered}");
        assert!(
            rendered.contains("operating system   detected     id=nixos name=NixOS version=25.05")
        );
        assert!(rendered.contains("  architecture       detected     x86_64"));
        assert!(rendered.contains("  user               detected     uid=0 name=root home=/root"));
        assert!(rendered.contains("  nix                usable       nix (Nix) 2.24.10"));
        assert!(rendered.contains("environment classification (inferred):"));
        assert!(rendered.contains("  kind:              nixos-installer-live"));
        assert!(rendered.contains("  status:            confirmed"));
        assert!(rendered.contains("classification evidence (detected signals):"));
        assert!(rendered.contains("os-release         /etc/os-release"));
        assert!(rendered.contains("detected     id=nixos"));
        assert!(rendered.contains("inferred     a memory-backed root filesystem"));
        assert!(rendered.contains("storage inventory (read-only):"));
        assert!(rendered.contains("block devices: available (1 devices)"));
        assert!(rendered.contains("parent=nvme0n1"));
        assert!(rendered.contains("mounts=/boot"));
        assert!(rendered.contains("mounts: available (1 entries)"));
        assert!(rendered.contains("/dev/nvme0n1p1 on /boot type vfat options rw"));
    }

    #[test]
    fn unavailable_facts_render_their_reason() {
        let facts = EnvironmentFacts::new(
            Observation::unavailable("/etc/os-release is absent"),
            Observation::unavailable("architecture unavailable"),
            Observation::unavailable("kernel unavailable"),
            Observation::unavailable("hostname unavailable"),
            Observation::unavailable("user unavailable"),
            ToolStatus::Absent,
        );
        let classification = EnvironmentClassification::new(
            EnvironmentKind::Unknown,
            ClassificationStatus::Insufficient,
            "not enough signals",
        );
        let report = EnvironmentReport::new(facts, classification, Vec::new());

        let rendered = render_inspect(&report, &fixture_inventory());

        assert!(rendered.contains("  operating system   unavailable  /etc/os-release is absent"));
        assert!(rendered.contains("  nix                absent       the tool was not found"));
        assert!(rendered.contains("  status:            insufficient"));
    }

    #[test]
    fn unavailable_inventory_sections_render_their_reason() {
        let inventory = StorageInventory::new(
            Vec::new(),
            Availability::unavailable("lsblk was not found"),
            Vec::new(),
            Availability::unavailable("/proc/self/mounts is absent"),
        );

        let rendered = render_inspect(&fixture_report(), &inventory);

        assert!(rendered.contains("block devices: unavailable (lsblk was not found)"));
        assert!(rendered.contains("mounts: unavailable (/proc/self/mounts is absent)"));
    }

    #[test]
    fn doctor_rendering_lists_items_and_summary() {
        let report = ReadinessReport::new(vec![
            ReadinessItem::ok("nix", "nix is usable (nix (Nix) 2.24.10)"),
            ReadinessItem::warning("lsblk", "storage inventory will be unavailable: missing"),
            ReadinessItem::blocking("permissions", "root is required"),
        ]);

        let rendered = render_doctor(&report);

        assert!(
            rendered.starts_with("environment readiness:\n"),
            "{rendered}"
        );
        assert!(
            rendered
                .contains("  nix                ok           nix is usable (nix (Nix) 2.24.10)")
        );
        assert!(rendered.contains(
            "  lsblk              warning      storage inventory will be unavailable: missing"
        ));
        assert!(rendered.contains("  permissions        blocking     root is required"));
        assert!(rendered.ends_with("summary: not ready\n"));
    }

    #[test]
    fn ready_doctor_renders_a_ready_summary() {
        let report = ReadinessReport::new(vec![ReadinessItem::ok("nix", "nix is usable")]);
        let rendered = render_doctor(&report);
        assert!(rendered.ends_with("summary: ready\n"));
    }

    #[test]
    fn readiness_exit_fails_with_the_preventing_areas() {
        let ready = ReadinessReport::new(vec![ReadinessItem::ok("nix", "usable")]);
        assert!(readiness_exit(&ready).is_ok());

        let not_ready = ReadinessReport::new(vec![
            ReadinessItem::ok("nix", "usable"),
            ReadinessItem::blocking("permissions", "root is required"),
            ReadinessItem::unsupported("classification", "ambiguous"),
        ]);
        let error = readiness_exit(&not_ready).expect_err("not ready must fail");
        assert!(matches!(error, EinError::Readiness { .. }));
        assert_eq!(
            error.to_string(),
            "environment is not ready: permissions (blocking), classification (unsupported)"
        );
        assert_eq!(error.exit_code(), 1);
    }

    #[test]
    fn readiness_summary_display_is_stable() {
        assert_eq!(ReadinessSummary::Ready.to_string(), "ready");
        assert_eq!(ReadinessSummary::NotReady.to_string(), "not ready");
    }
}

pub mod probe;

use std::time::Duration;

use crate::domain::environment::{
    Architecture, EnvironmentFacts, EnvironmentReport, Observation, OsRelease, ToolStatus,
    UserIdentity,
};
use crate::domain::readiness::ReadinessReport;
use crate::exec::{CommandRequest, ExecutionContext, Executor};

use probe::{Presence, SystemProbe};

mod classify;
mod doctor;

const OS_RELEASE_PATH: &str = "/etc/os-release";
const NIXOS_SENTINEL_PATH: &str = "/etc/NIXOS";
const CURRENT_SYSTEM_PATH: &str = "/run/current-system";
const SYSTEM_PROFILE_PATH: &str = "/nix/var/nix/profiles/system";
const NIX_STORE_PATH: &str = "/nix/store";
const LIVE_STORE_PATH: &str = "/nix/.ro-store";
const KERNEL_RELEASE_PATH: &str = "/proc/sys/kernel/osrelease";
const HOSTNAME_PATH: &str = "/etc/hostname";
const ENVIRONMENT_CONTEXT: &str = "environment";
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Every raw signal the environment manager collects before
/// classification. The classification consumes exactly this struct, so
/// fixture tests can build it directly and stay deterministic.
pub(crate) struct CollectedSignals {
    pub(crate) os_release: Presence<OsRelease>,
    pub(crate) nixos_sentinel: Presence<()>,
    pub(crate) current_system: Presence<String>,
    pub(crate) system_profile: Presence<String>,
    pub(crate) nix_store: Presence<()>,
    pub(crate) live_store: Presence<()>,
    pub(crate) root_filesystem: Observation<String>,
    pub(crate) nix: ToolStatus,
}

/// The environment manager owns environment discovery. It reads the
/// running system through a [`SystemProbe`], probes external tools
/// through the [`Executor`], and classifies the environment without
/// ever writing to it.
pub struct EnvironmentManager<'a> {
    executor: &'a dyn Executor,
    probe: &'a dyn SystemProbe,
}

impl<'a> EnvironmentManager<'a> {
    pub fn new(executor: &'a dyn Executor, probe: &'a dyn SystemProbe) -> Self {
        Self { executor, probe }
    }

    /// Inspects the environment and produces the typed report: facts,
    /// classification and evidence. The root filesystem type comes from
    /// the storage manager because filesystem information is storage
    /// information; the application layer coordinates the two.
    pub fn inspect(&self, root_filesystem: &Observation<String>) -> EnvironmentReport {
        let signals = self.collect(root_filesystem);
        let (classification, evidence) = classify::classify(&signals);
        let facts = self.facts(&signals);
        EnvironmentReport::new(facts, classification, evidence)
    }

    /// Evaluates deployment readiness: dependencies, permissions and
    /// how confident the classification is. Doctor reports findings
    /// with severities and never repairs anything.
    pub fn doctor(&self, root_filesystem: &Observation<String>) -> ReadinessReport {
        let signals = self.collect(root_filesystem);
        let (classification, _) = classify::classify(&signals);
        let lsblk = self.probe_tool("lsblk", &["--version"]);
        doctor::evaluate(&classification, &signals.nix, &lsblk, self.probe.user_id())
    }

    fn collect(&self, root_filesystem: &Observation<String>) -> CollectedSignals {
        CollectedSignals {
            os_release: match self.probe.read_file(OS_RELEASE_PATH) {
                Presence::Found(content) => parse_os_release(&content),
                Presence::Missing => Presence::Missing,
                Presence::Failed { reason } => Presence::failed(reason),
            },
            nixos_sentinel: self.probe.path_exists(NIXOS_SENTINEL_PATH),
            current_system: self.probe.read_link(CURRENT_SYSTEM_PATH),
            system_profile: self.probe.read_link(SYSTEM_PROFILE_PATH),
            nix_store: self.probe.path_exists(NIX_STORE_PATH),
            live_store: self.probe.path_exists(LIVE_STORE_PATH),
            root_filesystem: root_filesystem.clone(),
            nix: self.probe_tool("nix", &["--version"]),
        }
    }

    /// Runs one read-only dependency probe through the execution
    /// manager. Every external command ein runs during environment
    /// discovery goes through here, so fake executors can script the
    /// results and tests can assert the exact command vectors.
    fn probe_tool(&self, program: &str, arguments: &[&str]) -> ToolStatus {
        let mut request = CommandRequest::new(program, ExecutionContext::new(ENVIRONMENT_CONTEXT));
        for argument in arguments {
            request = request.arg_value(*argument);
        }
        let request = request.with_timeout(PROBE_TIMEOUT);
        let report = self.executor.run(&request);
        if report.is_success() {
            return ToolStatus::Usable {
                version: report.stdout_lossy().trim().to_owned(),
            };
        }
        match report.outcome() {
            crate::exec::ExecutionOutcome::LaunchFailed(crate::exec::LaunchFailure::NotFound) => {
                ToolStatus::Absent
            }
            _ => ToolStatus::Unusable {
                detail: report
                    .failure_description()
                    .unwrap_or_else(|| "the tool did not run successfully".to_owned()),
            },
        }
    }

    fn facts(&self, signals: &CollectedSignals) -> EnvironmentFacts {
        let operating_system = observation_of(signals.os_release.clone(), OS_RELEASE_PATH);
        let kernel_release = self.probe.read_file(KERNEL_RELEASE_PATH);
        let kernel = non_empty(
            observation_of(
                kernel_release.map(|content| content.trim().to_owned()),
                KERNEL_RELEASE_PATH,
            ),
            "the kernel release is empty",
        );
        let hostname_raw = self.probe.read_file(HOSTNAME_PATH);
        let hostname = non_empty(
            observation_of(
                hostname_raw.map(|content| content.trim().to_owned()),
                HOSTNAME_PATH,
            ),
            "the host name is empty",
        );
        let user = UserIdentity::new(
            self.probe.user_id(),
            self.probe
                .env_var("USER")
                .or_else(|| self.probe.env_var("LOGNAME")),
            self.probe.env_var("HOME"),
        );
        EnvironmentFacts::new(
            operating_system,
            Observation::detected(Architecture::detect(std::env::consts::ARCH)),
            kernel,
            hostname,
            Observation::detected(user),
            signals.nix.clone(),
        )
    }
}

fn observation_of<T>(presence: Presence<T>, source: &str) -> Observation<T> {
    match presence {
        Presence::Found(value) => Observation::Detected(value),
        Presence::Missing => Observation::unavailable(format!("{source} is absent")),
        Presence::Failed { reason } => {
            Observation::unavailable(format!("could not read {source}: {reason}"))
        }
    }
}

fn non_empty(observation: Observation<String>, empty_reason: &str) -> Observation<String> {
    match observation {
        Observation::Detected(value) if value.is_empty() => Observation::unavailable(empty_reason),
        other => other,
    }
}

/// Parses os-release content. An os-release without an `ID` cannot
/// identify the operating system and is reported as failed evidence.
pub(crate) fn parse_os_release(content: &str) -> Presence<OsRelease> {
    let mut id = None;
    let mut name = None;
    let mut version = None;
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"').to_owned();
        match key.trim() {
            "ID" => id = Some(value),
            "NAME" => name = Some(value),
            "VERSION_ID" => version = Some(value),
            _ => {}
        }
    }
    match id {
        Some(id) if !id.is_empty() => Presence::found(OsRelease::new(id, name, version)),
        Some(_) => Presence::failed("os-release does not contain an ID"),
        None => Presence::failed("os-release does not contain an ID"),
    }
}

#[cfg(test)]
mod tests {
    use super::probe::FixtureProbe;
    use super::*;
    use crate::domain::environment::{ClassificationStatus, EnvironmentKind};
    use crate::exec::{FakeExecutor, LaunchFailure, PlannedOutcome};

    const NIXOS_SYSTEM_STORE_PATH: &str = "/nix/store/abc-nixos-system-ekpyrosis-25.05";
    const ISO_SYSTEM_STORE_PATH: &str = "/nix/store/abc-nixos-system-nixos-25.05";
    const NIX_VERSION: &str = "nix (Nix) 2.24.10";

    fn os_release_nixos() -> String {
        "ID=nixos\nNAME=\"NixOS\"\nVERSION_ID=\"25.05\"\n".to_owned()
    }

    fn os_release_other(id: &str) -> String {
        format!("ID={id}\nNAME=\"Other Linux\"\nVERSION_ID=\"1.0\"\n")
    }

    fn installed_probe() -> FixtureProbe {
        FixtureProbe::default()
            .file("/etc/os-release", &os_release_nixos())
            .path("/etc/NIXOS")
            .link("/run/current-system", NIXOS_SYSTEM_STORE_PATH)
            .link("/nix/var/nix/profiles/system", NIXOS_SYSTEM_STORE_PATH)
            .path("/nix/store")
            .file("/proc/sys/kernel/osrelease", "6.6.53\n")
            .file("/etc/hostname", "ekpyrosis\n")
            .variable("USER", "root")
            .variable("HOME", "/root")
            .uid(Some(0))
    }

    fn installer_probe() -> FixtureProbe {
        FixtureProbe::default()
            .file("/etc/os-release", &os_release_nixos())
            .path("/etc/NIXOS")
            .link("/run/current-system", ISO_SYSTEM_STORE_PATH)
            .path("/nix/store")
            .path("/nix/.ro-store")
            .file("/proc/sys/kernel/osrelease", "6.6.53\n")
            .file("/etc/hostname", "nixos\n")
            .variable("USER", "root")
            .variable("HOME", "/root")
            .uid(Some(0))
    }

    fn non_nixos_probe(id: &str) -> FixtureProbe {
        FixtureProbe::default()
            .file("/etc/os-release", &os_release_other(id))
            .file("/proc/sys/kernel/osrelease", "6.12.8\n")
            .file("/etc/hostname", "kobo\n")
            .variable("USER", "alice")
            .variable("HOME", "/home/alice")
            .uid(Some(1000))
    }

    fn executor_with_nix() -> FakeExecutor {
        let executor = FakeExecutor::new();
        executor.plan(PlannedOutcome::success().stdout(format!("{NIX_VERSION}\n")));
        executor
    }

    fn executor_without_nix() -> FakeExecutor {
        let executor = FakeExecutor::new();
        executor.plan(PlannedOutcome::launch_failed(LaunchFailure::NotFound));
        executor
    }

    fn inspect_with(
        probe: &FixtureProbe,
        executor: &FakeExecutor,
        root_filesystem: &str,
    ) -> EnvironmentReport {
        let manager = EnvironmentManager::new(executor, probe);
        manager.inspect(&Observation::detected(root_filesystem.to_owned()))
    }

    #[test]
    fn installed_nixos_environments_are_confirmed() {
        let probe = installed_probe();
        let executor = executor_with_nix();
        let report = inspect_with(&probe, &executor, "ext4");

        let classification = report.classification();
        assert_eq!(classification.kind(), EnvironmentKind::NixosInstalledSystem);
        assert_eq!(classification.status(), ClassificationStatus::Confirmed);
        assert!(
            report
                .facts()
                .operating_system()
                .as_detected()
                .is_some_and(|os| os.id() == "nixos")
        );
    }

    #[test]
    fn installer_iso_environments_are_confirmed() {
        let probe = installer_probe();
        let executor = executor_with_nix();
        let report = inspect_with(&probe, &executor, "tmpfs");

        let classification = report.classification();
        assert_eq!(classification.kind(), EnvironmentKind::NixosInstallerLive);
        assert_eq!(classification.status(), ClassificationStatus::Confirmed);
    }

    #[test]
    fn supported_non_nixos_environments_are_confirmed() {
        let probe = non_nixos_probe("void");
        let executor = executor_with_nix();
        let report = inspect_with(&probe, &executor, "ext4");

        let classification = report.classification();
        assert_eq!(
            classification.kind(),
            EnvironmentKind::NonNixosHomeManagerCapable
        );
        assert_eq!(classification.status(), ClassificationStatus::Confirmed);
        assert!(
            report
                .facts()
                .operating_system()
                .as_detected()
                .is_some_and(|os| os.id() == "void")
        );
    }

    #[test]
    fn a_single_nixos_signal_stays_insufficient() {
        let probe = FixtureProbe::default()
            .file("/etc/os-release", &os_release_nixos())
            .uid(Some(0));
        let executor = executor_with_nix();
        let report = inspect_with(&probe, &executor, "ext4");

        assert_eq!(report.classification().kind(), EnvironmentKind::Unknown);
        assert_eq!(
            report.classification().status(),
            ClassificationStatus::Insufficient
        );
    }

    #[test]
    fn empty_environments_stay_insufficient() {
        let probe = FixtureProbe::default().uid(Some(0));
        let executor = executor_with_nix();
        let report = inspect_with(&probe, &executor, "ext4");

        assert_eq!(report.classification().kind(), EnvironmentKind::Unknown);
        assert_eq!(
            report.classification().status(),
            ClassificationStatus::Insufficient
        );
    }

    #[test]
    fn nixos_markers_without_os_release_are_still_multi_signal() {
        let probe = FixtureProbe::default()
            .path("/etc/NIXOS")
            .link("/run/current-system", NIXOS_SYSTEM_STORE_PATH)
            .link("/nix/var/nix/profiles/system", NIXOS_SYSTEM_STORE_PATH)
            .path("/nix/store")
            .uid(Some(0));
        let executor = executor_with_nix();
        let report = inspect_with(&probe, &executor, "ext4");

        assert_eq!(
            report.classification().kind(),
            EnvironmentKind::NixosInstalledSystem
        );
        assert_eq!(
            report.classification().status(),
            ClassificationStatus::Confirmed
        );
    }

    #[test]
    fn conflicting_os_release_is_reported_as_contradictory() {
        let probe = non_nixos_probe("void")
            .path("/etc/NIXOS")
            .link("/run/current-system", NIXOS_SYSTEM_STORE_PATH);
        let executor = executor_with_nix();
        let report = inspect_with(&probe, &executor, "ext4");

        assert_eq!(report.classification().kind(), EnvironmentKind::Unknown);
        assert_eq!(
            report.classification().status(),
            ClassificationStatus::Contradictory
        );
        assert!(report.classification().summary().contains("conflict"));
    }

    #[test]
    fn profile_and_live_store_together_are_contradictory() {
        let probe = installed_probe().path("/nix/.ro-store");
        let executor = executor_with_nix();
        let report = inspect_with(&probe, &executor, "tmpfs");

        assert_eq!(report.classification().kind(), EnvironmentKind::Unknown);
        assert_eq!(
            report.classification().status(),
            ClassificationStatus::Contradictory
        );
    }

    #[test]
    fn nixos_markers_without_a_placeable_layout_stay_insufficient() {
        // A chroot-like environment: NixOS signals exist, but neither a
        // system profile nor live-media markers say whether it is an
        // installed system or a live image.
        let probe = FixtureProbe::default()
            .file("/etc/os-release", &os_release_nixos())
            .path("/nix/store")
            .uid(Some(0));
        let executor = executor_with_nix();
        let report = inspect_with(&probe, &executor, "ext4");

        assert_eq!(report.classification().kind(), EnvironmentKind::Unknown);
        assert_eq!(
            report.classification().status(),
            ClassificationStatus::Insufficient
        );
    }

    #[test]
    fn a_memory_backed_root_supports_the_installer_classification() {
        // The same signals as an installed system except that the
        // system profile is absent and the root filesystem is tmpfs:
        // the live-media signal carries the classification.
        let probe = FixtureProbe::default()
            .file("/etc/os-release", &os_release_nixos())
            .path("/etc/NIXOS")
            .link("/run/current-system", ISO_SYSTEM_STORE_PATH)
            .path("/nix/store")
            .file("/proc/sys/kernel/osrelease", "6.6.53\n")
            .uid(Some(0));
        let executor = executor_with_nix();
        let report = inspect_with(&probe, &executor, "tmpfs");

        assert_eq!(
            report.classification().kind(),
            EnvironmentKind::NixosInstallerLive
        );
    }

    #[test]
    fn repeated_inspection_is_deterministic() {
        let probe = installer_probe();
        let first_executor = executor_with_nix();
        let second_executor = executor_with_nix();
        let root = Observation::detected("tmpfs".to_owned());
        let first = EnvironmentManager::new(&first_executor, &probe).inspect(&root);
        let second = EnvironmentManager::new(&second_executor, &probe).inspect(&root);
        assert_eq!(first, second);
    }

    #[test]
    fn inspection_only_invokes_read_only_commands_with_expected_vectors() {
        let probe = installer_probe();
        let executor = executor_with_nix();
        let manager = EnvironmentManager::new(&executor, &probe);
        manager.inspect(&Observation::detected("tmpfs".to_owned()));

        let requests = executor.requests();
        assert_eq!(requests.len(), 1, "inspect runs exactly one command");
        let request = &requests[0];
        assert_eq!(request.program(), "nix");
        assert_eq!(
            request
                .arguments()
                .iter()
                .map(|argument| argument.value())
                .collect::<Vec<_>>(),
            ["--version"]
        );
        assert_eq!(request.context().subsystem(), "environment");
    }

    #[test]
    fn facts_report_host_identity_and_user_information() {
        let probe = installed_probe();
        let executor = executor_with_nix();
        let manager = EnvironmentManager::new(&executor, &probe);
        let report = manager.inspect(&Observation::detected("ext4".to_owned()));
        let facts = report.facts();

        assert_eq!(
            facts.hostname().as_detected().map(String::as_str),
            Some("ekpyrosis")
        );
        assert_eq!(
            facts.kernel().as_detected().map(String::as_str),
            Some("6.6.53")
        );
        let user = facts.user().as_detected().expect("user facts");
        assert_eq!(user.uid(), Some(0));
        assert_eq!(user.name().map(String::as_str), Some("root"));
        assert_eq!(user.home().map(String::as_str), Some("/root"));
        assert_eq!(
            facts.nix(),
            &ToolStatus::Usable {
                version: NIX_VERSION.to_owned()
            }
        );
    }

    #[test]
    fn unavailable_host_facts_are_reported_without_guessing() {
        let probe = FixtureProbe::default()
            .file("/etc/os-release", "ID=nixos\n")
            .uid(None);
        let executor = executor_with_nix();
        let manager = EnvironmentManager::new(&executor, &probe);
        let report = manager.inspect(&Observation::unavailable("no mounts"));

        assert_eq!(report.facts().hostname().status(), "unavailable");
        assert_eq!(report.facts().kernel().status(), "unavailable");
        assert!(report.facts().user().as_detected().is_some());
        assert_eq!(
            report.facts().user().as_detected().and_then(|u| u.uid()),
            None
        );
    }

    #[test]
    fn missing_nix_is_reported_as_absent() {
        let probe = non_nixos_probe("void");
        let executor = executor_without_nix();
        let report = inspect_with(&probe, &executor, "ext4");

        assert_eq!(report.facts().nix(), &ToolStatus::Absent);
    }

    #[test]
    fn a_failing_nix_probe_is_reported_as_unusable() {
        let probe = non_nixos_probe("void");
        let executor = FakeExecutor::new();
        executor.plan(PlannedOutcome::exit(1).stderr("nix: something went wrong\n"));
        let report = inspect_with(&probe, &executor, "ext4");

        let nix = &report.facts().nix();
        assert_eq!(nix.status(), "unusable");
        assert!(
            nix.detail().contains("'nix' exited with status 1"),
            "{}",
            nix.detail()
        );
    }

    #[test]
    fn doctor_reports_missing_dependencies_and_permissions() {
        let probe = non_nixos_probe("void").uid(Some(1000));
        let executor = executor_without_nix();
        executor.plan(PlannedOutcome::launch_failed(LaunchFailure::NotFound));
        let manager = EnvironmentManager::new(&executor, &probe);
        let readiness = manager.doctor(&Observation::detected("ext4".to_owned()));

        assert!(!readiness.is_ready());
        let nix_item = readiness
            .items()
            .iter()
            .find(|item| item.area() == "nix")
            .expect("nix item");
        assert_eq!(nix_item.severity().as_str(), "blocking");
        let lsblk_item = readiness
            .items()
            .iter()
            .find(|item| item.area() == "lsblk")
            .expect("lsblk item");
        assert_eq!(lsblk_item.severity().as_str(), "warning");
        let permissions_item = readiness
            .items()
            .iter()
            .find(|item| item.area() == "permissions")
            .expect("permissions item");
        assert_eq!(permissions_item.severity().as_str(), "ok");
        let classification_item = readiness
            .items()
            .iter()
            .find(|item| item.area() == "classification")
            .expect("classification item");
        assert_eq!(classification_item.severity().as_str(), "ok");
    }

    #[test]
    fn doctor_reports_missing_root_on_nixos_environments() {
        let probe = installed_probe().uid(Some(1000));
        let executor = executor_with_nix();
        executor.plan(PlannedOutcome::success().stdout("lsblk 2.39\n"));
        let manager = EnvironmentManager::new(&executor, &probe);
        let readiness = manager.doctor(&Observation::detected("ext4".to_owned()));

        let permissions_item = readiness
            .items()
            .iter()
            .find(|item| item.area() == "permissions")
            .expect("permissions item");
        assert_eq!(permissions_item.severity().as_str(), "blocking");
        assert!(!readiness.is_ready());
    }

    #[test]
    fn doctor_flags_inconclusive_classifications_as_unsupported() {
        let probe = FixtureProbe::default().uid(Some(0));
        let executor = executor_with_nix();
        executor.plan(PlannedOutcome::success().stdout("lsblk 2.39\n"));
        let manager = EnvironmentManager::new(&executor, &probe);
        let readiness = manager.doctor(&Observation::detected("ext4".to_owned()));

        let classification_item = readiness
            .items()
            .iter()
            .find(|item| item.area() == "classification")
            .expect("classification item");
        assert_eq!(classification_item.severity().as_str(), "unsupported");
        assert!(!readiness.is_ready());
    }

    #[test]
    fn doctor_requires_lsblk_on_installer_environments() {
        let probe = installer_probe().uid(Some(0));
        let executor = executor_with_nix();
        executor.plan(PlannedOutcome::launch_failed(LaunchFailure::NotFound));
        let manager = EnvironmentManager::new(&executor, &probe);
        let readiness = manager.doctor(&Observation::detected("tmpfs".to_owned()));

        let lsblk_item = readiness
            .items()
            .iter()
            .find(|item| item.area() == "lsblk")
            .expect("lsblk item");
        assert_eq!(lsblk_item.severity().as_str(), "blocking");
    }

    #[test]
    fn doctor_uses_fake_execution_only() {
        let probe = installer_probe().uid(Some(0));
        let executor = executor_with_nix();
        executor.plan(PlannedOutcome::success().stdout("lsblk 2.39\n"));
        let manager = EnvironmentManager::new(&executor, &probe);
        manager.doctor(&Observation::detected("tmpfs".to_owned()));

        let requests = executor.requests();
        assert_eq!(requests.len(), 2, "doctor probes nix and lsblk");
        assert_eq!(requests[0].program(), "nix");
        assert_eq!(requests[1].program(), "lsblk");
        assert_eq!(
            requests[1]
                .arguments()
                .iter()
                .map(|argument| argument.value())
                .collect::<Vec<_>>(),
            ["--version"]
        );
    }

    #[test]
    fn os_release_parsing_extracts_id_name_and_version() {
        let parsed = parse_os_release(&os_release_nixos());
        let os = parsed.as_found().expect("parsed os-release");
        assert_eq!(os.id(), "nixos");
        assert_eq!(os.name().map(String::as_str), Some("NixOS"));
        assert_eq!(os.version().map(String::as_str), Some("25.05"));
    }

    #[test]
    fn os_release_without_an_id_is_failed_evidence() {
        let parsed = parse_os_release("NAME=\"Broken\"\n");
        assert!(matches!(parsed, Presence::Failed { .. }));
    }

    #[test]
    fn empty_and_commented_os_release_lines_are_ignored() {
        let parsed = parse_os_release("# comment\n\nID=debian\n");
        let os = parsed.as_found().expect("parsed os-release");
        assert_eq!(os.id(), "debian");
        assert!(os.name().is_none());
    }
}

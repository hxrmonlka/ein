use std::fmt;

use serde::{Deserialize, Serialize};

use super::target::DeploymentTarget;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EnvironmentKind {
    NixosInstallerLive,
    NixosInstalledSystem,
    NonNixosHomeManagerCapable,
    Unsupported,
    Unknown,
}

impl EnvironmentKind {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::NixosInstallerLive => "nixos-installer-live",
            Self::NixosInstalledSystem => "nixos-installed-system",
            Self::NonNixosHomeManagerCapable => "non-nixos-home-manager-capable",
            Self::Unsupported => "unsupported",
            Self::Unknown => "unknown",
        }
    }

    pub const fn supports_target(&self, target: &DeploymentTarget) -> bool {
        matches!(
            (self, target),
            (
                Self::NixosInstallerLive,
                DeploymentTarget::NixosFreshInstall
            ) | (
                Self::NixosInstalledSystem,
                DeploymentTarget::NixosExistingAdoption
            ) | (
                Self::NonNixosHomeManagerCapable,
                DeploymentTarget::HomeManagerStandalone
            )
        )
    }
}

impl fmt::Display for EnvironmentKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_identifiers_are_stable() {
        assert_eq!(
            EnvironmentKind::NixosInstallerLive.as_str(),
            "nixos-installer-live"
        );
        assert_eq!(
            EnvironmentKind::NixosInstalledSystem.as_str(),
            "nixos-installed-system"
        );
        assert_eq!(
            EnvironmentKind::NonNixosHomeManagerCapable.as_str(),
            "non-nixos-home-manager-capable"
        );
        assert_eq!(EnvironmentKind::Unsupported.as_str(), "unsupported");
        assert_eq!(EnvironmentKind::Unknown.as_str(), "unknown");
    }

    #[test]
    fn each_environment_supports_exactly_one_target() {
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
                let supported = environment.supports_target(&target);
                let expected = matches!(
                    (environment, target),
                    (
                        EnvironmentKind::NixosInstallerLive,
                        DeploymentTarget::NixosFreshInstall
                    ) | (
                        EnvironmentKind::NixosInstalledSystem,
                        DeploymentTarget::NixosExistingAdoption
                    ) | (
                        EnvironmentKind::NonNixosHomeManagerCapable,
                        DeploymentTarget::HomeManagerStandalone
                    )
                );
                assert_eq!(supported, expected, "{environment} against {target}");
            }
        }
    }

    #[test]
    fn environments_round_trip_through_json() {
        for environment in [
            EnvironmentKind::NixosInstallerLive,
            EnvironmentKind::NixosInstalledSystem,
            EnvironmentKind::NonNixosHomeManagerCapable,
            EnvironmentKind::Unsupported,
            EnvironmentKind::Unknown,
        ] {
            let json = serde_json::to_string(&environment).unwrap();
            assert_eq!(json, format!("\"{}\"", environment.as_str()));
            let parsed: EnvironmentKind = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, environment, "{json}");
        }
    }

    #[test]
    fn unknown_environment_strings_are_rejected() {
        assert!(serde_json::from_str::<EnvironmentKind>("\"arch-linux\"").is_err());
        assert!(serde_json::from_str::<EnvironmentKind>("\"\"").is_err());
        assert!(serde_json::from_str::<EnvironmentKind>("\"nixos-installer\"").is_err());
    }
}

/// A fact about the running environment: either detected or explicitly
/// unavailable together with the reason. Unavailable facts are never
/// guessed, so reporting can always distinguish knowledge from absence
/// of knowledge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observation<T> {
    Detected(T),
    Unavailable { reason: String },
}

impl<T> Observation<T> {
    pub const fn detected(value: T) -> Self {
        Self::Detected(value)
    }

    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::Unavailable {
            reason: reason.into(),
        }
    }

    pub fn as_detected(&self) -> Option<&T> {
        match self {
            Self::Detected(value) => Some(value),
            Self::Unavailable { .. } => None,
        }
    }

    pub fn unavailable_reason(&self) -> Option<&str> {
        match self {
            Self::Detected(_) => None,
            Self::Unavailable { reason } => Some(reason),
        }
    }

    pub const fn status(&self) -> &'static str {
        match self {
            Self::Detected(_) => "detected",
            Self::Unavailable { .. } => "unavailable",
        }
    }

    pub fn map<U>(self, convert: impl FnOnce(T) -> U) -> Observation<U> {
        match self {
            Self::Detected(value) => Observation::Detected(convert(value)),
            Self::Unavailable { reason } => Observation::Unavailable { reason },
        }
    }
}

/// The operating system identity as reported by os-release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsRelease {
    id: String,
    name: Option<String>,
    version: Option<String>,
}

impl OsRelease {
    pub fn new(id: impl Into<String>, name: Option<String>, version: Option<String>) -> Self {
        Self {
            id: id.into(),
            name,
            version,
        }
    }

    pub fn id(&self) -> &str {
        self.id.as_str()
    }

    pub const fn name(&self) -> Option<&String> {
        self.name.as_ref()
    }

    pub const fn version(&self) -> Option<&String> {
        self.version.as_ref()
    }
}

/// The instruction set architecture ein is running on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Architecture {
    X86_64,
    Aarch64,
    Riscv64,
    Other { name: String },
}

impl Architecture {
    /// Maps the architecture constant of the running binary to the
    /// typed architecture. The binary architecture is the environment
    /// architecture because ein never runs cross-architecture.
    pub fn detect(runtime_architecture: &str) -> Self {
        match runtime_architecture {
            "x86_64" => Self::X86_64,
            "aarch64" => Self::Aarch64,
            "riscv64" => Self::Riscv64,
            other => Self::Other {
                name: other.to_owned(),
            },
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
            Self::Riscv64 => "riscv64",
            Self::Other { name } => name,
        }
    }
}

impl fmt::Display for Architecture {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// How an external dependency behaved when ein probed it. Probing is a
/// read-only command run, so every state except a successful run is an
/// explicit, reportable condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolStatus {
    Usable { version: String },
    Unusable { detail: String },
    Absent,
    Unavailable { reason: String },
}

impl ToolStatus {
    pub const fn is_usable(&self) -> bool {
        matches!(self, Self::Usable { .. })
    }

    pub const fn status(&self) -> &'static str {
        match self {
            Self::Usable { .. } => "usable",
            Self::Unusable { .. } => "unusable",
            Self::Absent => "absent",
            Self::Unavailable { .. } => "unavailable",
        }
    }

    pub fn detail(&self) -> &str {
        match self {
            Self::Usable { version } => version,
            Self::Unusable { detail } => detail,
            Self::Absent => "the tool was not found",
            Self::Unavailable { reason } => reason,
        }
    }
}

/// The current user and the home-directory information relevant to
/// deployment. Individual pieces can be missing without making the
/// whole identity unavailable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserIdentity {
    uid: Option<u32>,
    name: Option<String>,
    home: Option<String>,
}

impl UserIdentity {
    pub fn new(uid: Option<u32>, name: Option<String>, home: Option<String>) -> Self {
        Self { uid, name, home }
    }

    pub const fn uid(&self) -> Option<u32> {
        self.uid
    }

    pub const fn name(&self) -> Option<&String> {
        self.name.as_ref()
    }

    pub const fn home(&self) -> Option<&String> {
        self.home.as_ref()
    }
}

/// The detected facts collected during environment inspection. Facts
/// are reported per field so missing information never hides the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentFacts {
    operating_system: Observation<OsRelease>,
    architecture: Observation<Architecture>,
    kernel: Observation<String>,
    hostname: Observation<String>,
    user: Observation<UserIdentity>,
    nix: ToolStatus,
}

impl EnvironmentFacts {
    pub fn new(
        operating_system: Observation<OsRelease>,
        architecture: Observation<Architecture>,
        kernel: Observation<String>,
        hostname: Observation<String>,
        user: Observation<UserIdentity>,
        nix: ToolStatus,
    ) -> Self {
        Self {
            operating_system,
            architecture,
            kernel,
            hostname,
            user,
            nix,
        }
    }

    pub const fn operating_system(&self) -> &Observation<OsRelease> {
        &self.operating_system
    }

    pub const fn architecture(&self) -> &Observation<Architecture> {
        &self.architecture
    }

    pub const fn kernel(&self) -> &Observation<String> {
        &self.kernel
    }

    pub const fn hostname(&self) -> &Observation<String> {
        &self.hostname
    }

    pub const fn user(&self) -> &Observation<UserIdentity> {
        &self.user
    }

    pub const fn nix(&self) -> &ToolStatus {
        &self.nix
    }
}

/// How confident the classification is. Environments with thin or
/// conflicting evidence stay unclassified instead of being forced into
/// a deployment mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassificationStatus {
    Confirmed,
    Insufficient,
    Contradictory,
}

impl ClassificationStatus {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Insufficient => "insufficient",
            Self::Contradictory => "contradictory",
        }
    }
}

impl fmt::Display for ClassificationStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The outcome of the environment classification: which deployment
/// kind the evidence supports, how confident it is, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentClassification {
    kind: EnvironmentKind,
    status: ClassificationStatus,
    summary: String,
}

impl EnvironmentClassification {
    pub fn new(
        kind: EnvironmentKind,
        status: ClassificationStatus,
        summary: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            status,
            summary: summary.into(),
        }
    }

    pub const fn kind(&self) -> EnvironmentKind {
        self.kind
    }

    pub const fn status(&self) -> ClassificationStatus {
        self.status
    }

    pub fn summary(&self) -> &str {
        self.summary.as_str()
    }

    pub const fn is_confirmed(&self) -> bool {
        matches!(self.status, ClassificationStatus::Confirmed)
    }
}

/// How a classification signal was judged. Detected signals were read
/// from the environment, inferred signals derive from a detected fact,
/// and unavailable signals could not be read at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignalOutcome {
    Detected { detail: String },
    Inferred { detail: String },
    Unavailable { reason: String },
}

impl SignalOutcome {
    pub const fn status(&self) -> &'static str {
        match self {
            Self::Detected { .. } => "detected",
            Self::Inferred { .. } => "inferred",
            Self::Unavailable { .. } => "unavailable",
        }
    }

    pub fn describe(&self) -> &str {
        match self {
            Self::Detected { detail } | Self::Inferred { detail } => detail,
            Self::Unavailable { reason } => reason,
        }
    }
}

/// One classification signal together with its source and outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    signal: &'static str,
    source: String,
    outcome: SignalOutcome,
}

impl Evidence {
    pub fn detected(
        signal: &'static str,
        source: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            signal,
            source: source.into(),
            outcome: SignalOutcome::Detected {
                detail: detail.into(),
            },
        }
    }

    pub fn inferred(
        signal: &'static str,
        source: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            signal,
            source: source.into(),
            outcome: SignalOutcome::Inferred {
                detail: detail.into(),
            },
        }
    }

    pub fn unavailable(
        signal: &'static str,
        source: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            signal,
            source: source.into(),
            outcome: SignalOutcome::Unavailable {
                reason: reason.into(),
            },
        }
    }

    pub const fn signal(&self) -> &'static str {
        self.signal
    }

    pub fn source(&self) -> &str {
        self.source.as_str()
    }

    pub const fn outcome(&self) -> &SignalOutcome {
        &self.outcome
    }
}

/// The full result of environment inspection: detected facts, the
/// classification inferred from them, and the evidence behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentReport {
    facts: EnvironmentFacts,
    classification: EnvironmentClassification,
    evidence: Vec<Evidence>,
}

impl EnvironmentReport {
    pub fn new(
        facts: EnvironmentFacts,
        classification: EnvironmentClassification,
        evidence: Vec<Evidence>,
    ) -> Self {
        Self {
            facts,
            classification,
            evidence,
        }
    }

    pub const fn facts(&self) -> &EnvironmentFacts {
        &self.facts
    }

    pub const fn classification(&self) -> &EnvironmentClassification {
        &self.classification
    }

    pub fn evidence(&self) -> &[Evidence] {
        &self.evidence
    }
}

#[cfg(test)]
mod fact_tests {
    use super::*;

    #[test]
    fn observations_report_their_status() {
        let detected = Observation::<String>::detected("value".to_owned());
        assert_eq!(detected.status(), "detected");
        assert_eq!(detected.as_detected().map(String::as_str), Some("value"));
        assert!(detected.unavailable_reason().is_none());

        let unavailable = Observation::<String>::unavailable("absent");
        assert_eq!(unavailable.status(), "unavailable");
        assert_eq!(unavailable.unavailable_reason(), Some("absent"));
        assert!(unavailable.as_detected().is_none());
    }

    #[test]
    fn observations_map_between_types() {
        let length = Observation::detected("value".to_owned()).map(|value| value.len());
        assert_eq!(length, Observation::detected(5usize));
        let unmapped = Observation::<String>::unavailable("absent".to_owned())
            .map(|value: String| value.len());
        assert_eq!(unmapped, Observation::<usize>::unavailable("absent"));
    }

    #[test]
    fn architecture_detection_covers_known_and_unknown_names() {
        assert_eq!(Architecture::detect("x86_64"), Architecture::X86_64);
        assert_eq!(Architecture::detect("aarch64"), Architecture::Aarch64);
        assert_eq!(Architecture::detect("riscv64"), Architecture::Riscv64);
        assert_eq!(
            Architecture::detect("m68k"),
            Architecture::Other {
                name: "m68k".to_owned()
            }
        );
        assert_eq!(Architecture::X86_64.to_string(), "x86_64");
    }

    #[test]
    fn tool_statuses_report_usability_and_detail() {
        let usable = ToolStatus::Usable {
            version: "nix (Nix) 2.24.10".to_owned(),
        };
        assert!(usable.is_usable());
        assert_eq!(usable.status(), "usable");
        assert_eq!(usable.detail(), "nix (Nix) 2.24.10");

        let absent = ToolStatus::Absent;
        assert!(!absent.is_usable());
        assert_eq!(absent.status(), "absent");
        assert!(!absent.detail().is_empty());
    }

    #[test]
    fn classification_exposes_kind_status_and_summary() {
        let classification = EnvironmentClassification::new(
            EnvironmentKind::NixosInstallerLive,
            ClassificationStatus::Confirmed,
            "live-media markers were found",
        );
        assert_eq!(classification.kind(), EnvironmentKind::NixosInstallerLive);
        assert_eq!(classification.status(), ClassificationStatus::Confirmed);
        assert_eq!(classification.summary(), "live-media markers were found");
        assert!(classification.is_confirmed());

        let unconfirmed = EnvironmentClassification::new(
            EnvironmentKind::Unknown,
            ClassificationStatus::Insufficient,
            "not enough signals",
        );
        assert!(!unconfirmed.is_confirmed());
        assert_eq!(unconfirmed.status().to_string(), "insufficient");
    }

    #[test]
    fn signal_outcomes_report_status_and_description() {
        let detected = SignalOutcome::Detected {
            detail: "id=nixos".to_owned(),
        };
        assert_eq!(detected.status(), "detected");
        assert_eq!(detected.describe(), "id=nixos");

        let inferred = SignalOutcome::Inferred {
            detail: "looks like live media".to_owned(),
        };
        assert_eq!(inferred.status(), "inferred");
        assert_eq!(inferred.describe(), "looks like live media");

        let unavailable = SignalOutcome::Unavailable {
            reason: "read failed".to_owned(),
        };
        assert_eq!(unavailable.status(), "unavailable");
        assert_eq!(unavailable.describe(), "read failed");
    }

    #[test]
    fn evidence_carries_signal_source_and_outcome() {
        let detected = Evidence::detected("os-release", "/etc/os-release", "id=nixos");
        assert_eq!(detected.signal(), "os-release");
        assert_eq!(detected.source(), "/etc/os-release");
        assert_eq!(detected.outcome().status(), "detected");

        let unavailable = Evidence::unavailable("os-release", "/etc/os-release", "read failed");
        assert_eq!(unavailable.outcome().status(), "unavailable");
        assert_eq!(unavailable.outcome().describe(), "read failed");
    }

    #[test]
    fn reports_keep_facts_classification_and_evidence() {
        let facts = EnvironmentFacts::new(
            Observation::detected(OsRelease::new("nixos", None, None)),
            Observation::detected(Architecture::X86_64),
            Observation::detected("6.6.0".to_owned()),
            Observation::detected("nixos".to_owned()),
            Observation::detected(UserIdentity::new(
                Some(0),
                Some("root".to_owned()),
                Some("/root".to_owned()),
            )),
            ToolStatus::Absent,
        );
        let classification = EnvironmentClassification::new(
            EnvironmentKind::NixosInstallerLive,
            ClassificationStatus::Confirmed,
            "live media",
        );
        let evidence = vec![Evidence::detected(
            "os-release",
            "/etc/os-release",
            "id=nixos",
        )];
        let report =
            EnvironmentReport::new(facts.clone(), classification.clone(), evidence.clone());

        assert_eq!(report.facts(), &facts);
        assert_eq!(report.classification(), &classification);
        assert_eq!(report.evidence(), evidence.as_slice());
    }
}

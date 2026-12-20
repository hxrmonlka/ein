use crate::domain::environment::{
    ClassificationStatus, EnvironmentClassification, EnvironmentKind, Evidence, Observation,
};

use super::CollectedSignals;
use super::probe::Presence;

/// Classifies the environment from the collected signals. The rules
/// are deliberately evidence-counted: no single signal is ever enough
/// for a confirmed classification, conflicting signals are reported as
/// contradictory, and thin evidence stays unclassified as an explicit,
/// valid outcome.
pub(crate) fn classify(signals: &CollectedSignals) -> (EnvironmentClassification, Vec<Evidence>) {
    let mut evidence = Vec::new();
    collect_evidence(signals, &mut evidence);

    let os_release_nixos = match &signals.os_release {
        Presence::Found(os) => Some(os.id() == "nixos"),
        Presence::Missing | Presence::Failed { .. } => None,
    };
    let nixos_markers = [
        signals.nixos_sentinel.is_found(),
        signals.current_system.is_found(),
        signals.system_profile.is_found(),
        signals.nix_store.is_found(),
    ]
    .into_iter()
    .filter(|found| *found)
    .count();
    let system_profile = signals.system_profile.is_found();
    let live_media = signals.live_store.is_found() || root_is_memory_backed(signals);

    let (kind, status, summary) = if os_release_nixos == Some(false) {
        if nixos_markers > 0 {
            (
                EnvironmentKind::Unknown,
                ClassificationStatus::Contradictory,
                "os-release identifies a non-NixOS system while NixOS system markers were found; \
                 the signals conflict, so no deployment mode is chosen",
            )
        } else {
            (
                EnvironmentKind::NonNixosHomeManagerCapable,
                ClassificationStatus::Confirmed,
                "os-release identifies a non-NixOS system and no NixOS system markers were found",
            )
        }
    } else {
        let independent_signals = nixos_markers + usize::from(os_release_nixos == Some(true));
        if independent_signals < 2 {
            (
                EnvironmentKind::Unknown,
                ClassificationStatus::Insufficient,
                "the evidence for NixOS is a single signal, which is not enough to classify the \
                 environment",
            )
        } else {
            match (system_profile, live_media) {
                (true, false) => (
                    EnvironmentKind::NixosInstalledSystem,
                    ClassificationStatus::Confirmed,
                    "NixOS markers and a system profile were found without live-media markers, \
                     so the environment looks like an installed NixOS system",
                ),
                (false, true) => (
                    EnvironmentKind::NixosInstallerLive,
                    ClassificationStatus::Confirmed,
                    "NixOS markers were found without a system profile, together with \
                     live-media markers, so the environment looks like the installer ISO",
                ),
                (true, true) => (
                    EnvironmentKind::Unknown,
                    ClassificationStatus::Contradictory,
                    "both an installed system profile and live-media markers were found; \
                     the signals conflict, so no deployment mode is chosen",
                ),
                (false, false) => (
                    EnvironmentKind::Unknown,
                    ClassificationStatus::Insufficient,
                    "NixOS markers were found, but neither a system profile nor live-media \
                     markers distinguish an installed system from a live environment",
                ),
            }
        }
    };

    (
        EnvironmentClassification::new(kind, status, summary),
        evidence,
    )
}

fn root_is_memory_backed(signals: &CollectedSignals) -> bool {
    matches!(
        signals.root_filesystem.as_detected().map(String::as_str),
        Some("tmpfs") | Some("ramfs")
    )
}

fn collect_evidence(signals: &CollectedSignals, evidence: &mut Vec<Evidence>) {
    match &signals.os_release {
        Presence::Found(os) => {
            let mut detail = format!("id={}", os.id());
            if let Some(name) = os.name() {
                detail.push_str(&format!(" name={name}"));
            }
            if let Some(version) = os.version() {
                detail.push_str(&format!(" version={version}"));
            }
            evidence.push(Evidence::detected("os-release", "/etc/os-release", detail));
        }
        Presence::Missing => evidence.push(Evidence::detected(
            "os-release",
            "/etc/os-release",
            "absent",
        )),
        Presence::Failed { reason } => evidence.push(Evidence::unavailable(
            "os-release",
            "/etc/os-release",
            reason,
        )),
    }
    push_marker_evidence(
        evidence,
        "nixos-sentinel",
        "/etc/NIXOS",
        &signals.nixos_sentinel,
    );
    push_link_evidence(
        evidence,
        "current-system",
        "/run/current-system",
        &signals.current_system,
    );
    push_link_evidence(
        evidence,
        "system-profile",
        "/nix/var/nix/profiles/system",
        &signals.system_profile,
    );
    push_marker_evidence(evidence, "nix-store", "/nix/store", &signals.nix_store);
    push_marker_evidence(
        evidence,
        "live-store",
        "/nix/.ro-store",
        &signals.live_store,
    );

    match &signals.root_filesystem {
        Observation::Detected(fstype) => evidence.push(Evidence::detected(
            "root-filesystem",
            "/proc/self/mounts",
            format!("the root filesystem type is {fstype}"),
        )),
        Observation::Unavailable { reason } => evidence.push(Evidence::unavailable(
            "root-filesystem",
            "/proc/self/mounts",
            reason,
        )),
    }
    if root_is_memory_backed(signals) {
        evidence.push(Evidence::inferred(
            "root-filesystem",
            "/proc/self/mounts",
            "a memory-backed root filesystem is characteristic of live media",
        ));
    }
    match &signals.nix {
        crate::domain::environment::ToolStatus::Usable { version } => {
            evidence.push(Evidence::detected(
                "nix-command",
                "nix --version",
                format!("usable ({version})"),
            ))
        }
        crate::domain::environment::ToolStatus::Unusable { detail } => {
            evidence.push(Evidence::detected(
                "nix-command",
                "nix --version",
                format!("unusable ({detail})"),
            ))
        }
        crate::domain::environment::ToolStatus::Absent => evidence.push(Evidence::detected(
            "nix-command",
            "nix --version",
            "nix was not found",
        )),
        crate::domain::environment::ToolStatus::Unavailable { reason } => evidence.push(
            Evidence::unavailable("nix-command", "nix --version", reason),
        ),
    }
}

fn push_marker_evidence(
    evidence: &mut Vec<Evidence>,
    signal: &'static str,
    path: &'static str,
    presence: &Presence<()>,
) {
    match presence {
        Presence::Found(()) => evidence.push(Evidence::detected(signal, path, "present")),
        Presence::Missing => evidence.push(Evidence::detected(signal, path, "absent")),
        Presence::Failed { reason } => evidence.push(Evidence::unavailable(signal, path, reason)),
    }
}

fn push_link_evidence(
    evidence: &mut Vec<Evidence>,
    signal: &'static str,
    path: &'static str,
    presence: &Presence<String>,
) {
    match presence {
        Presence::Found(target) => evidence.push(Evidence::detected(
            signal,
            path,
            format!("present, points to {target}"),
        )),
        Presence::Missing => evidence.push(Evidence::detected(signal, path, "absent")),
        Presence::Failed { reason } => evidence.push(Evidence::unavailable(signal, path, reason)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::environment::{OsRelease, ToolStatus};
    use crate::environment::probe::Presence;

    fn signals(
        os_release: Presence<OsRelease>,
        root_filesystem: &str,
        nix: ToolStatus,
    ) -> CollectedSignals {
        CollectedSignals {
            os_release,
            nixos_sentinel: Presence::Missing,
            current_system: Presence::Missing,
            system_profile: Presence::Missing,
            nix_store: Presence::Missing,
            live_store: Presence::Missing,
            root_filesystem: Observation::detected(root_filesystem.to_owned()),
            nix,
        }
    }

    #[test]
    fn confirmed_classifications_carry_evidence() {
        let mut collected = signals(
            Presence::found(OsRelease::new("nixos", None, None)),
            "tmpfs",
            ToolStatus::Absent,
        );
        collected.nixos_sentinel = Presence::Found(());
        collected.current_system = Presence::found("/nix/store/iso-system".to_owned());
        collected.nix_store = Presence::Found(());
        collected.live_store = Presence::Found(());

        let (classification, evidence) = classify(&collected);

        assert_eq!(classification.kind(), EnvironmentKind::NixosInstallerLive);
        assert!(classification.is_confirmed());
        assert!(
            evidence
                .iter()
                .any(|item| item.signal() == "os-release" && item.outcome().status() == "detected")
        );
        assert!(evidence.iter().any(
            |item| item.signal() == "root-filesystem" && item.outcome().status() == "inferred"
        ));
    }

    #[test]
    fn evidence_marks_unavailable_signals() {
        let collected = signals(Presence::failed("read failed"), "ext4", ToolStatus::Absent);

        let (_, evidence) = classify(&collected);

        assert!(
            evidence
                .iter()
                .any(|item| item.signal() == "os-release"
                    && item.outcome().status() == "unavailable")
        );
        assert!(evidence
            .iter()
            .any(|item| item.signal() == "nix-command" && item.outcome().status() == "detected"));
    }
}

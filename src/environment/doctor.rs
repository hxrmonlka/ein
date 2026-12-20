use crate::domain::environment::{
    ClassificationStatus, EnvironmentClassification, EnvironmentKind, ToolStatus,
};
use crate::domain::readiness::{ReadinessItem, ReadinessReport, Severity};

/// Evaluates deployment readiness from the classification, the tool
/// probes and the process identity. Doctor only reports findings with
/// severities; it never repairs or modifies the environment.
pub(crate) fn evaluate(
    classification: &EnvironmentClassification,
    nix: &ToolStatus,
    lsblk: &ToolStatus,
    user_id: Option<u32>,
) -> ReadinessReport {
    let items = vec![
        nix_item(nix),
        lsblk_item(lsblk, classification.kind()),
        permissions_item(user_id, classification),
        classification_item(classification),
    ];

    ReadinessReport::new(items)
}

fn nix_item(nix: &ToolStatus) -> ReadinessItem {
    match nix {
        ToolStatus::Usable { version } => {
            ReadinessItem::ok("nix", format!("nix is usable ({version})"))
        }
        ToolStatus::Unusable { detail } => {
            ReadinessItem::blocking("nix", format!("nix is present but not usable: {detail}"))
        }
        ToolStatus::Absent => ReadinessItem::blocking(
            "nix",
            "nix was not found; it is required on every deployment path",
        ),
        ToolStatus::Unavailable { reason } => ReadinessItem::blocking(
            "nix",
            format!("nix availability could not be checked: {reason}"),
        ),
    }
}

fn lsblk_item(lsblk: &ToolStatus, kind: EnvironmentKind) -> ReadinessItem {
    let detail = match lsblk {
        ToolStatus::Usable { version } => {
            return ReadinessItem::ok("lsblk", format!("lsblk is usable ({version})"));
        }
        ToolStatus::Unusable { detail } => detail.clone(),
        ToolStatus::Absent => "lsblk was not found".to_owned(),
        ToolStatus::Unavailable { reason } => {
            return ReadinessItem::warning(
                "lsblk",
                format!("lsblk availability could not be checked: {reason}"),
            );
        }
    };
    // Storage preparation on the installer ISO has no fallback, so a
    // missing lsblk blocks that environment. Everywhere else the
    // inventory degrades and ein keeps working.
    if kind == EnvironmentKind::NixosInstallerLive {
        ReadinessItem::blocking(
            "lsblk",
            format!("storage inspection needs lsblk on the installer environment: {detail}"),
        )
    } else {
        ReadinessItem::warning(
            "lsblk",
            format!("storage inventory will be unavailable: {detail}"),
        )
    }
}

fn permissions_item(
    user_id: Option<u32>,
    classification: &EnvironmentClassification,
) -> ReadinessItem {
    match user_id {
        Some(0) => ReadinessItem::ok("permissions", "ein is running as root (uid 0)"),
        Some(uid) => match classification.kind() {
            EnvironmentKind::NixosInstallerLive => ReadinessItem::blocking(
                "permissions",
                format!(
                    "storage preparation and installation require root; ein is running as uid {uid}"
                ),
            ),
            EnvironmentKind::NixosInstalledSystem => ReadinessItem::blocking(
                "permissions",
                format!(
                    "switching an installed NixOS system requires root; ein is running as uid {uid}"
                ),
            ),
            EnvironmentKind::NonNixosHomeManagerCapable => ReadinessItem::ok(
                "permissions",
                format!(
                    "standalone Home Manager runs as the current user (uid {uid}); root is not required"
                ),
            ),
            EnvironmentKind::Unsupported | EnvironmentKind::Unknown => ReadinessItem::warning(
                "permissions",
                format!(
                    "ein is running as uid {uid} but the environment is not confidently classified, \
                     so the root requirement cannot be evaluated"
                ),
            ),
        },
        None => match classification.kind() {
            EnvironmentKind::NixosInstallerLive | EnvironmentKind::NixosInstalledSystem => {
                ReadinessItem::blocking(
                    "permissions",
                    "the current user could not be determined, and NixOS workflows require root",
                )
            }
            EnvironmentKind::NonNixosHomeManagerCapable => {
                ReadinessItem::warning("permissions", "the current user could not be determined")
            }
            EnvironmentKind::Unsupported | EnvironmentKind::Unknown => ReadinessItem::warning(
                "permissions",
                "the current user could not be determined and the environment is not confidently \
                 classified",
            ),
        },
    }
}

fn classification_item(classification: &EnvironmentClassification) -> ReadinessItem {
    let kind = classification.kind();
    let confirmed_supported = classification.status() == ClassificationStatus::Confirmed
        && matches!(
            kind,
            EnvironmentKind::NixosInstallerLive
                | EnvironmentKind::NixosInstalledSystem
                | EnvironmentKind::NonNixosHomeManagerCapable
        );
    if confirmed_supported {
        ReadinessItem::ok(
            "classification",
            format!("the environment is classified as {kind}"),
        )
    } else {
        ReadinessItem::with_severity(
            Severity::Unsupported,
            "classification",
            format!(
                "the classification is {} as {}: {}; ein will not select a deployment mode",
                classification.status(),
                kind,
                classification.summary()
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::environment::ClassificationStatus;

    fn classification(
        kind: EnvironmentKind,
        status: ClassificationStatus,
    ) -> EnvironmentClassification {
        EnvironmentClassification::new(kind, status, "fixture summary")
    }

    fn usable(version: &str) -> ToolStatus {
        ToolStatus::Usable {
            version: version.to_owned(),
        }
    }

    #[test]
    fn a_fully_ready_installer_environment_reports_ok() {
        let report = evaluate(
            &classification(
                EnvironmentKind::NixosInstallerLive,
                ClassificationStatus::Confirmed,
            ),
            &usable("nix (Nix) 2.24.10"),
            &usable("lsblk from util-linux 2.39"),
            Some(0),
        );
        assert!(report.is_ready());
        assert!(
            report
                .items()
                .iter()
                .all(|item| item.severity() == Severity::Ok)
        );
    }

    #[test]
    fn missing_nix_blocks_every_environment() {
        let report = evaluate(
            &classification(
                EnvironmentKind::NonNixosHomeManagerCapable,
                ClassificationStatus::Confirmed,
            ),
            &ToolStatus::Absent,
            &usable("lsblk 2.39"),
            Some(1000),
        );
        let nix = report
            .items()
            .iter()
            .find(|item| item.area() == "nix")
            .expect("nix item");
        assert_eq!(nix.severity(), Severity::Blocking);
        assert!(!report.is_ready());
    }

    #[test]
    fn missing_lsblk_blocks_only_installer_environments() {
        let installer = evaluate(
            &classification(
                EnvironmentKind::NixosInstallerLive,
                ClassificationStatus::Confirmed,
            ),
            &usable("nix (Nix) 2.24.10"),
            &ToolStatus::Absent,
            Some(0),
        );
        let installed = evaluate(
            &classification(
                EnvironmentKind::NixosInstalledSystem,
                ClassificationStatus::Confirmed,
            ),
            &usable("nix (Nix) 2.24.10"),
            &ToolStatus::Absent,
            Some(0),
        );
        let installer_lsblk = installer
            .items()
            .iter()
            .find(|item| item.area() == "lsblk")
            .expect("lsblk item");
        let installed_lsblk = installed
            .items()
            .iter()
            .find(|item| item.area() == "lsblk")
            .expect("lsblk item");
        assert_eq!(installer_lsblk.severity(), Severity::Blocking);
        assert_eq!(installed_lsblk.severity(), Severity::Warning);
        assert!(installed.is_ready());
        assert!(!installer.is_ready());
    }

    #[test]
    fn non_root_blocks_nixos_workflows_but_not_home_manager() {
        let installer = evaluate(
            &classification(
                EnvironmentKind::NixosInstallerLive,
                ClassificationStatus::Confirmed,
            ),
            &usable("nix"),
            &usable("lsblk"),
            Some(1000),
        );
        let installed = evaluate(
            &classification(
                EnvironmentKind::NixosInstalledSystem,
                ClassificationStatus::Confirmed,
            ),
            &usable("nix"),
            &usable("lsblk"),
            Some(1000),
        );
        let non_nixos = evaluate(
            &classification(
                EnvironmentKind::NonNixosHomeManagerCapable,
                ClassificationStatus::Confirmed,
            ),
            &usable("nix"),
            &usable("lsblk"),
            Some(1000),
        );
        assert!(!installer.is_ready());
        assert!(!installed.is_ready());
        assert!(non_nixos.is_ready());
    }

    #[test]
    fn inconclusive_classifications_are_unsupported_conditions() {
        let report = evaluate(
            &classification(EnvironmentKind::Unknown, ClassificationStatus::Insufficient),
            &usable("nix"),
            &usable("lsblk"),
            Some(0),
        );
        let classification = report
            .items()
            .iter()
            .find(|item| item.area() == "classification")
            .expect("classification item");
        assert_eq!(classification.severity(), Severity::Unsupported);
        assert!(!report.is_ready());
    }

    #[test]
    fn unknown_users_warn_on_non_nixos_environments() {
        let report = evaluate(
            &classification(
                EnvironmentKind::NonNixosHomeManagerCapable,
                ClassificationStatus::Confirmed,
            ),
            &usable("nix"),
            &usable("lsblk"),
            None,
        );
        let permissions = report
            .items()
            .iter()
            .find(|item| item.area() == "permissions")
            .expect("permissions item");
        assert_eq!(permissions.severity(), Severity::Warning);
        assert!(report.is_ready());
    }
}

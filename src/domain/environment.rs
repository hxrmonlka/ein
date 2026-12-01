use std::fmt;

use super::target::DeploymentTarget;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
}

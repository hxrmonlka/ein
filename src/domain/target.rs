use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeploymentTarget {
    NixosFreshInstall,
    NixosExistingAdoption,
    HomeManagerStandalone,
}

impl DeploymentTarget {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::NixosFreshInstall => "nixos-fresh-install",
            Self::NixosExistingAdoption => "nixos-existing-adoption",
            Self::HomeManagerStandalone => "home-manager-standalone",
        }
    }
}

impl fmt::Display for DeploymentTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeploymentMode {
    Install,
    Adopt,
    Activate,
}

impl DeploymentMode {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Adopt => "adopt",
            Self::Activate => "activate",
        }
    }

    pub const fn is_compatible_with(&self, target: &DeploymentTarget) -> bool {
        matches!(
            (self, target),
            (Self::Install, DeploymentTarget::NixosFreshInstall)
                | (Self::Adopt, DeploymentTarget::NixosExistingAdoption)
                | (Self::Activate, DeploymentTarget::HomeManagerStandalone)
        )
    }
}

impl fmt::Display for DeploymentMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_identifiers_are_stable() {
        assert_eq!(
            DeploymentTarget::NixosFreshInstall.as_str(),
            "nixos-fresh-install"
        );
        assert_eq!(
            DeploymentTarget::NixosExistingAdoption.as_str(),
            "nixos-existing-adoption"
        );
        assert_eq!(
            DeploymentTarget::HomeManagerStandalone.as_str(),
            "home-manager-standalone"
        );
    }

    #[test]
    fn mode_identifiers_are_stable() {
        assert_eq!(DeploymentMode::Install.as_str(), "install");
        assert_eq!(DeploymentMode::Adopt.as_str(), "adopt");
        assert_eq!(DeploymentMode::Activate.as_str(), "activate");
    }

    #[test]
    fn each_mode_matches_exactly_one_target() {
        for mode in [
            DeploymentMode::Install,
            DeploymentMode::Adopt,
            DeploymentMode::Activate,
        ] {
            for target in [
                DeploymentTarget::NixosFreshInstall,
                DeploymentTarget::NixosExistingAdoption,
                DeploymentTarget::HomeManagerStandalone,
            ] {
                let compatible = mode.is_compatible_with(&target);
                let expected = matches!(
                    (mode, target),
                    (DeploymentMode::Install, DeploymentTarget::NixosFreshInstall)
                        | (
                            DeploymentMode::Adopt,
                            DeploymentTarget::NixosExistingAdoption
                        )
                        | (
                            DeploymentMode::Activate,
                            DeploymentTarget::HomeManagerStandalone
                        )
                );
                assert_eq!(compatible, expected, "{mode} against {target}");
            }
        }
    }
}

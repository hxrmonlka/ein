use std::fmt;

use serde::{Deserialize, Serialize};

/// What ein deploys. Each target is also its own deployment procedure:
/// the roadmap's Mode A is [`DeploymentTarget::NixosFreshInstall`], Mode B
/// is [`DeploymentTarget::NixosExistingAdoption`], and standalone Home
/// Manager is its own target and workflow. There is no separate mode
/// enum: a target/mode pair would always map one-to-one, so the target
/// alone is the source of truth and invalid combinations cannot be
/// represented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeploymentTarget {
    /// Mode A: fresh NixOS installation from the NixOS Minimal Installer
    /// ISO. May explicitly include a storage preparation plan.
    NixosFreshInstall,
    /// Mode B: adoption of an existing NixOS installation. Never
    /// partitions or formats storage; switches the running system, which
    /// requires approval.
    NixosExistingAdoption,
    /// Standalone Home Manager on a non-NixOS system. A separate
    /// deployment target and workflow with no NixOS installation stages.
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
}

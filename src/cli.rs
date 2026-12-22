use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    version,
    about = "Alice provisioning and deployment tool",
    arg_required_else_help = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Subcommands,
}

#[derive(Debug, Subcommand)]
pub enum Subcommands {
    #[command(about = "Print the version of ein")]
    Version,
    #[command(about = "Discover the running environment and read-only storage")]
    Environment {
        #[command(subcommand)]
        command: EnvironmentCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum EnvironmentCommand {
    #[command(about = "Report environment facts, classification and storage inventory")]
    Inspect,
    #[command(about = "Check dependencies, permissions and classification readiness")]
    Doctor,
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn command_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_version_command() {
        let cli = Cli::try_parse_from(["ein", "version"]).unwrap();
        assert!(matches!(cli.command, Subcommands::Version));
    }

    #[test]
    fn missing_subcommand_requests_help() {
        let error = Cli::try_parse_from(["ein"]).unwrap_err();
        assert_eq!(
            error.kind(),
            clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        );
    }

    #[test]
    fn parses_environment_inspect() {
        let cli = Cli::try_parse_from(["ein", "environment", "inspect"]).unwrap();
        assert!(matches!(
            cli.command,
            Subcommands::Environment {
                command: EnvironmentCommand::Inspect
            }
        ));
    }

    #[test]
    fn parses_environment_doctor() {
        let cli = Cli::try_parse_from(["ein", "environment", "doctor"]).unwrap();
        assert!(matches!(
            cli.command,
            Subcommands::Environment {
                command: EnvironmentCommand::Doctor
            }
        ));
    }

    #[test]
    fn environment_without_a_subcommand_requests_help() {
        let error = Cli::try_parse_from(["ein", "environment"]).unwrap_err();
        assert_eq!(
            error.kind(),
            clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        );
    }

    #[test]
    fn unknown_environment_subcommands_are_rejected() {
        let error = Cli::try_parse_from(["ein", "environment", "repair"]).unwrap_err();
        assert_eq!(error.kind(), clap::error::ErrorKind::InvalidSubcommand);
    }
}

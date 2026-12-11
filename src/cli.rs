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
}

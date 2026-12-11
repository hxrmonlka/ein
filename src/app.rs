use crate::cli::{Cli, Subcommands};
use crate::error::EinError;
use crate::logging;

pub fn run(cli: Cli) -> Result<(), EinError> {
    logging::init()?;
    tracing::debug!(version = version(), "starting ein");
    match cli.command {
        Subcommands::Version => println!("ein {}", version()),
    }
    Ok(())
}

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_package_version() {
        assert_eq!(version(), env!("CARGO_PKG_VERSION"));
    }
}

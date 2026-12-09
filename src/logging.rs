use std::env::{self, VarError};
use std::io::IsTerminal;

use thiserror::Error;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::prelude::*;

pub const FILTER_ENV: &str = "EIN_LOG";

const DEFAULT_FILTER: &str = "info";

#[derive(Debug, Error)]
pub enum LogError {
    #[error("invalid log filter: {message}")]
    Filter { message: String },
    #[error("failed to initialize diagnostics: {0}")]
    Init(#[from] tracing_subscriber::util::TryInitError),
}

pub fn init() -> Result<(), LogError> {
    let filter = match env::var(FILTER_ENV) {
        Ok(value) => resolve_filter(Some(&value))?,
        Err(VarError::NotPresent) => resolve_filter(None)?,
        Err(error) => {
            return Err(LogError::Filter {
                message: error.to_string(),
            });
        }
    };
    tracing_subscriber::registry()
        .with(filter)
        .with(
            tracing_subscriber::fmt::layer()
                .compact()
                .with_ansi(std::io::stderr().is_terminal())
                .with_writer(std::io::stderr),
        )
        .try_init()?;
    Ok(())
}

fn resolve_filter(value: Option<&str>) -> Result<EnvFilter, LogError> {
    match value {
        Some(value) if !value.trim().is_empty() => {
            EnvFilter::try_new(value).map_err(|error| LogError::Filter {
                message: error.to_string(),
            })
        }
        _ => Ok(EnvFilter::new(DEFAULT_FILTER)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_filter_resolves_to_default() {
        assert!(resolve_filter(None).is_ok());
    }

    #[test]
    fn empty_filter_resolves_to_default() {
        assert!(resolve_filter(Some("  ")).is_ok());
    }

    #[test]
    fn valid_directives_resolve() {
        assert!(resolve_filter(Some("info")).is_ok());
        assert!(resolve_filter(Some("ein=debug")).is_ok());
    }

    #[test]
    fn invalid_directives_are_rejected() {
        assert!(resolve_filter(Some("###")).is_err());
    }
}

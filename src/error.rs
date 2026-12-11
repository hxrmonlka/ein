use crate::logging::LogError;

#[derive(Debug, thiserror::Error)]
pub enum EinError {
    #[error("{0}")]
    Logging(#[from] LogError),
}

impl EinError {
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Logging(_) => 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::*;

    fn logging_error() -> EinError {
        EinError::Logging(LogError::Filter {
            message: "test".into(),
        })
    }

    #[test]
    fn logging_errors_exit_with_one() {
        assert_eq!(logging_error().exit_code(), 1);
    }

    #[test]
    fn error_display_is_readable() {
        let error = EinError::Logging(LogError::Filter {
            message: "bad".into(),
        });
        assert_eq!(error.to_string(), "invalid log filter: bad");
        assert_eq!(
            error.source().map(|source| source.to_string()),
            Some("invalid log filter: bad".to_string())
        );
    }
}

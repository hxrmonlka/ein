use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const MAX_HOST_NAME_LENGTH: usize = 63;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum HostNameError {
    #[error("host name is empty")]
    Empty,
    #[error("host name exceeds {MAX_HOST_NAME_LENGTH} characters")]
    TooLong,
    #[error("host name contains invalid character {character:?} at position {position}")]
    InvalidCharacter { character: char, position: usize },
    #[error("host name must not start or end with a hyphen")]
    HyphenBoundary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct HostName(String);

impl HostName {
    fn validate(value: &str) -> Result<(), HostNameError> {
        if value.is_empty() {
            return Err(HostNameError::Empty);
        }
        for (position, character) in value.chars().enumerate() {
            if !character.is_ascii_alphanumeric() && character != '-' {
                return Err(HostNameError::InvalidCharacter {
                    character,
                    position,
                });
            }
        }
        if value.len() > MAX_HOST_NAME_LENGTH {
            return Err(HostNameError::TooLong);
        }
        if value.starts_with('-') || value.ends_with('-') {
            return Err(HostNameError::HyphenBoundary);
        }
        Ok(())
    }
}

impl TryFrom<&str> for HostName {
    type Error = HostNameError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::validate(value)?;
        Ok(Self(value.to_owned()))
    }
}

impl TryFrom<String> for HostName {
    type Error = HostNameError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::validate(&value)?;
        Ok(Self(value))
    }
}

impl From<HostName> for String {
    fn from(value: HostName) -> Self {
        value.0
    }
}

impl AsRef<str> for HostName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for HostName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostIdentity {
    name: HostName,
}

impl HostIdentity {
    pub fn new(name: HostName) -> Self {
        Self { name }
    }

    pub fn name(&self) -> &HostName {
        &self.name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(value: &str) -> HostName {
        HostName::try_from(value).unwrap()
    }

    #[test]
    fn accepts_known_hosts() {
        assert_eq!(name("ekpyrosis").as_ref(), "ekpyrosis");
        assert_eq!(name("tanuki").as_ref(), "tanuki");
        assert_eq!(name("a-b-c").as_ref(), "a-b-c");
        assert_eq!(name("host123").as_ref(), "host123");
    }

    #[test]
    fn rejects_empty_name() {
        assert_eq!(HostName::try_from(""), Err(HostNameError::Empty));
    }

    #[test]
    fn rejects_overlong_name() {
        let value = "a".repeat(MAX_HOST_NAME_LENGTH + 1);
        assert_eq!(
            HostName::try_from(value.as_str()),
            Err(HostNameError::TooLong)
        );
    }

    #[test]
    fn invalid_characters_are_reported_before_length() {
        let value = "é".repeat(32);
        assert_eq!(value.len(), 64);
        assert_eq!(
            HostName::try_from(value.as_str()),
            Err(HostNameError::InvalidCharacter {
                character: 'é',
                position: 0
            })
        );
        let overlong_ascii = "a".repeat(MAX_HOST_NAME_LENGTH + 1);
        assert_eq!(
            HostName::try_from(overlong_ascii.as_str()),
            Err(HostNameError::TooLong)
        );
        let boundary = "a".repeat(MAX_HOST_NAME_LENGTH);
        assert!(HostName::try_from(boundary.as_str()).is_ok());
    }

    #[test]
    fn rejects_invalid_characters() {
        assert!(HostName::try_from("ek pyrosis").is_err());
        assert!(HostName::try_from("ek_pyrosis").is_err());
        assert!(HostName::try_from("ekpyrosis.local").is_err());
    }

    #[test]
    fn rejects_hyphen_boundaries() {
        assert_eq!(
            HostName::try_from("-ekpyrosis"),
            Err(HostNameError::HyphenBoundary)
        );
        assert_eq!(
            HostName::try_from("ekpyrosis-"),
            Err(HostNameError::HyphenBoundary)
        );
    }

    #[test]
    fn identity_exposes_name() {
        let identity = HostIdentity::new(name("tanuki"));
        assert_eq!(identity.name().as_ref(), "tanuki");
    }
}

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const REDACTED: &str = "[REDACTED]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSummary {
    program: String,
    arguments: Vec<String>,
    working_directory: Option<PathBuf>,
    environment: BTreeMap<String, Option<String>>,
}

impl CommandSummary {
    pub fn program(&self) -> &str {
        &self.program
    }

    pub fn arguments(&self) -> &[String] {
        &self.arguments
    }

    pub fn working_directory(&self) -> Option<&Path> {
        self.working_directory.as_deref()
    }

    pub fn environment(&self) -> &BTreeMap<String, Option<String>> {
        &self.environment
    }
}

impl From<&CommandRequest> for CommandSummary {
    fn from(request: &CommandRequest) -> Self {
        Self {
            program: request.program.clone(),
            arguments: request
                .arguments
                .iter()
                .map(|argument| {
                    if argument.is_sensitive() {
                        REDACTED.to_owned()
                    } else {
                        argument.value().to_owned()
                    }
                })
                .collect(),
            working_directory: request.working_directory.clone(),
            environment: request
                .environment
                .iter()
                .map(|(key, value)| {
                    let rendered = if value.is_sensitive() {
                        None
                    } else {
                        Some(value.value().to_owned())
                    };
                    (key.clone(), rendered)
                })
                .collect(),
        }
    }
}

impl fmt::Display for CommandSummary {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.program)?;
        for argument in &self.arguments {
            write!(formatter, " {argument}")?;
        }
        if let Some(directory) = &self.working_directory {
            write!(formatter, " (cwd {})", directory.display())?;
        }
        if !self.environment.is_empty() {
            formatter.write_str(" (env")?;
            for (key, value) in &self.environment {
                match value {
                    Some(value) => write!(formatter, " {key}={value}")?,
                    None => write!(formatter, " {key}={REDACTED}")?,
                }
            }
            formatter.write_str(")")?;
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Argument {
    value: String,
    sensitive: bool,
}

impl fmt::Debug for Argument {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = if self.sensitive {
            REDACTED
        } else {
            self.value.as_str()
        };
        formatter
            .debug_struct("Argument")
            .field("value", &value)
            .field("sensitive", &self.sensitive)
            .finish()
    }
}

impl Argument {
    pub fn plain(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            sensitive: false,
        }
    }

    pub fn secret(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            sensitive: true,
        }
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub const fn is_sensitive(&self) -> bool {
        self.sensitive
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct EnvValue {
    value: String,
    sensitive: bool,
}

impl fmt::Debug for EnvValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = if self.sensitive {
            REDACTED
        } else {
            self.value.as_str()
        };
        formatter
            .debug_struct("EnvValue")
            .field("value", &value)
            .field("sensitive", &self.sensitive)
            .finish()
    }
}

impl EnvValue {
    pub fn plain(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            sensitive: false,
        }
    }

    pub fn secret(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            sensitive: true,
        }
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub const fn is_sensitive(&self) -> bool {
        self.sensitive
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecutionContext {
    subsystem: &'static str,
    stage: Option<&'static str>,
}

impl ExecutionContext {
    pub const fn new(subsystem: &'static str) -> Self {
        Self {
            subsystem,
            stage: None,
        }
    }

    pub const fn with_stage(self, stage: &'static str) -> Self {
        Self {
            subsystem: self.subsystem,
            stage: Some(stage),
        }
    }

    pub const fn subsystem(&self) -> &'static str {
        self.subsystem
    }

    pub const fn stage(&self) -> Option<&'static str> {
        self.stage
    }
}

impl std::fmt::Display for ExecutionContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.stage {
            Some(stage) => write!(formatter, "{}/{stage}", self.subsystem),
            None => formatter.write_str(self.subsystem),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

impl PartialEq for Cancellation {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Cancellation {}

#[derive(Clone, PartialEq, Eq)]
pub struct CommandRequest {
    program: String,
    arguments: Vec<Argument>,
    working_directory: Option<PathBuf>,
    environment: BTreeMap<String, EnvValue>,
    timeout: Option<Duration>,
    cancellation: Option<Cancellation>,
    context: ExecutionContext,
}

impl fmt::Debug for CommandRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CommandRequest")
            .field("command", &self.summary())
            .field("timeout", &self.timeout)
            .field("context", &self.context)
            .finish()
    }
}

impl CommandRequest {
    pub fn new(program: impl Into<String>, context: ExecutionContext) -> Self {
        Self {
            program: program.into(),
            arguments: Vec::new(),
            working_directory: None,
            environment: BTreeMap::new(),
            timeout: None,
            cancellation: None,
            context,
        }
    }

    pub fn arg(mut self, argument: Argument) -> Self {
        self.arguments.push(argument);
        self
    }

    pub fn arg_value(self, value: impl Into<String>) -> Self {
        self.arg(Argument::plain(value))
    }

    pub fn arg_secret(self, value: impl Into<String>) -> Self {
        self.arg(Argument::secret(value))
    }

    pub fn with_working_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.working_directory = Some(directory.into());
        self
    }

    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.environment.insert(key.into(), EnvValue::plain(value));
        self
    }

    pub fn secret_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.environment.insert(key.into(), EnvValue::secret(value));
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn with_cancellation(mut self, cancellation: Cancellation) -> Self {
        self.cancellation = Some(cancellation);
        self
    }

    pub fn program(&self) -> &str {
        &self.program
    }

    pub fn arguments(&self) -> &[Argument] {
        &self.arguments
    }

    pub fn working_directory(&self) -> Option<&Path> {
        self.working_directory.as_deref()
    }

    pub fn environment(&self) -> &BTreeMap<String, EnvValue> {
        &self.environment
    }

    pub const fn timeout(&self) -> Option<Duration> {
        self.timeout
    }

    pub const fn cancellation(&self) -> Option<&Cancellation> {
        self.cancellation.as_ref()
    }

    pub const fn context(&self) -> &ExecutionContext {
        &self.context
    }

    pub fn summary(&self) -> CommandSummary {
        CommandSummary::from(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn storage() -> ExecutionContext {
        ExecutionContext::new("storage").with_stage("prepare-storage")
    }

    #[test]
    fn requests_preserve_program_arguments_and_directory() {
        let request = CommandRequest::new("nixos-install", storage())
            .arg_value("--flake")
            .arg_value(".#tanuki")
            .with_working_directory("/tmp/work");

        assert_eq!(request.program(), "nixos-install");
        assert_eq!(
            request.arguments(),
            [Argument::plain("--flake"), Argument::plain(".#tanuki")]
        );
        assert_eq!(request.working_directory(), Some(Path::new("/tmp/work")));
        assert_eq!(request.context(), &storage());
    }

    #[test]
    fn sensitivity_is_preserved_on_arguments_and_environment() {
        let request = CommandRequest::new("attic", storage())
            .arg_value("push")
            .arg_secret("cache.example:token")
            .env("CACHE_ENDPOINT", "https://cache.example")
            .secret_env("ATTIC_TOKEN", "sk-value");

        assert_eq!(request.arguments()[0], Argument::plain("push"));
        assert!(!request.arguments()[0].is_sensitive());
        assert!(request.arguments()[1].is_sensitive());
        assert_eq!(request.arguments()[1].value(), "cache.example:token");

        let environment = request.environment();
        assert_eq!(
            environment.get("CACHE_ENDPOINT").map(EnvValue::value),
            Some("https://cache.example")
        );
        assert_eq!(
            environment
                .get("CACHE_ENDPOINT")
                .map(EnvValue::is_sensitive),
            Some(false)
        );
        assert_eq!(
            environment.get("ATTIC_TOKEN").map(EnvValue::value),
            Some("sk-value")
        );
        assert!(
            environment
                .get("ATTIC_TOKEN")
                .is_some_and(EnvValue::is_sensitive)
        );
    }

    #[test]
    fn duplicate_environment_keys_keep_the_last_override() {
        let request = CommandRequest::new("nix", storage())
            .env("NIX_CONFIG", "experimental-features = nix-command")
            .env("NIX_CONFIG", "experimental-features = flakes");

        assert_eq!(
            request.environment().get("NIX_CONFIG").map(EnvValue::value),
            Some("experimental-features = flakes")
        );
    }

    #[test]
    fn context_renders_subsystem_and_stage() {
        let without_stage = ExecutionContext::new("storage");
        assert_eq!(without_stage.subsystem(), "storage");
        assert_eq!(without_stage.stage(), None);
        assert_eq!(without_stage.to_string(), "storage");

        let with_stage = without_stage.with_stage("prepare-storage");
        assert_eq!(with_stage.stage(), Some("prepare-storage"));
        assert_eq!(with_stage.to_string(), "storage/prepare-storage");
    }

    #[test]
    fn timeout_and_cancellation_are_optional() {
        let request = CommandRequest::new("sleep", storage());
        assert_eq!(request.timeout(), None);
        assert_eq!(request.cancellation(), None);

        let cancellation = Cancellation::new();
        let request = request
            .with_timeout(Duration::from_secs(30))
            .with_cancellation(cancellation.clone());
        assert_eq!(request.timeout(), Some(Duration::from_secs(30)));
        assert_eq!(request.cancellation(), Some(&cancellation));
    }

    #[test]
    fn cancellation_is_shared_state() {
        let cancellation = Cancellation::new();
        let observer = cancellation.clone();
        assert!(!observer.is_cancelled());
        cancellation.cancel();
        assert!(observer.is_cancelled());
        assert_ne!(cancellation, Cancellation::new());
    }

    #[test]
    fn summaries_redact_sensitive_arguments_in_place() {
        let request = CommandRequest::new("attic", storage())
            .arg_value("push")
            .arg_secret("super-secret-token");

        let summary = request.summary();
        assert_eq!(summary.program(), "attic");
        assert_eq!(summary.arguments(), ["push", REDACTED]);
        assert!(summary.working_directory().is_none());
        assert!(summary.environment().is_empty());
    }

    #[test]
    fn summaries_redact_sensitive_environment_values() {
        let request = CommandRequest::new("attic", storage())
            .env("CACHE_ENDPOINT", "https://cache.example")
            .secret_env("ATTIC_TOKEN", "super-secret-token");

        let summary = request.summary();
        assert_eq!(
            summary.environment().get("CACHE_ENDPOINT"),
            Some(&Some("https://cache.example".to_owned()))
        );
        assert_eq!(summary.environment().get("ATTIC_TOKEN"), Some(&None));
    }

    #[test]
    fn summary_display_renders_the_redacted_command_context() {
        let request = CommandRequest::new("attic", storage())
            .arg_value("push")
            .arg_secret("super-secret-token")
            .with_working_directory("/tmp/work")
            .env("CACHE_ENDPOINT", "https://cache.example")
            .secret_env("ATTIC_TOKEN", "super-secret-token");

        let rendered = request.summary().to_string();
        assert_eq!(
            rendered,
            "attic push [REDACTED] (cwd /tmp/work) (env ATTIC_TOKEN=[REDACTED] CACHE_ENDPOINT=https://cache.example)"
        );
        assert!(!rendered.contains("super-secret-token"));
    }

    #[test]
    fn sensitive_argument_debug_output_stays_redacted() {
        let argument = Argument::secret("ein-debug-secret-argument");
        let rendered = format!("{argument:?}");
        assert!(
            !rendered.contains("ein-debug-secret-argument"),
            "{rendered}"
        );
        assert!(rendered.contains(REDACTED), "{rendered}");

        let plain = Argument::plain("visible-value");
        assert!(format!("{plain:?}").contains("visible-value"));
    }

    #[test]
    fn sensitive_environment_debug_output_stays_redacted() {
        let value = EnvValue::secret("ein-debug-secret-env");
        let rendered = format!("{value:?}");
        assert!(!rendered.contains("ein-debug-secret-env"), "{rendered}");
        assert!(rendered.contains(REDACTED), "{rendered}");

        let plain = EnvValue::plain("visible-value");
        assert!(format!("{plain:?}").contains("visible-value"));
    }

    #[test]
    fn request_debug_output_hides_secret_arguments_and_environment() {
        let request = CommandRequest::new("attic", storage())
            .arg_value("push")
            .arg_secret("ein-debug-secret-argument")
            .secret_env("ATTIC_TOKEN", "ein-debug-secret-env");

        let rendered = format!("{request:?}");
        assert!(
            !rendered.contains("ein-debug-secret-argument"),
            "{rendered}"
        );
        assert!(!rendered.contains("ein-debug-secret-env"), "{rendered}");
        assert!(rendered.contains(REDACTED), "{rendered}");
        assert!(rendered.contains("ATTIC_TOKEN"), "{rendered}");
    }

    #[test]
    fn summaries_carry_no_secret_in_display_or_debug() {
        let request = CommandRequest::new("attic", storage())
            .arg_secret("super-secret-token")
            .secret_env("ATTIC_TOKEN", "super-secret-token");

        let summary = request.summary();
        assert!(!summary.to_string().contains("super-secret-token"));
        assert!(!format!("{summary:?}").contains("super-secret-token"));
    }
}

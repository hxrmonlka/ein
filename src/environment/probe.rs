/// The result of one system probe. `Found` means the probe ran and
/// observed something, `Missing` means the probe ran and found the
/// target absent, and `Failed` means the probe itself could not run.
/// Distinguishing the three keeps absent evidence and broken evidence
/// apart in the classification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Presence<T> {
    Found(T),
    Missing,
    Failed { reason: String },
}

impl<T> Presence<T> {
    pub fn found(value: T) -> Self {
        Self::Found(value)
    }

    pub fn failed(reason: impl Into<String>) -> Self {
        Self::Failed {
            reason: reason.into(),
        }
    }

    pub fn is_found(&self) -> bool {
        matches!(self, Self::Found(_))
    }

    pub fn as_found(&self) -> Option<&T> {
        match self {
            Self::Found(value) => Some(value),
            Self::Missing | Self::Failed { .. } => None,
        }
    }

    pub fn map<U>(self, convert: impl FnOnce(T) -> U) -> Presence<U> {
        match self {
            Self::Found(value) => Presence::Found(convert(value)),
            Self::Missing => Presence::Missing,
            Self::Failed { reason } => Presence::Failed { reason },
        }
    }

    pub fn missing_reason(&self) -> Option<String> {
        match self {
            Self::Found(_) => None,
            Self::Missing => Some("the target is absent".to_owned()),
            Self::Failed { reason } => Some(reason.clone()),
        }
    }
}

/// How ein reads the running system. Probes are strictly read-only:
/// they inspect files, links, paths and process identity without ever
/// writing. Fixture implementations of this trait make environment
/// detection deterministic in tests.
pub trait SystemProbe {
    fn read_file(&self, path: &str) -> Presence<String>;
    fn read_link(&self, path: &str) -> Presence<String>;
    fn path_exists(&self, path: &str) -> Presence<()>;
    fn env_var(&self, key: &str) -> Option<String>;
    fn user_id(&self) -> Option<u32>;
}

/// The real probe against the running system.
#[derive(Debug, Clone, Copy, Default)]
pub struct HostProbe;

impl HostProbe {
    fn io_result<T>(result: std::io::Result<T>) -> Presence<T> {
        match result {
            Ok(value) => Presence::Found(value),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Presence::Missing,
            Err(error) => Presence::failed(error.to_string()),
        }
    }
}

impl SystemProbe for HostProbe {
    fn read_file(&self, path: &str) -> Presence<String> {
        Self::io_result(std::fs::read_to_string(path))
    }

    fn read_link(&self, path: &str) -> Presence<String> {
        Self::io_result(std::fs::read_link(path)).map(|target| target.display().to_string())
    }

    fn path_exists(&self, path: &str) -> Presence<()> {
        Self::io_result(std::fs::symlink_metadata(path)).map(|_| ())
    }

    fn env_var(&self, key: &str) -> Option<String> {
        std::env::var(key).ok()
    }

    fn user_id(&self) -> Option<u32> {
        #[cfg(unix)]
        {
            // Safety: geteuid is a plain process-identity query that
            // performs no memory access.
            Some(unsafe { libc::geteuid() })
        }
        #[cfg(not(unix))]
        {
            None
        }
    }
}

/// An in-memory probe for deterministic fixture tests. It lives under
/// `cfg(test)` at module level so the storage manager tests can reuse
/// the same fixture helper.
#[cfg(test)]
#[derive(Debug, Default)]
pub struct FixtureProbe {
    files: std::collections::BTreeMap<String, Presence<String>>,
    links: std::collections::BTreeMap<String, Presence<String>>,
    paths: std::collections::BTreeMap<String, Presence<()>>,
    variables: std::collections::BTreeMap<String, String>,
    uid: Option<u32>,
}

#[cfg(test)]
impl FixtureProbe {
    pub fn file(mut self, path: &str, content: &str) -> Self {
        self.files
            .insert(path.to_owned(), Presence::found(content.to_owned()));
        self
    }

    pub fn link(mut self, path: &str, target: &str) -> Self {
        self.links
            .insert(path.to_owned(), Presence::found(target.to_owned()));
        self
    }

    pub fn path(mut self, path: &str) -> Self {
        self.paths.insert(path.to_owned(), Presence::Found(()));
        self
    }

    pub fn variable(mut self, key: &str, value: &str) -> Self {
        self.variables.insert(key.to_owned(), value.to_owned());
        self
    }

    pub fn uid(mut self, uid: Option<u32>) -> Self {
        self.uid = uid;
        self
    }
}

#[cfg(test)]
impl SystemProbe for FixtureProbe {
    fn read_file(&self, path: &str) -> Presence<String> {
        self.files.get(path).cloned().unwrap_or(Presence::Missing)
    }

    fn read_link(&self, path: &str) -> Presence<String> {
        self.links.get(path).cloned().unwrap_or(Presence::Missing)
    }

    fn path_exists(&self, path: &str) -> Presence<()> {
        self.paths.get(path).cloned().unwrap_or(Presence::Missing)
    }

    fn env_var(&self, key: &str) -> Option<String> {
        self.variables.get(key).cloned()
    }

    fn user_id(&self) -> Option<u32> {
        self.uid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_reports_what_happened() {
        let found = Presence::found("value");
        assert!(found.is_found());
        assert_eq!(found.as_found(), Some(&"value"));
        assert!(found.missing_reason().is_none());

        let missing: Presence<()> = Presence::Missing;
        assert!(!missing.is_found());
        assert_eq!(
            missing.missing_reason().as_deref(),
            Some("the target is absent")
        );

        let failed: Presence<()> = Presence::failed("permission denied");
        assert!(!failed.is_found());
        assert_eq!(
            failed.missing_reason().as_deref(),
            Some("permission denied")
        );
    }

    #[test]
    fn presence_maps_between_types() {
        let mapped = Presence::found("abc").map(|value| value.len());
        assert_eq!(mapped, Presence::found(3usize));
        let missing = Presence::<String>::Missing.map(|value: String| value.len());
        assert_eq!(missing, Presence::<usize>::Missing);
        let failed = Presence::<String>::failed("boom").map(|value: String| value.len());
        assert_eq!(failed, Presence::<usize>::failed("boom"));
    }

    #[test]
    fn fixture_probes_serve_their_fixtures() {
        let probe = FixtureProbe::default()
            .file("/etc/os-release", "ID=nixos\n")
            .link("/run/current-system", "/nix/store/system")
            .path("/nix/store")
            .variable("HOME", "/root")
            .uid(Some(0));

        assert_eq!(
            probe.read_file("/etc/os-release").as_found(),
            Some(&"ID=nixos\n".to_owned())
        );
        assert_eq!(
            probe.read_link("/run/current-system").as_found(),
            Some(&"/nix/store/system".to_owned())
        );
        assert!(probe.path_exists("/nix/store").is_found());
        assert_eq!(probe.env_var("HOME").as_deref(), Some("/root"));
        assert_eq!(probe.user_id(), Some(0));
        assert!(!probe.path_exists("/nix/.ro-store").is_found());
    }
}

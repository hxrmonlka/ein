use std::fmt;

/// How serious a readiness finding is. `Ok` and `Warning` findings
/// never block ein; `Unsupported` conditions mean the environment
/// itself cannot host a deployment yet, and `Blocking` findings are
/// missing prerequisites that must be resolved first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Ok,
    Warning,
    Unsupported,
    Blocking,
}

impl Severity {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warning => "warning",
            Self::Unsupported => "unsupported",
            Self::Blocking => "blocking",
        }
    }

    /// Whether the severity makes the environment not ready. Warnings
    /// are visible but never block.
    pub const fn prevents_readiness(&self) -> bool {
        matches!(self, Self::Unsupported | Self::Blocking)
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One doctor finding: which area it concerns, how serious it is, and
/// what the situation is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadinessItem {
    area: &'static str,
    severity: Severity,
    detail: String,
}

impl ReadinessItem {
    pub fn ok(area: &'static str, detail: impl Into<String>) -> Self {
        Self::new(area, Severity::Ok, detail)
    }

    pub fn warning(area: &'static str, detail: impl Into<String>) -> Self {
        Self::new(area, Severity::Warning, detail)
    }

    pub fn unsupported(area: &'static str, detail: impl Into<String>) -> Self {
        Self::new(area, Severity::Unsupported, detail)
    }

    pub fn blocking(area: &'static str, detail: impl Into<String>) -> Self {
        Self::new(area, Severity::Blocking, detail)
    }

    pub fn with_severity(
        severity: Severity,
        area: &'static str,
        detail: impl Into<String>,
    ) -> Self {
        Self::new(area, severity, detail)
    }

    fn new(area: &'static str, severity: Severity, detail: impl Into<String>) -> Self {
        Self {
            area,
            severity,
            detail: detail.into(),
        }
    }

    pub const fn area(&self) -> &'static str {
        self.area
    }

    pub const fn severity(&self) -> Severity {
        self.severity
    }

    pub fn detail(&self) -> &str {
        self.detail.as_str()
    }
}

/// The overall readiness verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadinessSummary {
    Ready,
    NotReady,
}

impl ReadinessSummary {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::NotReady => "not ready",
        }
    }
}

impl fmt::Display for ReadinessSummary {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The result of `ein environment doctor`: every finding plus the
/// overall verdict. Doctor only ever reports; it never repairs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadinessReport {
    items: Vec<ReadinessItem>,
    summary: ReadinessSummary,
}

impl ReadinessReport {
    pub fn new(items: Vec<ReadinessItem>) -> Self {
        let not_ready = items
            .iter()
            .any(|item| item.severity().prevents_readiness());
        let summary = if not_ready {
            ReadinessSummary::NotReady
        } else {
            ReadinessSummary::Ready
        };
        Self { items, summary }
    }

    pub fn items(&self) -> &[ReadinessItem] {
        &self.items
    }

    pub const fn summary(&self) -> ReadinessSummary {
        self.summary
    }

    pub const fn is_ready(&self) -> bool {
        matches!(self.summary, ReadinessSummary::Ready)
    }

    /// The areas that prevent readiness, in report order, with their
    /// severities. Used for the summary line of the error ein exits
    /// with when the doctor finds blocking problems.
    pub fn preventing_areas(&self) -> Vec<String> {
        self.items
            .iter()
            .filter(|item| item.severity().prevents_readiness())
            .map(|item| format!("{} ({})", item.area(), item.severity()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn severities_classify_readiness_impact() {
        assert!(!Severity::Ok.prevents_readiness());
        assert!(!Severity::Warning.prevents_readiness());
        assert!(Severity::Unsupported.prevents_readiness());
        assert!(Severity::Blocking.prevents_readiness());
        assert_eq!(Severity::Unsupported.to_string(), "unsupported");
    }

    #[test]
    fn reports_without_blocking_findings_are_ready() {
        let report = ReadinessReport::new(vec![
            ReadinessItem::ok("nix", "nix is usable"),
            ReadinessItem::warning("lsblk", "lsblk was not found"),
        ]);
        assert!(report.is_ready());
        assert_eq!(report.summary(), ReadinessSummary::Ready);
        assert!(report.preventing_areas().is_empty());
    }

    #[test]
    fn blocking_and_unsupported_findings_make_the_report_not_ready() {
        let report = ReadinessReport::new(vec![
            ReadinessItem::ok("nix", "nix is usable"),
            ReadinessItem::blocking("permissions", "root is required"),
            ReadinessItem::unsupported("classification", "the environment is ambiguous"),
        ]);
        assert!(!report.is_ready());
        assert_eq!(report.summary(), ReadinessSummary::NotReady);
        assert_eq!(
            report.preventing_areas(),
            [
                "permissions (blocking)".to_owned(),
                "classification (unsupported)".to_owned()
            ]
        );
    }

    #[test]
    fn items_keep_area_severity_and_detail() {
        let item = ReadinessItem::warning("lsblk", "lsblk was not found");
        assert_eq!(item.area(), "lsblk");
        assert_eq!(item.severity(), Severity::Warning);
        assert_eq!(item.detail(), "lsblk was not found");
    }
}

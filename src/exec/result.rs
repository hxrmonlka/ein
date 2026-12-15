use std::fmt;
use std::time::Duration;

use crate::exec::request::{CommandSummary, ExecutionContext};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessExit {
    Code(i32),
    Signal(i32),
}

impl ProcessExit {
    pub const fn is_success(self) -> bool {
        matches!(self, Self::Code(0))
    }

    pub const fn code(self) -> Option<i32> {
        match self {
            Self::Code(code) => Some(code),
            Self::Signal(_) => None,
        }
    }

    pub const fn signal(self) -> Option<i32> {
        match self {
            Self::Code(_) => None,
            Self::Signal(signal) => Some(signal),
        }
    }
}

impl fmt::Display for ProcessExit {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Code(code) => write!(formatter, "exited with status {code}"),
            Self::Signal(signal) => write!(formatter, "terminated by signal {signal}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchFailure {
    NotFound,
    PermissionDenied,
    Other { message: String },
}

impl fmt::Display for LaunchFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => formatter.write_str("executable not found"),
            Self::PermissionDenied => formatter.write_str("permission denied"),
            Self::Other { message } => formatter.write_str(message),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionOutcome {
    Completed(ProcessExit),
    LaunchFailed(LaunchFailure),
    TimedOut,
    Cancelled,
}

impl ExecutionOutcome {
    pub const fn category(&self) -> &'static str {
        match self {
            Self::Completed(ProcessExit::Code(0)) => "exit-success",
            Self::Completed(ProcessExit::Code(_)) => "nonzero-exit",
            Self::Completed(ProcessExit::Signal(_)) => "signal-exit",
            Self::LaunchFailed(LaunchFailure::NotFound) => "launch-not-found",
            Self::LaunchFailed(LaunchFailure::PermissionDenied) => "launch-permission-denied",
            Self::LaunchFailed(LaunchFailure::Other { .. }) => "launch-failed",
            Self::TimedOut => "timeout",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ExecutionReport {
    summary: CommandSummary,
    context: ExecutionContext,
    outcome: ExecutionOutcome,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    duration: Duration,
    cleanup_error: Option<String>,
}

impl fmt::Debug for ExecutionReport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ExecutionReport")
            .field("summary", &self.summary)
            .field("context", &self.context)
            .field("outcome", &self.outcome)
            .field("stdout_bytes", &self.stdout.len())
            .field("stderr_bytes", &self.stderr.len())
            .field("duration", &self.duration)
            .field("cleanup_error", &self.cleanup_error)
            .finish()
    }
}

impl ExecutionReport {
    pub fn new(
        summary: CommandSummary,
        context: ExecutionContext,
        outcome: ExecutionOutcome,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
        duration: Duration,
    ) -> Self {
        Self {
            summary,
            context,
            outcome,
            stdout,
            stderr,
            duration,
            cleanup_error: None,
        }
    }

    pub(crate) fn set_cleanup_error(&mut self, error: String) {
        self.cleanup_error = Some(error);
    }

    pub fn summary(&self) -> &CommandSummary {
        &self.summary
    }

    pub const fn context(&self) -> &ExecutionContext {
        &self.context
    }

    pub const fn outcome(&self) -> &ExecutionOutcome {
        &self.outcome
    }

    pub fn stdout(&self) -> &[u8] {
        &self.stdout
    }

    pub fn stderr(&self) -> &[u8] {
        &self.stderr
    }

    pub fn stdout_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    pub fn stderr_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }

    pub const fn duration(&self) -> Duration {
        self.duration
    }

    pub fn is_success(&self) -> bool {
        matches!(
            self.outcome,
            ExecutionOutcome::Completed(ProcessExit::Code(0))
        )
    }

    pub const fn exit_status(&self) -> Option<ProcessExit> {
        match &self.outcome {
            ExecutionOutcome::Completed(exit) => Some(*exit),
            _ => None,
        }
    }

    pub fn failure_description(&self) -> Option<String> {
        if self.is_success() {
            return None;
        }
        let program = self.summary.program();
        let description = match &self.outcome {
            ExecutionOutcome::Completed(exit) => format!("'{program}' {exit}"),
            ExecutionOutcome::LaunchFailed(failure) => {
                format!("'{program}' failed to launch: {failure}")
            }
            ExecutionOutcome::TimedOut => {
                format!("'{program}' timed out after {:?}", self.duration)
            }
            ExecutionOutcome::Cancelled => format!("'{program}' was cancelled"),
        };
        let mut rendered = format!("{}: {description}", self.context);
        if let Some(error) = &self.cleanup_error {
            rendered.push_str("; cleanup also failed: ");
            rendered.push_str(error);
        }
        Some(rendered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::request::CommandRequest;

    fn context() -> ExecutionContext {
        ExecutionContext::new("storage").with_stage("prepare-storage")
    }

    fn summary() -> CommandSummary {
        CommandSummary::from(&CommandRequest::new("sleep", context()))
    }

    fn report(outcome: ExecutionOutcome) -> ExecutionReport {
        ExecutionReport::new(
            summary(),
            context(),
            outcome,
            Vec::new(),
            Vec::new(),
            Duration::from_millis(120),
        )
    }

    #[test]
    fn exit_success_requires_a_zero_code() {
        assert!(ProcessExit::Code(0).is_success());
        assert!(!ProcessExit::Code(1).is_success());
        assert!(!ProcessExit::Signal(9).is_success());
        assert_eq!(ProcessExit::Code(3).code(), Some(3));
        assert_eq!(ProcessExit::Code(3).signal(), None);
        assert_eq!(ProcessExit::Signal(15).signal(), Some(15));
        assert_eq!(ProcessExit::Signal(15).code(), None);
    }

    #[test]
    fn exit_display_is_readable() {
        assert_eq!(ProcessExit::Code(1).to_string(), "exited with status 1");
        assert_eq!(ProcessExit::Signal(9).to_string(), "terminated by signal 9");
    }

    #[test]
    fn launch_failure_display_is_readable() {
        assert_eq!(LaunchFailure::NotFound.to_string(), "executable not found");
        assert_eq!(
            LaunchFailure::PermissionDenied.to_string(),
            "permission denied"
        );
        assert_eq!(
            LaunchFailure::Other {
                message: "exec format error".to_owned()
            }
            .to_string(),
            "exec format error"
        );
    }

    #[test]
    fn outcome_categories_are_stable() {
        assert_eq!(
            ExecutionOutcome::Completed(ProcessExit::Code(0)).category(),
            "exit-success"
        );
        assert_eq!(
            ExecutionOutcome::Completed(ProcessExit::Code(2)).category(),
            "nonzero-exit"
        );
        assert_eq!(
            ExecutionOutcome::Completed(ProcessExit::Signal(6)).category(),
            "signal-exit"
        );
        assert_eq!(
            ExecutionOutcome::LaunchFailed(LaunchFailure::NotFound).category(),
            "launch-not-found"
        );
        assert_eq!(
            ExecutionOutcome::LaunchFailed(LaunchFailure::PermissionDenied).category(),
            "launch-permission-denied"
        );
        assert_eq!(
            ExecutionOutcome::LaunchFailed(LaunchFailure::Other {
                message: String::new()
            })
            .category(),
            "launch-failed"
        );
        assert_eq!(ExecutionOutcome::TimedOut.category(), "timeout");
        assert_eq!(ExecutionOutcome::Cancelled.category(), "cancelled");
    }

    #[test]
    fn success_is_only_a_completed_zero_exit() {
        assert!(report(ExecutionOutcome::Completed(ProcessExit::Code(0))).is_success());
        assert!(!report(ExecutionOutcome::Completed(ProcessExit::Code(1))).is_success());
        assert!(!report(ExecutionOutcome::Completed(ProcessExit::Signal(9))).is_success());
        assert!(!report(ExecutionOutcome::LaunchFailed(LaunchFailure::NotFound)).is_success());
        assert!(!report(ExecutionOutcome::TimedOut).is_success());
        assert!(!report(ExecutionOutcome::Cancelled).is_success());
    }

    #[test]
    fn exit_status_is_only_available_for_completed_processes() {
        assert_eq!(
            report(ExecutionOutcome::Completed(ProcessExit::Code(1))).exit_status(),
            Some(ProcessExit::Code(1))
        );
        assert_eq!(report(ExecutionOutcome::TimedOut).exit_status(), None);
        assert_eq!(
            report(ExecutionOutcome::LaunchFailed(LaunchFailure::NotFound)).exit_status(),
            None
        );
        assert_eq!(report(ExecutionOutcome::Cancelled).exit_status(), None);
    }

    #[test]
    fn failure_descriptions_identify_context_and_command() {
        assert_eq!(
            report(ExecutionOutcome::Completed(ProcessExit::Code(1)))
                .failure_description()
                .as_deref(),
            Some("storage/prepare-storage: 'sleep' exited with status 1")
        );
        assert_eq!(
            report(ExecutionOutcome::Completed(ProcessExit::Signal(9)))
                .failure_description()
                .as_deref(),
            Some("storage/prepare-storage: 'sleep' terminated by signal 9")
        );
        assert_eq!(
            report(ExecutionOutcome::LaunchFailed(LaunchFailure::NotFound))
                .failure_description()
                .as_deref(),
            Some("storage/prepare-storage: 'sleep' failed to launch: executable not found")
        );
        assert_eq!(
            report(ExecutionOutcome::TimedOut)
                .failure_description()
                .as_deref(),
            Some("storage/prepare-storage: 'sleep' timed out after 120ms")
        );
        assert_eq!(
            report(ExecutionOutcome::Cancelled)
                .failure_description()
                .as_deref(),
            Some("storage/prepare-storage: 'sleep' was cancelled")
        );
        assert_eq!(
            report(ExecutionOutcome::Completed(ProcessExit::Code(0))).failure_description(),
            None
        );
    }

    #[test]
    fn launch_failure_descriptions_carry_the_underlying_message() {
        let report = report(ExecutionOutcome::LaunchFailed(LaunchFailure::Other {
            message: "exec format error".to_owned(),
        }));
        assert_eq!(
            report.failure_description().as_deref(),
            Some("storage/prepare-storage: 'sleep' failed to launch: exec format error")
        );
    }

    #[test]
    fn cleanup_failures_are_appended_to_failure_descriptions() {
        let mut timed_out = report(ExecutionOutcome::TimedOut);
        timed_out.set_cleanup_error("failed to signal the process group: boom".to_owned());
        assert_eq!(
            timed_out.failure_description().as_deref(),
            Some(
                "storage/prepare-storage: 'sleep' timed out after 120ms; cleanup also failed: failed to signal the process group: boom"
            )
        );

        let mut cancelled = report(ExecutionOutcome::Cancelled);
        cancelled.set_cleanup_error("failed to reap child: boom".to_owned());
        assert_eq!(
            cancelled.failure_description().as_deref(),
            Some(
                "storage/prepare-storage: 'sleep' was cancelled; cleanup also failed: failed to reap child: boom"
            )
        );
    }

    #[test]
    fn cleanup_errors_do_not_affect_successful_reports() {
        let mut completed = report(ExecutionOutcome::Completed(ProcessExit::Code(0)));
        completed.set_cleanup_error("failed to reap child: boom".to_owned());

        assert!(completed.is_success());
        assert_eq!(completed.failure_description(), None);
    }

    #[test]
    fn captured_output_is_accessible_as_bytes_and_text() {
        let report = ExecutionReport::new(
            summary(),
            context(),
            ExecutionOutcome::Completed(ProcessExit::Code(0)),
            b"formatted\n".to_vec(),
            b"warned\n".to_vec(),
            Duration::from_millis(40),
        );
        assert_eq!(report.stdout(), b"formatted\n");
        assert_eq!(report.stderr(), b"warned\n");
        assert_eq!(report.stdout_lossy(), "formatted\n");
        assert_eq!(report.stderr_lossy(), "warned\n");
        assert_eq!(report.duration(), Duration::from_millis(40));
    }

    #[test]
    fn report_debug_output_does_not_expose_captured_output() {
        let report = ExecutionReport::new(
            summary(),
            context(),
            ExecutionOutcome::Completed(ProcessExit::Code(0)),
            b"ein-debug-stdout-secret\n".to_vec(),
            b"ein-debug-stderr-secret\n".to_vec(),
            Duration::from_millis(40),
        );
        let rendered = format!("{report:?}");
        assert!(!rendered.contains("ein-debug-stdout-secret"), "{rendered}");
        assert!(!rendered.contains("ein-debug-stderr-secret"), "{rendered}");
        assert!(rendered.contains("stdout_bytes"), "{rendered}");
        assert!(rendered.contains("stderr_bytes"), "{rendered}");
    }

    #[test]
    fn reports_keep_the_context_of_the_request() {
        let report = report(ExecutionOutcome::Completed(ProcessExit::Code(0)));
        assert_eq!(report.context(), &context());
        assert_eq!(report.summary().program(), "sleep");
    }
}

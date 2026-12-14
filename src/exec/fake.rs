use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::time::Duration;

use crate::exec::executor::Executor;
use crate::exec::request::CommandRequest;
use crate::exec::result::{ExecutionOutcome, ExecutionReport, LaunchFailure, ProcessExit};

#[derive(Clone, PartialEq, Eq)]
pub struct PlannedOutcome {
    outcome: ExecutionOutcome,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    duration: Duration,
}

impl fmt::Debug for PlannedOutcome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PlannedOutcome")
            .field("outcome", &self.outcome)
            .field("stdout_bytes", &self.stdout.len())
            .field("stderr_bytes", &self.stderr.len())
            .field("duration", &self.duration)
            .finish()
    }
}

impl PlannedOutcome {
    pub fn success() -> Self {
        Self::completed(ProcessExit::Code(0))
    }

    pub fn exit(code: i32) -> Self {
        Self::completed(ProcessExit::Code(code))
    }

    pub fn signal(signal: i32) -> Self {
        Self::completed(ProcessExit::Signal(signal))
    }

    pub fn launch_failed(failure: LaunchFailure) -> Self {
        Self::with_outcome(ExecutionOutcome::LaunchFailed(failure))
    }

    pub fn timed_out() -> Self {
        Self::with_outcome(ExecutionOutcome::TimedOut)
    }

    pub fn cancelled() -> Self {
        Self::with_outcome(ExecutionOutcome::Cancelled)
    }

    const fn completed(exit: ProcessExit) -> Self {
        Self::with_outcome(ExecutionOutcome::Completed(exit))
    }

    const fn with_outcome(outcome: ExecutionOutcome) -> Self {
        Self {
            outcome,
            stdout: Vec::new(),
            stderr: Vec::new(),
            duration: Duration::ZERO,
        }
    }

    pub fn stdout(mut self, stdout: impl Into<Vec<u8>>) -> Self {
        self.stdout = stdout.into();
        self
    }

    pub fn stderr(mut self, stderr: impl Into<Vec<u8>>) -> Self {
        self.stderr = stderr.into();
        self
    }

    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }
}

#[derive(Default)]
pub struct FakeExecutor {
    planned: RefCell<VecDeque<PlannedOutcome>>,
    requests: RefCell<Vec<CommandRequest>>,
}

impl fmt::Debug for FakeExecutor {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FakeExecutor")
            .field("planned", &self.planned.borrow().len())
            .field("requests", &self.requests.borrow().len())
            .finish()
    }
}

impl FakeExecutor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn plan(&self, outcome: PlannedOutcome) {
        self.planned.borrow_mut().push_back(outcome);
    }

    pub fn requests(&self) -> Vec<CommandRequest> {
        self.requests.borrow().clone()
    }
}

impl Executor for FakeExecutor {
    fn run(&self, request: &CommandRequest) -> ExecutionReport {
        let planned = self.planned.borrow_mut().pop_front().unwrap_or_else(|| {
            panic!(
                "no planned outcome for command '{}'; call FakeExecutor::plan before executing",
                request.program()
            )
        });
        self.requests.borrow_mut().push(request.clone());
        ExecutionReport::new(
            request.summary(),
            *request.context(),
            planned.outcome,
            planned.stdout,
            planned.stderr,
            planned.duration,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::process::ProcessExecutor;
    use crate::exec::request::{Argument, Cancellation, EnvValue, ExecutionContext};
    use std::path::Path;

    const fn context() -> ExecutionContext {
        ExecutionContext::new("test").with_stage("fake")
    }

    #[test]
    fn planned_success_reports_zero_exit_and_output() {
        let fake = FakeExecutor::new();
        fake.plan(
            PlannedOutcome::success()
                .stdout("installed\n")
                .duration(Duration::from_millis(250)),
        );
        let request = CommandRequest::new("nixos-install", context()).arg_value("--flake");
        let report = fake.run(&request);

        assert_eq!(
            report.outcome(),
            &ExecutionOutcome::Completed(ProcessExit::Code(0))
        );
        assert!(report.is_success());
        assert_eq!(report.stdout_lossy(), "installed\n");
        assert_eq!(report.stderr_lossy(), "");
        assert_eq!(report.duration(), Duration::from_millis(250));
        assert_eq!(report.context(), &context());
        assert_eq!(report.summary().program(), "nixos-install");
    }

    #[test]
    fn planned_exit_statuses_preserve_stderr() {
        let fake = FakeExecutor::new();
        fake.plan(PlannedOutcome::exit(1).stderr("mount failed\n"));
        let request = CommandRequest::new("mount", context());
        let report = fake.run(&request);

        assert_eq!(
            report.outcome(),
            &ExecutionOutcome::Completed(ProcessExit::Code(1))
        );
        assert!(!report.is_success());
        assert_eq!(report.stderr_lossy(), "mount failed\n");
        assert_eq!(report.stdout_lossy(), "");
        assert_eq!(
            report.failure_description().as_deref(),
            Some("test/fake: 'mount' exited with status 1")
        );
    }

    #[test]
    fn planned_launch_failures_are_classified() {
        let missing = FakeExecutor::new();
        missing.plan(PlannedOutcome::launch_failed(LaunchFailure::NotFound));
        let report = missing.run(&CommandRequest::new("sgdisk", context()));
        assert_eq!(
            report.outcome(),
            &ExecutionOutcome::LaunchFailed(LaunchFailure::NotFound)
        );
        assert_eq!(report.stdout_lossy(), "");
        assert_eq!(report.stderr_lossy(), "");

        let denied = FakeExecutor::new();
        denied.plan(PlannedOutcome::launch_failed(
            LaunchFailure::PermissionDenied,
        ));
        let report = denied.run(&CommandRequest::new("sgdisk", context()));
        assert_eq!(
            report.outcome(),
            &ExecutionOutcome::LaunchFailed(LaunchFailure::PermissionDenied)
        );
    }

    #[test]
    fn planned_timeouts_cancellations_and_signals_are_reported() {
        let timed_out = FakeExecutor::new();
        timed_out.plan(PlannedOutcome::timed_out());
        assert_eq!(
            timed_out
                .run(&CommandRequest::new("sleep", context()))
                .outcome(),
            &ExecutionOutcome::TimedOut
        );

        let cancelled = FakeExecutor::new();
        cancelled.plan(PlannedOutcome::cancelled());
        assert_eq!(
            cancelled
                .run(&CommandRequest::new("sleep", context()))
                .outcome(),
            &ExecutionOutcome::Cancelled
        );

        let signalled = FakeExecutor::new();
        signalled.plan(PlannedOutcome::signal(9));
        assert_eq!(
            signalled
                .run(&CommandRequest::new("sleep", context()))
                .outcome(),
            &ExecutionOutcome::Completed(ProcessExit::Signal(9))
        );
    }

    #[test]
    fn requests_are_recorded_verbatim_for_inspection() {
        let fake = FakeExecutor::new();
        fake.plan(PlannedOutcome::success());
        let cancellation = Cancellation::new();
        let request = CommandRequest::new("nix", context())
            .arg_value("copy")
            .arg_value("--to")
            .arg_secret("ssh://cache.example?password=sekret")
            .with_working_directory("/tmp/work")
            .env("GIT_SSH_COMMAND", "ssh -i /path/to/key")
            .secret_env("ATTIC_TOKEN", "sekret-token")
            .with_timeout(Duration::from_secs(60))
            .with_cancellation(cancellation.clone());
        fake.run(&request);

        let recorded = fake.requests();
        assert_eq!(recorded.len(), 1);
        let recorded = &recorded[0];
        assert_eq!(recorded.program(), "nix");
        assert_eq!(
            recorded.arguments(),
            [
                Argument::plain("copy"),
                Argument::plain("--to"),
                Argument::secret("ssh://cache.example?password=sekret")
            ]
        );
        assert_eq!(
            recorded.arguments()[2].value(),
            "ssh://cache.example?password=sekret"
        );
        assert_eq!(recorded.working_directory(), Some(Path::new("/tmp/work")));
        assert_eq!(
            recorded
                .environment()
                .get("GIT_SSH_COMMAND")
                .map(EnvValue::value),
            Some("ssh -i /path/to/key")
        );
        assert_eq!(
            recorded
                .environment()
                .get("ATTIC_TOKEN")
                .map(EnvValue::value),
            Some("sekret-token")
        );
        assert_eq!(recorded.timeout(), Some(Duration::from_secs(60)));
        assert_eq!(recorded.cancellation(), Some(&cancellation));
        assert_eq!(recorded.context(), &context());
    }

    #[test]
    fn reports_carry_redacted_summaries_even_for_recorded_secrets() {
        let fake = FakeExecutor::new();
        fake.plan(PlannedOutcome::success());
        let request = CommandRequest::new("nix", context())
            .arg_secret("sekret-token")
            .secret_env("ATTIC_TOKEN", "sekret-token");
        let report = fake.run(&request);

        let rendered = report.summary().to_string();
        assert!(rendered.contains("[REDACTED]"), "{rendered}");
        assert!(!rendered.contains("sekret-token"), "{rendered}");
        assert!(report.stdout_lossy().is_empty());
        assert!(report.stderr_lossy().is_empty());
    }

    #[test]
    fn planned_outcome_debug_output_does_not_expose_output() {
        let planned = PlannedOutcome::success()
            .stdout("ein-debug-planned-stdout-secret\n")
            .stderr("ein-debug-planned-stderr-secret\n");
        let rendered = format!("{planned:?}");
        assert!(
            !rendered.contains("ein-debug-planned-stdout-secret"),
            "{rendered}"
        );
        assert!(
            !rendered.contains("ein-debug-planned-stderr-secret"),
            "{rendered}"
        );
    }

    #[test]
    fn fake_executor_debug_output_does_not_expose_recorded_secrets() {
        let fake = FakeExecutor::new();
        fake.plan(PlannedOutcome::success().stdout("ein-debug-stdout-secret\n"));
        fake.run(
            &CommandRequest::new("nix", context())
                .arg_secret("ein-debug-secret-argument")
                .secret_env("ATTIC_TOKEN", "ein-debug-secret-env"),
        );

        let rendered = format!("{fake:?}");
        assert!(
            !rendered.contains("ein-debug-secret-argument"),
            "{rendered}"
        );
        assert!(!rendered.contains("ein-debug-secret-env"), "{rendered}");
        assert!(!rendered.contains("ein-debug-stdout-secret"), "{rendered}");
        assert!(rendered.contains("requests: 1"), "{rendered}");
    }

    #[test]
    fn planned_outcomes_are_consumed_in_order() {
        let fake = FakeExecutor::new();
        fake.plan(PlannedOutcome::exit(1));
        fake.plan(PlannedOutcome::success());
        let request = CommandRequest::new("step", context());

        assert_eq!(
            fake.run(&request).outcome(),
            &ExecutionOutcome::Completed(ProcessExit::Code(1))
        );
        assert_eq!(
            fake.run(&request).outcome(),
            &ExecutionOutcome::Completed(ProcessExit::Code(0))
        );
        assert_eq!(fake.requests().len(), 2);
    }

    #[test]
    fn unplanned_executions_fail_loudly() {
        let fake = FakeExecutor::new();
        let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            fake.run(&CommandRequest::new("anything", context()))
        }));
        let payload = attempt.expect_err("unplanned executions should panic");
        let message = payload
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default();
        assert!(message.contains("no planned outcome"), "{message}");
    }

    #[test]
    fn executors_are_interchangeable_through_the_interface() {
        fn ran_successfully(executor: &dyn Executor, request: &CommandRequest) -> bool {
            executor.run(request).is_success()
        }

        let fake = FakeExecutor::new();
        fake.plan(PlannedOutcome::success());
        assert!(ran_successfully(
            &fake,
            &CommandRequest::new("anything", context())
        ));

        let real = ProcessExecutor;
        assert!(ran_successfully(
            &real,
            &CommandRequest::new("true", context())
        ));
    }
}

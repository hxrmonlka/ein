use std::io::{ErrorKind, Read};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::process::CommandExt;

use crate::exec::executor::Executor;
use crate::exec::request::{Cancellation, CommandRequest};
use crate::exec::result::{ExecutionOutcome, ExecutionReport, LaunchFailure, ProcessExit};

const POLL_QUANTUM: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProcessExecutor;

enum Wait {
    Exited(ExitStatus),
    TimedOut { cleanup: Option<String> },
    Cancelled { cleanup: Option<String> },
    Supervision(SupervisionFailure),
}

struct SupervisionFailure {
    message: String,
    cleanup: Option<String>,
}

fn terminate(child: &mut Child) -> Result<(), String> {
    let mut failures = Vec::new();
    #[cfg(unix)]
    if let Err(error) = signal_process_group(child.id()) {
        failures.push(format!("failed to signal the process group: {error}"));
    }
    if let Err(error) = cleanup_child(child) {
        failures.push(error);
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// The subset of `Child` operations that cleanup relies on. It exists so
/// tests can script inspection, kill and reap outcomes instead of racing
/// real processes; production always runs against a real `Child`.
trait ChildProcess {
    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>>;
    fn kill(&mut self) -> std::io::Result<()>;
    fn wait(&mut self) -> std::io::Result<ExitStatus>;
}

impl ChildProcess for Child {
    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        Child::try_wait(self)
    }

    fn kill(&mut self) -> std::io::Result<()> {
        Child::kill(self)
    }

    fn wait(&mut self) -> std::io::Result<ExitStatus> {
        Child::wait(self)
    }
}

fn cleanup_child<C: ChildProcess>(child: &mut C) -> Result<(), String> {
    match child.try_wait() {
        Ok(Some(_)) => Ok(()),
        Ok(None) => cleanup_running_child(child),
        Err(error) => cleanup_unknown_child(child, error),
    }
}

fn cleanup_running_child<C: ChildProcess>(child: &mut C) -> Result<(), String> {
    match child.kill() {
        Ok(()) => child
            .wait()
            .map(|_| ())
            .map_err(|error| format!("failed to reap child: {error}")),
        Err(kill_error) => kill_race_disposition(kill_error, child.try_wait()),
    }
}

fn kill_race_disposition(
    kill_error: std::io::Error,
    recheck: std::io::Result<Option<ExitStatus>>,
) -> Result<(), String> {
    match recheck {
        // The child exited between the inspection and the kill, so the kill
        // error describes an already-dead process instead of a failed cleanup.
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(format!("failed to kill child: {kill_error}")),
        Err(error) => Err(format!(
            "failed to kill child: {kill_error}; failed to inspect the child again: {error}"
        )),
    }
}

fn cleanup_unknown_child<C: ChildProcess>(
    child: &mut C,
    error: std::io::Error,
) -> Result<(), String> {
    // The inspection error always stays part of the result: without a
    // successful inspection the executor never learns the real state of
    // the child, so this path can never be reported as a clean success.
    let mut failures = vec![format!("failed to inspect child: {error}")];
    match child.kill() {
        Ok(()) => {
            if let Err(reap_error) = child.wait() {
                failures.push(format!("failed to reap child: {reap_error}"));
            }
        }
        Err(kill_error) => {
            // The child may have exited on its own between the failed
            // inspection and the kill, so re-check before reporting the
            // kill failure. A child that is confirmed dead is a benign
            // race rather than a cleanup failure; a child that may still
            // be running keeps the kill failure and must not be awaited
            // here, because termination has not been established.
            if let Err(kill_failure) = kill_race_disposition(kill_error, child.try_wait()) {
                failures.push(kill_failure);
            }
        }
    }
    Err(failures.join("; "))
}

#[cfg(unix)]
fn signal_process_group(pid: u32) -> Result<(), String> {
    // The child was started with process_group(0), so it leads a process
    // group holding the pgid equal to its pid. Signaling the group stops
    // the direct child together with any descendants that inherited the
    // captured output pipes.
    // Safety: killpg only sends a signal to the process group of a child
    // this executor spawned; it performs no memory access.
    let result = unsafe { libc::killpg(pid as libc::pid_t, libc::SIGKILL) };
    if result == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        // No process remains in the group; cleanup is already complete.
        return Ok(());
    }
    Err(error.to_string())
}

fn supervision_failure(child: &mut Child, message: String) -> SupervisionFailure {
    let cleanup = terminate(child).err();
    SupervisionFailure { message, cleanup }
}

fn supervision_outcome(failure: SupervisionFailure) -> ExecutionOutcome {
    let mut message = format!("failed to supervise process: {}", failure.message);
    if let Some(cleanup) = failure.cleanup {
        message.push_str("; cleanup also failed: ");
        message.push_str(&cleanup);
    }
    ExecutionOutcome::LaunchFailed(LaunchFailure::Other { message })
}

fn wait_outcome(waited: Wait) -> (ExecutionOutcome, Option<String>) {
    match waited {
        Wait::Exited(status) => (ExecutionOutcome::Completed(exit_of(status)), None),
        Wait::TimedOut { cleanup } => (ExecutionOutcome::TimedOut, cleanup),
        Wait::Cancelled { cleanup } => (ExecutionOutcome::Cancelled, cleanup),
        Wait::Supervision(failure) => (supervision_outcome(failure), None),
    }
}

fn report_of(
    request: &CommandRequest,
    outcome: ExecutionOutcome,
    cleanup: Option<String>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    duration: Duration,
) -> ExecutionReport {
    let mut report = ExecutionReport::new(
        request.summary(),
        *request.context(),
        outcome,
        stdout,
        stderr,
        duration,
    );
    if let Some(error) = cleanup {
        report.set_cleanup_error(error);
    }
    report
}

fn exit_of(status: ExitStatus) -> ProcessExit {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;

        match status.code() {
            Some(code) => ProcessExit::Code(code),
            None => ProcessExit::Signal(status.signal().unwrap_or_default()),
        }
    }
    #[cfg(not(unix))]
    {
        ProcessExit::Code(status.code().unwrap_or_default())
    }
}

fn read_output<R: Read + Send + 'static>(pipe: R) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut pipe = pipe;
        let mut buffer = Vec::new();
        let _ = pipe.read_to_end(&mut buffer);
        buffer
    })
}

fn wait(child: &mut Child, deadline: Option<Instant>, cancellation: Option<&Cancellation>) -> Wait {
    if deadline.is_none() && cancellation.is_none() {
        return match child.wait() {
            Ok(status) => Wait::Exited(status),
            Err(error) => Wait::Supervision(supervision_failure(child, error.to_string())),
        };
    }
    loop {
        if cancellation.is_some_and(Cancellation::is_cancelled) {
            let check = child.try_wait();
            return race_outcome(child, check, RaceReason::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => return Wait::Exited(status),
            Ok(None) => {}
            Err(error) => return Wait::Supervision(supervision_failure(child, error.to_string())),
        }
        if let Some(deadline) = deadline {
            if Instant::now() >= deadline {
                let check = child.try_wait();
                return race_outcome(child, check, RaceReason::TimedOut);
            }
        }
        thread::sleep(POLL_QUANTUM);
    }
}

enum RaceReason {
    TimedOut,
    Cancelled,
}

fn race_outcome(
    child: &mut Child,
    check: std::io::Result<Option<ExitStatus>>,
    reason: RaceReason,
) -> Wait {
    match check {
        // The child finished on its own just as the deadline or cancellation
        // arrived, so its real exit status wins over the requested outcome.
        Ok(Some(status)) => Wait::Exited(status),
        Ok(None) => {
            let cleanup = terminate(child).err();
            match reason {
                RaceReason::TimedOut => Wait::TimedOut { cleanup },
                RaceReason::Cancelled => Wait::Cancelled { cleanup },
            }
        }
        Err(error) => Wait::Supervision(supervision_failure(child, error.to_string())),
    }
}

fn launch_failure_of(error: &std::io::Error) -> LaunchFailure {
    match error.kind() {
        ErrorKind::NotFound => LaunchFailure::NotFound,
        ErrorKind::PermissionDenied => LaunchFailure::PermissionDenied,
        _ => LaunchFailure::Other {
            message: error.to_string(),
        },
    }
}

fn log_start(request: &CommandRequest) {
    tracing::info!(
        subsystem = request.context().subsystem(),
        stage = request.context().stage(),
        command = %request.summary(),
        timeout_ms = request
            .timeout()
            .map(|timeout| timeout.as_millis() as u64),
        "executing command"
    );
}

fn log_completion(request: &CommandRequest, outcome: &ExecutionOutcome, duration: Duration) {
    let subsystem = request.context().subsystem();
    let stage = request.context().stage();
    let command = request.summary();
    let duration_ms = duration.as_millis() as u64;
    let category = outcome.category();
    match outcome {
        ExecutionOutcome::Completed(ProcessExit::Code(0)) => {
            tracing::info!(
                subsystem,
                stage,
                command = %command,
                duration_ms,
                category,
                exit_code = 0,
                "command completed"
            );
        }
        ExecutionOutcome::Completed(ProcessExit::Code(code)) => {
            tracing::warn!(
                subsystem,
                stage,
                command = %command,
                duration_ms,
                category,
                exit_code = *code,
                "command completed"
            );
        }
        ExecutionOutcome::Completed(ProcessExit::Signal(signal)) => {
            tracing::event!(
                tracing::Level::WARN,
                subsystem,
                stage,
                command = %command,
                duration_ms,
                category,
                exit_signal = *signal,
                "command completed"
            );
        }
        ExecutionOutcome::LaunchFailed(failure) => {
            tracing::event!(
                tracing::Level::ERROR,
                subsystem,
                stage,
                command = %command,
                duration_ms,
                category,
                failure = %failure,
                "command failed to launch"
            );
        }
        ExecutionOutcome::TimedOut => {
            tracing::event!(
                tracing::Level::ERROR,
                subsystem,
                stage,
                command = %command,
                duration_ms,
                category,
                "command timed out"
            );
        }
        ExecutionOutcome::Cancelled => {
            tracing::event!(
                tracing::Level::WARN,
                subsystem,
                stage,
                command = %command,
                duration_ms,
                category,
                "command cancelled"
            );
        }
    }
}

impl Executor for ProcessExecutor {
    fn run(&self, request: &CommandRequest) -> ExecutionReport {
        let start = Instant::now();
        log_start(request);
        if request
            .cancellation()
            .is_some_and(Cancellation::is_cancelled)
        {
            let report = report_of(
                request,
                ExecutionOutcome::Cancelled,
                None,
                Vec::new(),
                Vec::new(),
                start.elapsed(),
            );
            log_completion(request, report.outcome(), report.duration());
            return report;
        }

        let mut command = Command::new(request.program());
        command.args(request.arguments().iter().map(|argument| {
            let value: &str = argument.value();
            value
        }));
        if let Some(directory) = request.working_directory() {
            command.current_dir(directory);
        }
        for (key, value) in request.environment() {
            command.env(key, value.value());
        }
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(unix)]
        command.process_group(0);

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                let report = report_of(
                    request,
                    ExecutionOutcome::LaunchFailed(launch_failure_of(&error)),
                    None,
                    Vec::new(),
                    Vec::new(),
                    start.elapsed(),
                );
                log_completion(request, report.outcome(), report.duration());
                return report;
            }
        };

        let stdout_reader = child.stdout.take().map(read_output);
        let stderr_reader = child.stderr.take().map(read_output);

        let deadline = request.timeout().map(|timeout| start + timeout);
        let waited = wait(&mut child, deadline, request.cancellation());
        let duration = start.elapsed();

        let stdout = stdout_reader
            .map(|reader| reader.join().unwrap_or_default())
            .unwrap_or_default();
        let stderr = stderr_reader
            .map(|reader| reader.join().unwrap_or_default())
            .unwrap_or_default();

        let (outcome, cleanup) = wait_outcome(waited);
        let report = report_of(request, outcome, cleanup, stdout, stderr, duration);
        log_completion(request, report.outcome(), report.duration());
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::request::ExecutionContext;
    use std::collections::VecDeque;
    use std::fs;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, Once};
    use tracing_subscriber::EnvFilter;
    use tracing_subscriber::fmt::MakeWriter;
    use tracing_subscriber::prelude::*;

    const fn test_context() -> ExecutionContext {
        ExecutionContext::new("test").with_stage("process")
    }

    #[derive(Clone, Default)]
    struct LogBuffer(Arc<Mutex<Vec<u8>>>);

    impl LogBuffer {
        fn contents(&self) -> String {
            let sink = self
                .0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            String::from_utf8(sink.clone()).expect("logs should be utf-8")
        }
    }

    impl Write for LogBuffer {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            let mut sink = self
                .0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            sink.extend_from_slice(buffer);
            Ok(buffer.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for LogBuffer {
        type Writer = LogBuffer;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    fn log_subscriber(buffer: &LogBuffer) -> impl tracing::Subscriber + use<> {
        tracing_subscriber::registry()
            .with(EnvFilter::new("debug"))
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(buffer.clone())
                    .compact(),
            )
    }

    fn capture_logs(buffer: &LogBuffer, body: impl FnOnce()) {
        init_shared_diagnostics();
        tracing::subscriber::with_default(log_subscriber(buffer), || {
            tracing::callsite::rebuild_interest_cache();
            body();
        });
    }

    fn init_shared_diagnostics() {
        static INIT: Once = Once::new();
        INIT.call_once(|| {
            let _ = tracing::subscriber::set_global_default(
                tracing_subscriber::fmt()
                    .with_writer(std::io::sink)
                    .finish(),
            );
        });
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("ein-exec-{}-{label}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("temp directory should be created");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn running_as_root() -> bool {
        fs::read_to_string("/proc/self/status").is_ok_and(|status| {
            status
                .lines()
                .any(|line| line.starts_with("Uid:") && line.split_whitespace().nth(1) == Some("0"))
        })
    }

    #[test]
    fn successful_commands_capture_output_status_and_duration() {
        let executor = ProcessExecutor;
        let request = CommandRequest::new("echo", test_context()).arg_value("ein-hello");
        let report = executor.run(&request);

        assert_eq!(
            report.outcome(),
            &ExecutionOutcome::Completed(ProcessExit::Code(0))
        );
        assert!(report.is_success());
        assert_eq!(report.stdout_lossy(), "ein-hello\n");
        assert_eq!(report.stderr_lossy(), "");
        assert!(report.duration() > Duration::ZERO);
        assert!(report.exit_status().is_some_and(ProcessExit::is_success));
        assert_eq!(report.failure_description(), None);
    }

    #[test]
    fn failing_exit_statuses_are_preserved() {
        let executor = ProcessExecutor;
        let report = executor.run(&CommandRequest::new("false", test_context()));

        assert_eq!(
            report.outcome(),
            &ExecutionOutcome::Completed(ProcessExit::Code(1))
        );
        assert!(!report.is_success());
        assert_eq!(
            report.failure_description().as_deref(),
            Some("test/process: 'false' exited with status 1")
        );
    }

    #[test]
    fn captured_stderr_remains_accessible_on_failure() {
        let executor = ProcessExecutor;
        let request =
            CommandRequest::new("ls", test_context()).arg_value("/ein-missing-path-for-exec-tests");
        let report = executor.run(&request);

        assert!(matches!(
            report.outcome(),
            ExecutionOutcome::Completed(ProcessExit::Code(code)) if *code != 0
        ));
        assert!(
            report
                .stderr_lossy()
                .contains("ein-missing-path-for-exec-tests")
        );
        assert!(
            report
                .failure_description()
                .expect("failed ls should have a description")
                .contains("exited with status")
        );
    }

    #[test]
    fn missing_executables_are_classified_as_launch_failures() {
        let executor = ProcessExecutor;
        let report = executor.run(&CommandRequest::new(
            "ein-definitely-missing-executable",
            test_context(),
        ));

        assert_eq!(
            report.outcome(),
            &ExecutionOutcome::LaunchFailed(LaunchFailure::NotFound)
        );
        assert!(!report.is_success());
        assert!(report.stdout().is_empty());
        assert!(report.stderr().is_empty());
        assert_eq!(
            report.failure_description().as_deref(),
            Some(
                "test/process: 'ein-definitely-missing-executable' failed to launch: executable not found"
            )
        );
    }

    #[test]
    fn permission_failures_are_classified() {
        if running_as_root() {
            return;
        }
        let directory = TempDir::new("permission");
        let program = directory.path().join("blocked");
        fs::write(&program, b"").expect("fixture file should be written");
        fs::set_permissions(&program, fs::Permissions::from_mode(0o000))
            .expect("fixture permissions should be set");

        let executor = ProcessExecutor;
        let request = CommandRequest::new(program.display().to_string(), test_context());
        let report = executor.run(&request);

        assert_eq!(
            report.outcome(),
            &ExecutionOutcome::LaunchFailed(LaunchFailure::PermissionDenied)
        );
        let expected = format!(
            "test/process: '{}' failed to launch: permission denied",
            program.display()
        );
        assert_eq!(
            report.failure_description().as_deref(),
            Some(expected.as_str())
        );
    }

    #[test]
    fn working_directories_apply_to_the_child_process() {
        let directory = TempDir::new("cwd");
        let executor = ProcessExecutor;
        let request =
            CommandRequest::new("pwd", test_context()).with_working_directory(directory.path());
        let report = executor.run(&request);

        assert!(report.is_success());
        assert_eq!(
            report.stdout_lossy().trim(),
            directory.path().to_string_lossy()
        );
    }

    #[test]
    fn environment_overrides_reach_the_child_process() {
        let executor = ProcessExecutor;
        let request = CommandRequest::new("printenv", test_context())
            .arg_value("EIN_EXEC_TEST_MARKER")
            .env("EIN_EXEC_TEST_MARKER", "ein-env-override");
        let report = executor.run(&request);

        assert!(report.is_success());
        assert_eq!(report.stdout_lossy().trim(), "ein-env-override");
    }

    #[test]
    fn large_outputs_are_captured_without_deadlock() {
        let executor = ProcessExecutor;
        let request = CommandRequest::new("head", test_context())
            .arg_value("-c")
            .arg_value("2000000")
            .arg_value("/dev/zero");
        let report = executor.run(&request);

        assert!(report.is_success());
        assert_eq!(report.stdout().len(), 2_000_000);
    }

    #[test]
    fn timeouts_terminate_the_process_and_are_reported() {
        let executor = ProcessExecutor;
        let request = CommandRequest::new("sleep", test_context())
            .arg_value("30")
            .with_timeout(Duration::from_millis(100));
        let report = executor.run(&request);

        assert_eq!(report.outcome(), &ExecutionOutcome::TimedOut);
        assert!(!report.is_success());
        assert!(report.duration() >= Duration::from_millis(100));
        assert!(report.duration() < Duration::from_secs(5));
        assert!(
            report
                .failure_description()
                .expect("timed out command should have a description")
                .contains("'sleep' timed out after")
        );
    }

    #[test]
    fn cancellation_terminates_a_running_process() {
        let executor = ProcessExecutor;
        let cancellation = Cancellation::new();
        let trigger = cancellation.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            trigger.cancel();
        });
        let request = CommandRequest::new("sleep", test_context())
            .arg_value("30")
            .with_cancellation(cancellation);
        let report = executor.run(&request);

        assert_eq!(report.outcome(), &ExecutionOutcome::Cancelled);
        assert!(report.duration() < Duration::from_secs(5));
        assert_eq!(
            report.failure_description().as_deref(),
            Some("test/process: 'sleep' was cancelled")
        );
    }

    #[test]
    fn cancelled_requests_are_not_spawned_at_all() {
        let executor = ProcessExecutor;
        let cancellation = Cancellation::new();
        cancellation.cancel();
        let request = CommandRequest::new("echo", test_context())
            .arg_value("should-not-run")
            .with_cancellation(cancellation);
        let report = executor.run(&request);

        assert_eq!(report.outcome(), &ExecutionOutcome::Cancelled);
        assert!(report.stdout().is_empty());
        assert!(report.duration() < Duration::from_millis(50));
    }

    #[test]
    fn supervision_failures_preserve_the_original_message() {
        let outcome = supervision_outcome(SupervisionFailure {
            message: "waitpid interrupted".to_owned(),
            cleanup: None,
        });
        assert!(matches!(outcome, ExecutionOutcome::LaunchFailed(_)));
        assert_eq!(outcome.category(), "launch-failed");
        if let ExecutionOutcome::LaunchFailed(LaunchFailure::Other { message }) = outcome {
            assert_eq!(message, "failed to supervise process: waitpid interrupted");
        } else {
            panic!("expected a launch failure");
        }
    }

    #[test]
    fn supervision_failures_surface_cleanup_errors() {
        let outcome = supervision_outcome(SupervisionFailure {
            message: "waitpid interrupted".to_owned(),
            cleanup: Some("failed to reap child: no child processes".to_owned()),
        });
        if let ExecutionOutcome::LaunchFailed(LaunchFailure::Other { message }) = outcome {
            assert!(message.contains("failed to supervise process: waitpid interrupted"));
            assert!(message.contains("cleanup also failed"));
            assert!(message.contains("failed to reap child: no child processes"));
        } else {
            panic!("expected a launch failure");
        }
    }

    fn spawn_sleep() -> Child {
        Command::new("sleep")
            .arg("30")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("sleep should spawn")
    }

    #[test]
    fn supervision_errors_in_the_final_race_check_are_not_swallowed() {
        let mut child = spawn_sleep();
        let expected = std::io::Error::from_raw_os_error(libc::EIO).to_string();

        for reason in [RaceReason::TimedOut, RaceReason::Cancelled] {
            let failure = std::io::Error::from_raw_os_error(libc::EIO);
            let waited = race_outcome(&mut child, Err(failure), reason);

            match waited {
                Wait::Supervision(supervision) => {
                    assert_eq!(
                        supervision.message, expected,
                        "the original supervision error must be preserved"
                    );
                    assert!(
                        supervision.cleanup.is_none(),
                        "cleanup of the managed child should have succeeded: {:?}",
                        supervision.cleanup
                    );
                }
                _ => panic!("a supervision failure must not become a timeout or cancellation"),
            }
        }
    }

    #[test]
    fn the_final_race_check_terminates_running_children_and_preserves_the_reason() {
        let mut timed_out_child = spawn_sleep();
        assert!(matches!(
            race_outcome(&mut timed_out_child, Ok(None), RaceReason::TimedOut),
            Wait::TimedOut { cleanup: None }
        ));
        assert!(
            timed_out_child
                .try_wait()
                .is_ok_and(|state| state.is_some())
        );

        let mut cancelled_child = spawn_sleep();
        assert!(matches!(
            race_outcome(&mut cancelled_child, Ok(None), RaceReason::Cancelled),
            Wait::Cancelled { cleanup: None }
        ));
        assert!(
            cancelled_child
                .try_wait()
                .is_ok_and(|state| state.is_some())
        );
    }

    #[test]
    fn timeout_cleanup_failures_are_retained_in_the_report() {
        let request = CommandRequest::new("sleep", test_context()).arg_value("30");
        let (outcome, cleanup) = wait_outcome(Wait::TimedOut {
            cleanup: Some("failed to signal the process group: Operation not permitted".to_owned()),
        });
        let report = report_of(
            &request,
            outcome,
            cleanup,
            Vec::new(),
            Vec::new(),
            Duration::from_millis(120),
        );

        assert_eq!(report.outcome(), &ExecutionOutcome::TimedOut);
        assert_eq!(report.outcome().category(), "timeout");
        let description = report
            .failure_description()
            .expect("a timed-out command should have a description");
        assert!(
            description.contains("'sleep' timed out after 120ms"),
            "{description}"
        );
        assert!(description.contains("cleanup also failed"), "{description}");
        assert!(
            description.contains("failed to signal the process group"),
            "{description}"
        );
    }

    #[test]
    fn timeout_reports_without_cleanup_failures_keep_the_existing_description() {
        let request = CommandRequest::new("sleep", test_context()).arg_value("30");
        let (outcome, cleanup) = wait_outcome(Wait::TimedOut { cleanup: None });
        let report = report_of(
            &request,
            outcome,
            cleanup,
            Vec::new(),
            Vec::new(),
            Duration::from_millis(120),
        );

        assert_eq!(report.outcome(), &ExecutionOutcome::TimedOut);
        assert_eq!(
            report.failure_description().as_deref(),
            Some("test/process: 'sleep' timed out after 120ms")
        );
    }

    #[test]
    fn cancellation_cleanup_failures_are_retained_in_the_report() {
        let request = CommandRequest::new("sleep", test_context()).arg_value("30");
        let (outcome, cleanup) = wait_outcome(Wait::Cancelled {
            cleanup: Some("failed to reap child: no child processes".to_owned()),
        });
        let report = report_of(
            &request,
            outcome,
            cleanup,
            Vec::new(),
            Vec::new(),
            Duration::from_millis(80),
        );

        assert_eq!(report.outcome(), &ExecutionOutcome::Cancelled);
        assert_eq!(report.outcome().category(), "cancelled");
        let description = report
            .failure_description()
            .expect("a cancelled command should have a description");
        assert!(
            description.contains("'sleep' was cancelled"),
            "{description}"
        );
        assert!(description.contains("cleanup also failed"), "{description}");
        assert!(
            description.contains("failed to reap child"),
            "{description}"
        );
    }

    #[test]
    fn cancellation_reports_without_cleanup_failures_keep_the_existing_description() {
        let request = CommandRequest::new("sleep", test_context()).arg_value("30");
        let (outcome, cleanup) = wait_outcome(Wait::Cancelled { cleanup: None });
        let report = report_of(
            &request,
            outcome,
            cleanup,
            Vec::new(),
            Vec::new(),
            Duration::from_millis(80),
        );

        assert_eq!(report.outcome(), &ExecutionOutcome::Cancelled);
        assert_eq!(
            report.failure_description().as_deref(),
            Some("test/process: 'sleep' was cancelled")
        );
    }

    #[test]
    fn terminate_reaps_a_live_child() {
        let mut child = Command::new("sleep")
            .arg("30")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("sleep should spawn");

        assert!(child.try_wait().expect("poll should succeed").is_none());
        terminate(&mut child).expect("termination should succeed");
        assert!(child.try_wait().expect("poll should succeed").is_some());
        terminate(&mut child).expect("terminating an already-reaped child should stay successful");
        assert!(child.try_wait().expect("poll should succeed").is_some());
    }

    fn exited_status() -> ExitStatus {
        use std::os::unix::process::ExitStatusExt;

        ExitStatus::from_raw(0)
    }

    /// A child that replays scripted inspection, kill and reap outcomes so
    /// the cleanup paths can be exercised without racing real processes.
    #[derive(Default)]
    struct ScriptedChild {
        inspects: VecDeque<std::io::Result<Option<ExitStatus>>>,
        kills: VecDeque<std::io::Result<()>>,
        reaps: VecDeque<std::io::Result<ExitStatus>>,
        kill_attempts: usize,
        reap_attempts: usize,
    }

    impl ScriptedChild {
        fn inspecting(mut self, result: std::io::Result<Option<ExitStatus>>) -> Self {
            self.inspects.push_back(result);
            self
        }

        fn killing(mut self, result: std::io::Result<()>) -> Self {
            self.kills.push_back(result);
            self
        }

        fn reaping(mut self, result: std::io::Result<ExitStatus>) -> Self {
            self.reaps.push_back(result);
            self
        }
    }

    impl ChildProcess for ScriptedChild {
        fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
            self.inspects
                .pop_front()
                .expect("the script should provide an inspection result")
        }

        fn kill(&mut self) -> std::io::Result<()> {
            self.kill_attempts += 1;
            self.kills
                .pop_front()
                .expect("the script should provide a kill result")
        }

        fn wait(&mut self) -> std::io::Result<ExitStatus> {
            self.reap_attempts += 1;
            self.reaps
                .pop_front()
                .expect("the script should provide a reap result")
        }
    }

    fn inspection_error() -> std::io::Error {
        std::io::Error::from_raw_os_error(libc::EIO)
    }

    fn unconfirmed_kill_error() -> std::io::Error {
        std::io::Error::from_raw_os_error(libc::ESRCH)
    }

    #[test]
    fn kill_failures_after_failed_inspections_are_benign_when_the_child_exited() {
        // Inspection fails, the kill misses because the child exited on
        // its own in between, and the reinspection confirms the exit.
        let mut child = ScriptedChild::default()
            .inspecting(Err(inspection_error()))
            .killing(Err(unconfirmed_kill_error()))
            .inspecting(Ok(Some(exited_status())));

        let result = cleanup_child(&mut child);

        let error = result.expect_err("a failed inspection can never be a clean success");
        assert!(error.contains("failed to inspect child"), "{error}");
        assert!(error.contains("Input/output error"), "{error}");
        assert!(
            !error.contains("failed to kill child"),
            "a kill failure against a confirmed exit is a benign race: {error}"
        );
        assert_eq!(child.kill_attempts, 1);
        assert_eq!(
            child.reap_attempts, 0,
            "a confirmed exit must not be reaped again"
        );
    }

    #[test]
    fn kill_failures_after_failed_inspections_stay_reported_while_the_child_runs() {
        // Inspection fails, the kill misses, and the reinspection still
        // sees a running child: termination is unconfirmed, so the kill
        // failure must remain visible and cleanup must not block on it.
        let mut child = ScriptedChild::default()
            .inspecting(Err(inspection_error()))
            .killing(Err(unconfirmed_kill_error()))
            .inspecting(Ok(None));

        let result = cleanup_child(&mut child);

        let error = result.expect_err("the inspection failure must be preserved");
        assert!(error.contains("failed to inspect child"), "{error}");
        assert!(
            error.contains("failed to kill child"),
            "a child that may still be running keeps the kill failure: {error}"
        );
        assert!(error.contains("No such process"), "{error}");
        assert_eq!(child.kill_attempts, 1);
        assert_eq!(
            child.reap_attempts, 0,
            "cleanup must not wait on a child whose termination is unconfirmed"
        );
    }

    #[test]
    fn failed_reinspections_after_failed_kills_keep_every_failure() {
        // Inspection fails, the kill misses, and even the reinspection
        // fails: all three diagnostics must survive without claiming that
        // the child was terminated.
        let mut child = ScriptedChild::default()
            .inspecting(Err(inspection_error()))
            .killing(Err(unconfirmed_kill_error()))
            .inspecting(Err(std::io::Error::from_raw_os_error(libc::ECHILD)));

        let result = cleanup_child(&mut child);

        let error = result.expect_err("every failure must stay visible");
        assert!(error.contains("failed to inspect child"), "{error}");
        assert!(error.contains("failed to kill child"), "{error}");
        assert!(
            error.contains("failed to inspect the child again"),
            "{error}"
        );
        assert_eq!(child.kill_attempts, 1);
        assert_eq!(
            child.reap_attempts, 0,
            "cleanup must not wait on a child whose termination is unconfirmed"
        );
    }

    #[test]
    fn successful_kills_after_failed_inspections_reap_without_extra_diagnostics() {
        let mut child = ScriptedChild::default()
            .inspecting(Err(inspection_error()))
            .killing(Ok(()))
            .reaping(Ok(exited_status()));

        let result = cleanup_child(&mut child);

        let error = result.expect_err("only the inspection failure remains");
        assert_eq!(
            error,
            format!("failed to inspect child: {}", inspection_error())
        );
        assert_eq!(child.reap_attempts, 1, "a killed child must be reaped");
    }

    #[test]
    fn reap_failures_after_successful_kills_stay_retained() {
        let mut child = ScriptedChild::default()
            .inspecting(Err(inspection_error()))
            .killing(Ok(()))
            .reaping(Err(std::io::Error::from_raw_os_error(libc::ECHILD)));

        let result = cleanup_child(&mut child);

        let error = result.expect_err("the inspection failure must stay reported");
        assert!(error.contains("failed to inspect child"), "{error}");
        assert!(error.contains("failed to reap child"), "{error}");
        assert_eq!(child.reap_attempts, 1);
    }

    #[test]
    fn kill_errors_after_a_confirmed_exit_are_not_cleanup_failures() {
        let kill_error = std::io::Error::from_raw_os_error(libc::ESRCH);
        let disposition = kill_race_disposition(kill_error, Ok(Some(exited_status())));

        assert_eq!(disposition, Ok(()));
    }

    #[test]
    fn kill_errors_on_running_children_are_cleanup_failures() {
        let kill_error = std::io::Error::from_raw_os_error(libc::EPERM);
        let disposition = kill_race_disposition(kill_error, Ok(None));

        let error =
            disposition.expect_err("a running child that resisted the kill must be reported");
        assert!(error.contains("failed to kill child"), "{error}");
        assert!(error.contains("Operation not permitted"), "{error}");
    }

    #[test]
    fn kill_errors_with_failing_reinspections_keep_both_details() {
        let kill_error = std::io::Error::from_raw_os_error(libc::ESRCH);
        let recheck = Err(std::io::Error::from_raw_os_error(libc::ECHILD));
        let disposition = kill_race_disposition(kill_error, recheck);

        let error = disposition.expect_err("both failures must stay visible");
        assert!(error.contains("failed to kill child"), "{error}");
        assert!(
            error.contains("failed to inspect the child again"),
            "{error}"
        );
    }

    #[cfg(target_os = "linux")]
    fn processes_running_with(marker: &str) -> Vec<u32> {
        let mut running = Vec::new();
        let Ok(entries) = fs::read_dir("/proc") else {
            return running;
        };
        for entry in entries.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            let Ok(cmdline) = fs::read(entry.path().join("cmdline")) else {
                continue;
            };
            if cmdline
                .windows(marker.len())
                .any(|window| window == marker.as_bytes())
            {
                running.push(pid);
            }
        }
        running
    }

    #[cfg(target_os = "linux")]
    fn sleep_duration_marker(salt: u32) -> String {
        // The marker doubles as the `sleep` duration and is derived from the
        // test process id so that leftovers of earlier runs or unrelated
        // processes can never match the /proc scan.
        (std::process::id().wrapping_mul(10) + salt).to_string()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn timeouts_terminate_the_process_tree_of_the_managed_command() {
        // `sh` is an explicit test fixture: the shell forks a `sleep`
        // descendant that inherits the captured output pipes. Killing only
        // the direct child would leave that pipe open and the executor
        // blocked until the descendant exits by itself.
        let marker = sleep_duration_marker(1);
        let executor = ProcessExecutor;
        let request = CommandRequest::new("sh", test_context())
            .arg_value("-c")
            .arg_value(format!("sleep {marker} & wait"))
            .with_timeout(Duration::from_millis(150));
        let report = executor.run(&request);

        assert_eq!(report.outcome(), &ExecutionOutcome::TimedOut);
        assert!(report.duration() < Duration::from_secs(5));
        // A process that received SIGKILL may still appear in /proc while
        // it is exiting, so wait for the marker to disappear before
        // judging the cleanup.
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if processes_running_with(&marker).is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            processes_running_with(&marker).is_empty(),
            "the sleep descendant outlived the command"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn terminate_signals_the_group_even_when_the_leader_already_exited() {
        // `sh` is an explicit test fixture: the shell forks a `sleep`
        // descendant into its process group and exits without waiting for
        // it, so cleanup must still reach the group after the direct child
        // is already gone.
        let marker = sleep_duration_marker(2);
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg(format!("sleep {marker} & exit 0"))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command.process_group(0);
        let mut child = command.spawn().expect("shell fixture should spawn");

        let status = child.wait().expect("shell fixture should be reaped");
        assert!(status.success());
        assert!(
            !processes_running_with(&marker).is_empty(),
            "the sleep descendant should still be alive after the shell exited"
        );

        terminate(&mut child).expect("an already-exited direct child must not fail cleanup");

        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if processes_running_with(&marker).is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            processes_running_with(&marker).is_empty(),
            "the sleep descendant outlived the process group signal"
        );
    }

    #[test]
    fn start_logs_identify_the_subsystem_stage_and_redacted_command() {
        let buffer = LogBuffer::default();
        let cancellation = Cancellation::new();
        cancellation.cancel();
        let request = CommandRequest::new(
            "echo",
            ExecutionContext::new("storage").with_stage("prepare-storage"),
        )
        .arg_secret("super-secret-token")
        .with_timeout(Duration::from_secs(30))
        .with_cancellation(cancellation);

        capture_logs(&buffer, || {
            ProcessExecutor.run(&request);
        });

        let logs = buffer.contents();
        assert!(logs.contains("executing command"), "{logs}");
        assert!(logs.contains("subsystem=\"storage\""), "{logs}");
        assert!(logs.contains("stage=\"prepare-storage\""), "{logs}");
        assert!(logs.contains("timeout_ms=30000"), "{logs}");
        assert!(logs.contains("[REDACTED]"), "{logs}");
        assert!(!logs.contains("super-secret-token"), "{logs}");
    }

    #[test]
    fn completion_logs_carry_exit_status_duration_and_category() {
        let buffer = LogBuffer::default();
        let request = CommandRequest::new(
            "echo",
            ExecutionContext::new("storage").with_stage("prepare-storage"),
        )
        .arg_value("hello");

        capture_logs(&buffer, || {
            ProcessExecutor.run(&request);
        });

        let logs = buffer.contents();
        assert!(logs.contains("command completed"), "{logs}");
        assert!(logs.contains("subsystem=\"storage\""), "{logs}");
        assert!(logs.contains("stage=\"prepare-storage\""), "{logs}");
        assert!(logs.contains("category=\"exit-success\""), "{logs}");
        assert!(logs.contains("exit_code=0"), "{logs}");
        assert!(logs.contains("duration_ms="), "{logs}");
    }

    #[test]
    fn launch_failure_logs_carry_the_category_and_cause() {
        let buffer = LogBuffer::default();
        let request = CommandRequest::new(
            "ein-definitely-missing-executable",
            ExecutionContext::new("storage").with_stage("prepare-storage"),
        );

        capture_logs(&buffer, || {
            ProcessExecutor.run(&request);
        });

        let logs = buffer.contents();
        assert!(logs.contains("command failed to launch"), "{logs}");
        assert!(logs.contains("category=\"launch-not-found\""), "{logs}");
        assert!(logs.contains("executable not found"), "{logs}");
        assert!(logs.contains("duration_ms="), "{logs}");
    }
}

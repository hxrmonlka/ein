use std::io::{ErrorKind, Read};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::exec::executor::Executor;
use crate::exec::request::{Cancellation, CommandRequest};
use crate::exec::result::{ExecutionOutcome, ExecutionReport, LaunchFailure, ProcessExit};

const POLL_QUANTUM: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProcessExecutor;

enum Wait {
    Exited(ExitStatus),
    TimedOut,
    Cancelled,
    Supervision(String),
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

fn terminate(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn wait(child: &mut Child, deadline: Option<Instant>, cancellation: Option<&Cancellation>) -> Wait {
    if deadline.is_none() && cancellation.is_none() {
        return match child.wait() {
            Ok(status) => Wait::Exited(status),
            Err(error) => Wait::Supervision(error.to_string()),
        };
    }
    loop {
        if cancellation.is_some_and(Cancellation::is_cancelled) {
            if let Ok(Some(status)) = child.try_wait() {
                return Wait::Exited(status);
            }
            terminate(child);
            return Wait::Cancelled;
        }
        match child.try_wait() {
            Ok(Some(status)) => return Wait::Exited(status),
            Ok(None) => {}
            Err(error) => return Wait::Supervision(error.to_string()),
        }
        if let Some(deadline) = deadline {
            if Instant::now() >= deadline {
                if let Ok(Some(status)) = child.try_wait() {
                    return Wait::Exited(status);
                }
                terminate(child);
                return Wait::TimedOut;
            }
        }
        thread::sleep(POLL_QUANTUM);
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

impl Executor for ProcessExecutor {
    fn run(&self, request: &CommandRequest) -> ExecutionReport {
        let start = Instant::now();
        if request
            .cancellation()
            .is_some_and(Cancellation::is_cancelled)
        {
            return ExecutionReport::new(
                request.summary(),
                *request.context(),
                ExecutionOutcome::Cancelled,
                Vec::new(),
                Vec::new(),
                start.elapsed(),
            );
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

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                return ExecutionReport::new(
                    request.summary(),
                    *request.context(),
                    ExecutionOutcome::LaunchFailed(launch_failure_of(&error)),
                    Vec::new(),
                    Vec::new(),
                    start.elapsed(),
                );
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

        let outcome = match waited {
            Wait::Exited(status) => ExecutionOutcome::Completed(exit_of(status)),
            Wait::TimedOut => ExecutionOutcome::TimedOut,
            Wait::Cancelled => ExecutionOutcome::Cancelled,
            Wait::Supervision(message) => ExecutionOutcome::LaunchFailed(LaunchFailure::Other {
                message: format!("failed to supervise process: {message}"),
            }),
        };
        ExecutionReport::new(
            request.summary(),
            *request.context(),
            outcome,
            stdout,
            stderr,
            duration,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::request::ExecutionContext;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    const fn test_context() -> ExecutionContext {
        ExecutionContext::new("test").with_stage("process")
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
}

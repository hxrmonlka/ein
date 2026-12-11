mod common;

use common::ein;

fn stdout_of(output: &std::process::Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr_of(output: &std::process::Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[test]
fn help_exits_successfully_and_shows_usage() {
    let output = ein().arg("--help").output().unwrap();
    assert!(output.status.success());
    let stdout = stdout_of(&output);
    assert!(stdout.contains("Usage:"));
    assert!(stdout.contains("version"));
}

#[test]
fn version_command_prints_the_package_version() {
    let output = ein().arg("version").env_remove("EIN_LOG").output().unwrap();
    assert!(output.status.success());
    let expected = format!("ein {}", env!("CARGO_PKG_VERSION"));
    assert_eq!(stdout_of(&output).trim(), expected);
}

#[test]
fn version_flag_prints_the_package_version() {
    let output = ein().arg("--version").output().unwrap();
    assert!(output.status.success());
    let expected = format!("ein {}", env!("CARGO_PKG_VERSION"));
    assert_eq!(stdout_of(&output).trim(), expected);
}

#[test]
fn no_arguments_prints_help_and_exits_with_usage_code() {
    let output = ein().output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_of(&output).contains("Usage:"));
}

#[test]
fn unknown_subcommand_fails_with_usage_code() {
    let output = ein().arg("bogus").output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_of(&output).contains("error:"));
}

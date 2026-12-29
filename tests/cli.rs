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

#[test]
fn environment_without_a_subcommand_prints_help_and_fails_with_usage_code() {
    let output = ein().arg("environment").output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_of(&output).contains("Usage:"));
    assert!(stderr_of(&output).contains("inspect"));
    assert!(stderr_of(&output).contains("doctor"));
}

#[test]
fn environment_help_lists_inspect_and_doctor() {
    let output = ein().arg("environment").arg("--help").output().unwrap();
    assert!(output.status.success());
    let stdout = stdout_of(&output);
    assert!(stdout.contains("inspect"));
    assert!(stdout.contains("doctor"));
}

#[test]
fn environment_inspect_reports_facts_classification_and_inventory() {
    let output = ein()
        .arg("environment")
        .arg("inspect")
        .env_remove("EIN_LOG")
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0));
    let stdout = stdout_of(&output);
    assert!(stdout.contains("environment facts:"), "{stdout}");
    assert!(
        stdout.contains("environment classification (inferred):"),
        "{stdout}"
    );
    assert!(
        stdout.contains("classification evidence (detected signals):"),
        "{stdout}"
    );
    assert!(
        stdout.contains("storage inventory (read-only):"),
        "{stdout}"
    );
}

#[test]
fn environment_doctor_prints_a_readiness_summary() {
    let output = ein()
        .arg("environment")
        .arg("doctor")
        .env_remove("EIN_LOG")
        .output()
        .unwrap();

    // The verdict depends on the host: ein never guesses it, so the
    // smoke test only requires a rendered report and a consistent exit
    // code for whatever the doctor found.
    let stdout = stdout_of(&output);
    assert!(stdout.contains("environment readiness:"), "{stdout}");
    assert!(stdout.contains("summary:"), "{stdout}");
    assert!(stdout.contains("classification"), "{stdout}");
    let expected = if stdout.contains("summary: ready") {
        0
    } else {
        1
    };
    assert_eq!(output.status.code(), Some(expected), "{stdout}");
}

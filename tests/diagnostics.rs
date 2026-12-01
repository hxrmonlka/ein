mod common;

use common::ein;

#[test]
fn invalid_ein_log_fails_diagnostic_initialization() {
    let output = ein()
        .env_clear()
        .env("EIN_LOG", "###")
        .arg("version")
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));

    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("invalid log filter"));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "");
}

#[test]
fn valid_ein_log_reaches_the_command() {
    let output = ein()
        .env_clear()
        .env("EIN_LOG", "info")
        .arg("version")
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        format!("ein {}", env!("CARGO_PKG_VERSION"))
    );
}

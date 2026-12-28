//! Process-level CLI smoke tests (`SPEC-FILES-001` FR-FILES-001).

use std::process::Command;

#[test]
fn cli_help_version_and_errors() {
    let binary = env!("CARGO_BIN_EXE_foxycat-files");
    let help = Command::new(binary).arg("--help").output().unwrap();
    assert!(help.status.success());
    let text = String::from_utf8_lossy(&help.stdout);
    assert!(text.contains("foxycat-files") && text.contains("<directory>"));
    let version = Command::new(binary).arg("--version").output().unwrap();
    assert!(version.status.success());
    assert!(String::from_utf8_lossy(&version.stdout).contains(env!("CARGO_PKG_VERSION")));
    let invalid = Command::new(binary).args(["a", "b"]).output().unwrap();
    assert_eq!(invalid.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("usage: foxycat-files"));
}

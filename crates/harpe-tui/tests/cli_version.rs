//! `harpe --version` reports the workspace version without a daemon or TUI.

use std::process::Command;

fn version(flag: &str) -> (String, String, bool) {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .arg(flag)
        .output()
        .expect("no se pudo ejecutar harpe");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.success(),
    )
}

#[test]
fn version_flags_print_the_workspace_version() {
    let expected = format!("harpe {}", env!("CARGO_PKG_VERSION"));
    for flag in ["--version", "-V"] {
        let (stdout, stderr, ok) = version(flag);
        assert!(ok, "{flag} terminó con error: {stderr}");
        assert_eq!(stdout.trim(), expected, "{flag}");
        assert!(stderr.is_empty(), "{flag}: {stderr}");
    }
}

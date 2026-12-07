//! `harpe compat` end to end: a real daemon, a missing daemon and saved files.
//!
//! The command is read-only; every assertion that touches a file compares its
//! bytes before and after.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harpe-compat-cli-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("temp");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn pipe_name() -> String {
    // Short on purpose: on Unix the pipe maps to `$TMPDIR/harpe-<name>.sock`
    // and `sun_path` is only 104 bytes on macOS.
    static NEXT_PIPE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let id = NEXT_PIPE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    #[cfg(windows)]
    {
        format!(r"\\.\pipe\harpe-c{}-{id}", std::process::id())
    }
    #[cfg(unix)]
    {
        format!("harpe-c{}-{id}", std::process::id())
    }
}

fn harpe() -> Command {
    Command::new(env!("CARGO_BIN_EXE_harpe"))
}

struct Daemon {
    pipe: String,
    child: Child,
}

impl Daemon {
    fn start(pipe: &str) -> Self {
        let child = harpe()
            .args(["server", "serve", "--pipe", pipe])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn daemon");
        let daemon = Self {
            pipe: pipe.to_owned(),
            child,
        };
        // `server list` retries the pipe for up to two seconds, which is also
        // the daemon's startup window.
        let output = harpe()
            .args(["server", "list", "--pipe", pipe])
            .output()
            .expect("daemon readiness");
        assert!(
            output.status.success(),
            "daemon did not answer: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        daemon
    }

    fn compat(&self, dir: &Path) -> Value {
        let output = harpe()
            .arg("compat")
            .arg("--pipe")
            .arg(&self.pipe)
            .arg("--dir")
            .arg(dir)
            .output()
            .expect("compat");
        assert!(
            output.status.success(),
            "compat failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).expect("compat JSON")
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = harpe()
            .args(["server", "shutdown", "--pipe", &self.pipe])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn compat_without_daemon(pipe: &str, dir: &Path) -> (std::process::ExitStatus, Value) {
    let output = harpe()
        .arg("compat")
        .arg("--pipe")
        .arg(pipe)
        .arg("--dir")
        .arg(dir)
        .output()
        .expect("compat");
    let value = serde_json::from_slice(&output.stdout).expect("compat JSON");
    (output.status, value)
}

#[test]
fn a_real_daemon_reports_version_and_protocol_without_touching_files() {
    let dir = TempDir::new("daemon");
    let daemon = Daemon::start(&pipe_name());
    let before: Vec<PathBuf> = fs::read_dir(&dir.path)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();

    let report = daemon.compat(&dir.path);

    assert_eq!(report["schema"], "harpe-compat/v1");
    assert_eq!(report["binary"], env!("CARGO_PKG_VERSION"));
    assert_eq!(report["protocol"], 1);
    assert_eq!(report["daemon"]["state"], "version");
    assert_eq!(report["daemon"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(report["daemon"]["protocol"], 1);
    assert_eq!(report["files"]["layout"], "missing");
    assert_eq!(report["files"]["ratios"], "missing");

    let after: Vec<PathBuf> = fs::read_dir(&dir.path)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(before, after, "compat must not write");
}

#[test]
fn no_daemon_is_none_and_exit_zero() {
    let dir = TempDir::new("none");
    let (status, report) = compat_without_daemon(&pipe_name(), &dir.path);
    assert!(status.success());
    assert_eq!(report["daemon"]["state"], "none");
    assert!(report["daemon"]["version"].is_null());
    assert!(report["daemon"]["protocol"].is_null());
}

#[test]
fn saved_v1_files_are_reported_as_v1() {
    let dir = TempDir::new("v1");
    fs::write(
        dir.path.join("mux-layout.json"),
        r#"{"schema":"harpe-mux-layout/v1","workspaces":[],"active":0}"#,
    )
    .expect("layout");
    fs::write(
        dir.path.join("mux-ratios.json"),
        r#"{"schema":"harpe-mux-ratios/v1","tabs":[]}"#,
    )
    .expect("ratios");

    let (status, report) = compat_without_daemon(&pipe_name(), &dir.path);
    assert!(status.success());
    assert_eq!(report["files"]["layout"], "v1");
    assert_eq!(report["files"]["ratios"], "v1");
}

#[test]
fn an_unknown_schema_is_reported_and_the_file_stays_identical() {
    let dir = TempDir::new("unknown");
    let layout = dir.path.join("mux-layout.json");
    let ratios = dir.path.join("mux-ratios.json");
    fs::write(
        &layout,
        r#"{"schema":"harpe-mux-layout/v2","workspaces":[]}"#,
    )
    .expect("layout");
    fs::write(&ratios, "{").expect("broken ratios");
    let before_layout = fs::read(&layout).unwrap();
    let before_ratios = fs::read(&ratios).unwrap();

    let (status, report) = compat_without_daemon(&pipe_name(), &dir.path);
    assert!(status.success());
    assert_eq!(report["files"]["layout"], "unknown");
    assert_eq!(report["files"]["ratios"], "invalid");
    assert_eq!(fs::read(&layout).unwrap(), before_layout);
    assert_eq!(fs::read(&ratios).unwrap(), before_ratios);
}

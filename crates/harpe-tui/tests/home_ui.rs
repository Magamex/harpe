//! Real browser checks for `/home`: Edge/Chrome through `harpe browser check`.
//! The page is served by a real `serve` child, with an optional daemon.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// One Edge at a time: the browser checks are heavy under verify-all.
static SERIAL: Mutex<()> = Mutex::new(());

const BOTS: &str = r#"{"schema":"harpe-bots/v1","bots":[{"id":"a","name":"A","role":"tester","command":"cmd.exe"}]}"#;

struct Sandbox {
    root: PathBuf,
    daemon: Option<Child>,
    serve: Option<Child>,
    pipe: String,
    port: u16,
}

impl Sandbox {
    fn start(label: &str, with_daemon: bool, extra: &[&str]) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "harpe-home-ui-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(root.join(".harpe")).expect("temp");
        fs::write(root.join(".harpe/bots.json"), BOTS).expect("bots.json");
        static NEXT_PIPE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let id = NEXT_PIPE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let pipe = format!(r"\\.\pipe\harpe-hu{}-{id}", std::process::id());
        let daemon = with_daemon.then(|| {
            harpe()
                .args(["server", "serve", "--pipe", &pipe])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("daemon")
        });
        if with_daemon {
            wait_for_pipe(&pipe);
        }
        let dir = root.join(".harpe");
        let mut args = vec![
            "serve".to_owned(),
            "--pipe".to_owned(),
            pipe.clone(),
            "--dir".to_owned(),
            dir.display().to_string(),
            "--token".to_owned(),
            "test-token".to_owned(),
            "--port".to_owned(),
            "0".to_owned(),
        ];
        args.extend(extra.iter().map(|value| (*value).to_owned()));
        let mut serve = harpe()
            .current_dir(&root)
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("serve");
        let stdout = serve.stdout.take().expect("stdout");
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(stdout).read_line(&mut line);
            let _ = sender.send(line);
        });
        let line = receiver
            .recv_timeout(Duration::from_secs(15))
            .expect("printed URL");
        let port = line
            .trim()
            .split("127.0.0.1:")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .and_then(|port| port.parse().ok())
            .unwrap_or_else(|| panic!("unexpected URL: {line:?}"));
        Self {
            root,
            daemon,
            serve: Some(serve),
            pipe,
            port,
        }
    }

    fn home(&self) -> String {
        format!("http://127.0.0.1:{}/home?t=test-token", self.port)
    }

    fn check(&self, extra: &[&str]) -> Output {
        let dir = self.root.join(".harpe");
        let url = self.home();
        let mut args = vec![
            "browser",
            "check",
            "--url",
            url.as_str(),
            "--dir",
            dir.to_str().expect("dir"),
            "--timeout",
            "25",
            "--json",
        ];
        args.extend_from_slice(extra);
        let mut command = harpe();
        command.args(&args);
        command.output().expect("harpe")
    }

    fn open_session(&self) {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime
            .block_on(harpe_server::client::new(
                &self.pipe,
                &shell(),
                None,
                None,
                Some(&self.root),
            ))
            .expect("new session");
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if let Some(mut child) = self.serve.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn harpe() -> Command {
    Command::new(env!("CARGO_BIN_EXE_harpe"))
}

/// Same rule as `serve_ws.rs`: a shell that exists on the host.
fn shell() -> Vec<String> {
    #[cfg(windows)]
    {
        vec![
            "cmd.exe".to_owned(),
            "/k".to_owned(),
            "echo HOME_OK".to_owned(),
        ]
    }
    #[cfg(not(windows))]
    {
        vec!["/bin/sh".to_owned()]
    }
}

fn wait_for_pipe(pipe: &str) {
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if runtime
            .block_on(harpe_server::client::Client::open_retry(pipe, 1))
            .is_ok()
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("daemon pipe did not appear");
}

fn skip_without_browser() -> bool {
    if harpe_tui::browser::find_browser().is_ok() {
        return false;
    }
    eprintln!("sin navegador: test de home omitido");
    true
}

fn assert_ok(output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "browser check falló: {stderr}\n{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn home_loads_with_tree_and_sessions_without_a_daemon() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("empty", false, &[]);
    let output = sandbox.check(&[
        "--wait-text",
        "sin sesiones",
        "--expect-selector",
        "#tree",
        "--expect-selector",
        "#sessions",
        "--expect-selector",
        "#bots-list li",
        "--expect-text",
        "sin sesiones",
    ]);
    assert_ok(&output);
}

#[test]
fn home_without_flags_is_read_only_and_bots_are_disabled() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("readonly", true, &[]);
    sandbox.open_session();
    let output = sandbox.check(&[
        "--wait-text",
        "sólo lectura",
        "--wait-selector",
        "#bots-list li",
        "--wait-selector",
        "#term textarea",
        "--expect-text",
        "iniciar requiere --allow-start",
        "--expect-selector",
        "#bots-list button[disabled]",
        "--expect-selector",
        "#term textarea[readonly]",
    ]);
    assert_ok(&output);
}

#[test]
fn home_session_tabs_and_controls_follow_the_start_flag() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    // With the flag: one tab for the live session and both controls enabled.
    let sandbox = Sandbox::start("tabs", true, &["--allow-start"]);
    sandbox.open_session();
    let output = sandbox.check(&[
        "--wait-selector",
        "#session-tabs .tab",
        "--expect-selector",
        "#new-session:not([disabled])",
        "--expect-selector",
        "#close-session:not([disabled])",
    ]);
    assert_ok(&output);

    // Without it: the same tab strip, both session controls disabled.
    let sandbox = Sandbox::start("tabs-off", true, &[]);
    sandbox.open_session();
    let output = sandbox.check(&[
        "--wait-selector",
        "#session-tabs .tab",
        "--expect-selector",
        "#new-session[disabled]",
        "--expect-selector",
        "#close-session[disabled]",
    ]);
    assert_ok(&output);
}

#[test]
fn home_with_flags_attaches_the_terminal_and_enables_start() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("live", true, &["--allow-input", "--allow-start"]);
    sandbox.open_session();
    let output = sandbox.check(&[
        "--wait-text",
        "escritura habilitada",
        "--expect-text",
        "conectado",
        "--expect-selector",
        ".xterm",
        "--expect-selector",
        "#term textarea:not([readonly])",
        "--expect-selector",
        "#bots-list button:not([disabled])",
    ]);
    assert_ok(&output);
}

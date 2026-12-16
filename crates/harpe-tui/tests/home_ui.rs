//! Real browser checks for `/home`: Edge/Chrome through `harpe browser check`.
//! The page is served by a real `serve` child, with an optional daemon.

mod support;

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
        Self::start_env(label, with_daemon, extra, &[])
    }

    /// Same sandbox with extra environment for the `serve` child (the `gh`
    /// stub goes first in `PATH`, per test).
    fn start_env(label: &str, with_daemon: bool, extra: &[&str], env: &[(&str, &str)]) -> Self {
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
        let mut command = harpe();
        command.current_dir(&root).args(&args);
        for (name, value) in env {
            command.env(name, value);
        }
        let mut serve = command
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
        let first = self.check_once(extra);
        // Edge, the daemon and the state poll share the machine with the rest
        // of the suite; a page that is slow to paint must not fail the test on
        // its own. A real regression fails both passes, so one retry is safe.
        if evidence_ok(&first) {
            return first;
        }
        self.check_once(extra)
    }

    fn check_once(&self, extra: &[&str]) -> Output {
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
            // Edge can take a while under the full suite, and the inbox row
            // needs a poll with routing: 45 s ran out on the Windows runner.
            "60",
            "--json",
        ];
        args.extend_from_slice(extra);
        let mut command = harpe();
        command.args(&args);
        command.output().expect("harpe")
    }

    /// Runs a check and, after `after`, acknowledges the review under the page:
    /// how the title goes from one pending row to none.
    fn check_while_acking(&mut self, after: Duration, extra: &[&str], candidate: &str) -> Output {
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
            "60",
            "--json",
        ];
        args.extend_from_slice(extra);
        let child = harpe()
            .args(&args)
            .stdout(Stdio::piped())
            .spawn()
            .expect("harpe");
        std::thread::sleep(after);
        let (status, value) = self.post_ack(&serde_json::json!({
            "session": self.session_id(),
            "candidate": candidate,
        }));
        assert_eq!(status, 200, "{value}");
        child.wait_with_output().expect("harpe")
    }

    /// Runs a check and, after `after`, stops the daemon under the page: how a
    /// poll that fails for good leaves the last inbox and title alone.
    fn check_while_the_daemon_dies(&mut self, after: Duration, extra: &[&str]) -> Output {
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
            "60",
            "--json",
        ];
        args.extend_from_slice(extra);
        let child = harpe()
            .args(&args)
            .stdout(Stdio::piped())
            .spawn()
            .expect("harpe");
        std::thread::sleep(after);
        self.stop_daemon();
        child.wait_with_output().expect("harpe")
    }

    /// Stops the daemon under a running page: the poll keeps the last inbox.
    fn stop_daemon(&mut self) {
        if let Some(mut daemon) = self.daemon.take() {
            let _ = daemon.kill();
            let _ = daemon.wait();
        }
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

    /// A session created straight on the daemon with its own cwd: the CLI path,
    /// no title.
    fn open_session_at(&self, cwd: &std::path::Path) {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime
            .block_on(harpe_server::client::new(
                &self.pipe,
                &shell(),
                None,
                None,
                Some(cwd),
            ))
            .expect("new session");
    }

    /// A session created with an explicit command, for a program that reports
    /// its own status.
    fn open_command(&self, command: &[String]) {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime
            .block_on(harpe_server::client::new(
                &self.pipe,
                command,
                None,
                None,
                Some(&self.root),
            ))
            .expect("new session");
    }

    fn git(&self, args: &[&str]) {
        let output = Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// A repo with an uncommitted change and `.harpe` ignored, so the review
    /// candidate is stable while the state keeps polling.
    fn prepare_ack_repo(&self) {
        fs::write(self.root.join(".gitignore"), ".harpe/\n").expect("gitignore");
        fs::write(self.root.join("README.md"), "semilla\n").expect("seed");
        self.git(&["init", "-q"]);
        self.git(&["add", "-A"]);
        self.git(&[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@e",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "seed",
        ]);
        fs::write(self.root.join("README.md"), "semilla\ncambio\n").expect("change");
    }

    fn http(&self, path: &str) -> serde_json::Value {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer test-token\r\nConnection: close\r\n\r\n",
            self.port
        );
        stream.write_all(request.as_bytes()).expect("write");
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).expect("read");
        let split = raw
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .map(|index| index + 4)
            .unwrap_or(raw.len());
        serde_json::from_slice(&raw[split..]).expect("JSON")
    }

    /// The same POST the page makes, so the test can drive the endpoint without
    /// a pointer.
    fn post_ack(&self, body: &serde_json::Value) -> (u16, serde_json::Value) {
        self.post_review("/api/review/ack", body)
    }

    fn post_freeze(&self, body: &serde_json::Value) -> (u16, serde_json::Value) {
        self.post_review("/api/review/freeze", body)
    }

    fn post_session(&self, body: &serde_json::Value) -> (u16, serde_json::Value) {
        self.post_review("/api/sessions", body)
    }

    fn post_review(&self, path: &str, body: &serde_json::Value) -> (u16, serde_json::Value) {
        use std::io::{Read, Write};
        let body = body.to_string();
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://127.0.0.1:{}\r\nAuthorization: Bearer test-token\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            self.port,
            self.port,
            body.len(),
            body
        );
        stream.write_all(request.as_bytes()).expect("write");
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).expect("read");
        let split = raw
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .map(|index| index + 4)
            .unwrap_or(raw.len());
        let head = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
        let status = head
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or(0);
        (
            status,
            serde_json::from_slice(&raw[split..]).unwrap_or(serde_json::json!({})),
        )
    }

    fn session_id(&self) -> String {
        self.http("/api/state")["loose"][0]["id"]
            .as_str()
            .expect("session id")
            .to_owned()
    }

    fn candidate(&self) -> String {
        let state = self.http("/api/state");
        state["loose"][0]["flow"]["candidate"]
            .as_str()
            .expect("candidate")
            .to_owned()
    }

    /// `harpe review freeze --approve` from the repository root, the human step
    /// that precedes any ack.
    fn write_task(&self, id: &str, title: &str, date: &str, pending: &[&str]) {
        let tasks = self.root.join(".harpe").join("tasks");
        fs::create_dir_all(&tasks).expect("tasks");
        let pending = if pending.is_empty() {
            "- (sin pendiente)".to_owned()
        } else {
            pending
                .iter()
                .map(|line| format!("- {line}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let text = format!(
            "# {title}\n\n- fecha: {date}\n- tamaño: grande\n- riesgo: alto\n- comprensión: clara\n- retomable: no\n\n## Especificación\n\nspec\n\n## Avance\n\n- avancé\n\n## Pendiente\n\n{pending}\n"
        );
        fs::write(tasks.join(format!("{id}.md")), text).expect("task");
    }

    fn freeze(&self) {
        let output = harpe()
            .args([
                "review",
                "freeze",
                "--repo",
                self.root.to_str().expect("utf8"),
                "--approve",
            ])
            .current_dir(&self.root)
            .output()
            .expect("freeze");
        assert!(
            output.status.success(),
            "freeze: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn write_receipt(&self, candidate: &str) {
        let receipts = self.root.join(".harpe").join("receipts");
        fs::create_dir_all(&receipts).expect("receipts");
        // The store contract: `<date>-<candidate12>-<rest>`.
        let id = format!("2026-12-08-{}-11111111", &candidate[..12]);
        fs::write(
            receipts.join(format!("{id}.json")),
            serde_json::to_string(&serde_json::json!({
                "id": id,
                "date": "2026-12-08",
                "candidate": candidate,
                "verdict": "ok",
                "passed": 1,
                "failed": 0,
                "checks": [],
            }))
            .expect("receipt"),
        )
        .expect("write");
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

/// One live session in the mux sidecar, with its cwd inside the sandbox: the
/// `--dir` parent is a creatable project.
fn write_sidecar(sandbox: &Sandbox, title: &str) {
    let text = serde_json::json!({
        "schema": "harpe-mux-last/v1",
        "sessions": [{
            "id": "guardada-web",
            "title": title,
            "cwd": sandbox.root.display().to_string(),
            "command": shell(),
            "saved_at": 11,
        }],
    });
    fs::write(
        sandbox.root.join(".harpe/mux-last.json"),
        serde_json::to_string(&text).expect("JSON"),
    )
    .expect("sidecar");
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

/// Evidence `ok` flag, or false when the run failed to produce JSON.
fn evidence_ok(output: &Output) -> bool {
    let text = String::from_utf8_lossy(&output.stdout);
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(_) => return false,
    };
    value["ok"] == serde_json::Value::Bool(true)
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
    // AC-6: a saved session is listed, but reopening needs `--allow-start`.
    write_sidecar(&sandbox, "guardada read-only");
    let output = sandbox.check(&[
        "--wait-text",
        "sólo lectura",
        "--wait-selector",
        "#bots-list li",
        "--wait-selector",
        "#term textarea",
        "--wait-selector",
        "#reopen li button",
        "--expect-text",
        "iniciar requiere --allow-start",
        "--expect-selector",
        "#bots-list button[disabled]",
        "--expect-selector",
        "#reopen li button[disabled]",
        "--expect-selector",
        "#term textarea[readonly]",
    ]);
    assert_ok(&output);
}

/// AC-6: the page lists the sessions saved in the sidecar with title, cwd and
/// command, and reopening one opens its new tab. The 390 px pass keeps the row
/// inside the left column.
#[test]
fn home_lists_and_reopens_a_saved_session() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("reopen", true, &["--allow-start"]);
    write_sidecar(&sandbox, "guardada web");

    // What the list and its tooltip show is the sidecar: title, cwd, command.
    let value = sandbox.http("/api/reopen");
    let entries = value["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 1, "{value}");
    assert_eq!(entries[0]["title"], "guardada web");
    assert_eq!(entries[0]["cwd"], sandbox.root.display().to_string());
    assert_eq!(entries[0]["command"], serde_json::json!(shell()));
    assert_eq!(entries[0]["reopenable"], true, "{value}");

    // The tooltip carries the saved cwd and the exact command of this host:
    // `cmd.exe /k …` on Windows, `/bin/sh` on Unix.
    let command = shell().join(" ");
    let command_selector = format!("#reopen li button[title*='{command}']");
    let output = sandbox.check(&[
        "--wait-selector",
        "#reopen li button",
        "--expect-text",
        "guardada web",
        "--expect-selector",
        "#reopen li button[title*='harpe-home-ui']",
        "--expect-selector",
        command_selector.as_str(),
        "--click",
        "#reopen li button",
        "--wait-selector",
        "#tabs-list .tab",
        "--expect-selector",
        "#term textarea",
        "--expect-text",
        "guardada web",
    ]);
    assert_ok(&output);

    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--expect-visible",
        "#reopen li button",
    ]);
    assert_ok(&output);

    // A saved cwd that is gone stays listed, disabled and with its reason.
    let gone = serde_json::json!({
        "schema": "harpe-mux-last/v1",
        "sessions": [{
            "id": "perdida",
            "title": "perdida",
            "cwd": sandbox.root.join("gone").display().to_string(),
            "command": shell(),
            "saved_at": 12,
        }],
    });
    fs::write(sandbox.root.join(".harpe/mux-last.json"), gone.to_string()).expect("sidecar");
    let output = sandbox.check(&[
        "--expect-text",
        "perdida",
        "--expect-selector",
        "#reopen li button[disabled]",
        "--expect-selector",
        "#reopen li button[title*='cwd no existe']",
    ]);
    assert_ok(&output);
}

#[test]
fn home_inbox_shows_a_row_with_age_and_the_ack_copy() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("inbox", true, &[]);
    sandbox.prepare_ack_repo();
    sandbox.open_session();
    let candidate = sandbox.candidate();
    sandbox.write_receipt(&candidate);

    let output = sandbox.check(&[
        "--wait-text",
        "bandeja (1)",
        "--expect-text",
        "acuse",
        "--expect-text",
        "sin edad",
        "--expect-selector",
        ".inbox-go",
        "--expect-selector",
        ".inbox-copy",
        "--expect-selector",
        "#tabs button[data-tab=inbox]",
    ]);
    if output.status.success() {
        return;
    }
    // The row says `sin edad` only on the first sighting; once the 5 s poll
    // ran, it already says `hace N`. Both are right: the age is one of the two
    // forms, never a missing one.
    let later = sandbox.check(&[
        "--wait-text",
        "bandeja (1)",
        "--expect-text",
        "acuse",
        "--expect-text",
        "hace ",
        "--expect-selector",
        ".inbox-go",
        "--expect-selector",
        ".inbox-copy",
        "--expect-selector",
        "#tabs button[data-tab=inbox]",
    ]);
    assert_ok(&later);
}

#[test]
fn home_inbox_without_pendings_says_so() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("inbox-empty", true, &[]);
    sandbox.open_session();
    let output = sandbox.check(&[
        "--wait-text",
        "bandeja (0)",
        "--expect-text",
        "sin pendientes",
        "--expect-selector",
        "#tabs button[data-tab=inbox]",
    ]);
    assert_ok(&output);
}

/// The `bandeja` tab is the same right-column section, not a second list. At
/// 390 px `browser check` cannot click, so this fixes the structure the tab and
/// the `ir` jump rely on: the tab exists and the only list, with its copy
/// button, stays inside `#right`.
#[test]
fn home_bandeja_tab_reuses_the_right_column_list_at_390() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("inbox-mobile", true, &[]);
    sandbox.prepare_ack_repo();
    sandbox.open_session();
    let candidate = sandbox.candidate();
    sandbox.write_receipt(&candidate);

    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        // The right pane is hidden until the tab is chosen, so the row is
        // awaited by selector: `innerText` would not see it.
        "--wait-selector",
        "#inbox .inbox-go",
        "--expect-selector",
        "#tabs button[data-tab=inbox]",
        "--expect-selector",
        "#right #inbox-block li .inbox-go",
        "--expect-selector",
        "#right #inbox-block li .inbox-copy",
    ]);
    assert_ok(&output);
}

/// The ack button only exists once the candidate is frozen, and it follows the
/// same `--allow-write` gate as the freeze one.
#[test]
fn home_ack_button_follows_the_write_flag() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    for (label, extra, selector) in [
        (
            "ack-on",
            &["--allow-write"][..],
            ".inbox-ack:not([disabled])",
        ),
        ("ack-off", &[][..], ".inbox-ack[disabled]"),
    ] {
        let sandbox = Sandbox::start(label, true, extra);
        sandbox.prepare_ack_repo();
        sandbox.open_session();
        let candidate = sandbox.candidate();
        sandbox.write_receipt(&candidate);
        sandbox.freeze();
        let output = sandbox.check(&["--wait-text", "bandeja (1)", "--expect-selector", selector]);
        assert_ok(&output);
    }
}

/// Once the ack exists, the next load of the page no longer lists the row.
#[test]
fn home_bandeja_drops_the_row_after_an_ack() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("ack-done", true, &["--allow-write"]);
    sandbox.prepare_ack_repo();
    sandbox.open_session();
    let candidate = sandbox.candidate();
    sandbox.write_receipt(&candidate);
    sandbox.freeze();
    let (status, value) = sandbox.post_ack(&serde_json::json!({
        "session": sandbox.session_id(),
        "candidate": candidate,
    }));
    assert_eq!(status, 200, "{value}");

    let output = sandbox.check(&[
        "--wait-text",
        "bandeja (0)",
        "--expect-text",
        "sin pendientes",
    ]);
    assert_ok(&output);
}

/// A stale candidate on the ack is a 409: nothing is written and the row stays.
#[test]
fn home_bandeja_keeps_the_row_when_the_candidate_changed() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("ack-stale", true, &["--allow-write"]);
    sandbox.prepare_ack_repo();
    sandbox.open_session();
    let candidate = sandbox.candidate();
    sandbox.write_receipt(&candidate);
    sandbox.freeze();
    let stale = "e".repeat(64);
    let (status, value) = sandbox.post_ack(&serde_json::json!({
        "session": sandbox.session_id(),
        "candidate": stale,
    }));
    assert_eq!(status, 409, "{value}");
    assert_eq!(
        value["detail"],
        "el candidato cambió: congelá y revisá de nuevo"
    );

    let output = sandbox.check(&[
        "--wait-text",
        "bandeja (1)",
        "--expect-text",
        "acuse",
        "--expect-selector",
        ".inbox-ack:not([disabled])",
    ]);
    assert_ok(&output);
}

/// Without a freeze the row offers `congelar`; once it exists, `acusar`.
#[test]
fn home_freeze_button_follows_the_frozen_state() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("freeze", true, &["--allow-write"]);
    sandbox.prepare_ack_repo();
    sandbox.open_session();
    let candidate = sandbox.candidate();
    sandbox.write_receipt(&candidate);

    let output = sandbox.check(&[
        "--wait-text",
        "bandeja (1)",
        "--expect-text",
        "congelar",
        "--expect-selector",
        ".inbox-freeze:not([disabled])",
    ]);
    assert_ok(&output);

    let (status, value) = sandbox.post_freeze(&serde_json::json!({
        "session": sandbox.session_id(),
    }));
    assert_eq!(status, 200, "{value}");

    let output = sandbox.check(&[
        "--wait-text",
        "bandeja (1)",
        "--expect-text",
        "acusar",
        "--expect-selector",
        ".inbox-ack:not([disabled])",
    ]);
    assert_ok(&output);
}

/// Without `--allow-write` the freeze button is disabled, like the ack one.
#[test]
fn home_freeze_button_is_disabled_without_the_flag() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("freeze-off", true, &[]);
    sandbox.prepare_ack_repo();
    sandbox.open_session();
    let candidate = sandbox.candidate();
    sandbox.write_receipt(&candidate);

    let output = sandbox.check(&[
        "--wait-text",
        "bandeja (1)",
        "--expect-selector",
        ".inbox-freeze[disabled]",
        "--expect-selector",
        ".inbox-freeze[title*=allow-write]",
    ]);
    assert_ok(&output);
}

/// A stale freeze candidate is a 409: nothing is written and the row still
/// freezes. The repository keeps its one change (README.md), so the candidate
/// stays the same after the 5 s review cache and the row cannot turn stale.
#[test]
fn home_bandeja_keeps_the_row_when_the_freeze_candidate_changed() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("freeze-stale", true, &["--allow-write"]);
    sandbox.prepare_ack_repo();
    sandbox.open_session();
    let candidate = sandbox.candidate();
    sandbox.write_receipt(&candidate);
    let stale = "e".repeat(64);
    let (status, value) = sandbox.post_freeze(&serde_json::json!({
        "session": sandbox.session_id(),
        "candidate": stale,
    }));
    assert_eq!(status, 409, "{value}");
    assert_eq!(
        value["detail"],
        "el candidato cambió: recargá y congelá de nuevo"
    );

    // The fixture itself must already have an `acuse` row: a broken setup fails
    // here in milliseconds instead of timing out the two 60 s browser checks.
    let state = sandbox.http("/api/state");
    let has_acuse = state["inbox"].as_array().is_some_and(|inbox| {
        inbox.iter().any(|item| {
            item["reasons"]
                .as_array()
                .is_some_and(|reasons| reasons.iter().any(|reason| reason == "acuse"))
        })
    });
    assert!(
        has_acuse,
        "el fixture debe dejar una fila con acuse: {state}"
    );

    let output = sandbox.check(&[
        // The row needs the poll; waiting for it explicitly keeps the retry
        // from starting over.
        "--wait-selector",
        "#inbox li",
        "--wait-text",
        "bandeja (1)",
        "--expect-text",
        "congelar",
        "--expect-selector",
        ".inbox-freeze:not([disabled])",
    ]);
    assert_ok(&output);
}

/// With several projects the menu offers a shell in each, and a session created
/// in one shows its project.
#[test]
fn home_menu_offers_a_shell_in_each_project() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let bucket = std::env::temp_dir().join(format!(
        "harpe-home-projects-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let a = bucket.join("a");
    let b = bucket.join("b");
    fs::create_dir_all(&a).expect("a");
    fs::create_dir_all(&b).expect("b");
    let a_arg = a.to_string_lossy().to_string();
    let b_arg = b.to_string_lossy().to_string();

    let sandbox = Sandbox::start(
        "projects",
        true,
        &[
            "--allow-start",
            "--project",
            a_arg.as_str(),
            "--project",
            b_arg.as_str(),
        ],
    );
    let projects = sandbox.http("/api/projects");
    let project = |name: &str| {
        projects["projects"]
            .as_array()
            .expect("projects")
            .iter()
            .find(|project| project["name"] == name)
            .and_then(|project| project["id"].as_str())
            .unwrap_or_else(|| panic!("project {name}"))
            .to_owned()
    };
    let b_id = project("b");

    let output = sandbox.check(&[
        "--wait-selector",
        "#new-shells button",
        "--expect-selector",
        "#new-shells button[aria-label=\"shell en a\"]",
        "--expect-selector",
        "#new-shells button[aria-label=\"shell en b\"]",
    ]);
    assert_ok(&output);

    let (status, value) = sandbox.post_session(&serde_json::json!({
        "kind": "shell",
        "project": b_id,
    }));
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["project"], b_id);
    assert_eq!(value["title"], "shell · b");
    let output = sandbox.check(&["--wait-text", "proyecto: b", "--expect-text", "shell · b"]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// A session created by the CLI in the project root is now attributed by its
/// `cwd`; one outside every project stays `sin proyecto` and shows the command
/// as its name.
#[test]
fn home_cli_sessions_are_attributed_by_their_cwd() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("cli-cwd", true, &[]);
    // In the project root: the `dir` project.
    sandbox.open_session();
    let outside = std::env::temp_dir().join(format!(
        "harpe-home-outside-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    fs::create_dir_all(&outside).expect("outside");
    sandbox.open_session_at(&outside);
    // With no title, the row falls back to the label derived from the command.
    let state = sandbox.http("/api/state");
    let label = state["loose"]
        .as_array()
        .expect("loose")
        .iter()
        .find(|session| session["project"].is_null())
        .and_then(|session| session["label"].as_str())
        .expect("outside label")
        .to_owned();

    let output = sandbox.check(&[
        "--wait-text",
        "proyecto: harpe-home-ui-",
        "--expect-text",
        "sin proyecto",
        "--expect-text",
        label.as_str(),
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&outside);
}

/// The tasks section counts open and closed tasks and jumps to the linked one.
#[test]
fn home_tasks_section_lists_counts_and_links() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("tasks", true, &[]);
    sandbox.write_task(
        "abierta",
        "Corregir el parser",
        "2026-12-06",
        &["uno", "dos", "tres"],
    );
    sandbox.write_task("cerrada", "Otra cosa", "2026-12-07", &[]);
    sandbox.open_session();

    let output = sandbox.check(&[
        "--wait-text",
        "1 abierta",
        // The link is derived from routing, which a busy build can omit for a
        // poll: wait for it instead of checking it once.
        "--wait-selector",
        "#tasks .task-go",
        "--expect-text",
        "1 cerrada",
        "--expect-text",
        "3 pendientes",
        "--expect-text",
        "hace",
        "--expect-selector",
        "#tasks-filter button[data-filter=cerradas]",
        "--expect-selector",
        "#tabs button[data-tab=tasks]",
    ]);
    assert_ok(&output);

    // At 390 px the fifth tab exists and the section is in the same document.
    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--wait-selector",
        "#tasks li",
        "--expect-selector",
        "#tabs button[data-tab=tasks]",
    ]);
    assert_ok(&output);
}

/// Without task files the section says how they are created, by CLI.
#[test]
fn home_tasks_empty_says_how_to_create_them() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("tasks-empty", true, &[]);
    let output = sandbox.check(&[
        "--wait-text",
        "sin tareas",
        "--expect-text",
        "se crean con",
        "--expect-selector",
        "#tasks-hint code",
    ]);
    assert_ok(&output);
}

/// Tasks are files: a daemon that is down does not empty the section.
#[test]
fn home_tasks_survive_without_a_daemon() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("tasks-down", false, &[]);
    sandbox.write_task("abierta", "Sigue viva", "2026-12-06", &["uno"]);
    let output = sandbox.check(&[
        "--wait-text",
        "daemon no responde",
        "--expect-text",
        "Sigue viva",
        "--expect-text",
        "1 abierta",
    ]);
    assert_ok(&output);
}

fn git_init(repo: &std::path::Path) {
    let run = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(repo)
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    fs::create_dir_all(repo).expect("repo");
    run(&["init", "-q", "-b", "trunk"]);
    fs::write(repo.join("uno.txt"), "uno\n").expect("file");
    run(&["add", "-A"]);
    run(&[
        "-c",
        "user.name=T",
        "-c",
        "user.email=t@e",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "-m",
        "seed",
    ]);
}

fn git_bucket(label: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!(
        "harpe-home-git-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    fs::create_dir_all(&path).expect("bucket");
    path
}

/// The tree shows branch and changes for a repo and nothing for a plain folder.
#[test]
fn home_tree_shows_the_git_line_per_project() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let bucket = git_bucket("dirty");
    let repo = bucket.join("repo");
    let plain = bucket.join("plain");
    git_init(&repo);
    fs::write(repo.join("uno.txt"), "uno\ndos\n").expect("change");
    fs::create_dir_all(&plain).expect("plain");
    let repo_arg = repo.to_string_lossy().to_string();
    let plain_arg = plain.to_string_lossy().to_string();

    let sandbox = Sandbox::start(
        "git",
        false,
        &["--project", &repo_arg, "--project", &plain_arg],
    );
    let projects = sandbox.http("/api/projects");
    let id_of = |name: &str| {
        projects["projects"]
            .as_array()
            .expect("projects")
            .iter()
            .find(|project| project["name"] == name)
            .and_then(|project| project["id"].as_str())
            .unwrap_or_else(|| panic!("project {name}"))
            .to_owned()
    };
    let repo_id = id_of("repo");
    let plain_id = id_of("plain");
    let repo_selector = format!("button[data-project=\"{repo_id}\"] .git");
    let plain_selector = format!("button[data-project=\"{plain_id}\"]:not(:has(.git))");
    let output = sandbox.check(&[
        "--wait-text",
        "trunk · 1 cambio",
        "--expect-selector",
        repo_selector.as_str(),
        "--expect-selector",
        plain_selector.as_str(),
    ]);
    assert_ok(&output);

    // The same line at 390 px (the check also proves there is no page error).
    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--wait-selector",
        "#tree .git",
        "--expect-text",
        "trunk · 1 cambio",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// A clean repository says `limpio`, not a count.
#[test]
fn home_tree_says_limpio_for_a_clean_repo() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let bucket = git_bucket("clean");
    let repo = bucket.join("repo");
    git_init(&repo);
    let repo_arg = repo.to_string_lossy().to_string();
    let sandbox = Sandbox::start("git-clean", false, &["--project", &repo_arg]);
    let output = sandbox.check(&[
        "--wait-text",
        "trunk · limpio",
        "--expect-selector",
        "#tree .git",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// `c` on a freshly loaded home opens the menu and focuses its first button,
/// even when the shell list is filled after the key and xterm has the focus.
#[test]
fn home_c_opens_the_menu_with_focus() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("keys-new", true, &["--allow-start"]);
    sandbox.open_session();
    for _ in 0..2 {
        let output = sandbox.check(&[
            "--wait-selector",
            "#tree",
            "--click",
            "#tree",
            "--press",
            "c",
            "--expect-selector",
            "#new-menu:not([hidden])",
            "--expect-selector",
            "#new-shells button",
            "--expect-selector",
            "#new-shells button:focus",
        ]);
        assert_ok(&output);
    }
}

/// `1..5` pick a section on a narrow viewport, where the tabs are visible.
#[test]
fn home_digits_change_the_section_at_390() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("keys-section", true, &[]);
    // The terminal focuses itself when it attaches: leave it before using the
    // page shortcuts, which is what a person does with a click or Tab.
    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--click",
        "#tree",
        "--press",
        "4",
        "--expect-selector",
        "#app[data-tab=inbox]",
        "--expect-selector",
        "#tabs button[data-tab=inbox].active",
    ]);
    assert_ok(&output);
    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--click",
        "#tree",
        "--press",
        "1",
        "--expect-selector",
        "#app[data-tab=left]",
    ]);
    assert_ok(&output);
}

/// `?` opens the help and `Escape` closes it; the content comes from the map.
#[test]
fn home_help_opens_with_question_mark_and_closes_with_escape() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("keys-help", true, &[]);
    let output = sandbox.check(&[
        "--click",
        "#tree",
        "--press",
        "?",
        "--expect-selector",
        "#help-view:not([hidden])",
        "--expect-text",
        "cerrar la pestaña activa",
        "--expect-text",
        "Esc cierra",
    ]);
    assert_ok(&output);
    let output = sandbox.check(&[
        "--click",
        "#tree",
        "--press",
        "?",
        "--press",
        "Escape",
        "--expect-selector",
        "#help-view[hidden]",
    ]);
    assert_ok(&output);
}

/// `r` refreshes and leaves the time in the status line.
#[test]
fn home_r_refreshes_and_stamps_the_status() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("keys-refresh", true, &[]);
    let output = sandbox.check(&[
        "--click",
        "#tree",
        "--press",
        "r",
        "--expect-text",
        "actualizado",
    ]);
    assert_ok(&output);
}

/// Types `mkdir <folder>` in the terminal, then keys that are also shortcuts,
/// and proves the command ran while the page did not react. `focus` holds the
/// steps that put the focus in the terminal: a click, or `Tab`.
fn type_mkdir_in_terminal(sandbox: &Sandbox, focus: &[&str], folder: &str) {
    let mut args: Vec<String> = focus.iter().map(|value| (*value).to_owned()).collect();
    // The command goes first: `b`, `?`, `4` and `c` are also typed into the PTY,
    // so they would corrupt the line if they came before Enter.
    let mut keys: Vec<String> = ["m", "k", "d", "i", "r", "Space"]
        .iter()
        .map(|key| (*key).to_owned())
        .collect();
    keys.extend(folder.chars().map(String::from));
    // `Tab` after `Enter`, not before: at the prompt `cmd.exe` uses it for
    // completion and would corrupt the line. Here it only has to prove that it
    // does not take the focus from the terminal.
    keys.extend(["Enter", "Tab", "1", "4", "b", "?", "c"].map(String::from));
    for key in &keys {
        args.push("--press".to_owned());
        args.push(key.clone());
    }
    // The digits and the letters went to the PTY, not to the page, and `Tab`
    // left the focus where it was.
    for selector in [
        "#term textarea:focus",
        "#app[data-tab=left]",
        "#help-view[hidden]",
        "#new-menu[hidden]",
    ] {
        args.push("--expect-selector".to_owned());
        args.push(selector.to_owned());
    }
    let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = sandbox.check(&borrowed);
    assert_ok(&output);

    let projects = sandbox.http("/api/projects");
    let id = projects["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|project| {
            project["sources"]
                .as_array()
                .is_some_and(|sources| sources.iter().any(|source| source == "dir"))
        })
        .and_then(|project| project["id"].as_str())
        .expect("dir project")
        .to_owned();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut found = false;
    while std::time::Instant::now() < deadline {
        let listing = sandbox.http(&format!("/api/files?project={id}&path="));
        found = listing["entries"]
            .as_array()
            .is_some_and(|entries| entries.iter().any(|entry| entry["name"] == folder));
        if found {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    assert!(found, "mkdir {folder} llegó al PTY");
}

/// Inside the terminal every key belongs to the PTY: `4`, `2`, `r`, `b` and `?`
/// do not fire the page shortcuts, and `mkdir hq42` really runs.
#[test]
fn home_terminal_keeps_its_keys() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("keys-term", true, &["--allow-input"]);
    sandbox.open_session();
    type_mkdir_in_terminal(
        &sandbox,
        &["--wait-selector", "#term textarea", "--click", "#term"],
        "hq42",
    );
}

/// With the focus in the terminal and no click at all, its keys are the PTY's:
/// no shortcut fires and `Tab` does not take the focus away.
#[test]
fn home_terminal_keeps_its_keys_without_a_click() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("keys-tab", true, &["--allow-input", "--allow-start"]);
    sandbox.open_session();
    type_mkdir_in_terminal(&sandbox, &["--wait-text", "conectado"], "hq43");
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

/// A dirty repository: the summary offers `ver diff`, and the viewer lists the
/// file with its state, `+1`/`-1` and the added line with its number.
#[test]
fn home_diff_viewer_shows_files_and_line_numbers() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("diff-ui", true, &[]);
    seed_dirty_repo(&sandbox);
    sandbox.open_session();
    let output = sandbox.check(&[
        "--wait-text",
        "ver diff",
        "--click",
        "#diff-summary button",
        "--wait-ms",
        "800",
        "--expect-selector",
        "#diff-view:not([hidden])",
        "--expect-text",
        "a.txt",
        "--expect-text",
        "+1",
        "--expect-selector",
        "#diff-view .diff-row.add .num",
        "--expect-selector",
        "#diff-view .diff-files button.active",
    ]);
    assert_ok(&output);
}

/// A clean repository says `sin cambios` and offers no button.
#[test]
fn home_diff_summary_says_sin_cambios_without_a_button() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("diff-clean", true, &[]);
    sandbox.git(&["init", "-q"]);
    fs::write(sandbox.root.join(".gitignore"), ".harpe/\n").expect("gitignore");
    fs::write(sandbox.root.join("a.txt"), "uno\n").expect("a");
    sandbox.git(&["add", "-A"]);
    sandbox.git(&[
        "-c",
        "user.name=T",
        "-c",
        "user.email=t@e",
        "commit",
        "-q",
        "-m",
        "seed",
    ]);
    sandbox.open_session();
    let output = sandbox.check(&[
        "--wait-text",
        "sin cambios",
        "--expect-selector",
        "#diff-summary.empty",
        "--expect-text",
        "sin cambios",
    ]);
    assert_ok(&output);
}

/// At 390 px the viewer is opened from the section tab and survives a full poll
/// (more than 5 s) with the file still open.
#[test]
fn home_diff_viewer_survives_the_poll_at_390() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("diff-390", true, &[]);
    seed_dirty_repo(&sandbox);
    sandbox.open_session();
    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--wait-selector",
        "#diff-summary button",
        "--click",
        "#tabs button[data-tab=right]",
        "--click",
        "#diff-summary button",
        "--wait-ms",
        "6500",
        "--expect-selector",
        "#diff-view:not([hidden])",
        "--expect-selector",
        "#diff-view .diff-rows",
        "--expect-selector",
        "#diff-view .diff-row.add",
    ]);
    assert_ok(&output);
}

/// One commit with `uno` and the working tree with `dos`: +1 / -1 in a.txt.
fn seed_dirty_repo(sandbox: &Sandbox) {
    fs::write(sandbox.root.join(".gitignore"), ".harpe/\n").expect("gitignore");
    fs::write(sandbox.root.join("a.txt"), "uno\n").expect("a");
    sandbox.git(&["init", "-q"]);
    sandbox.git(&["add", "-A"]);
    sandbox.git(&[
        "-c",
        "user.name=T",
        "-c",
        "user.email=t@e",
        "commit",
        "-q",
        "-m",
        "seed",
    ]);
    fs::write(sandbox.root.join("a.txt"), "dos\n").expect("change");
}

/// A session outside any repository: the summary says why, and the viewer keeps
/// its `refrescar`/`cerrar` bar with the same reason.
#[test]
fn home_diff_viewer_keeps_its_bar_when_the_directory_fails() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("diff-norepo", true, &[]);
    let outside = std::env::temp_dir().join(format!("harpe-diff-norepo-{}", std::process::id()));
    fs::create_dir_all(&outside).expect("outside");
    sandbox.open_session_at(&outside);
    let output = sandbox.check(&[
        "--wait-text",
        "no es un repositorio git",
        "--click",
        "#diff-summary button",
        "--wait-ms",
        "800",
        "--expect-selector",
        "#diff-view:not([hidden])",
        "--expect-selector",
        "#diff-view .diff-bar button",
        "--expect-text",
        "no es un repositorio git",
    ]);
    let _ = fs::remove_dir_all(&outside);
    assert_ok(&output);
}

/// Writes one receipt into the sandbox's `.harpe/receipts`.
fn write_receipt(
    sandbox: &Sandbox,
    id: &str,
    candidate: &str,
    verdict: &str,
    passed: usize,
    failed: usize,
) {
    let dir = sandbox.root.join(".harpe/receipts");
    fs::create_dir_all(&dir).expect("receipts dir");
    let receipt = harpe_receipts::Receipt {
        id: id.to_owned(),
        date: id[..10].to_owned(),
        candidate: candidate.to_owned(),
        verdict: verdict.to_owned(),
        passed,
        failed,
        checks: (0..passed + failed)
            .map(|index| harpe_receipts::CheckResult {
                name: format!("check{index}"),
                command: vec!["cargo".to_owned(), "test".to_owned()],
                ok: index < passed,
                exit_code: Some(i32::from(index >= passed)),
                duration_ms: 42,
                output: if index < passed {
                    "todo bien".to_owned()
                } else {
                    "error[E0308]: tipos distintos".to_owned()
                },
                findings: Vec::new(),
            })
            .collect(),
    };
    fs::write(
        dir.join(format!("{id}.json")),
        serde_json::to_string(&receipt).expect("json"),
    )
    .expect("receipt");
}

/// The candidate the review motor published for the active session.
fn flow_candidate(sandbox: &Sandbox) -> String {
    sandbox.http("/api/state")["loose"][0]["flow"]["candidate"]
        .as_str()
        .expect("flow candidate")
        .to_owned()
}

/// Two receipts: the active candidate says `vigente` and the other one does not.
#[test]
fn home_receipts_show_verdict_count_and_candidate() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("receipts-ui", true, &[]);
    sandbox.prepare_ack_repo();
    sandbox.open_session();
    let candidate = flow_candidate(&sandbox);
    write_receipt(
        &sandbox,
        "2026-12-09-111111111111-aaaaaaaa",
        &candidate,
        "fallo",
        4,
        1,
    );
    write_receipt(
        &sandbox,
        "2026-12-09-222222222222-bbbbbbbb",
        &"c".repeat(64),
        "ok",
        5,
        0,
    );
    let output = sandbox.check(&[
        "--wait-text",
        "fallo · 4/5",
        "--expect-selector",
        "#receipts button.vigente",
        "--expect-text",
        "vigente",
        "--expect-text",
        "de otro candidato",
        "--expect-text",
        "hace",
    ]);
    assert_ok(&output);
}

/// A click opens the failed check and its output; `Esc` closes it, and a poll
/// (more than 5 s) does not take it away.
#[test]
fn home_receipt_overlay_shows_the_failed_check_and_survives_the_poll() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("receipts-view", true, &[]);
    sandbox.prepare_ack_repo();
    sandbox.open_session();
    let candidate = flow_candidate(&sandbox);
    write_receipt(
        &sandbox,
        "2026-12-09-333333333333-cccccccc",
        &candidate,
        "fallo",
        4,
        1,
    );
    let opened = sandbox.check(&[
        "--wait-selector",
        "#receipts button.receipt",
        "--click",
        "#receipts button.receipt",
        "--wait-ms",
        "800",
        "--expect-selector",
        "#receipt-view:not([hidden])",
        "--expect-text",
        "error[E0308]",
        "--expect-text",
        "exit 1",
    ]);
    assert_ok(&opened);
    let escape = sandbox.check(&[
        "--wait-selector",
        "#receipts button.receipt",
        "--click",
        "#receipts button.receipt",
        "--press",
        "Escape",
        "--expect-selector",
        "#receipt-view[hidden]",
    ]);
    assert_ok(&escape);
    let after_poll = sandbox.check(&[
        "--wait-selector",
        "#receipts button.receipt",
        "--click",
        "#receipts button.receipt",
        "--wait-ms",
        "6500",
        "--expect-selector",
        "#receipt-view:not([hidden])",
        "--expect-text",
        "error[E0308]",
    ]);
    assert_ok(&after_poll);
}

/// 390 px opens the overlay from its own tab; an empty `.harpe` says `sin
/// recibos` and offers no reload.
#[test]
fn home_receipts_at_390_and_an_empty_store() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("receipts-390", true, &[]);
    sandbox.prepare_ack_repo();
    sandbox.open_session();
    let candidate = flow_candidate(&sandbox);
    write_receipt(
        &sandbox,
        "2026-12-09-444444444444-dddddddd",
        &candidate,
        "fallo",
        4,
        1,
    );
    let mobile = sandbox.check(&[
        "--viewport",
        "390x844",
        "--wait-selector",
        "#tabs",
        "--wait-selector",
        "#receipts button.receipt",
        "--click",
        "#tabs button[data-tab=right]",
        "--click",
        "#receipts button.receipt",
        "--wait-ms",
        "800",
        "--expect-selector",
        "#receipt-view:not([hidden])",
        "--expect-selector",
        "#receipt-view .receipt-output",
    ]);
    assert_ok(&mobile);
    for (tab, hidden) in [("inbox", true), ("tasks", true)] {
        let output = sandbox.check(&[
            "--viewport",
            "390x844",
            "--wait-selector",
            "#tabs",
            "--click",
            &format!("#tabs button[data-tab={tab}]"),
            "--expect-visible",
            "#app",
            "--expect-hidden",
            "#receipts-block",
        ]);
        assert_ok(&output);
        assert!(hidden);
    }
    let right = sandbox.check(&[
        "--viewport",
        "390x844",
        "--wait-selector",
        "#tabs",
        "--click",
        "#tabs button[data-tab=right]",
        "--expect-visible",
        "#receipts-block",
    ]);
    assert_ok(&right);
    let empty = Sandbox::start("receipts-empty-store", true, &[]);
    empty.open_session();
    let output = empty.check(&[
        "--wait-text",
        "sin recibos",
        "--expect-selector",
        "#receipts-empty:not([hidden])",
        "--expect-selector",
        "#receipts-reload[hidden]",
    ]);
    assert_ok(&output);
}

/// `/` focuses the box, the query finds the line and the result opens the
/// viewer at that line, highlighted.
#[test]
fn home_search_opens_the_file_at_the_matching_line() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("search-ui", true, &[]);
    fs::write(
        sandbox.root.join("notas.txt"),
        "alfa\nbeta\nmarca buscada\ndelta\n",
    )
    .expect("file");
    let output = sandbox.check(&[
        "--wait-selector",
        "#tree",
        "--wait-selector",
        "#search-input",
        "--click",
        "#tree",
        "--press",
        "/",
        "--press",
        "m",
        "--press",
        "a",
        "--press",
        "r",
        "--press",
        "c",
        "--press",
        "a",
        "--press",
        "Enter",
        "--click-after",
        "#search-results .search-line",
        "--wait-ms",
        "600",
        "--expect-selector",
        "#file-view:not([hidden])",
        "--expect-selector",
        "#file-lines .line.hit",
        "--expect-text",
        "marca buscada",
    ]);
    assert_ok(&output);
}

/// `Esc` clears the box and hides the results; inside the terminal `/` is the
/// PTY's, not the box's.
#[test]
fn home_search_esc_clears_and_the_terminal_keeps_the_slash() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("search-esc", true, &["--allow-input"]);
    sandbox.open_session();
    let escape = sandbox.check(&[
        "--wait-selector",
        "#tree",
        "--wait-selector",
        "#search-input",
        // The terminal WebSocket autofocuses on open; wait for it to connect
        // before typing so a late onopen cannot steal focus from the search box.
        "--wait-text",
        "conectado",
        "--click",
        "#tree",
        "--press",
        "/",
        "--expect-selector",
        "#search-input:focus",
        "--press",
        "Escape",
        "--expect-selector",
        "#search-results[hidden]",
    ]);
    assert_ok(&escape);
    let terminal = sandbox.check(&[
        "--wait-text",
        "conectado",
        "--press",
        "/",
        "--expect-selector",
        "#term textarea:focus",
        "--expect-selector",
        "#search-input:not(:focus)",
    ]);
    assert_ok(&terminal);
}

/// At 390 px the box and its results live inside the column.
#[test]
fn home_search_at_390_stays_inside_the_column() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("search-390", true, &[]);
    fs::write(sandbox.root.join("notas.txt"), "marca\n").expect("file");
    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--wait-selector",
        "#tree",
        "--wait-selector",
        "#search-input",
        "--click",
        "#tree",
        "--press",
        "/",
        "--press",
        "m",
        "--press",
        "a",
        "--press",
        "r",
        "--press",
        "c",
        "--press",
        "a",
        "--press",
        "Enter",
        "--wait-ms",
        "600",
        "--expect-visible",
        "#search-input",
        "--expect-visible",
        "#search-results .search-line",
    ]);
    assert_ok(&output);
}

/// Changing the active project clears the results and renames the box.
#[test]
fn home_search_clears_when_the_project_changes() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let base = std::env::temp_dir().join(format!(
        "harpe-search-switch-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let uno = base.join("projuno");
    let dos = base.join("projdos");
    fs::create_dir_all(&uno).expect("uno");
    fs::create_dir_all(&dos).expect("dos");
    fs::write(uno.join("notas.txt"), "marca uno\n").expect("file uno");
    fs::write(dos.join("notas.txt"), "marca dos\n").expect("file dos");
    let sandbox = Sandbox::start(
        "search-switch",
        true,
        &[
            "--project",
            uno.to_str().expect("uno path"),
            "--project",
            dos.to_str().expect("dos path"),
        ],
    );
    let output = sandbox.check(&[
        "--wait-selector",
        "#tree li:nth-child(1) button.dir",
        "--click",
        "#tree li:nth-child(1) button.dir",
        "--press",
        "/",
        "--press",
        "m",
        "--press",
        "a",
        "--press",
        "r",
        "--press",
        "c",
        "--press",
        "a",
        "--press",
        "Enter",
        "--wait-after-selector",
        "#search-results .search-line",
        "--click-after",
        "#tree li:nth-child(2) button.dir",
        "--wait-ms",
        "400",
        "--expect-selector",
        "#search-results[hidden]",
        "--expect-text",
        "buscar en projdos",
    ]);
    let _ = fs::remove_dir_all(&base);
    assert_ok(&output);
}

/// AC-2: editing the box after Enter hides "buscando…" and old results at once
/// and invalidates the answer in flight; no line is left behind.
#[test]
fn home_search_edit_hides_results_and_invalidates_in_flight() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("search-edit", true, &[]);
    fs::write(sandbox.root.join("notas.txt"), "marca buscada\n").expect("file");
    let output = sandbox.check(&[
        "--wait-selector",
        "#tree",
        "--wait-selector",
        "#search-input",
        "--click",
        "#tree",
        "--press",
        "/",
        "--press",
        "m",
        "--press",
        "a",
        "--press",
        "r",
        "--press",
        "c",
        "--press",
        "a",
        "--press",
        "Enter",
        "--press",
        "Backspace",
        "--wait-ms",
        "600",
        "--expect-selector",
        "#search-results[hidden]",
        "--expect-hidden",
        "#search-results .search-line",
        "--expect-hidden",
        "#search-results .empty",
    ]);
    assert_ok(&output);
}

/// A search that hits the cap with nothing found still says it was cut.
#[test]
fn home_search_says_truncated_when_nothing_matches() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("search-cut", true, &[]);
    let dir = sandbox.root.join("muchos");
    fs::create_dir_all(&dir).expect("dir");
    for index in 0..2_001 {
        fs::write(dir.join(format!("f{index:04}.txt")), "sin coincidencias\n").expect("file");
    }
    let output = sandbox.check(&[
        "--wait-selector",
        "#tree",
        "--wait-selector",
        "#search-input",
        "--click",
        "#tree",
        "--press",
        "/",
        "--press",
        "z",
        "--press",
        "z",
        "--press",
        "z",
        "--press",
        "Enter",
        "--wait-ms",
        "1200",
        "--expect-text",
        "sin resultados",
        "--expect-text",
        "resultado recortado",
    ]);
    assert_ok(&output);
}

/// AC-1: the title carries the pending count and goes back when the inbox is
/// empty; AC-3: a daemon that stops answering leaves the last title alone.
#[test]
fn home_title_counts_the_inbox_and_survives_a_dead_daemon() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let empty = Sandbox::start("title-empty", true, &[]);
    empty.open_session();
    let output = empty.check(&["--wait-selector", "#tree", "--expect-title", "harpe · home"]);
    assert_ok(&output);

    let mut sandbox = Sandbox::start("title-one", true, &["--allow-write"]);
    sandbox.prepare_ack_repo();
    sandbox.open_session();
    let candidate = sandbox.candidate();
    sandbox.write_receipt(&candidate);
    // The ack needs a frozen candidate: the row says so.
    sandbox.freeze();
    let output = sandbox.check(&[
        "--wait-selector",
        "#inbox li",
        "--expect-title",
        "(1) harpe · home",
    ]);
    assert_ok(&output);

    // The ack empties the inbox: the title goes back to zero.
    let candidate = sandbox.candidate();
    let output = sandbox.check_while_acking(
        Duration::from_secs(8),
        &[
            "--wait-selector",
            "#inbox li",
            "--wait-text",
            "sin pendientes",
            "--expect-title",
            "harpe · home",
        ],
        &candidate,
    );
    assert_ok(&output);

    // The daemon dies mid-page, the poll keeps failing: the last title stays.
    // A fresh sandbox: the ack above emptied the previous inbox.
    let mut dead = Sandbox::start("title-dead", true, &[]);
    dead.prepare_ack_repo();
    dead.open_session();
    let candidate = dead.candidate();
    dead.write_receipt(&candidate);
    let output = dead.check_while_the_daemon_dies(
        Duration::from_secs(8),
        &[
            "--wait-selector",
            "#inbox li",
            "--wait-text",
            "daemon no responde",
            "--expect-title",
            "(1) harpe · home",
        ],
    );
    assert_ok(&output);
}

/// AC-2: the switch starts off and only turns on with permission; in this
/// headless engine the permission is denied, so the control says it.
#[test]
fn home_notices_switch_starts_off_and_reports_a_denied_permission() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("notices", true, &[]);
    sandbox.open_session();
    let start = sandbox.check(&[
        "--wait-selector",
        "#inbox-notify",
        "--expect-text",
        "avisos: off",
    ]);
    assert_ok(&start);
    let toggled = sandbox.check(&[
        "--wait-selector",
        "#inbox-notify",
        "--click",
        "#inbox-notify",
        "--wait-ms",
        "600",
        "--expect-text",
        "avisos: sin permiso",
    ]);
    if toggled.status.success() {
        return;
    }
    // A browser that grants the permission turns it on instead.
    let granted = sandbox.check(&[
        "--wait-selector",
        "#inbox-notify",
        "--click",
        "#inbox-notify",
        "--wait-ms",
        "600",
        "--expect-text",
        "avisos: on",
    ]);
    assert_ok(&granted);
}

/// `git remote add origin <remote>` on a repo made by `git_init`.
fn add_remote(repo: &std::path::Path, remote: &str) {
    let output = Command::new("git")
        .args(["remote", "add", "origin", remote])
        .current_dir(repo)
        .output()
        .expect("git remote");
    assert!(
        output.status.success(),
        "git remote add: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// AC-12: the header repeats the open PR of the only project; without the flag the
/// page says `github: off` in one quiet note and never calls `gh`.
#[test]
fn home_shows_the_pr_line_and_the_gated_note() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    // Gated: no `gh` on PATH at all, and the page says so once.
    let gated = Sandbox::start("github-off", false, &[]);
    let output = gated.check(&[
        "--wait-selector",
        "#github-note:not([hidden])",
        "--expect-text",
        "github: off",
        "--expect-hidden",
        "#projects-github",
        "--expect-selector",
        "#github-lists-note:not([hidden])",
    ]);
    assert_ok(&output);

    let bucket = git_bucket("github-pr");
    let repo = bucket.join("repo");
    git_init(&repo);
    add_remote(&repo, "https://github.com/o/r.git");
    let repo_arg = repo.to_string_lossy().to_string();
    let fixture = support::fixture(
        "home-pr.json",
        &support::batch(&[("p0", 12, "arregla el poll", false, "APPROVED", "SUCCESS")]),
    );
    let path = support::path_with_stub();
    let log = support::log_for("home-pr");
    let sandbox = Sandbox::start_env(
        "github-on",
        false,
        &["--allow-github", "--project", &repo_arg],
        &[
            ("PATH", &path),
            ("HARPE_GH_FIXTURE", fixture.to_str().expect("fixture")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
        ],
    );
    let output = sandbox.check(&[
        "--wait-text",
        "PR #12",
        "--expect-selector",
        "#projects-github:not([hidden])",
        "--expect-text",
        "PR #12 · checks ok · aprobado",
        "--expect-hidden",
        "#github-note",
        // Without a project open there is no git line: no separator either.
        "--expect-hidden",
        "#projects-git-sep",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-5: the right column lists the project's PRs and then its issues, links
/// only to GitHub, and stays hidden in bandeja/tareas at 390 px.
#[test]
fn home_lists_prs_and_issues_with_github_links() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let bucket = git_bucket("github-lists");
    let repo = bucket.join("repo");
    git_init(&repo);
    add_remote(&repo, "https://github.com/o/r.git");
    let repo_arg = repo.to_string_lossy().to_string();
    let fixture = support::fixture(
        "home-lists.json",
        &support::lists(
            "p0",
            &[(12, "arregla el poll", false), (9, "otra cosa", true)],
            12,
            &[(40, "rompe el poll")],
            3,
        ),
    );
    let path = support::path_with_stub();
    let log = support::log_for("home-lists");
    let sandbox = Sandbox::start_env(
        "github-lists-ui",
        false,
        &["--allow-github", "--project", &repo_arg],
        &[
            ("PATH", &path),
            ("HARPE_GH_FIXTURE", fixture.to_str().expect("fixture")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
        ],
    );
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-pulls li a",
        "--expect-text",
        "PR #12 arregla el poll",
        "--expect-text",
        "PR #9 (borrador) otra cosa",
        "--expect-text",
        "issue #40 rompe el poll",
        "--expect-visible",
        "#github-lists-note",
        "--expect-text",
        "PRs 2 de 12",
        "--expect-text",
        "issues 1 de 3",
        "--expect-selector",
        "#github-pulls li a[target=_blank][rel='noopener noreferrer']",
        "--expect-selector",
        "#github-pulls li a[href^='https://github.com/']",
        "--expect-selector",
        "#github-issues li a[href='https://github.com/o/r/issues/40']",
        // AC-7: the issue row has its own "detalle" button and tooltip; the PR
        // row keeps `pull-open`.
        "--expect-selector",
        "#github-issues li a[target=_blank][rel='noopener noreferrer']",
        "--expect-selector",
        "#github-issues li button.issue-open[title='detalle del issue #40']",
        "--expect-selector",
        "#github-pulls li button.pull-open",
    ]);
    assert_ok(&output);

    // 390: hidden with bandeja and tareas, visible in its own section.
    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--click",
        "#tree",
        "--press",
        "4",
        "--expect-hidden",
        "#github-block",
    ]);
    assert_ok(&output);
    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--click",
        "#tree",
        "--press",
        "3",
        "--expect-visible",
        "#github-block",
        "--expect-selector",
        "#github-pulls li a",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-5: a "detalle" button per PR opens the pull modal on demand, and Esc
/// closes it. The link keeps opening GitHub in another tab.
#[test]
fn home_opens_the_pull_detail_and_closes_with_escape() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let bucket = git_bucket("github-pull-ui");
    let repo = bucket.join("repo");
    git_init(&repo);
    add_remote(&repo, "https://github.com/o/r.git");
    let repo_arg = repo.to_string_lossy().to_string();
    let batch = support::fixture(
        "home-pull-batch.json",
        &support::lists("p0", &[(12, "arregla el poll", false)], 1, &[], 0),
    );
    let mut checks = vec![
        serde_json::json!({"name": "lint", "conclusion": "SUCCESS"}),
        serde_json::json!({
            "name": "test",
            "conclusion": "FAILURE",
            "detailsUrl": "https://github.com/o/r/actions/runs/1/job/2"
        }),
        serde_json::json!({
            "name": "check 03",
            "conclusion": "SUCCESS",
            "detailsUrl": "https://circleci.com/pipeline/9"
        }),
    ];
    for index in 4..=22 {
        checks.push(serde_json::json!({
            "name": format!("check {index:02}"),
            "conclusion": "SUCCESS"
        }));
    }
    let pull = support::fixture(
        "home-pull.json",
        &support::pull_with_checks(
            12,
            "arreglaelpollarreglaelpollarreglaelpollarreglaelpollarreglaelpollx",
            "OPEN",
            true,
            "MERGEABLE",
            "APPROVED",
            "rama-sin-espacios-rama-sin-espacios-rama-sin-espacios-rama-sin-espacios",
            &checks,
        ),
    );
    let comments = support::fixture("home-pull-comments.json", &support::comments("pr", 0, &[]));
    let path = support::path_with_stub();
    let log = support::log_for("home-pull-ui");
    let sandbox = Sandbox::start_env(
        "github-pull-ui",
        false,
        &["--allow-github", "--project", &repo_arg],
        &[
            ("PATH", &path),
            ("HARPE_GH_FIXTURE", batch.to_str().expect("batch")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
            ("HARPE_GH_PULL_FIXTURE", pull.to_str().expect("pull")),
            (
                "HARPE_GH_COMMENTS_FIXTURE",
                comments.to_str().expect("comments"),
            ),
        ],
    );
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-pulls li button.pull-open",
        "--expect-selector",
        "#github-pulls li a[target=_blank]",
        "--click",
        "#github-pulls li button.pull-open",
        "--expect-selector",
        "#pull-view:not([hidden])",
        "--expect-text",
        "PR #12",
        "--expect-text",
        "aprobado",
        "--expect-text",
        "borrador",
        "--expect-selector",
        "#pull-view .receipt-check.fallo",
        "--expect-text",
        "test",
        // The check with a GitHub URL renders its name as a link; the foreign
        // one (dropped to url:null) and the ones without URL stay text only.
        "--expect-selector",
        "#pull-body .receipt-check.fallo .receipt-head a[target=_blank][rel='noopener noreferrer'][href='https://github.com/o/r/actions/runs/1/job/2']",
        "--expect-text",
        "fail · test",
        "--expect-text",
        "ok · check 03",
        "--expect-hidden",
        "#pull-body .receipt-check.ok .receipt-head a",
        "--expect-selector",
        "#pull-body a[href='https://github.com/o/r/pull/12'][target=_blank][rel='noopener noreferrer']",
        // The 20-check cap fills the 90vh box: the last one must exist and be
        // laid out (the box scrolls it into reach; see the CSS unit test).
        "--expect-selector",
        "#pull-body .receipt-check:last-of-type",
        "--expect-visible",
        "#pull-body .receipt-check:last-of-type",
        "--expect-text",
        "check 20",
        "--expect-text",
        "checks recortados; el PR tiene más",
        // A 70-char title and head without spaces must wrap, not widen the box.
        "--expect-text",
        "arreglaelpollarreglaelpoll",
        "--expect-text",
        "rama-sin-espacios-rama-sin-espacios",
    ]);
    assert_ok(&output);

    // Escape closes it, even with the fetch still in flight.
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-pulls li button.pull-open",
        "--click",
        "#github-pulls li button.pull-open",
        "--press",
        "Escape",
        "--expect-hidden",
        "#pull-view",
    ]);
    assert_ok(&output);

    // A real click on the backdrop (4,4 at 1280x800, outside the centered box)
    // closes the PR modal too.
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-pulls li button.pull-open",
        "--click",
        "#github-pulls li button.pull-open",
        "--wait-after-selector",
        "#pull-body p.line",
        "--click-at",
        "4,4",
        "--expect-hidden",
        "#pull-view",
    ]);
    assert_ok(&output);

    // 390: the row keeps its button; the modal is the shared, already
    // responsive `.modal-box`.
    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--click",
        "#tree",
        "--press",
        "3",
        "--expect-visible",
        "#github-pulls li button.pull-open",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-8/AC-9: the issue "detalle" opens its own modal with state, author,
/// labels, a literal body and the truncation notes; Esc and the close button
/// close it; at 390 the row keeps its button.
#[test]
fn home_opens_the_issue_detail_and_closes_with_escape() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let bucket = git_bucket("github-issue-ui");
    let repo = bucket.join("repo");
    git_init(&repo);
    add_remote(&repo, "https://github.com/o/r.git");
    let repo_arg = repo.to_string_lossy().to_string();
    let batch = support::fixture(
        "home-issue-batch.json",
        &support::lists(
            "p0",
            &[(12, "arregla el poll", false)],
            1,
            &[(40, "rompe el poll")],
            1,
        ),
    );
    let labels = [
        "bug", "docs", "ui", "api", "home", "github", "alpha", "beta", "gamma", "delta", "extra11",
        "extra12",
    ];
    let body = format!(
        "<script>alert(1)</script>\n<img src=x onerror=alert(1)>\n{}",
        "y".repeat(2100)
    );
    let issue = support::fixture(
        "home-issue.json",
        &support::issue(
            40,
            "rompe el poll",
            "CLOSED",
            "COMPLETED",
            "https://github.com/o/r/issues/40",
            "vilmibm",
            &labels,
            &body,
        ),
    );
    let comments = support::fixture(
        "home-issue-comments.json",
        &support::comments("issue", 0, &[]),
    );
    let path = support::path_with_stub();
    let log = support::log_for("home-issue-ui");
    let sandbox = Sandbox::start_env(
        "github-issue-ui",
        false,
        &["--allow-github", "--project", &repo_arg],
        &[
            ("PATH", &path),
            ("HARPE_GH_FIXTURE", batch.to_str().expect("batch")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
            ("HARPE_GH_ISSUE_FIXTURE", issue.to_str().expect("issue")),
            (
                "HARPE_GH_COMMENTS_FIXTURE",
                comments.to_str().expect("comments"),
            ),
        ],
    );
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-issues li button.issue-open",
        "--expect-selector",
        "#github-issues li a[target=_blank][rel='noopener noreferrer']",
        "--click",
        "#github-issues li button.issue-open",
        "--expect-selector",
        "#issue-view:not([hidden])",
        "--expect-text",
        "issue #40",
        "--expect-text",
        "CLOSED",
        "--expect-text",
        "completado",
        "--expect-text",
        "por vilmibm",
        "--expect-text",
        "rompe el poll",
        "--expect-text",
        "etiquetas: bug, docs, ui, api, home, github, alpha, beta, gamma, delta",
        "--expect-selector",
        "#issue-body a[target=_blank][rel='noopener noreferrer'][href='https://github.com/o/r/issues/40']",
        // HTML and Markdown from the body travel as literal text.
        "--expect-text",
        "<script>alert(1)</script>",
        "--expect-text",
        "<img src=x onerror=alert(1)>",
        "--expect-selector",
        "#issue-body p.issue-body",
        "--expect-text",
        "cuerpo recortado; abrir en GitHub para verlo completo",
        "--expect-text",
        "etiquetas recortadas; el issue tiene más",
        "--expect-selector",
        "#pull-view[hidden]",
    ]);
    assert_ok(&output);

    // Esc closes it.
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-issues li button.issue-open",
        "--click",
        "#github-issues li button.issue-open",
        "--press",
        "Escape",
        "--expect-hidden",
        "#issue-view",
    ]);
    assert_ok(&output);

    // The close button closes it too; wait for the body to be painted so the
    // modal stops growing and `#issue-close` stays where click-after finds it.
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-issues li button.issue-open",
        "--click",
        "#github-issues li button.issue-open",
        "--wait-after-selector",
        "#issue-body p.issue-body",
        "--click-after",
        "#issue-close",
        "--expect-hidden",
        "#issue-view",
    ]);
    assert_ok(&output);

    // A real click on the backdrop closes it: at 1280x800 the box starts near
    // x=190, so (4,4) lands on `#issue-view` itself, outside `.modal-box`.
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-issues li button.issue-open",
        "--click",
        "#github-issues li button.issue-open",
        "--wait-after-selector",
        "#issue-body p.issue-body",
        "--click-at",
        "4,4",
        "--expect-hidden",
        "#issue-view",
    ]);
    assert_ok(&output);

    // 390: the issue row keeps its button in the evidence tab.
    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--click",
        "#tree",
        "--press",
        "3",
        "--expect-visible",
        "#github-issues li button.issue-open",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-8: without an issue the modal shows the state word and no detail.
#[test]
fn home_issue_modal_shows_the_state_word() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let bucket = git_bucket("github-issue-none");
    let repo = bucket.join("repo");
    git_init(&repo);
    add_remote(&repo, "https://github.com/o/r.git");
    let repo_arg = repo.to_string_lossy().to_string();
    let batch = support::fixture(
        "home-issue-none-batch.json",
        &support::lists(
            "p0",
            &[(12, "arregla el poll", false)],
            1,
            &[(40, "rompe el poll")],
            1,
        ),
    );
    let empty = support::fixture("home-issue-none.json", "");
    let path = support::path_with_stub();
    let log = support::log_for("home-issue-none");
    let sandbox = Sandbox::start_env(
        "github-issue-none",
        false,
        &["--allow-github", "--project", &repo_arg],
        &[
            ("PATH", &path),
            ("HARPE_GH_FIXTURE", batch.to_str().expect("batch")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
            ("HARPE_GH_ISSUE_FIXTURE", empty.to_str().expect("empty")),
            ("HARPE_GH_ISSUE_EXIT", "1"),
            (
                "HARPE_GH_ISSUE_STDERR",
                "Could not resolve to an issue or pull request with the number of 40.",
            ),
        ],
    );
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-issues li button.issue-open",
        "--click",
        "#github-issues li button.issue-open",
        "--expect-selector",
        "#issue-view:not([hidden])",
        "--expect-text",
        "sin issue",
        "--expect-selector",
        "#issue-body .empty",
        "--expect-hidden",
        "#issue-body a",
        "--expect-hidden",
        "#issue-body p.issue-body",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// One GitHub sandbox with a PR #12 and an issue #40 in the batch, plus both
/// detail fixtures and an empty comments thread; `sleep_ms` delays `gh issue
/// view`.
fn github_modal_sandbox(label: &str, issue_fixture: &str, sleep_ms: &str) -> (Sandbox, PathBuf) {
    let empty = support::comments("issue", 0, &[]);
    github_modal_sandbox_with_comments(label, issue_fixture, sleep_ms, &empty, "0", "0")
}

/// The same sandbox with its own comments fixture, exit code and sleep.
fn github_modal_sandbox_with_comments(
    label: &str,
    issue_fixture: &str,
    sleep_ms: &str,
    comments_fixture: &str,
    comments_exit: &str,
    comments_sleep: &str,
) -> (Sandbox, PathBuf) {
    let bucket = git_bucket(label);
    let repo = bucket.join("repo");
    git_init(&repo);
    add_remote(&repo, "https://github.com/o/r.git");
    let repo_arg = repo.to_string_lossy().to_string();
    let batch = support::fixture(
        &format!("{label}-batch.json"),
        &support::lists(
            "p0",
            &[(12, "arregla el poll", false)],
            1,
            &[(40, "rompe el poll")],
            1,
        ),
    );
    let pull = support::fixture(
        &format!("{label}-pull.json"),
        &support::pull(
            12,
            "arregla el poll",
            "OPEN",
            false,
            "MERGEABLE",
            "",
            "main",
            &[],
        ),
    );
    let issue = support::fixture(&format!("{label}-issue.json"), issue_fixture);
    let comments = support::fixture(&format!("{label}-comments.json"), comments_fixture);
    let path = support::path_with_stub();
    let log = support::log_for(label);
    let sandbox = Sandbox::start_env(
        label,
        false,
        &["--allow-github", "--project", &repo_arg],
        &[
            ("PATH", &path),
            ("HARPE_GH_FIXTURE", batch.to_str().expect("batch")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
            ("HARPE_GH_PULL_FIXTURE", pull.to_str().expect("pull")),
            ("HARPE_GH_ISSUE_FIXTURE", issue.to_str().expect("issue")),
            ("HARPE_GH_ISSUE_SLEEP_MS", sleep_ms),
            (
                "HARPE_GH_COMMENTS_FIXTURE",
                comments.to_str().expect("comments"),
            ),
            ("HARPE_GH_COMMENTS_EXIT", comments_exit),
            ("HARPE_GH_COMMENTS_SLEEP_MS", comments_sleep),
        ],
    );
    (sandbox, bucket)
}

/// AC-3: the 5 s poll never repaints an open issue or PR modal: they stay
/// visible with their content after more than one poll cycle.
#[test]
fn home_poll_does_not_touch_an_open_modal() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let issue = support::issue(
        40,
        "rompe el poll",
        "OPEN",
        "",
        "https://github.com/o/r/issues/40",
        "o",
        &[],
        "cuerpo que sobrevive al poll",
    );
    let (sandbox, bucket) = github_modal_sandbox("github-modal-poll", &issue, "0");
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-issues li button.issue-open",
        "--click",
        "#github-issues li button.issue-open",
        "--click-after",
        "#issue-body p.line",
        "--wait-ms",
        "6500",
        "--expect-selector",
        "#issue-view:not([hidden])",
        "--expect-text",
        "rompe el poll",
        "--expect-text",
        "cuerpo que sobrevive al poll",
    ]);
    assert_ok(&output);
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-pulls li button.pull-open",
        "--click",
        "#github-pulls li button.pull-open",
        "--click-after",
        "#pull-body p.line",
        "--wait-ms",
        "6500",
        "--expect-selector",
        "#pull-view:not([hidden])",
        "--expect-text",
        "PR #12",
        "--expect-text",
        "arregla el poll",
        "--expect-selector",
        "#issue-view[hidden]",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-3: with the issue modal open, `/` and `?` do not focus the search box
/// nor open the help modal; the issue modal stays open.
#[test]
fn home_modal_blocks_the_page_shortcuts() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let issue = support::issue(
        40,
        "rompe el poll",
        "OPEN",
        "",
        "https://github.com/o/r/issues/40",
        "o",
        &[],
        "",
    );
    let (sandbox, bucket) = github_modal_sandbox("github-modal-shortcuts", &issue, "0");
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-issues li button.issue-open",
        "--click",
        "#github-issues li button.issue-open",
        "--click-after",
        "#issue-body p.line",
        "--press",
        "/",
        "--press",
        "?",
        "--expect-selector",
        "#issue-view:not([hidden])",
        "--expect-selector",
        "#search-input:not(:focus)",
        "--expect-selector",
        "#help-view[hidden]",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-3: an issue without a body shows `sin cuerpo` and no body paragraph.
#[test]
fn home_issue_modal_says_sin_cuerpo() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let issue = support::issue(
        40,
        "sin cuerpo",
        "OPEN",
        "",
        "https://github.com/o/r/issues/40",
        "o",
        &[],
        "",
    );
    let (sandbox, bucket) = github_modal_sandbox("github-issue-nobody", &issue, "0");
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-issues li button.issue-open",
        "--click",
        "#github-issues li button.issue-open",
        "--click-after",
        "#issue-body p.line",
        "--expect-text",
        "sin cuerpo",
        "--expect-selector",
        "#issue-body .empty",
        "--expect-hidden",
        "#issue-body p.issue-body",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-3: while the issue request is in flight the modal says `cargando…`.
#[test]
fn home_issue_modal_shows_cargando_while_waiting() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let issue = support::issue(
        40,
        "tarda",
        "OPEN",
        "",
        "https://github.com/o/r/issues/40",
        "o",
        &[],
        "cuerpo",
    );
    let (sandbox, bucket) = github_modal_sandbox("github-issue-cargando", &issue, "1500");
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-issues li button.issue-open",
        "--click",
        "#github-issues li button.issue-open",
        "--expect-selector",
        "#issue-view:not([hidden])",
        "--expect-text",
        "cargando…",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-7/AC-9: the issue modal paints its comments as literal text with author
/// links, ghost author, marks and truncation notes, both at 1280 and 390 px.
#[test]
fn home_issue_detail_shows_comments_with_caps() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let long_body = format!(
        "<script>alert(9)</script>\n<img src=x onerror=alert(9)>\n{}",
        "z".repeat(1200)
    );
    let issue = support::issue(
        40,
        "rompe el poll",
        "OPEN",
        "",
        "https://github.com/o/r/issues/40",
        "o",
        &[],
        "cuerpo",
    );
    let comments = support::comments(
        "issue",
        12,
        &[
            (
                Some("ana"),
                &long_body,
                false,
                Some("https://github.com/o/r/issues/40#issuecomment-1"),
            ),
            (None, "", true, None),
        ],
    );
    let (sandbox, bucket) = github_modal_sandbox_with_comments(
        "github-comments-issue-ui",
        &issue,
        "0",
        &comments,
        "0",
        "0",
    );
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-issues li button.issue-open",
        "--click",
        "#github-issues li button.issue-open",
        "--wait-after-selector",
        "#issue-body .comment",
        "--expect-selector",
        "#issue-view:not([hidden])",
        "--expect-text",
        "comentarios (2 de 12)",
        "--expect-selector",
        "#issue-body .comment a[target=_blank][rel='noopener noreferrer'][href='https://github.com/o/r/issues/40#issuecomment-1']",
        "--expect-text",
        "<script>alert(9)</script>",
        "--expect-text",
        "<img src=x onerror=alert(9)>",
        "--expect-text",
        "zzzzzzzzzz",
        "--expect-text",
        "ghost",
        "--expect-text",
        "sin texto",
        "--expect-text",
        " · minimizado",
        "--expect-text",
        " · recortado",
        "--expect-text",
        "comentarios recortados; abrir en GitHub para ver más",
    ]);
    assert_ok(&output);

    // 390: modal and comment body stay rendered; the 1000-char body without
    // spaces wraps via `.issue-body` (CSS unit test in serve/home.rs).
    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--click",
        "#tree",
        "--press",
        "3",
        "--click-after",
        "#github-issues li button.issue-open",
        "--click-after",
        "#issue-body .comment",
        "--expect-selector",
        "#issue-view:not([hidden])",
        "--expect-visible",
        "#issue-body .comment p.issue-body",
        "--expect-text",
        "comentarios (2 de 12)",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-7: an empty issue thread says `sin comentarios`, and a comments failure
/// names its word without painting items.
#[test]
fn home_issue_detail_comments_empty_and_error() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let issue = support::issue(
        40,
        "sin comentarios",
        "OPEN",
        "",
        "https://github.com/o/r/issues/40",
        "o",
        &[],
        "cuerpo",
    );
    let empty = support::comments("issue", 0, &[]);
    let (sandbox, bucket) = github_modal_sandbox_with_comments(
        "github-comments-issue-empty",
        &issue,
        "0",
        &empty,
        "0",
        "0",
    );
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-issues li button.issue-open",
        "--click",
        "#github-issues li button.issue-open",
        "--click-after",
        "#issue-body p.line",
        "--expect-text",
        "sin comentarios",
        "--expect-hidden",
        "#issue-body .comment",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);

    let rate =
        serde_json::json!({"errors": [{"type": "RATE_LIMITED", "message": "no"}]}).to_string();
    let (sandbox, bucket) = github_modal_sandbox_with_comments(
        "github-comments-issue-rate",
        &issue,
        "0",
        &rate,
        "1",
        "0",
    );
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-issues li button.issue-open",
        "--click",
        "#github-issues li button.issue-open",
        "--click-after",
        "#issue-body p.line",
        "--expect-text",
        "comentarios: rate",
        "--expect-hidden",
        "#issue-body .comment",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-8: the PR modal's comment block: empty thread, comments failure and
/// items with author link, ghost, marks and truncation note.
#[test]
fn home_pull_detail_comments_empty_error_and_with_items() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let issue = support::issue(
        40,
        "x",
        "OPEN",
        "",
        "https://github.com/o/r/issues/40",
        "o",
        &[],
        "",
    );
    let empty = support::comments("pr", 0, &[]);
    let (sandbox, bucket) = github_modal_sandbox_with_comments(
        "github-comments-pr-empty",
        &issue,
        "0",
        &empty,
        "0",
        "0",
    );
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-pulls li button.pull-open",
        "--click",
        "#github-pulls li button.pull-open",
        "--click-after",
        "#pull-body p.line",
        "--expect-text",
        "sin comentarios de conversación",
        "--expect-hidden",
        "#pull-body .comment",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);

    let rate =
        serde_json::json!({"errors": [{"type": "RATE_LIMITED", "message": "no"}]}).to_string();
    let (sandbox, bucket) =
        github_modal_sandbox_with_comments("github-comments-pr-rate", &issue, "0", &rate, "1", "0");
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-pulls li button.pull-open",
        "--click",
        "#github-pulls li button.pull-open",
        "--click-after",
        "#pull-body p.line",
        "--expect-text",
        "comentarios: rate",
        "--expect-hidden",
        "#pull-body .comment",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);

    let comments = support::comments(
        "pr",
        3,
        &[
            (
                Some("beto"),
                "primer comentario",
                false,
                Some("https://github.com/o/r/pull/12#issuecomment-2"),
            ),
            (None, "", true, None),
        ],
    );
    let (sandbox, bucket) = github_modal_sandbox_with_comments(
        "github-comments-pr-items",
        &issue,
        "0",
        &comments,
        "0",
        "0",
    );
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-pulls li button.pull-open",
        "--click",
        "#github-pulls li button.pull-open",
        "--wait-after-selector",
        "#pull-body .comment",
        "--expect-text",
        "comentarios (2 de 3)",
        "--expect-selector",
        "#pull-body .comment a[target=_blank][rel='noopener noreferrer'][href='https://github.com/o/r/pull/12#issuecomment-2']",
        "--expect-text",
        "primer comentario",
        "--expect-text",
        "ghost",
        "--expect-text",
        "sin texto",
        "--expect-text",
        " · minimizado",
        "--expect-text",
        "comentarios recortados; abrir en GitHub para ver más",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-5: with no open lists the block says so instead of staying silent.
#[test]
fn home_github_lists_say_when_there_is_nothing() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let bucket = git_bucket("github-lists-empty");
    let repo = bucket.join("repo");
    git_init(&repo);
    add_remote(&repo, "https://github.com/o/r.git");
    let repo_arg = repo.to_string_lossy().to_string();
    let fixture = support::fixture(
        "home-lists-empty.json",
        &support::lists("p0", &[], 0, &[], 0),
    );
    let path = support::path_with_stub();
    let log = support::log_for("home-lists-empty");
    let sandbox = Sandbox::start_env(
        "github-lists-empty-ui",
        false,
        &["--allow-github", "--project", &repo_arg],
        &[
            ("PATH", &path),
            ("HARPE_GH_FIXTURE", fixture.to_str().expect("fixture")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
        ],
    );
    let output = sandbox.check(&[
        "--wait-text",
        "sin PRs ni issues abiertos",
        "--expect-visible",
        "#github-lists-empty",
        "--expect-hidden",
        "#github-pulls",
        "--expect-hidden",
        "#github-issues",
        "--expect-hidden",
        "#github-lists-note",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);

    // Without truncation the note stays hidden, even with both lists shown.
    let bucket = git_bucket("github-lists-no-note");
    let repo = bucket.join("repo");
    git_init(&repo);
    add_remote(&repo, "https://github.com/o/r.git");
    let repo_arg = repo.to_string_lossy().to_string();
    let fixture = support::fixture(
        "home-lists-no-note.json",
        &support::lists("p0", &[(12, "uno", false)], 1, &[(40, "dos")], 1),
    );
    let path = support::path_with_stub();
    let log = support::log_for("home-lists-no-note");
    let sandbox = Sandbox::start_env(
        "github-lists-no-note-ui",
        false,
        &["--allow-github", "--project", &repo_arg],
        &[
            ("PATH", &path),
            ("HARPE_GH_FIXTURE", fixture.to_str().expect("fixture")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
        ],
    );
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-pulls li a",
        "--expect-text",
        "PR #12 uno",
        "--expect-text",
        "issue #40 dos",
        "--expect-hidden",
        "#github-lists-note",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);

    // A row `ok` with `issues_error` keeps its `pulls_truncated` note too:
    // the issues note and the PRs note are computed independently.
    let mut lists: serde_json::Value = serde_json::from_str(&support::lists(
        "p0",
        &[(12, "uno", false), (9, "otro", true)],
        12,
        &[(40, "tres")],
        3,
    ))
    .expect("lists");
    lists["errors"] = serde_json::json!([
        {"type": "RATE_LIMITED", "path": ["p0", "issues"], "message": "tarde"}
    ]);
    let fixture = support::fixture("home-lists-error-note.json", &lists.to_string());
    let bucket = git_bucket("github-lists-error-note");
    let repo = bucket.join("repo");
    git_init(&repo);
    add_remote(&repo, "https://github.com/o/r.git");
    let repo_arg = repo.to_string_lossy().to_string();
    let path = support::path_with_stub();
    let log = support::log_for("home-lists-error-note");
    let sandbox = Sandbox::start_env(
        "github-lists-error-note-ui",
        false,
        &["--allow-github", "--project", &repo_arg],
        &[
            ("PATH", &path),
            ("HARPE_GH_FIXTURE", fixture.to_str().expect("fixture")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
        ],
    );
    let output = sandbox.check(&[
        "--wait-selector",
        "#github-pulls li a",
        "--expect-visible",
        "#github-lists-note",
        "--expect-text",
        "PR #12 uno",
        "--expect-text",
        "PR #9 (borrador) otro",
        "--expect-text",
        "issues rate · ",
        "--expect-text",
        "PRs 2 de 12",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-13: a failed run is one bounded line (`sin dato`), an install or permission
/// problem keeps its own words, and the page still fits at 390 px.
#[test]
fn home_github_errors_are_quiet_and_bounded() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let bucket = git_bucket("github-bad");
    let repo = bucket.join("repo");
    git_init(&repo);
    add_remote(&repo, "https://github.com/o/r.git");
    let repo_arg = repo.to_string_lossy().to_string();

    // A body that cannot be read is `sin dato`, never a page error.
    let broken = support::fixture("home-bad.json", "{roto");
    let path = support::path_with_stub();
    let log = support::log_for("home-bad");
    let sandbox = Sandbox::start_env(
        "github-bad",
        false,
        &["--allow-github", "--project", &repo_arg],
        &[
            ("PATH", &path),
            ("HARPE_GH_FIXTURE", broken.to_str().expect("fixture")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
        ],
    );
    let output = sandbox.check(&[
        "--wait-text",
        "sin dato",
        "--expect-selector",
        "#projects-github",
        "--expect-text",
        "sin dato",
    ]);
    assert_ok(&output);
    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--wait-selector",
        "#tree",
        "--expect-selector",
        "#projects-github",
        "--expect-text",
        "sin dato",
    ]);
    assert_ok(&output);

    // A repository GitHub refuses keeps its own word, in the muted bad colour.
    let denied = support::fixture(
        "home-denied.json",
        &support::partial(&[], &[("p0", "NOT_FOUND")]),
    );
    let path = support::path_with_stub();
    let log = support::log_for("home-denied");
    let sandbox = Sandbox::start_env(
        "github-denied",
        false,
        &["--allow-github", "--project", &repo_arg],
        &[
            ("PATH", &path),
            ("HARPE_GH_FIXTURE", denied.to_str().expect("fixture")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
            ("HARPE_GH_EXIT", "1"),
        ],
    );
    let output = sandbox.check(&[
        "--wait-text",
        "sin permiso",
        "--expect-selector",
        "#projects-github.bad",
        "--expect-text",
        "sin permiso",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// Starts one sandbox for a GitHub line and checks the expected word once.
fn github_text_check(
    label: &str,
    repo_arg: &str,
    path: &str,
    body: &str,
    exit: &str,
    want: &str,
    bad: bool,
) {
    let fixture = support::fixture(&format!("home-{label}.json"), body);
    let log = support::log_for(&format!("home-{label}"));
    let sandbox = Sandbox::start_env(
        &format!("github-{label}"),
        false,
        &["--allow-github", "--project", repo_arg],
        &[
            ("PATH", path),
            ("HARPE_GH_FIXTURE", fixture.to_str().expect("fixture")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
            ("HARPE_GH_EXIT", exit),
        ],
    );
    let mut args = vec![
        "--wait-text",
        want,
        "--expect-selector",
        "#projects-github:not([hidden])",
        "--expect-text",
        want,
    ];
    if bad {
        args.push("--expect-selector");
        args.push("#projects-github.bad");
    }
    let output = sandbox.check(&args);
    assert_ok(&output);
}

/// AC-13: the header texts are fixed: `sin PR`, `(borrador)`, and the words of
/// a missing install, a missing session and a rate limit.
#[test]
fn home_github_texts_cover_the_states() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let bucket = git_bucket("github-texts");
    let repo = bucket.join("repo");
    git_init(&repo);
    add_remote(&repo, "https://github.com/o/r.git");
    let repo_arg = repo.to_string_lossy().to_string();
    let path = support::path_with_stub();

    github_text_check(
        "sin-checks",
        &repo_arg,
        &path,
        &support::pr_without_checks(&[("p0", 12)]),
        "0",
        "PR #12 · sin checks · sin revisión",
        false,
    );
    github_text_check(
        "sin-pr",
        &repo_arg,
        &path,
        &support::no_pr(&["p0"]),
        "0",
        "sin PR",
        false,
    );
    github_text_check(
        "borrador",
        &repo_arg,
        &path,
        &support::batch(&[("p0", 12, "en curso", true, "APPROVED", "SUCCESS")]),
        "0",
        "PR #12 (borrador) · checks ok · aprobado",
        false,
    );
    let no_gh = support::path_without_gh();
    github_text_check(
        "sin-gh",
        &repo_arg,
        &no_gh,
        &support::batch(&[]),
        "0",
        "sin gh",
        false,
    );
    github_text_check(
        "sin-sesion",
        &repo_arg,
        &path,
        &support::batch(&[]),
        "4",
        "sin sesión",
        false,
    );
    github_text_check(
        "rate",
        &repo_arg,
        &path,
        &support::partial(&[], &[("p0", "RATE_LIMITED")]),
        "1",
        "rate",
        true,
    );
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-12: the header follows the active project at once (no poll), closes
/// without a foreign PR, and only shows the separator when both lines exist.
#[test]
fn home_the_header_follows_the_active_project() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let bucket = git_bucket("github-active");
    let a = bucket.join("a");
    let b = bucket.join("b");
    git_init(&a);
    add_remote(&a, "https://github.com/o/a.git");
    git_init(&b);
    add_remote(&b, "https://github.com/o/b.git");
    let a_arg = a.to_string_lossy().to_string();
    let b_arg = b.to_string_lossy().to_string();
    let fixture = support::fixture(
        "home-active.json",
        &support::batch(&[
            ("p0", 11, "uno", false, "APPROVED", "SUCCESS"),
            ("p1", 12, "dos", true, "CHANGES_REQUESTED", "FAILURE"),
        ]),
    );
    let path = support::path_with_stub();
    let log = support::log_for("home-active");
    let sandbox = Sandbox::start_env(
        "github-active",
        false,
        &["--allow-github", "--project", &a_arg, "--project", &b_arg],
        &[
            ("PATH", &path),
            ("HARPE_GH_FIXTURE", fixture.to_str().expect("fixture")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
        ],
    );
    // Two projects with a PR each: with no active one the header stays quiet.
    let output = sandbox.check(&[
        "--wait-text",
        "PR #11",
        "--expect-hidden",
        "#projects-github",
        "--expect-hidden",
        "#projects-git-sep",
    ]);
    assert_ok(&output);
    // Clicking A paints A's PR and the separator at once: the poll is 15 s.
    let output = sandbox.check(&[
        "--wait-text",
        "PR #12",
        "--click",
        "#tree li:nth-child(1) > button",
        "--expect-selector",
        "#projects-github[title=\"#11 uno\"]",
        "--expect-visible",
        "#projects-git-sep",
    ]);
    assert_ok(&output);
    // Clicking B moves the line to B without waiting for the poll.
    let output = sandbox.check(&[
        "--wait-text",
        "PR #12",
        "--click",
        "#tree li:nth-child(2) > button",
        "--expect-selector",
        "#projects-github[title=\"#12 dos\"]",
    ]);
    assert_ok(&output);
    // Closing the active project leaves no foreign PR in the header.
    let output = sandbox.check(&[
        "--wait-text",
        "PR #11",
        "--click",
        "#tree li:nth-child(1) > button",
        "--click",
        "#tree li:nth-child(1) > button",
        "--expect-hidden",
        "#projects-github",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-8: a change in the PR reaches the line at the poll plus cache pace, and
/// the inbox title stays where it was; the switch sits in the header.
#[test]
fn home_the_pr_line_follows_a_change_without_moving_the_title() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let bucket = git_bucket("github-change");
    let repo = bucket.join("repo");
    git_init(&repo);
    add_remote(&repo, "https://github.com/o/r.git");
    let repo_arg = repo.to_string_lossy().to_string();
    let fixture = support::fixture(
        "home-change.json",
        &support::batch(&[("p0", 12, "uno", false, "APPROVED", "SUCCESS")]),
    );
    let path = support::path_with_stub();
    let log = support::log_for("home-change");
    let sandbox = Sandbox::start_env(
        "github-change",
        false,
        &["--allow-github", "--project", &repo_arg],
        &[
            ("PATH", &path),
            ("HARPE_GH_FIXTURE", fixture.to_str().expect("fixture")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
        ],
    );
    let dir = sandbox.root.join(".harpe");
    let url = sandbox.home();
    let child = harpe()
        .args([
            "browser",
            "check",
            "--url",
            url.as_str(),
            "--dir",
            dir.to_str().expect("dir"),
            "--timeout",
            "150",
            "--json",
            // The line only moves when the cached answer expires and the poll
            // asks again; the title has nothing to do with the PR.
            "--wait-text",
            "PR #12 · checks fallan",
            "--expect-text",
            "PR #12 · checks fallan",
            "--expect-title",
            "harpe · home",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .expect("harpe");
    // Wait for the first `gh` run (the old state is already cached), then make
    // the fixture report a failure.
    let deadline = Instant::now() + Duration::from_secs(45);
    while support::calls(&log) == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(support::calls(&log) >= 1, "la primera lectura no llegó");
    support::fixture(
        "home-change.json",
        &support::batch(&[("p0", 12, "uno", false, "APPROVED", "FAILURE")]),
    );
    let output = child.wait_with_output().expect("harpe");
    assert_ok(&output);

    // 390 px with the switch in the header: still visible, nothing else moves.
    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--wait-selector",
        "#inbox-notify",
        "--expect-visible",
        "header.top #inbox-notify",
        "--expect-text",
        "PR #12 · checks fallan",
    ]);
    assert_ok(&output);
    let _ = fs::remove_dir_all(&bucket);
}

/// A program that declares `blocked` with a kind and a message and stays
/// alive: the page has something to mark while the check runs.
fn declared_command() -> Vec<String> {
    #[cfg(windows)]
    {
        let script = r#"
$e = [string][char]27
[Console]::Write($e + ']7501;state=blocked:kind=permission:msg=SG9sYQ' + $e + '\')
Start-Sleep -Seconds 120
"#;
        vec![
            "powershell".to_owned(),
            "-NoProfile".to_owned(),
            "-Command".to_owned(),
            script.to_owned(),
        ]
    }
    #[cfg(not(windows))]
    {
        let script =
            "printf '\\033]7501;state=blocked:kind=permission:msg=SG9sYQ\\033\\\\'; sleep 120";
        vec!["/bin/sh".to_owned(), "-c".to_owned(), script.to_owned()]
    }
}

/// AC-11: the session row marks a declared status, the tooltip carries kind,
/// message and age, the inbox shows `bloqueo` and the title counts it.
#[test]
fn home_shows_the_declared_mark_and_the_blocked_reason() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let sandbox = Sandbox::start("declared", true, &[]);
    sandbox.open_command(&declared_command());
    let output = sandbox.check(&[
        "--wait-selector",
        "#sessions button[title*=\"Hola\"]",
        "--expect-text",
        "declarado",
        "--expect-text",
        "bloqueo",
        "--expect-selector",
        "#sessions button[title*=\"permission\"]",
        "--expect-selector",
        "#sessions button[title*=\"hace \"]",
        "--expect-title",
        "(1) harpe · home",
    ]);
    assert_ok(&output);

    // 390 px: the row still fits and the page keeps the count.
    let output = sandbox.check(&[
        "--viewport",
        "390x844",
        "--wait-selector",
        "#sessions button[title*=\"Hola\"]",
        "--expect-text",
        "declarado",
        "--expect-title",
        "(1) harpe · home",
    ]);
    assert_ok(&output);
}

//! The read-only shell over a real daemon: URL, token, JSON and no writes.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn harpe() -> Command {
    Command::new(env!("CARGO_BIN_EXE_harpe"))
}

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
            "harpe-serve-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(path.join(".harpe")).expect("temp");
        fs::write(path.join("memo.txt"), "sin secretos\n").expect("seed");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct Harness {
    dir: TempDir,
    daemon: Option<Child>,
    serve: Option<Child>,
    pipe: String,
    port: u16,
}

impl Harness {
    fn start(label: &str) -> Self {
        let dir = TempDir::new(label);
        // Short on purpose: on Unix the pipe maps to `$TMPDIR/harpe-<name>.sock`
        // and `sun_path` is only 104 bytes on macOS.
        static NEXT_PIPE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let id = NEXT_PIPE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let pipe = format!(r"\\.\pipe\harpe-sv{}-{id}", std::process::id());
        let daemon = harpe()
            .args(["server", "serve", "--pipe", &pipe])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("daemon");
        wait_for_pipe(&pipe);

        let mut serve = harpe()
            .current_dir(&dir.path)
            .args([
                "serve",
                "--pipe",
                &pipe,
                "--dir",
                dir.path.join(".harpe").to_str().expect("dir"),
                "--token",
                "test-token",
                "--port",
                "0",
            ])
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
            dir,
            daemon: Some(daemon),
            serve: Some(serve),
            pipe,
            port,
        }
    }

    fn open_session(&self) {
        #[cfg(windows)]
        let command = vec![
            "cmd.exe".to_owned(),
            "/c".to_owned(),
            "ping".to_owned(),
            "-n".to_owned(),
            "20".to_owned(),
            "127.0.0.1".to_owned(),
        ];
        #[cfg(not(windows))]
        let command = vec!["sleep".to_owned(), "20".to_owned()];
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime
            .block_on(harpe_server::client::new(
                &self.pipe,
                &command,
                None,
                None,
                Some(&self.dir.path),
            ))
            .expect("new session");
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
    ) -> (u16, String, Vec<u8>) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
            self.port
        );
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        request.push_str("\r\n");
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
        (status, head, raw[split..].to_vec())
    }

    fn get(&self, path: &str, bearer: Option<&str>) -> (u16, Vec<u8>) {
        let mut headers = Vec::new();
        if let Some(token) = bearer {
            headers.push(("Authorization", format!("Bearer {token}")));
        }
        let owned: Vec<(&str, &str)> = headers
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let (status, _, body) = self.request("GET", path, &owned);
        (status, body)
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.serve.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.stop();
    }
}

fn git_in(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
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

fn digest(root: &Path) -> Vec<u8> {
    fn walk(dir: &Path, out: &mut Vec<u8>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .expect("read")
            .map(|entry| entry.expect("entry").path())
            .collect();
        entries.sort();
        for path in entries {
            // A read-only `git status` still refreshes `.git/index`, so that
            // directory changes on its own; this check is about project files.
            if path.file_name().is_some_and(|name| name == ".git") {
                continue;
            }
            out.extend_from_slice(path.to_string_lossy().as_bytes());
            if path.is_dir() {
                walk(&path, out);
            } else {
                out.extend_from_slice(&fs::read(&path).expect("file"));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

#[test]
fn state_is_json_with_the_real_daemon() {
    let mut harness = Harness::start("state");
    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["schema"], "harpe-web/v1");
    assert_eq!(value["daemon"]["ok"], true);
    assert!(value["workspaces"].is_array());
    assert!(value["loose"].is_array());
    assert!(value["generated_at"].as_u64().unwrap_or(0) > 0);
    assert!(!String::from_utf8_lossy(&body).contains("test-token"));
    harness.stop();
}

#[test]
fn providers_detect_is_read_only_and_needs_the_token() {
    let mut harness = Harness::start("detect");
    let (status, _) = harness.get("/api/providers/detect", None);
    assert_eq!(status, 401);

    let (status, body) = harness.get("/api/providers/detect", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["schema"], "harpe-providers-detect/v1");
    assert!(value["runtimes"].is_array());
    // A failed probe is 200 with the error, never a 500.
    if let Some(error) = value.get("error") {
        assert!(error.is_string());
        assert!(value["runtimes"].as_array().expect("array").is_empty());
    }

    let (status, _, _) = harness.request(
        "POST",
        "/api/providers/detect",
        &[("Authorization", "Bearer test-token")],
    );
    assert_eq!(status, 405, "la ruta sólo lee");

    let (status, html) = harness.get("/config", Some("test-token"));
    assert_eq!(status, 200);
    let html = String::from_utf8_lossy(&html);
    assert!(html.contains("detect-panel"), "{html}");
    assert!(html.contains("modelos locales detectados"), "{html}");

    let (status, js) = harness.get("/config.js", Some("test-token"));
    assert_eq!(status, 200);
    let js = String::from_utf8_lossy(&js);
    assert!(js.contains("/api/providers/detect"), "{js}");
    assert!(js.contains("composeProvider"), "{js}");
    harness.stop();
}

#[test]
fn without_a_token_the_shell_is_unauthorized() {
    let mut harness = Harness::start("auth");
    let (status, body) = harness.get("/api/state", None);
    assert_eq!(status, 401);
    assert!(String::from_utf8_lossy(&body).contains("token"));

    let (status, _) = harness.get("/api/state", Some("wrong"));
    assert_eq!(status, 401);

    let (status, _) = harness.get("/api/health", Some("test-token"));
    assert_eq!(status, 200);

    let (status, html) = harness.get("/", Some("test-token"));
    assert_eq!(status, 200);
    let html = String::from_utf8_lossy(&html);
    assert!(html.contains("<noscript>"), "{html}");
    assert!(html.contains("app.js"), "{html}");

    // Only GET/HEAD; a foreign Origin is refused even with a valid token.
    let (status, _, _) = harness.request(
        "POST",
        "/api/state",
        &[("Authorization", "Bearer test-token")],
    );
    assert_eq!(status, 405);
    let (status, _, _) = harness.request(
        "GET",
        "/api/state",
        &[
            ("Authorization", "Bearer test-token"),
            ("Origin", "http://127.0.0.1:1"),
        ],
    );
    assert_eq!(status, 403);
    let (status, head, body) =
        harness.request("HEAD", "/", &[("Authorization", "Bearer test-token")]);
    assert_eq!(status, 200);
    assert!(body.is_empty(), "HEAD must not carry a body");
    assert!(head.contains("content-security-policy"), "{head}");

    // `?t=` logs in once and redirects with an HttpOnly cookie.
    let (status, head, _) = harness.request("GET", "/?t=test-token", &[]);
    assert_eq!(status, 302, "{head}");
    assert!(
        head.contains("set-cookie: harpe_session=test-token"),
        "{head}"
    );
    assert!(head.contains("httponly"), "{head}");
    let (status, _, _) = harness.request(
        "GET",
        "/api/state",
        &[("Cookie", "harpe_session=test-token")],
    );
    assert_eq!(status, 200);
    harness.stop();
}

#[test]
fn the_project_is_not_modified_by_reading() {
    let mut harness = Harness::start("readonly");
    git_in(&harness.dir.path, &["init", "-q"]);
    git_in(&harness.dir.path, &["add", "-A"]);
    git_in(
        &harness.dir.path,
        &[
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
        ],
    );
    fs::write(harness.dir.path.join("memo.txt"), "cambio\n").expect("edit");

    let before = digest(&harness.dir.path);
    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert!(value["loose"].is_array());
    let (status, _) = harness.get("/", Some("test-token"));
    assert_eq!(status, 200);
    let (status, _) = harness.get("/api/providers/detect", Some("test-token"));
    assert_eq!(status, 200);
    assert_eq!(
        digest(&harness.dir.path),
        before,
        "reading wrote files (including .git/index)"
    );
    harness.stop();
}

#[test]
fn a_stale_cookie_does_not_lock_out_a_new_token() {
    let mut harness = Harness::start("stale");
    let (status, head, _) = harness.request(
        "GET",
        "/?t=test-token",
        &[("Cookie", "harpe_session=old-token")],
    );
    assert_eq!(status, 302, "{head}");
    assert!(
        head.contains("set-cookie: harpe_session=test-token"),
        "{head}"
    );

    let port = harness.port;
    let (status, _, _) = harness.request(
        "GET",
        "/api/state",
        &[
            ("Authorization", "Bearer test-token"),
            ("Origin", &format!("http://localhost:{port}")),
        ],
    );
    assert_eq!(status, 200);
    harness.stop();
}

#[test]
fn an_empty_token_is_a_startup_error() {
    let mut child = harpe()
        .args(["serve", "--token", "", "--port", "0"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("serve");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait().expect("status") {
            assert!(!status.success());
            let mut stderr = String::new();
            child
                .stderr
                .take()
                .expect("stderr")
                .read_to_string(&mut stderr)
                .expect("read");
            assert!(stderr.contains("--token no puede estar vacío"), "{stderr}");
            return;
        }
        assert!(
            Instant::now() < deadline,
            "serve did not reject an empty token"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn closing_serve_releases_the_port() {
    let mut harness = Harness::start("port");
    let port = harness.port;
    harness.stop();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return;
        }
        assert!(Instant::now() < deadline, "port {port} still bound");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn security_headers_and_no_store_are_present() {
    let mut harness = Harness::start("headers");
    let (_, html_head, _) = harness.request("GET", "/", &[("Authorization", "Bearer test-token")]);
    assert!(html_head.contains("content-security-policy"), "{html_head}");
    assert!(
        html_head.contains("referrer-policy: no-referrer"),
        "{html_head}"
    );
    assert!(
        html_head.contains("x-content-type-options: nosniff"),
        "{html_head}"
    );
    let (_, api_head, _) = harness.request(
        "GET",
        "/api/state",
        &[("Authorization", "Bearer test-token")],
    );
    assert!(api_head.contains("cache-control: no-store"), "{api_head}");
    harness.stop();
}

#[test]
fn assets_are_embedded_and_self_contained() {
    let mut harness = Harness::start("assets");
    let (status, _, js) =
        harness.request("GET", "/app.js", &[("Authorization", "Bearer test-token")]);
    assert_eq!(status, 200);
    let js = String::from_utf8_lossy(&js);
    assert!(js.contains("/api/state"), "{js}");
    assert!(!js.contains("http://"), "{js}");
    let (status, _, css) =
        harness.request("GET", "/app.css", &[("Authorization", "Bearer test-token")]);
    assert_eq!(status, 200);
    assert!(String::from_utf8_lossy(&css).contains("@media"));
    harness.stop();
}

#[test]
fn state_carries_the_new_sections_even_without_sessions() {
    let mut harness = Harness::start("sections");
    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert!(value["inbox"].is_array(), "{value}");
    assert!(value["partial"].is_boolean(), "{value}");
    assert!(value["partial_reason"].is_null() || value["partial_reason"].is_string());
    harness.stop();
}

#[test]
fn health_names_the_wire_protocol() {
    let mut harness = Harness::start("health");
    let (status, body) = harness.get("/api/health", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["ok"], true);
    assert_eq!(value["protocol"], 1);
    assert!(value["version"].as_str().unwrap_or("").starts_with("0."));
    harness.stop();
}

#[test]
fn a_real_session_carries_diff_routing_and_inbox() {
    let mut harness = Harness::start("live");
    git_in(&harness.dir.path, &["init", "-q"]);
    git_in(&harness.dir.path, &["add", "-A"]);
    git_in(
        &harness.dir.path,
        &[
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
        ],
    );
    fs::write(harness.dir.path.join("memo.txt"), "cambio\n").expect("edit");
    harness.open_session();

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut found = None;
    while Instant::now() < deadline {
        let (status, body) = harness.get("/api/state", Some("test-token"));
        if status == 200 {
            let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
            let mut all: Vec<serde_json::Value> =
                value["loose"].as_array().cloned().unwrap_or_default();
            if let Some(workspaces) = value["workspaces"].as_array() {
                for workspace in workspaces {
                    for tab in workspace["tabs"].as_array().into_iter().flatten() {
                        all.extend(tab["sessions"].as_array().cloned().unwrap_or_default());
                    }
                }
            }
            if let Some(session) = all.into_iter().find(|session| session["diff"].is_object()) {
                found = Some((value, session));
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let (value, session) = found.expect("a listed session");
    assert_eq!(session["diff"]["available"], true, "{session}");
    assert!(
        session["diff"]["files"].as_u64().unwrap_or(0) >= 1,
        "{session}"
    );
    assert!(session["routing"].is_object(), "{session}");
    assert!(value["inbox"].is_array(), "{value}");
    harness.stop();
}

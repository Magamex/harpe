//! `/workspace`: token, strict CSP, embedded assets and the shared WS client.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use harpe_tui::serve::ws::{WsCounters, MAX_CONNECTIONS, MAX_PER_SESSION};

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
            "harpe-workspace-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(path.join(".harpe")).expect("temp");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct Serve {
    child: Child,
    temp: TempDir,
    port: u16,
}

impl Serve {
    fn start(label: &str) -> Self {
        let temp = TempDir::new(label);
        let mut child = Command::new(env!("CARGO_BIN_EXE_harpe"))
            .current_dir(&temp.path)
            .args([
                "serve",
                "--dir",
                ".harpe",
                "--token",
                "test-token",
                "--port",
                "0",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("serve");
        let stdout = child.stdout.take().expect("stdout");
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(stdout).read_line(&mut line);
            let _ = sender.send(line);
        });
        let line = receiver.recv_timeout(Duration::from_secs(15)).expect("URL");
        let port = line
            .trim()
            .split("127.0.0.1:")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .and_then(|port| port.parse().ok())
            .unwrap_or_else(|| panic!("unexpected URL: {line:?}"));
        Self { child, temp, port }
    }

    fn get(&self, path: &str, token: Option<&str>) -> (u16, String, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut request = format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
            self.port
        );
        if let Some(token) = token {
            request.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        request.push_str("\r\n");
        stream.write_all(request.as_bytes()).expect("write");
        let mut raw = Vec::new();
        let _ = stream.read_to_end(&mut raw);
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
            head,
            String::from_utf8_lossy(&raw[split..]).into_owned(),
        )
    }
}

impl Drop for Serve {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = self.temp.path;
    }
}

#[test]
fn workspace_requires_the_token_and_serves_the_strict_csp() {
    let serve = Serve::start("auth");
    let (status, _, _) = serve.get("/workspace", None);
    assert_eq!(status, 401);
    let (status, head, body) = serve.get("/workspace", Some("test-token"));
    assert_eq!(status, 200);
    assert!(body.contains("/workspace.js"), "{body}");
    assert!(body.contains("/terminal-core.js"), "{body}");
    assert!(body.contains("<noscript>"), "{body}");
    assert!(head.contains("style-src 'self' 'unsafe-inline'"), "{head}");
    assert!(
        !head.contains("script-src 'self' 'unsafe-inline'"),
        "{head}"
    );
    assert!(!head.contains("unsafe-eval"), "{head}");
    assert!(head.contains("referrer-policy: no-referrer"), "{head}");
    for path in ["/", "/terminal"] {
        let (status, strict, _) = serve.get(path, Some("test-token"));
        assert_eq!(status, 200, "{path}");
        assert!(!strict.contains("unsafe-inline"), "{path}: {strict}");
        assert!(!strict.contains("unsafe-eval"), "{path}: {strict}");
    }
}

#[test]
fn the_workspace_assets_exist_and_have_no_external_code() {
    let serve = Serve::start("assets");
    for (path, marker) in [
        ("/workspace.css", ".layer"),
        ("/workspace.js", "harpe-web-layout/v1"),
        ("/terminal-core.js", "HarpeTerminal"),
    ] {
        let (status, _, body) = serve.get(path, Some("test-token"));
        assert_eq!(status, 200, "{path}");
        assert!(body.contains(marker), "{path}: {body}");
        for forbidden in ["eval(", "new Function", "http://", "https://"] {
            assert!(!body.contains(forbidden), "{path} has {forbidden}");
        }
        if path == "/workspace.js" {
            for marker in [
                "await loadState()",
                "applyFit(false)",
                "sin sesión libre para otra capa",
                "esa sesión ya está en otra capa",
                "displayName",
                "function refreshCommands",
                "formOpen",
                "event.target.closest(\"button, select, a, input, textarea\")",
            ] {
                assert!(body.contains(marker), "{marker}");
            }
        }
    }
}

#[test]
fn terminal_still_points_to_the_shared_client_and_the_workspace() {
    let serve = Serve::start("terminal");
    let (status, _, body) = serve.get("/terminal", Some("test-token"));
    assert_eq!(status, 200);
    assert!(body.contains("/terminal-core.js"), "{body}");
    assert!(body.contains("/workspace"), "{body}");
    let (status, _, terminal_js) = serve.get("/terminal.js", Some("test-token"));
    assert_eq!(status, 200);
    assert!(terminal_js.contains("HarpeTerminal"), "{terminal_js}");
    assert!(
        !terminal_js.contains("new WebSocket"),
        "WS lives in the core now"
    );
}

#[test]
fn websockets_are_capped_at_eight_total_and_two_per_session() {
    assert_eq!(MAX_CONNECTIONS, 8);
    assert_eq!(MAX_PER_SESSION, 2);
    let mut counters = WsCounters::default();
    assert!(counters.acquire("a"));
    assert!(counters.acquire("a"));
    assert!(!counters.acquire("a"), "third on one session");
    for id in ["b", "c", "d", "e", "f", "g"] {
        assert!(counters.acquire(id));
    }
    assert!(!counters.acquire("h"), "ninth total");
}

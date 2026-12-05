//! `/browser`, `/api/browser` and the bounded `/evidence/browser` route.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
            "harpe-browser-ui-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(path.join(".harpe")).expect("temp");
        Self { path }
    }

    fn dir(&self) -> PathBuf {
        self.path.join(".harpe")
    }

    fn root(&self) -> PathBuf {
        self.dir().join("evidence").join("browser")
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
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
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

    fn request(&self, method: &str, path: &str, token: Option<&str>) -> (u16, String, Vec<u8>) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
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
        (status, head, raw[split..].to_vec())
    }
}

impl Drop for Serve {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn evidence(candidate: &str, at: &str, ok: bool, title: &str) -> Value {
    serde_json::json!({
        "schema": "harpe-evidence-browser/v1",
        "at": at,
        "url": "http://127.0.0.1:8080/login?secret=1#frag",
        "final_url": "http://127.0.0.1:8080/login",
        "title": title,
        "viewport": { "w": 1280, "h": 800 },
        "browser": { "name": "msedge", "version": "1" },
        "candidate": candidate,
        "stale": false,
        "ok": ok,
        "duration_ms": 1,
        "checks": [],
        "console": [{ "type": "error", "text": "boom" }],
        "network": [{ "method": "GET", "status": 200, "host": "127.0.0.1", "path": "/login" }],
        "screenshot": "20261205-110000-abcdef12.png",
        "ignored_console": false,
        "problems": []
    })
}

fn write_evidence(serve: &Serve, name: &str, value: &Value) {
    let root = serve.temp.root();
    fs::create_dir_all(&root).expect("root");
    fs::write(root.join(name), serde_json::to_string(value).expect("json")).expect("evidence");
}

#[test]
fn api_browser_needs_a_token_lists_newest_and_hides_bodies() {
    let serve = Serve::start("api");
    let (status, _, _) = serve.request("GET", "/api/browser", None);
    assert_eq!(status, 401);

    write_evidence(
        &serve,
        "20261205-100000-11111111.json",
        &evidence(
            "a".repeat(64).as_str(),
            "2026-12-05T10:00:00Z",
            false,
            "Old",
        ),
    );
    write_evidence(
        &serve,
        "20261205-110000-22222222.json",
        &evidence(
            "b".repeat(64).as_str(),
            "2026-12-05T11:00:00Z",
            true,
            "Login",
        ),
    );
    fs::write(serve.temp.root().join("broken.json"), "{").expect("broken");

    let (status, _, body) = serve.request("GET", "/api/browser", Some("test-token"));
    assert_eq!(status, 200);
    let text = String::from_utf8(body).expect("utf8");
    assert!(!text.contains("console"), "{text}");
    assert!(!text.contains("network"), "{text}");
    assert!(!text.contains("boom"), "{text}");
    let value: Value = serde_json::from_str(&text).expect("json");
    let rows = value["evidence"].as_array().expect("evidence");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["title"], "Login");
    assert_eq!(rows[0]["file"], "20261205-110000-22222222.json");
    assert_eq!(rows[1]["title"], "Old");
    assert_eq!(rows[0]["host"], "127.0.0.1");
    assert_eq!(rows[0]["ok"], true);
    assert_eq!(rows[0]["screenshot"], "20261205-110000-abcdef12.png");
    assert!(!value["warnings"].as_array().expect("warnings").is_empty());
}

#[test]
fn the_browser_page_is_authenticated_and_strict() {
    let serve = Serve::start("page");
    let (status, _, _) = serve.request("GET", "/browser", None);
    assert_eq!(status, 401);
    let (status, head, body) = serve.request("GET", "/browser", Some("test-token"));
    assert_eq!(status, 200);
    let page = String::from_utf8(body).expect("utf8");
    assert!(page.contains("/browser.js"), "{page}");
    assert!(page.contains("/browser.css"), "{page}");
    assert!(page.contains("id=\"list\""), "{page}");
    assert!(head.contains("content-security-policy"), "{head}");
    assert!(!head.contains("unsafe-inline"), "{head}");
    assert!(head.contains("x-content-type-options: nosniff"), "{head}");

    let (status, _, body) = serve.request("GET", "/browser.js", Some("test-token"));
    assert_eq!(status, 200);
    let js = String::from_utf8(body).expect("utf8");
    assert!(js.contains("/evidence/browser/"), "{js}");
    assert!(js.contains("/api/browser"), "{js}");
}

#[test]
fn evidence_route_serves_only_strict_names_and_rejects_traversal() {
    let serve = Serve::start("files");
    write_evidence(
        &serve,
        "20261205-100000-abcdef12.json",
        &evidence(
            "a".repeat(64).as_str(),
            "2026-12-05T10:00:00Z",
            true,
            "Login",
        ),
    );
    let root = serve.temp.root();
    fs::write(root.join("20261205-100000-abcdef12.png"), b"\x89PNG").expect("png");

    let (status, head, body) = serve.request(
        "GET",
        "/evidence/browser/20261205-100000-abcdef12.json",
        Some("test-token"),
    );
    assert_eq!(status, 200);
    assert!(head.contains("content-type: application/json"), "{head}");
    assert!(head.contains("cache-control: no-store"), "{head}");
    let _: Value = serde_json::from_slice(&body).expect("json");

    let (status, head, _) = serve.request(
        "GET",
        "/evidence/browser/20261205-100000-abcdef12.png",
        Some("test-token"),
    );
    assert_eq!(status, 200);
    assert!(head.contains("content-type: image/png"), "{head}");

    for name in [
        "../20261205-100000-abcdef12.json",
        "20261205-100000-abcdef12.txt",
        "20261205-10000-abcdef12.json",
        "20261205-100000-ABCDEF12.json",
    ] {
        let path = format!("/evidence/browser/{name}");
        let (status, _, _) = serve.request("GET", &path, Some("test-token"));
        assert_eq!(status, 404, "{name}");
    }

    // A valid name that is a symlink to a file outside the evidence root is
    // rejected even when the link target exists.
    let outside = serve.temp.path.join("outside.json");
    fs::write(&outside, b"{}").expect("outside");
    let link = root.join("20261205-100000-deadbeef.json");
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(&outside, &link).is_ok();
    #[cfg(not(windows))]
    let made = std::os::unix::fs::symlink(&outside, &link).is_ok();
    if made {
        let (status, _, _) = serve.request(
            "GET",
            "/evidence/browser/20261205-100000-deadbeef.json",
            Some("test-token"),
        );
        assert_eq!(status, 404);
    }
}

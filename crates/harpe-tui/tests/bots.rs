//! Declared bots: schema, provider/cwd validation, list and a real manual start.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use harpe_server::session::SessionInfo;
use harpe_tui::bots::BotsConfig;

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
            "harpe-bots-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(path.join(".harpe")).expect("temp");
        fs::create_dir_all(path.join("sub")).expect("sub");
        Self { path }
    }

    fn dir(&self) -> PathBuf {
        self.path.join(".harpe")
    }
}

struct Harness {
    daemon: Child,
    serve: Child,
    temp: TempDir,
    pipe: String,
    port: u16,
}

/// A short name keeps the derived Unix socket under `sun_path` (104 bytes on
/// macOS): `socket_path` prefixes `harpe-` and the temporary directory is long.
fn short_pipe() -> String {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!(r"\\.\pipe\harpe-b{}-{id}", std::process::id())
}

impl Harness {
    fn start(label: &str, allow_start: bool) -> Self {
        let temp = TempDir::new(label);
        let pipe = short_pipe();
        let daemon = Command::new(env!("CARGO_BIN_EXE_harpe"))
            .args(["server", "serve", "--pipe", &pipe])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("daemon");
        wait_for_pipe(&pipe);

        let mut args = vec![
            "serve".to_owned(),
            "--pipe".to_owned(),
            pipe.clone(),
            "--dir".to_owned(),
            ".harpe".to_owned(),
            "--token".to_owned(),
            "test-token".to_owned(),
            "--port".to_owned(),
            "0".to_owned(),
        ];
        if allow_start {
            args.push("--allow-start".to_owned());
        }
        let mut serve = Command::new(env!("CARGO_BIN_EXE_harpe"))
            .current_dir(&temp.path)
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("serve");
        let stdout = serve.stdout.take().expect("stdout");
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
        Self {
            daemon,
            serve,
            temp,
            pipe,
            port,
        }
    }

    fn dir(&self) -> PathBuf {
        self.temp.dir()
    }

    fn repo(&self) -> &Path {
        &self.temp.path
    }

    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        origin: Option<&str>,
        body: Option<&str>,
    ) -> (u16, String) {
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
        if let Some(origin) = origin {
            request.push_str(&format!("Origin: {origin}\r\n"));
        }
        if let Some(body) = body {
            request.push_str("Content-Type: application/json\r\n");
            request.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        request.push_str("\r\n");
        if let Some(body) = body {
            request.push_str(body);
        }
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
        (status, String::from_utf8_lossy(&raw[split..]).into_owned())
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = self.serve.kill();
        let _ = self.serve.wait();
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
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

fn sessions(pipe: &str) -> Vec<SessionInfo> {
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut client = harpe_server::client::Client::open_retry(pipe, 3)
            .await
            .expect("client");
        let response = client
            .request(harpe_server::client::request(
                "session.list",
                serde_json::json!({}),
            ))
            .await
            .expect("list");
        serde_json::from_value(response).expect("sessions")
    })
}

fn write_bots(dir: &Path, body: &str) {
    fs::write(dir.join("bots.json"), body).expect("bots.json");
}

#[test]
fn schema_accepts_and_rejects_structure() {
    let valid = r#"{"schema":"harpe-bots/v1","bots":[{"id":"reviewer","name":"Reviewer","role":"reviewer","command":"opencode","memory":true}]}"#;
    assert!(BotsConfig::parse_text(valid).is_ok());
    let duplicate = r#"{"schema":"harpe-bots/v1","bots":[{"id":"a","name":"A","role":"tester","command":"echo"},{"id":"a","name":"B","role":"tester","command":"echo"}]}"#;
    assert!(BotsConfig::parse_text(duplicate).is_err());
    let role = r#"{"schema":"harpe-bots/v1","bots":[{"id":"a","name":"A","role":"wizard","command":"echo"}]}"#;
    assert!(BotsConfig::parse_text(role).is_err());
    let control = "{\"schema\":\"harpe-bots/v1\",\"bots\":[{\"id\":\"a\",\"name\":\"A\",\"role\":\"tester\",\"command\":\"echo\\u0007\"}]}";
    assert!(BotsConfig::parse_text(control).is_err());
    let unknown = r#"{"schema":"harpe-bots/v1","bots":[],"extra":true}"#;
    assert!(BotsConfig::parse_text(unknown).is_err());
}

#[test]
fn cwd_must_exist_and_stay_inside_the_project() {
    let temp = TempDir::new("cwd");
    let body = r#"{"schema":"harpe-bots/v1","bots":[{"id":"a","name":"A","role":"tester","command":"echo","cwd":".."}]}"#;
    let config = BotsConfig::parse_text(body).expect("structural");
    assert_eq!(
        config.context_error(&temp.dir(), &temp.path, &config.bots[0]),
        Some("cwd fuera del proyecto")
    );
    let missing = r#"{"schema":"harpe-bots/v1","bots":[{"id":"a","name":"A","role":"tester","command":"echo","cwd":"no-existe"}]}"#;
    let config = BotsConfig::parse_text(missing).expect("structural");
    assert_eq!(
        config.context_error(&temp.dir(), &temp.path, &config.bots[0]),
        Some("cwd no existe")
    );

    // A junction that points outside is rejected after canonicalization. It
    // needs no administrator on Windows; if this runner cannot create one,
    // the `..` case above still covers the containment rule.
    #[cfg(windows)]
    {
        let outside = TempDir::new("cwd-outside");
        let junction = temp.path.join("escape");
        let status = Command::new("cmd.exe")
            .args([
                "/c",
                "mklink",
                "/J",
                junction.to_str().expect("junction"),
                outside.path.to_str().expect("outside"),
            ])
            .status();
        if status.is_ok_and(|status| status.success()) {
            let linked = r#"{"schema":"harpe-bots/v1","bots":[{"id":"a","name":"A","role":"tester","command":"echo","cwd":"escape"}]}"#;
            let config = BotsConfig::parse_text(linked).expect("structural");
            assert_eq!(
                config.context_error(&temp.dir(), &temp.path, &config.bots[0]),
                Some("cwd fuera del proyecto")
            );
            let _ = fs::remove_dir(&junction);
        }
    }
}

#[test]
fn provider_must_be_declared_when_present() {
    let temp = TempDir::new("provider");
    let body = r#"{"schema":"harpe-bots/v1","bots":[{"id":"a","name":"A","role":"reviewer","command":"echo","provider":"reviewer"}]}"#;
    let config = BotsConfig::parse_text(body).expect("structural");
    assert_eq!(
        config.context_error(&temp.dir(), &temp.path, &config.bots[0]),
        Some("provider desconocido")
    );
    fs::write(
        temp.dir().join("providers.json"),
        r#"{"schema":"harpe-providers/v2","roles":{"reviewer":{"kind":"vllm","model":"r"}}}"#,
    )
    .expect("providers");
    assert_eq!(
        config.context_error(&temp.dir(), &temp.path, &config.bots[0]),
        None
    );
    fs::write(temp.dir().join("providers.json"), "{").expect("broken");
    assert_eq!(
        config.context_error(&temp.dir(), &temp.path, &config.bots[0]),
        Some("providers.json inválido")
    );
}

#[test]
fn the_list_needs_a_token_and_a_broken_file_is_bounded() {
    let harness = Harness::start("list", false);
    let (status, _) = harness.request("GET", "/api/bots", None, None, None);
    assert_eq!(status, 401);
    let (status, body) = harness.request("GET", "/api/bots", Some("test-token"), None, None);
    assert_eq!(status, 200, "{body}");
    let value: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(value["bots"].as_array().map(Vec::len), Some(0));

    write_bots(&harness.dir(), "{ broken");
    let (status, body) = harness.request("GET", "/api/bots", Some("test-token"), None, None);
    assert_eq!(status, 200, "{body}");
    let value: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(value["bots"].as_array().map(Vec::len), Some(0));
    let error = value["error"].as_str().expect("error");
    assert!(error.chars().count() <= 120, "{error}");
}

#[test]
fn start_needs_the_flag_origin_and_creates_a_real_session() {
    let harness = Harness::start("start", true);
    let marker = harness.repo().join("sub").join("bot-marker.txt");
    let command = if cfg!(windows) {
        r#"cmd.exe /c "echo hola>bot-marker.txt & ping -n 10 127.0.0.1 >nul""#
    } else {
        r#"sh -c "echo hola>bot-marker.txt; sleep 10""#
    };
    let bots = serde_json::json!({
        "schema": "harpe-bots/v1",
        "bots": [{ "id": "tester", "name": "Tester", "role": "tester", "command": command, "cwd": "sub" }]
    })
    .to_string();
    fs::write(harness.dir().join("bots.json"), bots).expect("bots");
    let origin = harness.origin();
    let (status, body) = harness.request(
        "POST",
        "/api/bots/tester/start",
        Some("test-token"),
        Some(&origin),
        Some("{}"),
    );
    assert_eq!(status, 200, "{body}");
    let value: serde_json::Value = serde_json::from_str(&body).expect("json");
    let id = value["id"].as_str().expect("id").to_owned();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !marker.exists() {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(marker.exists(), "cwd not used: {}", marker.display());
    let listed = sessions(&harness.pipe);
    let session = listed.iter().find(|info| info.id == id).expect("session");
    let first = if cfg!(windows) { "cmd.exe" } else { "sh" };
    assert_eq!(session.command.first().map(String::as_str), Some(first));

    let (status, _) = harness.request(
        "POST",
        "/api/bots/tester/start",
        Some("test-token"),
        None,
        Some("{}"),
    );
    assert_eq!(status, 403, "missing Origin");
    let (status, _) = harness.request(
        "POST",
        "/api/bots/tester/start",
        Some("test-token"),
        Some("http://evil.test"),
        Some("{}"),
    );
    assert_eq!(status, 403, "foreign Origin");
    let (status, _) = harness.request(
        "POST",
        "/api/bots/missing/start",
        Some("test-token"),
        Some(&origin),
        Some("{}"),
    );
    assert_eq!(status, 404);

    let quiet = Harness::start("no-start", false);
    let quiet_bots = bots_for(command);
    write_bots(&quiet.dir(), quiet_bots.as_str());
    let origin = quiet.origin();
    let (status, _) = quiet.request(
        "POST",
        "/api/bots/tester/start",
        Some("test-token"),
        Some(&origin),
        Some("{}"),
    );
    assert_eq!(status, 403, "without --allow-start");
}

fn bots_for(command: &str) -> String {
    serde_json::json!({
        "schema": "harpe-bots/v1",
        "bots": [{ "id": "tester", "name": "Tester", "role": "tester", "command": command, "cwd": "sub" }]
    })
    .to_string()
}

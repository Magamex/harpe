//! `/config`: allow-list, domain validation and atomic writes from the web.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
            "harpe-config-web-{label}-{}-{nanos}",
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
    lines: Vec<String>,
}

impl Serve {
    fn start(label: &str, write: bool) -> Self {
        Self::launch(label, write, ".harpe".to_owned(), None)
    }

    fn launch(label: &str, write: bool, dir: String, cwd: Option<PathBuf>) -> Self {
        Self::spawn(TempDir::new(label), write, dir, cwd)
    }

    fn spawn(temp: TempDir, write: bool, dir: String, cwd: Option<PathBuf>) -> Self {
        let mut args = vec![
            "serve".to_owned(),
            "--dir".to_owned(),
            dir,
            "--token".to_owned(),
            "test-token".to_owned(),
            "--port".to_owned(),
            "0".to_owned(),
        ];
        if write {
            args.push("--allow-write".to_owned());
        }
        let mut command = Command::new(env!("CARGO_BIN_EXE_harpe"));
        command
            .current_dir(cwd.as_deref().unwrap_or(&temp.path))
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn().expect("serve");
        let stdout = child.stdout.take().expect("stdout");
        let (sender, receiver) = mpsc::channel();
        let after_url = usize::from(write);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut lines = Vec::new();
            let mut found = false;
            for _ in 0..6 {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                lines.push(line.clone());
                if line.contains("http://") {
                    found = true;
                    if after_url == 0 {
                        break;
                    }
                } else if found {
                    break;
                }
            }
            let _ = sender.send(lines);
        });
        let lines = receiver.recv_timeout(Duration::from_secs(15)).expect("URL");
        let line = lines
            .iter()
            .find(|line| line.contains("http://"))
            .unwrap_or_else(|| panic!("unexpected stdout: {lines:?}"));
        let port = line
            .trim()
            .split("127.0.0.1:")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .and_then(|port| port.parse().ok())
            .unwrap_or_else(|| panic!("unexpected URL: {line:?}"));
        Self {
            child,
            temp,
            port,
            lines,
        }
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        origin: Option<&str>,
        content_type: Option<&str>,
        body: Option<&str>,
    ) -> (u16, String, String) {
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
        if let Some(content_type) = content_type {
            request.push_str(&format!("Content-Type: {content_type}\r\n"));
        }
        if let Some(body) = body {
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
        (
            status,
            head,
            String::from_utf8_lossy(&raw[split..]).into_owned(),
        )
    }

    fn dir(&self) -> PathBuf {
        self.temp.path.join(".harpe")
    }
}

impl Drop for Serve {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const VALID: &str = r#"{"schema":"harpe-commands/v1","commands":[]}"#;

#[test]
fn get_requires_token_and_reports_a_missing_file() {
    let serve = Serve::start("get", false);
    let (status, _, _) = serve.request("GET", "/api/config/profile", None, None, None, None);
    assert_eq!(status, 401);
    let (status, _, body) = serve.request(
        "GET",
        "/api/config/profile",
        Some("test-token"),
        None,
        None,
        None,
    );
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(value["exists"], false);
    assert_eq!(value["valid"], true);
    assert_eq!(value["content"], "");
}

#[test]
fn the_url_is_always_the_first_line() {
    let serve = Serve::start("order", true);
    assert!(
        serve
            .lines
            .first()
            .is_some_and(|line| line.contains("http://")),
        "{:?}",
        serve.lines
    );
    assert!(
        serve
            .lines
            .iter()
            .any(|line| line.contains("escritura habilitada: .harpe/ (configuración y acuses)")),
        "{:?}",
        serve.lines
    );
}

#[test]
fn a_valid_put_writes_and_a_second_keeps_a_backup() {
    let serve = Serve::start("write", true);
    let origin = format!("http://127.0.0.1:{}", serve.port);
    let (status, _, body) = serve.request(
        "PUT",
        "/api/config/commands",
        Some("test-token"),
        Some(&origin),
        Some("application/json"),
        Some(VALID),
    );
    assert_eq!(status, 200, "{body}");
    let target = serve.dir().join("commands.json");
    assert!(target.exists());
    assert_eq!(fs::read_to_string(&target).unwrap().trim(), VALID);
    let (status, _, _) = serve.request(
        "PUT",
        "/api/config/commands",
        Some("test-token"),
        Some(&origin),
        Some("application/json"),
        Some(VALID),
    );
    assert_eq!(status, 200);
    assert!(serve.dir().join("commands.json.harpe-backup").exists());
    assert!(!serve.dir().join(".commands.json.harpe-tmp").exists());
}

#[test]
fn an_invalid_body_leaves_the_file_byte_identical() {
    let serve = Serve::start("invalid", true);
    let origin = format!("http://127.0.0.1:{}", serve.port);
    assert_eq!(
        serve
            .request(
                "PUT",
                "/api/config/commands",
                Some("test-token"),
                Some(&origin),
                Some("application/json"),
                Some(VALID)
            )
            .0,
        200
    );
    let before = fs::read(serve.dir().join("commands.json")).unwrap();
    let (status, _, body) = serve.request(
        "PUT",
        "/api/config/commands",
        Some("test-token"),
        Some(&origin),
        Some("application/json"),
        Some(r#"{"schema":"harpe-commands/v9","commands":[]}"#),
    );
    assert_eq!(status, 400, "{body}");
    assert!(!body.contains("harpe-commands/v9"), "{body}");
    assert_eq!(fs::read(serve.dir().join("commands.json")).unwrap(), before);
}

#[test]
fn domain_errors_never_echo_values_or_serde() {
    let serve = Serve::start("quiet", true);
    let origin = format!("http://127.0.0.1:{}", serve.port);
    let (status, _, body) = serve.request(
        "PUT",
        "/api/config/profile",
        Some("test-token"),
        Some(&origin),
        Some("application/json"),
        Some(r#"{"schema":"harpe-profile/v1","project":"NO-EXISTE","panels":{}}"#),
    );
    assert_eq!(status, 400, "{body}");
    assert!(!body.contains("NO-EXISTE"), "{body}");
    assert!(body.contains("perfil inválido"), "{body}");
    let (status, _, body) = serve.request(
        "PUT",
        "/api/config/profile",
        Some("test-token"),
        Some(&origin),
        Some("application/json"),
        Some("{ not json"),
    );
    assert_eq!(status, 400, "{body}");
    assert!(!body.contains("line 1"), "{body}");
    assert!(body.contains("JSON inválido"), "{body}");
}

#[test]
fn an_absolute_dir_from_another_cwd_still_writes() {
    let project = TempDir::new("abs-project");
    let other = TempDir::new("abs-other");
    let dir = project.path.join(".harpe").display().to_string();
    let serve = Serve::spawn(project, true, dir, Some(other.path.clone()));
    let origin = format!("http://127.0.0.1:{}", serve.port);
    let (status, _, body) = serve.request(
        "PUT",
        "/api/config/commands",
        Some("test-token"),
        Some(&origin),
        Some("application/json"),
        Some(VALID),
    );
    assert_eq!(status, 200, "{body}");
    assert!(serve.dir().join("commands.json").exists());
}

#[test]
fn write_needs_the_flag_origin_token_and_json_content_type() {
    let serve = Serve::start("flags", true);
    let origin = format!("http://127.0.0.1:{}", serve.port);
    let (status, _, _) = serve.request(
        "PUT",
        "/api/config/commands",
        Some("test-token"),
        None,
        Some("application/json"),
        Some(VALID),
    );
    assert_eq!(status, 403, "missing Origin");
    let (status, _, _) = serve.request(
        "PUT",
        "/api/config/commands",
        Some("test-token"),
        Some("http://evil.test"),
        Some("application/json"),
        Some(VALID),
    );
    assert_eq!(status, 403, "foreign Origin");
    let (status, _, _) = serve.request(
        "PUT",
        "/api/config/commands",
        Some("test-token"),
        Some(&origin),
        Some("text/plain"),
        Some(VALID),
    );
    assert_eq!(status, 415);
    let (status, _, _) = serve.request(
        "PUT",
        "/api/config/commands",
        None,
        Some(&origin),
        Some("application/json"),
        Some(VALID),
    );
    assert_eq!(status, 401);
    let (status, _, _) = serve.request(
        "PUT",
        "/api/config/unknown",
        Some("test-token"),
        Some(&origin),
        Some("application/json"),
        Some(VALID),
    );
    assert_eq!(status, 404);

    let no_write = Serve::start("no-write", false);
    let origin = format!("http://127.0.0.1:{}", no_write.port);
    let (status, _, _) = no_write.request(
        "PUT",
        "/api/config/commands",
        Some("test-token"),
        Some(&origin),
        Some("application/json"),
        Some(VALID),
    );
    assert_eq!(status, 403);
    assert!(!no_write.dir().join("commands.json").exists());
}

#[test]
fn a_body_over_sixty_four_kb_is_rejected() {
    let serve = Serve::start("large", true);
    let origin = format!("http://127.0.0.1:{}", serve.port);
    let body = "x".repeat(64 * 1024 + 1);
    let (status, _, _) = serve.request(
        "PUT",
        "/api/config/commands",
        Some("test-token"),
        Some(&origin),
        Some("application/json"),
        Some(&body),
    );
    assert_eq!(status, 413);
}

#[test]
fn the_config_page_requires_token_and_keeps_the_strict_csp() {
    let serve = Serve::start("page", false);
    let (status, _, _) = serve.request("GET", "/config", None, None, None, None);
    assert_eq!(status, 401);
    let (status, head, body) =
        serve.request("GET", "/config", Some("test-token"), None, None, None);
    assert_eq!(status, 200);
    assert!(body.contains("/config.js"), "{body}");
    assert!(body.contains("data-allow-write=\"false\""), "{body}");
    assert!(body.contains("data-allow-start=\"false\""), "{body}");
    assert!(!head.contains("unsafe-inline"), "{head}");
    let (status, _, body) =
        serve.request("GET", "/config.js", Some("test-token"), None, None, None);
    assert_eq!(status, 200);
    assert!(!body.contains("http://"), "{body}");
    assert!(!body.contains("eval("), "{body}");
}

#[test]
fn a_valid_workflow_put_writes_and_an_invalid_one_keeps_the_file() {
    let serve = Serve::start("workflow", true);
    let origin = format!("http://127.0.0.1:{}", serve.port);
    let valid = r#"{"schema":"harpe-workflow-config/v1","gates":{"ack_required":false},"labels":{"decide":"elegir"}}"#;
    let (status, _, body) = serve.request(
        "PUT",
        "/api/config/workflow",
        Some("test-token"),
        Some(&origin),
        Some("application/json"),
        Some(valid),
    );
    assert_eq!(status, 200, "{body}");
    let target = serve.dir().join("workflow.json");
    assert!(target.exists());
    let (status, _, body) = serve.request(
        "GET",
        "/api/config/workflow",
        Some("test-token"),
        None,
        None,
        None,
    );
    assert_eq!(status, 200, "{body}");
    let value: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(value["exists"], true);
    assert_eq!(value["valid"], true);
    assert!(value["content"]
        .as_str()
        .is_some_and(|text| text.contains("elegir")));

    let before = fs::read(&target).unwrap();
    let (status, _, body) = serve.request(
        "PUT",
        "/api/config/workflow",
        Some("test-token"),
        Some(&origin),
        Some("application/json"),
        Some(r#"{"schema":"harpe-workflow-config/v1","gates":{},"extra":true}"#),
    );
    assert_eq!(status, 400, "{body}");
    assert!(!body.contains("extra"), "{body}");
    assert!(body.contains("workflow inválido"), "{body}");
    assert_eq!(fs::read(&target).unwrap(), before);
}

#[test]
fn a_valid_bots_put_writes_and_an_invalid_one_keeps_the_file() {
    let serve = Serve::start("bots", true);
    let origin = format!("http://127.0.0.1:{}", serve.port);
    let valid = r#"{"schema":"harpe-bots/v1","bots":[{"id":"reviewer","name":"Reviewer","role":"reviewer","command":"opencode"}]}"#;
    let (status, _, body) = serve.request(
        "PUT",
        "/api/config/bots",
        Some("test-token"),
        Some(&origin),
        Some("application/json"),
        Some(valid),
    );
    assert_eq!(status, 200, "{body}");
    let target = serve.dir().join("bots.json");
    assert!(target.exists());
    let before = fs::read(&target).unwrap();
    let (status, _, body) = serve.request(
        "PUT",
        "/api/config/bots",
        Some("test-token"),
        Some(&origin),
        Some("application/json"),
        Some(r#"{"schema":"harpe-bots/v1","bots":[],"extra":true}"#),
    );
    assert_eq!(status, 400, "{body}");
    assert!(!body.contains("extra"), "{body}");
    assert!(body.contains("bots inválidos"), "{body}");
    assert_eq!(fs::read(&target).unwrap(), before);
    let (status, _, _) = serve.request(
        "PUT",
        "/api/config/bots",
        Some("test-token"),
        Some(&origin),
        Some("application/json"),
        Some(valid),
    );
    assert_eq!(status, 200);
    assert!(serve.dir().join("bots.json.harpe-backup").exists());
}

#[test]
fn state_lists_config_metadata_but_never_content() {
    let serve = Serve::start("state", true);
    let (status, _, body) =
        serve.request("GET", "/api/state", Some("test-token"), None, None, None);
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_str(&body).expect("json");
    let config = value["config"].as_array().expect("config");
    assert_eq!(config.len(), 7);
    for item in config {
        assert!(item.get("content").is_none(), "{item}");
        assert!(item["name"].is_string(), "{item}");
        assert!(item["exists"].is_boolean(), "{item}");
    }

    fs::write(serve.dir().join("workflow.json"), "{ broken").unwrap();
    let (status, _, body) =
        serve.request("GET", "/api/state", Some("test-token"), None, None, None);
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert!(value["workflow_error"].is_string(), "{value}");
    let workflow = value["config"]
        .as_array()
        .expect("config")
        .iter()
        .find(|item| item["name"] == "workflow")
        .expect("workflow entry");
    assert_eq!(workflow["exists"], true);
    assert_eq!(workflow["valid"], false);
}

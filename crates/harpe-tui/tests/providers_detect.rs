//! `harpe providers detect` against local HTTP servers: no external network.
//!
//! Every server is a `TcpListener` on 127.0.0.1, so the only traffic is the
//! probe the command itself makes.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

const SCHEMA: &str = "harpe-providers-detect/v1";

struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "harpe-providers-detect-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(root.join(".harpe")).expect("temp");
        Self { root }
    }

    fn dir(&self) -> PathBuf {
        self.root.join(".harpe")
    }

    fn write_providers(&self, json: &str) {
        fs::write(self.dir().join("providers.json"), json).expect("providers");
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

    fn detect(&self, extra: &[&str]) -> Output {
        let mut args = vec!["providers", "detect", "--dir", ".harpe"];
        args.extend(extra);
        Command::new(env!("CARGO_BIN_EXE_harpe"))
            .args(&args)
            .current_dir(&self.root)
            .env("HARPE_PROFILE_ROOT", self.root.join("profiles"))
            .output()
            .expect("harpe")
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn json(output: &Output) -> Value {
    serde_json::from_str(&stdout(output))
        .unwrap_or_else(|err| panic!("JSON inválido ({err}): {}", stdout(output)))
}

/// Reports the `runtimes[]` entry for one endpoint, if present.
fn entry<'a>(report: &'a Value, endpoint: &str) -> Option<&'a Value> {
    report["runtimes"]
        .as_array()?
        .iter()
        .find(|runtime| runtime["endpoint"] == endpoint)
}

enum Reply {
    Json(&'static str),
    Status(u16),
    Raw(Vec<u8>),
    /// Accept the connection and never answer.
    Hang,
    /// Accept, read the request and close with no response.
    Close,
}

struct Server {
    endpoint: String,
}

impl Server {
    fn serve<F>(handler: F) -> Self
    where
        F: Fn(&str) -> Reply + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
        Self::from_listener(listener, handler)
    }

    /// Binds a fixed port; `None` when it is already taken on this machine.
    fn on<F>(port: u16, handler: F) -> Option<Self>
    where
        F: Fn(&str) -> Reply + Send + Sync + 'static,
    {
        TcpListener::bind(("127.0.0.1", port))
            .ok()
            .map(|listener| Self::from_listener(listener, handler))
    }

    fn from_listener<F>(listener: TcpListener, handler: F) -> Self
    where
        F: Fn(&str) -> Reply + Send + Sync + 'static,
    {
        let address = listener.local_addr().expect("addr");
        let handler = Arc::new(handler);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let handler = Arc::clone(&handler);
                std::thread::spawn(move || handle(stream, &*handler));
            }
        });
        Self {
            endpoint: format!("127.0.0.1:{}", address.port()),
        }
    }
}

fn handle(mut stream: TcpStream, handler: &(dyn Fn(&str) -> Reply + Send + Sync)) {
    let Some(path) = read_request(&mut stream) else {
        return;
    };
    match handler(&path) {
        Reply::Json(body) => {
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
        Reply::Status(code) => {
            let _ = write!(
                stream,
                "HTTP/1.1 {code} Nope\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
        Reply::Raw(bytes) => {
            let _ = stream.write_all(&bytes);
        }
        Reply::Hang => std::thread::sleep(Duration::from_secs(10)),
        Reply::Close => {}
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

fn read_request(stream: &mut TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 512];
    loop {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
        if buffer.len() > 8 * 1024 {
            return None;
        }
    }
    let text = String::from_utf8_lossy(&buffer).into_owned();
    let path = text
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/")
        .to_owned();
    Some(path)
}

/// Announced as `Content-Length: 1000` and then one byte every 500 ms: a
/// per-read timeout would keep the probe alive ~10 s, a total deadline cuts it.
fn dripping_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
    let endpoint = format!("127.0.0.1:{}", listener.local_addr().expect("addr").port());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut request = [0u8; 1024];
                let _ = stream.read(&mut request);
                if stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n",
                    )
                    .is_err()
                {
                    return;
                }
                for _ in 0..20 {
                    std::thread::sleep(Duration::from_millis(500));
                    if stream.write_all(b"x").is_err() {
                        return;
                    }
                }
            });
        }
    });
    endpoint
}

fn providers(default_endpoint: &str, kind: &str) -> String {
    format!(
        r#"{{"schema":"harpe-providers/v1","default":{{"kind":"{kind}","model":"m","endpoint":"{default_endpoint}"}}}}"#
    )
}

#[test]
fn detect_reports_ollama_models_sorted() {
    let server = Server::serve(|path| match path {
        "/api/tags" => Reply::Json(r#"{"models":[{"name":"qwen2.5:7b"},{"name":"llama3.1:8b"}]}"#),
        _ => Reply::Status(404),
    });
    let sandbox = Sandbox::new("ollama");
    sandbox.write_providers(&providers(&server.endpoint, "ollama"));

    let report = json(&sandbox.detect(&["--json"]));
    assert_eq!(report["schema"], SCHEMA);
    let entry = entry(&report, &server.endpoint).expect("ollama entry");
    assert_eq!(entry["runtime"], "ollama");
    assert_eq!(entry["reachable"], true);
    assert_eq!(
        entry["models"],
        serde_json::json!(["llama3.1:8b", "qwen2.5:7b"])
    );
    assert_eq!(entry["error"], Value::Null);
    for field in ["runtime", "endpoint", "reachable", "models", "error"] {
        assert!(entry.get(field).is_some(), "falta {field}");
    }

    let output = sandbox.detect(&[]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(
        text.contains(&format!(
            "ollama {} · 2 modelos · llama3.1:8b, qwen2.5:7b",
            server.endpoint
        )),
        "{text}"
    );
}

#[test]
fn detect_classifies_openai_by_port() {
    // 1234 and 8080 are the LM Studio and llama.cpp defaults. If something else
    // owns one of them on this machine the test would bind its own anyway, so
    // it degrades to the unit test of the same rule.
    let lmstudio = Server::on(1234, |_| {
        Reply::Json(r#"{"data":[{"id":"qwen2.5-7b-instruct"}]}"#)
    });
    let llamacpp = Server::on(8080, |_| Reply::Json(r#"{"data":[{"id":"local-model"}]}"#));
    let (Some(lmstudio), Some(llamacpp)) = (lmstudio, llamacpp) else {
        eprintln!("puertos 1234/8080 ocupados: se omite la prueba por puerto");
        return;
    };
    let sandbox = Sandbox::new("openai");
    // No sidecar: only the defaults are probed.
    fs::remove_file(sandbox.dir().join("providers.json")).ok();

    let report = json(&sandbox.detect(&["--json"]));
    let lmstudio_entry = entry(&report, &lmstudio.endpoint).expect("lmstudio");
    assert_eq!(lmstudio_entry["runtime"], "lmstudio");
    assert_eq!(
        lmstudio_entry["models"],
        serde_json::json!(["qwen2.5-7b-instruct"])
    );
    let llamacpp_entry = entry(&report, &llamacpp.endpoint).expect("llamacpp");
    assert_eq!(llamacpp_entry["runtime"], "llamacpp");
    assert_eq!(llamacpp_entry["models"], serde_json::json!(["local-model"]));
}

#[test]
fn detect_marks_unknown_json_as_reachable() {
    let server = Server::serve(|_| Reply::Json(r#"{"hola":1}"#));
    let sandbox = Sandbox::new("unknown");
    sandbox.write_providers(&providers(&server.endpoint, "vllm"));

    let report = json(&sandbox.detect(&["--json"]));
    let entry = entry(&report, &server.endpoint).expect("entry");
    assert_eq!(entry["runtime"], "desconocido");
    assert_eq!(entry["reachable"], true);
    assert_eq!(entry["models"], serde_json::json!([]));
    assert_eq!(entry["error"], Value::Null);
}

#[test]
fn detect_reports_failures_without_panicking() {
    let status = Server::serve(|_| Reply::Status(500));
    let broken = Server::serve(|_| Reply::Json("no soy json"));
    let closed = Server::serve(|_| Reply::Close);
    let hanging = Server::serve(|_| Reply::Hang);

    let sandbox = Sandbox::new("failures");
    sandbox.write_providers(&format!(
        r#"{{"schema":"harpe-providers/v2",
             "default":{{"kind":"ollama","model":"a","endpoint":"{}"}},
             "panels":{{
               "b":{{"kind":"lmstudio","model":"b","endpoint":"{}"}},
               "c":{{"kind":"llamacpp","model":"c","endpoint":"{}"}},
               "d":{{"kind":"ollama","model":"d","endpoint":"{}"}}
             }}}}"#,
        status.endpoint, broken.endpoint, closed.endpoint, hanging.endpoint
    ));

    let started = Instant::now();
    let output = sandbox.detect(&["--json"]);
    let elapsed = started.elapsed();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        elapsed < Duration::from_secs(4),
        "tardó {elapsed:?} con endpoints caídos"
    );

    let report = json(&output);
    for endpoint in [
        &status.endpoint,
        &broken.endpoint,
        &closed.endpoint,
        &hanging.endpoint,
    ] {
        let entry = entry(&report, endpoint).unwrap_or_else(|| panic!("falta {endpoint}"));
        assert_eq!(entry["reachable"], false, "{entry}");
        let error = entry["error"].as_str().expect("error");
        assert!(!error.is_empty(), "{entry}");
        assert!(error.chars().count() <= 120, "{entry}");
    }
    assert_eq!(
        entry(&report, &status.endpoint).expect("status")["error"],
        "status HTTP 500"
    );
    assert_eq!(
        entry(&report, &broken.endpoint).expect("broken")["error"],
        "la respuesta no es JSON válido"
    );

    let output = sandbox.detect(&[]);
    let text = stdout(&output);
    // Nothing is reachable, so no line is printed for these endpoints.
    assert!(!text.contains(&status.endpoint), "{text}");
    assert!(!text.contains(&broken.endpoint), "{text}");
}

#[test]
fn detect_accepts_a_chunked_response() {
    let body = r#"{"models":[{"name":"chunked"}]}"#;
    let response = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
        body.len()
    )
    .into_bytes();
    let server = Server::serve(move |_| Reply::Raw(response.clone()));
    let sandbox = Sandbox::new("chunked");
    sandbox.write_providers(&providers(&server.endpoint, "ollama"));

    let report = json(&sandbox.detect(&["--json"]));
    let entry = entry(&report, &server.endpoint).expect("entry");
    assert_eq!(entry["runtime"], "ollama");
    assert_eq!(entry["reachable"], true);
    assert_eq!(entry["models"], serde_json::json!(["chunked"]));
}

#[test]
fn detect_unknown_json_is_always_desconocido() {
    // Declared kind and a custom port must not name the runtime.
    let declared = Server::serve(|_| Reply::Json(r#"{"hola":1}"#));
    let sandbox = Sandbox::new("unknown-declared");
    sandbox.write_providers(&providers(&declared.endpoint, "ollama"));
    let report = json(&sandbox.detect(&["--json"]));
    let declared_entry = entry(&report, &declared.endpoint).expect("declared entry");
    assert_eq!(declared_entry["runtime"], "desconocido");
    assert_eq!(declared_entry["reachable"], true);
    assert_eq!(declared_entry["models"], serde_json::json!([]));

    // The same body on the Ollama default port is still unknown.
    let Some(default_port) = Server::on(11434, |_| Reply::Json(r#"{"hola":1}"#)) else {
        eprintln!("puerto 11434 ocupado: se omite la prueba del default");
        return;
    };
    let bare = Sandbox::new("unknown-default");
    fs::remove_file(bare.dir().join("providers.json")).ok();
    let report = json(&bare.detect(&["--json"]));
    let default_entry = entry(&report, &default_port.endpoint).expect("default entry");
    assert_eq!(default_entry["runtime"], "desconocido");
    assert_eq!(default_entry["reachable"], true);
}

#[test]
fn detect_cuts_a_dripping_response() {
    let endpoint = dripping_server();
    let sandbox = Sandbox::new("dripping");
    sandbox.write_providers(&providers(&endpoint, "ollama"));

    let started = Instant::now();
    let output = sandbox.detect(&["--json"]);
    let elapsed = started.elapsed();
    assert!(output.status.success(), "{}", stderr(&output));
    // The defaults may spend up to 1 s each on this machine; the point is that
    // the drip endpoint does not add its 10 s.
    assert!(
        elapsed < Duration::from_secs(6),
        "la sonda no cortó por deadline: {elapsed:?}"
    );

    let report = json(&output);
    let entry = entry(&report, &endpoint).expect("dripping entry");
    assert_eq!(entry["reachable"], false, "{entry}");
    let error = entry["error"].as_str().expect("error");
    assert!(error.contains("tiempo de espera"), "{error}");
}

#[test]
fn detect_text_stays_one_line_with_control_characters() {
    let server = Server::serve(|path| match path {
        "/v1/models" => Reply::Json(r#"{"data":[{"id":"bad\nname"}]}"#),
        _ => Reply::Status(404),
    });
    let sandbox = Sandbox::new("controls");
    sandbox.write_providers(&providers(&server.endpoint, "lmstudio"));

    let report = json(&sandbox.detect(&["--json"]));
    let entry = entry(&report, &server.endpoint).expect("entry");
    assert_eq!(entry["models"], serde_json::json!(["bad name"]));

    let output = sandbox.detect(&[]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| line.contains(&server.endpoint))
        .collect();
    assert_eq!(lines.len(), 1, "{text:?}");
    assert!(lines[0].contains("bad name"), "{text:?}");
    assert!(!text.contains('\u{1b}'), "{text:?}");
}

#[test]
fn detect_never_connects_to_a_lan_endpoint() {
    let sandbox = Sandbox::new("lan");
    // TEST-NET-1: not loopback, so it must be ignored outright.
    sandbox.write_providers(&providers("192.0.2.10:11434", "ollama"));

    let started = Instant::now();
    let output = sandbox.detect(&["--json"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(started.elapsed() < Duration::from_secs(3));

    let report = json(&output);
    let runtimes = report["runtimes"].as_array().expect("runtimes");
    assert!(
        !runtimes.iter().any(|runtime| runtime["endpoint"]
            .as_str()
            .unwrap_or_default()
            .contains("192.0.2.10")),
        "{report}"
    );
}

#[test]
fn detect_rejects_an_invalid_providers_json() {
    let sandbox = Sandbox::new("invalid");
    sandbox.write_providers("{ no soy json");
    let output = sandbox.detect(&[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));
    assert!(
        stderr(&output).contains("providers.json"),
        "{}",
        stderr(&output)
    );

    sandbox.write_providers(r#"{"schema":"otro/v1"}"#);
    let output = sandbox.detect(&["--json"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("schema"), "{}", stderr(&output));
}

#[test]
fn detect_writes_nothing() {
    let server = Server::serve(|_| Reply::Json(r#"{"models":[{"name":"m"}]}"#));
    let sandbox = Sandbox::new("no-write");
    sandbox.write_providers(&providers(&server.endpoint, "ollama"));
    sandbox.git(&["init", "-q"]);
    sandbox.git(&["config", "user.email", "harpe@example.test"]);
    sandbox.git(&["config", "user.name", "Harpe Test"]);
    sandbox.git(&["add", "-A"]);
    sandbox.git(&["commit", "-q", "-m", "seed"]);

    let before = snapshot(&sandbox.root);
    for extra in [vec![], vec!["--json"]] {
        let output = sandbox.detect(&extra);
        assert!(output.status.success(), "{}", stderr(&output));
    }
    assert_eq!(
        snapshot(&sandbox.root),
        before,
        "el comando escribió archivos"
    );

    let status = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&sandbox.root)
        .output()
        .expect("git status");
    assert!(status.status.success());
    assert!(
        status.stdout.is_empty(),
        "git status sucio: {}",
        String::from_utf8_lossy(&status.stdout)
    );
}

/// Relative path + size of every entry under `root`, sorted.
fn snapshot(root: &std::path::Path) -> Vec<(String, u64)> {
    fn walk(base: &std::path::Path, dir: &std::path::Path, out: &mut Vec<(String, u64)>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            // Git's background maintenance creates and removes its own lock
            // files; this check is about the project files the command could
            // write, not about `.git` churn.
            if path.file_name().is_some_and(|name| name == ".git") {
                continue;
            }
            let rel = path
                .strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            let metadata = entry.metadata().expect("metadata");
            if metadata.is_dir() {
                out.push((format!("{rel}/"), 0));
                walk(base, &path, out);
            } else {
                out.push((rel, metadata.len()));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

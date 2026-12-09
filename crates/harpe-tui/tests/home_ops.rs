//! Session operations from the web: create a shell, attach a real WebSocket,
//! echo, close, and the delegated-panel token rule. Real daemon and `serve`.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use harpe_pty::recording::b64_encode;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

const TOKEN: &str = "test-token";

struct Env {
    root: PathBuf,
    pipe: String,
    daemon: Option<Child>,
    serves: Vec<Child>,
}

impl Env {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "harpe-home-ops-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(root.join(".harpe")).expect("temp");
        static NEXT_PIPE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let id = NEXT_PIPE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let pipe = format!(r"\\.\pipe\harpe-ho{}-{id}", std::process::id());
        let daemon = harpe()
            .args(["server", "serve", "--pipe", &pipe])
            .current_dir(&root)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("daemon");
        wait_for_pipe(&pipe);
        Self {
            root,
            pipe,
            daemon: Some(daemon),
            serves: Vec::new(),
        }
    }

    fn serve(&mut self, extra: &[String]) -> u16 {
        let dir = self.root.join(".harpe");
        let mut args = vec![
            "serve".to_owned(),
            "--pipe".to_owned(),
            self.pipe.clone(),
            "--dir".to_owned(),
            dir.display().to_string(),
            "--token".to_owned(),
            TOKEN.to_owned(),
            "--port".to_owned(),
            "0".to_owned(),
        ];
        args.extend(extra.iter().cloned());
        let mut serve = harpe()
            .current_dir(&self.root)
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
        self.serves.push(serve);
        port
    }

    fn http(&self, port: u16, method: &str, path: &str, body: Option<&str>) -> (u16, Vec<u8>) {
        let origin = format!("http://127.0.0.1:{port}");
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: {origin}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nConnection: close\r\n"
        );
        if let Some(body) = body {
            request.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        request.push_str("\r\n");
        if let Some(body) = body {
            request.push_str(body);
        }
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
        (status, raw[split..].to_vec())
    }

    fn ws_url(&self, port: u16, session: &str) -> String {
        format!("ws://127.0.0.1:{port}/ws/terminal?session={session}&token={TOKEN}")
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        for mut serve in self.serves.drain(..) {
            let _ = serve.kill();
            let _ = serve.wait();
        }
        if let Some(mut daemon) = self.daemon.take() {
            let _ = daemon.kill();
            let _ = daemon.wait();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn harpe() -> Command {
    Command::new(env!("CARGO_BIN_EXE_harpe"))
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

fn shell_command() -> Vec<String> {
    #[cfg(windows)]
    {
        vec!["cmd.exe".to_owned(), "/K".to_owned()]
    }
    #[cfg(not(windows))]
    {
        vec!["/bin/sh".to_owned()]
    }
}

async fn connect(
    url: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let (socket, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("ws connect");
    socket
}

async fn output_contains(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    needle: &str,
    limit: Duration,
) -> bool {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            return false;
        }
        let Ok(Some(Ok(message))) = tokio::time::timeout(left, socket.next()).await else {
            return false;
        };
        let Message::Text(text) = message else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if value.get("event").and_then(Value::as_str) != Some("output") {
            continue;
        }
        let Some(data) = value.get("data").and_then(Value::as_str) else {
            continue;
        };
        if let Ok(bytes) = harpe_pty::recording::b64_decode(data) {
            if String::from_utf8_lossy(&bytes).contains(needle) {
                return true;
            }
        }
    }
}

fn alive_sessions(pipe: &str) -> Vec<harpe_server::session::SessionInfo> {
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut client = harpe_server::client::Client::open_retry(pipe, 3)
            .await
            .expect("client");
        let response = client
            .request(harpe_server::client::request("session.list", json!({})))
            .await
            .expect("list");
        serde_json::from_value(response).expect("sessions")
    })
}

#[test]
fn creating_a_shell_from_http_echoes_over_the_websocket() {
    let mut env = Env::new("echo");
    let port = env.serve(&["--allow-input".to_owned(), "--allow-start".to_owned()]);
    let (status, body) = env.http(port, "POST", "/api/sessions", Some(r#"{"kind":"shell"}"#));
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let value: Value = serde_json::from_slice(&body).expect("JSON");
    let id = value["id"].as_str().expect("id").to_owned();

    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut socket = connect(&env.ws_url(port, &id)).await;
        socket
            .send(Message::Text(
                json!({"type": "input", "data": b64_encode(b"echo HOLA\r")})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("input");
        assert!(
            output_contains(&mut socket, "HOLA", Duration::from_secs(10)).await,
            "el eco de la shell creada"
        );
        let _ = socket.close(None).await;
    });
    let (status, _) = env.http(
        port,
        "POST",
        &format!("/api/sessions/{id}/close"),
        Some("{}"),
    );
    assert_eq!(status, 200);
}

#[test]
fn closing_from_http_ends_the_session_and_its_websocket() {
    let mut env = Env::new("close");
    let port = env.serve(&["--allow-input".to_owned(), "--allow-start".to_owned()]);
    let (status, body) = env.http(port, "POST", "/api/sessions", Some(r#"{"kind":"shell"}"#));
    assert_eq!(status, 200);
    let value: Value = serde_json::from_slice(&body).expect("JSON");
    let id = value["id"].as_str().expect("id").to_owned();

    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let mut socket = runtime.block_on(connect(&env.ws_url(port, &id)));
    runtime.block_on(async {
        let _ = output_contains(&mut socket, "", Duration::from_millis(400)).await;
    });
    let (status, _) = env.http(
        port,
        "POST",
        &format!("/api/sessions/{id}/close"),
        Some("{}"),
    );
    assert_eq!(status, 200);

    // The daemon answers `session.list` without the session; the attach stream
    // sends no close frame, so the page detaches on the next poll. The closed
    // session must not answer even if the socket is still open.
    let sessions = alive_sessions(&env.pipe);
    assert!(
        !sessions.iter().any(|session| session.id == id),
        "la sesión cerrada ya no se lista"
    );
    runtime.block_on(async {
        let _ = socket
            .send(Message::Text(
                json!({"type": "input", "data": b64_encode(b"echo SIGUE\r")})
                    .to_string()
                    .into(),
            ))
            .await;
        assert!(
            !output_contains(&mut socket, "SIGUE", Duration::from_secs(2)).await,
            "una sesión cerrada no responde"
        );
        let _ = socket.close(None).await;
    });
}

fn create_delegated(root: &Path, pipe: &str) -> (String, String) {
    let repo = root.join("repo");
    let worktree = root.join("worktree");
    fs::create_dir_all(&repo).expect("repo");
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.email", "harpe@example.test"]);
    git(&["config", "user.name", "Harpe Test"]);
    fs::write(repo.join("README.md"), "semilla\n").expect("seed");
    git(&["add", "README.md"]);
    git(&["commit", "-q", "-m", "seed"]);
    git(&[
        "worktree",
        "add",
        "--detach",
        worktree.to_str().expect("worktree"),
        "HEAD",
    ]);

    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let prompt = "HOME_OK";
    let command = {
        #[cfg(windows)]
        {
            vec![
                "cmd.exe".to_owned(),
                "/c".to_owned(),
                format!("echo {prompt} & cmd.exe"),
            ]
        }
        #[cfg(not(windows))]
        {
            vec![
                "/bin/sh".to_owned(),
                "-c".to_owned(),
                format!("echo {prompt}; /bin/sh"),
            ]
        }
    };
    runtime.block_on(async {
        let mut client = harpe_server::client::Client::open_retry(pipe, 3)
            .await
            .expect("client");
        let parent = client
            .request(harpe_server::client::request(
                "session.create",
                json!({"command": shell_command(), "cols": 80, "rows": 24}),
            ))
            .await
            .expect("parent");
        let parent_id = parent["id"].as_str().expect("parent id").to_owned();
        let response = client
            .request(harpe_server::client::request(
                "session.delegate",
                json!({
                    "id": parent_id,
                    "token": null,
                    "worktree": worktree,
                    "repo": repo,
                    "command": command,
                    "prompt": prompt,
                    "reason": "verificar",
                    "approve": true,
                    "cols": 80,
                    "rows": 24,
                }),
            ))
            .await
            .expect("delegate");
        assert!(response.get("id").is_some(), "delegate: {response}");
        let id = response["id"].as_str().expect("delegated id").to_owned();
        let token = response["token"]
            .as_str()
            .expect("delegated token")
            .to_owned();
        (id, token)
    })
}

/// The shell created with `project` runs in that root, not in the server's.
#[test]
fn a_shell_opens_in_the_project_chosen() {
    let mut env = Env::new("project");
    let project = env.root.join("proyecto-b");
    fs::create_dir_all(&project).expect("project");
    let port = env.serve(&[
        "--allow-input".to_owned(),
        "--allow-start".to_owned(),
        "--project".to_owned(),
        project.display().to_string(),
    ]);
    let (status, body) = env.http(port, "GET", "/api/projects", None);
    assert_eq!(status, 200);
    let value: Value = serde_json::from_slice(&body).expect("JSON");
    let project = value["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|project| {
            project["sources"]
                .as_array()
                .is_some_and(|sources| sources.iter().any(|source| source == "project"))
        })
        .expect("declared project");
    let id = project["id"].as_str().expect("id").to_owned();
    let root = project["root"].as_str().expect("root").to_owned();

    let (status, body) = env.http(
        port,
        "POST",
        "/api/sessions",
        Some(&json!({"kind": "shell", "project": id}).to_string()),
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let value: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["project"], id);
    let session = value["id"].as_str().expect("id").to_owned();

    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut socket = connect(&env.ws_url(port, &session)).await;
        let command = if cfg!(windows) { "cd\r" } else { "pwd\r" };
        socket
            .send(Message::Text(
                json!({"type": "input", "data": b64_encode(command.as_bytes())})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("input");
        assert!(
            output_contains(&mut socket, &root, Duration::from_secs(10)).await,
            "la shell abrió en {root}"
        );
        let _ = socket.close(None).await;
    });
    let (status, _) = env.http(
        port,
        "POST",
        &format!("/api/sessions/{session}/close"),
        Some("{}"),
    );
    assert_eq!(status, 200);
}

/// Without `project` the shell keeps the server root (0178's behaviour).
#[test]
fn a_shell_without_project_stays_in_the_server_root() {
    let mut env = Env::new("project-root");
    let port = env.serve(&["--allow-input".to_owned(), "--allow-start".to_owned()]);
    let (status, body) = env.http(port, "POST", "/api/sessions", Some(r#"{"kind":"shell"}"#));
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let value: Value = serde_json::from_slice(&body).expect("JSON");
    assert!(value["project"].is_null(), "{value}");
    let session = value["id"].as_str().expect("id").to_owned();

    let root = env.root.display().to_string();
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut socket = connect(&env.ws_url(port, &session)).await;
        let command = if cfg!(windows) { "cd\r" } else { "pwd\r" };
        socket
            .send(Message::Text(
                json!({"type": "input", "data": b64_encode(command.as_bytes())})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("input");
        assert!(
            output_contains(&mut socket, &root, Duration::from_secs(10)).await,
            "la shell quedó en {root}"
        );
        let _ = socket.close(None).await;
    });
}

/// A second `serve` over the same daemon has an empty map: the project comes
/// from the `cwd` the daemon publishes. This is the acid test of 0184.
#[test]
fn a_second_serve_attributes_the_session_by_its_cwd() {
    let mut env = Env::new("second-serve");
    let project = env.root.join("proyecto-b");
    fs::create_dir_all(&project).expect("project");
    let args = [
        "--allow-input".to_owned(),
        "--allow-start".to_owned(),
        "--project".to_owned(),
        project.display().to_string(),
    ];
    let first = env.serve(&args);
    let (status, body) = env.http(first, "GET", "/api/projects", None);
    assert_eq!(status, 200);
    let value: Value = serde_json::from_slice(&body).expect("JSON");
    let declared = value["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|project| {
            project["sources"]
                .as_array()
                .is_some_and(|sources| sources.iter().any(|source| source == "project"))
        })
        .expect("declared project");
    let id = declared["id"].as_str().expect("id").to_owned();
    let (status, body) = env.http(
        first,
        "POST",
        "/api/sessions",
        Some(&json!({"kind": "shell", "project": id}).to_string()),
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let value: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["title"], "shell · proyecto-b");
    let session = value["id"].as_str().expect("id").to_owned();

    let second = env.serve(&args);
    let (status, body) = env.http(second, "GET", "/api/state", None);
    assert_eq!(status, 200);
    let value: Value = serde_json::from_slice(&body).expect("JSON");
    let found = value["loose"]
        .as_array()
        .expect("loose")
        .iter()
        .find(|row| row["id"] == session)
        .expect("session in the second serve");
    assert_eq!(found["project"], id, "atribuido por cwd, sin mapa");
    assert_eq!(found["title"], "shell · proyecto-b");
    let _ = env.http(
        second,
        "POST",
        &format!("/api/sessions/{session}/close"),
        Some("{}"),
    );
}

#[test]
fn a_delegated_panel_is_closed_only_with_its_panel_token() {
    let mut env = Env::new("delegated");
    let (id, token) = create_delegated(&env.root, &env.pipe);
    eprintln!(
        "DELEGATED={:?}",
        alive_sessions(&env.pipe)
            .iter()
            .map(|session| (session.id.clone(), session.delegated))
            .collect::<Vec<_>>()
    );

    let without = env.serve(&["--allow-start".to_owned()]);
    // The delegated panel is attributed by its `repo`, and it has no title.
    let (status, body) = env.http(without, "GET", "/api/state", None);
    assert_eq!(status, 200);
    let value: Value = serde_json::from_slice(&body).expect("JSON");
    let panel = value["loose"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(
            value["workspaces"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|workspace| workspace["tabs"].as_array().into_iter().flatten())
                .flat_map(|tab| tab["sessions"].as_array().into_iter().flatten()),
        )
        .find(|row| row["id"] == id)
        .expect("delegated panel in the state");
    assert!(panel["title"].is_null(), "{panel}");
    assert!(panel["project"].is_string(), "{panel}");
    let (status, body) = env.http(
        without,
        "POST",
        &format!("/api/sessions/{id}/close"),
        Some("{}"),
    );
    assert_eq!(status, 403, "{}", String::from_utf8_lossy(&body));
    assert!(String::from_utf8_lossy(&body).contains("token"));

    let with = env.serve(&[
        "--allow-start".to_owned(),
        "--panel-token".to_owned(),
        format!("{id}={token}"),
    ]);
    let (status, body) = env.http(
        with,
        "POST",
        &format!("/api/sessions/{id}/close"),
        Some("{}"),
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let sessions = alive_sessions(&env.pipe);
    assert!(!sessions.iter().any(|session| session.id == id));
}

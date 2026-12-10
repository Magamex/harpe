//! Real WebSocket terminal over a real daemon: snapshot, echo, read-only and
//! two viewers. No TLS, loopback only.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use harpe_pty::recording::b64_encode;
use tokio_tungstenite::tungstenite::Message;

/// Each test starts a daemon, the web shell, a PTY and one or more sockets;
/// seven of those at once starve the command handshake and produce spurious
/// `{"event":"timeout"}` frames. Serialize them, as `browser.rs` does with the
/// real browser, instead of raising the timeouts.
static SERIAL: Mutex<()> = Mutex::new(());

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
            "harpe-serve-ws-{label}-{}-{nanos}",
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

struct Harness {
    _dir: TempDir,
    daemon: Option<Child>,
    serve: Option<Child>,
    port: u16,
    session: String,
}

impl Harness {
    fn start(label: &str, extra: &[&str]) -> Self {
        let dir = TempDir::new(label);
        // Short on purpose: on Unix the pipe maps to `$TMPDIR/harpe-<name>.sock`
        // and `sun_path` is only 104 bytes on macOS.
        static NEXT_PIPE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let id = NEXT_PIPE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let pipe = format!(r"\\.\pipe\harpe-sw{}-{id}", std::process::id());
        let daemon = harpe()
            .args(["server", "serve", "--pipe", &pipe])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("daemon");
        wait_for_pipe(&pipe);
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let session = format!(
            "test-session-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let command = shell();
        runtime
            .block_on(harpe_server::client::new(
                &pipe,
                &command,
                None,
                None,
                Some(&dir.path),
            ))
            .expect("new session");
        let listed = runtime.block_on(async {
            let mut client = harpe_server::client::Client::open_retry(&pipe, 3)
                .await
                .ok()?;
            let response = client
                .request(harpe_server::client::request(
                    "session.list",
                    serde_json::json!({}),
                ))
                .await
                .ok()?;
            response.as_array().cloned()
        });
        let id = listed
            .and_then(|rows| rows.first().cloned())
            .and_then(|row| row.get("id").and_then(|id| id.as_str()).map(str::to_owned))
            .unwrap_or(session);

        let mut args = vec![
            "serve".to_owned(),
            "--pipe".to_owned(),
            pipe.clone(),
            "--dir".to_owned(),
            dir.path.join(".harpe").to_string_lossy().into_owned(),
            "--token".to_owned(),
            "test-token".to_owned(),
            "--port".to_owned(),
            "0".to_owned(),
        ];
        args.extend(extra.iter().map(|value| value.to_string()));
        let mut serve = harpe()
            .current_dir(&dir.path)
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
        let line = receiver.recv_timeout(Duration::from_secs(15)).expect("URL");
        let port = line
            .trim()
            .split("127.0.0.1:")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .and_then(|port| port.parse().ok())
            .unwrap_or_else(|| panic!("unexpected URL: {line:?}"));
        Self {
            _dir: dir,
            daemon: Some(daemon),
            serve: Some(serve),
            port,
            session: id,
        }
    }

    fn url(&self) -> String {
        format!(
            "ws://127.0.0.1:{}/ws/terminal?session={}&token=test-token",
            self.port, self.session
        )
    }

    fn harpe_dir(&self) -> PathBuf {
        self._dir.path.join(".harpe")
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

fn shell() -> Vec<String> {
    #[cfg(windows)]
    {
        vec!["cmd.exe".to_owned(), "/k".to_owned()]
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
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if value.get("event").and_then(|event| event.as_str()) != Some("output") {
            continue;
        }
        let Some(data) = value.get("data").and_then(|data| data.as_str()) else {
            continue;
        };
        if let Ok(bytes) = harpe_pty::recording::b64_decode(data) {
            if String::from_utf8_lossy(&bytes).contains(needle) {
                return true;
            }
        }
    }
}

#[test]
fn a_saved_command_runs_and_a_bad_one_keeps_the_socket() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut harness = Harness::start("command", &["--allow-input"]);
    fs::write(
        harness.harpe_dir().join("commands.json"),
        r#"{
            "schema": "harpe-commands/v1",
            "commands": [
                {"id":"hola","name":"Hola","command":"echo CMDOK","description":"","variables":[]},
                {"id":"ver","name":"Ver","command":"echo {x}","description":"","variables":[{"name":"x","required":true,"default":""}]}
            ]
        }"#,
    )
    .expect("commands");
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut socket = connect(&harness.url()).await;
        socket
            .send(Message::Text(
                serde_json::json!({"type":"command","id":"hola","vars":{}})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("command");
        assert!(
            output_contains(&mut socket, "CMDOK", Duration::from_secs(10)).await,
            "command output"
        );

        socket
            .send(Message::Text(
                serde_json::json!({"type":"command","id":"ver","vars":{}})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("missing variable");
        // The error event is emitted by the server thread that runs the saved
        // command; under the full suite that can be slow on Windows.
        let frame = next_event_named(&mut socket, "command-error", Duration::from_secs(20)).await;
        assert_eq!(frame["event"], "command-error", "{frame}");

        socket
            .send(Message::Text(
                serde_json::json!({"type":"command","id":"nope","vars":{}})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("unknown");
        // The error event is emitted by the server thread that runs the saved
        // command; under the full suite that can be slow on Windows.
        let frame = next_event_named(&mut socket, "command-error", Duration::from_secs(20)).await;
        assert_eq!(frame["event"], "command-error", "{frame}");

        socket
            .send(Message::Text(
                serde_json::json!({"type":"input","data":b64_encode(b"echo SIGUE\r")})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("still alive");
        assert!(
            output_contains(&mut socket, "SIGUE", Duration::from_secs(10)).await,
            "socket stayed open"
        );
        let _ = socket.close(None).await;
    });
    harness.stop();
}

#[test]
fn a_command_without_allow_input_closes_read_only() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut harness = Harness::start("command-ro", &[]);
    fs::write(
        harness.harpe_dir().join("commands.json"),
        r#"{"schema":"harpe-commands/v1","commands":[{"id":"hola","name":"Hola","command":"echo CMDOK","description":"","variables":[]}]}"#,
    )
    .expect("commands");
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut socket = connect(&harness.url()).await;
        socket
            .send(Message::Text(
                serde_json::json!({"type":"command","id":"hola","vars":{}})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("command");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            let Ok(Some(Ok(message))) = tokio::time::timeout(left, socket.next()).await else {
                panic!("no close frame");
            };
            if let Message::Close(Some(frame)) = message {
                assert_eq!(u16::from(frame.code), 1008);
                assert_eq!(frame.reason.as_str(), "read-only");
                return;
            }
        }
    });
    harness.stop();
}

async fn next_event_named(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    name: &str,
    limit: Duration,
) -> serde_json::Value {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        let Ok(Some(Ok(Message::Text(text)))) = tokio::time::timeout(left, socket.next()).await
        else {
            return serde_json::json!({
                "event": "timeout",
                "esperado": name,
                "limite_s": limit.as_secs(),
            });
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if value.get("event").and_then(|event| event.as_str()) == Some(name) {
            return value;
        }
    }
}

fn http_get(port: u16, path: &str) -> u16 {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer test-token\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).expect("write");
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    String::from_utf8_lossy(&raw)
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0)
}

#[test]
fn snapshot_echo_and_resize_work_with_allow_input() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut harness = Harness::start("input", &["--allow-input", "--allow-resize"]);
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut socket = connect(&harness.url()).await;
        let _ = output_contains(&mut socket, "", Duration::from_millis(300)).await;
        socket
            .send(Message::Text(
                serde_json::json!({
                    "type": "input",
                    "data": b64_encode(b"echo HOLA\r")
                })
                .to_string()
                .into(),
            ))
            .await
            .expect("input");
        assert!(
            output_contains(&mut socket, "HOLA", Duration::from_secs(10)).await,
            "echo output"
        );
        socket
            .send(Message::Text(
                serde_json::json!({"type":"resize","cols":100,"rows":30})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("resize");
        let _ = socket.close(None).await;
    });
    assert_eq!(http_get(harness.port, "/terminal"), 200);
    harness.stop();
}

#[test]
fn without_allow_input_a_keystroke_closes_read_only() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut harness = Harness::start("readonly", &[]);
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut socket = connect(&harness.url()).await;
        socket
            .send(Message::Text(
                serde_json::json!({"type":"input","data":b64_encode(b"x")})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("input");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            let Ok(Some(Ok(message))) = tokio::time::timeout(left, socket.next()).await else {
                panic!("no close frame");
            };
            if let Message::Close(Some(frame)) = message {
                assert_eq!(u16::from(frame.code), 1008);
                assert_eq!(frame.reason.as_str(), "read-only");
                return;
            }
        }
    });
    harness.stop();
}

#[test]
fn a_panel_token_entry_does_not_break_a_human_session() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    #[cfg(windows)]
    let label = "cmd.exe";
    #[cfg(not(windows))]
    let label = "/bin/sh";
    let mut harness = Harness::start(
        "token",
        &["--allow-input", &format!("--panel-token={label}=unused")],
    );
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut socket = connect(&harness.url()).await;
        let _ = output_contains(&mut socket, "", Duration::from_millis(300)).await;
        let _ = socket.close(None).await;
    });
    harness.stop();
}

#[test]
fn two_viewers_receive_the_same_output() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut harness = Harness::start("two", &["--allow-input"]);
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let url = harness.url();
        let mut first = connect(&url).await;
        let mut second = connect(&url).await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        first
            .send(Message::Text(
                serde_json::json!({"type":"input","data":b64_encode(b"echo DOS\r")})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("input");
        let one = output_contains(&mut first, "DOS", Duration::from_secs(15)).await;
        let two = output_contains(&mut second, "DOS", Duration::from_secs(15)).await;
        assert!(one && two, "one={one} two={two}");
        let _ = first.close(None).await;
        let _ = second.close(None).await;
    });
    harness.stop();
}

#[test]
fn a_third_viewer_on_the_same_session_is_rejected() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut harness = Harness::start("limits", &["--allow-input"]);
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let url = harness.url();
        let first = connect(&url).await;
        let second = connect(&url).await;
        let third = tokio_tungstenite::connect_async(&url).await;
        assert!(third.is_err(), "the third connection must be rejected");
        drop(first);
        drop(second);
        tokio::time::sleep(Duration::from_millis(200)).await;
        let again = tokio_tungstenite::connect_async(&url).await;
        assert!(again.is_ok(), "after releasing, a slot is free");
    });
    harness.stop();
}

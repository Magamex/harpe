//! End-to-end tests against a real `harpe server serve` process.
//!
//! The daemon is now a subcommand of the single `harpe` binary; this suite
//! lives in harpe-tui so `CARGO_BIN_EXE_harpe` is available. Shell commands are
//! built per platform so the same tests run in Windows, macOS and Linux CI.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, ensure, Context, Result};
use harpe_server::client::{request, Client};
use harpe_server::protocol;
use harpe_server::session::SCROLLBACK_LIMIT;
use serde_json::{json, Value};
use tokio::time::Instant;

struct Daemon {
    pipe: String,
    child: Child,
    // Windows refuses concurrent first_pipe_instance creations in some runs.
    _lock: MutexGuard<'static, ()>,
}

static DAEMON_LOCK: Mutex<()> = Mutex::new(());

fn shell_command(script: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        vec!["cmd.exe".into(), "/c".into(), script.into()]
    }
    #[cfg(not(windows))]
    {
        vec!["/bin/sh".into(), "-c".into(), script.into()]
    }
}

fn unique_pipe() -> String {
    // Short on purpose: on Unix the pipe maps to `$TMPDIR/harpe-<name>.sock`
    // and `sun_path` is only 104 bytes on macOS.
    static NEXT_PIPE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let id = NEXT_PIPE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!(r"\\.\pipe\harpe-s{}-{id}", std::process::id())
}

impl Daemon {
    async fn start() -> Result<Self> {
        let lock = DAEMON_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let pipe = unique_pipe();
        let child = Command::new(env!("CARGO_BIN_EXE_harpe"))
            .args(["server", "serve", "--pipe", &pipe])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .context("spawn harpe server serve")?;
        Ok(Self {
            pipe,
            child,
            _lock: lock,
        })
    }

    async fn stop(&mut self) -> Result<()> {
        let mut client = Client::open_retry(&self.pipe, 60).await?;
        let response = client.request(json!({ "method": "shutdown" })).await?;
        ensure!(response["ok"] == true, "shutdown failed: {response}");
        let status = self.child.wait().context("wait for daemon")?;
        ensure!(status.success(), "daemon exited with {status}");
        Ok(())
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn create_session(client: &mut Client, command: &[String]) -> Result<String> {
    create_session_in(client, command, None).await
}

async fn create_session_in(
    client: &mut Client,
    command: &[String],
    cwd: Option<&Path>,
) -> Result<String> {
    let mut params = json!({
        "command": command,
        "cols": 80,
        "rows": 24,
    });
    if let Some(cwd) = cwd {
        params["cwd"] = json!(cwd.to_string_lossy());
    }
    let response = client.request(request("session.create", params)).await?;
    let id = response
        .get("id")
        .and_then(Value::as_str)
        .with_context(|| format!("session.create failed: {response}"))?;
    Ok(id.to_owned())
}

fn pwd_command() -> Vec<String> {
    #[cfg(windows)]
    {
        shell_command("cd")
    }
    #[cfg(not(windows))]
    {
        shell_command("pwd")
    }
}

async fn wait_for_output(client: &mut Client, needle: &str, timeout: Duration) -> Result<String> {
    let deadline = Instant::now() + timeout;
    let mut collected = String::new();

    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!("no output containing {needle:?}; received {collected:?}");
        }
        match tokio::time::timeout(remaining, client.next_event()).await {
            Ok(Ok(Some(event))) if protocol::kind(&event) == Some("output") => {
                if let Some(data) = event.get("data").and_then(Value::as_str) {
                    let bytes = protocol::b64_decode(data)?;
                    collected.push_str(&String::from_utf8_lossy(&bytes));
                    if collected.contains(needle) {
                        return Ok(collected);
                    }
                }
            }
            Ok(Ok(Some(_))) => {}
            Ok(Ok(None)) => bail!("pipe closed while waiting for output"),
            Ok(Err(error)) => return Err(error),
            Err(_) => bail!("timed out waiting for {needle:?}; received {collected:?}"),
        }
    }
}

#[test]
fn unified_binary_exposes_every_subcommand() {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .arg("--help")
        .output()
        .expect("run harpe --help");
    assert!(output.status.success(), "harpe --help failed");
    let help = String::from_utf8_lossy(&output.stdout);
    for name in ["view", "replay", "agents", "mux", "server"] {
        assert!(help.contains(name), "missing {name} in --help: {help}");
    }
    assert!(
        !help.contains("harped"),
        "daemon must not be a separate CLI"
    );

    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["server", "--help"])
        .output()
        .expect("run harpe server --help");
    assert!(output.status.success(), "harpe server --help failed");
    let help = String::from_utf8_lossy(&output.stdout);
    for name in [
        "serve",
        "list",
        "new",
        "delegate",
        "delegate-send",
        "close",
        "attach",
        "stats",
        "shutdown",
    ] {
        assert!(
            help.contains(name),
            "missing {name} in server --help: {help}"
        );
    }

    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["server", "new", "--help"])
        .output()
        .expect("run harpe server new --help");
    assert!(output.status.success(), "harpe server new --help failed");
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(
        help.contains("--cwd"),
        "missing --cwd in new --help: {help}"
    );
}

#[tokio::test]
async fn test_ping() -> Result<()> {
    let mut daemon = Daemon::start().await?;
    let mut client = Client::open_retry(&daemon.pipe, 60).await?;

    let response = client.request(json!({ "method": "ping" })).await?;
    assert_eq!(response["ok"], true);
    assert!(response["pid"].as_u64().unwrap_or(0) > 0);

    daemon.stop().await
}

#[tokio::test]
async fn test_session_lifecycle() -> Result<()> {
    let mut daemon = Daemon::start().await?;
    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    let id = create_session(&mut client, &shell_command("echo HELLO")).await?;

    let attached = client
        .request(request("session.attach", json!({ "id": id })))
        .await?;
    assert_eq!(attached["ok"], true);
    let output = wait_for_output(&mut client, "HELLO", Duration::from_secs(5)).await?;
    assert!(output.contains("HELLO"));
    client.send_event(json!({ "event": "detach" })).await?;

    // A detach ends the streaming connection; control messages need a new one.
    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    let closed = client
        .request(request("session.close", json!({ "id": id })))
        .await?;
    assert_eq!(closed["ok"], true);

    let listed = client.request(request("session.list", json!({}))).await?;
    assert_eq!(listed.as_array().map(Vec::len), Some(0));

    daemon.stop().await
}

#[tokio::test]
async fn test_session_create_honors_cwd() -> Result<()> {
    let mut daemon = Daemon::start().await?;
    let mut client = Client::open_retry(&daemon.pipe, 60).await?;

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("harpe cwd {}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).context("create temp cwd")?;

    let id = create_session_in(&mut client, &pwd_command(), Some(&dir)).await?;
    let attached = client
        .request(request("session.attach", json!({ "id": id })))
        .await?;
    assert_eq!(attached["ok"], true);

    let expected = dir.to_string_lossy().to_string();
    let output = wait_for_output(&mut client, &expected, Duration::from_secs(5)).await?;
    assert!(
        output.to_lowercase().contains(&expected.to_lowercase()),
        "session did not start in {expected:?}: {output:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
    daemon.stop().await
}

#[tokio::test]
async fn test_reconnect() -> Result<()> {
    let mut daemon = Daemon::start().await?;
    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    let id = create_session(&mut client, &shell_command("echo HELLO")).await?;

    let started = Instant::now();
    let attached = client
        .request(request("session.attach", json!({ "id": id })))
        .await?;
    assert_eq!(attached["ok"], true);
    let first = wait_for_output(&mut client, "HELLO", Duration::from_secs(5)).await?;
    let first_latency = started.elapsed();
    assert!(first.contains("HELLO"));
    assert!(
        first_latency < Duration::from_secs(1),
        "first attach took {first_latency:?}"
    );
    client.send_event(json!({ "event": "detach" })).await?;

    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    let started_again = Instant::now();
    let attached = client
        .request(request("session.attach", json!({ "id": id })))
        .await?;
    assert_eq!(attached["ok"], true);
    let restored = wait_for_output(&mut client, "HELLO", Duration::from_secs(5)).await?;
    let reconnect_latency = started_again.elapsed();
    assert!(
        restored.contains("HELLO"),
        "scrollback was lost: {restored:?}"
    );
    assert!(
        reconnect_latency < Duration::from_secs(1),
        "reconnect took {reconnect_latency:?}"
    );
    client.send_event(json!({ "event": "detach" })).await?;

    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    assert_eq!(
        client
            .request(request("session.close", json!({ "id": id })))
            .await?["ok"],
        true
    );
    daemon.stop().await
}

#[tokio::test]
async fn test_session_survives_client_drop() -> Result<()> {
    let mut daemon = Daemon::start().await?;
    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    let id = create_session(&mut client, &shell_command("sleep 30")).await?;

    let attached = client
        .request(request("session.attach", json!({ "id": id })))
        .await?;
    assert_eq!(attached["ok"], true);
    drop(client);

    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    let listed = client.request(request("session.list", json!({}))).await?;
    let sessions = listed.as_array().expect("session.list must be an array");
    let session = sessions
        .iter()
        .find(|entry| entry["id"] == id)
        .expect("session disappeared after client drop");
    assert_eq!(session["alive"], true);

    assert_eq!(
        client
            .request(request("session.close", json!({ "id": id })))
            .await?["ok"],
        true
    );
    daemon.stop().await
}

#[tokio::test]
async fn test_scrollback_cap() -> Result<()> {
    let mut daemon = Daemon::start().await?;
    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    let flood = if cfg!(windows) {
        "for /L %i in (1,1,12000) do @echo LINE_%i"
    } else {
        "i=1; while [ $i -le 12000 ]; do echo LINE_$i; i=$((i+1)); done"
    };
    let id = create_session(&mut client, &shell_command(flood)).await?;

    let deadline = Instant::now() + Duration::from_secs(20);
    let lines = loop {
        let stats = client
            .request(request("session.stats", json!({ "id": id })))
            .await?;
        let lines = stats["lines"].as_u64().context("stats without lines")?;
        assert!(
            lines <= SCROLLBACK_LIMIT as u64,
            "scrollback exceeded the cap: {lines}"
        );
        if stats["alive"] == false || lines == SCROLLBACK_LIMIT as u64 {
            break lines;
        }
        if Instant::now() >= deadline {
            bail!("timed out filling scrollback; lines={lines}");
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert!(lines > 0, "session produced no lines");
    assert!(lines <= SCROLLBACK_LIMIT as u64);

    assert_eq!(
        client
            .request(request("session.close", json!({ "id": id })))
            .await?["ok"],
        true
    );
    daemon.stop().await
}

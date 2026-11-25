//! End-to-end tests against a real `harped` process.

use std::process::{Child, Command, Stdio};
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use harpe_server::client::{request, Client};
use harpe_server::protocol;
use harpe_server::session::SCROLLBACK_LIMIT;
use serde_json::{json, Value};
use tokio::time::Instant;
use uuid::Uuid;

struct Daemon {
    pipe: String,
    child: Child,
}

impl Daemon {
    async fn start() -> Result<Self> {
        let pipe = format!(r"\\.\pipe\harpe-test-{}", Uuid::new_v4());
        let child = Command::new(env!("CARGO_BIN_EXE_harped"))
            .arg("serve")
            .arg("--pipe")
            .arg(&pipe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .context("spawn harped")?;
        Ok(Self { pipe, child })
    }

    async fn stop(&mut self) -> Result<()> {
        let mut client = Client::open_retry(&self.pipe, 40).await?;
        let response = client.request(json!({ "method": "shutdown" })).await?;
        ensure!(response["ok"] == true, "shutdown failed: {response}");
        let status = self.child.wait().context("wait for harped")?;
        ensure!(status.success(), "harped exited with {status}");
        Ok(())
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn create_session(client: &mut Client, command: &[&str]) -> Result<String> {
    let response = client
        .request(request(
            "session.create",
            json!({
                "command": command,
                "cols": 80,
                "rows": 24,
            }),
        ))
        .await?;
    let id = response
        .get("id")
        .and_then(Value::as_str)
        .with_context(|| format!("session.create failed: {response}"))?;
    Ok(id.to_owned())
}

async fn wait_for_output(
    client: &mut Client,
    needle: &str,
    timeout: Duration,
) -> Result<String> {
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
            Err(_) => bail!("timed out waiting for {needle:?}"),
        }
    }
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
    let id = create_session(&mut client, &["cmd.exe", "/c", "echo HELLO"]).await?;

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

    let listed = client
        .request(request("session.list", json!({})))
        .await?;
    assert_eq!(listed.as_array().map(Vec::len), Some(0));

    daemon.stop().await
}

#[tokio::test]
async fn test_reconnect() -> Result<()> {
    let mut daemon = Daemon::start().await?;
    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    let id = create_session(&mut client, &["cmd.exe", "/c", "echo HELLO"]).await?;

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
    assert!(restored.contains("HELLO"), "scrollback was lost: {restored:?}");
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
    let id = create_session(
        &mut client,
        &["cmd.exe", "/c", "ping -n 30 127.0.0.1 >nul"],
    )
    .await?;

    let attached = client
        .request(request("session.attach", json!({ "id": id })))
        .await?;
    assert_eq!(attached["ok"], true);
    drop(client);

    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    let listed = client
        .request(request("session.list", json!({})))
        .await?;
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
    let id = create_session(
        &mut client,
        &[
            "cmd.exe",
            "/c",
            "for /L %i in (1,1,12000) do @echo LINE_%i",
        ],
    )
    .await?;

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

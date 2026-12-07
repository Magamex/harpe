//! Editing a queued message: replace keeps order/id and drains the new text.

use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use harpe_client::protocol::{b64_decode, b64_encode};
use harpe_server::client::{request, Client};
use harpe_tui::queue::{decide, Drain, Queue, MAX_MESSAGE_CHARS, MAX_MESSAGE_LINES};
use serde_json::{json, Value};
use tokio::time::Instant;

struct Daemon {
    pipe: String,
    child: Child,
    _lock: MutexGuard<'static, ()>,
}

static DAEMON_LOCK: Mutex<()> = Mutex::new(());

impl Daemon {
    async fn start() -> Result<Self> {
        let lock = DAEMON_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Short on purpose: on Unix the pipe maps to `$TMPDIR/harpe-<name>.sock`
        // and `sun_path` is only 104 bytes on macOS.
        static NEXT_PIPE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let id = NEXT_PIPE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let pipe = format!(r"\\.\pipe\harpe-qe{}-{id}", std::process::id());
        let child = Command::new(env!("CARGO_BIN_EXE_harpe"))
            .args(["server", "serve", "--pipe", &pipe])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .context("spawn server")?;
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
        let status = self.child.wait().context("wait daemon")?;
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

fn interactive() -> Vec<String> {
    #[cfg(windows)]
    {
        vec!["cmd.exe".into()]
    }
    #[cfg(not(windows))]
    {
        vec!["/bin/sh".into()]
    }
}

async fn create(client: &mut Client, command: Vec<String>) -> Result<String> {
    let response = client
        .request(request(
            "session.create",
            json!({ "command": command, "cols": 90, "rows": 24 }),
        ))
        .await?;
    response
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .with_context(|| format!("session.create failed: {response}"))
}

async fn attach(client: &mut Client, id: &str) -> Result<()> {
    let response = client
        .request(request("session.attach", json!({ "id": id })))
        .await?;
    ensure!(response["ok"] == true, "attach failed: {response}");
    Ok(())
}

async fn send_line(client: &mut Client, text: &str) -> Result<()> {
    client
        .send_event(json!({
            "event": "input",
            "data": b64_encode(format!("{text}\r").as_bytes()),
        }))
        .await
}

async fn wait_for(client: &mut Client, needle: &str, timeout: Duration) -> Result<()> {
    let deadline = Instant::now() + timeout;
    let mut collected = String::new();
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!("no output containing {needle:?}; received {collected:?}");
        }
        match tokio::time::timeout(remaining, client.next_event()).await {
            Ok(Ok(Some(event))) if event.get("event") == Some(&Value::from("output")) => {
                let data = event
                    .get("data")
                    .and_then(Value::as_str)
                    .context("output without data")?;
                collected.push_str(&String::from_utf8_lossy(&b64_decode(data)?));
                if collected.contains(needle) {
                    return Ok(());
                }
            }
            Ok(Ok(Some(_))) => {}
            Ok(Ok(None)) => bail!("pipe closed while waiting for {needle:?}"),
            Ok(Err(error)) => return Err(error),
            Err(_) => bail!("timed out waiting for {needle:?}"),
        }
    }
}

#[test]
fn editing_the_first_message_drains_the_new_text_then_the_second() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut daemon = Daemon::start().await.unwrap();
        let mut control = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        let id = create(&mut control, interactive()).await.unwrap();
        let mut attached = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        attach(&mut attached, &id).await.unwrap();

        let mut queue = Queue::default();
        queue.enqueue("echo EDIT_ONE").unwrap();
        queue.enqueue("echo EDIT_TWO").unwrap();
        let first_id = queue.entries()[0].id;
        let second_id = queue.entries()[1].id;
        queue.replace(first_id, "echo EDIT_NEW", false).unwrap();
        assert_eq!(queue.entries()[0].id, first_id);
        assert_eq!(queue.entries()[1].id, second_id);

        let Drain::Send(first) = decide(&mut queue, "Done", "Working", false) else {
            panic!("first");
        };
        send_line(&mut attached, &first).await.unwrap();
        wait_for(&mut attached, "EDIT_NEW", Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(decide(&mut queue, "Working", "Done", false), Drain::None);
        let Drain::Send(second) = decide(&mut queue, "Done", "Working", false) else {
            panic!("second");
        };
        send_line(&mut attached, &second).await.unwrap();
        wait_for(&mut attached, "EDIT_TWO", Duration::from_secs(5))
            .await
            .unwrap();

        control
            .request(request("session.close", json!({ "id": id })))
            .await
            .unwrap();
        daemon.stop().await.unwrap();
    });
}

#[test]
fn replace_rejects_paste_and_invalid_text_without_changing_the_original() {
    let mut queue = Queue::default();
    queue.enqueue("original").unwrap();
    let id = queue.entries()[0].id;
    assert_eq!(
        queue.replace(id, "uno\ndos", false).unwrap_err(),
        "el panel no acepta pegado"
    );
    assert_eq!(
        queue
            .replace(id, &"x".repeat(MAX_MESSAGE_CHARS + 1), true)
            .unwrap_err(),
        "el mensaje supera 2.000 caracteres"
    );
    let forty_one = (1..=MAX_MESSAGE_LINES + 1)
        .map(|line| format!("l{line}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        queue.replace(id, &forty_one, true).unwrap_err(),
        "el mensaje supera 40 líneas"
    );
    assert_eq!(
        queue.replace(id, "\u{1b}", true).unwrap_err(),
        "el mensaje no admite controles"
    );
    assert_eq!(queue.entries()[0].text, "original");
}

#[test]
fn replace_a_missing_message_does_not_create_one() {
    let mut queue = Queue::default();
    queue.enqueue("uno").unwrap();
    assert_eq!(
        queue.replace(999, "otro", true).unwrap_err(),
        "el mensaje ya no está"
    );
    assert_eq!(queue.len(), 1);
    assert_eq!(queue.entries()[0].text, "uno");
}

#[test]
fn an_unchanged_replacement_is_a_valid_noop() {
    let mut queue = Queue::default();
    queue.enqueue("igual").unwrap();
    let id = queue.entries()[0].id;
    queue.replace(id, "igual", true).unwrap();
    assert_eq!(queue.entries()[0].id, id);
    assert_eq!(queue.entries()[0].text, "igual");
}

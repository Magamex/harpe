//! Multiline queue/broadcast contracts: raw newlines only travel inside a
//! bracketed-paste block, and a panel without mode 2004 keeps the typed path.

use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use crossterm::event::{KeyCode, KeyModifiers};
use harpe_client::protocol::{b64_decode, b64_encode};
use harpe_server::client::{request, Client};
use harpe_tui::broadcast::{plan, Broadcast};
use harpe_tui::fan::FanTarget;
use harpe_tui::message::{Editor, KeyResult, TRUNCATED_PASTE};
use harpe_tui::queue::{decide, Drain, Queue, MAX_MESSAGE_CHARS};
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
        let pipe = format!(r"\\.\pipe\harpe-ml{}-{id}", std::process::id());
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
fn a_single_line_on_a_panel_without_2004_is_typed_and_the_session_survives() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut daemon = Daemon::start().await.unwrap();
        let mut control = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        let id = create(&mut control, interactive()).await.unwrap();
        let mut attached = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        attach(&mut attached, &id).await.unwrap();

        let mut queue = Queue::default();
        queue.enqueue("echo MULTI_ONE").unwrap();
        // cmd.exe never requests mode 2004: the one-line message keeps the
        // typed path instead of a bracketed paste.
        let Drain::Send(text) = decide(&mut queue, "Done", "Working", false) else {
            panic!("expected a typed send");
        };
        send_line(&mut attached, &text).await.unwrap();
        wait_for(&mut attached, "MULTI_ONE", Duration::from_secs(5))
            .await
            .unwrap();

        let list = control
            .request(request("session.list", json!({})))
            .await
            .unwrap();
        let alive = list
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == id)
            .is_some_and(|entry| entry["alive"] == true);
        assert!(alive, "session died: {list}");
        control
            .request(request("session.close", json!({ "id": id })))
            .await
            .unwrap();
        daemon.stop().await.unwrap();
    });
}

#[test]
fn a_multiline_message_on_a_panel_without_2004_is_rejected_at_enqueue() {
    let mut queue = Queue::default();
    assert_eq!(
        queue.enqueue_with("uno\ndos", false).unwrap_err(),
        "el panel no acepta pegado"
    );
    assert!(queue.is_empty());

    queue.enqueue_with("uno\ndos", true).unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue.entries()[0].text, "uno\ndos");
}

#[test]
fn a_multiline_broadcast_with_one_target_without_2004_rejects_everything() {
    let targets = [
        FanTarget {
            id: "a".to_owned(),
            label: "fan1".to_owned(),
            problem: None,
            supports_paste: true,
        },
        FanTarget {
            id: "b".to_owned(),
            label: "fan2".to_owned(),
            problem: None,
            supports_paste: false,
        },
    ];
    let queues = HashMap::from([
        ("a".to_owned(), Queue::default()),
        ("b".to_owned(), Queue::default()),
    ]);
    assert_eq!(
        plan(&targets, &queues, "uno\ndos"),
        Broadcast::Rejected("difundir: fan2 no acepta pegado".to_owned())
    );
    assert!(queues.values().all(Queue::is_empty));
    // The same batch of one line still reaches both panels.
    assert!(matches!(
        plan(&targets, &queues, "uno"),
        Broadcast::Queued { .. }
    ));
}

#[test]
fn a_pasted_message_of_2500_chars_stops_at_2000_with_the_footer() {
    let mut editor = Editor::new();
    editor.paste(&"x".repeat(2_500));
    assert_eq!(editor.chars(), MAX_MESSAGE_CHARS);
    assert_eq!(editor.lines(), 1);
    assert_eq!(editor.footer(), "2.000/2.000 · 1/40 líneas · F2 enviar");
    assert_eq!(editor.warning.as_deref(), Some(TRUNCATED_PASTE));
    assert_eq!(editor.send_text().unwrap().chars().count(), 2_000);
}

#[test]
fn f2_and_ctrl_enter_send_while_enter_only_adds_a_line() {
    let mut enter = Editor::new();
    enter.text = "uno".to_owned();
    enter.cursor = 3;
    assert_eq!(
        enter.handle_key(KeyCode::Enter, KeyModifiers::NONE),
        KeyResult::Edited
    );
    assert_eq!(enter.text, "uno\n");

    let mut f2 = Editor::new();
    f2.text = "uno".to_owned();
    f2.cursor = 3;
    assert_eq!(
        f2.handle_key(KeyCode::F(2), KeyModifiers::NONE),
        KeyResult::Send
    );

    let mut chord = Editor::new();
    chord.text = "uno".to_owned();
    chord.cursor = 3;
    assert_eq!(
        chord.handle_key(KeyCode::Enter, KeyModifiers::CONTROL),
        KeyResult::Send
    );
    assert_eq!(f2.send_text().unwrap(), chord.send_text().unwrap());
    assert_eq!(enter.send_text().unwrap(), f2.send_text().unwrap());
}

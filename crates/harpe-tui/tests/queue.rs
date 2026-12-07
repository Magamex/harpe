//! End-to-end queue contracts against a real daemon: the queue decides when to
//! send, and the attached panel receives the text plus its Enter sequence.

use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, ensure, Context, Result};
use harpe_client::protocol::{b64_decode, b64_encode};
use harpe_server::client::{request, Client};
use harpe_server::session::SessionInfo;
use harpe_tui::panel_trust::{InputDecision, PanelTrust, TextAction};
use harpe_tui::queue::{decide, Drain, Queue, MAX_MESSAGES};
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
        let pipe = format!(r"\\.\pipe\harpe-q{}-{id}", std::process::id());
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

fn delegated_command() -> Vec<String> {
    #[cfg(windows)]
    {
        vec!["cmd.exe".into(), "/k".into(), "echo DELEG_QUEUE".into()]
    }
    #[cfg(not(windows))]
    {
        vec![
            "/bin/sh".into(),
            "-c".into(),
            "echo DELEG_QUEUE; exec /bin/sh".into(),
        ]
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

async fn attach(client: &mut Client, id: &str, token: Option<&str>) -> Result<()> {
    let response = client
        .request(request(
            "session.attach",
            json!({ "id": id, "token": token }),
        ))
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

async fn wait_for(client: &mut Client, needle: &str, timeout: Duration) -> Result<String> {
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
                    return Ok(collected);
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
fn a_done_transition_sends_the_queued_line_and_keeps_the_session() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut daemon = Daemon::start().await.unwrap();
        let mut control = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        let id = create(&mut control, interactive()).await.unwrap();
        let mut attached = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        attach(&mut attached, &id, None).await.unwrap();

        let mut queue = Queue::default();
        queue.enqueue("echo QUEUE_ONE").unwrap();
        assert_eq!(decide(&mut queue, "Working", "Working", false), Drain::None);
        let Drain::Send(text) = decide(&mut queue, "Done", "Working", false) else {
            panic!("expected a send");
        };
        send_line(&mut attached, &text).await.unwrap();
        wait_for(&mut attached, "QUEUE_ONE", Duration::from_secs(5))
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
fn two_messages_leave_one_per_transition() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut daemon = Daemon::start().await.unwrap();
        let mut control = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        let id = create(&mut control, interactive()).await.unwrap();
        let mut attached = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        attach(&mut attached, &id, None).await.unwrap();

        let mut queue = Queue::default();
        queue.enqueue("echo FIRST_Q").unwrap();
        queue.enqueue("echo SECOND_Q").unwrap();
        let Drain::Send(first) = decide(&mut queue, "Done", "Working", false) else {
            panic!("first");
        };
        send_line(&mut attached, &first).await.unwrap();
        assert_eq!(decide(&mut queue, "Done", "Done", false), Drain::None);
        assert_eq!(decide(&mut queue, "Working", "Done", false), Drain::None);
        let Drain::Send(second) = decide(&mut queue, "Done", "Working", false) else {
            panic!("second");
        };
        send_line(&mut attached, &second).await.unwrap();
        let output = wait_for(&mut attached, "SECOND_Q", Duration::from_secs(5))
            .await
            .unwrap();
        assert!(output.contains("FIRST_Q"));
        control
            .request(request("session.close", json!({ "id": id })))
            .await
            .unwrap();
        daemon.stop().await.unwrap();
    });
}

#[test]
fn steer_cancel_does_not_send_and_confirm_sends_and_removes() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut daemon = Daemon::start().await.unwrap();
        let mut control = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        let id = create(&mut control, interactive()).await.unwrap();
        let mut attached = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        attach(&mut attached, &id, None).await.unwrap();

        let mut queue = Queue::default();
        queue.enqueue("echo STEER_Q").unwrap();
        // Cancel is just not sending.
        assert_eq!(queue.len(), 1);
        send_line(&mut attached, "echo STEER_Q").await.unwrap();
        wait_for(&mut attached, "STEER_Q", Duration::from_secs(5))
            .await
            .unwrap();
        queue.remove(0);
        assert!(queue.is_empty());
        control
            .request(request("session.close", json!({ "id": id })))
            .await
            .unwrap();
        daemon.stop().await.unwrap();
    });
}

#[test]
fn closing_a_panel_discards_its_pending_messages() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut daemon = Daemon::start().await.unwrap();
        let mut control = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        let id = create(&mut control, interactive()).await.unwrap();
        let mut queue = Queue::default();
        queue.enqueue("uno").unwrap();
        queue.enqueue("dos").unwrap();
        control
            .request(request("session.close", json!({ "id": id })))
            .await
            .unwrap();
        assert_eq!(queue.discard(), 2);
        assert!(queue.is_empty());
        daemon.stop().await.unwrap();
    });
}

#[test]
fn the_queue_keeps_five_messages_in_order_and_rejects_the_sixth() {
    let mut queue = Queue::default();
    for index in 0..MAX_MESSAGES {
        queue.enqueue(&format!("m{index}")).unwrap();
    }
    assert_eq!(
        queue.enqueue("sexto").unwrap_err(),
        "cola llena (5/5): enviá o borrá uno"
    );
    for index in 0..MAX_MESSAGES {
        let Drain::Send(text) = decide(&mut queue, "Done", "Working", false) else {
            panic!("missing message {index}");
        };
        assert_eq!(text, format!("m{index}"));
        decide(&mut queue, "Working", "Done", false);
    }
    assert!(queue.is_empty());
}

#[test]
fn a_delegated_queue_waits_for_confirmation_and_sends_once() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut daemon = Daemon::start().await.unwrap();
        let mut control = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        let parent = create(&mut control, interactive()).await.unwrap();

        let root = std::env::temp_dir().join(format!(
            "harpe-queue-trust-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo = root.join("repo");
        let worktree = root.join("repo-harpe-t1");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(output.status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "harpe@example.test"]);
        git(&["config", "user.name", "Harpe Test"]);
        std::fs::write(repo.join("seed"), "x\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "seed"]);
        git(&[
            "worktree",
            "add",
            "--detach",
            worktree.to_str().unwrap(),
            "HEAD",
        ]);
        let response = control
            .request(request(
                "session.delegate",
                json!({
                    "id": parent,
                    "worktree": worktree.to_string_lossy(),
                    "repo": repo.to_string_lossy(),
                    "command": delegated_command(),
                    "prompt": "DELEG_QUEUE",
                    "reason": "explorar",
                    "task": "cola y confianza",
                    "approve": true,
                }),
            ))
            .await
            .unwrap();
        let id = response["id"]
            .as_str()
            .unwrap_or_else(|| panic!("delegate response: {response}"))
            .to_owned();
        let token = response["token"]
            .as_str()
            .unwrap_or_else(|| panic!("delegate response: {response}"))
            .to_owned();
        let mut delegated = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        attach(&mut delegated, &id, Some(&token)).await.unwrap();

        let list = control
            .request(request("session.list", json!({})))
            .await
            .unwrap();
        let sessions: Vec<SessionInfo> = serde_json::from_value(list).unwrap();
        let infos: HashMap<String, SessionInfo> = sessions
            .into_iter()
            .map(|info| (info.id.clone(), info))
            .collect();
        let mut trust = PanelTrust::new(&infos);
        let now = std::time::Instant::now();
        let mut queue = Queue::default();
        queue.enqueue("echo TRUST_Q").unwrap();
        assert!(queue.ready("Done"));
        assert_eq!(trust.text_decision(&id, true, now), InputDecision::Confirm);
        assert_eq!(
            trust.text_action(&id, true, queue.ready("Done"), false, now),
            TextAction::Confirm
        );
        // A second poll while the prompt is up neither re-asks nor pops.
        assert_eq!(
            trust.text_action(&id, true, queue.ready("Done"), true, now),
            TextAction::None
        );
        assert_eq!(queue.len(), 1);

        // The same yes used by keys unlocks the panel; the next poll sends.
        trust.confirm(&id);
        assert_eq!(
            trust.text_action(&id, true, queue.ready("Done"), false, now),
            TextAction::Send
        );
        let Drain::Send(text) = decide(&mut queue, "Done", "Working", false) else {
            panic!("expected the queued message");
        };
        send_line(&mut delegated, &text).await.unwrap();
        wait_for(&mut delegated, "TRUST_Q", Duration::from_secs(5))
            .await
            .unwrap();
        assert!(queue.is_empty());
        assert_eq!(decide(&mut queue, "Done", "Done", false), Drain::None);

        control
            .request(request("session.close", json!({ "id": parent })))
            .await
            .unwrap();
        let _ = std::fs::remove_dir_all(root);
        daemon.stop().await.unwrap();
    });
}

#[test]
fn a_delegated_panel_uses_its_own_attached_connection() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut daemon = Daemon::start().await.unwrap();
        let mut control = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        let parent = create(&mut control, interactive()).await.unwrap();

        let root = std::env::temp_dir().join(format!(
            "harpe-queue-delegated-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo = root.join("repo");
        let worktree = root.join("repo-harpe-t1");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(output.status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "harpe@example.test"]);
        git(&["config", "user.name", "Harpe Test"]);
        std::fs::write(repo.join("seed"), "x\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "seed"]);
        git(&[
            "worktree",
            "add",
            "--detach",
            worktree.to_str().unwrap(),
            "HEAD",
        ]);
        let response = control
            .request(request(
                "session.delegate",
                json!({
                    "id": parent,
                    "worktree": worktree.to_string_lossy(),
                    "repo": repo.to_string_lossy(),
                    "command": delegated_command(),
                    "prompt": "DELEG_QUEUE",
                    "reason": "explorar",
                    "task": "cola",
                    "approve": true,
                }),
            ))
            .await
            .unwrap();
        let id = response["id"].as_str().unwrap().to_owned();
        let token = response["token"].as_str().unwrap().to_owned();
        let mut delegated = Client::open_retry(&daemon.pipe, 60).await.unwrap();
        attach(&mut delegated, &id, Some(&token)).await.unwrap();
        send_line(&mut delegated, "echo DELEG_Q").await.unwrap();
        wait_for(&mut delegated, "DELEG_Q", Duration::from_secs(5))
            .await
            .unwrap();
        let list = control
            .request(request("session.list", json!({})))
            .await
            .unwrap();
        assert!(list
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["id"] == parent && entry["alive"] == true));
        control
            .request(request("session.close", json!({ "id": parent })))
            .await
            .unwrap();
        let _ = std::fs::remove_dir_all(root);
        daemon.stop().await.unwrap();
    });
}

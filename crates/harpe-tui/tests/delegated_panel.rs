//! End-to-end contracts for a delegated panel with a scoped token.
//!
//! A delegated session is created in a worktree, carries a per-panel token that
//! is absent from `session.list`, and needs that token plus explicit approval
//! before anybody can attach, send keys or close it. Human sessions keep the
//! old local-pipe behaviour, so older clients do not break.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, ensure, Context, Result};
use harpe_client::protocol::{b64_decode, b64_encode};
use harpe_server::client::{request, Client};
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
        let pipe = format!(r"\\.\pipe\harpe-dp{}-{id}", std::process::id());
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

struct Sandbox {
    root: PathBuf,
    repo: PathBuf,
    worktree: PathBuf,
}

impl Sandbox {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "harpe-delegated-panel-{label}-{}-{nanos}",
            std::process::id()
        ));
        let repo = root.join("repo");
        let worktree = root.join("repo-harpe-tarea");
        std::fs::create_dir_all(&repo).unwrap();
        // A real repo and a real worktree: `session.retire` uses the same
        // `git worktree remove --force` as the CLI.
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "harpe@example.test"]);
        git(&["config", "user.name", "Harpe Test"]);
        std::fs::write(repo.join("README.md"), "semilla\n").unwrap();
        git(&["add", "README.md"]);
        git(&["commit", "-q", "-m", "seed"]);
        git(&[
            "worktree",
            "add",
            "--detach",
            display(&worktree).as_str(),
            "HEAD",
        ]);
        Self {
            root,
            repo,
            worktree,
        }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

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

fn cwd_script(prompt: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        shell_command(&format!("echo {prompt} & cd"))
    }
    #[cfg(not(windows))]
    {
        shell_command(&format!("echo {prompt}; pwd"))
    }
}

fn interactive_script(prompt: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        shell_command(&format!("echo {prompt} & cmd.exe"))
    }
    #[cfg(not(windows))]
    {
        shell_command(&format!("echo {prompt}; exec /bin/sh"))
    }
}

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

async fn create_parent(client: &mut Client) -> Result<String> {
    let response = client
        .request(request(
            "session.create",
            json!({
                "command": shell_command("echo HUMAN_PARENT"),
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

// The wire params mirror the protocol fields one by one; a bundle would hide
// which field a test actually changes.
#[allow(clippy::too_many_arguments)]
fn delegate_params(
    parent: &str,
    token: Option<&str>,
    sandbox: &Sandbox,
    command: &[String],
    prompt: &str,
    reason: &str,
    task: Option<&str>,
    candidate: Option<&str>,
) -> Value {
    json!({
        "id": parent,
        "token": token,
        "worktree": display(&sandbox.worktree),
        "repo": display(&sandbox.repo),
        "command": command,
        "prompt": prompt,
        "reason": reason,
        "task": task,
        "candidate": candidate,
        "approve": true,
    })
}

async fn delegate(client: &mut Client, params: Value) -> Result<Value> {
    client.request(request("session.delegate", params)).await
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
            Ok(Ok(None)) => bail!("pipe closed while waiting for output"),
            Ok(Err(error)) => return Err(error),
            Err(_) => bail!("timed out waiting for {needle:?}"),
        }
    }
}

async fn close_delegated(client: &mut Client, id: &str, token: &str) -> Result<()> {
    let response = client
        .request(request(
            "session.close",
            json!({ "id": id, "token": token, "approve": true }),
        ))
        .await?;
    ensure!(response["ok"] == true, "close failed: {response}");
    Ok(())
}

#[tokio::test]
async fn a_delegated_panel_uses_the_worktree_and_a_scoped_token() -> Result<()> {
    let mut daemon = Daemon::start().await?;
    let sandbox = Sandbox::new("worktree");
    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    let parent = create_parent(&mut client).await?;
    let prompt = "HANDOFF_WORKTREE";
    let created = delegate(
        &mut client,
        delegate_params(
            &parent,
            None,
            &sandbox,
            &cwd_script(prompt),
            prompt,
            "explorar",
            Some("tarea-1"),
            Some(&"a".repeat(64)),
        ),
    )
    .await?;
    let id = created
        .get("id")
        .and_then(Value::as_str)
        .context("delegation failed")?
        .to_owned();
    let token = created
        .get("token")
        .and_then(Value::as_str)
        .context("delegation did not return a token")?
        .to_owned();
    assert_eq!(created["ok"], true);
    assert_eq!(created["reason"], "explorar");
    assert_eq!(created["depth"], 1);
    assert_eq!(created["panels"], 1);
    assert_eq!(created["task"], "tarea-1");
    assert_eq!(created["candidate"], "a".repeat(64));

    let listed = client.request(request("session.list", json!({}))).await?;
    let wire = serde_json::to_string(&listed)?;
    assert!(
        !wire.contains(&token),
        "session.list leaked the panel token"
    );
    assert!(wire.contains(&id));
    let entries = listed.as_array().context("session.list is not an array")?;
    let panel_info = entries
        .iter()
        .find(|entry| entry["id"] == id)
        .context("delegated panel missing from session.list")?;
    let parent_info = entries
        .iter()
        .find(|entry| entry["id"] == parent)
        .context("parent missing from session.list")?;
    assert_eq!(panel_info["delegated"], true, "delegated flag missing");
    assert_eq!(
        parent_info["delegated"], false,
        "a human session is not delegated"
    );

    let denied = client
        .request(request("session.attach", json!({ "id": id })))
        .await?;
    assert_eq!(denied["ok"], false);
    assert!(denied["error"].as_str().unwrap_or("").contains("token"));

    let attached = client
        .request(request(
            "session.attach",
            json!({ "id": id, "token": token }),
        ))
        .await?;
    assert_eq!(attached["ok"], true, "{attached}");
    let marker = sandbox
        .worktree
        .file_name()
        .and_then(|name| name.to_str())
        .context("worktree name")?;
    let output = wait_for_output(&mut client, marker, Duration::from_secs(5)).await?;
    let normalised = output.replace('\\', "/").to_ascii_lowercase();
    let worktree = display(&sandbox.worktree)
        .replace('\\', "/")
        .to_ascii_lowercase();
    assert!(normalised.contains(&worktree), "cwd was {output:?}");
    client.send_event(json!({ "event": "detach" })).await?;

    let mut control = Client::open_retry(&daemon.pipe, 60).await?;
    let unapproved = control
        .request(request(
            "session.close",
            json!({ "id": id, "token": token }),
        ))
        .await?;
    assert_eq!(unapproved["ok"], false);
    assert!(unapproved["error"]
        .as_str()
        .unwrap_or("")
        .contains("aprobación"));
    close_delegated(&mut control, &id, &token).await?;
    assert_eq!(
        control
            .request(request("session.close", json!({ "id": parent })))
            .await?["ok"],
        true
    );
    daemon.stop().await
}

#[tokio::test]
async fn sending_keys_to_a_delegated_panel_needs_approval() -> Result<()> {
    let mut daemon = Daemon::start().await?;
    let sandbox = Sandbox::new("teclas");
    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    let parent = create_parent(&mut client).await?;
    let prompt = "HANDOFF_KEYS";
    let created = delegate(
        &mut client,
        delegate_params(
            &parent,
            None,
            &sandbox,
            &interactive_script(prompt),
            prompt,
            "verificar",
            Some("tarea-keys"),
            None,
        ),
    )
    .await?;
    let id = created["id"].as_str().context("no id")?.to_owned();
    let token = created["token"].as_str().context("no token")?.to_owned();

    let data = b64_encode(b"echo HARPE_SEND_OK\n");
    let denied = client
        .request(request(
            "session.delegate_send",
            json!({ "id": id, "token": token, "data": data }),
        ))
        .await?;
    assert_eq!(denied["ok"], false);
    assert!(denied["error"].as_str().unwrap_or("").contains("approve"));

    let wrong_token = client
        .request(request(
            "session.delegate_send",
            json!({ "id": id, "token": "otro", "approve": true, "data": data }),
        ))
        .await?;
    assert_eq!(wrong_token["ok"], false);
    assert!(wrong_token["error"]
        .as_str()
        .unwrap_or("")
        .contains("token"));

    let sent = client
        .request(request(
            "session.delegate_send",
            json!({ "id": id, "token": token, "approve": true, "data": data }),
        ))
        .await?;
    assert_eq!(sent["ok"], true, "{sent}");

    let attached = client
        .request(request(
            "session.attach",
            json!({ "id": id, "token": token }),
        ))
        .await?;
    assert_eq!(attached["ok"], true, "{attached}");
    let output = wait_for_output(&mut client, "HARPE_SEND_OK", Duration::from_secs(5)).await?;
    assert!(output.contains("HARPE_SEND_OK"));
    client.send_event(json!({ "event": "detach" })).await?;

    let mut control = Client::open_retry(&daemon.pipe, 60).await?;
    close_delegated(&mut control, &id, &token).await?;
    assert_eq!(
        control
            .request(request("session.close", json!({ "id": parent })))
            .await?["ok"],
        true
    );
    daemon.stop().await
}

#[tokio::test]
async fn depth_and_panel_limits_are_enforced_by_the_daemon() -> Result<()> {
    let mut daemon = Daemon::start().await?;
    let sandbox = Sandbox::new("limites");
    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    let parent = create_parent(&mut client).await?;
    let prompt = "HANDOFF_LIMIT";
    let params = delegate_params(
        &parent,
        None,
        &sandbox,
        &cwd_script(prompt),
        prompt,
        "explorar",
        Some("tarea-limite"),
        None,
    );
    let child = delegate(&mut client, params.clone()).await?;
    let child_id = child["id"].as_str().context("no child id")?.to_owned();
    let child_token = child["token"]
        .as_str()
        .context("no child token")?
        .to_owned();
    assert_eq!(child["depth"], 1);

    let grandchild = delegate(
        &mut client,
        delegate_params(
            &child_id,
            Some(&child_token),
            &sandbox,
            &cwd_script(prompt),
            prompt,
            "paralelo",
            Some("tarea-limite"),
            None,
        ),
    )
    .await?;
    let grand_id = grandchild["id"]
        .as_str()
        .context("no grandchild id")?
        .to_owned();
    let grand_token = grandchild["token"]
        .as_str()
        .context("no grandchild token")?
        .to_owned();
    assert_eq!(grandchild["depth"], 2);

    let too_deep = delegate(
        &mut client,
        delegate_params(
            &grand_id,
            Some(&grand_token),
            &sandbox,
            &cwd_script(prompt),
            prompt,
            "verificar",
            Some("tarea-limite"),
            None,
        ),
    )
    .await?;
    assert_eq!(too_deep["ok"], false);
    assert!(too_deep["error"]
        .as_str()
        .unwrap_or("")
        .contains("profundidad"));

    let third = delegate(&mut client, params.clone()).await?;
    assert_eq!(third["ok"], true, "{third}");
    assert_eq!(third["panels"], 3);

    let fourth = delegate(&mut client, params).await?;
    assert_eq!(fourth["ok"], false);
    assert!(fourth["error"].as_str().unwrap_or("").contains("paneles"));

    let mut control = Client::open_retry(&daemon.pipe, 60).await?;
    let third_id = third["id"].as_str().context("no third id")?.to_owned();
    let third_token = third["token"]
        .as_str()
        .context("no third token")?
        .to_owned();
    close_delegated(&mut control, &third_id, &third_token).await?;
    close_delegated(&mut control, &grand_id, &grand_token).await?;
    close_delegated(&mut control, &child_id, &child_token).await?;
    assert_eq!(
        control
            .request(request("session.close", json!({ "id": parent })))
            .await?["ok"],
        true
    );
    daemon.stop().await
}

#[tokio::test]
async fn unsafe_delegations_are_refused_without_spawning_a_panel() -> Result<()> {
    let mut daemon = Daemon::start().await?;
    let sandbox = Sandbox::new("seguro");
    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    let parent = create_parent(&mut client).await?;
    let prompt = "HANDOFF_SAFE";
    let command = cwd_script(prompt);
    let before = client.request(request("session.list", json!({}))).await?;
    let expected = before.as_array().map(Vec::len).unwrap_or_default();

    let long_prompt = "x".repeat(4_001);
    let too_long = delegate(
        &mut client,
        delegate_params(
            &parent,
            None,
            &sandbox,
            &command,
            &long_prompt,
            "explorar",
            None,
            None,
        ),
    )
    .await?;
    assert_eq!(too_long["ok"], false);
    assert!(too_long["error"].as_str().unwrap_or("").contains("4000"));

    let no_prompt = delegate(
        &mut client,
        delegate_params(
            &parent,
            None,
            &sandbox,
            &shell_command("echo sin-handoff"),
            "HANDOFF_AUSENTE",
            "explorar",
            None,
            None,
        ),
    )
    .await?;
    assert_eq!(no_prompt["ok"], false);
    assert!(no_prompt["error"].as_str().unwrap_or("").contains("prompt"));

    let unknown_reason = delegate(
        &mut client,
        delegate_params(
            &parent, None, &sandbox, &command, prompt, "oculto", None, None,
        ),
    )
    .await?;
    assert_eq!(unknown_reason["ok"], false);
    assert!(unknown_reason["error"]
        .as_str()
        .unwrap_or("")
        .contains("motivo"));

    let inside_worktree = sandbox.repo.join("worktrees/tarea");
    std::fs::create_dir_all(inside_worktree.join(".git")).unwrap();
    let mut inside = delegate_params(
        &parent, None, &sandbox, &command, prompt, "explorar", None, None,
    );
    inside["worktree"] = json!(display(&inside_worktree));
    let refused = delegate(&mut client, inside).await?;
    assert_eq!(refused["ok"], false);
    assert!(refused["error"]
        .as_str()
        .unwrap_or("")
        .contains("allow-inside"));

    let sensitive_worktree = sandbox.root.join(".ssh/clon");
    std::fs::create_dir_all(sensitive_worktree.join(".git")).unwrap();
    let mut sensitive = delegate_params(
        &parent, None, &sandbox, &command, prompt, "explorar", None, None,
    );
    sensitive["worktree"] = json!(display(&sensitive_worktree));
    let refused = delegate(&mut client, sensitive).await?;
    assert_eq!(refused["ok"], false);
    assert!(refused["error"]
        .as_str()
        .unwrap_or("")
        .contains("rechazado"));

    let mut missing_candidate = delegate_params(
        &parent, None, &sandbox, &command, prompt, "explorar", None, None,
    );
    missing_candidate["candidate"] = json!("no-es-un-hash");
    let refused = delegate(&mut client, missing_candidate).await?;
    assert_eq!(refused["ok"], false);
    assert!(refused["error"]
        .as_str()
        .unwrap_or("")
        .contains("candidato"));

    let mut unapproved_params = delegate_params(
        &parent, None, &sandbox, &command, prompt, "explorar", None, None,
    );
    unapproved_params["approve"] = json!(false);
    let without_approval = delegate(&mut client, unapproved_params).await?;
    assert_eq!(without_approval["ok"], false);
    assert!(without_approval["error"]
        .as_str()
        .unwrap_or("")
        .contains("aprobación"));

    let after = client.request(request("session.list", json!({}))).await?;
    assert_eq!(after.as_array().map(Vec::len), Some(expected));

    assert_eq!(
        client
            .request(request("session.close", json!({ "id": parent })))
            .await?["ok"],
        true
    );
    daemon.stop().await
}

#[tokio::test]
async fn retiring_a_delegated_panel_closes_it_and_removes_its_worktree() -> Result<()> {
    let mut daemon = Daemon::start().await?;
    let sandbox = Sandbox::new("retirar");
    let mut client = Client::open_retry(&daemon.pipe, 60).await?;
    let parent = create_parent(&mut client).await?;
    let prompt = "HANDOFF_RETIRE";
    let created = delegate(
        &mut client,
        delegate_params(
            &parent,
            None,
            &sandbox,
            &interactive_script(prompt),
            prompt,
            "explorar",
            Some("tarea-1"),
            Some(&"a".repeat(64)),
        ),
    )
    .await?;
    let id = created["id"]
        .as_str()
        .context("delegation failed")?
        .to_owned();
    let token = created["token"]
        .as_str()
        .context("delegation did not return a token")?
        .to_owned();

    // The public view carries the worktree for a delegated panel only.
    let listed = client.request(request("session.list", json!({}))).await?;
    let entries = listed.as_array().context("session.list is not an array")?;
    let panel = entries
        .iter()
        .find(|entry| entry["id"] == id)
        .context("delegated panel missing from session.list")?;
    let human = entries
        .iter()
        .find(|entry| entry["id"] == parent)
        .context("parent missing from session.list")?;
    assert_eq!(panel["worktree"], json!(display(&sandbox.worktree)));
    assert_eq!(panel["repo"], json!(display(&sandbox.repo)));
    assert_eq!(human["worktree"], Value::Null);
    assert_eq!(human["repo"], Value::Null);

    // Neither the token alone nor approval alone retires the panel.
    let denied = client
        .request(request("session.retire", json!({ "id": id })))
        .await?;
    assert_eq!(denied["ok"], false);
    assert!(denied["error"].as_str().unwrap_or("").contains("token"));
    let denied = client
        .request(request(
            "session.retire",
            json!({ "id": id, "token": token }),
        ))
        .await?;
    assert_eq!(denied["ok"], false);
    assert!(denied["error"]
        .as_str()
        .unwrap_or("")
        .contains("aprobación"));
    let listed = client.request(request("session.list", json!({}))).await?;
    assert!(listed
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["id"] == id));

    let retired = client
        .request(request(
            "session.retire",
            json!({ "id": id, "token": token, "approve": true }),
        ))
        .await?;
    assert_eq!(retired["ok"], true, "{retired}");
    assert_eq!(retired["worktree"], json!(display(&sandbox.worktree)));
    assert!(!sandbox.worktree.exists(), "worktree still on disk");
    let audit = std::fs::read_to_string(sandbox.repo.join(".harpe/delegations.jsonl"))?;
    assert!(audit.contains("\"action\":\"remove\""), "{audit}");

    let listed = client.request(request("session.list", json!({}))).await?;
    let entries = listed.as_array().unwrap();
    assert!(!entries.iter().any(|entry| entry["id"] == id));
    assert!(
        entries.iter().any(|entry| entry["id"] == parent),
        "the parent was closed"
    );

    // A second retire of the same id fails: the delegation is gone.
    let again = client
        .request(request(
            "session.retire",
            json!({ "id": id, "token": token, "approve": true }),
        ))
        .await?;
    assert_eq!(again["ok"], false);
    assert!(again["error"]
        .as_str()
        .unwrap_or("")
        .contains("no es un panel delegado"));

    // An unknown id is not "closed": nothing was a delegated panel.
    let unknown = client
        .request(request(
            "session.retire",
            json!({ "id": "no-existe", "token": "x", "approve": true }),
        ))
        .await?;
    assert_eq!(unknown["ok"], false);
    assert_eq!(unknown["closed"], false);
    assert!(unknown["error"]
        .as_str()
        .unwrap_or("")
        .contains("no es un panel delegado"));
    let listed = client.request(request("session.list", json!({}))).await?;
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["id"] == parent),
        "an unknown retire touched the live session"
    );

    assert_eq!(
        client
            .request(request("session.close", json!({ "id": parent })))
            .await?["ok"],
        true
    );
    daemon.stop().await
}

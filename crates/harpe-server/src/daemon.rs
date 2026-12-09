//! Daemon that accepts concurrent pipe clients and keeps sessions alive when
//! a client disconnects.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::sync::{broadcast, Mutex};

#[cfg(windows)]
use tokio::net::windows::named_pipe::{NamedPipeServer, PipeMode, ServerOptions};
#[cfg(unix)]
use tokio::net::UnixListener;

use crate::delegation;
use crate::protocol;
use crate::session::{OutputChunk, SessionInfo, SessionManager};

#[cfg(windows)]
const MAX_INSTANCES: usize = 64;

struct AttachState {
    id: String,
    token: Option<String>,
    sub: u64,
    next_offset: u64,
    rx: Option<UnboundedChunkReceiver>,
}

type UnboundedChunkReceiver = tokio::sync::mpsc::UnboundedReceiver<OutputChunk>;

enum Dispatch {
    Response(Value),
    Attach(
        Box<SessionInfo>,
        Option<String>,
        u64,
        Vec<u8>,
        u64,
        UnboundedChunkReceiver,
    ),
}

/// Sends one whole JSON frame while holding the pipe writer lock, so two
/// senders can never interleave bytes on the same stream.
async fn send_locked<W>(writer: &Arc<Mutex<W>>, value: &Value) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    let mut writer = writer.lock().await;
    protocol::send(&mut *writer, value).await
}

/// Runs the daemon until CTRL+C or a `shutdown` request from any client.
#[cfg(windows)]
pub async fn run(pipe: &str) -> Result<()> {
    let manager = SessionManager::default();
    let (shutdown_tx, _) = broadcast::channel::<()>(8);
    // One sampler for the whole daemon: reading every process once a second is
    // cheap, while reading it from every `session.list` caller would not be.
    let sampler = crate::resources::spawn_sampler(manager.clone(), shutdown_tx.subscribe());
    let tasks: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));

    let mut server = create_server(pipe, true)?;
    eprintln!("harpe-server listening on {pipe}");

    let mut shutdown_accept = shutdown_tx.subscribe();
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                eprintln!("harpe-server: CTRL+C");
                break;
            }
            signal = shutdown_accept.recv() => match signal {
                Ok(()) => {
                    eprintln!("harpe-server: shutdown requested");
                    break;
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            },
            connected = server.connect() => {
                connected.with_context(|| format!("connect on {pipe}"))?;
                let client = server;
                let mgr = manager.clone();
                let shutdown = shutdown_tx.subscribe();
                let shutdown_signal = shutdown_tx.clone();
                let handle = tokio::spawn(async move {
                    if let Err(error) =
                        handle_client(client, mgr, shutdown, shutdown_signal).await
                    {
                        eprintln!("harpe-server: client disconnected: {error:#}");
                    }
                });
                let mut tasks = tasks.lock().await;
                tasks.retain(|task| !task.is_finished());
                tasks.push(handle);
                drop(tasks);

                server = create_server(pipe, false)?;
            }
        }
    }

    drop(server);
    let _ = shutdown_tx.send(());
    sampler.abort();
    for task in tasks.lock().await.drain(..) {
        task.abort();
    }
    manager.clear();
    tokio::time::sleep(Duration::from_millis(50)).await;
    eprintln!("harpe-server: clean exit");
    Ok(())
}

#[cfg(unix)]
pub async fn run(pipe: &str) -> Result<()> {
    let manager = SessionManager::default();
    let (shutdown_tx, _) = broadcast::channel::<()>(8);
    // One sampler for the whole daemon: reading every process once a second is
    // cheap, while reading it from every `session.list` caller would not be.
    let sampler = crate::resources::spawn_sampler(manager.clone(), shutdown_tx.subscribe());
    let tasks: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));

    let path = protocol::socket_path(pipe);
    let _ = std::fs::remove_file(&path);
    let listener =
        UnixListener::bind(&path).with_context(|| format!("bind socket {}", path.display()))?;
    eprintln!("harpe-server listening on {pipe}");

    let mut shutdown_accept = shutdown_tx.subscribe();
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                eprintln!("harpe-server: CTRL+C");
                break;
            }
            signal = shutdown_accept.recv() => match signal {
                Ok(()) => {
                    eprintln!("harpe-server: shutdown requested");
                    break;
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            },
            accepted = listener.accept() => {
                let (client, _) = accepted.context("accept client")?;
                let mgr = manager.clone();
                let shutdown = shutdown_tx.subscribe();
                let shutdown_signal = shutdown_tx.clone();
                let handle = tokio::spawn(async move {
                    if let Err(error) =
                        handle_client(client, mgr, shutdown, shutdown_signal).await
                    {
                        eprintln!("harpe-server: client disconnected: {error:#}");
                    }
                });
                let mut tasks = tasks.lock().await;
                tasks.retain(|task| !task.is_finished());
                tasks.push(handle);
            }
        }
    }

    let _ = shutdown_tx.send(());
    sampler.abort();
    for task in tasks.lock().await.drain(..) {
        task.abort();
    }
    manager.clear();
    let _ = std::fs::remove_file(&path);
    tokio::time::sleep(Duration::from_millis(50)).await;
    eprintln!("harpe-server: clean exit");
    Ok(())
}

#[cfg(windows)]
fn create_server(pipe: &str, first: bool) -> Result<NamedPipeServer> {
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(first)
        .max_instances(MAX_INSTANCES)
        .pipe_mode(PipeMode::Byte);
    options
        .create(pipe)
        .with_context(|| format!("create pipe {pipe}"))
}

async fn handle_client<S>(
    stream: S,
    manager: SessionManager,
    mut shutdown: broadcast::Receiver<()>,
    shutdown_signal: broadcast::Sender<()>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (read_half, write_half) = tokio::io::split(stream);
    let writer = Arc::new(Mutex::new(write_half));
    let mut reader = BufReader::new(read_half);
    // `read_until` is cancel safe: a pending frame survives another select
    // branch winning the race, so the buffer must persist across iterations.
    let mut line = Vec::new();
    let mut attached: Option<AttachState> = None;

    loop {
        if let Some(state) = attached.as_mut() {
            tokio::select! {
                chunk = async {
                    match state.rx.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending::<Option<OutputChunk>>().await,
                    }
                } => match chunk {
                    Some(chunk) if chunk.offset >= state.next_offset => {
                        let event = json!({
                            "event": "output",
                            "data": protocol::b64_encode(&chunk.data),
                            "offset": chunk.offset,
                        });
                        send_locked(&writer, &event).await?;
                    }
                    Some(_) => {}
                    None => state.rx = None,
                },
                read = reader.read_until(b'\n', &mut line) => {
                    if read? == 0 {
                        break;
                    }
                    if !line.ends_with(b"\n") {
                        continue;
                    }
                    let text = String::from_utf8(std::mem::take(&mut line))?;
                    let Some(message) = protocol::parse_line(&text)? else {
                        continue;
                    };
                    match protocol::kind(&message).unwrap_or("") {
                        "input" => {
                            manager.require_token(&state.id, state.token.as_deref())?;
                            let data = protocol::b64_decode(string_field(&message, "data"))?;
                            if let Some(session) = manager.get(&state.id) {
                                session.write_input(data)?;
                            }
                        }
                        "resize" => {
                            manager.require_token(&state.id, state.token.as_deref())?;
                            let (cols, rows) = size_fields(&message)?;
                            if let Some(session) = manager.get(&state.id) {
                                session.resize(cols, rows)?;
                            }
                        }
                        "detach" => break,
                        "shutdown" => {
                            send_locked(&writer, &protocol::ok()).await?;
                            let _ = shutdown_signal.send(());
                            break;
                        }
                        _ => {
                            let error = protocol::error("unknown message in streaming mode");
                            send_locked(&writer, &error).await?;
                        }
                    }
                }
                signal = shutdown.recv() => match signal {
                    Ok(()) | Err(broadcast::error::RecvError::Closed) => break,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                },
            }
        } else {
            tokio::select! {
                read = reader.read_until(b'\n', &mut line) => {
                    if read? == 0 {
                        break;
                    }
                    if !line.ends_with(b"\n") {
                        continue;
                    }
                    let text = String::from_utf8(std::mem::take(&mut line))?;
                    let Some(message) = protocol::parse_line(&text)? else {
                        continue;
                    };
                    match version_gate(&message) {
                        VersionGate::Reject(response) => {
                            send_locked(&writer, &response).await?;
                            continue;
                        }
                        VersionGate::Run => {}
                    }
                    if protocol::method(&message) == Some("shutdown") {
                        send_locked(&writer, &protocol::ok()).await?;
                        let _ = shutdown_signal.send(());
                        break;
                    }
                    match dispatch(&message, &manager) {
                        Ok(Dispatch::Response(mut response)) => {
                            add_protocol(&mut response);
                            send_locked(&writer, &response).await?
                        }
                        Ok(Dispatch::Attach(info, token, sub, snapshot, next_offset, rx)) => {
                            send_locked(&writer, &protocol::ok()).await?;
                            if !snapshot.is_empty() {
                                let event = json!({
                                    "event": "output",
                                    "data": protocol::b64_encode(&snapshot),
                                    "offset": 0,
                                });
                                send_locked(&writer, &event).await?;
                            }
                            attached = Some(AttachState {
                                id: info.id,
                                token,
                                sub,
                                next_offset,
                                rx: Some(rx),
                            });
                        }
                        Err(error) => {
                            let response = protocol::error(format!("{error:#}"));
                            send_locked(&writer, &response).await?
                        }
                    }
                }
                signal = shutdown.recv() => match signal {
                    Ok(()) | Err(broadcast::error::RecvError::Closed) => break,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                },
            }
        }
    }

    if let Some(state) = attached {
        if let Some(session) = manager.get(&state.id) {
            session.detach(state.sub);
        }
    }
    Ok(())
}

/// The only decision a control request's optional `v` makes. A rejected
/// request keeps the exact error object and never reaches `dispatch`.
enum VersionGate {
    Run,
    Reject(Value),
}

fn version_gate(message: &Value) -> VersionGate {
    let Some(version) = message.get("v") else {
        return VersionGate::Run;
    };
    if let Some(value) = version.as_i64() {
        if value > i64::from(protocol::PROTOCOL) {
            return VersionGate::Reject(protocol::error(format!(
                "protocolo del cliente {value} > {} soportado; actualizá el daemon de Harpe",
                protocol::PROTOCOL
            )));
        }
        return VersionGate::Run;
    }
    if let Some(value) = version.as_u64() {
        // Only integers above i64::MAX get here, and those are newer.
        return VersionGate::Reject(protocol::error(format!(
            "protocolo del cliente {value} > {} soportado; actualizá el daemon de Harpe",
            protocol::PROTOCOL
        )));
    }
    VersionGate::Reject(protocol::error("v debe ser un entero"))
}

/// Add the protocol to object responses only. `session.list` is an array and a
/// legacy client deserializes it directly, so it must stay untouched.
fn add_protocol(response: &mut Value) {
    if let Some(object) = response.as_object_mut() {
        object.insert("protocol".to_owned(), json!(protocol::PROTOCOL));
    }
}

fn dispatch(message: &Value, manager: &SessionManager) -> Result<Dispatch> {
    let params = protocol::params(message);
    match protocol::method(message).unwrap_or("") {
        "ping" => Ok(Dispatch::Response(json!({
            "ok": true,
            "version": env!("CARGO_PKG_VERSION"),
            "protocol": protocol::PROTOCOL,
            "sessions": manager.list().len(),
            "pid": std::process::id(),
        }))),
        "server.info" => Ok(Dispatch::Response(json!({
            "ok": true,
            "version": env!("CARGO_PKG_VERSION"),
            "protocol": protocol::PROTOCOL,
            "pid": std::process::id(),
            "sessions": manager.list().len(),
        }))),
        "session.list" => Ok(Dispatch::Response(serde_json::to_value(manager.list())?)),
        "session.create" => {
            let command: Vec<String> = serde_json::from_value(
                params.get("command").cloned().unwrap_or_else(|| json!([])),
            )?;
            let (cols, rows) = size_fields(&params)?;
            // Optional and backward compatible: a client that omits `cwd` keeps
            // the daemon's working directory. A relative path is resolved by
            // the child process against that same directory.
            let cwd = params
                .get("cwd")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from);
            // Optional and additive: an older client sends no `title` and the
            // session simply has none.
            let title = optional_string(&params, "title");
            let info = manager.create_in(command, cols, rows, cwd.as_deref(), title.as_deref())?;
            Ok(Dispatch::Response(serde_json::to_value(info)?))
        }
        "session.attach" => {
            let id = required_id(&params)?;
            let token = optional_string(&params, "token");
            manager.require_token(&id, token.as_deref())?;
            let session = manager.get(&id).context("session not found")?;
            let (sub, snapshot, next_offset, rx) = session.attach()?;
            Ok(Dispatch::Attach(
                Box::new(session.info(&id)),
                token,
                sub,
                snapshot,
                next_offset,
                rx,
            ))
        }
        "session.delegate" => {
            let request = delegation::parse(&params)?;
            ensure!(
                request.approve,
                "se requiere aprobación explícita para lanzar un panel delegado"
            );
            let parent_token = request.token.as_deref();
            manager.require_token(&request.parent, parent_token)?;
            delegation::validate_reason(&request.reason)?;
            delegation::validate_candidate(request.candidate.as_deref())?;
            delegation::validate_prompt(&request.prompt, &request.command)?;
            delegation::validate_target(&request.repo, &request.worktree, request.allow_inside)?;
            // Check the audit destination before spawning, so an unsafe log
            // path cannot leave an untracked panel behind.
            let audit = audit_path(&request.repo)?;
            let (info, entry) = manager.create_delegated(request.clone())?;
            if let Err(error) = record_audit(
                &audit,
                &delegation::audit_line(&request, entry.depth, entry.panels),
            ) {
                manager.close(&info.id);
                return Err(error);
            }
            Ok(Dispatch::Response(json!({
                "ok": true,
                "id": info.id,
                "token": entry.token,
                "reason": entry.reason,
                "depth": entry.depth,
                "panels": entry.panels,
                "task": request.task,
                "worktree": request.worktree,
                "candidate": request.candidate,
            })))
        }
        "session.delegate_send" => {
            let id = required_id(&params)?;
            let token = optional_string(&params, "token");
            let approve = params["approve"].as_bool().unwrap_or(false);
            let data = protocol::b64_decode(string_field(&params, "data"))?;
            manager.delegate_send(&id, token.as_deref(), approve, data)?;
            Ok(Dispatch::Response(protocol::ok()))
        }
        "session.resize" => {
            let id = required_id(&params)?;
            let token = optional_string(&params, "token");
            manager.require_token(&id, token.as_deref())?;
            let (cols, rows) = size_fields(&params)?;
            let session = manager.get(&id).context("session not found")?;
            session.resize(cols, rows)?;
            Ok(Dispatch::Response(protocol::ok()))
        }
        "session.close" => {
            let id = required_id(&params)?;
            let token = optional_string(&params, "token");
            let approve = params["approve"].as_bool().unwrap_or(false);
            let closed = manager.close_with(&id, token.as_deref(), approve)?;
            Ok(Dispatch::Response(json!({ "ok": closed })))
        }
        "session.retire" => {
            let id = required_id(&params)?;
            let token = optional_string(&params, "token");
            let approve = params["approve"].as_bool().unwrap_or(false);
            let worktree = manager.delegation(&id).map(|entry| entry.worktree);
            match manager.retire(&id, token.as_deref(), approve) {
                Ok(retired) => Ok(Dispatch::Response(json!({
                    "ok": true,
                    "worktree": retired.worktree,
                    "audit_path": retired.audit_path,
                }))),
                Err(error) => {
                    // The panel closes before the removal: `closed` tells the
                    // client whether only the worktree is left. An unknown id
                    // or a human session never counts as closed.
                    let closed = worktree.is_some() && manager.get(&id).is_none();
                    Ok(Dispatch::Response(json!({
                        "ok": false,
                        "closed": closed,
                        "error": error.root_cause().to_string(),
                        "worktree": worktree,
                    })))
                }
            }
        }
        "session.stats" => {
            let id = required_id(&params)?;
            let session = manager.get(&id).context("session not found")?;
            Ok(Dispatch::Response(serde_json::to_value(session.stats())?))
        }
        method => Ok(Dispatch::Response(protocol::error(format!(
            "unknown method: {method}"
        )))),
    }
}

fn required_id(params: &Value) -> Result<String> {
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .context("missing id")?;
    Ok(id.to_owned())
}

fn string_field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn optional_string(params: &Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// Resolve and check the local audit destination without writing anything.
fn audit_path(repo: &Path) -> Result<PathBuf> {
    let path = repo.join(".harpe").join("delegations.jsonl");
    let check = harpe_guard::check_target(repo, &path, false)?;
    ensure!(
        check.allowed,
        "no se puede auditar en {}: {}",
        check.path.display(),
        check.reason.as_deref().unwrap_or("ruta sensible")
    );
    Ok(check.path)
}

/// Append one audited launch to the repo's local delegation log. No token is
/// ever written, and the path is checked against the same guardrails as the
/// rest of the flow.
fn record_audit(path: &Path, line: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let previous = fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<String> = previous.lines().map(str::to_owned).collect();
    lines.push(line.to_string());
    if lines.len() > delegation::MAX_AUDIT_LINES {
        lines.drain(..lines.len() - delegation::MAX_AUDIT_LINES);
    }
    let mut body = lines.join("\n");
    body.push('\n');
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("delegations.jsonl");
    let temporary = path.with_file_name(format!(".{name}.harpe-tmp"));
    if let Err(error) = fs::write(&temporary, body) {
        let _ = fs::remove_file(&temporary);
        return Err(error).with_context(|| format!("write {}", temporary.display()));
    }
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error).with_context(|| format!("publish {}", path.display()));
    }
    Ok(())
}

pub(crate) fn size_fields(params: &Value) -> Result<(u16, u16)> {
    let limit = u64::from(u16::MAX);
    let cols = params
        .get("cols")
        .and_then(Value::as_u64)
        .unwrap_or(80)
        .min(limit) as u16;
    let rows = params
        .get("rows")
        .and_then(Value::as_u64)
        .unwrap_or(24)
        .min(limit) as u16;
    Ok((cols, rows))
}

#[cfg(test)]
mod tests {
    use anyhow::Context;

    use super::*;

    #[tokio::test]
    async fn locked_writer_does_not_interleave_messages() -> Result<()> {
        const MESSAGES: usize = 8;

        // A one-byte pipe forces `write_all` to yield between bytes, so any
        // unlocked concurrent sender would interleave two JSON frames.
        let (client_io, server_io) = tokio::io::duplex(1);
        let writer = Arc::new(Mutex::new(server_io));

        let mut senders = Vec::new();
        for sequence in 0..MESSAGES {
            let writer = Arc::clone(&writer);
            senders.push(tokio::spawn(async move {
                send_locked(&writer, &json!({ "event": "output", "seq": sequence })).await
            }));
        }

        let reader = tokio::spawn(async move {
            let mut reader = BufReader::new(client_io);
            let mut messages = Vec::new();
            let mut line = Vec::new();
            for _ in 0..MESSAGES {
                let message = protocol::receive(&mut reader, &mut line)
                    .await?
                    .context("missing JSON frame")?;
                messages.push(message);
            }
            Ok::<_, anyhow::Error>(messages)
        });

        let mut messages = tokio::time::timeout(Duration::from_secs(10), reader).await???;
        for sender in senders {
            tokio::time::timeout(Duration::from_secs(10), sender).await???;
        }

        messages.sort_by_key(|message| message["seq"].as_u64().unwrap_or_default());
        assert_eq!(messages.len(), MESSAGES);
        for (expected, message) in messages.iter().enumerate() {
            assert_eq!(message["event"], "output");
            assert_eq!(message["seq"], expected as u64);
        }
        Ok(())
    }

    #[test]
    fn dispatch_reports_unknown_methods() {
        let manager = SessionManager::default();
        let Dispatch::Response(response) =
            dispatch(&json!({ "method": "session.unknown" }), &manager).unwrap()
        else {
            panic!("expected a response");
        };
        assert_eq!(response["ok"], false);
    }

    #[test]
    fn size_fields_are_bounded() {
        let params = json!({ "cols": 100_000, "rows": 0 });
        assert_eq!(size_fields(&params).unwrap(), (u16::MAX, 0));
    }

    #[test]
    fn server_info_and_ping_carry_version_and_protocol() {
        let manager = SessionManager::default();
        for method in ["server.info", "ping"] {
            let Dispatch::Response(response) =
                dispatch(&json!({ "method": method }), &manager).unwrap()
            else {
                panic!("expected a response");
            };
            assert_eq!(response["ok"], true);
            assert_eq!(response["version"], env!("CARGO_PKG_VERSION"));
            assert_eq!(response["protocol"], 1);
            assert_eq!(response["sessions"], 0);
            assert!(response["pid"].as_u64().is_some());
        }
    }

    #[test]
    fn a_newer_client_protocol_is_refused_without_running_the_method() {
        let manager = SessionManager::default();
        let VersionGate::Reject(response) =
            version_gate(&json!({ "method": "session.create", "v": 2, "params": {} }))
        else {
            panic!("expected a rejection");
        };
        assert_eq!(
            response["error"],
            "protocolo del cliente 2 > 1 soportado; actualizá el daemon de Harpe"
        );
        assert!(manager.list().is_empty());
    }

    #[test]
    fn legacy_and_current_versions_run_and_bad_types_are_refused() {
        assert!(matches!(
            version_gate(&json!({ "method": "ping" })),
            VersionGate::Run
        ));
        assert!(matches!(
            version_gate(&json!({ "method": "ping", "v": 0 })),
            VersionGate::Run
        ));
        assert!(matches!(
            version_gate(&json!({ "method": "ping", "v": 1 })),
            VersionGate::Run
        ));
        for bad in [json!("2"), json!(1.5), json!(null), json!(true)] {
            let VersionGate::Reject(response) =
                version_gate(&json!({ "method": "ping", "v": bad }))
            else {
                panic!("expected a rejection");
            };
            assert_eq!(response["error"], "v debe ser un entero");
        }
    }

    #[test]
    fn protocol_is_added_only_to_object_responses() {
        let mut object = json!({ "ok": true });
        add_protocol(&mut object);
        assert_eq!(object["protocol"], 1);

        let mut array = json!([{ "ok": true }]);
        add_protocol(&mut array);
        assert_eq!(array, json!([{ "ok": true }]));
    }

    fn audit_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "harpe-daemon-audit-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("audit dir");
        dir
    }

    #[cfg(windows)]
    fn make_file_link(link: &Path, target: &Path) -> bool {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }

    #[cfg(unix)]
    fn make_file_link(link: &Path, target: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    #[test]
    fn audit_append_is_capped_and_leaves_no_temporary() -> Result<()> {
        let dir = audit_dir("cap");
        let path = dir.join("delegations.jsonl");
        let mut body = String::new();
        for index in 0..delegation::MAX_AUDIT_LINES {
            body.push_str(&format!("{{\"seed\":{index}}}\n"));
        }
        fs::write(&path, body)?;

        record_audit(&path, &json!({ "event": "nuevo" }))?;

        let text = fs::read_to_string(&path)?;
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), delegation::MAX_AUDIT_LINES);
        assert_eq!(lines[0], "{\"seed\":1}");
        assert!(lines.last().unwrap().contains("nuevo"));
        assert!(!dir.join(".delegations.jsonl.harpe-tmp").exists());
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn audit_never_writes_through_a_file_symlink() -> Result<()> {
        let dir = audit_dir("symlink");
        let outside = dir.join("fuera").join("audit.jsonl");
        fs::create_dir_all(outside.parent().unwrap())?;
        fs::write(&outside, "intacto\n")?;
        let path = dir.join("delegations.jsonl");
        if !make_file_link(&path, &outside) {
            eprintln!("skip: no se pudo crear el enlace de archivo");
            let _ = fs::remove_dir_all(&dir);
            return Ok(());
        }

        let _ = record_audit(&path, &json!({ "event": "nuevo" }));

        assert_eq!(fs::read_to_string(&outside)?, "intacto\n");
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}

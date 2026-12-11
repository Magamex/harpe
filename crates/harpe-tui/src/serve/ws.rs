//! `/ws/terminal`: one WebSocket per `session.attach`.
//!
//! Auth happens before the upgrade: a cookie or `?token=` must match the run
//! token; a present `Origin` must be ours and an absent one requires the query
//! token. Panel tokens are resolved against the live session list on every
//! attach so a delegated session created after `harpe serve` still works.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use harpe_server::client::{request, Client};
use harpe_server::session::SessionInfo;
use serde_json::{json, Value};

use super::{cookie, origin_allowed, token_eq, App};

pub const MAX_FRAME_BYTES: usize = 64 * 1024;
pub const MAX_CONNECTIONS: usize = 8;
pub const MAX_PER_SESSION: usize = 2;
pub const INACTIVITY: Duration = Duration::from_secs(30 * 60);
pub const PING: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct WsCounters {
    total: usize,
    per_session: HashMap<String, usize>,
}

impl WsCounters {
    pub fn acquire(&mut self, id: &str) -> bool {
        let per = self.per_session.get(id).copied().unwrap_or(0);
        if self.total >= MAX_CONNECTIONS || per >= MAX_PER_SESSION {
            return false;
        }
        self.total += 1;
        *self.per_session.entry(id.to_owned()).or_default() += 1;
        true
    }

    fn release(&mut self, id: &str) {
        self.total = self.total.saturating_sub(1);
        if let Some(count) = self.per_session.get_mut(id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.per_session.remove(id);
            }
        }
    }
}

struct Permit {
    app: Arc<App>,
    id: String,
}

impl Drop for Permit {
    fn drop(&mut self) {
        if let Ok(mut counters) = self.app.ws.lock() {
            counters.release(&self.id);
        }
    }
}

fn status(code: StatusCode, body: &'static str) -> Response {
    (code, body).into_response()
}

/// WS auth: origin (when present) and a run token from cookie or query.
pub fn authorize(
    headers: &HeaderMap,
    uri: &Uri,
    port: u16,
    expected: &str,
) -> Result<(), StatusCode> {
    let origin = headers
        .get(axum::http::header::ORIGIN)
        .and_then(|value| value.to_str().ok());
    if !origin_allowed(origin, port) {
        return Err(StatusCode::FORBIDDEN);
    }
    let query = uri.query().unwrap_or("");
    let query_token = query_value(query, "token").or_else(|| query_value(query, "t"));
    let cookie_token = cookie(headers);
    // Without Origin this is a script: it must carry the token in the URL.
    if origin.is_none() && query_token.is_none() {
        return Err(StatusCode::UNAUTHORIZED);
    }
    // Query and cookie are alternatives, not priorities: a stale `?token=`
    // must not defeat a valid cookie (or the other way around).
    let query_ok = query_token
        .as_deref()
        .is_some_and(|token| token_eq(token.as_bytes(), expected.as_bytes()));
    let cookie_ok = cookie_token
        .as_deref()
        .is_some_and(|token| token_eq(token.as_bytes(), expected.as_bytes()));
    if query_ok || cookie_ok {
        Ok(())
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

/// Query string value. `/ws/terminal?session=…&token=…`.
pub fn query_value(raw: &str, key: &str) -> Option<String> {
    for pair in raw.split('&') {
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        if name == key && !value.is_empty() {
            return Some(value.to_owned());
        }
    }
    None
}

/// Parse `--panel-token <id|id8|label>=<token>` at startup. Only the format is
/// checked here; the target is resolved against live sessions on each attach.
pub fn parse_panel_tokens(values: &[String]) -> anyhow::Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    for value in values {
        let Some((key, token)) = value.split_once('=') else {
            anyhow::bail!("--panel-token usa <id|id8|label>=<token>");
        };
        if key.trim().is_empty() || token.is_empty() {
            anyhow::bail!("--panel-token no puede estar vacío");
        }
        out.push((key.trim().to_owned(), token.to_owned()));
    }
    Ok(out)
}

fn agents_label(session: &SessionInfo) -> String {
    crate::agents::label(&session.command, &session.id)
}

/// Resolve a panel token for `id` against the live sessions. `Err` carries the
/// bounded close reason (`etiqueta ambigua`, `sin token del panel`).
pub fn resolve_panel_token(
    entries: &[(String, String)],
    sessions: &[SessionInfo],
    id: &str,
) -> Result<Option<String>, String> {
    let Some(info) = sessions.iter().find(|session| session.id == id) else {
        return Err("sesión no encontrada".to_owned());
    };
    // Exact id/id8 wins for any target.
    for (key, token) in entries {
        if key == id || (key.len() == 8 && id.starts_with(key.as_str())) {
            return Ok(Some(token.clone()));
        }
    }
    // A label only matters for the session being requested; an ambiguous entry
    // for another label must not break an unrelated attach.
    let label = agents_label(info);
    for (key, token) in entries {
        if *key != label {
            continue;
        }
        let matches = sessions
            .iter()
            .filter(|session| session.alive && agents_label(session) == *key)
            .count();
        if matches > 1 {
            return Err(format!("etiqueta ambigua: {key}"));
        }
        if matches == 1 && info.alive {
            return Ok(Some(token.clone()));
        }
    }
    if info.delegated {
        Err("sin token del panel".to_owned())
    } else {
        Ok(None)
    }
}

/// A client frame, validated without trusting its fields.
#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    Input(String),
    Resize(u16, u16),
    Command {
        id: String,
        vars: std::collections::HashMap<String, String>,
    },
    Detach,
    Ignore,
}

pub fn parse_frame(text: &str) -> Frame {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Frame::Ignore;
    };
    let kind = value
        .get("type")
        .or_else(|| value.get("event"))
        .and_then(Value::as_str)
        .unwrap_or("");
    match kind {
        "input" => match value.get("data").and_then(Value::as_str) {
            Some(data) if !data.is_empty() => Frame::Input(data.to_owned()),
            _ => Frame::Ignore,
        },
        "resize" => {
            let cols = value.get("cols").and_then(Value::as_u64).unwrap_or(0);
            let rows = value.get("rows").and_then(Value::as_u64).unwrap_or(0);
            Frame::Resize(clamp_size(cols), clamp_size(rows))
        }
        "command" => {
            let Some(id) = value.get("id").and_then(Value::as_str) else {
                return Frame::Ignore;
            };
            if id.is_empty() {
                return Frame::Ignore;
            }
            let mut vars = std::collections::HashMap::new();
            if let Some(object) = value.get("vars").and_then(Value::as_object) {
                for (key, value) in object {
                    let Some(value) = value.as_str() else {
                        return Frame::Ignore;
                    };
                    vars.insert(key.clone(), value.to_owned());
                }
            }
            Frame::Command {
                id: id.to_owned(),
                vars,
            }
        }
        "detach" => Frame::Detach,
        _ => Frame::Ignore,
    }
}

/// Shared PTY sizes are bounded to 1..=500.
pub fn clamp_size(value: u64) -> u16 {
    value.clamp(1, 500) as u16
}

pub fn frame_allowed(len: usize) -> bool {
    len <= MAX_FRAME_BYTES
}

async fn close(socket: &mut WebSocket, code: u16, reason: &'static str) {
    let _ = socket
        .send(Message::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        })))
        .await;
}

async fn run_socket(app: Arc<App>, mut socket: WebSocket, id: String, permit: Permit) {
    let _permit = permit;
    let opened =
        tokio::time::timeout(Duration::from_secs(5), Client::open_retry(&app.pipe, 3)).await;
    let mut client = match opened {
        Ok(Ok(client)) => client,
        _ => {
            close(&mut socket, 1011, "daemon").await;
            return;
        }
    };
    let token = if app.panel_tokens.is_empty() {
        None
    } else {
        let sessions = fetch_sessions(&app.pipe).await;
        match resolve_panel_token(&app.panel_tokens, &sessions, &id) {
            Ok(token) => token,
            Err(reason) => {
                let _ = socket
                    .send(Message::Close(Some(CloseFrame {
                        code: 1008,
                        reason: reason.into(),
                    })))
                    .await;
                return;
            }
        }
    };
    let mut params = json!({ "id": id, "offset": 0 });
    if let Some(token) = token {
        params["token"] = Value::String(token);
    }
    let attached = tokio::time::timeout(
        Duration::from_secs(5),
        client.request(request("session.attach", params)),
    )
    .await;
    match attached {
        Ok(Ok(value)) if value.get("error").is_some() => {
            let reason = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("token");
            if reason.contains("token") {
                let _ = socket
                    .send(Message::Close(Some(CloseFrame {
                        code: 1008,
                        reason: "token".into(),
                    })))
                    .await;
            } else {
                close(&mut socket, 1011, "daemon").await;
            }
            return;
        }
        Ok(Ok(_)) => {}
        _ => {
            close(&mut socket, 1011, "daemon").await;
            return;
        }
    }

    let mut last = Instant::now();
    let mut ping = tokio::time::interval(PING);
    loop {
        tokio::select! {
            event = client.next_event() => match event {
                Ok(Some(value)) => {
                    last = Instant::now();
                    if socket
                        .send(Message::Text(value.to_string().into()))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Ok(None) => {
                    close(&mut socket, 1000, "cerrada").await;
                    break;
                }
                Err(_) => {
                    close(&mut socket, 1011, "daemon").await;
                    break;
                }
            },
            message = socket.recv() => {
                let Some(Ok(message)) = message else { break };
                match message {
                    Message::Text(text) => {
                        last = Instant::now();
                        if !frame_allowed(text.len()) {
                            continue;
                        }
                        match parse_frame(&text) {
                            Frame::Input(data) => {
                                if !app.allow_input {
                                    close(&mut socket, 1008, "read-only").await;
                                    break;
                                }
                                let _ = client
                                    .send_event(json!({"event": "input", "data": data}))
                                    .await;
                            }
                            Frame::Command { id, vars } => {
                                if !app.allow_input {
                                    close(&mut socket, 1008, "read-only").await;
                                    break;
                                }
                                let rendered = crate::commands::load(&app.dir).and_then(|doc| {
                                    let command = doc
                                        .commands
                                        .iter()
                                        .find(|command| command.id == id)
                                        .with_context(|| format!("no existe el comando {id}"))?;
                                    crate::commands::render(command, &vars)
                                });
                                match rendered {
                                    Ok(text) => {
                                        let mut text = text;
                                        text.push('\r');
                                        let data =
                                            harpe_pty::recording::b64_encode(text.as_bytes());
                                        let _ = client
                                            .send_event(json!({"event": "input", "data": data}))
                                            .await;
                                    }
                                    Err(error) => {
                                        let reason: String = format!("{error:#}")
                                            .chars()
                                            .take(120)
                                            .collect();
                                        let _ = socket
                                            .send(Message::Text(
                                                json!({
                                                    "event": "command-error",
                                                    "reason": reason
                                                })
                                                .to_string()
                                                .into(),
                                            ))
                                            .await;
                                    }
                                }
                            }
                            Frame::Resize(cols, rows) => {
                                if app.allow_resize {
                                    let _ = client
                                        .send_event(json!({
                                            "event": "resize",
                                            "cols": cols,
                                            "rows": rows
                                        }))
                                        .await;
                                }
                            }
                            Frame::Detach => {
                                close(&mut socket, 1000, "cerrada").await;
                                break;
                            }
                            Frame::Ignore => {}
                        }
                    }
                    Message::Binary(data) => {
                        last = Instant::now();
                        if frame_allowed(data.len()) {
                            // Binary frames are not part of the contract.
                        }
                    }
                    Message::Ping(_) | Message::Pong(_) => {
                        last = Instant::now();
                    }
                    Message::Close(_) => break,
                }
            },
            _ = ping.tick() => {
                if last.elapsed() >= INACTIVITY {
                    close(&mut socket, 1000, "cerrada").await;
                    break;
                }
                let _ = socket.send(Message::Ping(Vec::new().into())).await;
            }
        }
    }
    let _ = client.send_event(json!({"event": "detach"})).await;
}

async fn fetch_sessions(pipe: &str) -> Vec<SessionInfo> {
    let attempt = async {
        let mut client = Client::open_retry(pipe, 2).await?;
        let response = client.request(request("session.list", json!({}))).await?;
        let sessions: Vec<SessionInfo> = serde_json::from_value(response)?;
        anyhow::Ok(sessions)
    };
    tokio::time::timeout(Duration::from_secs(2), attempt)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
}

/// Upgrade entry point. The generic HTTP guard already skips this path so a
/// valid `?token=` is not rejected there; auth happens here, before upgrading.
pub(crate) async fn upgrade(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
    ws: WebSocketUpgrade,
) -> Response {
    if let Err(code) = authorize(&headers, &uri, app.port, &app.token) {
        return status(code, "token");
    }
    let Some(id) = query_value(uri.query().unwrap_or(""), "session") else {
        return status(StatusCode::BAD_REQUEST, "session");
    };
    let permit = {
        let Ok(mut counters) = app.ws.lock() else {
            return status(StatusCode::INTERNAL_SERVER_ERROR, "ws");
        };
        if !counters.acquire(&id) {
            return status(StatusCode::TOO_MANY_REQUESTS, "ws");
        }
        Permit {
            app: app.clone(),
            id: id.clone(),
        }
    };
    ws.on_upgrade(move |socket| run_socket(app, socket, id, permit))
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use harpe_server::resources::ResourceUsage;

    fn session(id: &str, command: &str, alive: bool, delegated: bool) -> SessionInfo {
        SessionInfo {
            id: id.to_owned(),
            command: vec![command.to_owned()],
            alive,
            cols: 80,
            rows: 24,
            state: "Working".to_owned(),
            needs_decision: false,
            lines: 0,
            bytes: 0,
            limit_lines: 10_000,
            pid: None,
            usage: ResourceUsage::default(),
            delegated,
            worktree: None,
            repo: None,
            cwd: None,
            title: None,
            declared: None,
        }
    }

    #[test]
    fn frames_are_validated_and_bounded() {
        assert_eq!(
            parse_frame(r#"{"type":"input","data":"aGk="}"#),
            Frame::Input("aGk=".to_owned())
        );
        assert_eq!(
            parse_frame(r#"{"type":"resize","cols":0,"rows":900}"#),
            Frame::Resize(1, 500)
        );
        assert_eq!(parse_frame(r#"{"type":"detach"}"#), Frame::Detach);
        assert_eq!(parse_frame("not json"), Frame::Ignore);
        assert_eq!(parse_frame(r#"{"type":"input"}"#), Frame::Ignore);
        assert!(frame_allowed(MAX_FRAME_BYTES));
        assert!(!frame_allowed(MAX_FRAME_BYTES + 1));
    }

    #[test]
    fn counters_enforce_eight_total_and_two_per_session() {
        let mut counters = WsCounters::default();
        assert!(counters.acquire("a"));
        assert!(counters.acquire("a"));
        assert!(!counters.acquire("a"));
        for id in ["b", "c", "d", "e", "f", "g"] {
            assert!(counters.acquire(id), "{id}");
        }
        assert!(!counters.acquire("h"), "the ninth connection is rejected");
        counters.release("a");
        assert!(counters.acquire("h"));
    }

    #[test]
    fn panel_tokens_resolve_by_id_and_unique_label() {
        let sessions = vec![
            session("aaaabbbb-1111", "opencode", true, false),
            session("ccccdddd-2222", "codex", true, false),
        ];
        let entries = vec![
            ("aaaabbbb".to_owned(), "tok-a".to_owned()),
            ("codex".to_owned(), "tok-c".to_owned()),
        ];
        assert_eq!(
            resolve_panel_token(&entries, &sessions, "aaaabbbb-1111").unwrap(),
            Some("tok-a".to_owned())
        );
        assert_eq!(
            resolve_panel_token(&entries, &sessions, "ccccdddd-2222").unwrap(),
            Some("tok-c".to_owned())
        );
        assert_eq!(
            resolve_panel_token(&[], &sessions, "aaaabbbb-1111").unwrap(),
            None
        );
    }

    #[test]
    fn an_ambiguous_label_fails_and_a_delegated_panel_needs_a_token() {
        let sessions = vec![
            session("aaaabbbb-1111", "opencode", true, false),
            session("ccccdddd-2222", "opencode", true, false),
            session("eeeeffff-3333", "opencode", true, true),
            session("ffffgggg-4444", "codex", true, false),
        ];
        let entries = vec![("opencode".to_owned(), "tok".to_owned())];
        assert_eq!(
            resolve_panel_token(&entries, &sessions, "eeeeffff-3333").unwrap_err(),
            "etiqueta ambigua: opencode"
        );
        assert_eq!(
            resolve_panel_token(&[], &sessions, "eeeeffff-3333").unwrap_err(),
            "sin token del panel"
        );
        // The ambiguous entry belongs to another label: the human target opens.
        assert_eq!(
            resolve_panel_token(&entries, &sessions, "ffffgggg-4444").unwrap(),
            None
        );
    }

    #[test]
    fn parse_requires_a_key_and_a_token() {
        assert!(parse_panel_tokens(&["a=b".to_owned()]).is_ok());
        assert!(parse_panel_tokens(&["abc".to_owned()]).is_err());
        assert!(parse_panel_tokens(&["=b".to_owned()]).is_err());
        assert!(parse_panel_tokens(&["a=".to_owned()]).is_err());
    }

    #[test]
    fn upgrade_auth_accepts_query_without_origin_and_cookie_with_origin() {
        let mut headers = HeaderMap::new();
        let uri: Uri = "/ws/terminal?session=x&token=good".parse().expect("uri");
        assert!(authorize(&headers, &uri, 4311, "good").is_ok());

        headers.insert(
            axum::http::header::ORIGIN,
            axum::http::HeaderValue::from_static("http://127.0.0.1:4311"),
        );
        assert!(authorize(&headers, &uri, 4311, "good").is_ok());
        headers.insert(
            axum::http::header::ORIGIN,
            axum::http::HeaderValue::from_static("http://evil.test"),
        );
        assert_eq!(
            authorize(&headers, &uri, 4311, "good"),
            Err(StatusCode::FORBIDDEN)
        );

        let mut cookie_only = HeaderMap::new();
        cookie_only.insert(
            axum::http::header::COOKIE,
            axum::http::HeaderValue::from_static("harpe_session=good"),
        );
        let bare: Uri = "/ws/terminal?session=x".parse().expect("uri");
        assert_eq!(
            authorize(&cookie_only, &bare, 4311, "good"),
            Err(StatusCode::UNAUTHORIZED),
            "without Origin the query token is required"
        );
        cookie_only.insert(
            axum::http::header::ORIGIN,
            axum::http::HeaderValue::from_static("http://127.0.0.1:4311"),
        );
        assert!(authorize(&cookie_only, &bare, 4311, "good").is_ok());
        assert_eq!(
            authorize(&cookie_only, &bare, 4311, "other"),
            Err(StatusCode::UNAUTHORIZED)
        );

        // Query and cookie are alternatives: one valid is enough.
        let mut both = HeaderMap::new();
        both.insert(
            axum::http::header::ORIGIN,
            axum::http::HeaderValue::from_static("http://127.0.0.1:4311"),
        );
        both.insert(
            axum::http::header::COOKIE,
            axum::http::HeaderValue::from_static("harpe_session=good"),
        );
        let stale_query: Uri = "/ws/terminal?session=x&token=old".parse().expect("uri");
        assert!(authorize(&both, &stale_query, 4311, "good").is_ok());
        let good_query: Uri = "/ws/terminal?session=x&token=good".parse().expect("uri");
        let stale_cookie = {
            let mut headers = HeaderMap::new();
            headers.insert(
                axum::http::header::ORIGIN,
                axum::http::HeaderValue::from_static("http://127.0.0.1:4311"),
            );
            headers.insert(
                axum::http::header::COOKIE,
                axum::http::HeaderValue::from_static("harpe_session=old"),
            );
            headers
        };
        assert!(authorize(&stale_cookie, &good_query, 4311, "good").is_ok());
    }
}

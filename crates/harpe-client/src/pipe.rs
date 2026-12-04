//! Pipe client: control commands plus an attached interactive viewer.

use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use crossterm::terminal;
use serde_json::{json, Value};
use tokio::io::BufReader;

#[cfg(windows)]
use tokio::net::windows::named_pipe::ClientOptions;
#[cfg(unix)]
use tokio::net::UnixStream;

use crate::protocol;

/// How long the mux waits for `server.info` before treating the daemon as
/// legacy. Short enough not to stall a normal start.
pub const HANDSHAKE_TIMEOUT_MS: u64 = 500;
/// Reason carried by `Handshake::Legacy` when `server.info` did not answer.
pub const TIMEOUT_REASON: &str = "timeout";

/// What a daemon answered when asked for its protocol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handshake {
    /// Same protocol (or an older one we still speak).
    Compatible,
    /// The daemon is newer than this CLI.
    DaemonNewer { protocol: u32 },
    /// No protocol field: a daemon older than `server.info`, or a timeout.
    Legacy { reason: String },
}

/// Classify one `server.info` attempt. `None` means the 500 ms read expired;
/// `Some(Err)` is a real transport error and is propagated rather than being
/// mistaken for an old daemon.
pub fn handshake_from(response: Option<Result<Value>>) -> Result<Handshake> {
    let Some(response) = response else {
        return Ok(Handshake::Legacy {
            reason: TIMEOUT_REASON.to_owned(),
        });
    };
    let value = response?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        if error == "unknown method: server.info" {
            return Ok(Handshake::Legacy {
                reason: "unknown method: server.info".to_owned(),
            });
        }
        bail!("server.info failed: {error}");
    }
    let Some(protocol) = value.get("protocol").and_then(Value::as_u64) else {
        return Ok(Handshake::Legacy {
            reason: "sin protocolo".to_owned(),
        });
    };
    let protocol = u32::try_from(protocol).unwrap_or(u32::MAX);
    if protocol > protocol::PROTOCOL {
        Ok(Handshake::DaemonNewer { protocol })
    } else {
        Ok(Handshake::Compatible)
    }
}

#[cfg(windows)]
type PipeStream = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
type PipeStream = UnixStream;

/// One connection to the daemon. A single connection handles either request/
/// response messages or the event stream after `session.attach`.
pub struct Client {
    reader: BufReader<PipeStream>,
    /// Partial frame retained across cancelled reads in `next_event`.
    pending: Vec<u8>,
}

impl Client {
    pub async fn open(pipe: &str) -> Result<Self> {
        #[cfg(windows)]
        let stream = ClientOptions::new()
            .open(pipe)
            .with_context(|| format!("open pipe {pipe}"))?;
        #[cfg(unix)]
        let stream = UnixStream::connect(protocol::socket_path(pipe))
            .await
            .with_context(|| format!("connect to {pipe}"))?;
        Ok(Self {
            reader: BufReader::new(stream),
            pending: Vec::new(),
        })
    }

    /// Opens with short retries so callers can start the daemon first.
    pub async fn open_retry(pipe: &str, tries: u32) -> Result<Self> {
        if tries == 0 {
            bail!("connection attempts must be greater than zero");
        }
        for attempt in 1..=tries {
            match Self::open(pipe).await {
                Ok(client) => return Ok(client),
                Err(error) if attempt == tries => {
                    return Err(error).context(format!("cannot reach daemon at {pipe}"));
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
        unreachable!("the last attempt always returns")
    }

    pub async fn request(&mut self, request: Value) -> Result<Value> {
        protocol::send(self.reader.get_mut(), &request).await?;
        let mut buffer = Vec::new();
        protocol::receive(&mut self.reader, &mut buffer)
            .await?
            .context("pipe closed before a response arrived")
    }

    /// Ask the daemon for its version and protocol. Read-only.
    pub async fn info(&mut self) -> Result<Value> {
        self.request(request("server.info", json!({}))).await
    }

    /// One `server.info` attempt with a bounded wait. A timeout or an
    /// `unknown method` answer is a legacy daemon; every other error is real.
    pub async fn handshake(&mut self) -> Result<Handshake> {
        let timed =
            tokio::time::timeout(Duration::from_millis(HANDSHAKE_TIMEOUT_MS), self.info()).await;
        match timed {
            Err(_) => handshake_from(None),
            Ok(result) => handshake_from(Some(result)),
        }
    }

    pub async fn send_event(&mut self, event: Value) -> Result<()> {
        protocol::send(self.reader.get_mut(), &event).await
    }

    pub async fn next_event(&mut self) -> Result<Option<Value>> {
        // `attach_view` wraps this call in a short timeout. `read_until` is
        // cancel safe, but the partial frame must live in the client so the
        // next call can complete it.
        protocol::receive(&mut self.reader, &mut self.pending).await
    }
}

pub fn request(method: &str, params: Value) -> Value {
    json!({ "method": method, "params": params })
}

/// Size reported by the controlling terminal, with a safe fallback for pipes
/// and non-interactive callers (tests, scripts, CI).
pub fn terminal_size() -> (u16, u16) {
    terminal::size().unwrap_or((80, 24))
}

fn resolve_size(cols: Option<u16>, rows: Option<u16>, fallback: (u16, u16)) -> (u16, u16) {
    (cols.unwrap_or(fallback.0), rows.unwrap_or(fallback.1))
}

pub async fn list(pipe: &str) -> Result<()> {
    let mut client = Client::open_retry(pipe, 40).await?;
    let response = client.request(request("session.list", json!({}))).await?;
    println!("{}", serde_json::to_string_pretty(&response)?);
    Ok(())
}

pub async fn new(
    pipe: &str,
    command: &[String],
    cols: Option<u16>,
    rows: Option<u16>,
    cwd: Option<&Path>,
) -> Result<()> {
    let (cols, rows) = resolve_size(cols, rows, terminal_size());
    let mut client = Client::open_retry(pipe, 40).await?;
    let mut params = json!({ "command": command, "cols": cols, "rows": rows });
    if let Some(cwd) = cwd {
        params["cwd"] = json!(cwd.to_string_lossy());
    }
    let response = client.request(request("session.create", params)).await?;
    if let Some(error) = response.get("error") {
        bail!("session.create failed: {error}");
    }
    println!("{response}");
    Ok(())
}

pub async fn stats(pipe: &str, id: &str) -> Result<()> {
    let mut client = Client::open_retry(pipe, 40).await?;
    let response = client
        .request(request("session.stats", json!({ "id": id })))
        .await?;
    println!("{}", serde_json::to_string_pretty(&response)?);
    Ok(())
}

/// Ask the daemon to create a delegated panel. The token is printed once in
/// the response; callers must store it themselves if they want to attach or
/// send keys later.
pub async fn delegate(pipe: &str, params: Value) -> Result<()> {
    let mut client = Client::open_retry(pipe, 40).await?;
    let response = client.request(request("session.delegate", params)).await?;
    if response.get("ok") != Some(&Value::Bool(true)) {
        bail!("session.delegate failed: {response}");
    }
    println!("{}", serde_json::to_string_pretty(&response)?);
    Ok(())
}

/// Close one session. A delegated panel needs its token and explicit approval.
pub async fn close_with(pipe: &str, id: &str, token: Option<&str>, approve: bool) -> Result<()> {
    let mut client = Client::open_retry(pipe, 40).await?;
    let response = client
        .request(request(
            "session.close",
            json!({
                "id": id,
                "token": token,
                "approve": approve,
            }),
        ))
        .await?;
    println!("{}", serde_json::to_string_pretty(&response)?);
    if response.get("ok") != Some(&Value::Bool(true)) {
        bail!("session.close failed: {response}");
    }
    Ok(())
}

/// Close a delegated panel and remove its worktree. Needs its token and
/// explicit approval; the daemon removes the same path the CLI would.
pub async fn retire(pipe: &str, id: &str, token: Option<&str>, approve: bool) -> Result<()> {
    let mut client = Client::open_retry(pipe, 40).await?;
    let response = client
        .request(request(
            "session.retire",
            json!({
                "id": id,
                "token": token,
                "approve": approve,
            }),
        ))
        .await?;
    println!("{}", serde_json::to_string_pretty(&response)?);
    if response.get("ok") != Some(&Value::Bool(true)) {
        bail!("session.retire failed: {response}");
    }
    Ok(())
}

/// Send one explicit, approved control message of keys to a delegated panel.
pub async fn delegate_send(
    pipe: &str,
    id: &str,
    token: &str,
    data: &str,
    approve: bool,
) -> Result<()> {
    let mut client = Client::open_retry(pipe, 40).await?;
    let response = client
        .request(request(
            "session.delegate_send",
            json!({
                "id": id,
                "token": token,
                "data": protocol::b64_encode(data.as_bytes()),
                "approve": approve,
            }),
        ))
        .await?;
    println!("{}", serde_json::to_string_pretty(&response)?);
    if response.get("ok") != Some(&Value::Bool(true)) {
        bail!("session.delegate_send failed: {response}");
    }
    Ok(())
}

pub async fn shutdown(pipe: &str) -> Result<()> {
    let mut client = Client::open_retry(pipe, 40).await?;
    let response = client.request(json!({ "method": "shutdown" })).await?;
    println!("{response}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_dimensions_use_terminal_size() {
        assert_eq!(resolve_size(None, None, (132, 43)), (132, 43));
        assert_eq!(resolve_size(Some(90), None, (132, 43)), (90, 43));
        assert_eq!(resolve_size(None, Some(12), (132, 43)), (132, 12));
    }

    #[test]
    fn explicit_dimensions_win() {
        assert_eq!(resolve_size(Some(90), Some(12), (132, 43)), (90, 12));
    }

    #[test]
    fn handshake_classifies_versions_and_legacy_daemons() {
        let compatible = handshake_from(Some(Ok(json!({
            "ok": true, "version": "0.2.0", "protocol": 1
        }))))
        .unwrap();
        assert_eq!(compatible, Handshake::Compatible);

        let older = handshake_from(Some(Ok(json!({ "protocol": 0 })))).unwrap();
        assert_eq!(older, Handshake::Compatible);

        let newer = handshake_from(Some(Ok(json!({
            "ok": true, "version": "0.3.0", "protocol": 2
        }))))
        .unwrap();
        assert_eq!(newer, Handshake::DaemonNewer { protocol: 2 });

        let unknown = handshake_from(Some(Ok(json!({
            "ok": false, "error": "unknown method: server.info"
        }))))
        .unwrap();
        assert!(matches!(unknown, Handshake::Legacy { .. }));

        let no_protocol = handshake_from(Some(Ok(json!({ "ok": true })))).unwrap();
        assert!(matches!(no_protocol, Handshake::Legacy { .. }));

        let timeout = handshake_from(None).unwrap();
        assert_eq!(
            timeout,
            Handshake::Legacy {
                reason: TIMEOUT_REASON.to_owned()
            }
        );

        assert!(handshake_from(Some(Ok(json!({
            "ok": false, "error": "boom"
        }))))
        .is_err());
        assert!(handshake_from(Some(Err(anyhow::anyhow!("pipe closed")))).is_err());
    }
}

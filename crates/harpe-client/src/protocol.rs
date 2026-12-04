//! Newline-delimited JSON messages carried over the local control pipe.
//!
//! Requests carry a `method`; streaming events carry an `event` name instead.
//! This module lives in `harpe-client` because both ends of the pipe need it;
//! `harpe_server::protocol` re-exports it for API compatibility.

use anyhow::{Context, Result};
use base64::Engine as _;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

/// Default endpoint of the daemon on Windows.
pub const DEFAULT_PIPE: &str = r"\\.\pipe\harpe";

/// Current wire protocol version. Additive response fields do not bump it; a
/// bump means the two ends may not understand each other.
pub const PROTOCOL: u32 = 1;

/// Maps a pipe name to a socket path on Unix platforms.
#[cfg(unix)]
pub fn socket_path(pipe: &str) -> std::path::PathBuf {
    let name = pipe.rsplit('\\').next().unwrap_or("harpe");
    std::env::temp_dir().join(format!("harpe-{name}.sock"))
}

pub fn b64_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn b64_decode(s: &str) -> Result<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(s)
        .context("invalid base64 payload")
}

pub async fn send<W: AsyncWriteExt + Unpin>(writer: &mut W, value: &Value) -> Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads one message. Returns `None` on EOF and skips blank lines.
///
/// Uses `read_until` instead of `read_line` because the latter is not cancel
/// safe: a timeout in the viewer loop would discard the bytes already read.
/// The caller must reuse the same `buf` across calls so a partial frame is
/// completed on the next read. Completed frames are removed from `buf`.
pub async fn receive<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
    buf: &mut Vec<u8>,
) -> Result<Option<Value>> {
    loop {
        if reader.read_until(b'\n', buf).await? == 0 {
            if buf.is_empty() {
                return Ok(None);
            }
            let text =
                String::from_utf8(std::mem::take(buf)).context("invalid UTF-8 in JSON message")?;
            return parse_line(&text);
        }
        if !buf.ends_with(b"\n") {
            // Partial frame: keep it in `buf` and wait for the rest.
            continue;
        }
        let text =
            String::from_utf8(std::mem::take(buf)).context("invalid UTF-8 in JSON message")?;
        if let Some(value) = parse_line(&text)? {
            return Ok(Some(value));
        }
    }
}

/// Parses a line already read from the pipe. Blank lines are not messages.
pub fn parse_line(buf: &str) -> Result<Option<Value>> {
    let text = buf.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let value =
        serde_json::from_str(text).with_context(|| format!("invalid JSON message: {text}"))?;
    Ok(Some(value))
}

pub fn method(value: &Value) -> Option<&str> {
    value.get("method").and_then(Value::as_str)
}

/// Message name in either direction: streaming events use `event`, requests use `method`.
pub fn kind(value: &Value) -> Option<&str> {
    value
        .get("event")
        .and_then(Value::as_str)
        .or_else(|| method(value))
}

pub fn params(value: &Value) -> Value {
    value
        .get("params")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}))
}

pub fn error(message: impl Into<String>) -> Value {
    serde_json::json!({ "ok": false, "error": message.into() })
}

pub fn ok() -> Value {
    serde_json::json!({ "ok": true })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_protocol_is_one() {
        assert_eq!(PROTOCOL, 1);
    }

    #[test]
    fn base64_roundtrip() {
        let encoded = b64_encode(b"harpe");
        assert_eq!(encoded, "aGFycGU=");
        assert_eq!(b64_decode(&encoded).unwrap(), b"harpe");
        assert!(b64_decode("not base64!").is_err());
    }

    #[tokio::test]
    async fn partial_line_survives_a_cancelled_read() {
        use std::time::Duration;
        use tokio::io::{duplex, AsyncWriteExt};

        let message = serde_json::json!({
            "event": "output",
            "data": "gICAgA==",
            "offset": 1412581,
        });
        let mut wire = serde_json::to_vec(&message).unwrap();
        wire.push(b'\n');
        let split = wire.len() / 2;

        let (mut writer, stream) = duplex(4096);
        let mut reader = tokio::io::BufReader::new(stream);
        let sender = tokio::spawn(async move {
            writer.write_all(&wire[..split]).await.unwrap();
            tokio::time::sleep(Duration::from_millis(40)).await;
            writer.write_all(&wire[split..]).await.unwrap();
        });

        // The viewer cancels a read with a short timeout. Reusing the buffer
        // must keep the beginning of the frame, or parsing starts mid-base64.
        let mut line = Vec::new();
        assert!(
            tokio::time::timeout(Duration::from_millis(5), receive(&mut reader, &mut line))
                .await
                .is_err()
        );

        let value = receive(&mut reader, &mut line).await.unwrap().unwrap();
        assert_eq!(value, message);
        sender.await.unwrap();
    }

    #[test]
    fn message_helpers() {
        assert_eq!(parse_line(" \n").unwrap(), None);
        let request = serde_json::json!({
            "method": "session.create",
            "params": { "cols": 80 },
        });
        assert_eq!(method(&request), Some("session.create"));
        assert_eq!(kind(&request), Some("session.create"));
        assert_eq!(params(&request)["cols"], 80);
        assert_eq!(params(&serde_json::json!({})), serde_json::json!({}));

        let event = serde_json::json!({ "event": "output", "data": "eA==" });
        assert_eq!(kind(&event), Some("output"));
        assert_eq!(method(&event), None);
        assert_eq!(ok()["ok"], true);
        assert_eq!(error("bad request")["ok"], false);
    }
}

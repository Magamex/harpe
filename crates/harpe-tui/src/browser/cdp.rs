//! Minimal CDP client over a WebSocket: ids, a response/event router and
//! per-call timeouts. It is deliberately small and sequential: one check
//! drives one page, so there is no need for a background dispatcher.

use std::collections::VecDeque;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpStream;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

pub struct Cdp {
    stream: WebSocketStream<MaybeTlsStream<TcpStream>>,
    next_id: u64,
    /// Events received while a response was awaited. They are fed to the
    /// collector in arrival order.
    queue: VecDeque<Value>,
}

/// What a CDP frame is, from the client's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Incoming {
    Response(u64),
    Event,
    Ignore,
}

pub fn classify(value: &Value) -> Incoming {
    if let Some(id) = value.get("id").and_then(Value::as_u64) {
        Incoming::Response(id)
    } else if value.get("method").is_some() {
        Incoming::Event
    } else {
        Incoming::Ignore
    }
}

impl Cdp {
    pub async fn connect(url: &str) -> Result<Self, String> {
        let (stream, _) = connect_async(url)
            .await
            .map_err(|error| format!("no se pudo conectar al CDP: {error}"))?;
        Ok(Self {
            stream,
            next_id: 0,
            queue: VecDeque::new(),
        })
    }

    /// Send one command and wait for its response. Events seen meanwhile are
    /// queued; a response for another id is ignored.
    pub async fn call(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let request = json!({ "id": id, "method": method, "params": params });
        self.stream
            .send(Message::Text(request.to_string().into()))
            .await
            .map_err(|error| format!("CDP {method}: {error}"))?;
        let deadline = Instant::now() + timeout;
        loop {
            let message = tokio::time::timeout_at(deadline, self.stream.next())
                .await
                .map_err(|_| format!("CDP {method}: timeout"))?
                .ok_or_else(|| format!("CDP {method}: conexión cerrada"))?
                .map_err(|error| format!("CDP {method}: {error}"))?;
            match message {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(&text)
                        .map_err(|error| format!("CDP {method}: JSON {error}"))?;
                    match classify(&value) {
                        Incoming::Response(response_id) if response_id == id => {
                            if let Some(error) = value.get("error") {
                                return Err(format!("CDP {method}: {error}"));
                            }
                            return Ok(value.get("result").cloned().unwrap_or(Value::Null));
                        }
                        Incoming::Event => self.queue.push_back(value),
                        _ => {}
                    }
                }
                Message::Ping(payload) => {
                    let _ = self.stream.send(Message::Pong(payload)).await;
                }
                Message::Close(_) => {
                    return Err(format!("CDP {method}: conexión cerrada"));
                }
                _ => {}
            }
        }
    }

    /// Wait for one named event. Events already queued by an earlier call are
    /// considered first, so a fast page cannot lose its load event.
    pub async fn wait_event(&mut self, method: &str, timeout: Duration) -> Result<Value, String> {
        if let Some(position) = self
            .queue
            .iter()
            .position(|event| event.get("method").and_then(Value::as_str) == Some(method))
        {
            return Ok(self.queue.remove(position).expect("checked position"));
        }
        let deadline = Instant::now() + timeout;
        loop {
            let message = tokio::time::timeout_at(deadline, self.stream.next())
                .await
                .map_err(|_| format!("timeout esperando {method}"))?
                .ok_or_else(|| "conexión CDP cerrada".to_owned())?
                .map_err(|error| format!("CDP: {error}"))?;
            match message {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(&text)
                        .map_err(|error| format!("CDP: JSON {error}"))?;
                    if value.get("method").and_then(Value::as_str) == Some(method) {
                        return Ok(value);
                    }
                    if value.get("method").is_some() {
                        self.queue.push_back(value);
                    }
                }
                Message::Ping(payload) => {
                    let _ = self.stream.send(Message::Pong(payload)).await;
                }
                Message::Close(_) => return Err("conexión CDP cerrada".to_owned()),
                _ => {}
            }
        }
    }

    /// Read for a short window and queue every event. Responses are ignored.
    pub async fn drain(&mut self, window: Duration) {
        let deadline = Instant::now() + window;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            match tokio::time::timeout(remaining, self.stream.next()).await {
                Ok(Some(Ok(Message::Text(text)))) => {
                    if let Ok(value) = serde_json::from_str::<Value>(&text) {
                        if value.get("method").is_some() {
                            self.queue.push_back(value);
                        }
                    }
                }
                Ok(Some(Ok(Message::Ping(payload)))) => {
                    let _ = self.stream.send(Message::Pong(payload)).await;
                }
                Ok(Some(Ok(_))) => {}
                _ => return,
            }
        }
    }

    pub fn take_events(&mut self) -> Vec<Value> {
        self.queue.drain(..).collect()
    }

    pub async fn close(&mut self) {
        let _ = self.stream.close(None).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_route_responses_and_events_separately() {
        assert_eq!(
            classify(&json!({ "id": 7, "result": {} })),
            Incoming::Response(7)
        );
        assert_eq!(
            classify(&json!({ "method": "Page.loadEventFired", "params": {} })),
            Incoming::Event
        );
        assert_eq!(classify(&json!({ "weird": true })), Incoming::Ignore);
    }
}

//! JSONL recording format for PTY sessions.
//!
//! The on-disk schema is shared with diagnostics tooling: one JSON object per
//! line, tagged by `type`, with timestamps relative to the session start.

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

use anyhow::{Context, Result};
use base64::Engine;
use serde::{Deserialize, Serialize};

/// One timestamped event in a PTY session recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Start {
        t_ms: u64,
        cols: u16,
        rows: u16,
        command: Vec<String>,
    },
    Output {
        t_ms: u64,
        data_b64: String,
    },
    Resize {
        t_ms: u64,
        cols: u16,
        rows: u16,
    },
    End {
        t_ms: u64,
    },
}

/// Appends every event as a single JSON line, replacing any existing file.
pub fn write_jsonl(path: &Path, events: &[Event]) -> Result<()> {
    let mut file = File::create(path).with_context(|| format!("create {}", path.display()))?;
    for event in events {
        serde_json::to_writer(&mut file, event)?;
        file.write_all(b"\n")?;
    }
    Ok(())
}

/// Reads a recording written by [`write_jsonl`], ignoring blank lines.
pub fn read_jsonl(path: &Path) -> Result<Vec<Event>> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut events = Vec::new();

    for (index, line) in BufReader::new(file).lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let event: Event =
            serde_json::from_str(&line).with_context(|| format!("parse line {}", index + 1))?;
        events.push(event);
    }

    Ok(events)
}

/// Encodes raw PTY bytes for the `Output` event payload.
pub fn b64_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Decodes an `Output` event payload back into raw PTY bytes.
pub fn b64_decode(data: &str) -> Result<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .context("decode base64 data")
}

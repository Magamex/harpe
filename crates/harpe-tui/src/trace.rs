//! Read-only delegation status for the agent sidebar and the mux title.
//!
//! `harpe-delegate` already rebuilds the local audit as a screened timeline.
//! This module turns that report into a few numbers: actions and human verdicts.
//! It never copies notes, tokens, worktree paths or hashes into a row, and it
//! never writes, launches a panel, calls a model or changes the daemon.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;

/// Append-only audit written by the CLI and the daemon. No new file is created.
pub const AUDIT_FILE: &str = "delegations.jsonl";
const MAX_ERROR_CHARS: usize = 160;

/// Only numbers from a screened trace. This type has no free-text field, so a
/// copied status cannot become a second handoff.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct TraceSummary {
    pub events: usize,
    pub apply: usize,
    pub launch: usize,
    pub outcome: usize,
    pub remove: usize,
    pub valio: usize,
    pub no_valio: usize,
    pub incierto: usize,
    /// Events past the bounded view, counted but never copied.
    pub hidden: usize,
    /// Malformed or undeclared audit lines, counted but never copied.
    pub unreadable: usize,
}

/// What the dashboard knows about the delegation trace. An unreadable audit is
/// data: it must not hide the PTY state or crash the sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TraceStatus {
    /// The effective profile turned file-derived notices off.
    Off,
    /// No audit file yet.
    NoEvents,
    Ready(TraceSummary),
    Error {
        message: String,
    },
}

fn bound_message(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect();
    if clean.chars().count() <= MAX_ERROR_CHARS {
        return clean;
    }
    let keep = MAX_ERROR_CHARS.saturating_sub(1);
    let mut short: String = clean.chars().take(keep).collect();
    short.push('…');
    short
}

/// Rebuild the bounded counts from the same audit as `harpe delegate trace`.
pub fn observe(dir: &Path) -> TraceStatus {
    if !dir.join(AUDIT_FILE).exists() {
        return TraceStatus::NoEvents;
    }
    let report = match harpe_delegate::trace(dir, None, None) {
        Ok(report) => report,
        Err(error) => {
            return TraceStatus::Error {
                message: bound_message(&format!("{error:#}")),
            }
        }
    };
    if report.lines == 0 {
        return TraceStatus::NoEvents;
    }
    let mut summary = TraceSummary {
        events: report.events.len(),
        hidden: report.hidden,
        unreadable: report.unreadable,
        ..TraceSummary::default()
    };
    for event in &report.events {
        match event.action {
            "aplicar" => summary.apply += 1,
            "lanzar" => summary.launch += 1,
            "resultado" => summary.outcome += 1,
            "cerrar" => summary.remove += 1,
            _ => {}
        }
        match event.verdict.as_deref() {
            Some("valió") => summary.valio += 1,
            Some("no valió") => summary.no_valio += 1,
            Some("incierto") => summary.incierto += 1,
            _ => {}
        }
    }
    TraceStatus::Ready(summary)
}

/// Compact pane-title marker. It is a count, never a note or a path.
pub fn marker(status: &TraceStatus) -> String {
    match status {
        TraceStatus::Ready(view) => format!(" d:{}", view.events),
        _ => String::new(),
    }
}

/// One-line description for the detail pane.
pub fn format_trace(status: &TraceStatus) -> String {
    match status {
        TraceStatus::Off => "off".to_owned(),
        TraceStatus::NoEvents => "sin delegaciones".to_owned(),
        TraceStatus::Error { message } => format!("error: {message}"),
        TraceStatus::Ready(view) => {
            // Zero counts carry no news; omitting them keeps the detail line
            // readable in a narrow pane. Non-zero counts are still all shown.
            let mut parts = vec![format!("{} eventos", view.events)];
            for (count, label) in [
                (view.apply, "aplicar"),
                (view.launch, "lanzar"),
                (view.outcome, "resultado"),
                (view.remove, "cerrar"),
                (view.valio, "valio"),
                (view.no_valio, "no valio"),
                (view.incierto, "incierto"),
                (view.hidden, "ocultos"),
                (view.unreadable, "ilegibles"),
            ] {
                if count > 0 {
                    parts.push(format!("{count} {label}"));
                }
            }
            parts.join(" · ")
        }
    }
}

/// Cached observation for the interactive loops. A disabled plan returns `Off`
/// without touching the audit file.
pub struct TraceWatcher {
    dir: PathBuf,
    interval: Duration,
    last: Option<Instant>,
    status: TraceStatus,
}

impl TraceWatcher {
    pub fn new(dir: PathBuf, interval: Duration) -> Self {
        Self {
            dir,
            interval,
            last: None,
            status: TraceStatus::NoEvents,
        }
    }

    pub fn current(&mut self, now: Instant, enabled: bool) -> TraceStatus {
        if !enabled {
            return TraceStatus::Off;
        }
        let due = match self.last {
            None => true,
            Some(previous) => now.duration_since(previous) >= self.interval,
        };
        if due {
            self.status = observe(&self.dir);
            self.last = Some(now);
        }
        self.status.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_messages_are_single_line_and_bounded() {
        let long = "x".repeat(MAX_ERROR_CHARS * 2);
        let message = bound_message(&format!("primero\nsegundo {long}"));
        assert!(message.chars().count() <= MAX_ERROR_CHARS);
        assert!(!message.contains('\n'));
        assert!(message.ends_with('…'));
    }
}

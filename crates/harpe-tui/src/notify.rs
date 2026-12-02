//! Native decision notifications through OSC 9.
//!
//! The mux already tracks decision edges in [`crate::notices`]. This module
//! turns one fresh batch into one terminal notification, but only when the
//! terminal is unfocused and the host is known to support OSC 9. No daemon,
//! file or protocol is involved.

use std::collections::HashMap;
use std::io::{self, Write};
use std::time::{Duration, Instant};

use crate::notices::DecisionNotice;

/// Longest notification text, in characters.
pub const MAX_NOTIFY_CHARS: usize = 80;
/// Minimum gap between two notifications; extra edges are discarded.
pub const COOLDOWN: Duration = Duration::from_secs(2);

/// Where the escape sequence goes. Tests inject a vector; the mux uses stdout.
pub trait Sink {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()>;
}

/// Terminal sink: write the OSC bytes and flush so the emulator sees them.
pub struct StdoutSink;

impl Sink for StdoutSink {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut stdout = io::stdout();
        stdout.write_all(bytes)?;
        stdout.flush()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Decide from the environment (see [`support`]).
    Auto,
    /// Always send, even on an unsupported terminal.
    On,
    /// Never send.
    Off,
}

/// Whether the host terminal advertises OSC 9 support through its environment.
pub fn support(env: &HashMap<String, String>) -> bool {
    if env.contains_key("WT_SESSION") {
        return true;
    }
    if let Some(program) = env.get("TERM_PROGRAM") {
        if matches!(program.as_str(), "iTerm.app" | "WezTerm" | "vscode") {
            return true;
        }
    }
    env.get("TERM").is_some_and(|term| {
        let term = term.to_lowercase();
        ["kitty", "wezterm", "foot", "ghostty"]
            .iter()
            .any(|marker| term.contains(marker))
    })
}

/// Reduce arbitrary text to one line without truncating: controls and runs of
/// spaces become a single space. Shared by the OSC text and the decision toast.
pub fn clean(text: &str) -> String {
    let mut clean = String::new();
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_control() || ch == ' ' {
            pending_space = !clean.is_empty();
            continue;
        }
        if pending_space {
            clean.push(' ');
            pending_space = false;
        }
        clean.push(ch);
    }
    clean
}

/// Reduce arbitrary text to one bounded line: [`clean`], then the cap.
pub fn sanitize(text: &str) -> String {
    bound(&clean(text), MAX_NOTIFY_CHARS)
}

/// OSC 9 bytes for an already sanitized text. Empty text sends nothing.
pub fn escape(text: &str) -> Option<Vec<u8>> {
    (!text.is_empty()).then(|| format!("\x1b]9;{text}\x07").into_bytes())
}

fn support_current() -> bool {
    let env: HashMap<String, String> = std::env::vars().collect();
    support(&env)
}

fn bound(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(max.saturating_sub(1)).collect();
    clipped.push('…');
    clipped
}

/// One notification at a time, with the edge/cooldown policy.
pub struct Notifier {
    mode: Mode,
    sink: Box<dyn Sink>,
    last: Option<Instant>,
}

impl Notifier {
    pub fn new(mode: Mode) -> Self {
        Self::with_sink(mode, Box::new(StdoutSink))
    }

    pub fn with_sink(mode: Mode, sink: Box<dyn Sink>) -> Self {
        let mode = match mode {
            Mode::Auto if !support_current() => Mode::Off,
            other => other,
        };
        Self {
            mode,
            sink,
            last: None,
        }
    }

    /// Send at most one notification for a fresh batch. Returns the sanitized
    /// text that was written, or `None` when nothing was sent.
    pub fn on_decision(
        &mut self,
        fresh: &[DecisionNotice],
        focused: bool,
        now: Instant,
    ) -> Option<String> {
        if self.mode == Mode::Off || focused || fresh.is_empty() {
            return None;
        }
        if self.last.is_some_and(|last| {
            now.checked_duration_since(last)
                .is_some_and(|elapsed| elapsed < COOLDOWN)
        }) {
            return None;
        }

        let oldest = &fresh[0];
        let remaining = fresh.len().saturating_sub(1);
        let suffix = if remaining > 0 {
            format!(" +{remaining}")
        } else {
            String::new()
        };
        let id: String = oldest.id.chars().take(8).collect();
        let text = sanitize(&format!(
            "harpe: {} ({id}) necesita decisión{suffix}",
            oldest.label
        ));
        let bytes = escape(&text)?;
        if self.sink.send(&bytes).is_err() {
            return None;
        }
        self.last = Some(now);
        Some(text)
    }
}

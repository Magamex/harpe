//! Bounded, in-memory history of mux notices.
//!
//! The toast shows only the current notice for a few seconds; this log keeps
//! the recent ones so the operator can re-read them. It dies with the mux: no
//! file, daemon or protocol is involved.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::picker::flat_bounded;

/// Oldest entries are dropped once this many are kept.
pub const MAX_HISTORY: usize = 20;
/// A notice is bounded so a single line can never grow without limit.
pub const MAX_NOTICE_CHARS: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticeEntry {
    pub text: String,
    pub at: Instant,
}

/// The current notice (for the toast) plus the recent history, newest first.
#[derive(Clone, Debug, Default)]
pub struct NoticeLog {
    pub current: Option<NoticeEntry>,
    entries: VecDeque<NoticeEntry>,
}

impl NoticeLog {
    /// Record one notice: it becomes the toast and the newest history entry.
    pub fn push(&mut self, text: impl Into<String>) {
        let entry = NoticeEntry {
            text: flat_bounded(&text.into(), MAX_NOTICE_CHARS),
            at: Instant::now(),
        };
        self.current = Some(entry.clone());
        self.entries.push_front(entry);
        self.entries.truncate(MAX_HISTORY);
    }

    /// Hide the toast without touching the history.
    pub fn dismiss_current(&mut self) {
        self.current = None;
    }

    pub fn entries(&self) -> &VecDeque<NoticeEntry> {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Short relative age for the history list.
pub fn age_label(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds == 0 {
        "ahora".to_owned()
    } else if seconds < 60 {
        format!("hace {seconds} s")
    } else if seconds < 3_600 {
        format!("hace {} min", seconds / 60)
    } else {
        format!("hace {} h", seconds / 3_600)
    }
}

/// Wrap a notice by characters, never by words or path separators.
pub fn detail_lines(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    chars
        .chunks(width)
        .map(|chunk| chunk.iter().collect())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_twenty_notices_are_kept_newest_first() {
        let mut log = NoticeLog::default();
        for index in 0..25 {
            log.push(format!("aviso {index}"));
        }
        assert_eq!(log.len(), MAX_HISTORY);
        let entries: Vec<&NoticeEntry> = log.entries().iter().collect();
        assert_eq!(entries.first().unwrap().text, "aviso 24");
        assert_eq!(entries.last().unwrap().text, "aviso 5");
        assert_eq!(log.current.as_ref().unwrap().text, "aviso 24");
        assert!(!entries.iter().any(|entry| entry.text == "aviso 4"));

        let long = "x".repeat(MAX_NOTICE_CHARS * 2);
        log.push(&long);
        let text = &log.current.as_ref().unwrap().text;
        assert!(text.chars().count() <= MAX_NOTICE_CHARS);
        assert!(text.ends_with('…'));
    }

    #[test]
    fn ages_are_short_and_the_detail_keeps_every_character() {
        assert_eq!(age_label(Duration::from_millis(200)), "ahora");
        assert_eq!(age_label(Duration::from_secs(12)), "hace 12 s");
        assert_eq!(age_label(Duration::from_secs(125)), "hace 2 min");
        assert_eq!(age_label(Duration::from_secs(7_200)), "hace 2 h");

        let text = "panel vivo abcdefgh; usa harpe server retire abcdefgh-1111-2222-3333-444455556666 --token <token>";
        let lines = detail_lines(text, 17);
        assert!(lines.iter().all(|line| line.chars().count() <= 17));
        assert_eq!(lines.concat(), text);
        assert!(lines.len() > 1);
    }
}

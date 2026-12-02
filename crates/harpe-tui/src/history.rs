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
    /// `mux` for a toast notice, `picker` for an inventory footer mirrored in.
    pub origin: String,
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
            origin: "mux".to_owned(),
        };
        self.current = Some(entry.clone());
        self.entries.push_front(entry);
        self.entries.truncate(MAX_HISTORY);
    }

    /// Add a notice to the history only: it never becomes the toast and it is
    /// skipped when the newest entry already has the same text.
    pub fn push_from(&mut self, origin: &str, text: impl Into<String>) {
        let text = flat_bounded(&text.into(), MAX_NOTICE_CHARS);
        if self.entries.front().is_some_and(|entry| entry.text == text) {
            return;
        }
        self.entries.push_front(NoticeEntry {
            text,
            at: Instant::now(),
            origin: origin.to_owned(),
        });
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

/// Literal, case-insensitive filter over the notice text and its origin. An
/// empty query does not filter; the age is not part of the searchable text.
pub fn matches(entry: &NoticeEntry, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let query = query.to_lowercase();
    entry.text.to_lowercase().contains(&query) || entry.origin.to_lowercase().contains(&query)
}

/// Indices of the entries matching `query`, in history order (newest first).
pub fn visible(entries: &VecDeque<NoticeEntry>, query: &str) -> Vec<usize> {
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| matches(entry, query))
        .map(|(index, _)| index)
        .collect()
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

    #[test]
    fn the_history_filter_matches_text_and_origin_but_not_the_age() {
        let mut log = NoticeLog::default();
        log.push_from("picker", "no se retiró: en uso");
        log.push("layout guardado");
        log.push("error del daemon");
        let entries = log.entries();

        // Text words match without case, and so do the origins.
        assert!(matches(&entries[0], "daemon"));
        assert!(matches(&entries[0], "MUX"));
        assert!(matches(&entries[1], "GUARDADO"));
        assert!(matches(&entries[2], "PICKER"));
        assert!(matches(&entries[2], "Retiró"));
        // An empty query does not filter.
        assert!(matches(&entries[0], ""));

        // The age is rendered by the list, not stored in the entry.
        assert!(!matches(&entries[0], "hace 3 s"));

        assert_eq!(visible(entries, "mux"), vec![0, 1]);
        assert_eq!(visible(entries, "picker"), vec![2]);
        assert_eq!(visible(entries, ""), vec![0, 1, 2]);
        assert!(visible(entries, "hace 3 s").is_empty());
    }

    #[test]
    fn push_from_keeps_the_origin_and_does_not_replace_the_toast() {
        let mut log = NoticeLog::default();
        log.push("copiado");
        assert_eq!(log.current.as_ref().unwrap().text, "copiado");
        assert_eq!(log.entries().front().unwrap().origin, "mux");

        log.push_from("picker", "no se retiró: en uso");
        let newest = log.entries().front().unwrap();
        assert_eq!(newest.origin, "picker");
        assert_eq!(newest.text, "no se retiró: en uso");
        // The toast keeps the mux notice.
        assert_eq!(log.current.as_ref().unwrap().text, "copiado");

        let before = log.len();
        log.push_from("picker", "no se retiró: en uso");
        assert_eq!(log.len(), before, "the same text is not duplicated");

        for index in 0..25 {
            log.push_from("picker", format!("picker {index}"));
        }
        assert_eq!(log.len(), MAX_HISTORY);
    }
}

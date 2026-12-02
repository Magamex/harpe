//! Contracts for native OSC 9 decision notifications.
//!
//! Everything here uses an in-memory sink and synthetic instants: no terminal,
//! daemon or process is involved.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::rc::Rc;
use std::time::{Duration, Instant};

use harpe_tui::notices::DecisionNotice;
use harpe_tui::notify::{
    clean, escape, sanitize, support, Mode, Notifier, Sink, COOLDOWN, MAX_NOTIFY_CHARS,
};

#[derive(Clone, Default)]
struct Capture(Rc<RefCell<Vec<Vec<u8>>>>);

impl Sink for Capture {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.borrow_mut().push(bytes.to_vec());
        Ok(())
    }
}

impl Capture {
    fn sent(&self) -> Vec<Vec<u8>> {
        self.0.borrow().clone()
    }
}

fn notice(id: &str, label: &str) -> DecisionNotice {
    DecisionNotice {
        id: id.to_owned(),
        label: label.to_owned(),
    }
}

fn notifier(mode: Mode) -> (Notifier, Capture) {
    let capture = Capture::default();
    (
        Notifier::with_sink(mode, Box::new(capture.clone())),
        capture,
    )
}

#[test]
fn escape_is_osc9_and_empty_text_sends_nothing() {
    assert_eq!(escape("hola").unwrap(), b"\x1b]9;hola\x07");
    assert_eq!(escape("a b").unwrap(), b"\x1b]9;a b\x07");
    assert!(escape("").is_none());
}

#[test]
fn decision_labels_are_cleaned_before_the_toast() {
    assert_eq!(clean("A\u{1b}B"), "A B");
    assert_eq!(clean("  A\t\tB  "), "A B");
    assert!(!clean("A\u{7}B").contains('\u{1b}'));

    let notice = DecisionNotice {
        id: "abcdefgh1234".to_owned(),
        label: "A\u{1b}B".to_owned(),
    };
    let text = harpe_tui::notices::notice_text(std::slice::from_ref(&notice));
    assert!(text.contains("A B"), "{text}");
    assert!(!text.contains('\u{1b}'), "{text}");
}

#[test]
fn sanitize_replaces_controls_and_collapses_spaces() {
    assert_eq!(sanitize("a\tb\nc\rd\x07e"), "a b c d e");
    assert_eq!(sanitize("  a   b  "), "a b");
    assert_eq!(sanitize("uno"), "uno");
    assert_eq!(sanitize("\u{1b}[2J\u{9b}x"), "[2J x");
}

#[test]
fn sanitize_caps_at_eighty_characters() {
    let clean = sanitize(&"x".repeat(200));
    assert_eq!(clean.chars().count(), MAX_NOTIFY_CHARS);
    assert!(clean.ends_with('…'));
    assert_eq!(clean.chars().filter(|ch| *ch == 'x').count(), 79);
}

#[test]
fn an_osc_label_cannot_close_or_open_the_sequence() {
    let label = "x\u{1b}]52;c;Zm9v\u{7}y";
    let clean = sanitize(label);
    assert!(!clean.contains('\u{1b}'));
    assert_eq!(clean, "x ]52;c;Zm9v y");

    let (mut notifier, capture) = notifier(Mode::On);
    let text = notifier
        .on_decision(&[notice("abcdefgh-1234", label)], false, Instant::now())
        .unwrap();
    assert!(!text.contains('\u{1b}'));
    let sent = capture.sent();
    assert_eq!(sent.len(), 1);
    let bytes = &sent[0];
    assert_eq!(bytes.iter().filter(|byte| **byte == 0x1b).count(), 1);
    assert!(bytes.starts_with(b"\x1b]9;"));
    assert!(bytes.ends_with(b"\x07"));
    assert!(text.contains("]52;c;Zm9v"));
}

#[test]
fn support_recognizes_known_terminals_only() {
    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    assert!(support(&env(&[("WT_SESSION", "")])));
    assert!(support(&env(&[("TERM_PROGRAM", "iTerm.app")])));
    assert!(support(&env(&[("TERM_PROGRAM", "WezTerm")])));
    assert!(support(&env(&[("TERM_PROGRAM", "vscode")])));
    assert!(support(&env(&[("TERM", "xterm-kitty")])));
    assert!(support(&env(&[("TERM", "wezterm")])));
    assert!(support(&env(&[("TERM", "foot")])));
    assert!(support(&env(&[("TERM", "ghostty")])));

    assert!(!support(&env(&[("TERM", "xterm-256color")])));
    assert!(!support(&env(&[
        ("TERM", "xterm-256color"),
        ("VTE_VERSION", "7000"),
    ])));
    assert!(!support(&env(&[("TERM_PROGRAM", "conhost")])));
    assert!(!support(&env(&[])));
}

#[test]
fn mode_off_never_sends_and_mode_on_forces_it() {
    let (mut off, capture) = notifier(Mode::Off);
    assert!(off
        .on_decision(&[notice("aaa", "opencode")], false, Instant::now())
        .is_none());
    assert!(capture.sent().is_empty());

    let (mut on, capture) = notifier(Mode::On);
    assert!(on
        .on_decision(&[notice("aaa", "opencode")], false, Instant::now())
        .is_some());
    assert_eq!(capture.sent().len(), 1);
}

#[test]
fn a_batch_sends_one_notice_with_the_oldest_and_the_count() {
    let fresh = [
        notice("aaa-1111", "opencode"),
        notice("bbb-2222", "claude"),
        notice("ccc-3333", "codex"),
    ];
    let t0 = Instant::now();
    let (mut notifier, capture) = notifier(Mode::On);
    let text = notifier.on_decision(&fresh, false, t0).unwrap();
    assert!(text.contains("harpe: opencode"));
    assert!(text.contains("(aaa-1111)"));
    assert!(text.contains("+2"));
    assert_eq!(capture.sent().len(), 1);

    // The next edge poll returns an empty batch: the same panel does not repeat.
    assert!(notifier
        .on_decision(&[], false, t0 + Duration::from_secs(3))
        .is_none());
    assert_eq!(capture.sent().len(), 1);
}

#[test]
fn focus_and_cooldown_gate_the_notification() {
    let t0 = Instant::now();
    let fresh = [notice("aaa", "opencode")];
    let (mut notifier, capture) = notifier(Mode::On);

    assert!(notifier.on_decision(&fresh, true, t0).is_none());
    assert_eq!(capture.sent().len(), 0);

    assert!(notifier.on_decision(&fresh, false, t0).is_some());
    assert_eq!(capture.sent().len(), 1);

    assert!(notifier
        .on_decision(&fresh, false, t0 + Duration::from_secs(1))
        .is_none());
    assert_eq!(capture.sent().len(), 1);

    assert!(notifier
        .on_decision(&fresh, false, t0 + COOLDOWN + Duration::from_secs(1))
        .is_some());
    assert_eq!(capture.sent().len(), 2);
}

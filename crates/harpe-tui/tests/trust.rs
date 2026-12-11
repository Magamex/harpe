//! Trust-level contracts: queue timing, manual controls, the 15-minute pass,
//! new delegations and the `Prefijo+Y` cycle texts.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use harpe_server::session::SessionInfo;
use harpe_tui::panel_trust::{
    assisted_notice, autonomous_notice, manual_notice, pass_question, Cycle, InputDecision, Level,
    PanelTrust, Payload, TextAction, HUMAN_NOTICE, NO_TOKEN_NOTICE, PASS_SECONDS,
};
use harpe_tui::queue::{decide, Drain, Queue};

fn info(id: &str, delegated: bool) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        command: vec!["opencode".to_owned()],
        alive: true,
        cols: 80,
        rows: 24,
        state: "Working".to_owned(),
        needs_decision: false,
        lines: 1,
        bytes: 16,
        limit_lines: 10_000,
        pid: None,
        usage: Default::default(),
        delegated,
        worktree: delegated.then(|| std::path::PathBuf::from("C:/repo-fan1")),
        repo: delegated.then(|| std::path::PathBuf::from("C:/repo")),
        cwd: None,
        title: None,
        declared: None,
    }
}

fn infos(ids: &[(&str, bool)]) -> HashMap<String, SessionInfo> {
    ids.iter()
        .map(|(id, delegated)| ((*id).to_owned(), info(id, *delegated)))
        .collect()
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

#[test]
fn a_blocked_queue_stays_and_after_confirming_sends_once() {
    let now = Instant::now();
    let mut trust = PanelTrust::new(&infos(&[("del", true)]));
    let mut queue = Queue::default();
    queue.enqueue("uno").unwrap();
    assert!(queue.ready("Done"));
    assert_eq!(
        trust.text_action("del", true, true, false, now),
        TextAction::Confirm
    );
    assert_eq!(queue.len(), 1, "confirm must not pop the message");

    trust.confirm("del");
    assert_eq!(
        trust.text_action("del", true, true, false, now),
        TextAction::Send
    );
    let Drain::Send(text) = decide(&mut queue, "Done", "Working", false) else {
        panic!("expected the queued message");
    };
    assert_eq!(text, "uno");
    assert!(queue.is_empty());
    assert_eq!(decide(&mut queue, "Done", "Done", false), Drain::None);
}

#[test]
fn manual_ctrl_c_asks_even_after_unlock() {
    let now = Instant::now();
    let mut trust = PanelTrust::new(&infos(&[("del", true)]));
    trust.confirm("del");
    trust.set_level("del", Level::Manual);
    let ctrl_c = key(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(
        trust.decision("del", true, now, Payload::Keys(&ctrl_c)),
        InputDecision::Confirm
    );
    // Confirming again does not bypass Manual for the next control key.
    trust.confirm("del");
    assert_eq!(
        trust.decision("del", true, now, Payload::Keys(&ctrl_c)),
        InputDecision::Confirm
    );
    assert_eq!(
        trust.decision("del", true, now, Payload::Text),
        InputDecision::Allow
    );
    let plain = key(KeyCode::Char('a'), KeyModifiers::NONE);
    assert_eq!(
        trust.decision("del", true, now, Payload::Keys(&plain)),
        InputDecision::Allow
    );
}

#[test]
fn a_fifteen_minute_pass_allows_keys_and_text_then_expires() {
    let start = Instant::now();
    let until = start + Duration::from_secs(PASS_SECONDS);
    let mut trust = PanelTrust::new(&infos(&[("del", true)]));
    trust.set_level("del", Level::Autonomous { until });
    let ctrl_c = key(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(
        trust.decision("del", true, start, Payload::Keys(&ctrl_c)),
        InputDecision::Allow
    );
    assert_eq!(
        trust.decision("del", true, start, Payload::Text),
        InputDecision::Allow
    );
    assert_eq!(trust.label("base", "del", true, start), "base [pase 15m]");

    let last_second = until - Duration::from_secs(1);
    assert_eq!(
        trust.decision("del", true, last_second, Payload::Text),
        InputDecision::Allow
    );
    assert_eq!(
        trust.decision("del", true, until, Payload::Keys(&ctrl_c)),
        InputDecision::Confirm
    );
    assert_eq!(trust.level("del"), Level::Assisted);
    assert_eq!(trust.label("base", "del", true, until), "base");
}

#[test]
fn a_new_delegation_keeps_the_unlock_and_the_pass() {
    let now = Instant::now();
    let mut trust = PanelTrust::new(&infos(&[("del", true)]));
    trust.confirm("del");
    trust.set_level(
        "del",
        Level::Autonomous {
            until: now + Duration::from_secs(PASS_SECONDS),
        },
    );
    trust.observe(&infos(&[("del", true), ("nuevo", true)]));
    assert_eq!(
        trust.decision("del", true, now, Payload::Text),
        InputDecision::Allow
    );
    assert!(matches!(trust.level("del"), Level::Autonomous { .. }));
    assert_eq!(trust.level("nuevo"), Level::Assisted);
    assert_eq!(
        trust.decision("nuevo", true, now, Payload::Text),
        InputDecision::Confirm
    );
}

#[test]
fn y_cycle_reports_human_and_token_and_raises_after_yes() {
    let now = Instant::now();
    let mut trust = PanelTrust::new(&infos(&[("del", true), ("hum", false)]));
    assert_eq!(trust.cycle("hum", true, now), Cycle::Human);
    assert_eq!(trust.cycle("del", false, now), Cycle::NoToken);
    assert_eq!(trust.cycle("del", true, now), Cycle::ConfirmPass);
    assert_eq!(HUMAN_NOTICE, "la confianza es para paneles delegados");
    assert_eq!(NO_TOKEN_NOTICE, "sin token no se puede habilitar");
    assert_eq!(
        pass_question("opencode 3f9a1c02"),
        "¿pase de 15 min para opencode 3f9a1c02? y/N"
    );

    // The mux applies this when the human answers `y`.
    trust.set_level(
        "del",
        Level::Autonomous {
            until: now + Duration::from_secs(PASS_SECONDS),
        },
    );
    assert_eq!(
        autonomous_notice("opencode 3f9a1c02"),
        "confianza: opencode 3f9a1c02 autónomo 15 min"
    );
    assert_eq!(
        trust.decision("del", true, now, Payload::Text),
        InputDecision::Allow
    );
    assert_eq!(trust.label("base", "del", true, now), "base [pase 15m]");
    assert_eq!(trust.cycle("del", true, now), Cycle::Set(Level::Manual));
    assert_eq!(
        manual_notice("opencode 3f9a1c02"),
        "confianza: opencode 3f9a1c02 manual"
    );
    trust.set_level("del", Level::Manual);
    assert_eq!(trust.cycle("del", true, now), Cycle::Set(Level::Assisted));
    assert_eq!(
        assisted_notice("opencode 3f9a1c02"),
        "confianza: opencode 3f9a1c02 asistido"
    );
}

//! Contracts for copying from the agent sidebar. The pure action table and
//! clipboard payload must never leak escape sequences or depend on a daemon.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use harpe_client::help::{
    agents_copy_action, agents_row_clipboard, AgentsCopyAction, AGENTS_ROW_CLIPBOARD_MAX_CHARS,
};
use harpe_server::resources::ResourceUsage;
use harpe_server::session::SessionInfo;
use harpe_tui::agents::AgentDashboard;

fn info(id: &str, command: &[&str], state: &str) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        command: command.iter().map(|text| (*text).to_owned()).collect(),
        alive: true,
        cols: 120,
        rows: 40,
        state: state.to_owned(),
        needs_decision: false,
        lines: 42,
        bytes: 2_048,
        limit_lines: 10_000,
        pid: Some(4242),
        usage: ResourceUsage::default(),
        delegated: false,
        worktree: None,
        repo: None,
        cwd: None,
        title: None,
        declared: None,
    }
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

#[test]
fn only_unmodified_y_and_c_copy_and_releases_are_ignored() {
    assert_eq!(
        agents_copy_action(key(KeyCode::Char('y'), KeyModifiers::NONE)),
        AgentsCopyAction::Id
    );
    assert_eq!(
        agents_copy_action(key(KeyCode::Char('Y'), KeyModifiers::NONE)),
        AgentsCopyAction::Id
    );
    assert_eq!(
        agents_copy_action(key(KeyCode::Char('c'), KeyModifiers::NONE)),
        AgentsCopyAction::Detail
    );
    assert_eq!(
        agents_copy_action(key(KeyCode::Char('C'), KeyModifiers::NONE)),
        AgentsCopyAction::Detail
    );
    assert_eq!(
        agents_copy_action(key(KeyCode::Char('y'), KeyModifiers::CONTROL)),
        AgentsCopyAction::Ignore
    );
    assert_eq!(
        agents_copy_action(key(KeyCode::Enter, KeyModifiers::NONE)),
        AgentsCopyAction::Ignore
    );
    let release = KeyEvent::new_with_kind(
        KeyCode::Char('y'),
        KeyModifiers::NONE,
        KeyEventKind::Release,
    );
    assert_eq!(agents_copy_action(release), AgentsCopyAction::Ignore);
}

#[test]
fn selected_row_copies_a_bare_id_or_the_bounded_detail() {
    let mut dashboard = AgentDashboard::default();
    dashboard.update(&[
        info("aaa-first", &["cmd.exe", "/c", "opencode"], "Working"),
        info("bbb-second", &["cmd.exe", "/c", "codex"], "Done"),
    ]);
    dashboard.select_relative(1);

    let id = dashboard.clipboard(false).unwrap();
    assert_eq!(id, "bbb-second");
    let detail = dashboard.clipboard(true).unwrap();
    for needle in [
        "id: bbb-second",
        "command: cmd.exe /c codex",
        "state: Done",
        "flujo: ",
        "paso: ",
        "revisión: ",
        "anotaciones: ",
        "delegación: ",
        "resources: ",
        "pid: ",
        "needs decision: ",
        "scrollback: ",
        "alive: ",
    ] {
        assert!(detail.contains(needle), "falta {needle:?} en {detail}");
    }
    assert!(detail.chars().count() <= AGENTS_ROW_CLIPBOARD_MAX_CHARS);
    assert!(!detail.contains('\u{1b}'));
}

#[test]
fn clipboard_payload_strips_escapes_and_stays_bounded() {
    let mut dashboard = AgentDashboard::default();
    dashboard.update(&[info(
        "abc\u{1b}[31m\nPS> echo MAL",
        &["cmd.exe", "/c", "payload\r\necho MAL"],
        "Working",
    )]);
    let id = dashboard.clipboard(false).unwrap();
    assert_eq!(id, "abc[31m\nPS> echo MAL");
    assert!(!id.contains('\u{1b}'));
    let bounded = "a".repeat(AGENTS_ROW_CLIPBOARD_MAX_CHARS + 20) + "\nMAL";
    assert_eq!(
        agents_row_clipboard(&bounded).chars().count(),
        AGENTS_ROW_CLIPBOARD_MAX_CHARS
    );
}

#[test]
fn no_selection_has_no_payload() {
    let dashboard = AgentDashboard::default();
    assert_eq!(dashboard.clipboard(false), None);
    assert_eq!(dashboard.clipboard(true), None);
}

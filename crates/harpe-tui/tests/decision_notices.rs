//! Contracts for mux decision notices: one edge per blocked panel, bounded
//! text, and a jump that can reach a panel in another tab or workspace.

use std::collections::{HashMap, HashSet};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use harpe_server::resources::ResourceUsage;
use harpe_server::session::SessionInfo;
use harpe_tui::mux::{MuxAction, Prefix};
use harpe_tui::notices::{notice_text, DecisionNotices, MAX_DECISION_NOTICES};
use harpe_tui::workspaces::{parse_tab_spec, Workspaces};
use harpe_workflow::{NextKind, NextStep, WorkflowState};

fn step(kind: NextKind) -> NextStep {
    NextStep {
        schema: "harpe-workflow-next/v1".to_owned(),
        state: WorkflowState::Working,
        rule: "default",
        kind,
        label: kind.label().to_owned(),
        command: String::new(),
        prompt: String::new(),
        automatic: false,
        human_decision: kind.is_human(),
    }
}

fn info(id: &str, needs_decision: bool, alive: bool) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        command: vec!["cmd.exe".to_owned(), "/c".to_owned(), "opencode".to_owned()],
        alive,
        cols: 120,
        rows: 40,
        state: "WaitingPermission".to_owned(),
        needs_decision,
        lines: 12,
        bytes: 512,
        limit_lines: 10_000,
        pid: None,
        usage: ResourceUsage::default(),
        delegated: false,
        worktree: None,
        repo: None,
        cwd: None,
        title: None,
        declared: None,
    }
}

fn snapshot(sessions: Vec<SessionInfo>) -> HashMap<String, SessionInfo> {
    sessions
        .into_iter()
        .map(|info| (info.id.clone(), info))
        .collect()
}

#[test]
fn a_blocked_panel_is_announced_once_until_it_leaves_and_returns() {
    let mut notices = DecisionNotices::default();
    let mut infos = snapshot(vec![info("s1", true, true)]);
    let steps = HashMap::new();

    let fresh = notices.observe(&infos, &steps);
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].id, "s1");
    assert_eq!(fresh[0].label, "opencode");
    assert!(notices.observe(&infos, &steps).is_empty());

    infos.get_mut("s1").expect("session").needs_decision = false;
    assert!(notices.observe(&infos, &steps).is_empty());
    infos.get_mut("s1").expect("session").needs_decision = true;
    assert_eq!(notices.observe(&infos, &steps).len(), 1);
}

#[test]
fn a_blocked_session_outside_the_mux_does_not_page() {
    let mut notices = DecisionNotices::default();
    let infos = snapshot(vec![info("fuera", true, true), info("dentro", true, true)]);
    let steps = HashMap::new();
    let visible = HashSet::from(["dentro".to_owned()]);

    let fresh = notices.observe_visible(&infos, &steps, &visible);
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].id, "dentro");
    assert_eq!(notices.pending().len(), 1);
}

#[test]
fn a_file_decision_pages_without_a_detector_flag() {
    let mut notices = DecisionNotices::default();
    let infos = snapshot(vec![info("s2", false, true)]);
    let mut steps = HashMap::new();
    steps.insert("s2".to_owned(), step(NextKind::Decide));

    assert_eq!(notices.observe(&infos, &steps).len(), 1);
    steps.insert("s2".to_owned(), step(NextKind::Continue));
    assert!(notices.observe(&infos, &steps).is_empty());
}

#[test]
fn a_dead_panel_does_not_page_and_its_pending_notice_is_dropped() {
    let mut notices = DecisionNotices::default();
    let mut infos = snapshot(vec![info("s3", true, true)]);
    let steps = HashMap::new();
    assert_eq!(notices.observe(&infos, &steps).len(), 1);

    infos.get_mut("s3").expect("session").alive = false;
    assert!(notices.observe(&infos, &steps).is_empty());
    assert!(notices.take_next().is_none());
}

#[test]
fn pending_notices_are_bounded_and_pop_in_a_stable_order() {
    let mut notices = DecisionNotices::default();
    let sessions = (0..12)
        .map(|index| info(&format!("s{index:02}"), true, true))
        .collect();
    let infos = snapshot(sessions);
    let steps = HashMap::new();

    let fresh = notices.observe(&infos, &steps);
    assert_eq!(fresh.len(), 12, "every new edge is reported");
    assert_eq!(notices.pending().len(), MAX_DECISION_NOTICES);
    assert_eq!(
        notices.take_next().map(|notice| notice.id),
        Some("s00".to_owned())
    );
    assert_eq!(notices.pending().len(), MAX_DECISION_NOTICES - 1);
}

#[test]
fn notice_text_names_the_panel_and_stays_inside_the_top_bar() {
    let notice = harpe_tui::notices::DecisionNotice {
        id: "abcdefgh1234".to_owned(),
        label: "un agente con un nombre demasiado largo".to_owned(),
    };
    let text = notice_text(std::slice::from_ref(&notice));
    assert!(text.chars().count() <= 30, "texto acotado: {text}");
    assert!(text.contains('!'));
    assert!(text.contains("abcdefgh"));
    assert!(text.contains('…'));

    let second = harpe_tui::notices::DecisionNotice {
        id: "z99".to_owned(),
        label: "otro".to_owned(),
    };
    let many = notice_text(&[notice, second]);
    assert!(many.chars().count() <= 30, "texto acotado: {many}");
    assert!(many.contains("+1"));
}

#[test]
fn focus_reaches_a_panel_in_another_tab_or_workspace() {
    let specs = vec![
        parse_tab_spec("ws1/a:s1,s2", 1).expect("tab a"),
        parse_tab_spec("ws1/b:s3", 2).expect("tab b"),
        parse_tab_spec("ws2/c:s4", 3).expect("tab c"),
    ];
    let mut tree = Workspaces::from_specs(specs).expect("tree");

    assert_eq!(tree.locate_session("s3"), Some((0, 1, 0)));
    assert_eq!(tree.locate_session("s4"), Some((1, 0, 0)));
    assert_eq!(tree.locate_session("s1"), Some((0, 0, 0)));
    assert_eq!(tree.locate_session("nadie"), None);

    assert_eq!(tree.focus_session("s4"), Some((1, 0, 0)));
    assert_eq!(tree.active, 1);
    assert_eq!(tree.tab().name, "c");
    assert_eq!(tree.tab().state.focused, 0);
    assert_eq!(tree.focus_session("nadie"), None);
}

#[test]
fn prefix_g_asks_for_the_next_notice_without_eating_a_plain_g() {
    let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    let g = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE);
    assert_eq!(prefix.handle(g), MuxAction::PassThrough);

    prefix.handle(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    assert_eq!(prefix.handle(g), MuxAction::FocusNotice);
    assert!(!prefix.is_armed());
}

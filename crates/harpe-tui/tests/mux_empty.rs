//! Why the mux may start with no panels: pure messages, no daemon involved.

use std::collections::HashMap;

use harpe_server::resources::ResourceUsage;
use harpe_server::session::SessionInfo;
use harpe_tui::mux_run::empty_tree_reason;
use harpe_tui::panel_trust::Tokens;

fn info(id: &str, alive: bool, delegated: bool) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        command: vec!["cmd.exe".to_owned(), "/c".to_owned(), "opencode".to_owned()],
        alive,
        cols: 120,
        rows: 40,
        state: "Working".to_owned(),
        needs_decision: false,
        lines: 1,
        bytes: 16,
        limit_lines: 10_000,
        pid: None,
        usage: ResourceUsage::default(),
        delegated,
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
fn dead_ids_name_the_short_ids_and_point_at_the_script() {
    let requested = vec!["aaa".to_owned(), "bbb".to_owned()];
    let reason = empty_tree_reason(&requested, &HashMap::new(), &Tokens::new(), false);
    assert!(
        reason.contains("ninguna de las sesiones pedidas está viva"),
        "{reason}"
    );
    assert!(reason.contains("aaa, bbb"), "{reason}");
    assert!(reason.contains("scripts\\new.ps1"), "{reason}");
    assert!(!reason.contains('\u{1b}'), "{reason}");
}

#[test]
fn a_delegated_session_without_a_token_explains_the_flag() {
    let requested = vec!["ddd".to_owned(), "muerto".to_owned()];
    let infos = snapshot(vec![info("ddd", true, true)]);
    let reason = empty_tree_reason(&requested, &infos, &Tokens::new(), false);
    assert!(reason.contains("--token ID=TOKEN"), "{reason}");
    assert!(reason.contains("1 omitidas"), "{reason}");
}

#[test]
fn a_restored_layout_says_so() {
    let reason = empty_tree_reason(&[], &HashMap::new(), &Tokens::new(), true);
    assert!(
        reason.contains("el layout guardado no tiene sesiones vivas"),
        "{reason}"
    );
}

#[test]
fn many_dead_ids_are_bounded_to_three_and_160_characters() {
    let requested: Vec<String> = ["aaaa1111", "bbbb2222", "cccc3333", "dddd4444", "eeee5555"]
        .iter()
        .map(|id| (*id).to_owned())
        .collect();
    let reason = empty_tree_reason(&requested, &HashMap::new(), &Tokens::new(), false);
    assert!(
        reason.contains("aaaa1111, bbbb2222, cccc3333, …"),
        "{reason}"
    );
    assert!(!reason.contains("dddd4444"), "{reason}");
    assert!(reason.chars().count() <= 160, "{reason}");
}

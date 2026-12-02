//! Contracts for the pure fan-out helpers: slots, tab name, summary,
//! human-parent gate, partial failure and preflight. No daemon or git here.

use std::path::PathBuf;

use harpe_delegate::{Plan, Reason};
use harpe_tui::fanout::{
    fan_allowed, fan_partial, fan_preflight, fan_summary, fan_tab_name, slots, MAX_TAB_CHARS,
};

fn plan(candidate: &str, safe: bool) -> Plan {
    Plan {
        schema: "harpe-delegate/v1".to_owned(),
        task: None,
        task_file: None,
        reason: Reason::Explorar,
        motive: "motivo".to_owned(),
        worktree: PathBuf::from("C:/repo-harpe-x"),
        inside_repo: false,
        exists: !safe,
        depth: 0,
        next_depth: 1,
        panels: 0,
        next_panels: 1,
        max_depth: 2,
        max_panels: 3,
        candidate: candidate.to_owned(),
        files: 2,
        bytes: 100,
        prompt: "HANDOFF".to_owned(),
        requires_approval: true,
        safe,
        warnings: Vec::new(),
    }
}

#[test]
fn slots_skip_holes_but_require_the_first_command() {
    assert_eq!(slots(&["opencode", "", ""]).unwrap(), ["opencode"]);
    assert_eq!(
        slots(&["opencode", "claude", ""]).unwrap(),
        ["opencode", "claude"]
    );
    assert_eq!(
        slots(&[" opencode ", "", "claude"]).unwrap(),
        ["opencode", "claude"]
    );
    assert!(slots(&["", "", ""]).is_err());
    assert!(slots(&["", "claude", ""]).is_err());
    assert!(slots(&["a", "b", "c", "d"]).is_err());
}

#[test]
fn fan_tab_names_are_unique_and_bounded() {
    assert_eq!(fan_tab_name("abcdef0123456789", &[]), "fan-abcdef01");
    let taken = vec!["fan-abcdef01".to_owned()];
    assert_eq!(fan_tab_name("abcdef0123456789", &taken), "fan-abcdef01-2");
    let taken = vec!["fan-abcdef01".to_owned(), "fan-abcdef01-2".to_owned()];
    let next = fan_tab_name("abcdef0123456789", &taken);
    assert_eq!(next, "fan-abcdef01-3");
    assert!(next.chars().count() <= MAX_TAB_CHARS);
}

#[test]
fn the_summary_shows_size_hash_totals_and_each_command() {
    let plans = [plan(&"a".repeat(64), true), plan(&"a".repeat(64), true)];
    let text = fan_summary(&plans, &["opencode".to_owned(), "claude".to_owned()]);
    assert!(text.contains("2 worktrees"), "{text}");
    assert!(text.contains("aaaaaaaa"), "{text}");
    assert!(text.contains("4 archivos"), "{text}");
    assert!(text.contains("200"), "{text}");
    assert!(text.contains("comando 1: opencode"), "{text}");
    assert!(text.contains("comando 2: claude"), "{text}");
    assert!(!text.contains("C:/"), "{text}");
    assert!(text.chars().count() <= 160, "{text}");
}

#[test]
fn only_a_human_parent_may_start_a_fan() {
    assert!(fan_allowed(false).is_ok());
    assert_eq!(
        fan_allowed(true).unwrap_err().to_string(),
        "el fan-out sale de un panel humano"
    );
}

#[test]
fn partial_failure_names_the_failed_sibling() {
    assert_eq!(
        fan_partial(1, 3, "destino existente"),
        "fan: 1 de 3 worktrees; fan2 falló: destino existente"
    );
}

#[test]
fn preflight_rejects_unsafe_or_mixed_candidates_before_any_apply() {
    let safe = vec![plan(&"a".repeat(64), true), plan(&"a".repeat(64), true)];
    assert_eq!(fan_preflight(&safe).unwrap(), "a".repeat(64));

    let mixed = vec![plan(&"a".repeat(64), true), plan(&"b".repeat(64), true)];
    assert!(fan_preflight(&mixed).is_err());

    let unsafe_plan = vec![plan(&"a".repeat(64), false)];
    assert!(fan_preflight(&unsafe_plan).is_err());

    assert!(fan_preflight(&[]).is_err());
}

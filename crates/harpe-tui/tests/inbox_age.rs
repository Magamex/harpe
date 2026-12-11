//! Inbox ages: state changes, disappearing ids and width-bounded rows.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use harpe_server::resources::ResourceUsage;
use harpe_server::session::SessionInfo;
use harpe_tui::activity::{format_age, Activity};
use harpe_tui::inbox;
use harpe_tui::workspaces::{parse_tab_spec, Workspaces};

fn info(id: &str, state: &str, decision: bool, bytes: usize) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        command: vec!["opencode".to_owned()],
        alive: true,
        cols: 80,
        rows: 24,
        state: state.to_owned(),
        needs_decision: decision,
        lines: 1,
        bytes,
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

fn tree() -> Workspaces {
    Workspaces::from_specs(vec![parse_tab_spec("ws/fan-1:aaa,bbb", 1).unwrap()]).unwrap()
}

#[test]
fn a_state_change_between_polls_resets_condition_and_keeps_output_age() {
    let start = Instant::now();
    let mut activity = Activity::default();
    let mut infos = HashMap::from([
        ("aaa".to_owned(), info("aaa", "Working", true, 10)),
        ("bbb".to_owned(), info("bbb", "Working", false, 10)),
    ]);
    activity.observe(&infos, start);
    let later = start + Duration::from_secs(10);
    infos.insert("bbb".to_owned(), info("bbb", "Error", false, 10));
    activity.observe(&infos, later);
    let rows = inbox::collect(
        &tree(),
        &infos,
        &HashMap::new(),
        &HashMap::new(),
        &activity,
        later,
    );
    let bbb = rows.iter().find(|row| row.id == "bbb").unwrap();
    assert_eq!(bbb.age, Some(Duration::ZERO));
    assert_eq!(bbb.output_age, Some(Duration::from_secs(10)));
    let aaa = rows.iter().find(|row| row.id == "aaa").unwrap();
    assert_eq!(aaa.age, Some(Duration::from_secs(10)));
}

#[test]
fn an_id_that_disappears_is_pruned_without_hanging() {
    let start = Instant::now();
    let mut activity = Activity::default();
    activity.observe(
        &HashMap::from([
            ("aaa".to_owned(), info("aaa", "Working", false, 10)),
            ("bbb".to_owned(), info("bbb", "Error", false, 10)),
        ]),
        start,
    );
    let remaining = HashMap::from([("aaa".to_owned(), info("aaa", "Working", false, 10))]);
    activity.observe(&remaining, start + Duration::from_secs(1));
    assert!(activity.condition_age("bbb", start).is_none());
    let rows = inbox::collect(
        &tree(),
        &remaining,
        &HashMap::new(),
        &HashMap::new(),
        &activity,
        start + Duration::from_secs(1),
    );
    assert!(rows.iter().all(|row| row.id != "bbb"));
}

#[test]
fn rows_fit_sixty_two_eighty_and_one_hundred_eighteen_columns_with_age_visible() {
    let start = Instant::now();
    let mut activity = Activity::default();
    let infos = HashMap::from([("aaa".to_owned(), info("aaa", "Working", true, 10))]);
    activity.observe(&infos, start);
    let rows = inbox::collect(
        &tree(),
        &infos,
        &HashMap::new(),
        &HashMap::new(),
        &activity,
        start + Duration::from_secs(9),
    );
    let row = &rows[0];
    for width in [62u16, 80, 118] {
        let text = inbox::row_text(row, width);
        assert_eq!(text.chars().count(), usize::from(width), "{width}: {text}");
        assert!(text.ends_with(&format_age(Duration::from_secs(9))));
    }
}

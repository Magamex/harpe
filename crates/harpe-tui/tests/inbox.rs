//! Inbox contracts over synthetic workspace trees: hidden tabs are included,
//! only pending panels enter, the view is capped and the empty state does not
//! depend on the active tab.

use std::collections::HashMap;
use std::time::Instant;

use harpe_server::resources::ResourceUsage;
use harpe_server::session::SessionInfo;
use harpe_tui::activity::Activity;
use harpe_tui::inbox::{self, Reason};
use harpe_tui::queue::Queue;
use harpe_tui::workspaces::{parse_tab_spec, Workspaces};

fn info(id: &str, state: &str, delegated: bool, needs_decision: bool) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        command: vec!["opencode".to_owned()],
        alive: true,
        cols: 80,
        rows: 24,
        state: state.to_owned(),
        needs_decision,
        lines: 1,
        bytes: 16,
        limit_lines: 10_000,
        pid: None,
        usage: ResourceUsage::default(),
        delegated,
        worktree: delegated.then(|| std::path::PathBuf::from("C:/repo-fan1")),
        repo: delegated.then(|| std::path::PathBuf::from("C:/repo")),
        cwd: None,
        title: None,
        declared: None,
    }
}

fn collect_rows(
    tree: &Workspaces,
    infos: &HashMap<String, SessionInfo>,
    steps: &HashMap<String, harpe_workflow::NextStep>,
    queues: &HashMap<String, Queue>,
) -> Vec<inbox::InboxRow> {
    inbox::collect(
        tree,
        infos,
        steps,
        queues,
        &Activity::default(),
        Instant::now(),
    )
}

fn tree(specs: &[&str]) -> Workspaces {
    Workspaces::from_specs(
        specs
            .iter()
            .enumerate()
            .map(|(index, spec)| parse_tab_spec(spec, index + 1).unwrap())
            .collect(),
    )
    .unwrap()
}

fn queued(queues: &mut HashMap<String, Queue>, id: &str, count: usize) {
    let queue = queues.entry(id.to_owned()).or_default();
    for index in 0..count {
        queue.enqueue(&format!("m{index}")).unwrap();
    }
}

/// AC-9: a declared `blocked` is its own reason, not a permission, and sorts
/// right after `permiso`.
#[test]
fn blocked_is_its_own_reason_and_ranks_after_permission() {
    let tree = tree(&["ws1/t1:aaa,bbb,ccc"]);
    let mut infos = HashMap::new();
    infos.insert("aaa".to_owned(), info("aaa", "Blocked", false, true));
    infos.insert(
        "bbb".to_owned(),
        info("bbb", "WaitingPermission", false, true),
    );
    infos.insert("ccc".to_owned(), info("ccc", "Error", false, false));
    let rows = collect_rows(&tree, &infos, &HashMap::new(), &HashMap::new());
    let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, vec!["bbb", "aaa", "ccc"], "{rows:?}");
    let blocked = rows.iter().find(|row| row.id == "aaa").expect("bloqueo");
    assert_eq!(blocked.reasons, vec![Reason::Blocked]);
    assert_eq!(blocked.summary(), "bloqueo");
    assert_eq!(
        rows.iter()
            .find(|row| row.id == "bbb")
            .map(|row| row.summary()),
        Some("permiso".to_owned())
    );
}

/// A declared block does not hide a file-derived decision: both reasons show,
/// and the row keeps the permission rank.
#[test]
fn blocked_keeps_the_workflow_decision_reason() {
    let tree = tree(&["ws1/t1:aaa"]);
    let mut infos = HashMap::new();
    infos.insert("aaa".to_owned(), info("aaa", "Blocked", false, true));
    let mut steps = HashMap::new();
    steps.insert(
        "aaa".to_owned(),
        harpe_workflow::NextStep {
            schema: "harpe-workflow-next/v1".to_owned(),
            state: harpe_workflow::WorkflowState::NeedsDecision,
            rule: "decision-pending",
            kind: harpe_workflow::NextKind::Decide,
            label: "decidir".to_owned(),
            command: "harpe agents".to_owned(),
            prompt: String::new(),
            automatic: false,
            human_decision: true,
        },
    );
    let rows = collect_rows(&tree, &infos, &steps, &HashMap::new());
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].reasons, vec![Reason::Permission, Reason::Blocked]);
    assert_eq!(rows[0].summary(), "permiso · bloqueo");
}

#[test]
fn three_tabs_and_four_panels_keep_only_pending_rows_with_their_places() {
    let tree = tree(&[
        "ws1/fan-1a2b3c4d:aaa,bbb",
        "ws1/fan-5e6f7a8b:ccc",
        "ws2/fan-9c0d1e2f:ddd,eee",
    ]);
    let infos = HashMap::from([
        (
            "aaa".to_owned(),
            info("aaa", "WaitingPermission", false, true),
        ),
        ("bbb".to_owned(), info("bbb", "Working", false, false)),
        ("ccc".to_owned(), info("ccc", "Working", false, false)),
        ("ddd".to_owned(), info("ddd", "Error", false, false)),
        ("eee".to_owned(), info("eee", "Working", false, false)),
    ]);
    let mut queues = HashMap::new();
    queued(&mut queues, "ccc", 2);
    let rows = collect_rows(&tree, &infos, &HashMap::new(), &queues);
    let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, vec!["aaa", "ddd", "ccc"]);
    let places: HashMap<&str, &str> = rows
        .iter()
        .map(|row| (row.id.as_str(), row.place.as_str()))
        .collect();
    assert_eq!(places["aaa"], "ws1/fan-1a2b3c4d");
    assert_eq!(places["ddd"], "ws2/fan-9c0d1e2f");
    assert_eq!(places["ccc"], "ws1/fan-5e6f7a8b");
    let aaa = rows.iter().find(|row| row.id == "aaa").unwrap();
    assert!(aaa
        .line()
        .starts_with("permiso · opencode aaa · ws1/fan-1a2b3c4d"));
}

#[test]
fn twenty_rows_are_visible_as_twelve_plus_eight() {
    let ids: Vec<String> = (0..20).map(|index| format!("p{index:02}")).collect();
    let tree = tree(&[&format!("ws/fan-1:{}", ids.join(","))]);
    let infos: HashMap<String, SessionInfo> = ids
        .iter()
        .map(|id| ((*id).clone(), info(id, "Error", false, false)))
        .collect();
    let rows = collect_rows(&tree, &infos, &HashMap::new(), &HashMap::new());
    assert_eq!(rows.len(), 20);
    let (shown, extra) = inbox::visible(&rows);
    assert_eq!(shown.len(), inbox::MAX_ROWS);
    assert_eq!(shown.len(), 12);
    assert_eq!(extra, 8);
    assert_eq!(inbox::footer(extra), "+8 más");
}

#[test]
fn locate_session_finds_a_panel_and_an_invented_id_has_no_row() {
    let tree = tree(&["ws/fan-1:aaa,bbb"]);
    let infos = HashMap::from([
        ("aaa".to_owned(), info("aaa", "Working", false, false)),
        ("bbb".to_owned(), info("bbb", "Working", false, false)),
        (
            "inventado".to_owned(),
            info("inventado", "Error", false, false),
        ),
    ]);
    let rows = collect_rows(&tree, &infos, &HashMap::new(), &HashMap::new());
    assert!(rows.is_empty());
    assert_eq!(tree.locate_session("aaa"), Some((0, 0, 0)));
    assert_eq!(tree.locate_session("bbb"), Some((0, 0, 1)));
    assert_eq!(tree.locate_session("inventado"), None);
    assert!(rows.iter().all(|row| row.id != "inventado"));
}

#[test]
fn queued_working_waits_and_queued_done_is_ready() {
    let tree = tree(&["ws/fan-1:aaa,bbb"]);
    let infos = HashMap::from([
        ("aaa".to_owned(), info("aaa", "Working", false, false)),
        ("bbb".to_owned(), info("bbb", "Done", false, false)),
    ]);
    let mut queues = HashMap::new();
    queued(&mut queues, "aaa", 1);
    queued(&mut queues, "bbb", 2);
    let rows = collect_rows(&tree, &infos, &HashMap::new(), &queues);
    let aaa = rows.iter().find(|row| row.id == "aaa").unwrap();
    assert_eq!(
        aaa.reasons,
        vec![Reason::Queued {
            count: 1,
            waiting: true
        }]
    );
    assert_eq!(aaa.summary(), "1 en cola (espera)");
    let bbb = rows.iter().find(|row| row.id == "bbb").unwrap();
    assert_eq!(
        bbb.reasons,
        vec![Reason::Queued {
            count: 2,
            waiting: false
        }]
    );
    assert_eq!(bbb.summary(), "2 en cola");
}

#[test]
fn an_empty_tree_has_no_rows_on_any_active_tab() {
    let mut tree = tree(&["ws/fan-1:aaa", "ws/fan-2:bbb"]);
    tree.select_tab(1);
    let infos = HashMap::from([
        ("aaa".to_owned(), info("aaa", "Working", false, false)),
        ("bbb".to_owned(), info("bbb", "Done", false, false)),
    ]);
    let rows = collect_rows(&tree, &infos, &HashMap::new(), &HashMap::new());
    assert!(rows.is_empty());
    assert_eq!(inbox::EMPTY_TEXT, "nada pendiente");
}

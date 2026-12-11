//! Planner/state contracts for the fan broadcast. The mux would enqueue the
//! same `Broadcast::Queued` ids; these tests exercise that state transition
//! without a terminal (the daemon harness does not expose the fan tree).

use std::collections::HashMap;

use harpe_server::resources::ResourceUsage;
use harpe_server::session::SessionInfo;
use harpe_tui::broadcast::{plan, Broadcast};
use harpe_tui::fan;
use harpe_tui::queue::{decide, Drain, Queue};
use harpe_tui::workspaces::{parse_tab_spec, Workspaces};

fn info(id: &str, command: &str, alive: bool) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        command: vec![command.to_owned()],
        alive,
        cols: 80,
        rows: 24,
        state: "Working".to_owned(),
        needs_decision: false,
        lines: 1,
        bytes: 16,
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

fn tree(ids: &str) -> Workspaces {
    Workspaces::from_specs(vec![parse_tab_spec(ids, 1).unwrap()]).unwrap()
}

fn targets(ids: &[&str]) -> (Workspaces, Vec<fan::FanTarget>) {
    let tree = tree(&ids.join(","));
    let infos: HashMap<String, SessionInfo> = ids
        .iter()
        .map(|id| ((*id).to_owned(), info(id, "opencode", true)))
        .collect();
    let tokens = HashMap::new();
    let paste: HashMap<String, bool> = ids.iter().map(|id| ((*id).to_owned(), true)).collect();
    let targets = fan::targets(&tree, &infos, &tokens, &paste);
    (tree, targets)
}

#[test]
fn two_panels_receive_the_same_text_once() {
    let (_tree, targets) = targets(&["aaa", "bbb"]);
    let mut queues = HashMap::new();
    let Broadcast::Queued { text, ids } = plan(&targets, &queues, "mismo mensaje") else {
        panic!("expected queued");
    };
    for id in &ids {
        queues
            .entry(id.clone())
            .or_insert_with(Queue::default)
            .enqueue(&text)
            .unwrap();
    }
    for id in &ids {
        let queue = queues.get_mut(id).unwrap();
        assert_eq!(decide(queue, "Working", "Working", true), Drain::None);
        assert_eq!(
            decide(queue, "Done", "Working", true),
            Drain::Send("mismo mensaje".to_owned())
        );
        assert_eq!(decide(queue, "Done", "Done", true), Drain::None);
        assert!(queue.is_empty());
    }
}

#[test]
fn a_closed_panel_rejects_and_leaves_the_other_queue_alone() {
    let tree = tree("aaa,bbb");
    let infos = HashMap::from([
        ("aaa".to_owned(), info("aaa", "opencode", true)),
        ("bbb".to_owned(), info("bbb", "opencode", false)),
    ]);
    let targets = fan::targets(&tree, &infos, &HashMap::new(), &HashMap::new());
    let mut queues = HashMap::from([("aaa".to_owned(), Queue::default())]);
    assert!(matches!(
        plan(&targets, &queues, "hola"),
        Broadcast::Rejected(_)
    ));
    assert!(queues["aaa"].is_empty());
    queues.entry("bbb".to_owned()).or_default();
}

#[test]
fn a_full_queue_rejects_the_whole_batch_and_keeps_five() {
    let (_tree, targets) = targets(&["aaa", "bbb"]);
    let mut full = Queue::default();
    for index in 0..5 {
        full.enqueue(&format!("m{index}")).unwrap();
    }
    let queues = HashMap::from([
        ("bbb".to_owned(), full),
        ("aaa".to_owned(), Queue::default()),
    ]);
    assert!(matches!(
        plan(&targets, &queues, "hola"),
        Broadcast::Rejected(_)
    ));
    assert_eq!(queues["bbb"].len(), 5);
    assert!(queues["aaa"].is_empty());
}

#[test]
fn invalid_text_does_not_touch_any_queue() {
    let (_tree, targets) = targets(&["aaa", "bbb"]);
    let queues = HashMap::from([
        ("aaa".to_owned(), Queue::default()),
        ("bbb".to_owned(), Queue::default()),
    ]);
    for text in ["", "linea\rrota", "\u{1b}", &"x".repeat(2_001)] {
        assert!(matches!(
            plan(&targets, &queues, text),
            Broadcast::Rejected(_)
        ));
    }
    assert!(queues.values().all(Queue::is_empty));
}

#[test]
fn broadcasting_does_not_change_the_tree_focus_tab_or_order() {
    let mut tree = Workspaces::from_specs(vec![
        parse_tab_spec("fan-abc/aaa,bbb", 1).unwrap(),
        parse_tab_spec("fan-abc/ccc,ddd", 2).unwrap(),
    ])
    .unwrap();
    tree.select_tab(1);
    tree.tab_mut().state.focused = 1;
    let before_active = tree.active;
    let before_tab = tree.tab().name.clone();
    let before_focus = tree.tab().state.focused;
    let before_ids = tree.active_ids();

    let infos: HashMap<String, SessionInfo> = ["ccc", "ddd"]
        .iter()
        .map(|id| ((*id).to_owned(), info(id, "opencode", true)))
        .collect();
    let targets = fan::targets(&tree, &infos, &HashMap::new(), &HashMap::new());
    let mut queues = HashMap::new();
    let Broadcast::Queued { text, ids } = plan(&targets, &queues, "hola") else {
        panic!("expected queued");
    };
    for id in ids {
        queues.entry(id).or_default().enqueue(&text).unwrap();
    }
    assert_eq!(tree.active, before_active);
    assert_eq!(tree.tab().name, before_tab);
    assert_eq!(tree.tab().state.focused, before_focus);
    assert_eq!(tree.active_ids(), before_ids);
    assert_eq!(queues.len(), 2);
}

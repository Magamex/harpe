use super::*;
use harpe_server::resources::ResourceUsage;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harpe-serve-state-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("temp");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn session(id: &str, state: &str, alive: bool) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        command: vec!["C:/tools/opencode".to_owned(), "--flag".to_owned()],
        alive,
        cols: 120,
        rows: 40,
        state: state.to_owned(),
        needs_decision: state == "WaitingPermission",
        lines: 3,
        bytes: 30,
        limit_lines: 10_000,
        pid: Some(1),
        usage: ResourceUsage {
            memory_bytes: 10,
            cpu_percent: 1.5,
            children: 0,
        },
        delegated: false,
        worktree: None,
        repo: None,
        cwd: None,
        title: None,
        declared: None,
    }
}

fn build(dir: &TempDir, sessions: &[SessionInfo], error: Option<String>) -> State {
    super::build_with(
        &dir.path,
        &dir.path,
        sessions,
        error,
        &mut Caches::default(),
        Instant::now(),
        Deadline::from(Instant::now() + Duration::from_secs(60)),
    )
}

#[test]
fn state_has_the_declared_shape_without_paths_or_commands() {
    let dir = TempDir::new("shape");
    let state = build(&dir, &[session("3f9a1c02-aaaa", "Working", true)], None);
    assert_eq!(state.schema, SCHEMA);
    assert!(!state.binary.is_empty());
    assert!(state.daemon.ok);
    assert_eq!(state.pending, 0);
    assert_eq!(state.loose.len(), 1);
    let view = &state.loose[0];
    assert_eq!(view.id8, "3f9a1c02");
    assert_eq!(view.label, "opencode");
    assert_eq!(view.resources.memory_bytes, 10);
    assert!(view.flow.is_some());
    assert!(view.diff.is_some(), "a non-repo is still a bounded summary");
    assert!(view.routing.is_some());

    let json = serde_json::to_string(&state).expect("json");
    for forbidden in [
        "worktree",
        "\"repo\"",
        "\"command\"",
        "C:/tools",
        "snapshot",
        "endpoint",
    ] {
        assert!(!json.contains(forbidden), "{forbidden}: {json}");
    }
}

#[test]
fn a_missing_daemon_is_data_not_an_error() {
    let dir = TempDir::new("daemon");
    let state = build(&dir, &[], Some("cannot reach daemon at pipe".to_owned()));
    assert!(!state.daemon.ok);
    assert_eq!(
        state.daemon.error.as_deref(),
        Some("cannot reach daemon at pipe")
    );
    assert!(state.loose.is_empty());
    assert_eq!(state.schema, SCHEMA);
}

#[test]
fn a_saved_layout_groups_live_sessions_and_leaves_others_loose() {
    let dir = TempDir::new("layout");
    fs::write(
        dir.path.join("mux-layout.json"),
        r#"{
            "schema": "harpe-mux-layout/v1",
            "active": 0,
            "workspaces": [{
                "name": "proyecto",
                "active": 0,
                "tabs": [{ "name": "uno", "ids": ["live-one", "dead"], "focused": 0, "layout": "tiled" }]
            }]
        }"#,
    )
    .expect("layout");
    let state = build(
        &dir,
        &[
            session("live-one", "Working", true),
            session("dead", "Closed", false),
            session("loose-one", "Done", true),
        ],
        None,
    );
    assert_eq!(state.workspaces.len(), 1);
    assert_eq!(state.workspaces[0].name, "proyecto");
    assert_eq!(state.workspaces[0].tabs[0].sessions[0].id, "live-one");
    let loose: Vec<&str> = state.loose.iter().map(|row| row.id.as_str()).collect();
    assert!(loose.contains(&"dead"), "{loose:?}");
    assert!(loose.contains(&"loose-one"), "{loose:?}");
    // `cerrado` is only for delegated panels; a human closed session stays out.
    assert!(
        !state.inbox.iter().any(|item| item.id == "dead"),
        "{:?}",
        state.inbox
    );
}

#[test]
fn without_a_layout_everything_is_loose() {
    let dir = TempDir::new("nole");
    let state = build(
        &dir,
        &[session("a", "Working", true), session("b", "Working", true)],
        None,
    );
    assert!(state.workspaces.is_empty());
    assert_eq!(state.loose.len(), 2);
}

#[test]
fn fifty_sessions_fit_and_more_are_marked_truncated() {
    let dir = TempDir::new("limit");
    let sessions: Vec<SessionInfo> = (0..51)
        .map(|index| session(&format!("s{index:02}"), "Working", true))
        .collect();
    let state = build(&dir, &sessions, None);
    assert!(state.truncated);
    assert_eq!(state.loose.len(), 50);
    assert!(serde_json::to_vec(&state).expect("json").len() < MAX_BYTES);
}

#[test]
fn the_inbox_has_only_permiso_error_and_closed_delegates() {
    let dir = TempDir::new("inbox");
    let mut delegated = session("del", "Closed", false);
    delegated.delegated = true;
    let state = build(
        &dir,
        &[
            session("a", "WaitingPermission", true),
            session("b", "Error", true),
            delegated,
            session("c", "Closed", false),
        ],
        None,
    );
    let reasons: Vec<(&str, Vec<&str>)> = state
        .inbox
        .iter()
        .map(|item| {
            (
                item.id.as_str(),
                item.reasons.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert!(reasons.contains(&("a", vec!["permiso"])), "{reasons:?}");
    assert!(reasons.contains(&("b", vec!["error"])), "{reasons:?}");
    assert!(reasons.contains(&("del", vec!["cerrado"])), "{reasons:?}");
    assert!(!reasons.iter().any(|(id, _)| *id == "c"), "{reasons:?}");
    assert_eq!(state.pending, 3);
    let text = serde_json::to_string(&state).expect("json");
    assert!(!text.contains("cola"), "{text}");
}

#[test]
fn a_past_deadline_omits_diff_and_routing_as_partial() {
    let dir = TempDir::new("deadline");
    let start = Instant::now()
        .checked_sub(Duration::from_millis(800))
        .expect("past instant");
    let state = super::build_with(
        &dir.path,
        &dir.path,
        &[session("a", "Working", true)],
        None,
        &mut Caches::default(),
        Instant::now(),
        Deadline::from(start),
    );
    assert!(state.partial);
    assert_eq!(state.partial_reason.as_deref(), Some("tiempo"));
    assert!(state.loose[0].diff.is_none());
    assert!(state.loose[0].routing.is_none());
}

#[test]
fn an_unborn_or_non_repo_still_has_a_bounded_diff() {
    let dir = TempDir::new("diff");
    let state = build(&dir, &[session("a", "Working", true)], None);
    let diff = state.loose[0].diff.as_ref().expect("diff");
    assert!(!diff.available);
    assert!(diff.error.is_some());
    assert_eq!(diff.files, 0);
}

fn git(dir: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn flow(rule: &str, ack: bool) -> Flow {
    Flow {
        state: "working".to_owned(),
        rule: rule.to_owned(),
        next: "entregar".to_owned(),
        ack,
        ack_required: true,
        candidate: Some("a".repeat(64)),
        frozen: false,
    }
}

fn view(id: &str, state_name: &str, flow: Option<Flow>) -> Session {
    Session {
        id: id.to_owned(),
        id8: id.chars().take(8).collect(),
        label: id.to_owned(),
        title: None,
        alive: true,
        project: None,
        state: state_name.to_owned(),
        needs_decision: state_name == "WaitingPermission",
        declared: None,
        delegated: false,
        resources: Resources {
            memory_bytes: 0,
            cpu_percent: 0.0,
            children: 0,
        },
        flow,
        diff: None,
        routing: None,
    }
}

#[test]
fn reasons_add_acuse_once_without_duplicating_permiso() {
    let ack = view("a", "Working", Some(flow("ack-required", false)));
    assert_eq!(reasons_for(&ack), vec!["acuse".to_owned()]);

    let both = view("b", "WaitingPermission", Some(flow("ack-required", true)));
    assert_eq!(
        reasons_for(&both),
        vec!["permiso".to_owned(), "acuse".to_owned()],
        "una sesión sigue siendo una fila con dos motivos"
    );

    let working = view("c", "Working", Some(flow("working", false)));
    assert!(reasons_for(&working).is_empty());
}

fn item(id: &str, reason: &str, age: Option<u64>) -> InboxItem {
    InboxItem {
        id: id.to_owned(),
        id8: id.chars().take(8).collect(),
        label: id.to_owned(),
        reasons: vec![reason.to_owned()],
        workspace: None,
        tab: None,
        age_ms: age,
    }
}

#[test]
fn inbox_sorts_by_reason_then_oldest_then_id() {
    let mut inbox = vec![
        item("cleanup", "cerrado", Some(9_000)),
        item("ack", "acuse", Some(1_000)),
        item("permiso-new", "permiso", Some(500)),
        item("error", "error", Some(2_000)),
        item("permiso-old", "permiso", Some(5_000)),
        item("permiso-same", "permiso", Some(500)),
    ];
    sort_inbox(&mut inbox);
    let ids: Vec<&str> = inbox.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "permiso-old",
            "permiso-new",
            "permiso-same",
            "error",
            "ack",
            "cleanup"
        ],
        "prioridad y después la más vieja; el id desempata"
    );
}

#[test]
fn ages_include_the_rule_and_the_ack() {
    let now = Instant::now();
    let mut ages = Ages::default();
    let mut session = view("a", "Working", Some(flow("working", false)));
    assert_eq!(ages.observe(&[&session], now).get("a"), Some(&None));
    assert_eq!(
        ages.observe(&[&session], now + Duration::from_secs(2))
            .get("a"),
        Some(&Some(2_000))
    );
    // The same condition keeps the clock.
    assert_eq!(
        ages.observe(&[&session], now + Duration::from_secs(3))
            .get("a"),
        Some(&Some(3_000))
    );
    // A new rule resets it: the acuse must not inherit the old age.
    session.flow = Some(flow("ack-required", false));
    assert_eq!(
        ages.observe(&[&session], now + Duration::from_secs(4))
            .get("a"),
        Some(&None)
    );
    // The ack flips the key too.
    session.flow = Some(flow("ack-required", true));
    assert_eq!(
        ages.observe(&[&session], now + Duration::from_secs(5))
            .get("a"),
        Some(&None)
    );
}

#[test]
fn the_flow_carries_the_candidate_only_when_the_review_is_on() {
    let with = flow("ack-required", false);
    let value = serde_json::to_value(&with).expect("json");
    assert_eq!(value["candidate"].as_str().map(str::len), Some(64));

    let dir = TempDir::new("candidate");
    fs::write(
        dir.path.join("profile.json"),
        r#"{"schema":"harpe-profile/v1","project":"minimal","panels":{}}"#,
    )
    .expect("profile");
    let state = build(&dir, &[session("a", "Working", true)], None);
    let flow = state.loose[0].flow.as_ref().expect("flow");
    assert!(flow.candidate.is_none(), "review off -> no candidate");
}

#[test]
fn the_flow_knows_whether_the_candidate_is_frozen() {
    let dir = TempDir::new("frozen");
    fs::write(dir.path.join(".gitignore"), "reviews/\n").expect("gitignore");
    fs::write(dir.path.join("a.txt"), "uno\n").expect("seed");
    git(&dir.path, &["init", "-q"]);
    git(&dir.path, &["add", "-A"]);
    git(
        &dir.path,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@e",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "seed",
        ],
    );
    fs::write(dir.path.join("a.txt"), "uno\ndos\n").expect("change");

    let state = build(&dir, &[session("a", "Working", true)], None);
    let flow = state.loose[0].flow.as_ref().expect("flow");
    let candidate = flow.candidate.clone().expect("candidate");
    assert!(!flow.frozen, "sin congelado la fila ofrece congelar");

    let freeze = serde_json::json!({
        "schema": "harpe-review-freeze/v1",
        "candidate": candidate,
        "level": "medio",
        "lenses": [],
        "checks": [],
        "files": 1,
        "paths": ["a.txt"],
        "date": "2026-12-08",
    });
    fs::create_dir_all(dir.path.join("reviews")).expect("reviews");
    fs::write(
        dir.path.join("reviews").join(format!("{candidate}.json")),
        freeze.to_string(),
    )
    .expect("freeze");

    let state = build(&dir, &[session("a", "Working", true)], None);
    let flow = state.loose[0].flow.as_ref().expect("flow");
    assert_eq!(flow.candidate.as_deref(), Some(candidate.as_str()));
    assert!(flow.frozen, "con congelado la fila ofrece acusar");

    fs::remove_file(dir.path.join("reviews").join(format!("{candidate}.json"))).expect("remove");
    fs::write(
        dir.path.join("profile.json"),
        r#"{"schema":"harpe-profile/v1","project":"minimo","panels":{}}"#,
    )
    .expect("profile");
    let state = build(&dir, &[session("a", "Working", true)], None);
    let flow = state.loose[0].flow.as_ref().expect("flow");
    assert!(flow.candidate.is_none(), "{flow:?}");
    assert!(!flow.frozen, "revisión off nunca está congelada");
    assert!(!flow.frozen, "revisión off nunca está congelada");
}

#[test]
fn the_attribution_knows_the_map_and_the_delegated_repo() {
    let root = TempDir::new("attrib");
    let other = TempDir::new("attrib-other");
    let declared = crate::serve::projects::Project {
        id: "aaaa".to_owned(),
        name: "A".to_owned(),
        root: root.path.clone(),
        sources: vec!["project".to_owned()],
    };
    let attribution = Attribution::new(
        HashMap::from([("s1".to_owned(), "aaaa".to_owned())]),
        std::slice::from_ref(&declared),
    );

    // What the page created is known by the run's map, even with another repo.
    let mut created = session("s1", "Working", true);
    created.repo = Some(other.path.clone());
    assert_eq!(attribution.project_for(&created), Some("aaaa".to_owned()));

    // A delegated panel is known by its repository.
    let mut delegated = session("s2", "Working", true);
    delegated.repo = Some(root.path.clone());
    assert_eq!(attribution.project_for(&delegated), Some("aaaa".to_owned()));

    // Anything else is honestly unknown.
    let mut stranger = session("s3", "Working", true);
    stranger.repo = Some(other.path.clone());
    assert_eq!(attribution.project_for(&stranger), None);
    assert_eq!(
        attribution.project_for(&session("s4", "Working", true)),
        None
    );
}

#[test]
fn the_task_link_map_uses_only_what_routing_knows() {
    fn routed(id: &str, task: Option<&str>) -> Session {
        let mut session = view(id, "Working", None);
        session.routing = Some(crate::serve::routing::View {
            role: "worker".to_owned(),
            provider: None,
            level: None,
            size: None,
            task: task.map(str::to_owned),
            source: task.map(|_| "proyecto".to_owned()),
            same_model: false,
            note: None,
        });
        session
    }

    let views = vec![
        routed("delegada", Some("t1")),
        routed("humana", Some("t1")),
        routed("suelta", None),
    ];
    let links = crate::serve::tasks::link_map(&views);
    let linked = links.get("t1").expect("t1");
    assert_eq!(linked.len(), 2);
    assert_eq!(linked[0].label, "delegada delegada");
    assert_eq!(linked[1].id, "humana");
    assert!(links.len() == 1, "sin vínculo no hay entrada");

    let many: Vec<Session> = (0..6)
        .map(|index| routed(&format!("s{index}"), Some("t2")))
        .collect();
    let links = crate::serve::tasks::link_map(&many);
    assert_eq!(links["t2"].len(), crate::serve::tasks::MAX_LINKS);
}

#[test]
fn the_project_survives_a_restarted_serve_by_cwd() {
    let root = TempDir::new("attrib-cwd");
    let project = crate::serve::projects::Project {
        id: "bbbb".to_owned(),
        name: "B".to_owned(),
        root: root.path.clone(),
        sources: vec!["project".to_owned()],
    };
    // No created map: this is a second `serve` over the same daemon.
    let attribution = Attribution::new(HashMap::new(), std::slice::from_ref(&project));
    let mut info = session("s1", "Working", true);
    info.cwd = Some(root.path.clone());
    assert_eq!(attribution.project_for(&info), Some("bbbb".to_owned()));

    info.cwd = Some(root.path.join("no-existe"));
    assert_eq!(attribution.project_for(&info), None, "cwd inexistente");
    info.cwd = Some(std::path::PathBuf::from("."));
    assert_eq!(attribution.project_for(&info), None, "cwd relativo");
}

#[test]
fn nested_roots_pick_the_most_specific() {
    let base = TempDir::new("attrib-base");
    let repo = base.path.join("repo");
    let nested = repo.join("sub");
    let repo2 = base.path.join("repo2");
    std::fs::create_dir_all(&nested).expect("nested");
    std::fs::create_dir_all(&repo2).expect("repo2");
    let outside = TempDir::new("attrib-outside");
    let projects = vec![
        crate::serve::projects::Project {
            id: "repo".to_owned(),
            name: "repo".to_owned(),
            root: repo.clone(),
            sources: vec!["project".to_owned()],
        },
        crate::serve::projects::Project {
            id: "sub".to_owned(),
            name: "sub".to_owned(),
            root: nested.clone(),
            sources: vec!["project".to_owned()],
        },
        crate::serve::projects::Project {
            id: "repo2".to_owned(),
            name: "repo2".to_owned(),
            root: repo2.clone(),
            sources: vec!["project".to_owned()],
        },
    ];
    let attribution = Attribution::new(HashMap::new(), &projects);
    let mut info = session("s1", "Working", true);

    info.cwd = Some(nested.clone());
    assert_eq!(attribution.project_for(&info), Some("sub".to_owned()));
    info.cwd = Some(repo.clone());
    assert_eq!(attribution.project_for(&info), Some("repo".to_owned()));
    info.cwd = Some(repo2.clone());
    assert_eq!(
        attribution.project_for(&info),
        Some("repo2".to_owned()),
        "repo2 no cae en repo"
    );
    info.cwd = Some(outside.path.clone());
    assert_eq!(attribution.project_for(&info), None, "fuera de todo root");
    assert_eq!(
        attribution.project_for(&session("s2", "Working", true)),
        None,
        "sin cwd ni repo"
    );
}

#[test]
fn a_delegated_panel_falls_back_to_its_repo() {
    let root = TempDir::new("attrib-repo");
    let worktree = TempDir::new("attrib-wt");
    let project = crate::serve::projects::Project {
        id: "aaaa".to_owned(),
        name: "A".to_owned(),
        root: root.path.clone(),
        sources: vec!["project".to_owned()],
    };
    let attribution = Attribution::new(HashMap::new(), std::slice::from_ref(&project));
    let mut info = session("d1", "Working", true);
    info.cwd = Some(worktree.path.clone());
    info.repo = Some(root.path.clone());
    assert_eq!(attribution.project_for(&info), Some("aaaa".to_owned()));
}

#[test]
fn the_view_carries_a_clean_title() {
    assert_eq!(
        safe_title(Some("  shell \u{1b}[31m ·  repo  ")),
        Some("shell [31m · repo".to_owned())
    );
    assert_eq!(safe_title(Some("   ")), None);
    assert_eq!(safe_title(None), None);
    let long = "x".repeat(80);
    assert_eq!(
        safe_title(Some(&long)).map(|title| title.chars().count()),
        Some(48)
    );
}

#[test]
fn an_empty_daemon_leaves_the_inbox_empty() {
    let dir = TempDir::new("empty");
    let state = build(&dir, &[], Some("daemon no responde".to_owned()));
    assert!(!state.daemon.ok);
    assert!(state.inbox.is_empty());
    assert_eq!(state.pending, 0);
}

/// AC-8: the web inbox gives `blocked` its own reason, never `permiso`, and
/// sorts it after a permission prompt and before an error.
#[test]
fn inbox_blocked_reason_and_priority() {
    let dir = TempDir::new("inbox-blocked");
    let sessions = vec![
        session("err", "Error", true),
        session("perm", "WaitingPermission", true),
        session("blk", "Blocked", true),
    ];
    let state = build(&dir, &sessions, None);
    let ids: Vec<&str> = state.inbox.iter().map(|item| item.id.as_str()).collect();
    assert_eq!(ids, vec!["perm", "blk", "err"], "{ids:?}");
    let reasons: Vec<(&str, Vec<&str>)> = state
        .inbox
        .iter()
        .map(|item| {
            (
                item.id.as_str(),
                item.reasons.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert!(reasons.contains(&("blk", vec!["bloqueo"])), "{reasons:?}");
    assert!(reasons.contains(&("perm", vec!["permiso"])), "{reasons:?}");
}

/// AC-14: the declaration is untrusted text. A burst of the same report keeps
/// one row with one reason, and its message never carries controls.
#[test]
fn a_burst_of_declarations_keeps_one_clean_row() {
    use harpe_server::session::{DeclaredKind, DeclaredState};

    let dir = TempDir::new("inbox-declared");
    let mut block = session("blk", "Blocked", true);
    block.declared = Some(Declared {
        state: DeclaredState::Blocked,
        kind: Some(DeclaredKind::Permission),
        msg: Some("¿permiso?\u{7}".to_owned()),
        at: 0,
    });
    for _ in 0..4 {
        let state = build(&dir, std::slice::from_ref(&block), None);
        assert_eq!(state.inbox.len(), 1);
        assert_eq!(state.inbox[0].reasons, vec!["bloqueo".to_owned()]);
        let view = state
            .loose
            .iter()
            .find(|session| session.id == "blk")
            .expect("vista");
        let declared = view.declared.as_ref().expect("declarado");
        let msg = declared.msg.as_deref().expect("msg");
        assert!(!msg.chars().any(char::is_control), "{msg:?}");
    }
}

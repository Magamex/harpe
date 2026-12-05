use super::*;
use harpe_server::resources::ResourceUsage;
use std::fs;
use std::path::PathBuf;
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

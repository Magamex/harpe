//! Sections of the read-only shell: diff counts, routing view and budgets.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use harpe_review::Level;
use harpe_server::session::SessionInfo;
use harpe_tui::providers;
use harpe_tui::serve::diff::{self, PanelDiff};
use harpe_tui::serve::routing::{self, SizeCache};
use harpe_tui::serve::state::{self, Ages, Caches, Deadline, MAX_BYTES};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("harpe-web-{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&path).expect("temp");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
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

fn repo(dir: &Path) {
    git(dir, &["init", "-q"]);
    git(
        dir,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@e",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-q",
            "-m",
            "seed",
        ],
    );
}

fn empty_repo(label: &str) -> TempDir {
    let temp = TempDir::new(label);
    repo(&temp.path);
    temp
}

fn commit_file(dir: &Path, name: &str, body: &str) {
    fs::write(dir.join(name), body).expect("file");
    git(dir, &["add", name]);
    git(
        dir,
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
            "file",
        ],
    );
}

fn session(id: &str, state: &str) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        command: vec!["opencode".to_owned()],
        alive: true,
        cols: 80,
        rows: 24,
        state: state.to_owned(),
        needs_decision: state == "WaitingPermission",
        lines: 0,
        bytes: 0,
        limit_lines: 10_000,
        pid: None,
        usage: Default::default(),
        delegated: false,
        worktree: None,
        repo: None,
        cwd: None,
        title: None,
        declared: None,
    }
}

#[test]
fn a_clean_repo_has_zero_counts_and_is_available() {
    let temp = empty_repo("clean");
    let summary = diff::collect(&temp.path);
    assert!(summary.available, "{summary:?}");
    assert_eq!(
        (
            summary.files,
            summary.added,
            summary.removed,
            summary.untracked
        ),
        (0, 0, 0, 0)
    );
}

#[test]
fn changed_and_untracked_files_only_contribute_numbers() {
    let temp = empty_repo("counts");
    commit_file(&temp.path, "a.txt", "uno\n");
    fs::write(temp.path.join("a.txt"), "uno\ndos\n").expect("edit");
    fs::write(temp.path.join("nuevo.txt"), "x\n").expect("nuevo");
    let summary = diff::collect(&temp.path);
    assert!(summary.available);
    assert_eq!(summary.untracked, 1);
    assert_eq!(summary.added, 1);
    let text = serde_json::to_string(&summary).expect("json");
    assert!(!text.contains("a.txt"), "{text}");
    assert!(!text.contains('/'), "no paths: {text}");
}

#[test]
fn an_unborn_head_is_available_and_counts_the_index() {
    let temp = TempDir::new("unborn");
    git(&temp.path, &["init", "-q"]);
    fs::write(temp.path.join("a.txt"), "uno\n").expect("a");
    git(&temp.path, &["add", "a.txt"]);
    let summary = diff::collect(&temp.path);
    assert!(summary.available, "{summary:?}");
    assert_eq!(summary.files, 1);
    assert_eq!(summary.added, 1);
}

#[test]
fn a_non_repository_is_the_only_unavailable_case() {
    let temp = TempDir::new("plain");
    let summary = diff::collect(&temp.path);
    assert!(!summary.available);
    assert!(summary.error.is_some());
    assert_eq!((summary.files, summary.added, summary.removed), (0, 0, 0));
}

#[test]
fn the_diff_cache_reuses_the_value_inside_the_ttl() {
    let temp = empty_repo("cache");
    commit_file(&temp.path, "a.txt", "uno\n");
    let mut cache = PanelDiff::default();
    let now = Instant::now();
    let first = cache.current(&temp.path, now);
    fs::write(temp.path.join("a.txt"), "cambio\n").expect("edit");
    let cached = cache.current(&temp.path, now + Duration::from_secs(1));
    assert_eq!(first, cached);
    let fresh = cache.current(&temp.path, now + Duration::from_secs(6));
    assert_ne!(fresh.added, first.added);
}

#[test]
fn the_routing_view_never_carries_the_endpoint() {
    let temp = TempDir::new("routing");
    fs::write(
        temp.path.join("providers.json"),
        r#"{"schema":"harpe-providers/v2","roles":{
            "worker":{"kind":"ollama","model":"qwen"},
            "reviewer":{"kind":"llamacpp","model":"qwen-32b","endpoint":"127.0.0.1:8080"}
        }}"#,
    )
    .expect("providers");
    let loaded = providers::load(&temp.path).expect("providers");
    let mut sizes = SizeCache::default();
    let view = routing::view(
        &temp.path,
        None,
        Some(Level::Alto),
        &loaded,
        "p",
        Instant::now(),
        &mut sizes,
    );
    assert_eq!(view.role, "reviewer");
    let provider = view.provider.as_ref().expect("provider");
    assert_eq!(provider.model, "qwen-32b");
    let text = serde_json::to_string(&view).expect("json");
    assert!(!text.contains("127.0.0.1"), "{text}");
    assert!(!text.contains("endpoint"), "{text}");
}

#[test]
fn a_missing_provider_serializes_as_null() {
    let temp = TempDir::new("noprovider");
    let loaded = providers::Providers::empty();
    let mut sizes = SizeCache::default();
    let view = routing::view(
        &temp.path,
        None,
        Some(Level::Alto),
        &loaded,
        "p",
        Instant::now(),
        &mut sizes,
    );
    assert!(view.provider.is_none());
    let value = serde_json::to_value(&view).expect("json");
    assert!(value["provider"].is_null(), "{value}");
}

#[test]
fn the_inbox_keeps_places_only_for_layout_members() {
    let temp = TempDir::new("inbox");
    fs::write(
        temp.path.join("mux-layout.json"),
        r#"{"schema":"harpe-mux-layout/v1","active":0,"workspaces":[
            {"name":"w","active":0,"tabs":[{"name":"t","ids":["a"],"focused":0,"layout":"tiled"}]}
        ]}"#,
    )
    .expect("layout");
    let state = state::build(
        &temp.path,
        &temp.path,
        &[session("a", "WaitingPermission"), session("b", "Error")],
        None,
        &mut Caches::default(),
        Instant::now(),
    );
    let a = state.inbox.iter().find(|item| item.id == "a").expect("a");
    assert_eq!(a.workspace.as_deref(), Some("w"));
    assert_eq!(a.tab.as_deref(), Some("t"));
    let b = state.inbox.iter().find(|item| item.id == "b").expect("b");
    assert!(b.workspace.is_none() && b.tab.is_none());
    assert_eq!(state.pending, 2);
}

#[test]
fn a_past_deadline_marks_the_state_partial_without_invalid_json() {
    let temp = TempDir::new("deadline");
    let past = Instant::now()
        .checked_sub(Duration::from_millis(800))
        .expect("past");
    let state = state::build_with(
        &temp.path,
        &temp.path,
        &[session("a", "Working")],
        None,
        &mut Caches::default(),
        Instant::now(),
        Deadline::from(past),
    );
    assert!(state.partial);
    assert_eq!(state.partial_reason.as_deref(), Some("tiempo"));
    assert!(state.loose[0].diff.is_none());
    assert!(state.loose[0].routing.is_none());
    let bytes = serde_json::to_vec(&state).expect("valid json");
    assert!(bytes.len() <= MAX_BYTES);
}

#[test]
fn the_serialized_state_has_no_paths_endpoints_or_commands() {
    let temp = TempDir::new("scan");
    fs::write(
        temp.path.join("providers.json"),
        r#"{"schema":"harpe-providers/v2","default":{"kind":"ollama","model":"q","endpoint":"127.0.0.1:11434"}}"#,
    )
    .expect("providers");
    let state = state::build(
        &temp.path,
        &temp.path,
        &[session("a", "Working")],
        None,
        &mut Caches::default(),
        Instant::now(),
    );
    let text = serde_json::to_string(&state).expect("json");
    for forbidden in [
        "worktree",
        "endpoint",
        "127.0.0.1",
        "C:\\",
        "/home/",
        "\"command\"",
    ] {
        assert!(!text.contains(forbidden), "{forbidden}: {text}");
    }
}

#[test]
fn shared_caches_keep_the_diff_inside_the_ttl() {
    let temp = empty_repo("shared");
    commit_file(&temp.path, "a.txt", "uno\n");
    fs::write(temp.path.join("a.txt"), "uno\ndos\n").expect("edit");
    let session = session("a", "Working");
    let now = Instant::now();
    let deadline = Deadline::from(now + Duration::from_secs(60));
    let mut caches = Caches::default();
    let first = state::build_with(
        &temp.path,
        &temp.path,
        std::slice::from_ref(&session),
        None,
        &mut caches,
        now,
        deadline,
    );
    let first_diff = first.loose[0].diff.clone().expect("diff");
    assert_eq!(first_diff.files, 1);

    fs::write(temp.path.join("a.txt"), "uno\ndos\ntres\n").expect("edit");
    let second = state::build_with(
        &temp.path,
        &temp.path,
        std::slice::from_ref(&session),
        None,
        &mut caches,
        now + Duration::from_secs(1),
        deadline,
    );
    assert_eq!(
        second.loose[0].diff.clone().expect("diff"),
        first_diff,
        "the second request must reuse the cached git summary"
    );

    let third = state::build_with(
        &temp.path,
        &temp.path,
        std::slice::from_ref(&session),
        None,
        &mut caches,
        now + Duration::from_secs(7),
        deadline,
    );
    let third_diff = third.loose[0].diff.clone().expect("diff");
    assert_ne!(third_diff.added, first_diff.added, "TTL expired");
}

fn view(id: &str, state_name: &str) -> state::Session {
    state::Session {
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
        resources: state::Resources {
            memory_bytes: 0,
            cpu_percent: 0.0,
            children: 0,
        },
        flow: None,
        diff: None,
        routing: None,
    }
}

#[test]
fn inbox_ages_start_unknown_then_count_and_reset() {
    let now = Instant::now();
    let mut ages = Ages::default();
    let mut session = view("a", "WaitingPermission");

    let first = ages.observe(&[&session], now);
    assert_eq!(first.get("a"), Some(&None));

    let second = ages.observe(&[&session], now + Duration::from_secs(2));
    assert_eq!(second.get("a"), Some(&Some(2_000)));

    session.state = "Error".to_owned();
    let third = ages.observe(&[&session], now + Duration::from_secs(3));
    assert_eq!(
        third.get("a"),
        Some(&None),
        "a new condition resets the age"
    );

    session.alive = false;
    let fourth = ages.observe(&[&session], now + Duration::from_secs(4));
    assert!(!fourth.contains_key("a"), "dead sessions leave the map");
}

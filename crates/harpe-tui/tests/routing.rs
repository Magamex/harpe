//! One routing suggestion in `e`: the role comes from level and task size, the
//! provider from the declared sidecar, and nothing is written.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_review::Level;
use harpe_tasks::{TaskSize, TaskStore};
use harpe_tui::flow;
use harpe_tui::providers;
use harpe_tui::routing::{self, Role, Size};
use harpe_workflow::WorkflowInputs;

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
            "harpe-routing-cli-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("temp");
        Self { path }
    }

    fn harpe(&self) -> PathBuf {
        let dir = self.path.join(".harpe");
        fs::create_dir_all(&dir).expect("harpe");
        dir
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn task(dir: &Path, id: &str, size: &str) {
    let store = TaskStore::new(dir.join("tasks"));
    fs::create_dir_all(store.root()).expect("tasks");
    fs::write(
        store.root().join(format!("{id}.md")),
        format!(
            "# Tarea {id}\n\n- fecha: 2026-12-04\n- tamaño: {size}\n- riesgo: alto\n- comprensión: clara\n- retomable: sí\n\n## Especificación\n\nx\n\n## Avance\n\n- (sin avance)\n\n## Pendiente\n\n- algo\n"
        ),
    )
    .expect("task");
}

fn audit(dir: &Path, worktree: &Path, task: &str) {
    let candidate = "a".repeat(64);
    let route = worktree.to_string_lossy().replace('\\', "/");
    fs::write(
        dir.join("delegations.jsonl"),
        format!(
            "{{\"schema\":\"harpe-delegate/v1\",\"action\":\"apply\",\"date\":\"2026-12-04\",\"task\":\"{task}\",\"worktree\":\"{route}\",\"candidate\":\"{candidate}\",\"approved\":true,\"reason\":\"explorar\",\"files\":1,\"bytes\":2}}\n"
        ),
    )
    .expect("audit");
}

fn providers_file(dir: &Path, body: &str) {
    fs::write(dir.join("providers.json"), body).expect("providers");
}

fn row(routing: routing::Routing) -> flow::Row {
    flow::Row {
        id: "3f9a1c02".to_owned(),
        label: "opencode 3f9a1c02".to_owned(),
        state: harpe_workflow::WorkflowState::Working,
        step: None,
        no_session: true,
        closed: false,
        profile_off: false,
        evidence: None,
        review: None,
        routing: Some(routing),
        browser: None,
    }
}

fn detail_lines(row: &flow::Row, width: usize) -> Vec<String> {
    flow::detail_lines(
        row,
        &WorkflowInputs::default(),
        "Working",
        "equilibrado",
        None,
        width,
    )
}

fn digest(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .expect("read")
            .map(|entry| entry.expect("entry").path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let key = path
                    .strip_prefix(root)
                    .expect("relative")
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(key, fs::read(&path).expect("read file"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

#[test]
fn a_large_task_routes_the_panel_to_the_declared_reviewer() {
    let temp = TempDir::new("reviewer");
    let dir = temp.harpe();
    let worktree = temp.path.join("repo-harpe-tarea");
    fs::create_dir_all(&worktree).expect("worktree");
    task(&dir, "t1", "grande");
    audit(&dir, &worktree, "t1");
    providers_file(
        &dir,
        r#"{
            "schema": "harpe-providers/v2",
            "roles": {
                "worker": {"kind":"ollama","model":"qwen2.5-coder","endpoint":"127.0.0.1:11434"},
                "reviewer": {"kind":"llamacpp","model":"qwen2.5-coder-32b","endpoint":"127.0.0.1:8080"}
            }
        }"#,
    );

    let size = routing::size_for_worktree(&dir, &worktree);
    assert_eq!(
        size,
        Size::Known {
            size: TaskSize::Large,
            task: "t1".to_owned(),
            source: "delegación",
        }
    );
    let loaded = providers::load(&dir).expect("providers");
    let suggestion = routing::plan(Some(Level::Medio), size, &loaded, "3f9a1c02");
    assert_eq!(suggestion.role, Role::Reviewer);

    let lines = detail_lines(&row(suggestion), 118);
    let line = lines
        .iter()
        .find(|line| line.starts_with("routing: "))
        .expect("routing line");
    assert!(line.contains("reviewer"), "{line}");
    assert!(line.contains("llamacpp/"), "{line}");
    assert!(line.contains("loopback (127.0.0.1:8080)"), "{line}");
    assert!(
        line.contains("nivel medio, tamaño grande (tarea t1, delegación)"),
        "{line}"
    );
    assert!(line.chars().count() <= 118, "{line}");
}

#[test]
fn without_a_reviewer_the_line_says_sin_declarar() {
    let temp = TempDir::new("undeclared");
    let dir = temp.harpe();
    providers_file(
        &dir,
        r#"{
            "schema": "harpe-providers/v2",
            "default": {"kind":"ollama","model":"base","endpoint":"127.0.0.1:11434"}
        }"#,
    );
    let loaded = providers::load(&dir).expect("providers");
    let suggestion = routing::plan(
        Some(Level::Alto),
        routing::size_from_project(&dir),
        &loaded,
        "p",
    );
    let lines = detail_lines(&row(suggestion), 62);
    let line = lines
        .iter()
        .find(|line| line.starts_with("routing: "))
        .expect("routing line");
    assert_eq!(line, "routing: reviewer sin declarar · nivel alto");
    assert!(!line.contains("ollama"), "{line}");
}

#[test]
fn a_v1_sidecar_keeps_working() {
    let temp = TempDir::new("v1");
    let dir = temp.harpe();
    providers_file(
        &dir,
        r#"{"schema":"harpe-providers/v1","default":{"kind":"ollama","model":"base"}}"#,
    );
    let loaded = providers::load(&dir).expect("v1 loads");
    let suggestion = routing::plan(
        Some(Level::Alto),
        routing::size_from_project(&dir),
        &loaded,
        "p",
    );
    let lines = detail_lines(&row(suggestion), 80);
    let line = lines
        .iter()
        .find(|line| line.starts_with("routing: "))
        .expect("routing line");
    assert!(line.contains("reviewer sin declarar"), "{line}");
}

#[test]
fn reading_the_route_writes_nothing() {
    let temp = TempDir::new("readonly");
    let dir = temp.harpe();
    let worktree = temp.path.join("repo-harpe-tarea");
    fs::create_dir_all(&worktree).expect("worktree");
    task(&dir, "t1", "grande");
    audit(&dir, &worktree, "t1");
    providers_file(
        &dir,
        r#"{
            "schema": "harpe-providers/v2",
            "roles": {
                "worker": {"kind":"ollama","model":"qwen"},
                "reviewer": {"kind":"llamacpp","model":"qwen-32b"}
            }
        }"#,
    );
    let before = digest(&temp.path);

    let size = routing::size_for_worktree(&dir, &worktree);
    let loaded = providers::load(&dir).expect("providers");
    let suggestion = routing::plan(Some(Level::Medio), size, &loaded, "3f9a1c02");
    let lines = detail_lines(&row(suggestion), 118);
    assert!(lines.iter().any(|line| line.starts_with("routing: ")));

    assert_eq!(digest(&temp.path), before, "reading must not write");
}

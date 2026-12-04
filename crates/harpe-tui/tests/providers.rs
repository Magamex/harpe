//! Declared providers reach `e` and `K`, and reading them never writes.

use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_tui::capabilities;
use harpe_tui::flow;
use harpe_tui::providers::{self, Status};
use harpe_workflow::{WorkflowInputs, WorkflowState};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("harpe-providers-cli-{label}-{nanos}"));
        fs::create_dir_all(path.join(".harpe")).expect("temp");
        Self { path }
    }

    fn profile(&self) -> PathBuf {
        self.path.join(".harpe")
    }

    fn write(&self, body: &str) {
        fs::write(self.profile().join(providers::FILE_NAME), body).expect("providers");
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

const DECLARED: &str = r#"{
    "schema": "harpe-providers/v1",
    "default": {
        "kind": "ollama",
        "model": "qwen",
        "endpoint": "127.0.0.1:11434"
    },
    "panels": {
        "3f9a1c02-aaaa-bbbb": {
            "kind": "vllm",
            "model": "coder",
            "endpoint": "192.168.1.5:8000"
        }
    }
}"#;

fn row() -> flow::Row {
    flow::Row {
        id: "3f9a1c02-aaaa-bbbb".to_owned(),
        label: "opencode 3f9a1c02".to_owned(),
        state: WorkflowState::Working,
        step: None,
        no_session: true,
        closed: false,
        profile_off: false,
        evidence: None,
    }
}

#[test]
fn the_flow_detail_shows_the_declared_provider() {
    let dir = TempDir::new("flow");
    dir.write(DECLARED);
    let loaded = providers::load(&dir.profile()).expect("load");
    let status = loaded.status("3f9a1c02-aaaa-bbbb");
    let line = providers::line(&status, 76);
    assert!(line.contains("vllm/coder"), "{line}");
    assert!(line.contains("lan (192.168.1.5:8000)"), "{line}");
    assert!(line.ends_with("declarado"), "{line}");

    let detail = flow::detail_lines(
        &row(),
        &WorkflowInputs::default(),
        "",
        "balanced",
        Some(&line),
    );
    assert!(detail.iter().any(|entry| entry == &line));
}

#[test]
fn the_capability_overlay_shows_the_declaration_and_full_endpoint() {
    let dir = TempDir::new("capabilities");
    dir.write(DECLARED);
    let loaded = providers::load(&dir.profile()).expect("load");
    let status = loaded.status("3f9a1c02-aaaa-bbbb");
    let rows = capabilities::provider_rows(&status);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].capability, "proveedor");
    assert_eq!(rows[0].source.text(), "Declaración");
    assert!(rows[0].value.contains("vllm/coder"), "{}", rows[0].value);
    assert!(rows[0].value.contains("lan"), "{}", rows[0].value);
    assert_eq!(rows[1].capability, "endpoint");
    assert_eq!(rows[1].source.text(), "Declaración");
    assert!(
        rows[1].value.contains("192.168.1.5:8000 (sin scheme)"),
        "{}",
        rows[1].value
    );

    let lines = capabilities::render("", &rows, 62);
    for line in &lines {
        assert!(line.chars().count() <= 62, "{line}");
    }
    assert!(lines.iter().any(|line| line.contains("Declaración")));
    assert!(lines.iter().any(|line| line.contains("lan")));
    assert!(lines.iter().any(|line| line.contains("(sin scheme)")));
}

#[test]
fn without_a_file_the_provider_is_undeclared() {
    let dir = TempDir::new("missing");
    let loaded = providers::load(&dir.profile()).expect("missing is empty");
    let status = loaded.status("3f9a1c02-aaaa-bbbb");
    assert_eq!(status, Status::Undeclared);
    assert_eq!(providers::line(&status, 60), "proveedor: sin declarar");
    assert_eq!(providers::value(&status), "sin declarar");
}

#[test]
fn invalid_entries_and_files_are_reported_and_never_written() {
    let dir = TempDir::new("invalid");
    dir.write(
        r#"{
            "schema": "harpe-providers/v1",
            "panels": {
                "3f9a1c02-aaaa-bbbb": {"kind":"ollama","model":"x","label":"raro"}
            }
        }"#,
    );
    let before = tree_hash(&dir.profile());

    let loaded = providers::load(&dir.profile()).expect("file loads");
    let status = loaded.status("3f9a1c02-aaaa-bbbb");
    assert_eq!(
        providers::line(&status, 62),
        "proveedor inválido: campo no permitido"
    );
    assert!(providers::value(&status).starts_with("inválido:"));
    assert_eq!(tree_hash(&dir.profile()), before);

    dir.write("{");
    let before_json = tree_hash(&dir.profile());
    let loaded = providers::load(&dir.profile());
    assert_eq!(loaded, Err("json".to_owned()));
    assert_eq!(
        providers::line(&providers::status_of(&loaded, "x"), 62),
        "proveedor inválido: json"
    );
    assert_eq!(tree_hash(&dir.profile()), before_json);
}

fn tree_hash(root: &Path) -> u64 {
    fn visit(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        for entry in fs::read_dir(dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                visit(&path, out);
            } else {
                let bytes = fs::read(&path).expect("read file");
                out.push((path, bytes));
            }
        }
    }
    let mut entries = Vec::new();
    visit(root, &mut entries);
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for (path, bytes) in entries {
        path.hash(&mut hasher);
        bytes.hash(&mut hasher);
    }
    hasher.finish()
}

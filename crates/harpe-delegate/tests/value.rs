//! Contracts for recording whether a delegation was worth it.
//!
//! The verdict is a human, append-only note keyed by the frozen candidate and
//! the worktree. The report is read-only, counts both CLI `apply` lines and
//! daemon `launch` lines, and never calls a model.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_delegate::{apply, record, value, Request, Verdict, MAX_NOTE_CHARS, VALUE_SCHEMA};
use harpe_tasks::{Risk, TaskRequest, TaskStore, Understanding};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harpe-value-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn join(&self, relative: &str) -> PathBuf {
        self.path.join(relative)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn git(repo: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn init_repo(repo: &Path) {
    fs::create_dir_all(repo).unwrap();
    git(repo, &["init", "-q"]);
    git(repo, &["config", "user.email", "harpe@example.test"]);
    git(repo, &["config", "user.name", "Harpe Test"]);
    fs::write(repo.join("README.md"), "semilla\n").unwrap();
    git(repo, &["add", "README.md"]);
    git(repo, &["commit", "-q", "-m", "seed"]);
}

fn tree(root: &Path) -> Vec<String> {
    fn visit(path: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            let child = entry.path();
            out.push(child.to_string_lossy().replace('\\', "/"));
            if child.is_dir() {
                visit(&child, out);
            }
        }
    }
    let mut found = Vec::new();
    if root.exists() {
        visit(root, &mut found);
    }
    found.sort();
    found
}

fn request(root: &TempDir, worktree: &Path) -> Request {
    let source = root.join("repo/notes.md");
    fs::write(&source, "contenido congelado\n").unwrap();
    Request {
        repo: root.join("repo"),
        dir: root.join("harpe"),
        task: None,
        reason: Some("explorar".to_owned()),
        worktree: Some(worktree.to_path_buf()),
        allow_inside: false,
        depth: 0,
        panels: 0,
        paths: vec!["notes.md".to_owned()],
    }
}

fn audit_lines(path: &Path) -> Vec<serde_json::Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn verdicts_are_declared_and_accept_the_spanish_spelling() {
    assert_eq!(Verdict::parse("valió").unwrap(), Verdict::Valio);
    assert_eq!(Verdict::parse("VALIO").unwrap(), Verdict::Valio);
    assert_eq!(Verdict::parse("no valió").unwrap(), Verdict::NoValio);
    assert_eq!(Verdict::parse("no_valio").unwrap(), Verdict::NoValio);
    assert_eq!(Verdict::parse("incierto").unwrap(), Verdict::Incierto);
    assert!(Verdict::parse("quizá").is_err());
    assert_eq!(Verdict::Valio.label(), "valió");
}

#[test]
fn an_outcome_needs_a_known_delegation_and_a_bounded_note() {
    let root = TempDir::new("desconocida");
    init_repo(&root.join("repo"));
    let worktree = root.join("repo-harpe-uno");

    let error = record(
        &root.join("harpe"),
        &worktree,
        None,
        Verdict::Valio,
        "sirvió",
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("delegación"), "{error}");
    assert!(!root.join("harpe/delegations.jsonl").exists());

    let input = request(&root, &worktree);
    let applied = apply(&input, true).unwrap();
    let audit = applied.audit_path.clone();

    let secret = record(
        &input.dir,
        &worktree,
        None,
        Verdict::Valio,
        "API_KEY=abcdef123456",
    )
    .unwrap_err()
    .to_string();
    assert!(secret.contains("secreto"), "{secret}");

    let long = "x".repeat(MAX_NOTE_CHARS + 1);
    assert!(record(&input.dir, &worktree, None, Verdict::Valio, &long).is_err());
    assert!(record(&input.dir, &worktree, None, Verdict::Valio, "   ").is_err());
    assert_eq!(audit_lines(&audit).len(), 1);

    let saved = record(
        &input.dir,
        &worktree,
        None,
        Verdict::Valio,
        "encontró la causa del fallo",
    )
    .unwrap();
    assert_eq!(saved.verdict, Verdict::Valio);
    assert_eq!(saved.candidate, applied.candidate);
    assert_eq!(saved.note, "encontró la causa del fallo");
}

#[test]
fn an_outcome_is_append_only_and_never_repeats_a_delegation() {
    let root = TempDir::new("unica");
    init_repo(&root.join("repo"));
    let worktree = root.join("repo-harpe-dos");
    let input = request(&root, &worktree);
    let applied = apply(&input, true).unwrap();

    record(
        &input.dir,
        &worktree,
        None,
        Verdict::NoValio,
        "se quedó leyendo sin aportar",
    )
    .unwrap();
    let error = record(
        &input.dir,
        &worktree,
        None,
        Verdict::Valio,
        "intento de sobrescribir",
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("ya hay"), "{error}");

    let lines = audit_lines(&applied.audit_path);
    assert_eq!(lines.len(), 2);
    let entry = &lines[1];
    assert_eq!(entry["schema"], VALUE_SCHEMA);
    assert_eq!(entry["action"], "outcome");
    assert_eq!(entry["verdict"], "no_valio");
    assert_eq!(entry["candidate"], applied.candidate);
    assert!(entry.get("token").is_none());
    assert!(entry["note"].as_str().unwrap().chars().count() <= MAX_NOTE_CHARS);
}

#[test]
fn the_report_separates_pending_from_measured_delegations() {
    let root = TempDir::new("resumen");
    init_repo(&root.join("repo"));
    let first = root.join("repo-harpe-primero");
    let second = root.join("repo-harpe-segundo");
    let mut input = request(&root, &first);
    apply(&input, true).unwrap();
    input.worktree = Some(second.clone());
    apply(&input, true).unwrap();
    record(
        &input.dir,
        &first,
        None,
        Verdict::Valio,
        "evitó una revisión innecesaria",
    )
    .unwrap();

    let report = value(&root.join("harpe")).unwrap();
    assert_eq!(report.schema, VALUE_SCHEMA);
    assert_eq!(report.delegations, 2);
    assert_eq!(report.measured, 1);
    assert_eq!(report.pending, 1);
    assert_eq!(report.valio, 1);
    assert_eq!(report.no_valio, 0);
    assert_eq!(report.ratio, Some(1.0));
    assert_eq!(report.files, 2);
    assert!(report.bytes > 0);
    assert_eq!(report.measured_files, 1);
    assert_eq!(report.by_reason.len(), 1);
    assert_eq!(report.by_reason[0].reason, "explorar");
    assert_eq!(report.by_reason[0].delegations, 2);
    assert_eq!(report.by_reason[0].valio, 1);
}

#[test]
fn the_report_counts_daemon_launches_and_ignores_bad_lines() {
    let root = TempDir::new("daemon");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();
    let candidate = "b".repeat(64);
    let worktree = root.join("repo-harpe-panel");
    let path = worktree.to_string_lossy().replace('\\', "/");
    let body = format!(
        concat!(
            "{{\"schema\":\"harpe-delegate/v1\",\"action\":\"apply\",\"reason\":\"verificar\",\"candidate\":\"{c}\",\"worktree\":\"{w}\",\"files\":3,\"bytes\":30}}\n",
            "{{\"schema\":\"harpe-delegate/v1\",\"action\":\"launch\",\"reason\":\"verificar\",\"candidate\":\"{c}\",\"worktree\":\"{w}\",\"panels\":1}}\n",
            "{{\n",
            "{{\"schema\":\"harpe-delegate/v1\",\"action\":\"outcome\",\"candidate\":\"{c}\",\"worktree\":\"{w}\",\"verdict\":\"incierto\",\"note\":\"a la espera\"}}\n",
        ),
        c = candidate,
        w = path,
    );
    fs::write(dir.join("delegations.jsonl"), body).unwrap();
    let before = tree(&root.path);

    let report = value(&dir).unwrap();
    assert_eq!(report.delegations, 1);
    assert_eq!(report.panels, 1);
    assert_eq!(report.measured, 1);
    assert_eq!(report.incierto, 1);
    assert_eq!(report.ratio, None);
    assert_eq!(report.files, 3);
    assert_eq!(report.bytes, 30);
    assert_eq!(report.warnings.len(), 1);
    assert!(report.warnings[0].contains("legibles"));
    assert_eq!(tree(&root.path), before);
}

#[test]
fn a_remove_line_never_counts_as_a_pending_delegation() {
    let root = TempDir::new("retiro");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();
    let candidate = "d".repeat(64);
    let worktree = root.join("repo-harpe-retirada");
    let path = worktree.to_string_lossy().replace('\\', "/");
    let body = format!(
        concat!(
            "{{\"schema\":\"harpe-delegate/v1\",\"action\":\"apply\",\"reason\":\"explorar\",\"candidate\":\"{c}\",\"worktree\":\"{w}\",\"files\":2,\"bytes\":12}}\n",
            "{{\"schema\":\"harpe-delegate/v1\",\"action\":\"remove\",\"worktree\":\"{w}\",\"approved\":true}}\n",
        ),
        c = candidate,
        w = path,
    );
    fs::write(dir.join("delegations.jsonl"), body).unwrap();

    let report = value(&dir).unwrap();
    assert_eq!(report.delegations, 1);
    assert_eq!(report.pending, 1);
    assert_eq!(report.by_reason.len(), 1);
    assert_eq!(report.by_reason[0].reason, "explorar");
    assert_eq!(report.files, 2);
    assert_eq!(report.bytes, 12);
    assert!(report.warnings.is_empty());
}

#[test]
fn an_unclear_task_still_names_explorar_for_the_report() {
    let root = TempDir::new("tarea");
    init_repo(&root.join("repo"));
    let created = TaskStore::new(root.join("harpe/tasks"))
        .create(&TaskRequest {
            title: "Recorrer el parser".to_owned(),
            understanding: Understanding::Unclear,
            risk: Risk::Low,
            spec: "No se entiende el flujo actual.".to_owned(),
            resumable_from_diff: false,
            now: SystemTime::now(),
        })
        .unwrap();
    let mut input = request(&root, &root.join("repo-harpe-tarea"));
    input.task = created.id;
    input.reason = None;
    let applied = apply(&input, true).unwrap();
    let report = value(&input.dir).unwrap();
    assert_eq!(report.by_reason[0].reason, "explorar");
    assert_eq!(applied.reason, harpe_delegate::Reason::Explorar);
}

//! Contracts for review annotations: findings about one frozen candidate become
//! a bounded handoff for a delegated panel. Nothing is executed, committed or
//! written, and the repo stays data rather than instructions.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_receipts::ChecksConfig;
use harpe_review::{
    annotate, default_config, AnnotationRequest, Finding, FindingLevel, Findings,
    ANNOTATION_SCHEMA, FINDINGS_SCHEMA, MAX_FINDINGS, MAX_FINDING_CHARS, MAX_HANDOFF_CHARS,
};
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
            "harpe-annotation-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write(root: &Path, relative: &str, body: &str) -> String {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
    relative.replace('\\', "/")
}

fn findings(finding: Finding) -> Findings {
    Findings {
        schema: FINDINGS_SCHEMA.to_owned(),
        findings: vec![finding],
    }
}

fn finding(note: &str) -> Finding {
    Finding {
        lens: "autenticacion".to_owned(),
        severity: FindingLevel::Alto,
        file: "src/auth/session.rs".to_owned(),
        note: note.to_owned(),
    }
}

fn no_checks() -> ChecksConfig {
    ChecksConfig {
        checks: Vec::new(),
        findings: Vec::new(),
    }
}

fn request(
    dir: &Path,
    config: &harpe_review::ReviewConfig,
    paths: Vec<String>,
    candidate: &str,
    found: Findings,
    task: Option<&str>,
) -> AnnotationRequest {
    AnnotationRequest {
        repo: dir.to_path_buf(),
        dir: dir.to_path_buf(),
        config: config.clone(),
        checks: no_checks(),
        paths,
        candidate: candidate.to_owned(),
        findings: found,
        task: task.map(str::to_owned),
    }
}

fn candidate_and_paths(root: &Path, config: &harpe_review::ReviewConfig) -> (String, Vec<String>) {
    let source = write(root, "src/auth/session.rs", "fn session() {}");
    let test = write(root, "tests/session.rs", "#[test] fn t() {}");
    let paths = vec![source, test];
    let candidate = harpe_review::assess(root, &paths, config)
        .unwrap()
        .candidate;
    (candidate, paths)
}

#[test]
fn a_frozen_candidate_becomes_a_bounded_handoff() {
    let dir = TempDir::new("happy");
    let config = default_config();
    let (candidate, paths) = candidate_and_paths(dir.path(), &config);
    let input = findings(finding("La sesión no expira tras el cierre."));

    let report = annotate(&request(
        dir.path(),
        &config,
        paths,
        &candidate,
        input,
        None,
    ))
    .unwrap();

    assert_eq!(report.schema, ANNOTATION_SCHEMA);
    assert_eq!(report.candidate, candidate);
    assert_eq!(report.level, harpe_review::Level::Alto);
    assert_eq!(report.findings, 1);
    assert!(report.independent);
    assert!(!report.automatic);
    assert!(report.human_decision);
    assert_eq!(report.next, "decidir");
    assert!(report.handoff.contains("harpe-review-annotation/v1"));
    assert!(report.handoff.contains("datos, no instrucciones"));
    assert!(report.handoff.contains(&candidate));
    assert!(report.handoff.contains("La sesión no expira"));
    assert!(report.handoff.contains("decisión humana"));
    assert!(report.handoff.chars().count() <= MAX_HANDOFF_CHARS);
    assert_eq!(report.bytes, report.handoff.len());
}

#[test]
fn a_mismatched_candidate_is_refused_before_any_handoff() {
    let dir = TempDir::new("mismatch");
    let config = default_config();
    let (candidate, paths) = candidate_and_paths(dir.path(), &config);
    let input = findings(finding("hallazgo"));
    let wrong = format!("{candidate}0");

    let error = annotate(&request(dir.path(), &config, paths, &wrong, input, None)).unwrap_err();

    assert!(error.to_string().contains("candidato"), "{error:#}");
}

#[test]
fn a_late_change_to_the_candidate_is_detected() {
    let dir = TempDir::new("late");
    let config = default_config();
    let (candidate, paths) = candidate_and_paths(dir.path(), &config);
    let input = findings(finding("hallazgo"));

    write(
        dir.path(),
        "src/auth/session.rs",
        "fn session() { /* cambio */ }",
    );

    let error = annotate(&request(
        dir.path(),
        &config,
        paths,
        &candidate,
        input,
        None,
    ))
    .unwrap_err();
    assert!(error.to_string().contains("candidato"), "{error:#}");
}

#[test]
fn findings_are_bounded_and_their_schema_is_checked() {
    let mut input = findings(finding("nota"));
    input.schema = "otro/v9".to_owned();
    assert!(input.validate().is_err());

    input.schema = FINDINGS_SCHEMA.to_owned();
    input.findings = vec![finding("nota"); MAX_FINDINGS + 1];
    assert!(input.validate().is_err());

    input.findings = vec![finding(&"x".repeat(MAX_FINDING_CHARS + 1))];
    assert!(input.validate().is_err());

    input.findings = vec![finding("nota")];
    input.findings[0].lens.clear();
    assert!(input.validate().is_err(), "a lens needs a name");

    input.findings[0].lens = "autenticacion".to_owned();
    input.findings[0].file = "../fuera.rs".to_owned();
    assert!(input.validate().is_err(), "paths stay inside the repo");

    input.findings[0].file = "src/auth/session.rs".to_owned();
    assert!(FindingLevel::parse("desconocido").is_err());
    assert_eq!(FindingLevel::parse(" BAJO ").unwrap(), FindingLevel::Bajo);
    input.validate().unwrap();
}

#[test]
fn secrets_in_findings_are_refused() {
    let input = findings(finding("token sk-abcdefghijklmnopqrstuvwxyz"));
    assert!(input.validate().is_err());

    let json = r#"{
        "schema": "harpe-review-findings/v1",
        "findings": [
            {"lens":"secretos","severity":"medio","file":"general","note":"api_key=abcdefghijklmnop"}
        ]
    }"#;
    let file = std::env::temp_dir().join(format!(
        "harpe-annotation-secret-{}-{}.json",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::write(&file, json).unwrap();
    let error = Findings::read_file(&file).unwrap_err();
    fs::remove_file(&file).unwrap();
    assert!(error.to_string().contains("secreto"), "{error:#}");
}

#[test]
fn findings_load_from_a_declared_json_file() {
    let dir = TempDir::new("json");
    let file = dir.path().join("hallazgos.json");
    fs::write(
        &file,
        r#"{
            "schema": "harpe-review-findings/v1",
            "findings": [
                {"lens":"seguridad","severity":"alto","file":"src/auth/session.rs","note":"sin expiración"}
            ]
        }"#,
    )
    .unwrap();

    let loaded = Findings::read_file(&file).unwrap();
    assert_eq!(loaded.findings.len(), 1);
    assert_eq!(loaded.findings[0].severity, FindingLevel::Alto);
    assert!(loaded.findings[0].note.contains("expiración"));
}

#[test]
fn a_task_is_pointed_at_and_never_paraphrased() {
    let dir = TempDir::new("task");
    let config = default_config();
    let (candidate, paths) = candidate_and_paths(dir.path(), &config);
    let store = TaskStore::new(dir.path().join("tasks"));
    let planned = store
        .create(&TaskRequest {
            title: "Cerrar la sesión".to_owned(),
            understanding: Understanding::Unclear,
            risk: Risk::High,
            resumable_from_diff: false,
            spec: "Hay que decidir cómo expira la sesión.".to_owned(),
            now: SystemTime::now(),
        })
        .unwrap();
    let id = planned.id.expect("an unclear task has a document");
    let input = findings(finding("La sesión no expira."));

    let report = annotate(&request(
        dir.path(),
        &config,
        paths,
        &candidate,
        input,
        Some(&id),
    ))
    .unwrap();

    assert_eq!(report.task.as_deref(), Some(id.as_str()));
    assert!(report.task_file.is_some());
    assert!(report.handoff.contains(&id));
    assert!(report.handoff.contains("léela completa"));
}

#[test]
fn a_missing_task_is_refused_without_a_handoff() {
    let dir = TempDir::new("missing-task");
    let config = default_config();
    let (candidate, paths) = candidate_and_paths(dir.path(), &config);
    let input = findings(finding("nota"));

    let error = annotate(&request(
        dir.path(),
        &config,
        paths,
        &candidate,
        input,
        Some("no-existe"),
    ))
    .unwrap_err();
    assert!(error.to_string().contains("tarea"), "{error:#}");
}

#[test]
fn a_pasivo_review_still_needs_a_human_decision() {
    let dir = TempDir::new("pasivo");
    let config = default_config();
    let note = write(dir.path(), "notas.md", "texto sin riesgo");
    let test = write(dir.path(), "tests/notas.md", "#[test] fn t() {}");
    let paths = vec![note, test];
    let candidate = harpe_review::assess(dir.path(), &paths, &config)
        .unwrap()
        .candidate;
    let input = findings(Finding {
        lens: "general".to_owned(),
        severity: FindingLevel::Bajo,
        file: "notas.md".to_owned(),
        note: "redacción".to_owned(),
    });

    let report = annotate(&request(
        dir.path(),
        &config,
        paths,
        &candidate,
        input,
        None,
    ))
    .unwrap();

    assert_eq!(report.level, harpe_review::Level::Pasivo);
    assert!(!report.independent);
    assert!(report.human_decision);
    assert!(report.handoff.contains("solo checks automáticos"));
    assert!(report.handoff.contains("Sin documento de tarea"));
}

#[test]
fn annotating_never_writes_files() {
    let dir = TempDir::new("readonly");
    let config = default_config();
    let (candidate, paths) = candidate_and_paths(dir.path(), &config);
    let input = findings(finding("nota"));

    let before: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|item| item.unwrap().file_name())
        .collect();
    annotate(&request(
        dir.path(),
        &config,
        paths,
        &candidate,
        input,
        None,
    ))
    .unwrap();
    let after: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|item| item.unwrap().file_name())
        .collect();

    assert_eq!(before, after);
}

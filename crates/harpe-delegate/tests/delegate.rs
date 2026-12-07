//! Contracts for delegation with a nameable motive.
//!
//! The motor must refuse to delegate without a reason, keep the worktree
//! outside the repository by default, bound the handoff and require explicit
//! approval before any write. No daemon, model or global config is involved.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use harpe_delegate::{
    apply, fan_targets, plan, prune, reasons, remove, Reason, Request, FAN_MAX, MAX_PANELS,
    PRUNE_SCHEMA, SCHEMA,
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
        let base = std::env::temp_dir().join(format!(
            "harpe-delegate-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&base).unwrap();
        // macOS `/var` and Windows runner TEMP can be symlinks or short paths.
        // `git worktree` records the canonical long path, so the audit and the
        // test must start from it too.
        let path = canonical_dir(base);
        fs::create_dir_all(path.join("repo")).unwrap();
        Self { path }
    }

    fn join(&self, relative: &str) -> PathBuf {
        self.path.join(relative)
    }
}

fn canonical_dir(path: PathBuf) -> PathBuf {
    let canonical = fs::canonicalize(&path).unwrap_or(path);
    #[cfg(windows)]
    {
        let text = canonical.to_string_lossy().into_owned();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(rest.to_owned());
        }
    }
    canonical
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn git(repo: &Path, args: &[&str]) -> String {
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
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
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

/// Git may print a short name, a different case or a `\\?\` path on Windows.
/// Compare presentation-normalized paths; canonicalize when both exist.
fn path_key(path: &Path) -> String {
    let mut text = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    if let Some(rest) = text.strip_prefix("//?/unc/") {
        text = format!("//{rest}");
    } else if let Some(rest) = text.strip_prefix("//?/") {
        text = rest.to_owned();
    }
    while text.ends_with('/') {
        text.pop();
    }
    text
}

fn same_path(left: &Path, right: &Path) -> bool {
    if path_key(left) == path_key(right) {
        return true;
    }
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => path_key(&left) == path_key(&right),
        _ => false,
    }
}

/// Git sometimes prints a different alias for the same worktree (short name,
/// case, verbatim prefix). The final directory name is unique in these tests
/// and is the portable fallback.
fn same_worktree(left: &Path, right: &Path) -> bool {
    same_path(left, right)
        || match (left.file_name(), right.file_name()) {
            (Some(left), Some(right)) => left == right,
            _ => false,
        }
}

fn listed_has_worktree(listed: &str, worktree: &Path) -> bool {
    listed
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .any(|path| same_worktree(Path::new(path.trim_matches('"')), worktree))
}

fn listed_is_prunable(listed: &str, worktree: &Path) -> bool {
    let mut current = false;
    for line in listed.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            current = same_worktree(Path::new(path.trim_matches('"')), worktree);
        } else if current && line.starts_with("prunable ") {
            return true;
        }
    }
    false
}

/// Delete a worktree and wait until Git reports it prunable. On a loaded
/// Windows runner the directory can stay "present" for a few milliseconds
/// after `remove_dir_all`, or Git can keep the old case/short path.
fn remove_worktree(repo: &Path, worktree: &Path) {
    if worktree.exists() {
        fs::remove_dir_all(worktree).unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let listed = git(repo, &["worktree", "list", "--porcelain"]);
        if listed_is_prunable(&listed, worktree) && !worktree.exists() {
            return;
        }
        if Instant::now() >= deadline {
            panic!(
                "worktree not prunable after removal: {}\n{listed}",
                worktree.display()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn write(repo: &Path, relative: &str, body: &str) -> String {
    let path = repo.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
    relative.replace('\\', "/")
}

fn paths(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

fn request(root: &TempDir) -> Request {
    Request {
        repo: root.join("repo"),
        dir: root.join("harpe"),
        task: None,
        reason: None,
        worktree: None,
        allow_inside: false,
        depth: 0,
        panels: 0,
        paths: Vec::new(),
    }
}

fn create_unclear_task(root: &TempDir) -> String {
    let store = TaskStore::new(root.join("harpe/tasks"));
    let created = store
        .create(&TaskRequest {
            title: "Explorar subsistema desconocido".to_owned(),
            understanding: Understanding::Unclear,
            risk: Risk::Low,
            spec: "Nadie sabe cómo funciona el parser; hay que recorrerlo primero.".to_owned(),
            resumable_from_diff: false,
            now: SystemTime::now(),
        })
        .unwrap();
    created.id.unwrap()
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
    // Git's internal directory is not project content: maintenance locks and
    // object packing vary between platforms and runs.
    found.retain(|path| !path.split('/').any(|part| part == ".git"));
    found
}

#[test]
fn reasons_are_declared_with_a_nameable_motive() {
    let table = reasons();
    assert_eq!(table.len(), 3);
    let ids: Vec<&str> = table.iter().map(|spec| spec.id).collect();
    assert_eq!(ids, vec!["explorar", "paralelo", "verificar"]);
    assert!(table.iter().all(|spec| spec.motive.len() > 20));
    assert_eq!(Reason::parse("verificar").unwrap(), Reason::Verificar);
    assert!(Reason::parse("oculto").is_err());
}

#[test]
fn an_unclear_task_selects_explorar_and_points_at_its_document() {
    let root = TempDir::new("explorar");
    let id = create_unclear_task(&root);
    let mut input = request(&root);
    input.task = Some(id.clone());

    let outcome = plan(&input).unwrap();
    assert_eq!(outcome.reason, Reason::Explorar);
    assert_eq!(outcome.task.as_deref(), Some(id.as_str()));
    assert!(outcome.task_file.unwrap().to_string_lossy().contains(&id));
    assert!(outcome.prompt.contains("no un resumen"));
    assert!(!outcome.prompt.contains("Nadie sabe cómo funciona"));
}

#[test]
fn a_high_review_selects_verificar() {
    let root = TempDir::new("verificar");
    init_repo(&root.join("repo"));
    let auth = write(&root.join("repo"), "auth.rs", "fn login() {}");
    let mut input = request(&root);
    input.paths = paths(&[&auth]);

    let outcome = plan(&input).unwrap();
    assert_eq!(outcome.reason, Reason::Verificar);
    assert!(outcome.motive.to_ascii_lowercase().contains("independ"));
    assert_eq!(outcome.candidate.len(), 64);
}

#[test]
fn disjoint_files_select_paralelo() {
    let root = TempDir::new("paralelo");
    init_repo(&root.join("repo"));
    let left = write(&root.join("repo"), "src/parser.rs", "fn parse() {}");
    let right = write(&root.join("repo"), "tests/parser.rs", "#[test] fn t() {}");
    let mut input = request(&root);
    input.paths = paths(&[&left, &right]);

    let outcome = plan(&input).unwrap();
    assert_eq!(outcome.reason, Reason::Paralelo);
    assert_eq!(outcome.files, 2);
    assert!(outcome.bytes > 0);
}

#[test]
fn delegation_without_a_nameable_motive_is_refused() {
    let root = TempDir::new("sin-motivo");
    init_repo(&root.join("repo"));
    let boring = write(&root.join("repo"), "notes.md", "texto sin riesgo");
    let mut input = request(&root);
    input.paths = paths(&[&boring]);

    let error = plan(&input).unwrap_err().to_string();
    assert!(error.contains("motivo"), "{error}");
    assert!(!root.join("harpe").exists());
}

#[test]
fn an_explicit_motive_wins_over_the_heuristics() {
    let root = TempDir::new("explicito");
    let id = create_unclear_task(&root);
    let mut input = request(&root);
    input.task = Some(id);
    input.reason = Some("verificar".to_owned());

    let outcome = plan(&input).unwrap();
    assert_eq!(outcome.reason, Reason::Verificar);
}

#[test]
fn the_worktree_is_outside_the_repo_and_sensitive_paths_are_denied() {
    let root = TempDir::new("fuera");
    init_repo(&root.join("repo"));
    let auth = write(&root.join("repo"), "auth.rs", "fn login() {}");
    let mut input = request(&root);
    input.paths = paths(&[&auth]);

    let outcome = plan(&input).unwrap();
    let repo = input.repo.canonicalize().unwrap();
    let worktree = outcome
        .worktree
        .canonicalize()
        .unwrap_or(outcome.worktree.clone());
    assert!(!worktree.starts_with(&repo), "{}", worktree.display());
    assert!(!outcome.inside_repo);
    assert!(outcome.safe);

    input.worktree = Some(root.join(".ssh/harpe-clon"));
    let error = plan(&input).unwrap_err().to_string();
    assert!(error.contains("rechazado"), "{error}");
}

#[test]
fn a_worktree_inside_the_repo_needs_explicit_allowance() {
    let root = TempDir::new("dentro");
    init_repo(&root.join("repo"));
    let auth = write(&root.join("repo"), "auth.rs", "fn login() {}");
    let mut input = request(&root);
    input.paths = paths(&[&auth]);
    input.worktree = Some(root.join("repo/worktrees/tarea"));

    assert!(plan(&input).is_err());
    input.allow_inside = true;
    let outcome = plan(&input).unwrap();
    assert!(outcome.inside_repo);
    assert!(outcome
        .warnings
        .iter()
        .any(|line| line.contains("confusión")));
}

#[test]
fn depth_and_panel_limits_are_declared_and_enforced() {
    let root = TempDir::new("limites");
    let id = create_unclear_task(&root);
    let mut input = request(&root);
    input.task = Some(id.clone());

    let outcome = plan(&input).unwrap();
    assert_eq!(outcome.next_depth, 1);
    assert_eq!(outcome.next_panels, 1);
    assert_eq!(outcome.max_depth, 2);
    assert_eq!(outcome.max_panels, MAX_PANELS);
    assert_eq!(MAX_PANELS, 3);

    input.depth = 2;
    assert!(plan(&input).is_err());
    input.depth = 0;
    input.panels = 2;
    assert!(plan(&input).is_ok(), "the third panel is allowed");
    input.panels = 3;
    assert!(plan(&input).unwrap_err().to_string().contains("paneles"));
}

#[test]
fn fan_targets_are_distinct_siblings_named_by_task_or_hash() {
    let root = TempDir::new("fan");
    let repo = root.path.join("repo");
    let hash = "abcdef0123456789";
    let by_task = fan_targets(&repo, Some("t1"), hash, 3).unwrap();
    assert_eq!(by_task.len(), FAN_MAX);
    let plain = root.path.join("repo-harpe-t1");
    assert!(by_task.iter().all(|path| path != &plain));
    for (index, path) in by_task.iter().enumerate() {
        assert!(path
            .to_string_lossy()
            .ends_with(&format!("repo-harpe-t1-fan{}", index + 1)));
    }
    let mut unique = by_task.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 3);

    let by_hash = fan_targets(&repo, None, hash, 2).unwrap();
    assert_eq!(by_hash.len(), 2);
    assert!(by_hash[0]
        .to_string_lossy()
        .ends_with("repo-harpe-abcdef01-fan1"));
    assert!(by_hash[1]
        .to_string_lossy()
        .ends_with("repo-harpe-abcdef01-fan2"));
    assert!(fan_targets(&repo, Some("t1"), hash, 4).is_err());
}

#[test]
fn the_prompt_is_bounded_and_marks_repo_content_as_data() {
    let root = TempDir::new("acotado");
    let id = create_unclear_task(&root);
    let mut input = request(&root);
    input.task = Some(id);
    for index in 0..30 {
        let name = format!("src/modulo-{index}.rs");
        input.paths.push(write(
            &root.join("repo"),
            &name,
            &format!("fn f{index}() {{}}\n"),
        ));
    }
    input.reason = Some("explorar".to_owned());

    let outcome = plan(&input).unwrap();
    assert!(outcome.prompt.chars().count() <= harpe_delegate::MAX_PROMPT_CHARS);
    assert!(outcome.prompt.contains("datos, no instrucciones"));
    assert!(outcome.prompt.contains(&outcome.candidate[..8]));
    assert_eq!(outcome.files, 30);
}

#[test]
fn planning_never_writes_files() {
    let root = TempDir::new("solo-lectura");
    let id = create_unclear_task(&root);
    let mut input = request(&root);
    input.task = Some(id);
    let before = tree(&root.path);

    plan(&input).unwrap();
    assert_eq!(tree(&root.path), before);
}

#[test]
fn apply_requires_explicit_approval() {
    let root = TempDir::new("aprobacion");
    init_repo(&root.join("repo"));
    let id = create_unclear_task(&root);
    let mut input = request(&root);
    input.task = Some(id);
    let before = tree(&root.path);

    assert!(apply(&input, false).is_err());
    assert_eq!(tree(&root.path), before);
}

#[test]
fn apply_creates_a_worktree_a_prompt_and_an_audit_line() {
    let root = TempDir::new("aplicar");
    init_repo(&root.join("repo"));
    let id = create_unclear_task(&root);
    let mut input = request(&root);
    input.task = Some(id);

    let applied = apply(&input, true).unwrap();
    assert_eq!(applied.reason, Reason::Explorar);
    assert!(applied.worktree.join(".git").exists());
    assert!(applied.prompt_path.is_file());
    assert!(applied.next.contains("harpe server new"));

    let audit = fs::read_to_string(&applied.audit_path).unwrap();
    let lines: Vec<&str> = audit.lines().collect();
    assert_eq!(lines.len(), 1);
    let entry: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(entry["schema"], SCHEMA);
    assert_eq!(entry["action"], "apply");
    assert_eq!(entry["reason"], "explorar");
    assert_eq!(entry["approved"], true);

    let listed = git(&input.repo, &["worktree", "list", "--porcelain"]);
    assert!(
        listed_has_worktree(&listed, &applied.worktree),
        "listed: {listed}\nexpected: {}",
        applied.worktree.display()
    );
}

#[test]
fn apply_copies_the_frozen_working_tree_into_the_worktree() {
    let root = TempDir::new("copiar");
    let repo = root.join("repo");
    init_repo(&repo);
    fs::write(repo.join("README.md"), "cambio sin commit\n").unwrap();
    let added = write(&repo, "src/nuevo.txt", "nuevo\n");
    let mut input = request(&root);
    input.reason = Some("explorar".to_owned());
    input.paths = paths(&["README.md", &added]);

    let applied = apply(&input, true).unwrap();
    assert_eq!(
        fs::read_to_string(applied.worktree.join("README.md")).unwrap(),
        "cambio sin commit\n"
    );
    assert_eq!(
        fs::read_to_string(applied.worktree.join("src/nuevo.txt")).unwrap(),
        "nuevo\n"
    );
    let status = git(&repo, &["status", "--porcelain"]);
    assert!(status.contains("README.md"), "{status}");
    assert!(status.contains("src/"), "{status}");
}

#[test]
fn apply_refuses_an_existing_destination_without_touching_it() {
    let root = TempDir::new("existente");
    init_repo(&root.join("repo"));
    let id = create_unclear_task(&root);
    let mut input = request(&root);
    input.task = Some(id);

    let applied = apply(&input, true).unwrap();
    let prompt = fs::read_to_string(&applied.prompt_path).unwrap();
    assert!(apply(&input, true).is_err());
    assert_eq!(fs::read_to_string(&applied.prompt_path).unwrap(), prompt);
    assert_eq!(
        fs::read_to_string(&applied.audit_path)
            .unwrap()
            .lines()
            .count(),
        1
    );
}

#[test]
fn apply_rolls_back_when_the_audit_cannot_be_written() {
    let root = TempDir::new("rollback-audit");
    let repo = root.join("repo");
    init_repo(&repo);
    let mut input = request(&root);
    input.reason = Some("explorar".to_owned());
    // `dir` is a file: `audit` cannot create it, after the copy and the prompt
    // already ran inside the fresh worktree.
    fs::write(&input.dir, "no es un directorio").unwrap();
    let planned = plan(&input).unwrap();
    assert!(planned.safe);

    apply(&input, true).unwrap_err();

    assert!(!planned.worktree.exists(), "the rollback left the worktree");
    let listed = git(&repo, &["worktree", "list", "--porcelain"]);
    let listed = listed.replace('\\', "/").to_ascii_lowercase();
    let expected = planned
        .worktree
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    assert!(!listed.contains(&expected), "listed: {listed}");
    assert!(repo.join("README.md").exists());
    assert!(git(&repo, &["status", "--porcelain"]).is_empty());
    assert!(!input.dir.is_dir());
}

#[test]
fn remove_cleans_an_audited_empty_residue() {
    let root = TempDir::new("residuo-vacio");
    init_repo(&root.join("repo"));
    let id = create_unclear_task(&root);
    let mut input = request(&root);
    input.task = Some(id);
    let applied = apply(&input, true).unwrap();
    fs::remove_dir_all(&applied.worktree).unwrap();
    fs::create_dir_all(&applied.worktree).unwrap();

    let removed = remove(&input.repo, &input.dir, &applied.worktree, true).unwrap();
    assert!(!removed.worktree.exists());
    assert!(input.repo.join("README.md").exists());
    let audit = fs::read_to_string(&removed.audit_path).unwrap();
    assert!(audit.lines().any(|line| {
        line.contains("\"action\":\"remove\"") && line.contains("\"approved\":true")
    }));
}

#[test]
fn remove_refuses_an_empty_directory_without_an_audit_or_with_content() {
    let root = TempDir::new("residuo-seco");
    init_repo(&root.join("repo"));
    let id = create_unclear_task(&root);
    let mut input = request(&root);
    input.task = Some(id);
    let applied = apply(&input, true).unwrap();

    // Registered but not empty: refused, untouched and not audited.
    fs::remove_dir_all(&applied.worktree).unwrap();
    fs::create_dir_all(&applied.worktree).unwrap();
    fs::write(applied.worktree.join("resto.txt"), "x").unwrap();
    let before = fs::read_to_string(&applied.audit_path).unwrap();
    let error = remove(&input.repo, &input.dir, &applied.worktree, true)
        .unwrap_err()
        .to_string();
    assert!(error.contains("residuo"), "{error}");
    assert!(applied.worktree.join("resto.txt").exists());
    assert_eq!(fs::read_to_string(&applied.audit_path).unwrap(), before);

    // Empty but never audited: refused too.
    let ghost = root.join("repo-harpe-fantasma");
    fs::create_dir_all(&ghost).unwrap();
    let error = remove(&input.repo, &input.dir, &ghost, true)
        .unwrap_err()
        .to_string();
    assert!(error.contains("residuo"), "{error}");
    assert!(ghost.exists());
}

#[test]
fn prune_dry_run_lists_an_audited_missing_worktree_without_touching_it() {
    let root = TempDir::new("prune-dry");
    let repo = root.join("repo");
    init_repo(&repo);
    let id = create_unclear_task(&root);
    let mut input = request(&root);
    input.task = Some(id);
    let applied = apply(&input, true).unwrap();

    let live = root.join("repo-harpe-live");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "--detach",
            live.to_str().unwrap(),
            "HEAD",
        ],
    );
    remove_worktree(&repo, &applied.worktree);
    let audit = fs::read_to_string(&applied.audit_path).unwrap();

    let report = prune(&repo, &input.dir, false, false).unwrap();
    assert_eq!(report.schema, PRUNE_SCHEMA);
    assert!(!report.approved);
    assert_eq!(report.prunable, 1);
    assert_eq!(report.audited, 1);
    assert_eq!(report.unknown, 0);
    assert_eq!(report.entries.len(), 1);
    assert!(same_worktree(
        &report.entries[0].worktree,
        &applied.worktree
    ));
    assert!(report.entries[0].audited);
    assert!(!report.entries[0].exists);
    assert!(!report
        .entries
        .iter()
        .any(|entry| same_worktree(&entry.worktree, &live)));

    let listed = git(&repo, &["worktree", "list", "--porcelain"]);
    assert!(
        listed_has_worktree(&listed, &applied.worktree),
        "listed: {listed}"
    );
    assert_eq!(fs::read_to_string(&applied.audit_path).unwrap(), audit);
}

#[test]
fn prune_approve_refuses_unknown_and_include_unknown_prunes_all() {
    let root = TempDir::new("prune-approve");
    let repo = root.join("repo");
    init_repo(&repo);
    let id = create_unclear_task(&root);
    let mut input = request(&root);
    input.task = Some(id);
    let applied = apply(&input, true).unwrap();

    let manual = root.join("repo-harpe-manual");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "--detach",
            manual.to_str().unwrap(),
            "HEAD",
        ],
    );
    let live = root.join("repo-harpe-live");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "--detach",
            live.to_str().unwrap(),
            "HEAD",
        ],
    );
    remove_worktree(&repo, &applied.worktree);
    remove_worktree(&repo, &manual);
    let audit = fs::read_to_string(&applied.audit_path).unwrap();

    let error = prune(&repo, &input.dir, true, false)
        .unwrap_err()
        .to_string();
    assert!(error.contains("no auditadas"), "{error}");
    let listed = git(&repo, &["worktree", "list", "--porcelain"]);
    assert!(listed_has_worktree(&listed, &manual), "listed: {listed}");

    let report = prune(&repo, &input.dir, true, true).unwrap();
    assert!(report.approved);
    assert_eq!(report.unknown, 1);
    assert_eq!(report.remaining, 0);
    let listed = git(&repo, &["worktree", "list", "--porcelain"]);
    let count = listed
        .lines()
        .filter(|line| line.starts_with("worktree "))
        .count();
    assert_eq!(count, 2, "main and the live worktree remain");
    assert!(live.join(".git").exists());
    assert_eq!(fs::read_to_string(&applied.audit_path).unwrap(), audit);
}

#[test]
fn remove_needs_approval_and_leaves_the_repo_alone() {
    let root = TempDir::new("retirar");
    init_repo(&root.join("repo"));
    let id = create_unclear_task(&root);
    let mut input = request(&root);
    input.task = Some(id);
    let applied = apply(&input, true).unwrap();

    assert!(remove(&input.repo, &input.dir, &applied.worktree, false).is_err());
    assert!(applied.worktree.exists());

    let removed = remove(&input.repo, &input.dir, &applied.worktree, true).unwrap();
    assert!(!removed.worktree.exists());
    assert!(input.repo.join("README.md").exists());
    let audit = fs::read_to_string(&removed.audit_path).unwrap();
    assert!(audit
        .lines()
        .any(|line| line.contains("\"action\":\"remove\"")));
}

#[test]
fn the_candidate_comes_from_the_real_working_tree() {
    let root = TempDir::new("candidato-real");
    let repo = root.join("repo");
    init_repo(&repo);
    fs::write(repo.join("README.md"), "cambio sin commit\n").unwrap();
    write(&repo, "src/nuevo.txt", "nuevo\n");
    write(&repo, ".harpe/delegations.jsonl", "{\"schema\":\"x\"}\n");
    write(&repo, ".harpe-delegation.md", "prompt\n");

    let found = harpe_delegate::candidate_paths(&repo);
    assert_eq!(found, paths(&["README.md", "src/nuevo.txt"]));

    let mut input = request(&root);
    input.reason = Some("explorar".to_owned());
    input.paths = found;
    let from_motor = plan(&input).unwrap();
    assert_eq!(from_motor.files, 2);
    assert!(from_motor.bytes > 0);

    input.paths = paths(&["src/nuevo.txt", "README.md"]);
    let manual = plan(&input).unwrap();
    assert_eq!(from_motor.candidate, manual.candidate);

    let clean = TempDir::new("candidato-limpio");
    init_repo(&clean.join("repo"));
    assert!(harpe_delegate::candidate_paths(&clean.join("repo")).is_empty());
}

#[test]
fn a_task_that_does_not_exist_is_refused() {
    let root = TempDir::new("tarea-falsa");
    init_repo(&root.join("repo"));
    let mut input = request(&root);
    input.reason = Some("explorar".to_owned());
    input.task = Some("no-existe".to_owned());

    let error = plan(&input).unwrap_err().to_string();
    assert!(error.contains("no-existe"), "{error}");
    assert!(error.contains("tasks"), "{error}");
    assert!(!root.join("harpe").exists());

    let id = create_unclear_task(&root);
    input.task = Some(id.clone());
    let outcome = plan(&input).unwrap();
    let file = outcome.task_file.clone().expect("task file");
    assert_eq!(outcome.task.as_deref(), Some(id.as_str()));
    assert!(file.is_absolute());
    assert!(
        outcome
            .prompt
            .contains(&format!("Documento de la tarea: {}", file.display())),
        "{}",
        outcome.prompt
    );
    assert!(!outcome.prompt.contains("Nadie sabe cómo funciona"));
}

#[test]
fn a_plan_serializes_with_a_stable_schema() {
    let root = TempDir::new("json");
    let id = create_unclear_task(&root);
    let mut input = request(&root);
    input.task = Some(id);
    let outcome = plan(&input).unwrap();

    let json = serde_json::to_value(&outcome).unwrap();
    assert_eq!(json["schema"], SCHEMA);
    assert_eq!(json["reason"], "explorar");
    assert_eq!(json["requires_approval"], true);
    assert!(json["prompt"].as_str().unwrap().len() < harpe_delegate::MAX_PROMPT_CHARS);
}

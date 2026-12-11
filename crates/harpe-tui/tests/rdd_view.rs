//! One RDD candidate per panel: sibling worktrees show and acknowledge their
//! own diff, a hidden tab asks for nothing and `e` never inherits a hash.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use harpe_profile::ProfileConfig;
use harpe_receipts::{candidate_paths, ChecksConfig};
use harpe_review::rdd::{self, AckRequest, FindingsCount, FreezeRequest};
use harpe_review::{Level, ReviewConfig};
use harpe_server::session::SessionInfo;
use harpe_tui::flow;
use harpe_tui::mux_run::{pane_prompt, steps_for};
use harpe_tui::review::{PanelReview, ReviewStatus, ReviewView};
use harpe_tui::workflow::observe_rdd;
use harpe_tui::workspaces::{parse_tab_spec, Workspaces};
use harpe_workflow::{next, NextKind, NextStep, WorkflowState};
use serde_json::Value;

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
            "harpe-rdd-view-{label}-{}-{nanos}",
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

fn init_repo(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("repo");
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "user.email", "harpe@example.test"]);
    git(&repo, &["config", "user.name", "Harpe Test"]);
    fs::write(repo.join("a.txt"), "uno\n").expect("a");
    fs::write(repo.join("b.txt"), "uno\n").expect("b");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "seed"]);
    repo
}

fn add_worktree(repo: &Path, target: &Path) -> PathBuf {
    let route = target.to_str().expect("utf-8 route");
    git(repo, &["worktree", "add", "--detach", route, "HEAD"]);
    target.to_path_buf()
}

fn hash8(candidate: &str) -> String {
    candidate.chars().take(8).collect()
}

fn write_receipt(dir: &Path, candidate: &str) {
    let receipts = dir.join("receipts");
    fs::create_dir_all(&receipts).expect("receipts");
    // The store contract: `<date>-<candidate12>-<rest>`, which is what lets
    // `for_candidate` find it without reading every receipt.
    let id = format!("2026-12-04-{}-{}", &candidate[..12], hash8(candidate));
    let body = serde_json::json!({
        "id": id,
        "date": "2026-12-04",
        "candidate": candidate,
        "verdict": "ok",
        "passed": 1,
        "failed": 0,
        "checks": []
    });
    fs::write(
        receipts.join(format!("{id}.json")),
        serde_json::to_string_pretty(&body).expect("json"),
    )
    .expect("receipt");
}

/// Freeze the worktree's own diff into the project `.harpe` and leave a
/// matching clean receipt there: the project owns the artifacts the mux reads.
fn freeze_and_receipt(worktree: &Path, dir: &Path) -> String {
    let paths = candidate_paths(worktree, &[]).expect("paths");
    assert!(!paths.is_empty(), "no candidate in {}", worktree.display());
    let frozen = rdd::freeze(
        dir,
        &FreezeRequest {
            repo: worktree.to_path_buf(),
            paths,
            config: ReviewConfig::load(dir).expect("review config"),
            checks: ChecksConfig {
                checks: Vec::new(),
                findings: Vec::new(),
            },
        },
        true,
    )
    .expect("freeze");
    write_receipt(dir, &frozen.candidate);
    frozen.candidate
}

fn ack(worktree: &Path, dir: &Path, candidate: &str) {
    let paths = candidate_paths(worktree, &[]).expect("paths");
    rdd::ack(
        dir,
        &AckRequest {
            repo: worktree.to_path_buf(),
            paths,
            config: ReviewConfig::load(dir).expect("review config"),
            candidate: candidate.to_owned(),
            findings: FindingsCount::default(),
            note: None,
        },
        true,
    )
    .expect("ack");
}

fn session(id: &str, worktree: Option<&Path>, repo: Option<&Path>) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        command: vec!["opencode".to_owned()],
        alive: true,
        cols: 80,
        rows: 24,
        state: "Working".to_owned(),
        needs_decision: false,
        lines: 0,
        bytes: 0,
        limit_lines: 10_000,
        pid: None,
        usage: Default::default(),
        delegated: worktree.is_some(),
        worktree: worktree.map(Path::to_path_buf),
        repo: repo.map(Path::to_path_buf),
        cwd: None,
        title: None,
        declared: None,
    }
}

fn ready(status: ReviewStatus) -> ReviewView {
    match status {
        ReviewStatus::Ready(view) => view,
        other => panic!("expected a ready review, got {other:?}"),
    }
}

fn row_for(
    id: &str,
    step: NextStep,
    candidate: &str,
    level: Level,
    lenses: usize,
    acknowledged: bool,
) -> flow::Row {
    flow::Row {
        id: id.to_owned(),
        label: id.to_owned(),
        state: step.state,
        step: Some(step),
        no_session: false,
        closed: false,
        profile_off: false,
        evidence: None,
        review: Some(flow::ReviewRow {
            candidate: candidate.to_owned(),
            level,
            lenses,
            ack: acknowledged,
            frozen: true,
        }),
        routing: None,
        browser: None,
    }
}

fn harpe(repo: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_harpe"))
        .current_dir(repo)
        .args(args)
        .output()
        .expect("harpe")
}

#[test]
fn sibling_worktrees_show_and_require_their_own_candidate() {
    let temp = TempDir::new("siblings");
    let repo = init_repo(&temp.path);
    let wt_a = add_worktree(&repo, &temp.path.join("repo-harpe-a"));
    let wt_b = add_worktree(&repo, &temp.path.join("repo-harpe-b"));
    fs::write(wt_a.join("a.txt"), "uno\ndos\n").expect("edit a");
    fs::write(wt_b.join("b.txt"), "uno\ndos\n").expect("edit b");

    let candidate_a = freeze_and_receipt(&wt_a, &repo.join(".harpe"));
    let candidate_b = freeze_and_receipt(&wt_b, &repo.join(".harpe"));
    assert_ne!(candidate_a, candidate_b, "different diffs hash differently");

    let dir = repo.join(".harpe");
    let config = ProfileConfig::default();
    let before_a = observe_rdd(&dir, &wt_a, &config.plan(Some("a")));
    let before_b = observe_rdd(&dir, &wt_b, &config.plan(Some("b")));
    assert_eq!(
        before_a.current_candidate.as_deref(),
        Some(candidate_a.as_str())
    );
    assert_eq!(
        before_b.current_candidate.as_deref(),
        Some(candidate_b.as_str())
    );
    assert!(!before_a.ack && !before_b.ack, "neither has an ack yet");
    assert_eq!(next(&before_a).label, "acusar", "A owns its ack");
    assert_eq!(next(&before_b).label, "acusar", "B still owns its own ack");

    ack(&wt_a, &dir, &candidate_a);
    let after_a = observe_rdd(&dir, &wt_a, &config.plan(Some("a")));
    assert!(after_a.ack, "A was acknowledged");
    assert_eq!(next(&after_a).kind, NextKind::Deliver);
    let after_b = observe_rdd(&dir, &wt_b, &config.plan(Some("b")));
    assert!(!after_b.ack, "A's ack never covers B");
    assert_eq!(next(&after_b).label, "acusar");

    let view_a = ready(harpe_tui::review::observe(&wt_a, &dir));
    let view_b = ready(harpe_tui::review::observe(&wt_b, &dir));
    assert_eq!(view_a.candidate, candidate_a);
    assert_eq!(view_b.candidate, candidate_b);

    let infos = HashMap::from([
        ("a".to_owned(), session("a", Some(&wt_a), Some(&repo))),
        ("b".to_owned(), session("b", Some(&wt_b), Some(&repo))),
    ]);
    let steps = HashMap::from([
        ("a".to_owned(), next(&after_a)),
        ("b".to_owned(), next(&after_b)),
    ]);
    let reviews = HashMap::from([
        (
            "a".to_owned(),
            flow::ReviewRow {
                candidate: candidate_a.clone(),
                level: view_a.level,
                lenses: view_a.lenses,
                ack: true,
                frozen: true,
            },
        ),
        (
            "b".to_owned(),
            flow::ReviewRow {
                candidate: candidate_b.clone(),
                level: view_b.level,
                lenses: view_b.lenses,
                ack: false,
                frozen: true,
            },
        ),
    ]);
    let tree = Workspaces::from_specs(vec![parse_tab_spec("repo/uno:a,b", 1).unwrap()]).unwrap();
    let rows = flow::rows(&tree, &infos, &steps, &reviews, None);
    let row_a = rows.iter().find(|row| row.id == "a").expect("row a");
    let row_b = rows.iter().find(|row| row.id == "b").expect("row b");

    let lines_a = flow::detail_lines(row_a, &after_a, "Working", "equilibrado", None, 76);
    let expected_a = format!(
        "candidato: {} · revisión: {} · lentes: {} · acuse: ok",
        hash8(&candidate_a),
        view_a.level.label(),
        view_a.lenses
    );
    assert!(lines_a.contains(&expected_a), "{lines_a:?}");
    assert!(!lines_a
        .iter()
        .any(|line| line.contains(&hash8(&candidate_b))));

    let lines_b = flow::detail_lines(row_b, &after_b, "Working", "equilibrado", None, 76);
    let expected_b = format!(
        "candidato: {} · revisión: {} · lentes: {} · acuse: pendiente",
        hash8(&candidate_b),
        view_b.level.label(),
        view_b.lenses
    );
    assert!(lines_b.contains(&expected_b), "{lines_b:?}");
    assert!(!lines_b
        .iter()
        .any(|line| line.contains(&hash8(&candidate_a))));

    for (row, inputs, width, ack) in [
        (row_a, &after_a, 62, "acuse: ok"),
        (row_b, &after_b, 60, "acuse: pendiente"),
    ] {
        let narrow = flow::detail_lines(row, inputs, "Working", "equilibrado", None, width);
        let line = narrow
            .iter()
            .find(|line| line.starts_with("candidato: "))
            .expect("review line");
        assert!(line.chars().count() <= width, "{width}: {line}");
        assert!(line.ends_with(ack), "{width}: {line}");
        assert!(!line.contains("lentes"), "{width}: {line}");
    }
}

#[test]
fn a_hidden_tab_does_not_ask_for_an_ack() {
    let temp = TempDir::new("hidden");
    let repo = init_repo(&temp.path);
    let wt_a = add_worktree(&repo, &temp.path.join("repo-harpe-a"));
    let wt_b = add_worktree(&repo, &temp.path.join("repo-harpe-b"));
    fs::write(wt_a.join("a.txt"), "uno\ndos\n").expect("edit a");
    let dir = repo.join(".harpe");
    freeze_and_receipt(&wt_a, &dir);

    let infos = HashMap::from([
        ("a".to_owned(), session("a", Some(&wt_a), Some(&repo))),
        ("b".to_owned(), session("b", Some(&wt_b), Some(&repo))),
    ]);
    let tree = Workspaces::from_specs(vec![
        parse_tab_spec("repo/uno:a", 1).unwrap(),
        parse_tab_spec("repo/dos:b", 2).unwrap(),
    ])
    .unwrap();
    let config = ProfileConfig::default();

    let steps = steps_for(
        &dir,
        &tree,
        &infos,
        Some(&config),
        &HashMap::new(),
        &mut PanelReview::default(),
        &repo,
        Instant::now(),
    );

    assert_eq!(steps["a"].label, "acusar", "the visible tab asks");
    assert_ne!(steps["b"].label, "acusar", "the hidden tab does not");
    assert_ne!(steps["b"].rule, "ack-required");

    let hidden = row_for(
        "b",
        steps["b"].clone(),
        &"b".repeat(64),
        Level::Pasivo,
        0,
        false,
    );
    let hidden_inputs = observe_rdd(&dir, &wt_b, &config.plan(Some("b")));
    let mut hidden_inputs = hidden_inputs;
    hidden_inputs.review_on = false;
    hidden_inputs.current_candidate = None;
    hidden_inputs.ack = false;
    let lines = flow::detail_lines(&hidden, &hidden_inputs, "Working", "equilibrado", None, 76);
    assert!(
        lines
            .iter()
            .any(|line| line == "candidato: — · revisión: off · acuse: no aplica"),
        "{lines:?}"
    );
}

#[test]
fn a_delegate_prompt_uses_its_worktree_candidate() {
    let temp = TempDir::new("prompt");
    let repo = init_repo(&temp.path);
    let wt = add_worktree(&repo, &temp.path.join("repo-harpe-a"));
    fs::write(wt.join("a.txt"), "uno\ndel worktree\n").expect("edit worktree");
    fs::write(repo.join("a.txt"), "uno\ndel mux\n").expect("edit mux");

    let dir = repo.join(".harpe");
    fs::create_dir_all(&dir).expect("dir");
    fs::write(
        dir.join("review-findings.json"),
        r#"{
            "schema": "harpe-review-findings/v1",
            "findings": [
                {"lens":"general","severity":"bajo","file":"a.txt","note":"nota"}
            ]
        }"#,
    )
    .expect("findings");

    let infos = HashMap::from([(
        "delegado".to_owned(),
        session("delegado", Some(&wt), Some(&repo)),
    )]);
    let view_wt = ready(harpe_tui::review::observe(&wt, &dir));
    let view_mux = ready(harpe_tui::review::observe(&repo, &dir));
    assert_ne!(view_wt.candidate, view_mux.candidate);

    let prompt = pane_prompt(
        &dir,
        "delegado",
        &infos,
        Some(&ProfileConfig::default()),
        None,
        &repo,
    );
    assert!(
        prompt.contains(&format!("candidato {}", hash8(&view_wt.candidate))),
        "{prompt}"
    );
    assert!(!prompt.contains(&hash8(&view_mux.candidate)), "{prompt}");
}

#[test]
fn a_cli_ack_turns_the_panel_from_pending_to_ok() {
    let temp = TempDir::new("cli-ack");
    let repo = init_repo(&temp.path);
    fs::write(repo.join("a.txt"), "uno\ndos\n").expect("edit");

    let output = harpe(&repo, &["review", "freeze", "--approve"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let frozen: Value = serde_json::from_slice(&output.stdout).expect("json");
    let candidate = frozen["candidate"].as_str().expect("hash").to_owned();
    let dir = repo.join(".harpe");
    write_receipt(&dir, &candidate);

    let plan = ProfileConfig::default().plan(None);
    let before = observe_rdd(&dir, &repo, &plan);
    assert_eq!(next(&before).label, "acusar");
    let view = ready(harpe_tui::review::observe(&repo, &dir));

    let pending = row_for(
        "a",
        next(&before),
        &candidate,
        view.level,
        view.lenses,
        false,
    );
    let pending_lines = flow::detail_lines(&pending, &before, "Working", "equilibrado", None, 76);
    assert!(
        pending_lines
            .iter()
            .any(|line| line.contains("acuse: pendiente")),
        "{pending_lines:?}"
    );

    let output = harpe(
        &repo,
        &["review", "ack", "--candidate", &candidate, "--approve"],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let after = observe_rdd(&dir, &repo, &plan);
    assert!(after.ack, "the CLI ack is visible to the panel");
    let step = next(&after);
    assert_eq!(step.kind, NextKind::Deliver);
    assert_eq!(step.state, WorkflowState::Ready);

    let acknowledged = row_for("a", step, &candidate, view.level, view.lenses, true);
    let acknowledged_lines =
        flow::detail_lines(&acknowledged, &after, "Working", "equilibrado", None, 76);
    assert!(
        acknowledged_lines
            .iter()
            .any(|line| line.contains("acuse: ok")),
        "{acknowledged_lines:?}"
    );
}

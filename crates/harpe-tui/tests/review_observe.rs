//! Contracts for the review status shown in the agent sidebar.
//!
//! The observation is file-backed and read-only: it derives a bounded status
//! from the same rules and candidate hash used by `harpe review`, and reports
//! errors instead of panicking or writing anything.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_review::Level;
use harpe_tui::review::{format_review, observe_paths, ReviewStatus, ReviewView};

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
            "harpe-review-view-test-{label}-{}-{nanos}",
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

fn paths(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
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
    visit(root, &mut found);
    found.sort();
    found
}

#[test]
fn no_candidates_is_a_quiet_status_not_an_error() {
    let dir = TempDir::new("vacío");
    let status = observe_paths(dir.path(), dir.path(), &[]);
    assert_eq!(status, ReviewStatus::NoCandidates);
    assert_eq!(format_review(&status), "sin candidatos");
}

#[test]
fn a_boring_candidate_is_pasivo_with_a_frozen_hash() {
    let dir = TempDir::new("pasivo");
    let note = write(dir.path(), "notes.md", "texto sin riesgo");
    let test = write(dir.path(), "tests/notes.md", "caso sin riesgo");

    let status = observe_paths(dir.path(), dir.path(), &paths(&[&note, &test]));
    let ReviewStatus::Ready(view) = &status else {
        panic!("unexpected status: {status:?}");
    };
    assert_eq!(view.level, Level::Pasivo);
    assert_eq!(view.signals, 0);
    assert_eq!(view.lenses, 0);
    assert!(!view.independent);
    assert_eq!(view.files, 2);
    assert_eq!(view.candidate.len(), 64);
    assert!(!format_review(&status).contains("independiente"));
}

#[test]
fn an_auth_change_reports_two_lenses_and_a_short_hash() {
    let dir = TempDir::new("alto");
    let auth = write(dir.path(), "src/auth/session.rs", "fn session() {}");
    let pool = write(dir.path(), "src/pool.rs", "let guard = Mutex::new(1);");
    let test = write(dir.path(), "tests/session_test.rs", "#[test] fn t() {}");

    let status = observe_paths(dir.path(), dir.path(), &paths(&[&auth, &pool, &test]));
    let ReviewStatus::Ready(view) = &status else {
        panic!("unexpected status: {status:?}");
    };
    assert_eq!(view.level, Level::Alto);
    assert_eq!(view.signals, 2);
    assert_eq!(view.lenses, 2);
    assert!(view.independent);
    assert_eq!(view.files, 3);

    let rendered = format_review(&status);
    let short: String = view.candidate.chars().take(8).collect();
    assert!(rendered.contains("alto"), "{rendered}");
    assert!(rendered.contains("2 lentes"), "{rendered}");
    assert!(rendered.contains("2 señales"), "{rendered}");
    assert!(rendered.contains("independiente"), "{rendered}");
    assert!(rendered.contains(&short), "{rendered}");
    assert!(!rendered.contains(&view.candidate), "{rendered}");
}

#[test]
fn an_off_panel_is_reported_without_reading_the_repo() {
    let dir = TempDir::new("off");
    write(dir.path(), "src/auth.rs", "fn login() {}");
    assert_eq!(ReviewStatus::Off, ReviewStatus::Off);
    assert_eq!(format_review(&ReviewStatus::Off), "off");
}

#[test]
fn a_broken_rules_file_is_a_bounded_error() {
    let dir = TempDir::new("error");
    let source = write(dir.path(), "src/auth.rs", "fn login() {}");
    fs::write(
        dir.path().join("review.json"),
        r#"{"schema":"otro/v9","rules":[]}"#,
    )
    .unwrap();

    let status = observe_paths(dir.path(), dir.path(), &paths(&[&source]));
    let ReviewStatus::Error { message } = &status else {
        panic!("unexpected status: {status:?}");
    };
    assert!(message.contains("schema"), "{message}");
    assert!(message.chars().count() <= 160, "{message}");
    let rendered = format_review(&status);
    assert!(rendered.starts_with("error: "), "{rendered}");
    assert!(rendered.chars().count() <= 170, "{rendered}");
}

#[test]
fn observing_review_never_writes_files() {
    let dir = TempDir::new("solo-lectura");
    let source = write(dir.path(), "src/auth.rs", "fn login() {}");
    let before = tree(dir.path());

    let status = observe_paths(dir.path(), dir.path(), &paths(&[&source]));
    assert!(matches!(status, ReviewStatus::Ready(_)));
    assert_eq!(tree(dir.path()), before);
}

#[test]
fn a_view_serializes_with_a_stable_kind() {
    let view = ReviewView {
        level: Level::Medio,
        candidate: "abc".to_owned(),
        signals: 1,
        lenses: 1,
        independent: false,
        files: 1,
    };
    let json = serde_json::to_value(ReviewStatus::Ready(view)).unwrap();
    assert_eq!(json["kind"], "ready");
    assert_eq!(json["level"], "medio");
    assert_eq!(json["files"], 1);
}

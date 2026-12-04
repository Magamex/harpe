//! Every client-side write goes through the same repository guard before it
//! creates a directory, and leaves a backup on the second write.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_tui::diff::{DiffLine, DiffView};
use harpe_tui::diff_annotations::{Annotations, PanelRef, Slot};
use harpe_tui::mux_run::write_annotations;
use harpe_tui::output::{write_raw_log, Window};
use harpe_tui::relay;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("harpe-guarded-{label}-{nanos}"));
        fs::create_dir_all(&path).expect("temp");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn window(text: &str) -> Window {
    Window {
        lines: vec![text.to_owned()],
        first: 0,
        truncated: false,
    }
}

fn view(dir: &Path) -> DiffView {
    DiffView {
        dir: dir.to_path_buf(),
        files: Vec::new(),
        notes: Vec::new(),
        truncated: false,
    }
}

fn panel(dir: &Path) -> PanelRef {
    PanelRef {
        label: "panel".to_owned(),
        id: "3f9a1c02-aaaa".to_owned(),
        dir: dir.to_path_buf(),
    }
}

fn notes(dir: &Path) -> Annotations {
    let mut notes = Annotations::default();
    notes
        .put(
            Slot {
                dir: dir.to_path_buf(),
                path: "a.txt".to_owned(),
                kind: DiffLine::Add,
                text: "+uno".to_owned(),
                occurrence: 1,
                index: 0,
                file_line: Some(1),
            },
            "nota",
        )
        .expect("note");
    notes
}

#[cfg(windows)]
fn make_dir_link(link: &Path, target: &Path) -> bool {
    std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(unix)]
fn make_dir_link(link: &Path, target: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[test]
fn raw_log_writes_inside_and_backs_up_the_second() {
    let root = TempDir::new("raw");
    let profile = root.path.join(".harpe");
    let repo = root.path.as_path();

    let first = write_raw_log(repo, &profile, Some("abcdef01"), &window("primera"))
        .expect("first")
        .expect("path");
    assert_eq!(first, profile.join("logs/abcdef01.log"));
    assert_eq!(fs::read_to_string(&first).unwrap(), "primera");

    write_raw_log(repo, &profile, Some("abcdef01"), &window("segunda")).expect("second");
    let backup = first.with_file_name("abcdef01.log.harpe-backup");
    assert_eq!(fs::read_to_string(&backup).unwrap(), "primera");
    assert_eq!(fs::read_to_string(&first).unwrap(), "segunda");
}

#[test]
fn relay_writes_inside_and_backs_up_the_second() {
    let root = TempDir::new("relay");
    let profile = root.path.join(".harpe");
    let repo = root.path.as_path();

    let first = relay::write(repo, &profile, "3f9a1c02-aaaa", "primera").expect("first");
    assert_eq!(first, profile.join("handoffs/3f9a1c02.md"));
    relay::write(repo, &profile, "3f9a1c02-aaaa", "segunda").expect("second");

    let backup = first.with_file_name("3f9a1c02.md.harpe-backup");
    assert_eq!(fs::read_to_string(&backup).unwrap(), "primera");
    assert_eq!(fs::read_to_string(&first).unwrap(), "segunda");
}

#[test]
fn annotations_write_inside_and_back_up_the_second() {
    let root = TempDir::new("annotations");
    let profile = root.path.join(".harpe");
    let repo = root.path.as_path();
    let view = view(repo);
    let panel = panel(repo);
    let notes = notes(repo);

    let first = write_annotations(repo, &profile, &view, &panel, &notes).expect("first");
    assert_eq!(first, profile.join("annotations/3f9a1c02.md"));
    let first_text = fs::read_to_string(&first).unwrap();
    write_annotations(repo, &profile, &view, &panel, &notes).expect("second");

    let backup = first.with_file_name("3f9a1c02.md.harpe-backup");
    assert_eq!(fs::read_to_string(backup).unwrap(), first_text);
}

#[test]
fn a_profile_outside_the_repo_is_rejected_before_creating_directories() {
    let repo = TempDir::new("outside-repo");
    let elsewhere = TempDir::new("outside-profile");
    let profile = elsewhere.path.join(".harpe");
    let root = repo.path.as_path();

    let raw = write_raw_log(root, &profile, Some("abcdef01"), &window("x")).unwrap_err();
    assert!(raw.contains("fuera del repositorio"), "{raw}");
    let rel = relay::write(root, &profile, "3f9a1c02", "x").unwrap_err();
    assert!(rel.contains("fuera del repositorio"), "{rel}");
    let ann =
        write_annotations(root, &profile, &view(root), &panel(root), &notes(root)).unwrap_err();
    assert!(ann.contains("fuera del repositorio"), "{ann}");

    assert!(
        !profile.exists(),
        "the guard must run before create_dir_all"
    );
}

#[test]
fn a_junction_profile_never_creates_anything_outside() {
    let root = TempDir::new("junction-repo");
    let outside = TempDir::new("junction-target");
    if !make_dir_link(&root.path.join(".harpe"), &outside.path) {
        eprintln!("skip: no se pudo crear el enlace de directorio");
        return;
    }
    let profile = root.path.join(".harpe");
    let repo = root.path.as_path();

    let raw = write_raw_log(repo, &profile, Some("abcdef01"), &window("x")).unwrap_err();
    assert!(raw.contains("fuera del repositorio"), "{raw}");
    let rel = relay::write(repo, &profile, "3f9a1c02", "x").unwrap_err();
    assert!(rel.contains("fuera del repositorio"), "{rel}");
    let ann =
        write_annotations(repo, &profile, &view(repo), &panel(repo), &notes(repo)).unwrap_err();
    assert!(ann.contains("fuera del repositorio"), "{ann}");

    let entries: Vec<_> = fs::read_dir(&outside.path)
        .expect("outside listing")
        .collect();
    assert!(entries.is_empty(), "the junction target must stay empty");
}

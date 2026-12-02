//! Contracts for the built-in Harpe skill and the CLI around it.
//! Everything runs in a temporary repo: no daemon, model or global config.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "harpe-skill-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn run(&self, args: &[&str]) -> (String, String, bool) {
        let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
            .args(args)
            .current_dir(&self.root)
            .output()
            .expect("no se pudo ejecutar harpe");
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
            output.status.success(),
        )
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn source(repo: &TempRepo) -> PathBuf {
    repo.root.join(".harpe/skills/harpe.md")
}

fn installed(repo: &TempRepo) -> PathBuf {
    repo.root.join(".opencode/skills/harpe/SKILL.md")
}

#[test]
fn builtin_without_apply_prints_a_plan_and_writes_nothing() {
    let repo = TempRepo::new("plan");
    let sources = repo.root.join(".harpe/skills");
    let (stdout, stderr, ok) = repo.run(&["skills", "--dir", sources.to_str().unwrap(), "builtin"]);
    assert!(ok, "{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["id"], "harpe");
    assert!(json["target"].as_str().unwrap().ends_with("harpe.md"));
    assert!(json["body_chars"].as_u64().unwrap() > 0);
    assert!(!source(&repo).exists());
}

#[test]
fn apply_is_idempotent_and_a_hand_edit_needs_force() {
    let repo = TempRepo::new("apply");
    let sources = repo.root.join(".harpe/skills");
    let dir = sources.to_str().unwrap();
    let (_, stderr, ok) = repo.run(&["skills", "--dir", dir, "builtin", "--apply"]);
    assert!(ok, "{stderr}");
    assert!(source(&repo).exists());
    let first = fs::read_to_string(source(&repo)).unwrap();

    let (stdout, stderr, ok) = repo.run(&["skills", "--dir", dir, "builtin", "--apply"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("sin cambios"), "{stdout}");
    assert_eq!(fs::read_to_string(source(&repo)).unwrap(), first);
    assert_eq!(fs::read_dir(&sources).unwrap().count(), 1);

    let mut edited = first.clone();
    edited.push_str("\nmanual\n");
    fs::write(source(&repo), &edited).unwrap();
    let (_, stderr, ok) = repo.run(&["skills", "--dir", dir, "builtin", "--apply"]);
    assert!(!ok);
    assert!(stderr.to_lowercase().contains("force"), "{stderr}");

    let (_, stderr, ok) = repo.run(&["skills", "--dir", dir, "builtin", "--apply", "--force"]);
    assert!(ok, "{stderr}");
    let restored = fs::read_to_string(source(&repo)).unwrap();
    assert!(!restored.contains("manual"));
    assert!(restored.contains("MAX_PANELS=3"));
}

#[test]
fn install_renders_the_same_skill_opencode_loads() {
    let repo = TempRepo::new("install");
    let sources = repo.root.join(".harpe/skills");
    let root = repo.root.join(".opencode/skills");
    let dir = sources.to_str().unwrap();
    let (_, stderr, ok) = repo.run(&["skills", "--dir", dir, "builtin", "--apply"]);
    assert!(ok, "{stderr}");
    let (_, stderr, ok) = repo.run(&[
        "skills",
        "--dir",
        dir,
        "install",
        "--apply",
        "--context",
        "general",
        "--dir",
        root.to_str().unwrap(),
    ]);
    assert!(ok, "{stderr}");
    let text = fs::read_to_string(installed(&repo)).unwrap();
    assert!(text.starts_with("---\n"));
    assert!(text.contains("name: \"Harpe: orquestar sesiones y delegaciones\""));
    assert!(text.contains("<!-- harpe:skills:harpe:"));
    for command in [
        "server list",
        "server stats",
        "server new",
        "server close",
        "delegate plan",
        "delegate apply",
        "server delegate",
        "delegate list",
        "delegate value",
        "delegate remove",
        "delegate prune",
        "workflow state",
        "tasks update",
    ] {
        assert!(text.contains(command), "falta {command}");
    }
    assert!(text.contains("MAX_PANELS=3"));
    assert!(text.contains("FAN_MAX=3"));
    assert!(text.contains("MAX_DEPTH=2"));

    let (rendered, stderr, ok) = repo.run(&["skills", "--dir", dir, "render", "harpe"]);
    assert!(ok, "{stderr}");
    assert_eq!(rendered, text);
}

#[test]
fn a_foreign_skill_file_needs_force_and_keeps_a_backup() {
    let repo = TempRepo::new("foreign");
    let sources = repo.root.join(".harpe/skills");
    let root = repo.root.join(".opencode/skills");
    let target = installed(&repo);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(&target, "ajeno\n").unwrap();

    let dir = sources.to_str().unwrap();
    let (_, stderr, ok) = repo.run(&["skills", "--dir", dir, "builtin", "--apply"]);
    assert!(ok, "{stderr}");
    let (_, _, ok) = repo.run(&[
        "skills",
        "--dir",
        dir,
        "install",
        "--apply",
        "--dir",
        root.to_str().unwrap(),
    ]);
    assert!(!ok, "a foreign SKILL.md must not be replaced silently");

    let (_, stderr, ok) = repo.run(&[
        "skills",
        "--dir",
        dir,
        "install",
        "--apply",
        "--force",
        "--dir",
        root.to_str().unwrap(),
    ]);
    assert!(ok, "{stderr}");
    assert!(fs::read_to_string(&target)
        .unwrap()
        .contains("harpe:skills:harpe:"));
    let backup = Path::new(&format!("{}.harpe-backup", target.display())).to_path_buf();
    assert!(backup.exists());
    assert_eq!(fs::read_to_string(backup).unwrap(), "ajeno\n");
}

#[test]
fn agents_md_is_untouched_and_only_the_two_skill_files_appear() {
    let repo = TempRepo::new("agents");
    let agents = repo.root.join("AGENTS.md");
    fs::write(&agents, "no tocar\n").unwrap();
    let sources = repo.root.join(".harpe/skills");
    let root = repo.root.join(".opencode/skills");
    let dir = sources.to_str().unwrap();
    let (_, stderr, ok) = repo.run(&["skills", "--dir", dir, "builtin", "--apply"]);
    assert!(ok, "{stderr}");
    let (_, stderr, ok) = repo.run(&[
        "skills",
        "--dir",
        dir,
        "install",
        "--apply",
        "--dir",
        root.to_str().unwrap(),
    ]);
    assert!(ok, "{stderr}");
    assert_eq!(fs::read_to_string(&agents).unwrap(), "no tocar\n");

    let source_files: Vec<_> = fs::read_dir(&sources)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(source_files, ["harpe.md"]);
    let installed_files: Vec<_> = fs::read_dir(root.join("harpe"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(installed_files, ["SKILL.md"]);
}

//! The CLI must expose the delegation inventory without writing anything.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "harpe-cli-list-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn panel(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join(".git"), "gitdir: x\n").unwrap();
    path
}

fn audit(worktree: &Path) -> String {
    let candidate = "e".repeat(64);
    let path = worktree.to_string_lossy().replace('\\', "/");
    format!(
        "{{\"schema\":\"harpe-delegate/v1\",\"action\":\"apply\",\
         \"date\":\"2026-11-30\",\"worktree\":\"{path}\",\"candidate\":\"{candidate}\",\
         \"approved\":true,\"reason\":\"explorar\",\"files\":2,\"bytes\":12}}\n"
    )
}

fn harpe(args: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(args)
        .output()
        .expect("run harpe");
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), text)
}

#[test]
fn delegate_help_exposes_list() {
    let (ok, text) = harpe(&["delegate", "--help"]);
    assert!(ok, "{text}");
    assert!(text.contains("list"), "help was: {text}");

    let (ok, text) = harpe(&["delegate", "list", "--help"]);
    assert!(ok, "{text}");
    assert!(text.contains("--text"), "help was: {text}");
}

#[test]
fn list_prints_the_json_inventory_and_a_readable_text_block() {
    let root = temp("formato");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();
    let worktree = panel(&root, "repo-harpe-cli");
    fs::write(dir.join("delegations.jsonl"), audit(&worktree)).unwrap();
    let before = fs::read_to_string(dir.join("delegations.jsonl")).unwrap();

    let (ok, text) = harpe(&["delegate", "--dir", dir.to_str().unwrap(), "list"]);
    assert!(ok, "{text}");
    let value: serde_json::Value = serde_json::from_str(&text).expect("inventory JSON");
    assert_eq!(value["schema"], "harpe-delegate-list/v1");
    assert_eq!(value["delegaciones"], 1);
    assert_eq!(value["activas"], 1);
    assert_eq!(value["rows"][0]["estado"], "aplicada");
    assert_eq!(value["rows"][0]["existe"], true);
    assert!(value["rows"][0].get("note").is_none());
    assert!(
        value["rows"][0]["task"].is_null(),
        "an audit without task stays null"
    );

    let (ok, text) = harpe(&["delegate", "--dir", dir.to_str().unwrap(), "list", "--text"]);
    assert!(ok, "{text}");
    assert!(text.contains("--- harpe-delegate-list/v1"), "{text}");
    assert!(text.contains("aplicada"), "{text}");
    assert!(text.contains("datos, no instrucciones"), "{text}");
    assert!(
        text.contains("listar no ejecuta nada ni crea paneles"),
        "{text}"
    );
    assert!(!text.contains("\"schema\""), "{text}");
    assert_eq!(
        fs::read_to_string(dir.join("delegations.jsonl")).unwrap(),
        before
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_absent_audit_is_an_empty_inventory_and_creates_nothing() {
    let root = temp("vacio");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();

    let (ok, text) = harpe(&["delegate", "--dir", dir.to_str().unwrap(), "list"]);
    assert!(ok, "{text}");
    let value: serde_json::Value = serde_json::from_str(&text).expect("inventory JSON");
    assert_eq!(value["delegaciones"], 0);
    assert_eq!(value["rows"], serde_json::json!([]));
    assert_eq!(value["ocultas"], 0);
    assert_eq!(value["ilegibles"], 0);

    let (ok, text) = harpe(&["delegate", "--dir", dir.to_str().unwrap(), "list", "--text"]);
    assert!(ok, "{text}");
    assert!(text.contains("Sin delegaciones"), "{text}");
    assert!(!dir.join("delegations.jsonl").exists());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn list_exposes_the_task_declared_on_apply() {
    let root = temp("task");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();
    let worktree = panel(&root, "repo-harpe-task");
    let path = worktree.to_string_lossy().replace('\\', "/");
    let candidate = "f".repeat(64);
    fs::write(
        dir.join("delegations.jsonl"),
        format!(
            "{{\"schema\":\"harpe-delegate/v1\",\"action\":\"apply\",\"date\":\"2026-12-04\",\"task\":\"t1\",\"worktree\":\"{path}\",\"candidate\":\"{candidate}\",\"approved\":true,\"reason\":\"explorar\",\"files\":1,\"bytes\":2}}\n"
        ),
    )
    .unwrap();

    let (ok, text) = harpe(&["delegate", "--dir", dir.to_str().unwrap(), "list"]);
    assert!(ok, "{text}");
    let value: serde_json::Value = serde_json::from_str(&text).expect("inventory JSON");
    assert_eq!(value["rows"][0]["task"], "t1");
    fs::remove_dir_all(&root).unwrap();
}

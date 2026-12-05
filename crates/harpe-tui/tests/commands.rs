//! Saved commands: validation/render, CLI writes and the web list.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_tui::commands::{self, CommandDef, Doc, Variable, SCHEMA};
use harpe_tui::serve::state::{self, Caches, Deadline};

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
            "harpe-commands-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(path.join(".harpe")).expect("temp");
        Self { path }
    }

    fn dir(&self) -> PathBuf {
        self.path.join(".harpe")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn harpe(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_harpe"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("harpe")
}

fn command(id: &str, text: &str, variable: Variable) -> CommandDef {
    CommandDef {
        id: id.to_owned(),
        name: "Correr".to_owned(),
        command: text.to_owned(),
        description: String::new(),
        variables: vec![variable],
    }
}

fn variable(name: &str, required: bool, default: &str) -> Variable {
    Variable {
        name: name.to_owned(),
        required,
        default: default.to_owned(),
    }
}

#[test]
fn missing_file_is_empty_and_broken_file_is_an_error() {
    let temp = TempDir::new("load");
    assert!(commands::load(&temp.dir()).unwrap().commands.is_empty());
    fs::write(temp.dir().join("commands.json"), "{").expect("write");
    assert!(commands::load(&temp.dir()).is_err());
}

#[test]
fn validation_rejects_unused_undeclared_and_secret_commands() {
    assert!(command(
        "tests",
        "cargo test {filtro}",
        variable("filtro", false, "")
    )
    .clone()
    .validate_public()
    .is_ok());
    assert!(command("tests", "x", variable("filtro", false, ""))
        .validate_public()
        .is_err());
    assert!(command("tests", "x {otro}", variable("filtro", false, ""))
        .validate_public()
        .is_err());
    assert!(
        command("Tests", "x {filtro}", variable("filtro", false, ""))
            .validate_public()
            .is_err()
    );
    let secret = command("tests", "x {filtro}", variable("filtro", false, ""));
    let mut doc = Doc {
        schema: SCHEMA.to_owned(),
        commands: vec![secret],
    };
    assert!(commands::validate(&doc).is_ok());
    doc.commands[0].name = "sk-super-secret".to_owned();
    assert!(commands::validate(&doc).is_err());
}

#[test]
fn render_honours_defaults_required_and_control_characters() {
    let cmd = command("tests", "cargo test {filtro}", variable("filtro", true, ""));
    assert!(commands::render(&cmd, &HashMap::new()).is_err());
    let vars = HashMap::from([("filtro".to_owned(), "web".to_owned())]);
    assert_eq!(commands::render(&cmd, &vars).unwrap(), "cargo test web");
    let mut optional = cmd.clone();
    optional.variables[0].required = false;
    optional.variables[0].default = "all".to_owned();
    assert_eq!(
        commands::render(&optional, &HashMap::new()).unwrap(),
        "cargo test all"
    );
    let bad = HashMap::from([("filtro".to_owned(), "a\nb".to_owned())]);
    assert!(commands::render(&optional, &bad).is_err());
}

#[test]
fn cli_add_list_show_and_remove_round_trip() {
    let temp = TempDir::new("cli");
    let repo = temp.path.to_string_lossy().into_owned();
    let dir = temp.dir().to_string_lossy().into_owned();
    let output = harpe(
        &temp.path,
        &[
            "commands",
            "--repo",
            &repo,
            "--dir",
            &dir,
            "add",
            "--id",
            "tests",
            "--name",
            "Correr tests",
            "--command",
            "cargo test {filtro}",
            "--var",
            "filtro=web",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(temp.dir().join("commands.json").exists());

    let duplicate = harpe(
        &temp.path,
        &[
            "commands",
            "--repo",
            &repo,
            "--dir",
            &dir,
            "add",
            "--id",
            "tests",
            "--name",
            "Otro",
            "--command",
            "cargo test {filtro}",
            "--var",
            "filtro=web",
        ],
    );
    assert!(!duplicate.status.success());

    let listed = harpe(&temp.path, &["commands", "--dir", &dir, "list", "--json"]);
    assert!(listed.status.success());
    let value: serde_json::Value = serde_json::from_slice(&listed.stdout).expect("json");
    assert_eq!(value["commands"][0]["id"], "tests");
    assert_eq!(value["commands"][0]["command"], "cargo test {filtro}");

    let text = harpe(&temp.path, &["commands", "--dir", &dir, "list"]);
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(text.contains("Correr tests"), "{text}");
    assert!(
        !text.contains("cargo test"),
        "plain list hides the command: {text}"
    );

    let shown = harpe(
        &temp.path,
        &["commands", "--dir", &dir, "show", "tests", "--json"],
    );
    assert!(shown.status.success());
    assert!(String::from_utf8_lossy(&shown.stdout).contains("cargo test {filtro}"));

    let removed = harpe(
        &temp.path,
        &[
            "commands", "--repo", &repo, "--dir", &dir, "remove", "tests",
        ],
    );
    assert!(removed.status.success());
    assert!(commands::load(&temp.dir()).unwrap().commands.is_empty());
}

#[test]
fn a_malformed_file_is_not_overwritten_by_the_cli() {
    let temp = TempDir::new("broken");
    let repo = temp.path.to_string_lossy().into_owned();
    let dir = temp.dir().to_string_lossy().into_owned();
    let target = temp.dir().join("commands.json");
    fs::write(&target, "{ roto").expect("write");
    let before = fs::read_to_string(&target).expect("before");
    let output = harpe(
        &temp.path,
        &[
            "commands",
            "--repo",
            &repo,
            "--dir",
            &dir,
            "add",
            "--id",
            "tests",
            "--name",
            "Tests",
            "--command",
            "echo hola",
        ],
    );
    assert!(!output.status.success());
    assert_eq!(fs::read_to_string(&target).unwrap(), before);
}

#[test]
fn state_lists_commands_without_the_command_text() {
    let temp = TempDir::new("state");
    let doc = Doc {
        schema: SCHEMA.to_owned(),
        commands: vec![CommandDef {
            id: "tests".to_owned(),
            name: "Correr tests".to_owned(),
            command: "echo MUY_SECRETO".to_owned(),
            description: "suite".to_owned(),
            variables: Vec::new(),
        }],
    };
    commands::write(&temp.path, &temp.dir(), &doc).expect("write");
    let now = std::time::Instant::now();
    let state = state::build_with(
        &temp.dir(),
        &temp.path,
        &[],
        None,
        &mut Caches::default(),
        now,
        Deadline::from(now + std::time::Duration::from_secs(60)),
    );
    assert_eq!(state.commands.len(), 1);
    assert!(state.commands_error.is_none());
    let text = serde_json::to_string(&state).expect("json");
    assert!(text.contains("Correr tests"), "{text}");
    assert!(!text.contains("MUY_SECRETO"), "{text}");
}

#[test]
fn a_second_write_leaves_a_backup() {
    let temp = TempDir::new("backup");
    let repo = temp.path.to_string_lossy().into_owned();
    let dir = temp.dir().to_string_lossy().into_owned();
    for (id, command) in [("uno", "echo uno"), ("dos", "echo dos")] {
        let output = harpe(
            &temp.path,
            &[
                "commands",
                "--repo",
                &repo,
                "--dir",
                &dir,
                "add",
                "--id",
                id,
                "--name",
                id,
                "--command",
                command,
            ],
        );
        assert!(output.status.success());
    }
    assert!(temp.dir().join("commands.json.harpe-backup").exists());
}

/// Small shim so the test can reuse the same validations without exposing a
/// second public API.
trait ValidatePublic {
    fn validate_public(&self) -> anyhow::Result<()>;
}

impl ValidatePublic for CommandDef {
    fn validate_public(&self) -> anyhow::Result<()> {
        let doc = Doc {
            schema: SCHEMA.to_owned(),
            commands: vec![self.clone()],
        };
        commands::validate(&doc)
    }
}

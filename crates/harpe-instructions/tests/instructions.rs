//! Contracts for a hand-editable instruction library and a delimited block.
//! Nothing here installs hooks, touches global config or writes an agent's
//! instruction file: the library only computes text and the CLI decides when
//! to publish it.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_instructions::{
    apply_block, check_block, detect_foreign_block, digest, hash_text, render_block,
    resolve_target, AddRequest, InstructionStore, MAX_DIGEST_CHARS,
};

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
            "harpe-instructions-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn request(title: &str, contexts: &[&str], body: &str) -> AddRequest {
    AddRequest {
        title: title.to_owned(),
        why: "Debe sobrevivir entre sesiones.".to_owned(),
        contexts: contexts.iter().map(|value| (*value).to_owned()).collect(),
        body: body.to_owned(),
    }
}

#[test]
fn entries_are_plain_markdown_and_hand_editable() {
    let dir = TempDir::new("markdown");
    let store = InstructionStore::new(dir.path());
    store.init().unwrap();
    let entry = store
        .add(&request(
            "Convenciones de Rust",
            &["rust"],
            "Usa `cargo fmt`.",
        ))
        .unwrap();
    let path = dir.path().join(format!("{}.md", entry.id));
    assert!(path.is_file());
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(raw.starts_with("# Convenciones de Rust"), "{raw}");
    assert!(raw.contains("- fecha:"), "{raw}");
    assert!(raw.contains("- motivo:"), "{raw}");
    assert!(raw.contains("- contextos: rust"), "{raw}");

    let edited = format!("\u{feff}{}", raw.replace("cargo fmt", "cargo fmt --all"));
    std::fs::write(&path, edited).unwrap();
    let listed = store.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].body.contains("cargo fmt --all"));
    assert_eq!(store.get(&entry.id).unwrap(), listed[0]);
    assert!(store.get("../secreto").is_err());
}

#[test]
fn secrets_and_limits_are_rejected_before_writing() {
    let dir = TempDir::new("limits");
    let store = InstructionStore::new(dir.path());
    assert!(store
        .add(&request("Fugas", &["rust"], "HARPE_API_KEY=abc123"))
        .is_err());
    let long = "x".repeat(MAX_DIGEST_CHARS * 2);
    assert!(store.add(&request("Larga", &["rust"], &long)).is_err());
    assert_eq!(store.list().unwrap().len(), 0);
}

#[test]
fn the_digest_is_contextual_deterministic_and_bounded() {
    let dir = TempDir::new("digest");
    let store = InstructionStore::new(dir.path());
    let general = store
        .add(&request("General", &["general"], "Regla general."))
        .unwrap();
    let rust = store
        .add(&request("Rust", &["rust"], "Regla de Rust."))
        .unwrap();
    let review = store
        .add(&request("Revisión", &["review"], "Regla de revisión."))
        .unwrap();
    let entries = [general, rust, review];

    let first = digest(&entries, "rust", MAX_DIGEST_CHARS);
    assert_eq!(first, digest(&entries, "rust", MAX_DIGEST_CHARS));
    assert!(first.contains("Regla de Rust."), "{first}");
    assert!(!first.contains("Regla de revisión."), "{first}");
    let short = digest(&entries, "rust", 120);
    assert!(short.chars().count() <= 120, "{short}");
}

#[test]
fn the_block_is_delimited_and_self_checking() {
    let block = render_block("Regla de Rust.", "rust");
    assert!(block.contains("<!-- harpe:instructions:start "), "{block}");
    assert!(block.contains("<!-- harpe:instructions:end -->"), "{block}");
    assert!(block.contains("contexto: rust"), "{block}");
    assert!(check_block(&block).is_ok());
    assert!(check_block(&block.replace("Regla", "Otra")).is_err());
    assert_eq!(hash_text("abc").len(), 12);
}

#[test]
fn applying_replaces_only_the_block_and_is_idempotent() {
    let original = render_block("Texto viejo.", "rust");
    let existing = format!("# Proyecto\n\nTexto del usuario.\n\n{original}\n\nCola.\n");
    let updated = render_block("Texto nuevo.", "rust");

    let result = apply_block(&existing, &updated, false).unwrap();
    assert!(result.contains("Texto del usuario."), "{result}");
    assert!(result.contains("Cola."), "{result}");
    assert!(result.contains("Texto nuevo."), "{result}");
    assert!(!result.contains("Texto viejo."), "{result}");
    assert_eq!(apply_block(&result, &updated, false).unwrap(), result);
}

#[test]
fn a_hand_edit_inside_the_block_is_not_overwritten_silently() {
    let block = render_block("Texto original.", "rust");
    let edited = block.replace("Texto original.", "Escrito a mano por alguien.");
    let existing = format!("# Proyecto\n\n{edited}\n");
    let updated = render_block("Texto nuevo.", "rust");

    let error = apply_block(&existing, &updated, false).unwrap_err();
    assert!(error.to_string().contains("editado a mano"), "{error}");
    let forced = apply_block(&existing, &updated, true).unwrap();
    assert!(forced.contains("Texto nuevo."), "{forced}");
    assert!(!forced.contains("Escrito a mano"), "{forced}");
}

#[test]
fn unmarked_files_are_appended_and_foreign_blocks_are_detected() {
    let block = render_block("Regla.", "rust");
    let plain = "# Proyecto\n\nSolo texto del usuario.\n";
    let added = apply_block(plain, &block, false).unwrap();
    assert!(added.starts_with("# Proyecto"), "{added}");
    assert!(added.contains("Solo texto del usuario."), "{added}");
    assert!(added.contains("Regla."), "{added}");

    let foreign = format!("{plain}\n<!-- gentle-ai:instructions:start -->\n");
    assert_eq!(detect_foreign_block(&foreign).as_deref(), Some("gentle-ai"));
    assert!(detect_foreign_block(&added).is_none());
    assert!(apply_block(&foreign, &block, true).is_err());

    let benign = "# Proyecto\n\n<!-- TODO: revisar el texto -->\n";
    assert!(detect_foreign_block(benign).is_none());
    let appended = apply_block(benign, &block, false).unwrap();
    assert!(appended.contains("TODO: revisar el texto"), "{appended}");
}

#[test]
fn an_unclosed_mark_is_rejected_before_writing() {
    let block = render_block("Regla.", "rust");
    let broken = "# Proyecto\n\n<!-- harpe:instructions:start abcdef123456 -->\n".to_owned();
    assert!(apply_block(&broken, &block, false).is_err());
    assert!(check_block(&broken).is_err());
}

#[test]
fn only_opencode_has_a_verified_default_target() {
    assert_eq!(
        resolve_target("opencode", None).unwrap(),
        PathBuf::from("AGENTS.md")
    );
    assert_eq!(
        resolve_target("opencode", Some(Path::new("OTRO.md"))).unwrap(),
        PathBuf::from("OTRO.md")
    );
    assert!(resolve_target("claude", None).is_err());
    assert!(resolve_target("codex", None).is_err());
    assert_eq!(
        resolve_target("claude", Some(Path::new("CLAUDE.md"))).unwrap(),
        PathBuf::from("CLAUDE.md")
    );
}

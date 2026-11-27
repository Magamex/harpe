//! Contracts for file-backed project memory: the first slice of the own flow.
//!
//! Entries are plain Markdown on disk: a person can edit them with any editor
//! and the CLI must see the change without an index or a database.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use harpe_memory::{date_utc, AddRequest, MemoryStore, MAX_BODY, MAX_TITLE};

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
            "harpe-memory-test-{label}-{}-{nanos}",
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

fn fixed_now() -> SystemTime {
    // 2026-11-26 00:00:00 UTC.
    UNIX_EPOCH + Duration::from_secs(1_795_651_200)
}

fn request(title: &str, why: &str, body: &str) -> AddRequest {
    AddRequest {
        title: title.to_owned(),
        kind: "decision".to_owned(),
        why: why.to_owned(),
        tags: vec!["rust".to_owned(), "metrics".to_owned()],
        body: body.to_owned(),
        now: fixed_now(),
    }
}

#[test]
fn entries_are_hand_editable_markdown() {
    let dir = TempDir::new("markdown");
    let store = MemoryStore::new(dir.path());
    let entry = store
        .add(&request(
            "Usar sysinfo",
            "medir el árbol de procesos",
            "Cuerpo con detalle.",
        ))
        .unwrap();

    assert_eq!(entry.date, "2026-11-26");
    let path = dir.path().join(format!("{}.md", entry.id));
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(raw.starts_with("# Usar sysinfo\n"), "{raw}");
    assert!(raw.contains("- fecha: 2026-11-26"), "{raw}");
    assert!(raw.contains("- tipo: decision"), "{raw}");
    assert!(
        raw.contains("- motivo: medir el árbol de procesos"),
        "{raw}"
    );
    assert!(raw.contains("- etiquetas: rust, metrics"), "{raw}");
    assert!(raw.contains("Cuerpo con detalle."), "{raw}");
}

#[test]
fn a_hand_edit_is_visible_without_an_index() {
    let dir = TempDir::new("edit");
    let store = MemoryStore::new(dir.path());
    let entry = store
        .add(&request("Usar sysinfo", "medir una vez", "Cuerpo."))
        .unwrap();
    let path = dir.path().join(format!("{}.md", entry.id));
    let raw = std::fs::read_to_string(&path).unwrap();
    let edited = raw
        .replace("# Usar sysinfo", "# Sysinfo elegido")
        .replace("- motivo: medir una vez", "- motivo: medir una sola vez");
    std::fs::write(&path, edited).unwrap();

    let updated = store.get(&entry.id).unwrap();
    assert_eq!(updated.title, "Sysinfo elegido");
    assert_eq!(updated.why, "medir una sola vez");
    assert_eq!(updated.body, "Cuerpo.");
}

#[test]
fn a_powershell_utf8_bom_edit_is_visible_without_an_index() {
    let dir = TempDir::new("bom");
    let store = MemoryStore::new(dir.path());
    let entry = store
        .add(&request("Usar sysinfo", "medir una vez", "Cuerpo."))
        .unwrap();
    let path = dir.path().join(format!("{}.md", entry.id));
    let raw = std::fs::read_to_string(&path).unwrap();

    // Exactly what `Set-Content -Encoding UTF8` does in Windows PowerShell 5.1.
    let mut edited = vec![0xef, 0xbb, 0xbf];
    edited.extend_from_slice(
        raw.replace("# Usar sysinfo", "# Sysinfo elegido")
            .as_bytes(),
    );
    std::fs::write(&path, edited).unwrap();

    let updated = store.get(&entry.id).unwrap();
    assert_eq!(updated.title, "Sysinfo elegido");
    assert_eq!(
        store.search("sysinfo", None, 10).unwrap()[0].title,
        "Sysinfo elegido"
    );
}

#[test]
fn search_ranks_titles_over_bodies_and_honours_limit_and_tag() {
    let dir = TempDir::new("search");
    let store = MemoryStore::new(dir.path());
    let first = store
        .add(&request("Usar sysinfo", "medir el árbol", "detalle breve"))
        .unwrap();
    let mut second = request(
        "Detectar estados",
        "heurísticas",
        "sysinfo también mide CPU",
    );
    second.tags = vec!["detector".to_owned()];
    second.now = fixed_now() + Duration::from_secs(86_400);
    let second = store.add(&second).unwrap();

    let hits = store.search("sysinfo", None, 10).unwrap();
    assert_eq!(hits.first().unwrap().id, first.id);
    assert_eq!(hits.len(), 2);
    assert!(hits[1].excerpt.contains("sysinfo"), "{:?}", hits[1]);

    let limited = store.search("sysinfo", None, 1).unwrap();
    assert_eq!(limited.len(), 1);
    assert_eq!(limited[0].id, first.id);

    let tagged = store.search("sysinfo", Some("DETECTOR"), 10).unwrap();
    assert_eq!(tagged.len(), 1);
    assert_eq!(tagged[0].id, second.id);
}

#[test]
fn context_is_short_deterministic_and_bounded() {
    let dir = TempDir::new("context");
    let store = MemoryStore::new(dir.path());
    let older = store
        .add(&request("Usar sysinfo", "medir el árbol", "cuerpo"))
        .unwrap();
    let mut newer = request("Detectar estados", "leer la salida", "cuerpo");
    newer.now = fixed_now() + Duration::from_secs(86_400);
    let newer = store.add(&newer).unwrap();

    let full = store.context(10, 2_000).unwrap();
    assert!(full.starts_with("# Memoria de Harpe"), "{full}");
    assert!(full.contains(&older.title), "{full}");
    assert!(full.contains(&newer.title), "{full}");
    assert!(full.find(&newer.title).unwrap() < full.find(&older.title).unwrap());

    let one = store.context(1, 2_000).unwrap();
    assert!(one.contains(&newer.title), "{one}");
    assert!(!one.contains(&older.title), "{one}");

    let tiny = store.context(10, 20).unwrap();
    assert!(tiny.chars().count() <= 20, "{tiny}");
}

#[test]
fn limits_and_secret_patterns_are_rejected() {
    let dir = TempDir::new("limits");
    let store = MemoryStore::new(dir.path());

    let mut too_long = request("Usar sysinfo", "motivo", "cuerpo");
    too_long.title = "x".repeat(MAX_TITLE + 1);
    assert!(store.add(&too_long).is_err());

    let mut too_big = request("Usar sysinfo", "motivo", "cuerpo");
    too_big.body = "x".repeat(MAX_BODY + 1);
    assert!(store.add(&too_big).is_err());

    let mut bad_kind = request("Usar sysinfo", "motivo", "cuerpo");
    bad_kind.kind = "random".to_owned();
    assert!(store.add(&bad_kind).is_err());

    let secret = request("Clave", "motivo", "OPENAI_API_KEY=abc123");
    assert!(store.add(&secret).is_err());
    let key = request("Clave", "motivo", "-----BEGIN PRIVATE KEY-----");
    assert!(store.add(&key).is_err());

    let safe = request("Regla", "motivo", "No guardar secretos: usa un gestor.");
    assert!(store.add(&safe).is_ok());
}

#[test]
fn ids_are_file_names_and_cannot_escape_the_store() {
    let dir = TempDir::new("ids");
    let store = MemoryStore::new(dir.path());
    let entry = store
        .add(&request("Usar sysinfo", "motivo", "cuerpo"))
        .unwrap();

    assert!(!entry.id.ends_with(&entry.date.replace('-', "")));
    assert!(entry.id.starts_with(&entry.date.replace('-', "")));
    assert!(store.get(&entry.id).is_ok());
    assert!(store.get("../secret").is_err());
    assert!(store.get("sub/entry").is_err());

    std::fs::write(dir.path().join("notes.txt"), "not an entry").unwrap();
    assert_eq!(store.list().unwrap().len(), 1);
}

#[test]
fn dates_are_utc_and_do_not_need_a_calendar_dependency() {
    assert_eq!(date_utc(UNIX_EPOCH), "1970-01-01");
    assert_eq!(date_utc(fixed_now()), "2026-11-26");
    assert_eq!(
        date_utc(fixed_now() + Duration::from_secs(86_400)),
        "2026-11-27"
    );
}

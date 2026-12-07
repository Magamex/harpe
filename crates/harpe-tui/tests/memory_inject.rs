//! Contracts for injecting the bounded project-memory digest into a command.
//! The helper is pure beyond reading the memory store: no session is created
//! and no file is written.

use std::path::PathBuf;
use std::time::SystemTime;

use harpe_memory::{AddRequest, MemoryStore};
use harpe_tui::memory::{preview, with_memory, MemoryPreview};

fn temp_memory() -> PathBuf {
    // Parallel tests run the same binary: pid plus a counter is unique even if
    // two threads read the same clock value.
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("harpe-memory-inject-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn add_entry(store: &MemoryStore) {
    store
        .add(&AddRequest {
            title: "Motor de emulación".to_owned(),
            kind: "decision".to_owned(),
            why: "compatibilidad".to_owned(),
            tags: vec!["terminal".to_owned()],
            body: "Usar alacritty_terminal.".to_owned(),
            now: SystemTime::now(),
        })
        .unwrap();
}

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[test]
fn no_directory_or_an_empty_store_leaves_the_command_untouched() {
    let command = args(&["cmd.exe", "/c", "echo", "@harpe-memory@"]);
    assert_eq!(
        with_memory(command.clone(), None, 10, 2000).unwrap(),
        command
    );

    let dir = temp_memory();
    let empty = with_memory(command.clone(), Some(&dir), 10, 2000).unwrap();
    assert_eq!(empty, command);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_placeholder_receives_the_bounded_context() {
    let dir = temp_memory();
    add_entry(&MemoryStore::new(&dir));
    let command = args(&["cmd.exe", "/c", "echo", "@harpe-memory@"]);

    let injected = with_memory(command, Some(&dir), 10, 2000).unwrap();
    let prompt = injected.last().unwrap();
    assert!(prompt.contains("Contexto de memoria de Harpe"));
    assert!(prompt.contains("Motor de emulación"));
    assert!(prompt.len() <= 2000);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn opencode_gets_or_extends_prompt_and_run_is_rejected() {
    let dir = temp_memory();
    add_entry(&MemoryStore::new(&dir));

    let injected = with_memory(
        args(&["opencode", "--prompt", "hola"]),
        Some(&dir),
        10,
        2000,
    )
    .unwrap();
    assert_eq!(injected[1], "--prompt");
    assert!(injected[2].contains("Motor de emulación"));
    assert!(injected[2].ends_with("hola"));

    assert!(with_memory(args(&["opencode", "run", "hola"]), Some(&dir), 10, 2000).is_err());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_zero_budget_or_limit_disables_injection() {
    let dir = temp_memory();
    add_entry(&MemoryStore::new(&dir));
    let command = args(&["cmd.exe", "/c", "echo", "@harpe-memory@"]);
    assert_eq!(
        with_memory(command.clone(), Some(&dir), 0, 2000).unwrap(),
        command
    );
    assert_eq!(
        with_memory(command.clone(), Some(&dir), 10, 0).unwrap(),
        command
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn preview_summarizes_without_leaking_content_or_paths() {
    assert_eq!(preview(None, 10, 2000), MemoryPreview::Disabled);

    let dir = temp_memory();
    assert_eq!(preview(Some(&dir), 10, 2000), MemoryPreview::Empty);

    add_entry(&MemoryStore::new(&dir));
    match preview(Some(&dir), 10, 2000) {
        MemoryPreview::Ready {
            entries,
            chars,
            max_chars,
        } => {
            assert_eq!(entries, 1);
            assert!(chars > 0);
            assert!(chars <= max_chars);
            assert_eq!(max_chars, 2000);
        }
        other => panic!("expected a ready preview, got {other:?}"),
    }

    let text = preview(Some(&dir), 10, 2000).label();
    assert!(text.contains("1 entrada"), "{text}");
    assert!(text.contains("se inyectará"), "{text}");
    assert!(!text.contains("Motor"), "{text}");
    assert!(!text.contains("alacritty"), "{text}");
    assert!(!text.contains(&dir.display().to_string()), "{text}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn preview_reports_disabled_budget_and_unreadable_store() {
    let dir = temp_memory();
    add_entry(&MemoryStore::new(&dir));
    assert_eq!(preview(Some(&dir), 0, 2000), MemoryPreview::Disabled);
    assert_eq!(preview(Some(&dir), 10, 0), MemoryPreview::Disabled);

    let file = dir.join("no-es-directorio");
    std::fs::write(&file, "x").unwrap();
    assert_eq!(preview(Some(&file), 10, 2000), MemoryPreview::Error);

    let _ = std::fs::remove_dir_all(&dir);
}

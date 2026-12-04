//! Output-window contracts: raw log writing, guard backups, filtered/raw copy,
//! missing panels and the line/byte caps.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_emulator::Emulator;
use harpe_tui::output::{
    copy_notice, copy_text, filter, tail, write_raw_log, Options, Window, MAX_WINDOW_BYTES,
    MAX_WINDOW_LINES, NO_SESSION,
};

fn temp_dir(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "harpe-output-{tag}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    root
}

fn emulator(lines: &[&str]) -> Emulator {
    let mut emu = Emulator::new(200, 8, 10_000);
    for line in lines {
        emu.process(format!("{line}\r\n").as_bytes()).unwrap();
    }
    emu
}

fn window(lines: &[&str]) -> Window {
    let emu = emulator(lines);
    tail(
        &emu,
        8,
        emu.snapshot().scrollback.total_lines,
        2_000,
        MAX_WINDOW_BYTES,
    )
}

#[test]
fn w_writes_the_exact_raw_window_without_filter_marks() {
    let root = temp_dir("raw");
    let window = window(&["a", "a", "a", "b", "corta   "]);
    let path = write_raw_log(&root, &root, Some("3f9a1c02-aaaa"), &window)
        .unwrap()
        .unwrap();
    let written = fs::read_to_string(&path).unwrap();
    assert_eq!(written, window.lines.join("\n"));
    assert!(!written.contains("[x3]"));
    assert!(!written.ends_with("   "));
    let filtered = filter(&written, &Options::default()).0;
    assert!(filtered.contains("[x3]"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_second_w_leaves_the_first_version_as_harpe_backup() {
    let root = temp_dir("backup");
    let first = window(&["primera"]);
    let path = write_raw_log(&root, &root, Some("abcdef01"), &first)
        .unwrap()
        .unwrap();
    let second = window(&["segunda"]);
    write_raw_log(&root, &root, Some("abcdef01"), &second)
        .unwrap()
        .unwrap();
    let backup = path.with_file_name("abcdef01.log.harpe-backup");
    assert_eq!(fs::read_to_string(&backup).unwrap(), "primera");
    assert_eq!(fs::read_to_string(&path).unwrap(), "segunda");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn y_uses_the_whole_current_mode_and_reports_it() {
    let window = window(&["a", "a", "a", "", "b"]);
    let filtered = filter(&window.lines.join("\n"), &Options::default()).0;
    assert_eq!(copy_text(true, &window, &filtered), filtered);
    assert_eq!(copy_text(false, &window, &filtered), "a\na\na\n\nb");
    assert_ne!(
        copy_text(true, &window, &filtered),
        copy_text(false, &window, &filtered)
    );
    assert_eq!(copy_notice(true), "copiado: filtrado");
    assert_eq!(copy_notice(false), "copiado: crudo");
}

#[test]
fn no_id_does_not_write_and_a_dead_panel_keeps_the_last_frame() {
    let root = temp_dir("noid");
    let window = window(&["uno", "dos"]);
    assert_eq!(write_raw_log(&root, &root, None, &window).unwrap(), None);
    assert!(!root.join("logs").exists());
    assert_eq!(NO_SESSION, "(sin sesión)");

    let emu = emulator(&["uno", "dos"]);
    let first = tail(
        &emu,
        8,
        emu.snapshot().scrollback.total_lines,
        2_000,
        MAX_WINDOW_BYTES,
    );
    let second = tail(
        &emu,
        8,
        emu.snapshot().scrollback.total_lines,
        2_000,
        MAX_WINDOW_BYTES,
    );
    assert_eq!(first, second, "refreshing a dead panel changes nothing");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_log_never_exceeds_the_line_or_byte_cap() {
    let root = temp_dir("cap");
    let mut emu = Emulator::new(500, 8, 10_000);
    let long = "x".repeat(400);
    for _ in 0..1_000 {
        emu.process(format!("{long}\r\n").as_bytes()).unwrap();
    }
    let window = tail(
        &emu,
        8,
        emu.snapshot().scrollback.total_lines,
        MAX_WINDOW_LINES,
        MAX_WINDOW_BYTES,
    );
    assert!(window.lines.len() <= MAX_WINDOW_LINES);
    assert!(window.lines.len() < 1_000);
    let path = write_raw_log(&root, &root, Some("12345678"), &window)
        .unwrap()
        .unwrap();
    let bytes = fs::metadata(&path).unwrap().len() as usize;
    assert!(bytes <= MAX_WINDOW_BYTES, "{bytes} bytes");
    let _ = fs::remove_dir_all(root);
}

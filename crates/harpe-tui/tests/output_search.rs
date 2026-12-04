//! Output search: raw indices, real emulator jumps and empty/missing cases.

use harpe_emulator::Emulator;
use harpe_tui::output::{find_matches, tail, Window, MAX_WINDOW_BYTES};

fn emulator(lines: &[&str]) -> Emulator {
    let mut emu = Emulator::new(80, 8, 10_000);
    for line in lines {
        emu.process(format!("{line}\r\n").as_bytes()).unwrap();
    }
    emu
}

#[test]
fn known_window_lines_return_raw_indices() {
    let window = Window {
        lines: vec![
            "uno".to_owned(),
            "dos ERROR".to_owned(),
            "tres".to_owned(),
            "otro error".to_owned(),
        ],
        first: -10,
        truncated: false,
    };
    assert_eq!(find_matches(&window.lines, "error"), vec![1, 3]);
    assert_eq!(find_matches(&window.lines, "ERROR"), vec![1, 3]);
    assert!(find_matches(&window.lines, "ausente").is_empty());
    assert!(find_matches(&window.lines, "").is_empty());
}

#[test]
fn jumping_to_first_plus_index_keeps_the_emulator_snapshot_coherent() {
    let mut emu = Emulator::new(80, 8, 10_000);
    for index in 0..100 {
        let line = if index == 70 {
            "aguja buscada".to_owned()
        } else {
            format!("linea {index}")
        };
        emu.process(format!("{line}\r\n").as_bytes()).unwrap();
    }
    let window = tail(
        &emu,
        8,
        emu.snapshot().scrollback.total_lines,
        2_000,
        MAX_WINDOW_BYTES,
    );
    let matches = find_matches(&window.lines, "aguja");
    assert_eq!(matches.len(), 1);
    let target = window.first + matches[0] as i32;
    emu.scroll_to_line(target);
    let snapshot = emu.snapshot();
    assert!(snapshot.scrollback.display_offset > 0);
    assert!(snapshot.scrollback.display_offset <= snapshot.scrollback.total_lines);
    assert_eq!(emu.line_text(target).unwrap(), "aguja buscada");
}

#[test]
fn search_indices_are_over_raw_lines_not_the_filtered_view() {
    let window = Window {
        lines: vec![
            "a".to_owned(),
            "a".to_owned(),
            "error".to_owned(),
            "b".to_owned(),
        ],
        first: 0,
        truncated: false,
    };
    let filtered = harpe_tui::output::filter(
        &window.lines.join("\n"),
        &harpe_tui::output::Options::default(),
    )
    .0;
    let matches = find_matches(&window.lines, "error");
    assert_eq!(matches, vec![2]);
    assert_eq!(filtered.lines().count(), 3);
    assert_eq!(window.lines[matches[0]], "error");
}

#[test]
fn no_matches_and_an_empty_window_do_not_panic() {
    let empty = Window::default();
    assert!(find_matches(&empty.lines, "x").is_empty());
    let lines = vec!["uno".to_owned(), "dos".to_owned()];
    assert!(find_matches(&lines, "tres").is_empty());

    let mut emu = emulator(&["uno", "dos"]);
    emu.scroll_to_line(-999_999);
    let snapshot = emu.snapshot();
    assert!(snapshot.scrollback.display_offset <= snapshot.scrollback.total_lines);
}

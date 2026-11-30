//! Contracts for literal search over the emulator's whole grid: history and
//! visible rows, wrapped rows, literal (non-regex) queries and bounded jumps.

use harpe_emulator::{Emulator, ScreenSnapshot, MAX_SEARCH_MATCHES};

const COLS: u16 = 40;
const ROWS: u16 = 6;
const HISTORY: usize = 100;

fn emulator() -> Emulator {
    Emulator::new(COLS, ROWS, HISTORY)
}

fn row_text(snapshot: &ScreenSnapshot, row: usize) -> String {
    let cols = usize::from(snapshot.cols);
    let start = row * cols;
    snapshot.cells[start..start + cols]
        .iter()
        .map(|cell| cell.text.as_str())
        .collect()
}

#[test]
fn search_finds_history_and_visible_lines_in_order() {
    let mut emu = emulator();
    for i in 0..10 {
        let word = if i == 2 || i == 8 { "ANCLA" } else { "normal" };
        emu.process(format!("linea {i:02} {word}\r\n").as_bytes())
            .expect("process");
    }

    let matches = emu.search("ancla", MAX_SEARCH_MATCHES);
    assert_eq!(matches.len(), 2);
    assert!(matches[0].line < 0, "the first hit is in scrollback");
    assert!(matches[1].line >= 0, "the second hit is on screen");
    assert!(matches[0].line < matches[1].line);
    assert_eq!(matches[0].column, 9);
    assert_eq!(matches[1].column, 9);
}

#[test]
fn search_is_literal_and_case_insensitive() {
    let mut emu = emulator();
    emu.process(b"coste [fijo] 10\r\n").expect("process");

    assert_eq!(emu.search("[fijo]", MAX_SEARCH_MATCHES).len(), 1);
    assert_eq!(emu.search("COSTE", MAX_SEARCH_MATCHES).len(), 1);
    assert!(emu.search(".", MAX_SEARCH_MATCHES).is_empty(), "no regex");
    assert!(emu.search("", MAX_SEARCH_MATCHES).is_empty());
}

#[test]
fn search_stops_at_the_requested_limit() {
    let mut emu = emulator();
    for _ in 0..20 {
        emu.process(b"coincide\r\n").expect("process");
    }

    assert_eq!(emu.search("coincide", 3).len(), 3);
    assert_eq!(
        emu.search("coincide", MAX_SEARCH_MATCHES).len(),
        20,
        "all retained lines are searched"
    );
}

#[test]
fn search_spans_wrapped_rows() {
    let mut emu = Emulator::new(20, ROWS, HISTORY);
    emu.process(b"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAEND")
        .expect("process");

    let matches = emu.search("AAAAEND", MAX_SEARCH_MATCHES);
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].column, 36);
}

#[test]
fn scroll_to_line_brings_a_history_match_to_the_top() {
    let mut emu = emulator();
    for i in 0..10 {
        let word = if i == 1 { "ANCLA" } else { "normal" };
        emu.process(format!("linea {i:02} {word}\r\n").as_bytes())
            .expect("process");
    }

    let hit = emu
        .search("ancla", MAX_SEARCH_MATCHES)
        .into_iter()
        .next()
        .expect("match");
    assert!(hit.line < 0);
    emu.scroll_to_line(hit.line);

    let snapshot = emu.snapshot();
    assert_eq!(snapshot.scrollback.display_offset, (-hit.line) as usize);
    assert!(row_text(&snapshot, 0).contains("ANCLA"));
}

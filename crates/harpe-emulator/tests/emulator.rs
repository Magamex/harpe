use harpe_emulator::{CursorShape, Emulator, Modes, Paint, Scrollback};

const COLS: u16 = 80;
const ROWS: u16 = 24;
const HISTORY: usize = 100;

fn emulator() -> Emulator {
    Emulator::new(COLS, ROWS, HISTORY)
}

#[test]
fn test_new_dimensions() {
    let snapshot = emulator().snapshot();

    assert_eq!(snapshot.cols, COLS);
    assert_eq!(snapshot.rows, ROWS);
    assert_eq!(snapshot.cells.len(), usize::from(COLS) * usize::from(ROWS));
}

#[test]
fn test_process_text() {
    let mut emulator = emulator();
    emulator.process(b"Hello").unwrap();

    let snapshot = emulator.snapshot();
    assert_eq!(snapshot.cells[0].text, "H");
    assert_eq!(snapshot.bytes_processed, 5);
}

#[test]
fn test_resize() {
    let mut emulator = emulator();
    emulator.resize(120, 40);

    let snapshot = emulator.snapshot();
    assert_eq!(snapshot.cols, 120);
    assert_eq!(snapshot.rows, 40);
    assert_eq!(snapshot.cells.len(), 120 * 40);
}

#[test]
fn test_scroll() {
    let mut emulator = emulator();
    let mut input = Vec::new();
    for line in 0..30 {
        input.extend_from_slice(format!("line {line}\n").as_bytes());
    }
    emulator.process(&input).unwrap();

    let snapshot = emulator.snapshot();
    assert!(snapshot.scrollback.total_lines > 0);
    assert!(snapshot.scrollback.at_bottom());

    emulator.scroll_page_up();
    let scrolled = emulator.snapshot().scrollback;
    assert!(scrolled.display_offset > 0);
    assert!(!scrolled.at_bottom());

    emulator.scroll_bottom();
    assert!(emulator.snapshot().scrollback.at_bottom());
}

#[test]
fn test_modes_bracketed_paste() {
    let mut emulator = emulator();
    emulator.process(b"\x1b[?2004h").unwrap();
    assert!(emulator.snapshot().modes.bracketed_paste);

    emulator.process(b"\x1b[?2004l").unwrap();
    assert!(!emulator.snapshot().modes.bracketed_paste);
}

#[test]
fn test_alt_screen() {
    let mut emulator = emulator();
    emulator.process(b"\x1b[?1049h").unwrap();
    assert!(emulator.snapshot().modes.alt_screen);

    emulator.process(b"\x1b[?1049l").unwrap();
    assert!(!emulator.snapshot().modes.alt_screen);
}

#[test]
fn test_cursor_visibility() {
    let mut emulator = emulator();
    assert!(emulator.snapshot().cursor.visible);

    emulator.process(b"\x1b[?25l").unwrap();
    assert!(!emulator.snapshot().cursor.visible);

    emulator.process(b"\x1b[?25h").unwrap();
    assert!(emulator.snapshot().cursor.visible);
}

#[test]
fn test_version_increments() {
    let mut emulator = emulator();
    let initial = emulator.snapshot().version;

    emulator.process(b"x").unwrap();
    let after_process = emulator.snapshot().version;
    assert!(after_process > initial);

    emulator.resize(100, 30);
    let after_resize = emulator.snapshot().version;
    assert!(after_resize > after_process);
}

#[test]
fn test_title_and_scroll_position() {
    let mut emulator = emulator();
    emulator.process(b"\x1b]0;harpe\x07").unwrap();

    let snapshot = emulator.snapshot();
    assert_eq!(snapshot.title.as_deref(), Some("harpe"));
    assert_eq!(snapshot.cursor.row, 0);
    assert_eq!(snapshot.cursor.col, 0);
}

#[test]
fn test_colors_and_wide_cells() {
    let mut emulator = emulator();
    emulator
        .process("\x1b[31mR\x1b[38;2;1;2;3mT界".as_bytes())
        .unwrap();

    let snapshot = emulator.snapshot();
    assert_eq!(snapshot.cells[0].text, "R");
    assert_eq!(snapshot.cells[0].fg, Paint::Indexed(1));
    assert_eq!(snapshot.cells[1].fg, Paint::Rgb(1, 2, 3));
    assert_eq!(snapshot.cells[2].text, "界");
    assert_eq!(snapshot.cells[2].width, 2);
    assert!(snapshot.cells[2].flags.wide);
    assert_eq!(snapshot.cells[3].width, 0);
    assert!(snapshot.cells[3].flags.wide_spacer);
}

#[test]
fn test_cursor_style_and_mode_helpers() {
    let mut emulator = emulator();
    assert_eq!(emulator.snapshot().cursor.style.shape, CursorShape::Block);

    emulator.process(b"\x1b[5 q\x1b[?1000h").unwrap();
    let snapshot = emulator.snapshot();
    assert_eq!(snapshot.cursor.style.shape, CursorShape::Bar);
    assert!(snapshot.modes.mouse());

    assert!(!Modes::default().mouse_click);
    assert!(!Modes::default().mouse());
    assert!(Scrollback::default().at_bottom());
}

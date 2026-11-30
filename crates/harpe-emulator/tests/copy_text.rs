//! Contracts for extracting bounded text out of the emulator grid.

use harpe_emulator::{Emulator, TextRange, MAX_COPY_BYTES};

fn emu() -> Emulator {
    Emulator::new(20, 4, 100)
}

#[test]
fn line_text_trims_padding_and_skips_wide_spacers() {
    let mut terminal = emu();
    terminal.process(b"abc   \r\n").expect("process");
    terminal
        .process("漢字  \r\n".as_bytes())
        .expect("process wide text");

    assert_eq!(terminal.line_text(0).as_deref(), Some("abc"));
    assert_eq!(terminal.line_text(1).as_deref(), Some("漢字"));
    assert_eq!(terminal.line_text(-1), None, "no history yet");
    assert_eq!(terminal.line_text(4), None, "past the screen");
}

#[test]
fn selected_text_joins_rows_and_honours_column_bounds() {
    let mut terminal = emu();
    terminal
        .process(b"uno   \r\ndos\r\ntres\r\n")
        .expect("process");

    let whole = terminal.selected_text(TextRange {
        start_line: 0,
        start_col: 0,
        end_line: 2,
        end_col: 19,
    });
    assert_eq!(whole, "uno\ndos\ntres");

    let partial = terminal.selected_text(TextRange {
        start_line: 1,
        start_col: 1,
        end_line: 1,
        end_col: 2,
    });
    assert_eq!(partial, "os");
}

#[test]
fn selected_text_never_exceeds_the_byte_cap() {
    let mut terminal = Emulator::new(40, 4, 2000);
    for index in 0..1000 {
        terminal
            .process(format!("linea {index:04} abcdefghijklmnopqrst\r\n").as_bytes())
            .expect("process");
    }
    let top = -(terminal.snapshot().scrollback.total_lines as i32) + 1;
    let text = terminal.selected_text(TextRange {
        start_line: top,
        start_col: 0,
        end_line: 3,
        end_col: 39,
    });
    assert!(text.len() <= MAX_COPY_BYTES);
    assert!(text.len() < 1000 * 30);
    assert!(!text.is_empty());
}

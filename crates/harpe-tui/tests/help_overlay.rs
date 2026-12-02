//! Contracts for the mux's shortcut help: prefix mapping, bounded content,
//! geometry that fits a small terminal and a modal that never eats the detach
//! chord.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use harpe_tui::help::{
    fit_line, help_action, help_lines, help_rect, is_heading, HelpAction, HelpState,
    HELP_MAX_CHARS, HELP_MAX_LINES, HELP_MAX_WIDTH,
};
use harpe_tui::mux::{is_detach_chord, MuxAction, Prefix};
use ratatui::layout::Rect;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

fn arm(prefix: &mut Prefix) {
    assert_eq!(
        prefix.handle(key(KeyCode::Char('b'), KeyModifiers::CONTROL)),
        MuxAction::Ignored
    );
}

#[test]
fn prefix_label_follows_configuration_and_maps_help() {
    assert_eq!(Prefix::parse("ctrl-b").unwrap().label(), "Ctrl+B");
    assert_eq!(Prefix::parse("alt-x").unwrap().label(), "Alt+X");

    let mut prefix = Prefix::parse("ctrl-b").unwrap();
    arm(&mut prefix);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('?'), KeyModifiers::SHIFT)),
        MuxAction::ShowHelp
    );
    arm(&mut prefix);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('/'), KeyModifiers::NONE)),
        MuxAction::StartSearch
    );
    arm(&mut prefix);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('v'), KeyModifiers::NONE)),
        MuxAction::StartCopy
    );
    arm(&mut prefix);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('n'), KeyModifiers::NONE)),
        MuxAction::FocusNext
    );
}

#[test]
fn help_lines_are_bounded_and_name_every_mode() {
    let lines = help_lines("Ctrl+B");
    assert!(lines.len() <= HELP_MAX_LINES);
    assert!(lines.iter().all(|line| !line.contains('\n')));
    assert!(lines
        .iter()
        .all(|line| line.chars().count() <= HELP_MAX_CHARS));

    let joined = lines.join("\n");
    for token in [
        "Ctrl+B",
        "n · p",
        "0..9",
        "t · T",
        "w · W",
        "c · a · x",
        "en picker",
        "excluye",
        "V · L",
        "g",
        "h historial",
        "m/M mueve",
        "/",
        "]",
        "[",
        "v",
        "y",
        "Esc",
        "f",
        "P",
        "s",
        "d",
        "Ctrl+Shift+Q",
        "cualquier tecla cierra",
    ] {
        assert!(
            joined.contains(token),
            "missing {token:?} in help: {joined}"
        );
    }
    assert_eq!(
        lines.iter().filter(|line| is_heading(line)).count(),
        4,
        "four sections: panes, tabs, view and exit"
    );
}

#[test]
fn help_lines_show_the_configured_prefix_only() {
    let alt = help_lines("Alt+X").join("\n");
    assert!(alt.contains("Alt+X"));
    assert!(!alt.contains("Ctrl+B"));
}

#[test]
fn help_rect_fits_large_small_and_tiny_terminals() {
    let big = help_rect(Rect::new(0, 0, 100, 50), 21);
    assert_eq!(big.width, HELP_MAX_WIDTH);
    assert!(big.height <= HELP_MAX_LINES as u16);
    assert_eq!(big.x, (100 - big.width) / 2);
    assert_eq!(big.y, (50 - big.height) / 2);

    let small = help_rect(Rect::new(0, 0, 40, 8), 21);
    assert_eq!((small.x, small.y, small.width, small.height), (0, 0, 40, 8));

    let tiny = help_rect(Rect::new(5, 5, 3, 2), 21);
    assert_eq!((tiny.width, tiny.height), (3, 2));
    assert!(tiny.x >= 5 && tiny.y >= 5);
}

#[test]
fn fit_line_cuts_on_character_boundaries_without_newlines() {
    assert_eq!(fit_line("abcdef", 4), "abc…");
    assert_eq!(fit_line("漢字X", 2), "漢…");
    assert_eq!(fit_line("abc", 8), "abc");
    assert_eq!(fit_line("a\nb", 8), "a b");
    assert_eq!(fit_line("abc", 0), "");
}

#[test]
fn help_state_closes_on_any_press_but_detach_still_wins() {
    let mut state = HelpState::default();
    assert!(!state.open);
    state.open();
    assert!(state.open);
    state.close();
    assert!(!state.open);

    assert_eq!(
        help_action(key(KeyCode::Esc, KeyModifiers::NONE)),
        HelpAction::Close
    );
    assert_eq!(
        help_action(key(KeyCode::Char('?'), KeyModifiers::SHIFT)),
        HelpAction::Close
    );
    let release = KeyEvent {
        kind: KeyEventKind::Release,
        ..key(KeyCode::Char('q'), KeyModifiers::NONE)
    };
    assert_eq!(help_action(release), HelpAction::Ignore);
    assert!(is_detach_chord(key(
        KeyCode::Char('Q'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT
    )));
}

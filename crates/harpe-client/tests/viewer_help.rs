//! Contracts for the attached viewer's F1 help: bounded text, geometry that
//! fits a small terminal and a modal that never eats the detach chord.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use harpe_client::help::{
    fit_line, help_rect, is_heading, viewer_help_action, viewer_help_lines, ViewerHelpAction,
    HELP_MAX_CHARS, HELP_MAX_LINES, HELP_MAX_WIDTH,
};
use harpe_client::input::is_exit_key;
use ratatui::layout::Rect;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

#[test]
fn viewer_help_is_bounded_and_names_the_real_controls() {
    let lines = viewer_help_lines();
    assert!(lines.len() <= HELP_MAX_LINES);
    assert!(lines.iter().all(|line| !line.contains('\n')));
    assert!(lines
        .iter()
        .all(|line| line.chars().count() <= HELP_MAX_CHARS));

    let joined = lines.join("\n");
    for token in [
        "F1",
        "F2",
        "F3",
        "F4",
        "Ctrl+Shift+Q",
        "Mayús+RePág",
        "Mayús+ReAv",
        "rueda",
        "cierra",
        "hijo",
    ] {
        assert!(joined.contains(token), "missing {token:?} in {joined}");
    }
    assert_eq!(lines.iter().filter(|line| is_heading(line)).count(), 1);
}

#[test]
fn f1_toggles_and_any_other_key_closes_without_forwarding() {
    assert_eq!(
        viewer_help_action(key(KeyCode::F(1), KeyModifiers::NONE), false),
        ViewerHelpAction::Open
    );
    assert_eq!(
        viewer_help_action(key(KeyCode::Char('a'), KeyModifiers::NONE), true),
        ViewerHelpAction::Close
    );
    assert_eq!(
        viewer_help_action(key(KeyCode::F(1), KeyModifiers::NONE), true),
        ViewerHelpAction::Close
    );
    assert_eq!(
        viewer_help_action(key(KeyCode::Char('a'), KeyModifiers::NONE), false),
        ViewerHelpAction::Pass
    );
    let release = KeyEvent {
        kind: KeyEventKind::Release,
        ..key(KeyCode::Char('a'), KeyModifiers::NONE)
    };
    assert_eq!(
        viewer_help_action(release, true),
        ViewerHelpAction::Pass,
        "a release must not close the overlay twice"
    );
}

#[test]
fn detach_chord_wins_over_the_open_overlay() {
    let chord = key(
        KeyCode::Char('Q'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert!(is_exit_key(chord));
    assert_eq!(
        viewer_help_action(chord, true),
        ViewerHelpAction::Pass,
        "the caller still sees the exit key"
    );
}

#[test]
fn shared_geometry_caps_width_height_and_characters() {
    let rect = help_rect(Rect::new(0, 0, 120, 40), 8);
    assert_eq!(rect.width, HELP_MAX_WIDTH);
    assert!(rect.height <= HELP_MAX_LINES as u16);
    assert_eq!(rect.x, (120 - rect.width) / 2);
    assert_eq!(rect.y, (40 - rect.height) / 2);

    let tiny = help_rect(Rect::new(3, 2, 6, 3), 99);
    assert_eq!((tiny.x, tiny.y, tiny.width, tiny.height), (3, 2, 6, 3));
    assert_eq!(fit_line("abcdef", 3), "ab…");
    assert_eq!(fit_line("漢字X", 2), "漢…");
}

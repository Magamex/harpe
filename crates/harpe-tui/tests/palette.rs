//! Palette discovery and dispatch contracts.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use harpe_client::help::mux_help_lines;
use harpe_tui::mux::{MuxAction, Prefix};
use harpe_tui::palette::{entries, Palette};

fn accepted(query: &str) -> Option<MuxAction> {
    let mut palette = Palette::new();
    palette.query = query.to_owned();
    palette.cursor = 0;
    palette.accept()
}

fn key(code: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(code), KeyModifiers::NONE)
}

fn key_action(code: char) -> MuxAction {
    let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    assert_eq!(
        prefix.handle(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL)),
        MuxAction::Ignored
    );
    prefix.handle(key(code))
}

#[test]
fn every_palette_shortcut_is_discoverable_in_the_help() {
    let help = mux_help_lines("C-b").join("\n");
    for entry in entries() {
        assert!(
            help.contains(entry.shortcut),
            "shortcut {:?} for {} missing from help",
            entry.shortcut,
            entry.name
        );
    }
    assert!(help.contains(": paleta"));
}

#[test]
fn enter_accepts_the_same_action_as_the_regular_key() {
    for (query, shortcut, action) in [
        ("comparar", 'C', MuxAction::Compare),
        ("ver diff", 'G', MuxAction::Diff),
        ("bandeja", 'I', MuxAction::Inbox),
        ("zoom", 'Z', MuxAction::Zoom),
        ("buscar en el tab", 'X', MuxAction::CrossSearch),
        ("nivel de confianza", 'Y', MuxAction::TrustLevel),
    ] {
        assert_eq!(accepted(query), Some(action), "{query}");
        assert_eq!(key_action(shortcut), action, "{shortcut}");
    }
}

#[test]
fn the_palette_is_not_an_entry_and_an_empty_accept_does_nothing() {
    assert!(entries()
        .iter()
        .all(|entry| entry.action != MuxAction::Palette));
    let mut palette = Palette::new();
    palette.query = "no existe".to_owned();
    palette.cursor = 99;
    palette.clamp();
    assert_eq!(palette.cursor, 0);
    assert_eq!(palette.accept(), None);
}

#[test]
fn rows_and_shortcuts_fit_the_sixty_four_column_overlay() {
    for entry in entries() {
        let row = entry.name.chars().count() + entry.shortcut.chars().count() + 1;
        assert!(row <= 64, "{}: {row}", entry.name);
        assert!(!entry.description.is_empty());
    }
    let mut palette = Palette::new();
    palette.query = "guardar".to_owned();
    assert_eq!(palette.visible().len(), 1);
    assert_eq!(palette.accept(), Some(MuxAction::SaveLayout));
    palette.query = "G".to_owned();
    assert!(palette
        .visible()
        .iter()
        .any(|entry| entry.action == MuxAction::Diff));
}

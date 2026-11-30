//! Contracts for the mux's copy mode: prefix mapping, bounded vi-like motion,
//! selection geometry and a title marker that carries no text from the pane.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use harpe_emulator::TextRange;
use harpe_tui::copy::{
    copy_action, copy_marker, point_at, selection_rows, CopyAction, CopyPoint, CopyState,
    MAX_COPY_MARKER_CHARS,
};
use harpe_tui::mux::{MuxAction, Prefix};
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
fn prefix_maps_copy_without_stealing_existing_keys() {
    let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    arm(&mut prefix);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('v'), KeyModifiers::NONE)),
        MuxAction::StartCopy
    );
    arm(&mut prefix);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('/'), KeyModifiers::NONE)),
        MuxAction::StartSearch
    );
    arm(&mut prefix);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('n'), KeyModifiers::NONE)),
        MuxAction::FocusNext
    );
    arm(&mut prefix);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('d'), KeyModifiers::NONE)),
        MuxAction::Detach
    );
}

#[test]
fn copy_keys_are_vi_like_and_escape_cancels_selection_first() {
    let none = KeyModifiers::NONE;
    assert_eq!(
        copy_action(key(KeyCode::Char('l'), none), false),
        CopyAction::Move(0, 1)
    );
    assert_eq!(
        copy_action(key(KeyCode::Left, none), false),
        CopyAction::Move(0, -1)
    );
    assert_eq!(
        copy_action(key(KeyCode::Char('j'), none), false),
        CopyAction::Move(1, 0)
    );
    assert_eq!(
        copy_action(key(KeyCode::Up, none), false),
        CopyAction::Move(-1, 0)
    );
    assert_eq!(
        copy_action(key(KeyCode::PageUp, none), false),
        CopyAction::PageUp
    );
    assert_eq!(
        copy_action(key(KeyCode::PageDown, none), false),
        CopyAction::PageDown
    );
    assert_eq!(
        copy_action(key(KeyCode::Char('v'), none), false),
        CopyAction::Select
    );
    assert_eq!(
        copy_action(key(KeyCode::Char(' '), none), true),
        CopyAction::Select
    );
    assert_eq!(
        copy_action(key(KeyCode::Char('y'), none), false),
        CopyAction::Copy
    );
    assert_eq!(
        copy_action(key(KeyCode::Enter, none), false),
        CopyAction::Copy
    );
    assert_eq!(
        copy_action(key(KeyCode::Esc, none), true),
        CopyAction::Cancel
    );
    assert_eq!(
        copy_action(key(KeyCode::Esc, none), false),
        CopyAction::Exit
    );
    assert_eq!(
        copy_action(key(KeyCode::Char('q'), none), false),
        CopyAction::Exit
    );
    assert_eq!(
        copy_action(key(KeyCode::Char('a'), none), false),
        CopyAction::Ignore
    );
    assert_eq!(
        copy_action(key(KeyCode::Char('b'), KeyModifiers::CONTROL), false),
        CopyAction::Ignore
    );
}

#[test]
fn selection_normalises_direction_and_stays_bounded() {
    let mut state = CopyState::default();
    state.enter(-3);
    assert!(state.active);
    assert_eq!(state.head, CopyPoint { line: -3, col: 0 });

    state.move_by(2, 4, -3, 0, 79);
    assert_eq!(state.head, CopyPoint { line: -1, col: 4 });
    state.toggle_select();
    state.move_by(-3, -2, -3, 0, 79);
    assert_eq!(
        state.range(),
        TextRange {
            start_line: -3,
            start_col: 2,
            end_line: -1,
            end_col: 4,
        }
    );
    state.move_by(i32::MAX, i32::MAX, -3, 0, 79);
    assert_eq!(state.head, CopyPoint { line: 0, col: 79 });

    state.exit();
    assert!(!state.active);
    assert!(state.anchor.is_none());
}

#[test]
fn marker_and_status_are_bounded_and_carry_no_pane_text() {
    let mut state = CopyState::default();
    state.enter(-2);
    assert_eq!(copy_marker("panel", Some("panel"), &state), " copia");
    state.toggle_select();
    let marker = copy_marker("panel", Some("panel"), &state);
    assert_eq!(marker, " copia 1c");
    state.move_by(2, 0, -2, 2, 20);
    assert_eq!(copy_marker("panel", Some("panel"), &state), " copia 3L");
    assert!(marker.chars().count() <= 1 + MAX_COPY_MARKER_CHARS);
    assert!(state.status_line().len() <= 96);
    assert_eq!(copy_marker("panel", Some("otro"), &state), "");
}

#[test]
fn selection_rows_follow_scrollback_and_viewport() {
    let mut state = CopyState::default();
    state.enter(-2);
    state.toggle_select();
    state.move_by(1, 3, -10, 10, 20);

    assert_eq!(
        selection_rows(&state, 2, 6, 20, (0, 0)),
        vec![(0, 0, 19), (1, 0, 3)]
    );
    assert_eq!(
        selection_rows(&state, 2, 6, 20, (4, 0)),
        vec![(0, 0, 15)],
        "columns before the horizontal viewport are dropped"
    );
    assert!(
        selection_rows(&state, 5, 2, 20, (0, 0)).is_empty(),
        "lines outside the visible window are not drawn"
    );
}

#[test]
fn point_at_maps_mouse_to_a_logical_line_or_rejects_it() {
    let inner = Rect::new(2, 1, 80, 24);
    assert_eq!(
        point_at(7, 4, inner, (1, 2), 8),
        Some(CopyPoint { line: -3, col: 6 })
    );
    assert_eq!(point_at(0, 0, inner, (0, 0), 0), None);
    assert_eq!(point_at(82, 4, inner, (0, 0), 0), None);
    assert_eq!(point_at(7, 25, inner, (0, 0), 0), None);
}

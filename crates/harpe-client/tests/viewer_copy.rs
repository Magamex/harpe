//! Contracts for the attached viewer's copy mode: a dedicated key, bounded
//! vi-like motion over the shared state, a one-line status, a reversed
//! selection painted in the same frame, and a render cache that survives it.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use harpe_client::copy::{
    clears_copy_notice, copy_action, selection_rows, viewer_copy_action, CopyAction, CopyState,
    ViewerCopyAction,
};
use harpe_client::render::{RenderStats, Renderer};
use harpe_emulator::{Emulator, TextRange};
use ratatui::backend::TestBackend;
use ratatui::style::Modifier;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

fn flat(buffer: &ratatui::buffer::Buffer) -> String {
    let mut out = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            out.push_str(buffer[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

#[test]
fn f4_toggles_copy_and_the_detach_chord_still_passes() {
    let none = KeyModifiers::NONE;
    assert_eq!(
        viewer_copy_action(key(KeyCode::F(4), none), false, false),
        ViewerCopyAction::Open
    );
    assert_eq!(
        viewer_copy_action(key(KeyCode::F(4), none), true, false),
        ViewerCopyAction::Exit
    );
    assert_eq!(
        viewer_copy_action(key(KeyCode::Esc, none), true, true),
        ViewerCopyAction::Action(CopyAction::Cancel)
    );
    assert_eq!(
        viewer_copy_action(key(KeyCode::Char('y'), none), true, false),
        ViewerCopyAction::Action(CopyAction::Copy)
    );
    assert_eq!(
        viewer_copy_action(key(KeyCode::Char('v'), none), true, false),
        ViewerCopyAction::Action(CopyAction::Select)
    );
    let detach = key(
        KeyCode::Char('Q'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_eq!(
        viewer_copy_action(detach, true, false),
        ViewerCopyAction::Pass
    );
    let release = KeyEvent {
        kind: KeyEventKind::Release,
        ..key(KeyCode::Char('j'), none)
    };
    assert_eq!(
        viewer_copy_action(release, true, false),
        ViewerCopyAction::Ignore
    );
    // The release that follows `y` must not erase the result notice.
    assert!(!clears_copy_notice(release));
    assert!(clears_copy_notice(key(KeyCode::Char('y'), none)));
}

#[test]
fn shared_state_normalises_selection_and_carries_no_text() {
    // The mux already tests the full state; the viewer uses the very same type.
    let mut state = CopyState::default();
    state.enter(-4);
    state.move_by(2, 3, -4, 0, 79);
    state.toggle_select();
    state.move_by(-2, -1, -4, 0, 79);
    assert_eq!(
        state.range(),
        TextRange {
            start_line: -4,
            start_col: 2,
            end_line: -2,
            end_col: 3,
        }
    );
    assert!(state.status_line().len() <= 96);
    assert_eq!(
        copy_action(key(KeyCode::Char('0'), KeyModifiers::NONE), true),
        CopyAction::Move(0, i32::MIN)
    );
}

#[test]
fn selection_rows_use_the_viewer_viewport_without_horizontal_scroll() {
    let mut state = CopyState::default();
    state.enter(-2);
    state.toggle_select();
    state.move_by(1, 3, -10, 10, 20);
    assert_eq!(
        selection_rows(&state, 2, 6, 20, (0, 0)),
        vec![(0, 0, 19), (1, 0, 3)]
    );
    state.exit();
    assert!(selection_rows(&state, 2, 6, 20, (0, 0)).is_empty());
}

#[test]
fn copy_status_and_selection_replace_the_bar_in_one_frame() {
    let mut emulator = Emulator::new(24, 8, 24);
    emulator.process(b"hola mundo").unwrap();
    let snapshot = emulator.snapshot();
    let mut renderer = Renderer::new(TestBackend::new(24, 8), 10_000).unwrap();
    let mut stats = RenderStats::default();

    renderer
        .draw_if_changed_with_bar(&snapshot, &mut stats, Some("/hola  ?1/1"))
        .unwrap();
    let rows = vec![(0u16, 0u16, 3u16)];
    assert!(renderer
        .draw_if_changed_with_copy(
            &snapshot,
            &mut stats,
            Some("copia · línea 0 col 0 · v marca · y copia · Esc sale"),
            &rows,
        )
        .unwrap());
    let buffer = renderer.buffer();
    assert!(!flat(buffer).contains("/hola"));
    let bottom: String = (0..buffer.area.width)
        .map(|x| buffer[(x, 7)].symbol().to_owned())
        .collect();
    assert!(bottom.starts_with("copia"));
    assert!(buffer[(0, 0)].modifier.contains(Modifier::REVERSED));
    assert!(buffer[(3, 0)].modifier.contains(Modifier::REVERSED));
    assert!(!buffer[(4, 0)].modifier.contains(Modifier::REVERSED));
}

#[test]
fn leaving_copy_keeps_the_idle_cache_and_the_snapshot() {
    let mut emulator = Emulator::new(24, 8, 24);
    emulator.process(b"hola").unwrap();
    let snapshot = emulator.snapshot();
    let mut renderer = Renderer::new(TestBackend::new(24, 8), 10_000).unwrap();
    let mut stats = RenderStats::default();
    let rows = vec![(0u16, 0u16, 3u16)];

    renderer
        .draw_if_changed_with_copy(&snapshot, &mut stats, Some("copia · línea 0 col 0"), &rows)
        .unwrap();
    assert!(renderer
        .draw_if_changed_with_copy(&snapshot, &mut stats, None, &[])
        .unwrap());
    let skipped = stats.frames_skipped_unchanged;
    assert!(!renderer
        .draw_if_changed_with_copy(&snapshot, &mut stats, None, &[])
        .unwrap());
    assert!(!renderer
        .draw_if_changed_with_copy(&snapshot, &mut stats, None, &[])
        .unwrap());
    assert_eq!(stats.frames_skipped_unchanged, skipped + 2);
    assert!(flat(renderer.buffer()).contains("hola"));
}

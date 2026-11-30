//! Contracts for the attached viewer's literal scrollback search: bounded
//! state, frozen matches, dedicated keys and a one-line overlay that never
//! blocks the detach chord.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use harpe_client::search::{
    fit_bar, render_search_bar, viewer_search_action, SearchState, ViewerSearchAction,
    MAX_QUERY_CHARS,
};
use harpe_emulator::Emulator;
use ratatui::backend::TestBackend;
use ratatui::Terminal;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

#[test]
fn query_is_bounded_and_matches_stay_frozen_until_the_query_changes() {
    let mut emulator = Emulator::new(40, 6, 100);
    emulator.process(b"alpha beta alpha").unwrap();

    let mut state = SearchState::default();
    state.open();
    for _ in 0..MAX_QUERY_CHARS + 10 {
        state.push('a');
    }
    assert_eq!(state.query.chars().count(), MAX_QUERY_CHARS);
    assert!(!state.push('a'));
    assert!(state.pop());
    assert_eq!(state.query.chars().count(), MAX_QUERY_CHARS - 1);

    state.query.clear();
    for ch in "alpha".chars() {
        state.push(ch);
    }
    state.refresh(&emulator);
    assert_eq!(state.matches.len(), 2);
    assert_eq!(state.marker(), "?1/2");

    emulator.process(b" alpha").unwrap();
    assert_eq!(
        state.matches.len(),
        2,
        "new child output must not move matches"
    );
    assert_eq!(state.current().map(|m| m.line), Some(0));
}

#[test]
fn reopening_starts_fresh_without_the_previous_query_or_matches() {
    let mut emulator = Emulator::new(20, 4, 50);
    emulator.process(b"alpha beta alpha").unwrap();
    let mut state = SearchState::default();
    state.restart();
    for ch in "alpha".chars() {
        state.push(ch);
    }
    state.refresh(&emulator);
    assert_eq!(state.matches.len(), 2);
    state.next_match();
    assert_eq!(state.index, 1);

    state.close();
    state.restart();
    assert!(state.open);
    assert!(state.query.is_empty());
    assert!(state.matches.is_empty());
    assert_eq!(state.index, 0);
    assert_eq!(state.marker(), "?0");
}

#[test]
fn navigation_wraps_and_empty_queries_have_no_matches() {
    let mut emulator = Emulator::new(20, 4, 50);
    emulator.process(b"x x x").unwrap();
    let mut state = SearchState::default();
    state.open();
    state.push('x');
    state.refresh(&emulator);
    assert_eq!(state.matches.len(), 3);
    assert!(state.next_match());
    assert_eq!(state.index, 1);
    assert!(state.prev_match());
    assert_eq!(state.index, 0);
    assert!(state.prev_match());
    assert_eq!(state.index, 2);
    assert!(state.next_match());
    assert_eq!(state.index, 0);

    let mut blank = SearchState::default();
    blank.refresh(&emulator);
    assert!(blank.matches.is_empty());
    assert_eq!(blank.marker(), "?0");
    assert!(blank.input_line().starts_with('/'));
}

#[test]
fn dedicated_keys_open_close_jump_and_navigate_without_reaching_the_child() {
    assert_eq!(
        viewer_search_action(key(KeyCode::F(2), KeyModifiers::NONE), false),
        ViewerSearchAction::Open
    );
    assert_eq!(
        viewer_search_action(key(KeyCode::F(2), KeyModifiers::NONE), true),
        ViewerSearchAction::Close
    );
    assert_eq!(
        viewer_search_action(key(KeyCode::Esc, KeyModifiers::NONE), true),
        ViewerSearchAction::Close
    );
    assert_eq!(
        viewer_search_action(key(KeyCode::Enter, KeyModifiers::NONE), true),
        ViewerSearchAction::Jump
    );
    assert_eq!(
        viewer_search_action(key(KeyCode::F(3), KeyModifiers::NONE), true),
        ViewerSearchAction::Next
    );
    assert_eq!(
        viewer_search_action(key(KeyCode::F(3), KeyModifiers::SHIFT), true),
        ViewerSearchAction::Prev
    );
    assert_eq!(
        viewer_search_action(key(KeyCode::Backspace, KeyModifiers::NONE), true),
        ViewerSearchAction::Backspace
    );
    assert_eq!(
        viewer_search_action(key(KeyCode::Char('a'), KeyModifiers::NONE), true),
        ViewerSearchAction::Input('a')
    );
    assert_eq!(
        viewer_search_action(key(KeyCode::Char('a'), KeyModifiers::NONE), false),
        ViewerSearchAction::Pass
    );
    let release = KeyEvent {
        kind: KeyEventKind::Release,
        ..key(KeyCode::Char('a'), KeyModifiers::NONE)
    };
    assert_eq!(
        viewer_search_action(release, true),
        ViewerSearchAction::Ignore
    );
    let detach = key(
        KeyCode::Char('Q'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_eq!(
        viewer_search_action(detach, true),
        ViewerSearchAction::Pass,
        "the caller must still see the detach chord"
    );
}

#[test]
fn search_reaches_scrollback_above_the_visible_screen() {
    let mut emulator = Emulator::new(30, 30, 10_000);
    let mut output = String::new();
    for i in 0..40 {
        output.push_str(&format!("filler-a-{i}\r\n"));
    }
    output.push_str("MARCA_ALFA\r\n");
    for i in 0..30 {
        output.push_str(&format!("filler-b-{i}\r\n"));
    }
    output.push_str("MARCA_BETA\r\n");
    for i in 0..20 {
        output.push_str(&format!("filler-c-{i}\r\n"));
    }
    emulator.process(output.as_bytes()).unwrap();

    let mut state = SearchState::default();
    state.restart();
    for ch in "marca".chars() {
        state.push(ch);
    }
    state.refresh(&emulator);
    assert_eq!(state.matches.len(), 2, "{:?}", state.matches);
    assert!(state.matches.iter().any(|m| m.line < 0));

    // The viewer replays the daemon scrollback at the requested geometry and
    // then a resize event changes it. Both markers must remain searchable.
    let mut replayed = Emulator::new(100, 30, 10_000);
    replayed.process(output.as_bytes()).unwrap();
    replayed.resize(145, 60);
    state.refresh(&replayed);
    assert_eq!(state.matches.len(), 2, "{:?}", state.matches);
}

#[test]
fn bar_is_a_single_bounded_line() {
    let text = format!("/{}  ?1/2", "a".repeat(MAX_QUERY_CHARS + 20));
    let line = fit_bar(&text, 20);
    assert_eq!(line.chars().count(), 20);
    assert!(line.ends_with('…'));
    assert!(!line.contains('\n'));

    let mut terminal = Terminal::new(TestBackend::new(30, 5)).unwrap();
    terminal
        .draw(|frame| render_search_bar(frame, frame.area(), "/abc  ?1/2"))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let flat: String = (0..buffer.area.width)
        .map(|x| buffer[(x, 4)].symbol().to_owned())
        .collect();
    assert!(flat.starts_with("/abc  ?1/2"));
}

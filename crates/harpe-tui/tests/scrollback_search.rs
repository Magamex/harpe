//! Contracts for the mux's scrollback search: prefix mapping, bounded input,
//! stable navigation and a title marker that does not depend on agent state.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use harpe_emulator::SearchMatch;
use harpe_tui::mux::{is_detach_chord, MuxAction, Prefix};
use harpe_tui::mux_run::search_marker;
use harpe_tui::search::{SearchState, MAX_MARKER_CHARS, MAX_QUERY_CHARS};

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

fn hit(line: i32) -> SearchMatch {
    SearchMatch { line, column: 0 }
}

fn state_with(matches: Vec<SearchMatch>) -> SearchState {
    let mut state = SearchState::default();
    state.set_matches(matches);
    state
}

#[test]
fn prefix_maps_search_keys_without_stealing_focus_keys() {
    let control = KeyModifiers::CONTROL;
    let mut prefix = Prefix::new(KeyCode::Char('b'), control);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('b'), control)),
        MuxAction::Ignored
    );
    assert_eq!(
        prefix.handle(key(KeyCode::Char('/'), KeyModifiers::NONE)),
        MuxAction::StartSearch
    );
    assert_eq!(
        prefix.handle(key(KeyCode::Char('b'), control)),
        MuxAction::Ignored
    );
    assert_eq!(
        prefix.handle(key(KeyCode::Char(']'), KeyModifiers::NONE)),
        MuxAction::NextMatch
    );
    assert_eq!(
        prefix.handle(key(KeyCode::Char('b'), control)),
        MuxAction::Ignored
    );
    assert_eq!(
        prefix.handle(key(KeyCode::Char('['), KeyModifiers::NONE)),
        MuxAction::PrevMatch
    );
    assert_eq!(
        prefix.handle(key(KeyCode::Char('b'), control)),
        MuxAction::Ignored
    );
    assert_eq!(
        prefix.handle(key(KeyCode::Char('g'), KeyModifiers::NONE)),
        MuxAction::FocusNotice
    );

    let mut plain = Prefix::new(KeyCode::Char('b'), control);
    assert_eq!(
        plain.handle(key(KeyCode::Char('n'), KeyModifiers::NONE)),
        MuxAction::PassThrough,
        "plain n keeps reaching the child"
    );
}

#[test]
fn the_exit_chord_is_recognised_while_the_search_bar_is_open() {
    assert!(is_detach_chord(key(
        KeyCode::Char('Q'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT
    )));
    assert!(!is_detach_chord(key(
        KeyCode::Char('q'),
        KeyModifiers::NONE
    )));
}

#[test]
fn query_is_bounded_and_backspace_only_edits_when_open() {
    let mut state = SearchState::default();
    assert!(!state.push('x'), "closed search ignores input");
    state.open();
    for _ in 0..MAX_QUERY_CHARS + 10 {
        state.push('x');
    }
    assert_eq!(state.query.chars().count(), MAX_QUERY_CHARS);
    assert!(state.pop());
    assert_eq!(state.query.chars().count(), MAX_QUERY_CHARS - 1);
    state.close();
    assert!(!state.pop());
}

#[test]
fn navigation_wraps_and_clamps_after_a_refresh() {
    let mut state = state_with(vec![hit(-4), hit(2)]);
    assert_eq!(state.current().expect("first hit").line, -4);
    assert!(state.next_match());
    assert_eq!(state.index, 1);
    assert!(state.next_match());
    assert_eq!(state.index, 0, "next wraps around");
    assert!(state.prev_match());
    assert_eq!(state.index, 1);

    state.set_matches(vec![hit(7)]);
    assert_eq!(state.index, 0, "index clamps after refresh");
    state.set_matches(Vec::new());
    assert!(state.current().is_none());
    assert!(!state.next_match());
    assert!(!state.prev_match());
}

#[test]
fn marker_reports_position_and_stays_bounded() {
    let mut state = state_with((0..25).map(hit).collect());
    state.query = "error".to_owned();
    assert_eq!(state.marker(), "?1/25");
    assert!(state.marker().chars().count() <= MAX_MARKER_CHARS);

    let empty = SearchState::default();
    assert_eq!(empty.marker(), "?0");
    assert!(empty.input_line().starts_with('/'));
    assert!(state.input_line().contains("?1/25"));
}

#[test]
fn title_marker_follows_the_owning_panel_and_survives_plain_mode() {
    let mut state = state_with(vec![hit(0)]);
    state.query = "error".to_owned();

    assert_eq!(search_marker("s1", Some("s1"), &state), " ?1/1");
    assert_eq!(search_marker("s2", Some("s1"), &state), "");
    assert_eq!(search_marker("s1", None, &state), "");
    assert!(
        search_marker("s1", Some("s1"), &state).contains('?'),
        "geometry stays visible in --plain"
    );

    let blank = SearchState::default();
    assert_eq!(search_marker("s1", Some("s1"), &blank), "");
}

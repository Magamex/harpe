//! Contracts for the multiplexor's pure state: layouts, prefix keys and panes.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use harpe_tui::layout::{compute_layout, LayoutMode};
use harpe_tui::mux::{MuxAction, MuxState, PaneMeta, Prefix};
use ratatui::layout::Rect;

fn pane(id: &str) -> PaneMeta {
    PaneMeta {
        id: id.to_owned(),
        label: id.to_owned(),
    }
}

#[test]
fn layout_cycles_through_all_modes() {
    let mut mode = LayoutMode::EvenHorizontal;
    let first = mode;
    for _ in 0..LayoutMode::ALL.len() {
        mode = mode.next();
    }
    assert_eq!(mode, first);
    assert!(LayoutMode::ALL.contains(&LayoutMode::Tiled));
}

#[test]
fn even_layouts_cover_the_area_without_overlap() {
    let area = Rect::new(1, 1, 12, 9);
    for mode in [LayoutMode::EvenHorizontal, LayoutMode::EvenVertical] {
        let rects = compute_layout(mode, area, 3);
        assert_eq!(rects.len(), 3);
        let covered: usize = rects
            .iter()
            .map(|r| usize::from(r.width) * usize::from(r.height))
            .sum();
        assert_eq!(covered, usize::from(area.width) * usize::from(area.height));
        for (i, left) in rects.iter().enumerate() {
            for right in rects.iter().skip(i + 1) {
                assert!(
                    left.intersection(*right).is_empty(),
                    "{left:?} overlaps {right:?}"
                );
            }
        }
    }
}

#[test]
fn main_layout_gives_the_first_pane_more_room() {
    let area = Rect::new(0, 0, 12, 9);
    let horizontal = compute_layout(LayoutMode::MainHorizontal, area, 3);
    assert_eq!(horizontal.len(), 3);
    assert!(horizontal[0].width > horizontal[1].width);

    let vertical = compute_layout(LayoutMode::MainVertical, area, 3);
    assert_eq!(vertical.len(), 3);
    assert!(vertical[0].height > vertical[1].height);
}

#[test]
fn tiled_layout_fills_the_grid_and_single_pane_fills_the_area() {
    let area = Rect::new(0, 0, 12, 9);
    let rects = compute_layout(LayoutMode::Tiled, area, 6);
    assert_eq!(rects.len(), 6);
    let covered: usize = rects
        .iter()
        .map(|r| usize::from(r.width) * usize::from(r.height))
        .sum();
    assert_eq!(covered, usize::from(area.width) * usize::from(area.height));

    assert_eq!(
        compute_layout(LayoutMode::EvenHorizontal, area, 1),
        vec![area]
    );
    assert!(compute_layout(LayoutMode::EvenHorizontal, area, 0).is_empty());
}

#[test]
fn prefix_arms_then_dispatches_actions() {
    let prefix_key = KeyCode::Char('b');
    let prefix_mods = KeyModifiers::CONTROL;
    let mut prefix = Prefix::new(prefix_key, prefix_mods);

    assert_eq!(
        prefix.handle(KeyEvent::new(prefix_key, prefix_mods)),
        MuxAction::Ignored
    );
    assert!(prefix.is_armed());
    assert_eq!(
        prefix.handle(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE)),
        MuxAction::FocusNext
    );
    assert!(!prefix.is_armed());

    assert_eq!(
        prefix.handle(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE)),
        MuxAction::PassThrough
    );
    assert_eq!(
        prefix.handle(KeyEvent::new(
            KeyCode::Char('q'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT
        )),
        MuxAction::Detach
    );
}

#[test]
fn prefix_f_toggles_the_focused_panel_flow() {
    let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    prefix.handle(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    assert_eq!(
        prefix.handle(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE)),
        MuxAction::ToggleFlow
    );
    assert!(!prefix.is_armed());
    assert_eq!(
        prefix.handle(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE)),
        MuxAction::PassThrough
    );
}

#[test]
fn prefix_digits_select_a_pane_and_unknown_keys_are_swallowed() {
    let mut prefix = Prefix::new(KeyCode::Char('a'), KeyModifiers::CONTROL);
    prefix.handle(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
    assert_eq!(
        prefix.handle(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE)),
        MuxAction::FocusIndex(3)
    );
    prefix.handle(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
    assert_eq!(
        prefix.handle(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE)),
        MuxAction::Ignored
    );
}

#[test]
fn focus_and_click_follow_the_layout() {
    let mut state = MuxState::new(vec![pane("a"), pane("b"), pane("c")]);
    assert_eq!(state.focused, 0);

    state.focus_relative(1);
    assert_eq!(state.focused, 1);
    state.focus_relative(1);
    assert_eq!(state.focused, 2);
    state.focus_relative(1);
    assert_eq!(state.focused, 2);
    state.focus_relative(-2);
    assert_eq!(state.focused, 0);
    state.focus_relative(-1);
    assert_eq!(state.focused, 0);
    state.focus_index(99);
    assert_eq!(state.focused, 2);

    let area = Rect::new(0, 0, 12, 9);
    let rects = state.rects(area);
    let third = rects[2];
    assert_eq!(state.pane_at(third.x + 1, third.y + 1, area), Some(2));
    assert_eq!(state.pane_at(u16::MAX, u16::MAX, area), None);

    let before = state.layout;
    state.cycle_layout();
    assert_ne!(state.layout, before);
}

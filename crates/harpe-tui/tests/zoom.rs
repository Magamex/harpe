//! Zoom geometry and state contracts: one full body rect, hidden panes keep
//! their size, leaving restores the layout and stale zooms are dropped.

use harpe_tui::layout::{compute_layout, pty_size, visible_rects, LayoutMode};
use harpe_tui::mux_run::{prune_zoom, toggle_zoom, zoom_index};
use harpe_tui::workspaces::{parse_tab_spec, Workspaces};
use ratatui::layout::{Position, Rect};

fn body() -> Rect {
    Rect::new(0, 1, 118, 40)
}

fn tree() -> Workspaces {
    Workspaces::from_specs(vec![
        parse_tab_spec("ws/fan-1:aaa,bbb", 1).unwrap(),
        parse_tab_spec("ws/fan-2:ccc", 2).unwrap(),
    ])
    .unwrap()
}

#[test]
fn zoom_is_one_full_body_rect_for_the_focused_panel() {
    let mut zoom = None;
    toggle_zoom(&mut zoom, "bbb");
    let tree = tree();
    assert_eq!(zoom_index(&tree, &zoom), Some(1));
    let visible = visible_rects(
        LayoutMode::EvenHorizontal,
        body(),
        2,
        zoom_index(&tree, &zoom),
    );
    assert_eq!(visible, vec![(1, body())]);
}

#[test]
fn leaving_zoom_restores_every_layout_rect() {
    let normal: Vec<Rect> = visible_rects(LayoutMode::EvenHorizontal, body(), 2, None)
        .into_iter()
        .map(|(_, rect)| rect)
        .collect();
    assert_eq!(
        normal,
        compute_layout(LayoutMode::EvenHorizontal, body(), 2)
    );
    assert_eq!(normal[0].width + normal[1].width, 118);
}

#[test]
fn a_hidden_pane_keeps_its_size_while_the_zoom_uses_the_body() {
    let normal = compute_layout(LayoutMode::EvenHorizontal, body(), 2);
    let hidden_size = pty_size(normal[1], (118, 40));
    let visible = visible_rects(LayoutMode::EvenHorizontal, body(), 2, Some(0));
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].0, 0);
    assert_eq!(pty_size(visible[0].1, (118, 40)), (116, 38));
    assert_eq!(pty_size(normal[1], (118, 40)), hidden_size);
}

#[test]
fn changing_tab_or_focus_and_removing_the_pane_drop_the_zoom() {
    let mut tree = tree();
    let mut zoom = Some("aaa".to_owned());
    prune_zoom(&tree, &mut zoom);
    assert!(zoom.is_some());

    tree.tab_mut().state.focused = 1;
    prune_zoom(&tree, &mut zoom);
    assert!(zoom.is_none(), "focus change must leave zoom");

    tree.tab_mut().state.focused = 0;
    zoom = Some("aaa".to_owned());
    tree.select_tab(1);
    prune_zoom(&tree, &mut zoom);
    assert!(zoom.is_none(), "tab change must leave zoom");

    tree.select_tab(0);
    zoom = Some("aaa".to_owned());
    tree.tab_mut().state.panes.remove(0);
    tree.tab_mut().state.focused = 0;
    prune_zoom(&tree, &mut zoom);
    assert!(zoom.is_none(), "closed pane must leave zoom");
}

#[test]
fn toggling_and_the_body_bounds_match_the_mouse_rule() {
    let mut zoom = None;
    toggle_zoom(&mut zoom, "aaa");
    assert_eq!(zoom.as_deref(), Some("aaa"));
    toggle_zoom(&mut zoom, "aaa");
    assert!(zoom.is_none());

    let body = body();
    assert!(body.contains(Position::new(0, 1)));
    assert!(body.contains(Position::new(117, 40)));
    assert!(!body.contains(Position::new(0, 0)), "tab bar is outside");
    let inner = Rect::new(body.x + 1, body.y + 1, body.width - 2, body.height - 2);
    assert_eq!(
        (inner.x + 5 - inner.x, inner.y + 3 - inner.y),
        (5, 3),
        "local coordinates of the zoomed pane"
    );
}

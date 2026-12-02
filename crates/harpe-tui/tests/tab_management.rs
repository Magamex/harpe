//! Contracts for interactive tab creation, closing and session picking.

use std::collections::HashSet;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
use harpe_tui::layout::LayoutMode;
use harpe_tui::mux::{is_primary_click, MuxAction, Prefix};
use harpe_tui::picker::{picker_rect, picker_row_at, Picker, PickerEntry, PickerInput, PickerMode};
use harpe_tui::workspaces::{parse_tab_spec, topbar_controls, topbar_hit, TopbarHit, Workspaces};
use ratatui::layout::Rect;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

fn tree() -> Result<Workspaces> {
    Workspaces::from_specs(vec![
        parse_tab_spec("repo:aaa,bbb", 1)?,
        parse_tab_spec("tests:ccc", 2)?,
        parse_tab_spec("otro/docs:ddd", 3)?,
    ])
}

#[test]
fn add_tab_creates_a_named_tab_and_selects_it() -> Result<()> {
    let mut tree = tree()?;
    tree.add_tab(vec!["eee".into(), "fff".into()], LayoutMode::EvenVertical)?;

    assert_eq!(tree.workspaces[0].tabs.len(), 3);
    assert_eq!(tree.workspaces[0].active, 2);
    assert_eq!(tree.active_ids(), vec!["eee", "fff"]);
    assert_eq!(tree.tab().name, "tab3");
    assert_eq!(tree.tab().state.layout, LayoutMode::EvenVertical);
    Ok(())
}

#[test]
fn add_named_tab_rejects_duplicates_long_names_and_empty_groups() -> Result<()> {
    let mut tree = tree()?;
    tree.add_named_tab(
        "fan-abcdef01".into(),
        vec!["eee".into(), "fff".into()],
        LayoutMode::Tiled,
    )?;
    assert_eq!(tree.tab().name, "fan-abcdef01");
    assert_eq!(tree.tab().state.layout, LayoutMode::Tiled);
    assert_eq!(tree.active_ids(), vec!["eee", "fff"]);
    assert_eq!(tree.workspaces[0].active, 2);

    let duplicate = tree
        .add_named_tab("fan-abcdef01".into(), vec!["ggg".into()], LayoutMode::Tiled)
        .unwrap_err();
    assert!(
        duplicate.to_string().contains("ya hay un tab"),
        "{duplicate}"
    );
    assert!(tree
        .add_named_tab("f".repeat(25), vec!["ggg".into()], LayoutMode::Tiled)
        .is_err());
    assert!(tree
        .add_named_tab("fan-vacio".into(), Vec::new(), LayoutMode::Tiled)
        .is_err());
    // A refused name never mutates the tree.
    assert_eq!(tree.tab().name, "fan-abcdef01");
    assert_eq!(tree.active_ids(), vec!["eee", "fff"]);
    Ok(())
}

#[test]
fn add_ids_to_active_tab_skips_duplicates() -> Result<()> {
    let mut tree = tree()?;
    assert_eq!(
        tree.add_ids_to_active_tab(vec!["aaa".into(), "eee".into()]),
        1
    );
    assert_eq!(tree.active_ids(), vec!["aaa", "bbb", "eee"]);
    assert_eq!(tree.add_ids_to_active_tab(vec!["eee".into()]), 0);
    Ok(())
}

#[test]
fn removing_a_session_prunes_empty_groups_and_keeps_focus_valid() -> Result<()> {
    let mut tree = tree()?;
    tree.select_tab(1);
    tree.workspaces[0].tabs[1].state.focused = 0;

    assert_eq!(tree.remove_session("ccc"), 1);
    assert_eq!(tree.prune_empty(), 1);
    assert_eq!(tree.tab().name, "repo");
    assert_eq!(tree.pane_count(), 3);

    tree.workspaces[0].tabs[0].state.focused = 1;
    assert_eq!(tree.remove_session("aaa"), 1);
    assert_eq!(tree.tab().state.focused, 0);
    assert_eq!(tree.active_ids(), vec!["bbb"]);

    assert_eq!(tree.remove_session("bbb"), 1);
    assert_eq!(tree.prune_empty(), 2);
    assert_eq!(tree.pane_count(), 1);
    assert_eq!(tree.active_ids(), vec!["ddd"]);
    assert_eq!(tree.remove_session("desconocida"), 0);
    Ok(())
}

#[test]
fn retain_sessions_removes_dead_panes_but_not_the_last_layout() -> Result<()> {
    let mut tree = tree()?;
    let live: HashSet<String> = ["aaa", "ccc", "ddd"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(tree.retain_sessions(&live), 1);
    assert!(!tree.all_ids().iter().any(|id| id == "bbb"));
    assert_eq!(tree.pane_count(), 3);

    let all_live: HashSet<String> = tree.all_ids().into_iter().collect();
    assert_eq!(tree.retain_sessions(&all_live), 0);
    assert_eq!(tree.retain_sessions(&HashSet::new()), 0);
    assert_eq!(tree.pane_count(), 3, "all-dead keeps the layout valid");
    Ok(())
}

#[test]
fn close_active_tab_falls_back_to_a_neighbor() -> Result<()> {
    let mut tree = tree()?;
    tree.close_active_tab()?;
    assert_eq!(tree.active_ids(), vec!["ccc"]);
    assert_eq!(tree.workspaces.len(), 2);
    Ok(())
}

#[test]
fn closing_the_last_tab_of_a_workspace_removes_the_workspace() -> Result<()> {
    let mut tree = tree()?;
    tree.next_workspace(); // otro/docs
    tree.close_active_tab()?;

    assert_eq!(tree.workspaces.len(), 1);
    assert_eq!(tree.active, 0);
    assert_eq!(tree.active_ids(), vec!["aaa", "bbb"]);
    Ok(())
}

#[test]
fn the_last_tab_cannot_be_closed() -> Result<()> {
    let mut tree = Workspaces::from_specs(vec![parse_tab_spec("aaa", 1)?])?;
    assert!(tree.close_active_tab().is_err());
    assert_eq!(tree.active_ids(), vec!["aaa"]);
    Ok(())
}

#[test]
fn topbar_buttons_are_separate_from_tab_clicks() -> Result<()> {
    let tree = tree()?;
    let labels = tree.tab_labels();
    let area = Rect::new(0, 0, 80, 24);

    assert_eq!(
        topbar_controls(area),
        (
            Rect::new(46, 0, 12, 1),
            Rect::new(58, 0, 12, 1),
            Rect::new(70, 0, 10, 1),
        )
    );
    assert_eq!(topbar_hit(0, 0, area, &labels), Some(TopbarHit::Tab(0)));
    assert_eq!(topbar_hit(46, 0, area, &labels), Some(TopbarHit::NewTab));
    assert_eq!(topbar_hit(57, 0, area, &labels), Some(TopbarHit::NewTab));
    assert_eq!(topbar_hit(58, 0, area, &labels), Some(TopbarHit::CloseTab));
    assert_eq!(topbar_hit(69, 0, area, &labels), Some(TopbarHit::CloseTab));
    assert_eq!(topbar_hit(70, 0, area, &labels), None);
    assert_eq!(topbar_hit(46, 1, area, &labels), None);
    Ok(())
}

#[test]
fn only_a_left_press_activates_controls() {
    assert!(is_primary_click(MouseEventKind::Down(MouseButton::Left)));
    assert!(!is_primary_click(MouseEventKind::Moved));
    assert!(!is_primary_click(MouseEventKind::Up(MouseButton::Left)));
    assert!(!is_primary_click(MouseEventKind::Down(MouseButton::Right)));
    assert!(!is_primary_click(MouseEventKind::ScrollDown));
}

fn entries() -> Vec<PickerEntry> {
    vec![
        PickerEntry::new("aaa", "cmd.exe /c opencode", "Working"),
        PickerEntry::new("bbb", "cmd.exe /c opencode", "Done"),
        PickerEntry::new("ccc", "cmd.exe /c opencode", "Working"),
    ]
}

#[test]
fn picker_supports_multi_select_and_cursor_fallback() {
    let mut picker = Picker::new(PickerMode::NewTab, entries());
    assert_eq!(picker.ids(), vec!["aaa"]);

    picker.move_cursor(1);
    picker.toggle();
    picker.move_cursor(1);
    picker.toggle();
    assert_eq!(picker.ids(), vec!["bbb", "ccc"]);

    picker.toggle();
    assert_eq!(picker.ids(), vec!["bbb"]);
}

#[test]
fn picker_navigation_wraps_and_escape_clears() {
    let mut picker = Picker::new(PickerMode::AddToTab, entries());
    picker.move_cursor(-1);
    assert_eq!(picker.ids(), vec!["ccc"]);
    picker.move_cursor(1);
    assert_eq!(picker.ids(), vec!["aaa"]);

    picker.dismiss();
    assert!(picker.ids().is_empty());
}

#[test]
fn picker_keys_confirm_or_cancel() {
    let mut picker = Picker::new(PickerMode::NewTab, entries());
    assert_eq!(
        picker.handle_key(key(KeyCode::Down, KeyModifiers::NONE)),
        PickerInput::None
    );
    assert_eq!(
        picker.handle_key(key(KeyCode::Char(' '), KeyModifiers::NONE)),
        PickerInput::None
    );
    assert_eq!(
        picker.handle_key(key(KeyCode::Enter, KeyModifiers::NONE)),
        PickerInput::Confirm(vec!["bbb".into()])
    );

    let mut picker = Picker::new(PickerMode::NewTab, entries());
    assert_eq!(
        picker.handle_key(key(KeyCode::Esc, KeyModifiers::NONE)),
        PickerInput::Cancel
    );
    assert!(picker.is_dismissed());
}

#[test]
fn picker_rows_are_clickable_inside_the_overlay() {
    let area = Rect::new(0, 0, 100, 40);
    let rect = picker_rect(area);
    assert_eq!(rect, Rect::new(15, 13, 70, 14));
    assert_eq!(picker_row_at(20, rect.y + 1, rect, 3), Some(0));
    assert_eq!(picker_row_at(20, rect.y + 3, rect, 3), Some(2));
    assert_eq!(picker_row_at(20, rect.y + 4, rect, 3), None);
    assert_eq!(picker_row_at(rect.right(), rect.y + 1, rect, 3), None);
}

#[test]
fn prefix_opens_new_add_and_close_tab_actions() {
    let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    let prefix_key = key(KeyCode::Char('b'), KeyModifiers::CONTROL);

    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('c'), KeyModifiers::NONE)),
        MuxAction::NewTab
    );

    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('a'), KeyModifiers::NONE)),
        MuxAction::AddToTab
    );

    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('x'), KeyModifiers::NONE)),
        MuxAction::CloseTab
    );
}

#[test]
fn prefix_moves_the_focused_panel_to_next_and_previous_tab() {
    let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    let prefix_key = key(KeyCode::Char('b'), KeyModifiers::CONTROL);

    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('m'), KeyModifiers::NONE)),
        MuxAction::MoveToNextTab
    );
    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('M'), KeyModifiers::SHIFT)),
        MuxAction::MoveToPrevTab
    );

    // Tab, workspace and tab actions keep their keys.
    for (ch, modifiers, expected) in [
        ('t', KeyModifiers::NONE, MuxAction::NextTab),
        ('T', KeyModifiers::SHIFT, MuxAction::PrevTab),
        ('w', KeyModifiers::NONE, MuxAction::NextWorkspace),
        ('W', KeyModifiers::SHIFT, MuxAction::PrevWorkspace),
        ('c', KeyModifiers::NONE, MuxAction::NewTab),
        ('a', KeyModifiers::NONE, MuxAction::AddToTab),
        ('x', KeyModifiers::NONE, MuxAction::CloseTab),
    ] {
        assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
        assert_eq!(prefix.handle(key(KeyCode::Char(ch), modifiers)), expected);
    }
}

#[test]
fn prefix_moves_the_focused_panel_to_next_and_previous_workspace() {
    let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    let prefix_key = key(KeyCode::Char('b'), KeyModifiers::CONTROL);

    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('>'), KeyModifiers::SHIFT)),
        MuxAction::MoveToNextWorkspace
    );
    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('<'), KeyModifiers::SHIFT)),
        MuxAction::MoveToPrevWorkspace
    );

    // Workspace, tab, panel-move and tab actions keep their keys.
    for (ch, modifiers, expected) in [
        ('w', KeyModifiers::NONE, MuxAction::NextWorkspace),
        ('W', KeyModifiers::SHIFT, MuxAction::PrevWorkspace),
        ('t', KeyModifiers::NONE, MuxAction::NextTab),
        ('T', KeyModifiers::SHIFT, MuxAction::PrevTab),
        ('m', KeyModifiers::NONE, MuxAction::MoveToNextTab),
        ('M', KeyModifiers::SHIFT, MuxAction::MoveToPrevTab),
        ('c', KeyModifiers::NONE, MuxAction::NewTab),
        ('a', KeyModifiers::NONE, MuxAction::AddToTab),
        ('x', KeyModifiers::NONE, MuxAction::CloseTab),
    ] {
        assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
        assert_eq!(prefix.handle(key(KeyCode::Char(ch), modifiers)), expected);
    }
}

#[test]
fn prefix_reorders_the_active_tab_left_and_right() {
    let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    let prefix_key = key(KeyCode::Char('b'), KeyModifiers::CONTROL);

    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char(','), KeyModifiers::NONE)),
        MuxAction::MoveTabLeft
    );
    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('.'), KeyModifiers::NONE)),
        MuxAction::MoveTabRight
    );

    // Panel moves, tab/workspace cycling and tab actions keep their keys.
    for (ch, modifiers, expected) in [
        ('m', KeyModifiers::NONE, MuxAction::MoveToNextTab),
        ('M', KeyModifiers::SHIFT, MuxAction::MoveToPrevTab),
        ('>', KeyModifiers::SHIFT, MuxAction::MoveToNextWorkspace),
        ('<', KeyModifiers::SHIFT, MuxAction::MoveToPrevWorkspace),
        ('t', KeyModifiers::NONE, MuxAction::NextTab),
        ('T', KeyModifiers::SHIFT, MuxAction::PrevTab),
        ('w', KeyModifiers::NONE, MuxAction::NextWorkspace),
        ('W', KeyModifiers::SHIFT, MuxAction::PrevWorkspace),
        ('c', KeyModifiers::NONE, MuxAction::NewTab),
        ('a', KeyModifiers::NONE, MuxAction::AddToTab),
        ('x', KeyModifiers::NONE, MuxAction::CloseTab),
    ] {
        assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
        assert_eq!(prefix.handle(key(KeyCode::Char(ch), modifiers)), expected);
    }
}

#[test]
fn prefix_opens_rename_for_tab_and_workspace() {
    let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    let prefix_key = key(KeyCode::Char('b'), KeyModifiers::CONTROL);

    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('r'), KeyModifiers::NONE)),
        MuxAction::RenameTab
    );
    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('R'), KeyModifiers::SHIFT)),
        MuxAction::RenameWorkspace
    );

    for (ch, modifiers, expected) in [
        ('n', KeyModifiers::NONE, MuxAction::FocusNext),
        ('p', KeyModifiers::NONE, MuxAction::FocusPrev),
        ('t', KeyModifiers::NONE, MuxAction::NextTab),
        ('T', KeyModifiers::SHIFT, MuxAction::PrevTab),
        ('w', KeyModifiers::NONE, MuxAction::NextWorkspace),
        ('W', KeyModifiers::SHIFT, MuxAction::PrevWorkspace),
        ('m', KeyModifiers::NONE, MuxAction::MoveToNextTab),
        ('M', KeyModifiers::SHIFT, MuxAction::MoveToPrevTab),
        ('>', KeyModifiers::SHIFT, MuxAction::MoveToNextWorkspace),
        ('<', KeyModifiers::SHIFT, MuxAction::MoveToPrevWorkspace),
        (',', KeyModifiers::NONE, MuxAction::MoveTabLeft),
        ('.', KeyModifiers::NONE, MuxAction::MoveTabRight),
        ('c', KeyModifiers::NONE, MuxAction::NewTab),
        ('a', KeyModifiers::NONE, MuxAction::AddToTab),
        ('x', KeyModifiers::NONE, MuxAction::CloseTab),
    ] {
        assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
        assert_eq!(prefix.handle(key(KeyCode::Char(ch), modifiers)), expected);
    }
}

#[test]
fn prefix_creates_a_workspace_with_the_focused_panel() {
    let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    let prefix_key = key(KeyCode::Char('b'), KeyModifiers::CONTROL);

    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('N'), KeyModifiers::SHIFT)),
        MuxAction::NewWorkspaceWithPanel
    );

    for (ch, modifiers, expected) in [
        ('n', KeyModifiers::NONE, MuxAction::FocusNext),
        ('p', KeyModifiers::NONE, MuxAction::FocusPrev),
        ('w', KeyModifiers::NONE, MuxAction::NextWorkspace),
        ('W', KeyModifiers::SHIFT, MuxAction::PrevWorkspace),
        ('m', KeyModifiers::NONE, MuxAction::MoveToNextTab),
        ('M', KeyModifiers::SHIFT, MuxAction::MoveToPrevTab),
        ('>', KeyModifiers::SHIFT, MuxAction::MoveToNextWorkspace),
        ('<', KeyModifiers::SHIFT, MuxAction::MoveToPrevWorkspace),
        (',', KeyModifiers::NONE, MuxAction::MoveTabLeft),
        ('.', KeyModifiers::NONE, MuxAction::MoveTabRight),
        ('r', KeyModifiers::NONE, MuxAction::RenameTab),
        ('R', KeyModifiers::SHIFT, MuxAction::RenameWorkspace),
        ('c', KeyModifiers::NONE, MuxAction::NewTab),
        ('a', KeyModifiers::NONE, MuxAction::AddToTab),
        ('x', KeyModifiers::NONE, MuxAction::CloseTab),
    ] {
        assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
        assert_eq!(prefix.handle(key(KeyCode::Char(ch), modifiers)), expected);
    }
}

//! Contracts for client-side tabs and workspaces over the mux.

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use harpe_tui::layout::LayoutMode;
use harpe_tui::layout_store;
use harpe_tui::mux::{MuxAction, Prefix};
use harpe_tui::mux_run::resolve_tabs;
use harpe_tui::rename::{RenameForm, RenameTarget};
use harpe_tui::workspaces::{parse_tab_spec, tab_at, tab_ranges, Workspaces};
use ratatui::layout::Rect;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

#[test]
fn tab_spec_defaults_to_one_workspace_and_numbered_tab() -> Result<()> {
    let spec = parse_tab_spec("aaa,bbb", 1)?;
    assert_eq!(spec.workspace, "workspace1");
    assert_eq!(spec.name, "tab1");
    assert_eq!(spec.ids, vec!["aaa", "bbb"]);
    Ok(())
}

#[test]
fn tab_spec_accepts_named_tab_and_workspace() -> Result<()> {
    let spec = parse_tab_spec("proyecto/repo:aaa, bbb", 3)?;
    assert_eq!(spec.workspace, "proyecto");
    assert_eq!(spec.name, "repo");
    assert_eq!(spec.ids, vec!["aaa", "bbb"]);
    Ok(())
}

#[tokio::test]
async fn tab_groups_and_flat_ids_are_mutually_exclusive() {
    // No daemon is needed: the conflict is rejected before any connection.
    let result = resolve_tabs("unused", vec!["aaa,bbb".into()], vec!["ccc".into()]).await;
    assert!(result.is_err());
}

#[test]
fn tab_spec_without_session_ids_is_rejected() {
    assert!(parse_tab_spec("", 1).is_err());
    assert!(parse_tab_spec("repo:", 1).is_err());
}

#[test]
fn workspaces_group_tabs_and_cycle_with_wrap() -> Result<()> {
    let specs = vec![
        parse_tab_spec("aaa,bbb", 1)?,
        parse_tab_spec("ccc", 2)?,
        parse_tab_spec("ws2/ddd", 3)?,
    ];
    let mut tree = Workspaces::from_specs(specs)?;
    assert_eq!(tree.workspaces.len(), 2);
    assert_eq!(tree.workspaces[0].tabs.len(), 2);
    assert_eq!(tree.workspaces[1].tabs.len(), 1);
    assert_eq!(tree.active_ids(), vec!["aaa", "bbb"]);

    tree.next_tab();
    assert_eq!(tree.active_ids(), vec!["ccc"]);
    tree.next_tab();
    assert_eq!(tree.active_ids(), vec!["aaa", "bbb"]);
    tree.prev_tab();
    assert_eq!(tree.active_ids(), vec!["ccc"]);

    tree.next_workspace();
    assert_eq!(tree.active_ids(), vec!["ddd"]);
    tree.prev_workspace();
    assert_eq!(tree.active_ids(), vec!["ccc"]);
    Ok(())
}

#[test]
fn each_tab_keeps_its_own_focus_and_layout() -> Result<()> {
    let specs = vec![parse_tab_spec("aaa,bbb", 1)?, parse_tab_spec("ccc,ddd", 2)?];
    let mut tree = Workspaces::from_specs(specs)?;
    tree.tab_mut().state.focus_relative(1);
    tree.tab_mut().state.cycle_layout();
    assert_eq!(tree.tab().state.focused, 1);

    tree.next_tab();
    assert_eq!(tree.tab().state.focused, 0);
    let layout = tree.tab().state.layout;
    tree.prev_tab();
    assert_ne!(tree.tab().state.layout, layout);
    Ok(())
}

#[test]
fn tab_bar_click_maps_to_the_visible_tab() -> Result<()> {
    let specs = vec![
        parse_tab_spec("repo:aaa", 1)?,
        parse_tab_spec("test:bbb", 2)?,
        parse_tab_spec("docs:ccc", 3)?,
    ];
    let tree = Workspaces::from_specs(specs)?;
    let labels = tree.tab_labels();
    let area = Rect::new(0, 0, 80, 24);
    let ranges = tab_ranges(&labels, 70);
    assert_eq!(ranges.len(), 3);

    for (index, (start, end)) in ranges.iter().enumerate() {
        assert_eq!(tab_at(*start, 0, area, &labels), Some(index));
        assert_eq!(tab_at(end - 1, 0, area, &labels), Some(index));
    }
    assert_eq!(tab_at(u16::MAX, 0, area, &labels), None);
    assert_eq!(tab_at(2, 1, area, &labels), None);
    Ok(())
}

#[test]
fn prefix_switches_tabs_and_workspaces() {
    let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    let prefix_key = key(KeyCode::Char('b'), KeyModifiers::CONTROL);
    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('t'), KeyModifiers::NONE)),
        MuxAction::NextTab
    );

    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('T'), KeyModifiers::SHIFT)),
        MuxAction::PrevTab
    );

    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('t'), KeyModifiers::SHIFT)),
        MuxAction::PrevTab
    );

    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('w'), KeyModifiers::NONE)),
        MuxAction::NextWorkspace
    );

    assert_eq!(prefix.handle(prefix_key), MuxAction::Ignored);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('W'), KeyModifiers::SHIFT)),
        MuxAction::PrevWorkspace
    );
}

#[test]
fn moving_the_focused_panel_keeps_the_target_layout_and_focus() -> Result<()> {
    let mut tree = Workspaces::from_specs(vec![
        parse_tab_spec("aaa,bbb", 1)?,
        parse_tab_spec("ccc", 2)?,
    ])?;
    tree.select_tab(1);
    tree.tab_mut().state.layout = LayoutMode::EvenVertical;
    tree.select_tab(0);
    tree.tab_mut().state.focused = 0;

    let moved = tree.move_focused_to_tab(1)?;
    assert_eq!(moved.name, "tab2");
    assert!(!moved.source_removed);

    assert_eq!(tree.tab().name, "tab1");
    assert_eq!(tree.active_ids(), vec!["bbb"]);
    tree.select_tab(1);
    assert_eq!(tree.active_ids(), vec!["ccc", "aaa"]);
    assert_eq!(tree.tab().state.layout, LayoutMode::EvenVertical);
    assert_eq!(
        tree.tab().state.focused,
        0,
        "the moved pane does not steal focus"
    );
    assert_eq!(tree.locate_session("aaa"), Some((0, 1, 1)));
    Ok(())
}

#[test]
fn moving_the_only_panel_removes_the_source_tab_and_refuses_bad_targets() -> Result<()> {
    let mut tree =
        Workspaces::from_specs(vec![parse_tab_spec("aaa", 1)?, parse_tab_spec("ccc", 2)?])?;
    tree.select_tab(0);

    let moved = tree.move_focused_to_tab(1)?;
    assert!(moved.source_removed);
    assert_eq!(tree.tab().name, "tab2");
    assert_eq!(tree.active_ids(), vec!["ccc", "aaa"]);

    let mut single = Workspaces::from_specs(vec![parse_tab_spec("aaa", 1)?])?;
    assert!(single.move_focused_to_tab(1).is_err());
    assert!(single.move_focused_to_tab(-1).is_err());
    assert_eq!(single.active_ids(), vec!["aaa"]);

    let mut dup =
        Workspaces::from_specs(vec![parse_tab_spec("aaa", 1)?, parse_tab_spec("aaa", 2)?])?;
    dup.select_tab(0);
    assert!(dup.move_focused_to_tab(1).is_err());
    assert_eq!(dup.workspaces[0].tabs.len(), 2);
    assert_eq!(dup.locate_session("aaa"), Some((0, 0, 0)));
    Ok(())
}

#[test]
fn moving_the_focused_panel_to_the_next_workspace_keeps_the_target_layout_and_focus() -> Result<()>
{
    let mut tree = Workspaces::from_specs(vec![
        parse_tab_spec("w1/tab1:aaa,bbb", 1)?,
        parse_tab_spec("w2/tab2:ccc", 2)?,
    ])?;
    tree.workspaces[1].tabs[0].state.layout = LayoutMode::EvenVertical;
    tree.workspaces[0].tabs[0].state.focused = 0;

    let moved = tree.move_focused_to_workspace(1)?;
    assert_eq!(moved, "w2/tab2");

    assert_eq!(tree.active, 0, "the source workspace stays active");
    assert_eq!(tree.active_ids(), vec!["bbb"]);
    assert_eq!(tree.locate_session("aaa"), Some((1, 0, 1)));

    tree.next_workspace();
    assert_eq!(tree.active_ids(), vec!["ccc", "aaa"]);
    assert_eq!(
        tree.workspaces[1].tabs[0].state.layout,
        LayoutMode::EvenVertical
    );
    assert_eq!(
        tree.workspaces[1].tabs[0].state.focused, 0,
        "the moved pane does not steal focus"
    );
    Ok(())
}

#[test]
fn moving_the_only_panel_removes_the_source_workspace_and_refuses_bad_targets() -> Result<()> {
    let mut tree = Workspaces::from_specs(vec![
        parse_tab_spec("w1/tab1:aaa", 1)?,
        parse_tab_spec("w2/tab2:ccc", 2)?,
    ])?;

    let moved = tree.move_focused_to_workspace(1)?;
    assert_eq!(moved, "w2/tab2");
    assert_eq!(tree.workspaces.len(), 1);
    assert_eq!(tree.active, 0);
    assert_eq!(tree.tab().name, "tab2");
    assert_eq!(tree.active_ids(), vec!["ccc", "aaa"]);

    let mut single = Workspaces::from_specs(vec![parse_tab_spec("aaa", 1)?])?;
    assert!(single.move_focused_to_workspace(1).is_err());
    assert!(single.move_focused_to_workspace(-1).is_err());
    assert_eq!(single.active_ids(), vec!["aaa"]);

    let mut dup = Workspaces::from_specs(vec![
        parse_tab_spec("w1/tab1:aaa", 1)?,
        parse_tab_spec("w2/tab2:aaa", 2)?,
    ])?;
    assert!(dup.move_focused_to_workspace(1).is_err());
    assert_eq!(dup.workspaces.len(), 2);
    assert_eq!(dup.locate_session("aaa"), Some((0, 0, 0)));
    Ok(())
}

#[test]
fn moving_the_active_tab_keeps_its_state_and_the_new_order() -> Result<()> {
    let mut tree = Workspaces::from_specs(vec![
        parse_tab_spec("aaa,bbb", 1)?,
        parse_tab_spec("ccc,ddd,eee", 2)?,
        parse_tab_spec("fff,ggg", 3)?,
    ])?;
    tree.workspaces[0].tabs[0].state.layout = LayoutMode::EvenVertical;
    tree.workspaces[0].tabs[1].state.layout = LayoutMode::MainHorizontal;
    tree.workspaces[0].tabs[2].state.layout = LayoutMode::Tiled;
    tree.workspaces[0].tabs[1].state.focused = 2;
    tree.select_tab(1);

    let moved = tree.move_active_tab(-1)?;
    assert_eq!(moved, "tab2");
    assert_eq!(tree.workspaces[0].active, 0);
    assert_eq!(tree.tab().name, "tab2");
    assert_eq!(tree.active_ids(), vec!["ccc", "ddd", "eee"]);
    assert_eq!(tree.tab().state.layout, LayoutMode::MainHorizontal);
    assert_eq!(tree.tab().state.focused, 2);
    let names: Vec<&str> = tree.workspaces[0]
        .tabs
        .iter()
        .map(|tab| tab.name.as_str())
        .collect();
    assert_eq!(names, vec!["tab2", "tab1", "tab3"]);

    let moved = tree.move_active_tab(1)?;
    assert_eq!(moved, "tab2");
    assert_eq!(tree.workspaces[0].active, 1);
    assert_eq!(tree.tab().name, "tab2");
    assert_eq!(tree.active_ids(), vec!["ccc", "ddd", "eee"]);
    let names: Vec<&str> = tree.workspaces[0]
        .tabs
        .iter()
        .map(|tab| tab.name.as_str())
        .collect();
    assert_eq!(names, vec!["tab1", "tab2", "tab3"]);
    Ok(())
}

#[test]
fn reorder_refuses_the_edges_and_a_single_tab() -> Result<()> {
    let mut tree = Workspaces::from_specs(vec![
        parse_tab_spec("aaa", 1)?,
        parse_tab_spec("bbb", 2)?,
        parse_tab_spec("ccc", 3)?,
    ])?;

    assert!(tree.move_active_tab(-1).is_err());
    assert_eq!(
        tree.workspaces[0].active, 0,
        "a rejected move changes nothing"
    );

    tree.select_tab(2);
    assert!(tree.move_active_tab(1).is_err());
    assert_eq!(tree.workspaces[0].active, 2);

    let mut single = Workspaces::from_specs(vec![parse_tab_spec("aaa", 1)?])?;
    assert!(single.move_active_tab(-1).is_err());
    assert!(single.move_active_tab(1).is_err());
    assert_eq!(single.workspaces[0].active, 0);
    assert_eq!(single.active_ids(), vec!["aaa"]);
    Ok(())
}

#[test]
fn renaming_the_active_tab_changes_its_label_and_keeps_state() -> Result<()> {
    let mut tree = Workspaces::from_specs(vec![
        parse_tab_spec("aaa,bbb", 1)?,
        parse_tab_spec("ccc", 2)?,
    ])?;
    tree.tab_mut().state.layout = LayoutMode::MainHorizontal;
    tree.tab_mut().state.focused = 1;

    tree.rename_active_tab("api")?;
    assert_eq!(tree.tab().name, "api");
    assert_eq!(tree.tab().state.layout, LayoutMode::MainHorizontal);
    assert_eq!(tree.tab().state.focused, 1);
    assert_eq!(tree.active_ids(), vec!["aaa", "bbb"]);

    tree.select_tab(1);
    assert_eq!(tree.tab().name, "tab2", "the other tab is untouched");
    tree.select_tab(0);

    // Capturing the layout sees the new name; nothing is written until `s`.
    let saved = layout_store::capture(&tree);
    assert_eq!(saved.workspaces[0].tabs[0].name, "api");
    assert_eq!(saved.workspaces[0].tabs[1].name, "tab2");
    Ok(())
}

#[test]
fn renaming_rejects_empty_duplicates_and_keeps_the_old_name() -> Result<()> {
    let mut tree = Workspaces::from_specs(vec![
        parse_tab_spec("tab1:aaa", 1)?,
        parse_tab_spec("otro:bbb", 2)?,
        parse_tab_spec("workspace2/tab3:ccc", 3)?,
    ])?;
    let before = tree.tab().name.clone();
    assert_eq!(tree.workspace_label(), " ws 1/2 ", "automatic name");

    assert!(tree.rename_active_tab("").is_err());
    assert!(tree.rename_active_tab("   ").is_err());
    assert!(
        tree.rename_active_tab("otro").is_err(),
        "duplicate in another tab of the same workspace"
    );
    assert!(tree.rename_active_tab("API_KEY=abc123").is_err());
    assert_eq!(tree.tab().name, before, "the old name is kept");

    // Controls never leave the form.
    let mut form = RenameForm::new(RenameTarget::Tab, &before);
    assert!(!form.push('\t'));
    assert_eq!(form.text(), before);

    assert!(
        tree.rename_active_workspace("workspace2").is_err(),
        "duplicate workspace"
    );
    assert_eq!(tree.workspaces[tree.active].name, "workspace1");
    tree.rename_active_workspace("backend")?;
    assert_eq!(tree.workspaces[tree.active].name, "backend");
    assert_eq!(tree.workspace_label(), "ws backend");
    assert_eq!(tree.workspaces[1].name, "workspace2");

    // A longer name is clipped inside the fixed 10-cell slot, with `…`.
    tree.rename_active_workspace("un-nombre-largo")?;
    assert_eq!(tree.workspace_label(), "ws un-nom…");
    assert_eq!(tree.workspace_label().chars().count(), 10);
    Ok(())
}

#[test]
fn a_new_workspace_takes_the_focused_panel_and_keeps_the_source() -> Result<()> {
    let mut tree = Workspaces::from_specs(vec![
        parse_tab_spec("workspace1/tab1:aaa,bbb", 1)?,
        parse_tab_spec("workspace2/tab2:ccc", 2)?,
    ])?;
    tree.tab_mut().state.layout = LayoutMode::EvenVertical;
    tree.tab_mut().state.focused = 1;

    let name = tree.new_workspace_with_focused()?;
    assert_eq!(name, "workspace3", "the generated name is unique");
    assert_eq!(tree.workspaces.len(), 3);
    assert_eq!(tree.active, 2, "the new workspace is active");
    assert_eq!(tree.tab().name, "tab1");
    assert_eq!(tree.active_ids(), vec!["bbb"]);
    assert_eq!(tree.tab().state.layout, LayoutMode::EvenVertical);
    assert_eq!(tree.tab().state.focused, 0, "focus is the moved pane");

    // The source keeps its other panel and its workspace, now inactive.
    assert_eq!(tree.locate_session("aaa"), Some((0, 0, 0)));
    assert_eq!(tree.workspaces[0].tabs[0].state.focused, 0);
    assert_eq!(tree.workspaces[1].name, "workspace2");
    assert_eq!(tree.locate_session("bbb"), Some((2, 0, 0)));
    Ok(())
}

#[test]
fn a_new_workspace_from_the_only_panel_prunes_the_source() -> Result<()> {
    let mut tree = Workspaces::from_specs(vec![parse_tab_spec("aaa", 1)?])?;
    let layout = tree.tab().state.layout;

    let name = tree.new_workspace_with_focused()?;
    assert_eq!(name, "workspace2");
    assert_eq!(
        tree.workspaces.len(),
        1,
        "no empty source workspace is left"
    );
    assert_eq!(tree.active, 0);
    assert_eq!(tree.workspaces[0].name, "workspace2");
    assert_eq!(tree.tab().name, "tab1");
    assert_eq!(tree.active_ids(), vec!["aaa"]);
    assert_eq!(tree.tab().state.layout, layout);

    let saved = layout_store::capture(&tree);
    assert_eq!(saved.workspaces.len(), 1);
    assert_eq!(saved.workspaces[0].name, "workspace2");
    assert_eq!(saved.workspaces[0].tabs[0].ids, vec!["aaa"]);
    assert_eq!(saved.workspaces[0].tabs[0].layout, layout);
    Ok(())
}

#[test]
fn pruning_every_session_leaves_an_empty_tree() -> Result<()> {
    let mut tree = Workspaces::from_specs(vec![parse_tab_spec("aaa,bbb", 1)?])?;
    assert_eq!(tree.remove_session("aaa"), 1);
    assert_eq!(tree.remove_session("bbb"), 1);
    assert!(tree.prune_empty() >= 1);
    assert!(tree.is_empty());
    assert_eq!(tree.workspaces.len(), 0);
    assert_eq!(tree.active, 0);
    assert_eq!(tree.pane_count(), 0);
    Ok(())
}

#[test]
fn an_empty_tree_reports_no_active_ids_without_panicking() -> Result<()> {
    let mut tree = Workspaces::from_specs(vec![parse_tab_spec("aaa", 1)?])?;
    tree.remove_session("aaa");
    tree.prune_empty();
    assert!(tree.is_empty());
    assert!(tree.active_ids().is_empty());
    assert!(tree.active_ids().is_empty());
    assert_eq!(tree.locate_session("aaa"), None);
    Ok(())
}

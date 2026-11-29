//! Contracts for client-side persistence of the multiplexor layout.

use std::collections::HashSet;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use harpe_tui::layout::LayoutMode;
use harpe_tui::layout_store::{
    capture, load, path, restore, retain_live, write, LayoutFile, FILE_NAME, SCHEMA,
};
use harpe_tui::mux::{MuxAction, Prefix};
use harpe_tui::workspaces::{parse_tab_spec, Workspaces};

struct TempDir {
    path: std::path::PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("harpe-layout-{label}-{nanos}"));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

fn tree() -> Result<Workspaces> {
    let mut tree = Workspaces::from_specs(vec![
        parse_tab_spec("repo:aaa,bbb", 1)?,
        parse_tab_spec("tests:ccc", 2)?,
        parse_tab_spec("otro/docs:ddd", 3)?,
    ])?;
    tree.next_workspace();
    tree.next_tab();
    tree.tab_mut().state.focused = 0;
    tree.tab_mut().state.layout = LayoutMode::MainVertical;
    Ok(tree)
}

#[test]
fn capture_and_restore_keep_workspaces_tabs_focus_and_layout() -> Result<()> {
    let original = tree()?;
    let saved = capture(&original);
    assert_eq!(saved.schema, SCHEMA);

    let restored = restore(&saved)?;
    assert_eq!(restored.active, original.active);
    assert_eq!(restored.workspaces.len(), original.workspaces.len());
    for (before, after) in original.workspaces.iter().zip(&restored.workspaces) {
        assert_eq!(before.name, after.name);
        assert_eq!(before.active, after.active);
        assert_eq!(before.tabs.len(), after.tabs.len());
        for (old_tab, new_tab) in before.tabs.iter().zip(&after.tabs) {
            assert_eq!(old_tab.name, new_tab.name);
            assert_eq!(old_tab.state.focused, new_tab.state.focused);
            assert_eq!(old_tab.state.layout, new_tab.state.layout);
            let old_ids: Vec<_> = old_tab
                .state
                .panes
                .iter()
                .map(|pane| pane.id.as_str())
                .collect();
            let new_ids: Vec<_> = new_tab
                .state
                .panes
                .iter()
                .map(|pane| pane.id.as_str())
                .collect();
            assert_eq!(old_ids, new_ids);
        }
    }
    Ok(())
}

#[test]
fn restore_clamps_indices_and_drops_empty_groups() -> Result<()> {
    let file: LayoutFile = serde_json::from_str(
        r#"{
            "schema": "harpe-mux-layout/v1",
            "active": 9,
            "workspaces": [
                { "name": "vacio", "active": 0, "tabs": [] },
                { "name": "vivo", "active": 9, "tabs": [
                    { "name": "sin-panes", "ids": [], "focused": 0, "layout": "tiled" },
                    { "name": "bueno", "ids": ["aaa", "bbb"], "focused": 9, "layout": "main-horizontal" }
                ] }
            ]
        }"#,
    )?;
    let tree = restore(&file)?;
    assert_eq!(tree.active, 0);
    assert_eq!(tree.workspaces.len(), 1);
    assert_eq!(tree.workspaces[0].name, "vivo");
    assert_eq!(tree.workspaces[0].active, 0);
    assert_eq!(tree.workspaces[0].tabs.len(), 1);
    assert_eq!(tree.workspaces[0].tabs[0].name, "bueno");
    assert_eq!(tree.workspaces[0].tabs[0].state.focused, 1);
    assert_eq!(
        tree.workspaces[0].tabs[0].state.layout,
        LayoutMode::MainHorizontal
    );
    Ok(())
}

#[test]
fn restored_layout_drops_dead_sessions_without_inventing_panes() -> Result<()> {
    let mut tree = tree()?;
    let live: HashSet<String> = ["aaa".to_owned(), "ddd".to_owned()].into_iter().collect();
    let dropped = retain_live(&mut tree, &live);

    // "repo" keeps one live pane, "tests" disappears and "otro/docs" keeps its
    // only pane; no id that was absent from the daemon survives.
    assert_eq!(dropped, 3); // two dead panes plus the tab left empty
    assert_eq!(tree.workspaces.len(), 2);
    assert_eq!(tree.workspaces[0].tabs.len(), 1);
    assert_eq!(tree.workspaces[0].tabs[0].state.panes.len(), 1);
    assert_eq!(tree.workspaces[0].tabs[0].state.panes[0].id, "aaa");
    assert_eq!(tree.workspaces[0].tabs[0].state.focused, 0);
    assert_eq!(tree.active_ids(), vec!["ddd"]); // active workspace was "otro/docs"
    Ok(())
}

#[test]
fn load_rejects_unknown_schema_and_unknown_fields() -> Result<()> {
    let dir = TempDir::new("schema");
    let target = path(&dir.path);
    assert_eq!(target, dir.path.join(FILE_NAME));
    assert!(load(&dir.path)?.is_none());

    fs::write(
        &target,
        r#"{"schema":"otro/v9","workspaces":[],"active":0}"#,
    )?;
    assert!(load(&dir.path).is_err());

    fs::write(
        &target,
        r#"{"schema":"harpe-mux-layout/v1","workspaces":[],"active":0,"token":"secreto"}"#,
    )?;
    assert!(load(&dir.path).is_err());

    let saved = capture(&tree()?);
    fs::write(
        &target,
        format!("{}\n", serde_json::to_string_pretty(&saved)?),
    )?;
    assert_eq!(load(&dir.path)?, Some(saved));
    Ok(())
}

#[test]
fn write_is_atomic_and_backup_keeps_the_previous_version() -> Result<()> {
    let dir = TempDir::new("write");
    let repo = dir.path.join("repo");
    fs::create_dir_all(&repo)?;
    let root = repo.join(".harpe");
    let target = path(&root);

    let first = capture(&tree()?);
    let written = write(&root, &first)?;
    assert_eq!(written, target);
    assert_eq!(load(&root)?, Some(first.clone()));

    let check = harpe_guard::require_safe(&repo, &target, false)?;
    assert!(check.allowed);
    let backup_path = root.join(format!("{FILE_NAME}.harpe-backup"));
    if let Some(backup) = harpe_guard::backup(&check.path)? {
        assert_eq!(backup, backup_path);
        assert_eq!(fs::read_to_string(&backup)?, fs::read_to_string(&target)?);
    } else {
        panic!("expected a backup of the first version");
    }

    let mut second = first.clone();
    second.active = 0;
    write(&root, &second)?;
    assert_eq!(load(&root)?, Some(second));
    assert_ne!(
        fs::read_to_string(&backup_path)?,
        fs::read_to_string(&target)?
    );
    assert!(!root.join(".mux-layout.json.harpe-tmp").exists());
    Ok(())
}

#[test]
fn captured_json_has_no_tokens_notes_or_screen_content() -> Result<()> {
    let text = serde_json::to_string(&capture(&tree()?))?;
    for forbidden in ["token", "nota", "screen", "contenido", "aaaaaaaaaaaa"] {
        assert!(
            !text.to_ascii_lowercase().contains(forbidden),
            "{forbidden}"
        );
    }
    assert!(text.contains("aaa"));
    Ok(())
}

#[test]
fn prefix_s_arms_save_without_consuming_tab_keys() {
    let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    assert_eq!(
        prefix.handle(key(KeyCode::Char('b'), KeyModifiers::CONTROL)),
        MuxAction::Ignored
    );
    assert_eq!(
        prefix.handle(key(KeyCode::Char('s'), KeyModifiers::NONE)),
        MuxAction::SaveLayout
    );

    let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    prefix.handle(key(KeyCode::Char('b'), KeyModifiers::CONTROL));
    assert_eq!(
        prefix.handle(key(KeyCode::Char('t'), KeyModifiers::NONE)),
        MuxAction::NextTab
    );
}

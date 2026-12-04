//! Client-side persistence of tabs, workspaces, focus and layout.
//!
//! The daemon keeps owning flat sessions. This file only stores how the mux
//! grouped them: session ids, names, focus and layout mode. It never holds a
//! delegated token, a note, a path or screen content. Reading is always safe;
//! writing is a deliberate action that goes through the guardrails at the call
//! site and replaces the file atomically.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::layout::LayoutMode;
use crate::mux::{MuxState, PaneMeta};
use crate::workspaces::{Tab, Workspace, Workspaces};

/// Declared schema of the on-disk layout. A different version is rejected
/// instead of guessed at: the mux can always start from live sessions.
pub const SCHEMA: &str = "harpe-mux-layout/v1";
pub const FILE_NAME: &str = "mux-layout.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutFile {
    pub schema: String,
    pub workspaces: Vec<WorkspaceLayout>,
    pub active: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceLayout {
    pub name: String,
    pub tabs: Vec<TabLayout>,
    pub active: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabLayout {
    pub name: String,
    pub ids: Vec<String>,
    pub focused: usize,
    pub layout: LayoutMode,
}

/// Path of the layout file under a workflow root.
pub fn path(root: &Path) -> PathBuf {
    root.join(FILE_NAME)
}

/// Read the layout. A missing file is normal and yields `None`; a present file
/// must declare the current schema and only the declared fields.
pub fn load(root: &Path) -> Result<Option<LayoutFile>> {
    let target = path(root);
    let raw = match fs::read_to_string(&target) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("read {}", target.display())),
    };
    let file: LayoutFile =
        serde_json::from_str(&raw).with_context(|| format!("parse {}", target.display()))?;
    if file.schema != SCHEMA {
        bail!(
            "unsupported mux layout schema {:?}; expected {SCHEMA}",
            file.schema
        );
    }
    Ok(Some(file))
}

/// Freeze the current mux tree. Session ids are copied as-is; entries the
/// daemon no longer knows will be dropped when the layout is restored.
pub fn capture(tree: &Workspaces) -> LayoutFile {
    LayoutFile {
        schema: SCHEMA.to_owned(),
        workspaces: tree
            .workspaces
            .iter()
            .map(|workspace| WorkspaceLayout {
                name: workspace.name.clone(),
                active: workspace.active,
                tabs: workspace
                    .tabs
                    .iter()
                    .map(|tab| TabLayout {
                        name: tab.name.clone(),
                        ids: tab.state.panes.iter().map(|pane| pane.id.clone()).collect(),
                        focused: tab.state.focused,
                        layout: tab.state.layout,
                    })
                    .collect(),
            })
            .collect(),
        active: tree.active,
    }
}

/// Rebuild a tree from a saved layout. Empty groups are skipped and indices
/// are clamped, so a hand-edited file cannot panic or invent a pane.
pub fn restore(file: &LayoutFile) -> Result<Workspaces> {
    if file.schema != SCHEMA {
        bail!(
            "unsupported mux layout schema {:?}; expected {SCHEMA}",
            file.schema
        );
    }
    let mut workspaces = Vec::new();
    let mut tabs_total = 0usize;
    for saved in &file.workspaces {
        if saved.name.trim().is_empty() {
            bail!("workspace sin nombre en el layout guardado");
        }
        let mut tabs = Vec::new();
        for entry in &saved.tabs {
            if entry.name.trim().is_empty() {
                bail!("tab sin nombre en el layout guardado");
            }
            if entry.ids.is_empty() {
                continue;
            }
            let mut state = MuxState::new(pane_metas(&entry.ids));
            state.focused = entry.focused.min(state.panes.len().saturating_sub(1));
            state.layout = entry.layout;
            tabs.push(Tab {
                name: entry.name.clone(),
                state,
            });
        }
        tabs_total += tabs.len();
        workspaces.push(Workspace {
            name: saved.name.clone(),
            active: saved.active.min(tabs.len().saturating_sub(1)),
            tabs,
        });
    }
    if tabs_total == 0 {
        bail!("el layout guardado no tiene ningún tab con sesiones");
    }
    workspaces.retain(|workspace| !workspace.tabs.is_empty());
    Ok(Workspaces {
        active: file.active.min(workspaces.len() - 1),
        workspaces,
    })
}

/// Drop saved ids the daemon no longer owns. Unlike an explicit `--tab`, a
/// restored layout must never try to attach a dead session: it would abort the
/// mux before the person could choose another tab.
pub fn retain_live(tree: &mut Workspaces, live: &HashSet<String>) -> usize {
    let mut removed = 0usize;
    for workspace in &mut tree.workspaces {
        for tab in &mut workspace.tabs {
            let before = tab.state.panes.len();
            tab.state.panes.retain(|pane| live.contains(&pane.id));
            if tab.state.panes.len() != before {
                tab.state.split = None;
            }
            removed += before.saturating_sub(tab.state.panes.len());
            tab.state.focused = tab
                .state
                .focused
                .min(tab.state.panes.len().saturating_sub(1));
        }
    }
    removed + tree.prune_empty()
}

/// Replace the layout file atomically. The caller applies the guardrail and
/// keeps one backup before calling this.
pub fn write(root: &Path, file: &LayoutFile) -> Result<PathBuf> {
    let target = path(root);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let temporary = root.join(format!(".{FILE_NAME}.harpe-tmp"));
    let text = format!("{}\n", serde_json::to_string_pretty(file)?);
    fs::write(&temporary, &text).with_context(|| format!("write {}", temporary.display()))?;
    if let Err(error) = fs::rename(&temporary, &target) {
        let _ = fs::remove_file(&temporary);
        return Err(error).with_context(|| format!("publish {}", target.display()));
    }
    Ok(target)
}

fn pane_metas(ids: &[String]) -> Vec<PaneMeta> {
    ids.iter()
        .map(|id| PaneMeta {
            id: id.clone(),
            label: id.chars().take(8).collect(),
        })
        .collect()
}

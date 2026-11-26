//! Client-side tabs and workspaces for the multiplexor.
//!
//! The daemon keeps owning flat sessions. This module only groups session ids
//! into tabs and tabs into workspaces. All decisions here are pure so they can
//! be tested without a terminal; the interactive loop attaches only the
//! active tab's sessions.

use anyhow::{bail, Result};
use ratatui::layout::Rect;

use crate::mux::{MuxState, PaneMeta};

const DEFAULT_WORKSPACE: &str = "workspace1";
/// Columns reserved on the right of the tab bar for the workspace indicator.
const WORKSPACE_LABEL_WIDTH: u16 = 12;

/// One `--tab` argument: `[workspace/][name:]id1,id2,...`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabSpec {
    pub workspace: String,
    pub name: String,
    pub ids: Vec<String>,
}

pub fn parse_tab_spec(spec: &str, number: usize) -> Result<TabSpec> {
    let spec = spec.trim();
    let (workspace, rest) = match spec.split_once('/') {
        Some((name, ids)) if !name.trim().is_empty() => (name.trim().to_owned(), ids),
        _ => (DEFAULT_WORKSPACE.to_owned(), spec),
    };
    let (name, ids_part) = match rest.split_once(':') {
        Some((name, ids)) if !name.trim().is_empty() => (name.trim().to_owned(), ids),
        _ => (format!("tab{number}"), rest),
    };
    let ids: Vec<String> = ids_part
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    if ids.is_empty() {
        bail!("tab {name} has no session ids: {spec:?}");
    }
    Ok(TabSpec {
        workspace,
        name,
        ids,
    })
}

/// A tab owns one mux state: its panes, focus and layout.
#[derive(Debug)]
pub struct Tab {
    pub name: String,
    pub state: MuxState,
}

#[derive(Debug)]
pub struct Workspace {
    pub name: String,
    pub tabs: Vec<Tab>,
    pub active: usize,
}

/// Tree of workspaces → tabs → panes. Always has at least one of each.
#[derive(Debug)]
pub struct Workspaces {
    pub workspaces: Vec<Workspace>,
    pub active: usize,
}

impl Workspaces {
    pub fn from_specs(specs: Vec<TabSpec>) -> Result<Self> {
        if specs.is_empty() {
            bail!("at least one tab is required");
        }
        let mut workspaces: Vec<Workspace> = Vec::new();
        for spec in specs {
            let index = workspaces
                .iter()
                .position(|workspace| workspace.name == spec.workspace)
                .unwrap_or_else(|| {
                    workspaces.push(Workspace {
                        name: spec.workspace.clone(),
                        tabs: Vec::new(),
                        active: 0,
                    });
                    workspaces.len() - 1
                });
            let metas = spec
                .ids
                .iter()
                .map(|id| PaneMeta {
                    id: id.clone(),
                    label: id.chars().take(8).collect(),
                })
                .collect();
            workspaces[index].tabs.push(Tab {
                name: spec.name,
                state: MuxState::new(metas),
            });
        }
        Ok(Self {
            workspaces,
            active: 0,
        })
    }

    /// The tab currently visible; its panes are the only ones attached.
    pub fn tab(&self) -> &Tab {
        let workspace = &self.workspaces[self.active];
        &workspace.tabs[workspace.active]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        let workspace = &mut self.workspaces[self.active];
        &mut workspace.tabs[workspace.active]
    }

    pub fn active_ids(&self) -> Vec<String> {
        self.tab()
            .state
            .panes
            .iter()
            .map(|pane| pane.id.clone())
            .collect()
    }

    pub fn next_tab(&mut self) {
        let workspace = &mut self.workspaces[self.active];
        workspace.active = wrap(workspace.active as isize + 1, workspace.tabs.len());
    }

    pub fn prev_tab(&mut self) {
        let workspace = &mut self.workspaces[self.active];
        workspace.active = wrap(workspace.active as isize - 1, workspace.tabs.len());
    }

    pub fn select_tab(&mut self, index: usize) {
        let workspace = &mut self.workspaces[self.active];
        if !workspace.tabs.is_empty() {
            workspace.active = index.min(workspace.tabs.len() - 1);
        }
    }

    pub fn next_workspace(&mut self) {
        self.active = wrap(self.active as isize + 1, self.workspaces.len());
    }

    pub fn prev_workspace(&mut self) {
        self.active = wrap(self.active as isize - 1, self.workspaces.len());
    }

    pub fn tab_labels(&self) -> Vec<String> {
        let workspace = &self.workspaces[self.active];
        workspace
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let marker = if index == workspace.active { '*' } else { ' ' };
                format!("{marker}{} {}", index + 1, tab.name)
            })
            .collect()
    }

    pub fn workspace_label(&self) -> String {
        format!(" ws {}/{} ", self.active + 1, self.workspaces.len())
    }
}

fn wrap(index: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    index.rem_euclid(len as isize) as usize
}

/// Space available for tabs on the top bar; the rest shows the workspace.
pub fn tab_bar_width(area: Rect) -> u16 {
    area.width.saturating_sub(WORKSPACE_LABEL_WIDTH)
}

/// Horizontal ranges of the labels drawn on the tab bar.
pub fn tab_ranges(labels: &[String], width: u16) -> Vec<(u16, u16)> {
    let mut ranges = Vec::new();
    let mut cursor = 0u16;
    for (index, label) in labels.iter().enumerate() {
        if index > 0 {
            cursor = cursor.saturating_add(1);
        }
        let size = u16::try_from(label.chars().count()).unwrap_or(u16::MAX);
        let end = cursor.saturating_add(size);
        if end > width {
            break;
        }
        ranges.push((cursor, end));
        cursor = end;
    }
    ranges
}

/// Click on the tab bar selects a tab; any other row belongs to a pane.
pub fn tab_at(x: u16, y: u16, area: Rect, labels: &[String]) -> Option<usize> {
    if y != area.y || x < area.x {
        return None;
    }
    let local = x - area.x;
    tab_ranges(labels, tab_bar_width(area))
        .iter()
        .position(|(start, end)| local >= *start && local < *end)
}

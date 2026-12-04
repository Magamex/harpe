//! Client-side tabs and workspaces for the multiplexor.
//!
//! The daemon keeps owning flat sessions. This module only groups session ids
//! into tabs and tabs into workspaces. All decisions here are pure so they can
//! be tested without a terminal; the interactive loop attaches only the
//! active tab's sessions.

use std::collections::HashSet;

use anyhow::{bail, Result};
use ratatui::layout::Rect;

use crate::layout::LayoutMode;
use crate::mux::{MuxState, PaneMeta};

const DEFAULT_WORKSPACE: &str = "workspace1";
/// Columns reserved on the right of the tab bar for both buttons and the
/// workspace indicator. Labels are 11 and 12 cells, plus a small gap.
const TOPBAR_RIGHT_WIDTH: u16 = 34;
const BUTTON_WIDTH: u16 = 12;
/// The workspace label sits between the two buttons; it never grows the bar.
const WORKSPACE_SLOT_WIDTH: u16 = TOPBAR_RIGHT_WIDTH - BUTTON_WIDTH * 2;
pub const NEW_TAB_LABEL: &str = " [+] nuevo ";
pub const CLOSE_TAB_LABEL: &str = " [x] cerrar ";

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

/// Result of moving the focused panel to another tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedPanel {
    /// Name of the destination tab.
    pub name: String,
    /// The source tab was left empty and was removed.
    pub source_removed: bool,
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
            let metas = pane_metas(&spec.ids);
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
        debug_assert!(
            !self.workspaces.is_empty(),
            "tab() called on an empty workspace tree"
        );
        let workspace = &self.workspaces[self.active];
        &workspace.tabs[workspace.active]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        debug_assert!(
            !self.workspaces.is_empty(),
            "tab_mut() called on an empty workspace tree"
        );
        let workspace = &mut self.workspaces[self.active];
        &mut workspace.tabs[workspace.active]
    }

    pub fn is_empty(&self) -> bool {
        self.workspaces.is_empty()
    }

    pub fn active_ids(&self) -> Vec<String> {
        let Some(workspace) = self.workspaces.get(self.active) else {
            return Vec::new();
        };
        let Some(tab) = workspace.tabs.get(workspace.active) else {
            return Vec::new();
        };
        tab.state.panes.iter().map(|pane| pane.id.clone()).collect()
    }

    /// Where a session lives: workspace, tab and pane indices. Hidden tabs are
    /// searched too, so a notice can point at a panel that is not attached.
    pub fn locate_session(&self, id: &str) -> Option<(usize, usize, usize)> {
        for (workspace_index, workspace) in self.workspaces.iter().enumerate() {
            for (tab_index, tab) in workspace.tabs.iter().enumerate() {
                if let Some(pane_index) = tab.state.panes.iter().position(|pane| pane.id == id) {
                    return Some((workspace_index, tab_index, pane_index));
                }
            }
        }
        None
    }

    /// Select a session's tab and pane. Panes live only in the client, so this
    /// changes no daemon state; the caller decides whether to reattach.
    pub fn focus_session(&mut self, id: &str) -> Option<(usize, usize, usize)> {
        let location = self.locate_session(id)?;
        let (workspace, tab, pane) = location;
        self.active = workspace;
        self.workspaces[workspace].active = tab;
        self.workspaces[workspace].tabs[tab].state.focused = pane;
        Some(location)
    }

    /// Adds a tab to the active workspace and selects it. Names are generated
    /// locally; the daemon never sees tabs.
    pub fn add_tab(&mut self, ids: Vec<String>, layout: LayoutMode) -> Result<()> {
        if ids.is_empty() {
            bail!("a tab needs at least one session id");
        }
        let workspace = &mut self.workspaces[self.active];
        let mut number = workspace.tabs.len() + 1;
        loop {
            let name = format!("tab{number}");
            if !workspace.tabs.iter().any(|tab| tab.name == name) {
                let mut state = MuxState::new(pane_metas(&ids));
                state.layout = layout;
                workspace.tabs.push(Tab { name, state });
                workspace.active = workspace.tabs.len() - 1;
                return Ok(());
            }
            number += 1;
        }
    }

    /// Move the focused pane of the active tab to the next (`delta = 1`) or
    /// previous (`delta = -1`) tab of the same workspace. No wrap: the edge is
    /// an error. The destination keeps its layout and focus.
    pub fn move_focused_to_tab(&mut self, delta: isize) -> Result<MovedPanel> {
        let workspace = &mut self.workspaces[self.active];
        let from = workspace.active;
        let to = from as isize + delta;
        if to < 0 {
            bail!("no hay tab anterior");
        }
        let to = to as usize;
        if to >= workspace.tabs.len() {
            bail!("no hay tab siguiente");
        }
        if workspace.tabs.len() == 1 {
            bail!("no hay otro tab");
        }
        let id = {
            let tab = &workspace.tabs[from];
            let Some(pane) = tab.state.panes.get(tab.state.focused) else {
                bail!("sin panel enfocado");
            };
            pane.id.clone()
        };
        if workspace.tabs[to]
            .state
            .panes
            .iter()
            .any(|pane| pane.id == id)
        {
            bail!("la sesión ya está en ese tab");
        }
        let meta = {
            let tab = &mut workspace.tabs[from];
            let meta = tab.state.panes.remove(tab.state.focused);
            tab.state.split = None;
            // The source focus falls to the neighbour, as when closing a pane.
            tab.state.focused = tab
                .state
                .focused
                .min(tab.state.panes.len().saturating_sub(1));
            meta
        };
        workspace.tabs[to].state.panes.push(meta);
        workspace.tabs[to].state.split = None;
        let name = workspace.tabs[to].name.clone();
        if workspace.tabs[from].state.panes.is_empty() {
            workspace.tabs.remove(from);
            // Removing a tab before the destination shifts it left.
            let destination = if to > from { to - 1 } else { to };
            workspace.active = destination;
            return Ok(MovedPanel {
                name,
                source_removed: true,
            });
        }
        Ok(MovedPanel {
            name,
            source_removed: false,
        })
    }

    /// Move the focused pane of the active tab to the active tab of the next
    /// (`delta = 1`) or previous (`delta = -1`) workspace. No wrap: the edge is
    /// an error. The destination keeps its active tab, layout and focus. If the
    /// source tab (and workspace) is left empty it is removed, as when closing.
    pub fn move_focused_to_workspace(&mut self, delta: isize) -> Result<String> {
        let from_workspace = self.active;
        let to_workspace = from_workspace as isize + delta;
        if to_workspace < 0 {
            bail!("no hay workspace anterior");
        }
        let to_workspace = to_workspace as usize;
        if to_workspace >= self.workspaces.len() {
            bail!("no hay workspace siguiente");
        }

        let from_tab = self.workspaces[from_workspace].active;
        let to_tab = self.workspaces[to_workspace].active;
        let id = {
            let tab = &self.workspaces[from_workspace].tabs[from_tab];
            let Some(pane) = tab.state.panes.get(tab.state.focused) else {
                bail!("sin panel enfocado");
            };
            pane.id.clone()
        };
        if self.workspaces[to_workspace].tabs[to_tab]
            .state
            .panes
            .iter()
            .any(|pane| pane.id == id)
        {
            bail!("la sesión ya está en ese workspace");
        }
        let name = format!(
            "{}/{}",
            self.workspaces[to_workspace].name, self.workspaces[to_workspace].tabs[to_tab].name
        );

        let meta = {
            let tab = &mut self.workspaces[from_workspace].tabs[from_tab];
            let meta = tab.state.panes.remove(tab.state.focused);
            tab.state.split = None;
            // The source focus falls to the neighbour, as when closing a pane.
            tab.state.focused = tab
                .state
                .focused
                .min(tab.state.panes.len().saturating_sub(1));
            meta
        };

        if !self.workspaces[from_workspace].tabs[from_tab]
            .state
            .panes
            .is_empty()
        {
            self.workspaces[to_workspace].tabs[to_tab]
                .state
                .panes
                .push(meta);
            self.workspaces[to_workspace].tabs[to_tab].state.split = None;
            return Ok(name);
        }

        // The source tab is gone; the workspace may be gone with it.
        self.workspaces[from_workspace].tabs.remove(from_tab);
        if self.workspaces[from_workspace].tabs.is_empty() {
            self.workspaces.remove(from_workspace);
            let destination = if from_workspace < to_workspace {
                to_workspace - 1
            } else {
                to_workspace
            };
            self.active = destination;
            self.workspaces[destination].tabs[to_tab]
                .state
                .panes
                .push(meta);
            self.workspaces[destination].tabs[to_tab].state.split = None;
        } else {
            let workspace = &mut self.workspaces[from_workspace];
            workspace.active = workspace.active.min(workspace.tabs.len() - 1);
            self.workspaces[to_workspace].tabs[to_tab]
                .state
                .panes
                .push(meta);
            self.workspaces[to_workspace].tabs[to_tab].state.split = None;
        }
        Ok(name)
    }

    /// Move the active tab one position left (`delta = -1`) or right
    /// (`delta = 1`) inside its workspace. The moved tab stays active with its
    /// panes, focus and layout; only the tab-bar order changes. No wrap.
    pub fn move_active_tab(&mut self, delta: isize) -> Result<String> {
        let workspace = &mut self.workspaces[self.active];
        let from = workspace.active;
        let to = from as isize + delta;
        if to < 0 {
            bail!("no hay tab a la izquierda");
        }
        let to = to as usize;
        if to >= workspace.tabs.len() {
            bail!("no hay tab a la derecha");
        }
        workspace.tabs.swap(from, to);
        workspace.active = to;
        Ok(workspace.tabs[to].name.clone())
    }

    /// Rename the active tab. The name is trimmed and validated; a duplicate
    /// in another tab of the same workspace is rejected. Only the name changes.
    pub fn rename_active_tab(&mut self, name: &str) -> Result<()> {
        let name = crate::rename::validate(name)?;
        let workspace = &mut self.workspaces[self.active];
        let active = workspace.active;
        if workspace
            .tabs
            .iter()
            .enumerate()
            .any(|(index, tab)| index != active && tab.name == name)
        {
            bail!("ya hay un tab con ese nombre");
        }
        workspace.tabs[active].name = name;
        Ok(())
    }

    /// Rename the active workspace. A duplicate in another workspace is
    /// rejected; tabs, focus and layout are untouched.
    pub fn rename_active_workspace(&mut self, name: &str) -> Result<()> {
        let name = crate::rename::validate(name)?;
        if self
            .workspaces
            .iter()
            .enumerate()
            .any(|(index, workspace)| index != self.active && workspace.name == name)
        {
            bail!("ya hay un workspace con ese nombre");
        }
        self.workspaces[self.active].name = name;
        Ok(())
    }

    /// Create a new workspace with the focused pane of the active tab and make
    /// it active. The pane leaves its tab (and the tab/workspace is pruned when
    /// empty), so no id can be duplicated. The new tab keeps the source layout
    /// and focuses the moved pane.
    pub fn new_workspace_with_focused(&mut self) -> Result<String> {
        let from_workspace = self.active;
        let from_tab = self.workspaces[from_workspace].active;
        let (meta, layout) = {
            let tab = &mut self.workspaces[from_workspace].tabs[from_tab];
            let Some(pane) = tab.state.panes.get(tab.state.focused) else {
                bail!("sin panel enfocado");
            };
            let layout = tab.state.layout;
            let meta = pane.clone();
            tab.state.panes.remove(tab.state.focused);
            tab.state.split = None;
            // The source focus falls to the neighbour, as when closing a pane.
            tab.state.focused = tab
                .state
                .focused
                .min(tab.state.panes.len().saturating_sub(1));
            (meta, layout)
        };
        let name = self.next_workspace_name();

        // Prune the empty source before appending, so the new workspace index
        // is simply the end of the vector.
        if self.workspaces[from_workspace].tabs[from_tab]
            .state
            .panes
            .is_empty()
        {
            self.workspaces[from_workspace].tabs.remove(from_tab);
        }
        if self.workspaces[from_workspace].tabs.is_empty() {
            self.workspaces.remove(from_workspace);
        } else {
            let workspace = &mut self.workspaces[from_workspace];
            workspace.active = workspace.active.min(workspace.tabs.len() - 1);
        }

        let mut state = MuxState::new(vec![meta]);
        state.layout = layout;
        self.workspaces.push(Workspace {
            name: name.clone(),
            tabs: vec![Tab {
                name: "tab1".to_owned(),
                state,
            }],
            active: 0,
        });
        self.active = self.workspaces.len() - 1;
        Ok(name)
    }

    fn next_workspace_name(&self) -> String {
        let mut number = self.workspaces.len() + 1;
        loop {
            let name = format!("workspace{number}");
            if !self
                .workspaces
                .iter()
                .any(|workspace| workspace.name == name)
            {
                return name;
            }
            number += 1;
        }
    }

    /// Adds sessions as a named tab and selects it. The name must be free in
    /// the active workspace; fan-out uses `fan-<hash8>`.
    pub fn add_named_tab(
        &mut self,
        name: String,
        ids: Vec<String>,
        layout: LayoutMode,
    ) -> Result<()> {
        if ids.is_empty() {
            bail!("a tab needs at least one session id");
        }
        if name.chars().count() > 24 {
            bail!("tab name too long");
        }
        let workspace = &mut self.workspaces[self.active];
        if workspace.tabs.iter().any(|tab| tab.name == name) {
            bail!("ya hay un tab con ese nombre");
        }
        let mut state = MuxState::new(pane_metas(&ids));
        state.layout = layout;
        workspace.tabs.push(Tab { name, state });
        workspace.active = workspace.tabs.len() - 1;
        Ok(())
    }

    /// Adds sessions to the active tab, ignoring ids it already owns.
    pub fn add_ids_to_active_tab(&mut self, ids: Vec<String>) -> usize {
        let tab = self.tab_mut();
        let existing: Vec<String> = tab.state.panes.iter().map(|pane| pane.id.clone()).collect();
        let mut added = 0;
        for id in ids {
            if id.is_empty() || existing.contains(&id) {
                continue;
            }
            tab.state.panes.push(PaneMeta {
                label: id.chars().take(8).collect(),
                id,
            });
            added += 1;
        }
        if added > 0 {
            tab.state.split = None;
        }
        added
    }

    /// Closes the active tab. The last tab is kept so the tree always has a
    /// visible pane; daemon sessions are never killed here.
    pub fn close_active_tab(&mut self) -> Result<()> {
        let index = self.active;
        let is_last_tab = self.workspaces.len() == 1 && self.workspaces[index].tabs.len() == 1;
        if is_last_tab {
            bail!("no se puede cerrar el último tab");
        }
        let workspace = &mut self.workspaces[index];
        workspace.tabs.remove(workspace.active);
        if workspace.tabs.is_empty() {
            self.workspaces.remove(index);
            self.active = self.active.min(self.workspaces.len() - 1);
        }
        let workspace = &mut self.workspaces[self.active];
        workspace.active = workspace.active.min(workspace.tabs.len() - 1);
        Ok(())
    }

    /// Removes one session from every tab. Empty groups are left for
    /// `prune_empty`; returns how many panes were removed.
    pub fn remove_session(&mut self, id: &str) -> usize {
        let mut removed = 0;
        for workspace in &mut self.workspaces {
            for tab in &mut workspace.tabs {
                let before = tab.state.panes.len();
                tab.state.panes.retain(|pane| pane.id != id);
                if tab.state.panes.len() != before {
                    removed += before - tab.state.panes.len();
                    tab.state.split = None;
                    tab.state.focused = tab
                        .state
                        .focused
                        .min(tab.state.panes.len().saturating_sub(1));
                }
            }
        }
        removed
    }

    /// Every session in every tab, attached or not.
    pub fn all_ids(&self) -> Vec<String> {
        self.workspaces
            .iter()
            .flat_map(|workspace| &workspace.tabs)
            .flat_map(|tab| &tab.state.panes)
            .map(|pane| pane.id.clone())
            .collect()
    }

    /// Removes panes whose session is no longer in `live`, but never empties
    /// the tree: if every pane is dead, the dead frames stay so the mux keeps a
    /// valid layout and the operator can still detach. Returns how many panes
    /// went; `prune_empty` removes the groups they leave behind.
    pub fn retain_sessions(&mut self, live: &HashSet<String>) -> usize {
        let ids = self.all_ids();
        let removable: Vec<String> = ids
            .iter()
            .filter(|id| !live.contains(*id))
            .cloned()
            .collect();
        if removable.is_empty() || removable.len() == ids.len() {
            return 0;
        }
        let mut removed = 0;
        for id in removable {
            removed += self.remove_session(&id);
        }
        removed
    }

    /// Total panes across every workspace and tab, attached or not.
    pub fn pane_count(&self) -> usize {
        self.workspaces
            .iter()
            .flat_map(|workspace| &workspace.tabs)
            .map(|tab| tab.state.panes.len())
            .sum()
    }

    /// Drops tabs left empty after pruning dead sessions, removes empty
    /// workspaces and clamps the active indices. Returns how many groups went.
    pub fn prune_empty(&mut self) -> usize {
        let mut removed = 0usize;
        for workspace in &mut self.workspaces {
            let before = workspace.tabs.len();
            workspace.tabs.retain(|tab| !tab.state.panes.is_empty());
            removed += before.saturating_sub(workspace.tabs.len());
            workspace.active = workspace.active.min(workspace.tabs.len().saturating_sub(1));
        }
        let before = self.workspaces.len();
        self.workspaces
            .retain(|workspace| !workspace.tabs.is_empty());
        removed += before.saturating_sub(self.workspaces.len());
        self.active = self.active.min(self.workspaces.len().saturating_sub(1));
        removed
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

    /// The top-bar workspace indicator: `ws i/n` for an automatic name, or the
    /// renamed workspace clipped into the same fixed slot.
    pub fn workspace_label(&self) -> String {
        let workspace = &self.workspaces[self.active];
        if is_automatic_workspace_name(&workspace.name) {
            return format!(" ws {}/{} ", self.active + 1, self.workspaces.len());
        }
        fit_workspace_label(
            &format!("ws {}", workspace.name),
            usize::from(WORKSPACE_SLOT_WIDTH),
        )
    }
}

/// Names created by default (`workspace1`, `workspace2`, ...) keep the compact
/// index label; anything the operator chose shows its name instead.
fn is_automatic_workspace_name(name: &str) -> bool {
    name.strip_prefix("workspace")
        .is_some_and(|suffix| !suffix.is_empty() && suffix.chars().all(|ch| ch.is_ascii_digit()))
}

/// Clip a label to the fixed slot, ending in `…` when it does not fit. It
/// always keeps at least `ws` plus one character, so `[+] nuevo`/`[x] cerrar`
/// never move.
fn fit_workspace_label(label: &str, width: usize) -> String {
    if label.chars().count() <= width {
        return label.to_owned();
    }
    let keep = width.saturating_sub(1).max(2);
    let mut clipped: String = label.chars().take(keep).collect();
    clipped.push('…');
    clipped
}

fn pane_metas(ids: &[String]) -> Vec<PaneMeta> {
    ids.iter()
        .map(|id| PaneMeta {
            id: id.clone(),
            label: id.chars().take(8).collect(),
        })
        .collect()
}

fn wrap(index: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    index.rem_euclid(len as isize) as usize
}

/// A clickable element of the top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopbarHit {
    Tab(usize),
    NewTab,
    CloseTab,
}

/// Space available for tabs on the top bar; the rest has the two buttons and
/// the workspace indicator.
pub fn tab_bar_width(area: Rect) -> u16 {
    area.width.saturating_sub(TOPBAR_RIGHT_WIDTH)
}

/// Rects for the `+`, `×` and workspace label, in that order.
pub fn topbar_controls(area: Rect) -> (Rect, Rect, Rect) {
    let start = area.right().saturating_sub(TOPBAR_RIGHT_WIDTH);
    let width = area.right().saturating_sub(start);
    let button = BUTTON_WIDTH.min(width);
    let plus = Rect::new(start, area.y, button, 1);
    let close = Rect::new(start.saturating_add(button), area.y, button, 1);
    let ws_start = start.saturating_add(button.saturating_mul(2));
    let ws = Rect::new(ws_start, area.y, area.right().saturating_sub(ws_start), 1);
    (plus, close, ws)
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

/// Click on the top bar selects a tab or one of the management buttons.
pub fn topbar_hit(x: u16, y: u16, area: Rect, labels: &[String]) -> Option<TopbarHit> {
    if y != area.y || x < area.x {
        return None;
    }
    let (plus, close, _) = topbar_controls(area);
    if x >= plus.x && x < plus.x.saturating_add(plus.width) {
        return Some(TopbarHit::NewTab);
    }
    if x >= close.x && x < close.x.saturating_add(close.width) {
        return Some(TopbarHit::CloseTab);
    }
    let local = x - area.x;
    tab_ranges(labels, tab_bar_width(area))
        .iter()
        .position(|(start, end)| local >= *start && local < *end)
        .map(TopbarHit::Tab)
}

/// Click on a tab label selects it; buttons and other rows do not.
pub fn tab_at(x: u16, y: u16, area: Rect, labels: &[String]) -> Option<usize> {
    match topbar_hit(x, y, area, labels) {
        Some(TopbarHit::Tab(index)) => Some(index),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Split;

    fn split(mode: LayoutMode, widths: Vec<u16>, heights: Vec<u16>) -> Option<Split> {
        Some(Split {
            mode,
            widths,
            heights,
        })
    }

    fn tree() -> Workspaces {
        let mut tree = Workspaces::from_specs(vec![
            parse_tab_spec("repo/tab1:aaa,bbb", 1).expect("tab1"),
            parse_tab_spec("repo/tab2:ccc,ddd,eee", 2).expect("tab2"),
            parse_tab_spec("otro/tab3:fff,ggg", 3).expect("tab3"),
        ])
        .expect("tree");
        tree.tab_mut().state.layout = LayoutMode::EvenHorizontal;
        tree.tab_mut().state.split = split(LayoutMode::EvenHorizontal, vec![3, 1], Vec::new());
        tree
    }

    #[test]
    fn adding_ids_clears_the_split() {
        let mut tree = tree();
        assert_eq!(tree.add_ids_to_active_tab(vec!["hhh".to_owned()]), 1);
        assert!(tree.tab().state.split.is_none());
    }

    #[test]
    fn removing_a_session_clears_the_split() {
        let mut tree = tree();
        assert_eq!(tree.remove_session("aaa"), 1);
        assert!(tree.tab().state.split.is_none());
    }

    #[test]
    fn closing_and_adding_the_same_panel_does_not_revive_ratios() {
        let mut tree = tree();
        tree.remove_session("aaa");
        tree.add_ids_to_active_tab(vec!["aaa".to_owned()]);
        assert!(tree.tab().state.split.is_none());
    }

    #[test]
    fn moving_a_panel_to_another_tab_clears_both_splits() {
        let mut tree = tree();
        tree.workspaces[0].tabs[1].state.layout = LayoutMode::MainHorizontal;
        tree.workspaces[0].tabs[1].state.split =
            split(LayoutMode::MainHorizontal, vec![2, 1], Vec::new());
        tree.move_focused_to_tab(1).expect("move");
        assert!(tree.workspaces[0]
            .tabs
            .iter()
            .all(|tab| tab.state.split.is_none()));
    }

    #[test]
    fn moving_a_panel_to_another_workspace_clears_both_splits() {
        let mut tree = tree();
        tree.workspaces[1].tabs[0].state.layout = LayoutMode::EvenVertical;
        tree.workspaces[1].tabs[0].state.split =
            split(LayoutMode::EvenVertical, Vec::new(), vec![1, 1]);
        tree.move_focused_to_workspace(1).expect("move");
        assert!(tree
            .workspaces
            .iter()
            .flat_map(|workspace| &workspace.tabs)
            .all(|tab| tab.state.split.is_none()));
    }

    #[test]
    fn cycling_the_layout_clears_the_split() {
        let mut tree = tree();
        tree.tab_mut().state.cycle_layout();
        assert!(tree.tab().state.split.is_none());
    }
}

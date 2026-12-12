//! Prefix-key control layer and pane focus state for the multiplexor.
//!
//! Everything here is pure so the input model can be tested without a terminal
//! or a daemon. The interactive loop only feeds crossterm events into it.

use anyhow::{bail, Context, Result};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::layout::Rect;

use crate::layout::{compute_layout_with, LayoutMode, Split};

/// What the prefix layer decided to do with a keystroke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuxAction {
    /// Send the key to the focused pane unchanged.
    PassThrough,
    /// Key consumed by the control layer with no visible action.
    Ignored,
    FocusNext,
    FocusPrev,
    FocusIndex(usize),
    CycleLayout,
    /// Prefix + t/T: next/previous tab in the active workspace.
    NextTab,
    PrevTab,
    /// Prefix + w/W: next/previous workspace.
    NextWorkspace,
    PrevWorkspace,
    /// Prefix + g: jump to the oldest panel waiting for a decision.
    FocusNotice,
    /// Prefix + h: open the bounded notice history.
    History,
    /// Prefix + G: read-only diff of the focused panel's directory.
    Diff,
    /// Prefix + C: compare the fan panels in the active tab.
    Compare,
    /// Prefix + i: queue a message for the focused panel.
    Queue,
    /// Prefix + B: broadcast one message to the fan panels.
    Broadcast,
    /// Prefix + I: pending-work inbox across all workspaces and tabs.
    Inbox,
    /// Prefix + e: valid next step per panel of the active tab.
    Flow,
    /// Prefix + K: capabilities of the focused panel.
    Capabilities,
    /// Prefix + Y: cycle trust level of the focused delegated panel.
    TrustLevel,
    /// Prefix + O: filtered scrollback of the focused panel.
    Output,
    /// Prefix + X: search all panels of the active tab.
    CrossSearch,
    /// Prefix + Z: zoom the focused panel in the active tab.
    Zoom,
    /// Prefix + H: write the relay package for the focused delegated panel.
    Relay,
    /// Prefix + : opens the action palette.
    Palette,
    /// Prefix + /: open the bounded scrollback search bar on the focused pane.
    StartSearch,
    /// Prefix + ] / [: select the next/previous frozen match.
    NextMatch,
    PrevMatch,
    /// Prefix + v: enter vi-like copy mode on the focused pane.
    StartCopy,
    /// Prefix + ?: show the bounded shortcut help overlay.
    ShowHelp,
    /// Prefix + c: open the picker to create a tab from live sessions.
    NewTab,
    /// Prefix + a: add sessions from the picker to the active tab.
    AddToTab,
    /// Prefix + x: close the active tab without killing its sessions.
    CloseTab,
    /// Prefix + m: move the focused panel to the next tab.
    MoveToNextTab,
    /// Prefix + M: move the focused panel to the previous tab.
    MoveToPrevTab,
    /// Prefix + >: move the focused panel to the next workspace.
    MoveToNextWorkspace,
    /// Prefix + <: move the focused panel to the previous workspace.
    MoveToPrevWorkspace,
    /// Prefix + ,: move the active tab one position to the left.
    MoveTabLeft,
    /// Prefix + .: move the active tab one position to the right.
    MoveTabRight,
    /// Prefix + r: rename the active tab.
    RenameTab,
    /// Prefix + R: rename the active workspace.
    RenameWorkspace,
    /// Prefix + N: create a new workspace with the focused panel.
    NewWorkspaceWithPanel,
    /// Prefix + f: bypass or restore the flow for the focused panel.
    ToggleFlow,
    /// Prefix + P: compose the bounded prompt and paste it without Enter.
    ComposePrompt,
    /// Prefix + s: save the client-side layout after a `y/N` confirmation.
    SaveLayout,
    /// Prefix + o: reopen a session saved in the sidecar, in a new tab.
    Reopen,
    /// Ctrl+Shift+Q: leave the pane and return to the agent view.
    Detach,
    Quit,
}

/// Only a left press activates tabs, buttons, the picker and pane focus.
/// Hovering, releasing and scrolling must never change mux state: the terminal
/// sends mouse-move events while the pointer crosses the top bar or another
/// pane, and treating those as clicks made the controls fire accidentally.
pub fn is_primary_click(kind: MouseEventKind) -> bool {
    matches!(kind, MouseEventKind::Down(MouseButton::Left))
}

/// tmux-style prefix state machine. `Ctrl+B` is the default, but any key and
/// modifier combination can be supplied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefix {
    key: KeyCode,
    modifiers: KeyModifiers,
    armed: bool,
}

impl Prefix {
    pub fn new(key: KeyCode, modifiers: KeyModifiers) -> Self {
        Self {
            key,
            modifiers,
            armed: false,
        }
    }

    pub fn is_armed(&self) -> bool {
        self.armed
    }

    /// Human label for the configured chord, used by the help overlay so it
    /// never advertises a prefix other than the one this run accepts.
    pub fn label(&self) -> String {
        let mut label = String::new();
        if self.modifiers.contains(KeyModifiers::CONTROL) {
            label.push_str("Ctrl+");
        }
        if self.modifiers.contains(KeyModifiers::ALT) {
            label.push_str("Alt+");
        }
        if self.modifiers.contains(KeyModifiers::SUPER) {
            label.push_str("Super+");
        }
        let key = match self.key {
            KeyCode::Char(ch) => ch.to_ascii_uppercase().to_string(),
            other => format!("{other:?}"),
        };
        label.push_str(&key);
        label
    }

    /// Parses `ctrl-b`, `ctrl+a`, `alt-x`, etc. The default in the CLI is
    /// `ctrl-b`; any other prefix is user configuration, never a global file.
    pub fn parse(spec: &str) -> Result<Self> {
        let spec = spec.trim().to_ascii_lowercase();
        let (modifiers, tail) = if let Some(tail) = spec
            .strip_prefix("ctrl-")
            .or_else(|| spec.strip_prefix("ctrl+"))
        {
            (KeyModifiers::CONTROL, tail)
        } else if let Some(tail) = spec
            .strip_prefix("alt-")
            .or_else(|| spec.strip_prefix("alt+"))
        {
            (KeyModifiers::ALT, tail)
        } else {
            bail!("prefix must look like ctrl-b or alt-x, got {spec:?}");
        };
        let key = tail
            .chars()
            .next()
            .context("prefix needs a key after the modifier")?;
        Ok(Self::new(KeyCode::Char(key), modifiers))
    }

    pub fn handle(&mut self, key: KeyEvent) -> MuxAction {
        let matches_prefix = key.code == self.key && key.modifiers.contains(self.modifiers);

        if self.armed {
            self.armed = false;
            if matches_prefix {
                return MuxAction::PassThrough;
            }
            return match key.code {
                KeyCode::Char(' ') | KeyCode::Enter => MuxAction::CycleLayout,
                KeyCode::Char('P') => MuxAction::ComposePrompt,
                KeyCode::Char('n') | KeyCode::Down | KeyCode::Right => MuxAction::FocusNext,
                KeyCode::Char('p') | KeyCode::Up | KeyCode::Left => MuxAction::FocusPrev,
                KeyCode::Char('t' | 'T') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                    MuxAction::PrevTab
                }
                KeyCode::Char('t' | 'T') => MuxAction::NextTab,
                KeyCode::Char('w' | 'W') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                    MuxAction::PrevWorkspace
                }
                KeyCode::Char('w' | 'W') => MuxAction::NextWorkspace,
                KeyCode::Char('c') => MuxAction::NewTab,
                KeyCode::Char('s' | 'S') => MuxAction::SaveLayout,
                KeyCode::Char('o') => MuxAction::Reopen,
                KeyCode::Char('a') => MuxAction::AddToTab,
                KeyCode::Char('x') => MuxAction::CloseTab,
                KeyCode::Char('m') => MuxAction::MoveToNextTab,
                KeyCode::Char('M') => MuxAction::MoveToPrevTab,
                KeyCode::Char('>') => MuxAction::MoveToNextWorkspace,
                KeyCode::Char('<') => MuxAction::MoveToPrevWorkspace,
                KeyCode::Char(',') => MuxAction::MoveTabLeft,
                KeyCode::Char('.') => MuxAction::MoveTabRight,
                KeyCode::Char('r') => MuxAction::RenameTab,
                KeyCode::Char('R') => MuxAction::RenameWorkspace,
                KeyCode::Char('N') => MuxAction::NewWorkspaceWithPanel,
                KeyCode::Char('f' | 'F') => MuxAction::ToggleFlow,
                KeyCode::Char('g') => MuxAction::FocusNotice,
                KeyCode::Char('h') => MuxAction::History,
                KeyCode::Char('G') => MuxAction::Diff,
                KeyCode::Char('C') => MuxAction::Compare,
                KeyCode::Char('i') => MuxAction::Queue,
                KeyCode::Char('B') => MuxAction::Broadcast,
                KeyCode::Char('I') => MuxAction::Inbox,
                KeyCode::Char('e') => MuxAction::Flow,
                KeyCode::Char('K') => MuxAction::Capabilities,
                KeyCode::Char('Y') => MuxAction::TrustLevel,
                KeyCode::Char('O') => MuxAction::Output,
                KeyCode::Char('X') => MuxAction::CrossSearch,
                KeyCode::Char('Z') => MuxAction::Zoom,
                KeyCode::Char('H') => MuxAction::Relay,
                KeyCode::Char(':') => MuxAction::Palette,
                KeyCode::Char('/') => MuxAction::StartSearch,
                KeyCode::Char(']') => MuxAction::NextMatch,
                KeyCode::Char('[') => MuxAction::PrevMatch,
                KeyCode::Char('v' | 'V') => MuxAction::StartCopy,
                KeyCode::Char('?') => MuxAction::ShowHelp,
                KeyCode::Char('d') => MuxAction::Detach,
                KeyCode::Char('q') | KeyCode::Esc => MuxAction::Quit,
                KeyCode::Char(digit) if digit.is_ascii_digit() => {
                    MuxAction::FocusIndex((digit as u8 - b'0') as usize)
                }
                _ => MuxAction::Ignored,
            };
        }

        if matches_prefix {
            self.armed = true;
            return MuxAction::Ignored;
        }

        if is_detach_chord(key) {
            MuxAction::Detach
        } else {
            MuxAction::PassThrough
        }
    }
}

/// Reserved exit chord, shared with modal input so it can never be swallowed.
pub fn is_detach_chord(key: KeyEvent) -> bool {
    matches!(key.code, KeyCode::Char('q' | 'Q'))
        && key
            .modifiers
            .contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT)
}

/// Identity shown in a pane's title bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneMeta {
    pub id: String,
    pub label: String,
}

/// Observable multiplexor state: which panes exist, which one has focus and
/// which layout is active.
#[derive(Debug)]
pub struct MuxState {
    pub panes: Vec<PaneMeta>,
    pub focused: usize,
    pub layout: LayoutMode,
    /// Per-tab ratios. Dropped whenever the pane set or the layout changes, so
    /// a stale weight can never describe panes it was not measured against.
    pub split: Option<Split>,
}

impl MuxState {
    pub fn new(panes: Vec<PaneMeta>) -> Self {
        Self {
            panes,
            focused: 0,
            layout: LayoutMode::default(),
            split: None,
        }
    }

    /// Focus is clamped: moving past the first or last pane is a no-op.
    pub fn focus_relative(&mut self, delta: isize) {
        if self.panes.is_empty() {
            self.focused = 0;
            return;
        }
        let next = self.focused as isize + delta;
        self.focused = next.clamp(0, self.panes.len() as isize - 1) as usize;
    }

    pub fn focus_index(&mut self, index: usize) {
        if !self.panes.is_empty() {
            self.focused = index.min(self.panes.len() - 1);
        }
    }

    pub fn cycle_layout(&mut self) {
        self.layout = self.layout.next();
        self.split = None;
    }

    pub fn rects(&self, area: Rect) -> Vec<Rect> {
        compute_layout_with(self.layout, area, self.panes.len(), self.split.as_ref())
    }

    /// Maps a terminal coordinate to a pane index, or `None` if it is outside
    /// every pane.
    pub fn pane_at(&self, x: u16, y: u16, area: Rect) -> Option<usize> {
        if x < area.x
            || y < area.y
            || x >= area.x.saturating_add(area.width)
            || y >= area.y.saturating_add(area.height)
        {
            return None;
        }
        self.rects(area).iter().position(|rect| {
            x >= rect.x
                && y >= rect.y
                && x < rect.x.saturating_add(rect.width)
                && y < rect.y.saturating_add(rect.height)
        })
    }
}

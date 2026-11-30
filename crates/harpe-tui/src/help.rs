//! Pure state and bounded text for the shortcut overlays.
//!
//! No terminal, daemon, file or network is involved. The interactive loop only
//! decides when to open and close them; `harpe-client` owns the short, fixed
//! tables so the overlays and the read-only `harpe keys` dump cannot drift.

use crossterm::event::{KeyEvent, KeyEventKind};

pub use harpe_client::help::{
    agents_copy_action, agents_filter_action, agents_help_lines, agents_row_clipboard, fit_line,
    help_rect, is_heading, keys_lines, keys_text, mux_help_lines as help_lines, render_help_panel,
    viewer_help_lines, AgentsCopyAction, AgentsFilterAction, KeyView, HELP_MAX_CHARS,
    HELP_MAX_LINES, HELP_MAX_WIDTH, KEYS_MAX_CHARS, KEYS_MAX_LINES,
};

/// Whether an overlay is visible. Everything else about it is derived.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HelpState {
    pub open: bool,
}

/// The only decision an overlay makes about a key press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpAction {
    Close,
    Ignore,
}

impl HelpState {
    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }
}

/// Key releases can arrive after a press and must not close the overlay twice.
pub fn help_action(key: KeyEvent) -> HelpAction {
    if key.kind == KeyEventKind::Release {
        HelpAction::Ignore
    } else {
        HelpAction::Close
    }
}

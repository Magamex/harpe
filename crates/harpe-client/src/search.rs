//! Bounded literal search shared by the mux and the attached viewer. Pure
//! state: matches are recomputed only when the query changes, never from a
//! timer or from new child output. No terminal, daemon or file is touched.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use harpe_emulator::Emulator;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use crate::help::fit_line;
use crate::input::is_exit_key;

/// Keeps the search bar and the amount of work per keystroke bounded.
pub const MAX_QUERY_CHARS: usize = 64;
/// `?N/M` plus a margin, so a long count cannot eat the bar.
pub const MAX_MARKER_CHARS: usize = 12;
/// Width reserved for the bar and its marker.
const MAX_BAR_WIDTH: u16 = 88;

/// Query being typed and the frozen list of matches it produced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchState {
    pub query: String,
    pub open: bool,
    pub index: usize,
    pub matches: Vec<harpe_emulator::SearchMatch>,
}

impl SearchState {
    pub fn open(&mut self) {
        self.open = true;
    }

    /// Start a fresh search: opening the bar never reuses a previous query or
    /// its frozen matches. The mux and the viewer share this behaviour.
    pub fn restart(&mut self) {
        self.query.clear();
        self.matches.clear();
        self.index = 0;
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// Add one character if the bar is open and still within the cap.
    pub fn push(&mut self, ch: char) -> bool {
        if !self.open || self.query.chars().count() >= MAX_QUERY_CHARS {
            return false;
        }
        self.query.push(ch);
        true
    }

    /// Remove the last character if the bar is open and non-empty.
    pub fn pop(&mut self) -> bool {
        if !self.open || self.query.is_empty() {
            return false;
        }
        self.query.pop();
        true
    }

    /// Replace the match list and keep the selection in range.
    pub fn set_matches(&mut self, matches: Vec<harpe_emulator::SearchMatch>) {
        self.matches = matches;
        if self.matches.is_empty() {
            self.index = 0;
        } else {
            self.index = self.index.min(self.matches.len() - 1);
        }
    }

    /// Recompute against the terminal's whole buffer. New child output cannot
    /// move the selection under the user's feet until the query changes.
    pub fn refresh(&mut self, emulator: &Emulator) {
        let matches = emulator.search(&self.query, harpe_emulator::MAX_SEARCH_MATCHES);
        self.set_matches(matches);
    }

    pub fn current(&self) -> Option<harpe_emulator::SearchMatch> {
        self.matches.get(self.index).copied()
    }

    /// Next match, wrapping around.
    pub fn next_match(&mut self) -> bool {
        if self.matches.is_empty() {
            return false;
        }
        self.index = (self.index + 1) % self.matches.len();
        true
    }

    /// Previous match, wrapping around.
    pub fn prev_match(&mut self) -> bool {
        if self.matches.is_empty() {
            return false;
        }
        self.index = if self.index == 0 {
            self.matches.len() - 1
        } else {
            self.index - 1
        };
        true
    }

    /// Compact position marker for the bar.
    pub fn marker(&self) -> String {
        let text = if self.matches.is_empty() {
            "?0".to_owned()
        } else {
            format!("?{}/{}", self.index + 1, self.matches.len())
        };
        text.chars().take(MAX_MARKER_CHARS).collect()
    }

    /// The one-line prompt drawn at the bottom of the terminal.
    pub fn input_line(&self) -> String {
        format!("/{}  {}", self.query, self.marker())
    }
}

/// Shortens the bar to one row without cutting a character or leaving a
/// newline that would spill into the PTY view.
pub fn fit_bar(text: &str, width: usize) -> String {
    fit_line(text, width)
}

/// Inclusive cell spans to paint for a search, in viewport coordinates.
/// `matches` holds every visible hit; `current` is the selected subset, which
/// gets a stronger style on top of the common one in both renderers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HighlightRows {
    pub matches: Vec<(u16, u16, u16)>,
    pub current: Vec<(u16, u16, u16)>,
}

/// Maps the search's frozen matches to pane cells. One character is one cell,
/// wrapped logical lines continue on the next grid row, and spans outside the
/// viewport or behind a horizontal scroll are dropped. The query is capped, so
/// the work per frame is bounded even with the maximum number of matches.
///
/// No terminal output is read here: new child text cannot add or move a
/// highlight until the query changes and `refresh` replaces the match list.
pub fn highlight_rows(
    state: &SearchState,
    display_offset: usize,
    rows: u16,
    cols: u16,
    offset: (u16, u16),
) -> HighlightRows {
    let mut drawn = HighlightRows::default();
    if !state.open || state.query.is_empty() || rows == 0 || cols == 0 {
        return drawn;
    }
    let width = usize::from(cols);
    let length = state.query.chars().count().min(MAX_QUERY_CHARS);
    if length == 0 {
        return drawn;
    }
    for (index, hit) in state.matches.iter().enumerate() {
        let selected = index == state.index;
        let end = hit.column.saturating_add(length);
        let first_row = (hit.column / width) as i64;
        let last_row = ((end - 1) / width) as i64;
        for grid_row in first_row..=last_row {
            let from = if grid_row == first_row {
                hit.column % width
            } else {
                0
            };
            let to = if grid_row == last_row {
                ((end - 1) % width) + 1
            } else {
                width
            };
            let row = hit.line as i64 + grid_row + display_offset as i64 - i64::from(offset.1);
            if row < 0 || row >= i64::from(rows) {
                continue;
            }
            let first = (from as i64 - i64::from(offset.0)).max(0);
            let last = (to as i64 - 1 - i64::from(offset.0)).min(i64::from(cols) - 1);
            if first <= last {
                let span = (row as u16, first as u16, last as u16);
                drawn.matches.push(span);
                if selected {
                    drawn.current.push(span);
                }
            }
        }
    }
    drawn
}

/// Draws the one-line bar at the bottom, over the snapshot already painted.
pub fn render_search_bar(frame: &mut Frame, area: Rect, text: &str) {
    let width = area.width.min(MAX_BAR_WIDTH);
    let rect = Rect::new(area.x, area.y + area.height.saturating_sub(1), width, 1);
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(fit_bar(text, usize::from(width)))
            .style(Style::default().add_modifier(Modifier::REVERSED)),
        rect,
    );
}

/// What the viewer does with one key press relative to its search bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewerSearchAction {
    Open,
    Close,
    Jump,
    Next,
    Prev,
    Input(char),
    Backspace,
    /// Let the viewer's own key handling see this one.
    Pass,
    /// A release or an unhandled key: consume it without touching the child.
    Ignore,
}

/// `F2` opens; `F3`/`Shift+F3` navigate, `Enter` jumps, `Esc` or `F2` closes.
/// While the bar is open every other key is consumed, except the detach chord,
/// which is passed through so it still reaches the viewer.
pub fn viewer_search_action(key: KeyEvent, open: bool) -> ViewerSearchAction {
    if key.kind == KeyEventKind::Release {
        return ViewerSearchAction::Ignore;
    }
    if is_exit_key(key) {
        return ViewerSearchAction::Pass;
    }
    if !open {
        return if key.code == KeyCode::F(2) {
            ViewerSearchAction::Open
        } else {
            ViewerSearchAction::Pass
        };
    }
    match key.code {
        KeyCode::F(2) | KeyCode::Esc => ViewerSearchAction::Close,
        KeyCode::Enter => ViewerSearchAction::Jump,
        KeyCode::F(3) if key.modifiers.contains(KeyModifiers::SHIFT) => ViewerSearchAction::Prev,
        KeyCode::F(3) => ViewerSearchAction::Next,
        KeyCode::Backspace => ViewerSearchAction::Backspace,
        KeyCode::Char(ch) if !ch.is_control() => ViewerSearchAction::Input(ch),
        _ => ViewerSearchAction::Ignore,
    }
}

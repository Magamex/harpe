//! Pure state for the mux's literal scrollback search. No terminal I/O and no
//! daemon calls: the interactive loop refreshes matches from an `Emulator` and
//! only applies the chosen jump to a pane's viewport.

use harpe_emulator::{Emulator, SearchMatch, MAX_SEARCH_MATCHES};

/// Keeps the search bar and the amount of work per keystroke bounded.
pub const MAX_QUERY_CHARS: usize = 64;
/// `?N/M` plus a margin, so a long count cannot eat the pane border.
pub const MAX_MARKER_CHARS: usize = 12;

/// Query being typed and the frozen list of matches it produced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchState {
    pub query: String,
    pub open: bool,
    pub index: usize,
    pub matches: Vec<SearchMatch>,
}

impl SearchState {
    pub fn open(&mut self) {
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
    pub fn set_matches(&mut self, matches: Vec<SearchMatch>) {
        self.matches = matches;
        if self.matches.is_empty() {
            self.index = 0;
        } else {
            self.index = self.index.min(self.matches.len() - 1);
        }
    }

    /// Recompute against the pane's whole buffer. Matches are frozen until the
    /// query changes or the search is opened again, so new child output cannot
    /// move the selection under the user's feet.
    pub fn refresh(&mut self, emulator: &Emulator) {
        let matches = emulator.search(&self.query, MAX_SEARCH_MATCHES);
        self.set_matches(matches);
    }

    pub fn current(&self) -> Option<SearchMatch> {
        self.matches.get(self.index).copied()
    }

    /// Next match, wrapping around. Returns whether there was one to select.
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

    /// Compact position marker for the pane title and the search bar.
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

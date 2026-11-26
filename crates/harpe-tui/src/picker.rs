//! Pure state for the session picker used when adding tabs or panes.
//!
//! The picker never talks to the daemon: the interactive loop feeds it a
//! snapshot of `session.list`. Keeping selection and hit-testing here lets the
//! mouse and keyboard paths share the same decisions.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerMode {
    NewTab,
    AddToTab,
}

impl PickerMode {
    pub fn title(self) -> &'static str {
        match self {
            Self::NewTab => " Nuevo tab ",
            Self::AddToTab => " Agregar al tab ",
        }
    }
}

/// What the picker wants the caller to do after a keystroke.
#[derive(Debug, PartialEq, Eq)]
pub enum PickerInput {
    None,
    Confirm(Vec<String>),
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerEntry {
    pub id: String,
    pub label: String,
    pub state: String,
}

impl PickerEntry {
    pub fn new(id: impl Into<String>, label: impl Into<String>, state: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            state: state.into(),
        }
    }
}

#[derive(Debug)]
pub struct Picker {
    pub mode: PickerMode,
    pub entries: Vec<PickerEntry>,
    pub cursor: usize,
    pub selected: Vec<String>,
    dismissed: bool,
}

impl Picker {
    pub fn new(mode: PickerMode, entries: Vec<PickerEntry>) -> Self {
        Self {
            mode,
            entries,
            cursor: 0,
            selected: Vec::new(),
            dismissed: false,
        }
    }

    pub fn move_cursor(&mut self, delta: isize) {
        if self.entries.is_empty() {
            self.cursor = 0;
            return;
        }
        let len = self.entries.len() as isize;
        self.cursor = (self.cursor as isize + delta).rem_euclid(len) as usize;
    }

    pub fn toggle(&mut self) {
        if let Some(entry) = self.entries.get(self.cursor) {
            let id = entry.id.clone();
            if let Some(index) = self.selected.iter().position(|selected| selected == &id) {
                self.selected.remove(index);
            } else {
                self.selected.push(id);
            }
        }
    }

    /// Explicit selection wins; with none, Enter uses the cursor's row.
    pub fn ids(&self) -> Vec<String> {
        if self.dismissed {
            return Vec::new();
        }
        if self.selected.is_empty() {
            return self
                .entries
                .get(self.cursor)
                .map(|entry| vec![entry.id.clone()])
                .unwrap_or_default();
        }
        self.entries
            .iter()
            .filter(|entry| self.selected.contains(&entry.id))
            .map(|entry| entry.id.clone())
            .collect()
    }

    pub fn dismiss(&mut self) {
        self.dismissed = true;
        self.selected.clear();
    }

    pub fn is_dismissed(&self) -> bool {
        self.dismissed
    }

    /// Navigation, selection and confirm/cancel keys. Everything else is
    /// swallowed while the overlay is open.
    pub fn handle_key(&mut self, key: KeyEvent) -> PickerInput {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.move_cursor(-1);
                PickerInput::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.move_cursor(1);
                PickerInput::None
            }
            KeyCode::Char(' ') => {
                self.toggle();
                PickerInput::None
            }
            KeyCode::Enter => PickerInput::Confirm(self.ids()),
            KeyCode::Esc => {
                self.dismiss();
                PickerInput::Cancel
            }
            _ => PickerInput::None,
        }
    }
}

/// Centered overlay for the picker, leaving a margin on small terminals.
pub fn picker_rect(area: Rect) -> Rect {
    let width = 70.min(area.width.saturating_sub(4));
    let height = 14.min(area.height.saturating_sub(4));
    Rect::new(
        area.x + (area.width.saturating_sub(width)) / 2,
        area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    )
}

/// Click on a picker row moves the cursor there; the border and footer do not.
pub fn picker_row_at(x: u16, y: u16, rect: Rect, count: usize) -> Option<usize> {
    if y <= rect.y || x <= rect.x {
        return None;
    }
    if y >= rect.y.saturating_add(rect.height).saturating_sub(1) {
        return None;
    }
    if x >= rect.right().saturating_sub(1) {
        return None;
    }
    let index = (y - rect.y - 1) as usize;
    (index < count).then_some(index)
}

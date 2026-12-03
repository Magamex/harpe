//! Shared multiline editor for the queue (`i`) and broadcast (`B`) overlays.
//!
//! The editor is pure: it never writes to a PTY. `Enter` inserts a newline,
//! `F2` (or `Ctrl+Enter`) sends, `Esc` closes, and pasted text is cleaned and
//! capped with a visible warning.

use crossterm::event::{KeyCode, KeyModifiers};

use crate::queue::{normalize_paste, validate, MAX_MESSAGE_CHARS, MAX_MESSAGE_LINES};

/// Lines shown at once in the panel.
pub const VISIBLE_LINES: usize = 6;
pub const TRUNCATED_PASTE: &str = "pegado recortado a 2.000 caracteres / 40 líneas";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Editor {
    pub text: String,
    /// Cursor position as a char index.
    pub cursor: usize,
    /// First visible line.
    pub scroll: usize,
    pub warning: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyResult {
    Ignored,
    Edited,
    Send,
    Close,
}

/// `1.234` thousands format used by the footer.
pub fn format_count(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push('.');
        }
        out.push(ch);
    }
    out
}

impl Editor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the editor contents with an existing message and put the cursor
    /// at the end, scrolled so the last line is visible.
    pub fn load(&mut self, text: &str) {
        self.text = text.to_owned();
        self.cursor = self.chars();
        self.scroll = self.lines().saturating_sub(VISIBLE_LINES);
        self.warning = None;
    }

    pub fn chars(&self) -> usize {
        self.text.chars().count()
    }

    pub fn lines(&self) -> usize {
        self.text.split('\n').count()
    }

    /// Validated text ready to enqueue. Trailing newlines do not reach the PTY.
    pub fn send_text(&self) -> Result<String, &'static str> {
        validate(&self.text)
    }

    pub fn footer(&self) -> String {
        format!(
            "{}/{} · {}/{} líneas · F2 enviar",
            format_count(self.chars()),
            format_count(MAX_MESSAGE_CHARS),
            self.lines(),
            MAX_MESSAGE_LINES
        )
    }

    /// First line for list rows, with the remaining count when multiline.
    pub fn preview(&self) -> String {
        crate::queue::preview(&self.text)
    }

    pub fn cursor_line(&self) -> usize {
        self.text
            .chars()
            .take(self.cursor)
            .filter(|ch| *ch == '\n')
            .count()
    }

    pub fn cursor_column(&self) -> usize {
        self.cursor
            .saturating_sub(self.line_start(self.cursor_line()))
    }

    /// Lines visible from the current vertical scroll, capped to the viewport.
    pub fn visible(&self) -> Vec<String> {
        self.text
            .split('\n')
            .skip(self.scroll)
            .take(VISIBLE_LINES)
            .map(str::to_owned)
            .collect()
    }

    fn byte_at(&self, char_index: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_index)
            .map(|(byte, _)| byte)
            .unwrap_or(self.text.len())
    }

    fn line_start(&self, line: usize) -> usize {
        let mut current = 0usize;
        let mut start = 0usize;
        for (index, ch) in self.text.chars().enumerate() {
            if ch == '\n' {
                if current == line {
                    return start;
                }
                current += 1;
                start = index + 1;
            }
        }
        if current == line {
            start
        } else {
            self.chars()
        }
    }

    fn line_end(&self, line: usize) -> usize {
        let mut current = 0usize;
        for (index, ch) in self.text.chars().enumerate() {
            if ch == '\n' {
                if current == line {
                    return index;
                }
                current += 1;
            }
        }
        self.chars()
    }

    fn clamp_cursor(&mut self) {
        self.cursor = self.cursor.min(self.chars());
        self.follow_cursor();
    }

    fn follow_cursor(&mut self) {
        let line = self.cursor_line();
        if line < self.scroll {
            self.scroll = line;
        } else if line >= self.scroll + VISIBLE_LINES {
            self.scroll = line + 1 - VISIBLE_LINES;
        }
    }

    pub fn insert_char(&mut self, ch: char) -> bool {
        if ch == '\n' {
            if self.lines() >= MAX_MESSAGE_LINES || self.chars() >= MAX_MESSAGE_CHARS {
                return false;
            }
        } else if ch.is_control() || self.chars() >= MAX_MESSAGE_CHARS {
            return false;
        }
        let at = self.byte_at(self.cursor);
        self.text.insert(at, ch);
        self.cursor += 1;
        self.follow_cursor();
        true
    }

    pub fn paste(&mut self, raw: &str) {
        let (clean, capped) = normalize_paste(raw);
        let mut truncated = capped;
        for ch in clean.chars() {
            if !self.insert_char(ch) {
                truncated = true;
                break;
            }
        }
        if truncated {
            self.warning = Some(TRUNCATED_PASTE.to_owned());
        }
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let at = self.byte_at(self.cursor - 1);
        self.text.remove(at);
        self.cursor -= 1;
        self.clamp_cursor();
    }

    pub fn delete(&mut self) {
        if self.cursor >= self.chars() {
            return;
        }
        let at = self.byte_at(self.cursor);
        self.text.remove(at);
        self.clamp_cursor();
    }

    pub fn move_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
        self.follow_cursor();
    }

    pub fn move_right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.chars());
        self.follow_cursor();
    }

    pub fn move_home(&mut self) {
        self.cursor = self.line_start(self.cursor_line());
        self.follow_cursor();
    }

    pub fn move_end(&mut self) {
        self.cursor = self.line_end(self.cursor_line());
        self.follow_cursor();
    }

    pub fn move_up(&mut self) {
        let line = self.cursor_line();
        if line == 0 {
            return;
        }
        let column = self.cursor_column();
        let target = line - 1;
        let start = self.line_start(target);
        let end = self.line_end(target);
        self.cursor = (start + column).min(end);
        self.follow_cursor();
    }

    pub fn move_down(&mut self) {
        let line = self.cursor_line();
        if line + 1 >= self.lines() {
            return;
        }
        let column = self.cursor_column();
        let target = line + 1;
        let start = self.line_start(target);
        let end = self.line_end(target);
        self.cursor = (start + column).min(end);
        self.follow_cursor();
    }

    pub fn handle_key(&mut self, code: KeyCode, modifiers: KeyModifiers) -> KeyResult {
        match code {
            KeyCode::Esc => KeyResult::Close,
            KeyCode::F(2) => KeyResult::Send,
            KeyCode::Enter if modifiers.contains(KeyModifiers::CONTROL) => KeyResult::Send,
            KeyCode::Enter => {
                self.insert_char('\n');
                KeyResult::Edited
            }
            KeyCode::Backspace => {
                self.backspace();
                KeyResult::Edited
            }
            KeyCode::Delete => {
                self.delete();
                KeyResult::Edited
            }
            KeyCode::Left => {
                self.move_left();
                KeyResult::Edited
            }
            KeyCode::Right => {
                self.move_right();
                KeyResult::Edited
            }
            KeyCode::Up => {
                self.move_up();
                KeyResult::Edited
            }
            KeyCode::Down => {
                self.move_down();
                KeyResult::Edited
            }
            KeyCode::Home => {
                self.move_home();
                KeyResult::Edited
            }
            KeyCode::End => {
                self.move_end();
                KeyResult::Edited
            }
            KeyCode::Char(ch)
                if !ch.is_control()
                    && !modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if self.insert_char(ch) {
                    KeyResult::Edited
                } else {
                    KeyResult::Ignored
                }
            }
            _ => KeyResult::Ignored,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_adds_a_line_and_f2_or_ctrl_enter_send_the_same_text() {
        let mut typed = Editor::new();
        typed.text = "uno".to_owned();
        typed.cursor = 3;
        assert_eq!(
            typed.handle_key(KeyCode::Enter, KeyModifiers::NONE),
            KeyResult::Edited
        );
        assert_eq!(typed.text, "uno\n");
        assert_eq!(typed.send_text().unwrap(), "uno");
        assert_eq!(
            typed.handle_key(KeyCode::F(2), KeyModifiers::NONE),
            KeyResult::Send
        );

        let mut chord = Editor::new();
        chord.text = "uno".to_owned();
        chord.cursor = 3;
        assert_eq!(
            chord.handle_key(KeyCode::Enter, KeyModifiers::CONTROL),
            KeyResult::Send
        );
        assert_eq!(chord.send_text().unwrap(), typed.send_text().unwrap());
    }

    #[test]
    fn paste_is_capped_and_the_footer_shows_the_top() {
        let mut editor = Editor::new();
        editor.paste(&"x".repeat(MAX_MESSAGE_CHARS + 500));
        assert_eq!(editor.chars(), MAX_MESSAGE_CHARS);
        assert_eq!(editor.lines(), 1);
        assert_eq!(editor.footer(), "2.000/2.000 · 1/40 líneas · F2 enviar");
        assert_eq!(editor.warning.as_deref(), Some(TRUNCATED_PASTE));
    }

    #[test]
    fn cursor_moves_and_scrolls_only_vertically() {
        let mut editor = Editor::new();
        editor.text = (1..=10)
            .map(|line| format!("l{line}"))
            .collect::<Vec<_>>()
            .join("\n");
        editor.cursor = editor.chars();
        editor.follow_cursor();
        assert_eq!(editor.scroll, 4);
        assert_eq!(editor.cursor_line(), 9);
        editor.move_up();
        assert_eq!(editor.cursor_column(), 2);
        editor.move_home();
        assert_eq!(editor.cursor_column(), 0);
        editor.move_end();
        assert_eq!(editor.cursor_column(), 2);
    }

    #[test]
    fn preview_marks_the_remaining_lines() {
        let mut editor = Editor::new();
        editor.text = "uno\ndos\ntres".to_owned();
        assert_eq!(editor.preview(), "uno (+2 líneas)");
        editor.text = "uno".to_owned();
        assert_eq!(editor.preview(), "uno");
    }
}

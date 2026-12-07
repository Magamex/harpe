//! Pure state for literal terminal copy mode plus the local clipboard handoff.
//!
//! The model never touches a terminal or a daemon: it only stores grid
//! coordinates. The interactive loop converts those coordinates to and from a
//! pane's viewport, asks the emulator for the text and writes it to the
//! desktop clipboard through a short-lived OS command. No configuration, files
//! or dependencies are added. The mux and the attached viewer share this
//! module, so their caps and semantics cannot drift apart.

use std::process::Stdio;

use anyhow::{bail, Context, Result};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use harpe_emulator::{ScreenSnapshot, TextRange};
use ratatui::layout::Rect;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::input::is_exit_key;

/// Marker budget for a pane title: `copia NxM` plus a little margin.
pub const MAX_COPY_MARKER_CHARS: usize = 14;

/// Fixed PowerShell program, base64 of UTF-16LE, that reads exact bytes from
/// stdin and puts them on the Windows clipboard. No user text travels in an
/// argument, and one trailing newline is removed before copying.
#[cfg(windows)]
const WINDOWS_CLIPBOARD_COMMAND: &str = concat!(
    "JABzAD0AWwBDAG8AbgBzAG8AbABlAF0AOgA6AEkAbgAuAFIAZQBhAGQAVABvAEUAbgBkACgAKQAuAFQAcgBpAG0ARQBuAGQAKABbAGMAaABhAHIAXQAxADMALABbAGMAaABhAHIAXQAxADAAKQA7",
    "AFMAZQB0AC0AQwBsAGkAcABiAG8AYQByAGQAIAAtAFYAYQBsAHUAZQAgACQAcwA="
);

/// One grid position. Negative lines are scrollback; columns are cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CopyPoint {
    pub line: i32,
    pub col: u16,
}

/// Vi-like copy mode. `anchor` exists only while a selection is being made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopyState {
    pub active: bool,
    pub head: CopyPoint,
    pub anchor: Option<CopyPoint>,
}

/// The only decisions copy mode makes about a keystroke. Page motions are
/// reported separately so the caller can scroll the emulator too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyAction {
    Move(i32, i32),
    PageUp,
    PageDown,
    Select,
    Copy,
    Cancel,
    Exit,
    Ignore,
}

/// Maps a press to a copy action. Modified characters are ignored so the
/// prefix chord, `Ctrl+Shift+Q` and terminal shortcuts keep their meaning.
pub fn copy_action(key: KeyEvent, selecting: bool) -> CopyAction {
    if key.kind == KeyEventKind::Release {
        return CopyAction::Ignore;
    }
    let modified = key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
    match key.code {
        KeyCode::PageUp => CopyAction::PageUp,
        KeyCode::PageDown => CopyAction::PageDown,
        KeyCode::Esc if selecting => CopyAction::Cancel,
        KeyCode::Esc => CopyAction::Exit,
        KeyCode::Char('q' | 'Q') if !modified => CopyAction::Exit,
        KeyCode::Char('y' | 'Y') if !modified => CopyAction::Copy,
        KeyCode::Enter if !modified => CopyAction::Copy,
        KeyCode::Char('v' | ' ') if !modified => CopyAction::Select,
        KeyCode::Char('h') | KeyCode::Left if !modified => CopyAction::Move(0, -1),
        KeyCode::Char('l') | KeyCode::Right if !modified => CopyAction::Move(0, 1),
        KeyCode::Char('j') | KeyCode::Down if !modified => CopyAction::Move(1, 0),
        KeyCode::Char('k') | KeyCode::Up if !modified => CopyAction::Move(-1, 0),
        KeyCode::Char('0') if !modified => CopyAction::Move(0, i32::MIN),
        KeyCode::Char('$') if !modified => CopyAction::Move(0, i32::MAX),
        _ => CopyAction::Ignore,
    }
}

/// A copy result notice survives key releases: on Windows a press is followed
/// by a release that must not wipe the message before the next frame.
pub fn clears_copy_notice(key: KeyEvent) -> bool {
    key.kind == KeyEventKind::Press
}

/// What the attached viewer does with one key press relative to copy mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewerCopyAction {
    /// `F4` while idle: enter copy mode.
    Open,
    /// `F4` while active: leave copy mode.
    Exit,
    /// The detach chord: let the viewer's own handler see it.
    Pass,
    /// A vi-like press handled by the shared `copy_action`.
    Action(CopyAction),
    Ignore,
}

/// `F4` toggles copy mode in the viewer; every other press is delegated to
/// the shared vi table. The detach chord is passed through before any mode
/// consumes it, and key releases are ignored.
pub fn viewer_copy_action(key: KeyEvent, active: bool, selecting: bool) -> ViewerCopyAction {
    if key.kind == KeyEventKind::Release {
        return ViewerCopyAction::Ignore;
    }
    if is_exit_key(key) {
        return ViewerCopyAction::Pass;
    }
    if key.code == KeyCode::F(4) {
        return if active {
            ViewerCopyAction::Exit
        } else {
            ViewerCopyAction::Open
        };
    }
    ViewerCopyAction::Action(copy_action(key, selecting))
}

impl CopyState {
    /// Starts at the oldest visible line: the point from which reading the
    /// scrollback makes sense, without jumping over the live prompt.
    pub fn enter(&mut self, top_line: i32) {
        self.active = true;
        self.head = CopyPoint {
            line: top_line,
            col: 0,
        };
        self.anchor = None;
    }

    pub fn exit(&mut self) {
        self.active = false;
        self.anchor = None;
    }

    /// Clamps the head to the retained grid and the visible columns.
    pub fn move_by(&mut self, lines: i32, cols: i32, min_line: i32, max_line: i32, max_col: u16) {
        let line = (self.head.line as i64 + lines as i64).clamp(min_line as i64, max_line as i64);
        let col = (self.head.col as i64 + cols as i64).clamp(0, i64::from(max_col));
        self.head = CopyPoint {
            line: line as i32,
            col: col as u16,
        };
    }

    pub fn toggle_select(&mut self) {
        self.anchor = if self.anchor.is_some() {
            None
        } else {
            Some(self.head)
        };
    }

    pub fn cancel_selection(&mut self) {
        self.anchor = None;
    }

    /// Inclusive rectangle covering the selection, or just the head when no
    /// selection was made. The caller can widen a bare head to a whole line.
    pub fn range(&self) -> TextRange {
        let start = self.anchor.unwrap_or(self.head);
        let end = self.head;
        TextRange {
            start_line: start.line.min(end.line),
            start_col: if start.line == end.line {
                start.col.min(end.col)
            } else if start.line < end.line {
                start.col
            } else {
                end.col
            },
            end_line: start.line.max(end.line),
            end_col: if start.line == end.line {
                start.col.max(end.col)
            } else if start.line < end.line {
                end.col
            } else {
                start.col
            },
        }
    }

    /// Short title marker. It names a mode, never the text underneath it.
    pub fn marker(&self) -> String {
        let range = self.range();
        let lines = (range.end_line - range.start_line + 1).max(1) as usize;
        let cols = if lines == 1 {
            usize::from(range.end_col - range.start_col + 1)
        } else {
            usize::from(range.start_col.max(range.end_col)) + 1
        };
        let text = if self.anchor.is_none() {
            "copia".to_owned()
        } else if lines == 1 {
            format!("copia {cols}c")
        } else {
            format!("copia {lines}L")
        };
        text.chars().take(MAX_COPY_MARKER_CHARS).collect()
    }

    /// One-line status shown at the bottom while the mode is open.
    pub fn status_line(&self) -> String {
        let suffix = if self.anchor.is_some() {
            " · marcado"
        } else {
            ""
        };
        format!(
            "copia · línea {} col {}{suffix} · v marca · y copia · Esc sale",
            self.head.line, self.head.col
        )
    }
}

/// Title marker for the panel that owns copy mode. Like a search count, it is
/// view geometry and survives `--plain`.
pub fn copy_marker(owner: &str, selected: Option<&str>, state: &CopyState) -> String {
    if !state.active || selected != Some(owner) {
        return String::new();
    }
    format!(" {}", state.marker())
}

/// Logical line range and last column available to copy mode. Negative lines
/// are scrollback; the top is `-display_offset` so a scrolled view can still
/// reach the history above it.
pub fn copy_bounds(snapshot: &ScreenSnapshot) -> (i32, i32, u16) {
    let offset = i32::try_from(snapshot.scrollback.display_offset).unwrap_or(i32::MAX);
    let top = offset.saturating_neg();
    (
        top,
        top + i32::from(snapshot.rows) - 1,
        snapshot.cols.saturating_sub(1),
    )
}

/// Selected cells in viewport coordinates as `(row, first_col, last_col)`.
/// Lines outside the visible snapshot and columns before a horizontal scroll
/// are dropped; the rest is clipped to the pane.
pub fn selection_rows(
    state: &CopyState,
    display_offset: usize,
    rows: u16,
    cols: u16,
    offset: (u16, u16),
) -> Vec<(u16, u16, u16)> {
    if !state.active || rows == 0 || cols == 0 {
        return Vec::new();
    }
    let range = state.range();
    let mut drawn = Vec::new();
    for line in range.start_line..=range.end_line {
        let row = line as i64 + display_offset as i64 - i64::from(offset.1);
        if row < 0 || row >= i64::from(rows) {
            continue;
        }
        let from = if line == range.start_line {
            i64::from(range.start_col)
        } else {
            0
        };
        let to = if line == range.end_line {
            i64::from(range.end_col)
        } else {
            i64::from(cols) - 1
        };
        let first = (from - i64::from(offset.0)).max(0);
        let last = (to - i64::from(offset.0)).min(i64::from(cols) - 1);
        if first <= last {
            drawn.push((row as u16, first as u16, last as u16));
        }
    }
    drawn
}

/// Maps a mouse position inside a pane to a logical grid point. Clicks on the
/// tab bar, borders or outside the pane produce `None`.
pub fn point_at(
    column: u16,
    row: u16,
    inner: Rect,
    offset: (u16, u16),
    display_offset: usize,
) -> Option<CopyPoint> {
    let local_col = column.checked_sub(inner.x)?;
    let local_row = row.checked_sub(inner.y)?;
    if local_col >= inner.width || local_row >= inner.height {
        return None;
    }
    Some(CopyPoint {
        line: i32::from(local_row) + i32::from(offset.1) - display_offset as i32,
        col: local_col.saturating_add(offset.0),
    })
}

/// Puts exact UTF-8 bytes on the desktop clipboard. No file is written and no
/// process receives the selected text in an argument: it goes through stdin.
pub async fn write_clipboard(text: &str) -> Result<()> {
    #[cfg(windows)]
    {
        let mut child = Command::new("powershell.exe")
            .arg("-NoProfile")
            .arg("-EncodedCommand")
            .arg(WINDOWS_CLIPBOARD_COMMAND)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("no se pudo abrir powershell para el portapapeles")?;
        let mut stdin = child.stdin.take().context("stdin del portapapeles")?;
        stdin
            .write_all(text.as_bytes())
            .await
            .context("no se pudo escribir en el portapapeles")?;
        drop(stdin);
        let output = child
            .wait_with_output()
            .await
            .context("esperando el portapapeles")?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!(
                "portapapeles no disponible: {}",
                stderr.trim().chars().take(120).collect::<String>()
            );
        }
    }
    #[cfg(not(windows))]
    {
        let programs: [(&str, &[&str]); 3] = [
            ("pbcopy", &[]),
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
        ];
        let mut last = None;
        for (program, args) in programs {
            let mut child = match Command::new(program)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(child) => child,
                Err(error) => {
                    last = Some(error);
                    continue;
                }
            };
            let mut stdin = child.stdin.take().context("stdin del portapapeles")?;
            if let Err(error) = stdin.write_all(text.as_bytes()).await {
                last = Some(error);
                continue;
            }
            drop(stdin);
            return child
                .wait()
                .await
                .context("esperando el portapapeles")
                .map(|_| ());
        }
        return Err(anyhow::anyhow!(
            "portapapeles no disponible: {}",
            last.map_or_else(|| "sin herramienta".to_owned(), |error| error.to_string())
        ));
    }
    #[cfg(windows)]
    Ok(())
}

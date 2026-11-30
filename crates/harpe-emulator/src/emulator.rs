//! Private adapter around `alacritty_terminal`.
//!
//! Only this module imports the backend. Everything crossing its boundary is
//! converted into the owned types declared at the crate root.

use std::sync::{Arc, Mutex};

use alacritty_terminal::{
    event::{Event, EventListener},
    grid::{Dimensions, Grid, Scroll},
    index::{Column, Line, Point},
    term::{
        cell::{Cell, Flags as CellBit},
        Config, Term, TermMode,
    },
    vte::ansi::{
        Color as VteColor, CursorShape as VteCursorShape, CursorStyle as VteCursorStyle,
        NamedColor, Processor, Rgb,
    },
};
use anyhow::Result;

use crate::{
    CellFlags, Cursor, CursorShape, CursorStyle, Modes, Paint, ScreenCell, ScreenSnapshot,
    Scrollback, SearchMatch, TextRange, MAX_COPY_BYTES, MAX_SEARCH_MATCHES,
};

/// Captures OSC title changes without exposing the backend's event type.
#[derive(Clone, Default)]
struct TitleSink {
    slot: Arc<Mutex<Option<String>>>,
}

impl TitleSink {
    fn get(&self) -> Option<String> {
        self.slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn set(&self, title: Option<String>) {
        *self
            .slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = title;
    }
}

impl EventListener for TitleSink {
    fn send_event(&self, event: Event) {
        match event {
            Event::Title(title) => self.set(Some(title)),
            Event::ResetTitle => self.set(None),
            _ => {}
        }
    }
}

/// Dimensions handed to the backend. History size comes from `Config`.
#[derive(Clone, Copy)]
struct Viewport {
    cols: u16,
    rows: u16,
}

impl Viewport {
    fn clamped(cols: u16, rows: u16) -> Self {
        Self {
            cols: cols.max(1),
            rows: rows.max(1),
        }
    }
}

impl Dimensions for Viewport {
    fn total_lines(&self) -> usize {
        usize::from(self.rows)
    }

    fn screen_lines(&self) -> usize {
        usize::from(self.rows)
    }

    fn columns(&self) -> usize {
        usize::from(self.cols)
    }
}

/// Stateful terminal emulator with a snapshot-based read API.
///
/// The parser is kept across calls so escape sequences split across PTY reads
/// are handled correctly.
pub struct Emulator {
    term: Term<TitleSink>,
    processor: Processor,
    title: TitleSink,
    cols: u16,
    rows: u16,
    bytes_processed: u64,
    version: u64,
}

impl Emulator {
    /// Creates an emulator with at least one row and one column.
    pub fn new(cols: u16, rows: u16, scrollback_lines: usize) -> Self {
        let viewport = Viewport::clamped(cols, rows);
        let title = TitleSink::default();

        let config = Config {
            scrolling_history: scrollback_lines,
            ..Config::default()
        };

        Self {
            term: Term::new(config, &viewport, title.clone()),
            processor: Processor::new(),
            title,
            cols: viewport.cols,
            rows: viewport.rows,
            bytes_processed: 0,
            version: 0,
        }
    }

    /// Feeds raw PTY output to the parser.
    ///
    /// The current backend cannot fail here; `Result` keeps this API stable.
    pub fn process(&mut self, bytes: &[u8]) -> Result<()> {
        self.bytes_processed = self.bytes_processed.saturating_add(bytes.len() as u64);
        self.processor.advance(&mut self.term, bytes);
        self.touch();
        Ok(())
    }

    /// Resizes the visible grid, keeping the scrollback intact.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        let viewport = Viewport::clamped(cols, rows);
        self.cols = viewport.cols;
        self.rows = viewport.rows;
        self.term.resize(viewport);
        self.touch();
    }

    pub fn scroll_page_up(&mut self) {
        self.scroll(Scroll::PageUp);
    }

    pub fn scroll_page_down(&mut self) {
        self.scroll(Scroll::PageDown);
    }

    pub fn scroll_bottom(&mut self) {
        self.scroll(Scroll::Bottom);
    }

    /// Move a fixed number of lines towards older history. Used by the wheel.
    pub fn scroll_up_lines(&mut self, lines: usize) {
        self.scroll(Scroll::Delta(i32::try_from(lines).unwrap_or(i32::MAX)));
    }

    /// Move a fixed number of lines towards the live screen. Used by the wheel.
    pub fn scroll_down_lines(&mut self, lines: usize) {
        self.scroll(Scroll::Delta(-i32::try_from(lines).unwrap_or(i32::MAX)));
    }

    /// Bring a grid line (negative for scrollback) to the top of the viewport.
    /// The target is clamped to the lines actually retained in history.
    pub fn scroll_to_line(&mut self, line: i32) {
        let history = self.term.grid().history_size();
        let target = usize::try_from(line.saturating_neg())
            .unwrap_or(usize::MAX)
            .min(history);
        let current = self.term.grid().display_offset();
        let delta =
            (target as i64 - current as i64).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        self.scroll(Scroll::Delta(delta));
    }

    /// Find literal, case-insensitive matches in history and on the visible
    /// screen. Wrapped rows are joined so a phrase can cross a row boundary.
    /// The result is oldest first and never longer than `limit`.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchMatch> {
        let needle = query.to_lowercase();
        let limit = limit.min(MAX_SEARCH_MATCHES);
        if needle.is_empty() || limit == 0 {
            return Vec::new();
        }

        let grid = self.term.grid();
        let cols = grid.columns();
        let mut lines: Vec<(i32, String)> = Vec::new();
        let mut wrapped = false;
        for line in grid.topmost_line().0..=grid.bottommost_line().0 {
            let text = read_line_text(grid, line, cols);
            if wrapped {
                if let Some(last) = lines.last_mut() {
                    last.1.push_str(&text);
                }
            } else {
                lines.push((line, text));
            }
            wrapped = grid[Point::new(Line(line), Column(cols - 1))]
                .flags
                .contains(CellBit::WRAPLINE);
        }

        let mut found = Vec::new();
        for (line, text) in lines {
            let haystack = text.to_lowercase();
            let mut from = 0;
            while let Some(at) = haystack[from..].find(&needle) {
                let byte = from + at;
                found.push(SearchMatch {
                    line,
                    column: haystack[..byte].chars().count(),
                });
                if found.len() >= limit {
                    return found;
                }
                from = byte + needle.len();
                if from > haystack.len() {
                    break;
                }
            }
        }
        found
    }

    /// Text of one grid line, without padding or double-width spacers.
    /// Returns `None` outside the retained history and visible screen.
    pub fn line_text(&self, line: i32) -> Option<String> {
        let grid = self.term.grid();
        if line < grid.topmost_line().0 || line > grid.bottommost_line().0 {
            return None;
        }
        Some(read_columns(grid, line, 0, grid.columns() - 1))
    }

    /// Copies an inclusive cell rectangle. Each grid row is one output line;
    /// trailing blanks are trimmed and double-width spacers are skipped. The
    /// result is cut at whole line boundaries so no UTF-8 character is split
    /// and never exceeds [`MAX_COPY_BYTES`].
    pub fn selected_text(&self, range: TextRange) -> String {
        let grid = self.term.grid();
        let first = range
            .start_line
            .clamp(grid.topmost_line().0, grid.bottommost_line().0);
        let last = range.end_line.clamp(first, grid.bottommost_line().0);
        let columns = grid.columns() - 1;
        let mut text = String::new();

        for line in first..=last {
            let from = if line == range.start_line {
                range.start_col.min(columns as u16)
            } else {
                0
            };
            let to = if line == range.end_line {
                range.end_col.min(columns as u16)
            } else {
                columns as u16
            };
            let row = read_columns(grid, line, from as usize, to as usize);
            if text.len() + row.len() + 1 > MAX_COPY_BYTES {
                break;
            }
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&row);
        }
        text
    }

    /// Builds an owned snapshot that does not borrow emulator state.
    pub fn snapshot(&self) -> ScreenSnapshot {
        let grid = self.term.grid();
        let cols = grid.columns().min(usize::from(u16::MAX));
        let rows = grid.screen_lines().min(usize::from(u16::MAX));
        let mode = self.term.mode();
        let display_offset = grid.display_offset();

        ScreenSnapshot {
            cols: self.cols,
            rows: self.rows,
            cells: collect_cells(grid, cols, rows, display_offset),
            cursor: read_cursor(
                grid,
                mode,
                self.term.cursor_style(),
                cols,
                rows,
                display_offset,
            ),
            modes: read_modes(mode),
            title: self.title.get(),
            scrollback: Scrollback {
                total_lines: grid.history_size(),
                display_offset,
            },
            bytes_processed: self.bytes_processed,
            version: self.version,
        }
    }

    fn scroll(&mut self, direction: Scroll) {
        self.term.scroll_display(direction);
        self.touch();
    }

    fn touch(&mut self) {
        self.version = self.version.wrapping_add(1);
    }
}

/// The grid indexes history with negative line numbers. Adding `display_offset`
/// to the viewport row keeps the snapshot in sync with what the user sees.
fn collect_cells(
    grid: &Grid<Cell>,
    cols: usize,
    rows: usize,
    display_offset: usize,
) -> Vec<ScreenCell> {
    let mut cells = Vec::with_capacity(cols * rows);
    let offset = i32::try_from(display_offset).unwrap_or(i32::MAX);
    for row in 0..rows {
        let line = Line(row as i32 - offset);
        for column in 0..cols {
            let cell = &grid[Point::new(line, Column(column))];
            cells.push(read_cell(cell));
        }
    }
    cells
}

/// Text of an inclusive column slice of one grid row. Cells use one column
/// each; wide-character padding and NUL placeholders are skipped, and trailing
/// blanks are removed so a copy does not carry the whole screen width.
fn read_columns(grid: &Grid<Cell>, line: i32, from: usize, to: usize) -> String {
    let mut text = String::new();
    for column in from..=to {
        let cell = &grid[Point::new(Line(line), Column(column))];
        if cell.flags.contains(CellBit::WIDE_CHAR_SPACER) {
            continue;
        }
        if cell.c != '\0' {
            text.push(cell.c);
        }
    }
    text.trim_end().to_owned()
}

/// Text of one grid row, with wide-character padding skipped and trailing
/// blanks removed. Joining rows with the backend's wrap flag reconstructs the
/// logical line the user typed.
fn read_line_text(grid: &Grid<Cell>, line: i32, cols: usize) -> String {
    let mut text = String::new();
    for column in 0..cols {
        let cell = &grid[Point::new(Line(line), Column(column))];
        if cell
            .flags
            .intersects(CellBit::WIDE_CHAR_SPACER | CellBit::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        text.push(if cell.c == '\0' { ' ' } else { cell.c });
        if let Some(combining) = cell.zerowidth() {
            for mark in combining {
                text.push(*mark);
            }
        }
    }
    text.trim_end().to_owned()
}

fn read_cell(cell: &Cell) -> ScreenCell {
    let bits = cell.flags;
    let wide = bits.contains(CellBit::WIDE_CHAR);
    let wide_spacer =
        bits.intersects(CellBit::WIDE_CHAR_SPACER | CellBit::LEADING_WIDE_CHAR_SPACER);

    let mut text = cell.c.to_string();
    if text.is_empty() || text == "\t" || text.as_bytes() == [0] {
        text = " ".to_owned();
    }
    if let Some(combining) = cell.zerowidth() {
        for mark in combining {
            text.push(*mark);
        }
    }
    if wide_spacer {
        text = " ".to_owned();
    }

    ScreenCell {
        text,
        fg: paint(cell.fg),
        bg: paint(cell.bg),
        flags: CellFlags {
            bold: bits.contains(CellBit::BOLD),
            dim: bits.contains(CellBit::DIM),
            italic: bits.contains(CellBit::ITALIC),
            underline: bits.intersects(CellBit::ALL_UNDERLINES),
            double_underline: bits.contains(CellBit::DOUBLE_UNDERLINE),
            reverse: bits.contains(CellBit::INVERSE),
            blink: false,
            strike: bits.contains(CellBit::STRIKEOUT),
            wide,
            wide_spacer,
        },
        width: if wide {
            2
        } else if wide_spacer {
            0
        } else {
            1
        },
    }
}

fn read_cursor(
    grid: &Grid<Cell>,
    mode: &TermMode,
    style: VteCursorStyle,
    cols: usize,
    rows: usize,
    display_offset: usize,
) -> Cursor {
    let point = grid.cursor.point;
    let row = usize::try_from(point.line.0)
        .unwrap_or(0)
        .min(rows.saturating_sub(1));
    let col = point.column.0.min(cols.saturating_sub(1));

    Cursor {
        row: row as u16,
        col: col as u16,
        // A caret on a history view would point at live text that is no longer
        // on screen. Terminals hide it while the viewport is scrolled.
        visible: mode.contains(TermMode::SHOW_CURSOR) && display_offset == 0,
        style: CursorStyle {
            shape: map_cursor_shape(style.shape),
            blinking: style.blinking,
        },
    }
}

fn read_modes(mode: &TermMode) -> Modes {
    Modes {
        app_cursor: mode.contains(TermMode::APP_CURSOR),
        bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
        focus: mode.contains(TermMode::FOCUS_IN_OUT),
        alt_screen: mode.contains(TermMode::ALT_SCREEN),
        mouse_click: mode.contains(TermMode::MOUSE_REPORT_CLICK),
        mouse_drag: mode.contains(TermMode::MOUSE_DRAG),
        mouse_motion: mode.contains(TermMode::MOUSE_MOTION),
        sgr_mouse: mode.contains(TermMode::SGR_MOUSE),
    }
}

fn map_cursor_shape(shape: VteCursorShape) -> CursorShape {
    match shape {
        VteCursorShape::Block => CursorShape::Block,
        VteCursorShape::Underline => CursorShape::Underline,
        VteCursorShape::Beam => CursorShape::Bar,
        VteCursorShape::HollowBlock => CursorShape::HollowBlock,
        VteCursorShape::Hidden => CursorShape::Hidden,
    }
}

/// Converts a backend color into a plain Harpe value.
fn paint(color: VteColor) -> Paint {
    match color {
        VteColor::Spec(Rgb { r, g, b }) => Paint::Rgb(r, g, b),
        VteColor::Indexed(index) => Paint::Indexed(index),
        VteColor::Named(name) => match name {
            NamedColor::Foreground
            | NamedColor::BrightForeground
            | NamedColor::DimForeground
            | NamedColor::Background
            | NamedColor::Cursor => Paint::Reset,
            NamedColor::Black | NamedColor::DimBlack => Paint::Indexed(0),
            NamedColor::Red | NamedColor::DimRed => Paint::Indexed(1),
            NamedColor::Green | NamedColor::DimGreen => Paint::Indexed(2),
            NamedColor::Yellow | NamedColor::DimYellow => Paint::Indexed(3),
            NamedColor::Blue | NamedColor::DimBlue => Paint::Indexed(4),
            NamedColor::Magenta | NamedColor::DimMagenta => Paint::Indexed(5),
            NamedColor::Cyan | NamedColor::DimCyan => Paint::Indexed(6),
            NamedColor::White | NamedColor::DimWhite => Paint::Indexed(7),
            NamedColor::BrightBlack => Paint::Indexed(8),
            NamedColor::BrightRed => Paint::Indexed(9),
            NamedColor::BrightGreen => Paint::Indexed(10),
            NamedColor::BrightYellow => Paint::Indexed(11),
            NamedColor::BrightBlue => Paint::Indexed(12),
            NamedColor::BrightMagenta => Paint::Indexed(13),
            NamedColor::BrightCyan => Paint::Indexed(14),
            NamedColor::BrightWhite => Paint::Indexed(15),
        },
    }
}

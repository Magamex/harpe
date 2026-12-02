//! Snapshot-to-ratatui rendering with a dedicated crossterm 0.28 backend.
//!
//! Shared by `harpe-tui` and the daemon-side `attach_view`.

use std::io::{self, BufWriter, Write};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::queue;
use crossterm::style::{
    Attribute, Color as Cc, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor,
};
use crossterm::terminal::{Clear, ClearType as CcClear};
use harpe_emulator::{Paint, ScreenSnapshot};
use ratatui::backend::{Backend, ClearType, WindowSize};

use crate::help::render_help_panel;
use crate::search::{render_search_bar, HighlightRows};
use ratatui::buffer::Cell;
use ratatui::layout::{Position, Rect, Size};
use ratatui::style::{Color as Rc, Modifier};
use ratatui::{Frame, Terminal};
use serde::Serialize;

/// One overlay drawn over the snapshot in the same frame. Keeping the kind in
/// the render cache lets the bar replace the help without a stale frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay<'a> {
    Help {
        title: &'a str,
        lines: &'a [String],
    },
    Bar(&'a str),
    Copy {
        status: &'a str,
        rows: &'a [(u16, u16, u16)],
    },
    Search {
        text: &'a str,
        marks: &'a HighlightRows,
    },
}

impl Overlay<'_> {
    fn kind(&self) -> u8 {
        match self {
            Overlay::Help { .. } => 1,
            Overlay::Bar(_) => 2,
            Overlay::Copy { .. } => 3,
            Overlay::Search { .. } => 4,
        }
    }
}

/// Minimal ratatui backend that talks only to crossterm 0.28.
///
/// Ratatui 0.30 ships its own crossterm backend, but that backend tracks a
/// different crossterm version. Harpe reads events with 0.28, so drawing with
/// an explicitly versioned backend avoids mixing two protocol implementations.
pub struct CrosstermBackend<W: Write> {
    writer: BufWriter<W>,
    cursor: Position,
}

/// Legacy name used by `harpe-tui`.
pub use self::CrosstermBackend as Crossterm28Backend;

impl<W: Write> CrosstermBackend<W> {
    pub fn new(writer: W) -> Self {
        Self {
            writer: BufWriter::new(writer),
            cursor: Position::default(),
        }
    }
}

impl<W: Write> Backend for CrosstermBackend<W> {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        for (x, y, cell) in content {
            queue!(
                self.writer,
                MoveTo(x, y),
                ResetColor,
                SetAttribute(Attribute::Reset)
            )?;
            queue!(
                self.writer,
                SetForegroundColor(to_crossterm(cell.fg)),
                SetBackgroundColor(to_crossterm(cell.bg))
            )?;
            let mut attributes = Vec::new();
            if cell.modifier.contains(Modifier::BOLD) {
                attributes.push(Attribute::Bold);
            }
            if cell.modifier.contains(Modifier::DIM) {
                attributes.push(Attribute::Dim);
            }
            if cell.modifier.contains(Modifier::ITALIC) {
                attributes.push(Attribute::Italic);
            }
            if cell.modifier.contains(Modifier::UNDERLINED) {
                attributes.push(Attribute::Underlined);
            }
            if cell.modifier.contains(Modifier::SLOW_BLINK) {
                attributes.push(Attribute::SlowBlink);
            }
            if cell.modifier.contains(Modifier::RAPID_BLINK) {
                attributes.push(Attribute::RapidBlink);
            }
            if cell.modifier.contains(Modifier::REVERSED) {
                attributes.push(Attribute::Reverse);
            }
            if cell.modifier.contains(Modifier::CROSSED_OUT) {
                attributes.push(Attribute::CrossedOut);
            }
            for attribute in attributes {
                queue!(self.writer, SetAttribute(attribute))?;
            }
            queue!(self.writer, Print(cell.symbol().to_owned()))?;
            self.cursor = Position { x, y };
        }
        Ok(())
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        queue!(self.writer, Hide)
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        queue!(self.writer, Show)
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        Ok(self.cursor)
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        self.cursor = position.into();
        queue!(self.writer, MoveTo(self.cursor.x, self.cursor.y))
    }

    fn clear(&mut self) -> io::Result<()> {
        queue!(self.writer, Clear(CcClear::All))
    }

    fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
        let region = match clear_type {
            ClearType::All => CcClear::All,
            ClearType::AfterCursor => CcClear::FromCursorDown,
            ClearType::BeforeCursor => CcClear::FromCursorUp,
            ClearType::CurrentLine => CcClear::CurrentLine,
            ClearType::UntilNewLine => CcClear::UntilNewLine,
        };
        queue!(self.writer, Clear(region))
    }

    fn size(&self) -> io::Result<Size> {
        let (width, height) = crossterm::terminal::size()?;
        Ok(Size { width, height })
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        let (width, height) = crossterm::terminal::size()?;
        Ok(WindowSize {
            columns_rows: Size { width, height },
            pixels: Size::default(),
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}

fn to_crossterm(color: Rc) -> Cc {
    let index = match color {
        Rc::Reset => return Cc::Reset,
        Rc::Black => 0,
        Rc::Red => 1,
        Rc::Green => 2,
        Rc::Yellow => 3,
        Rc::Blue => 4,
        Rc::Magenta => 5,
        Rc::Cyan => 6,
        Rc::Gray => 7,
        Rc::DarkGray => 8,
        Rc::LightRed => 9,
        Rc::LightGreen => 10,
        Rc::LightYellow => 11,
        Rc::LightBlue => 12,
        Rc::LightMagenta => 13,
        Rc::LightCyan => 14,
        Rc::White => 15,
        Rc::Indexed(index) => return Cc::AnsiValue(index),
        Rc::Rgb(red, green, blue) => {
            return Cc::Rgb {
                r: red,
                g: green,
                b: blue,
            }
        }
    };
    Cc::AnsiValue(index)
}

/// Converts an emulator color into a ratatui color.
pub fn paint_to_ratatui(paint: Paint) -> Rc {
    match paint {
        Paint::Reset => Rc::Reset,
        Paint::Indexed(index) => Rc::Indexed(index),
        Paint::Rgb(red, green, blue) => Rc::Rgb(red, green, blue),
    }
}

/// Copies a snapshot into a rectangle of the current frame, cell by cell.
///
/// The snapshot is clipped to `area`, so a pane can be smaller than the PTY
/// that produced it. Cells outside `area` are left untouched.
pub fn paint_frame_area(frame: &mut Frame, area: Rect, snapshot: &ScreenSnapshot) {
    let buffer = frame.buffer_mut();
    let rows = snapshot.rows.min(area.height);
    let cols = snapshot.cols.min(area.width);

    for row in 0..rows {
        for col in 0..cols {
            let Some(source) = snapshot
                .cells
                .get(row as usize * snapshot.cols as usize + col as usize)
            else {
                break;
            };
            let mut cell = Cell::default();
            cell.set_symbol(&source.text);
            cell.fg = paint_to_ratatui(source.fg);
            cell.bg = paint_to_ratatui(source.bg);

            let flags = source.flags;
            let mut modifier = Modifier::empty();
            if flags.bold {
                modifier |= Modifier::BOLD;
            }
            if flags.dim {
                modifier |= Modifier::DIM;
            }
            if flags.italic {
                modifier |= Modifier::ITALIC;
            }
            if flags.underline || flags.double_underline {
                modifier |= Modifier::UNDERLINED;
            }
            if flags.blink {
                modifier |= Modifier::SLOW_BLINK;
            }
            if flags.reverse {
                modifier |= Modifier::REVERSED;
            }
            if flags.strike {
                modifier |= Modifier::CROSSED_OUT;
            }
            cell.modifier = modifier;
            buffer[(area.x + col, area.y + row)] = cell;
        }
    }

    if snapshot.cursor.visible && area.width > 0 && area.height > 0 {
        frame.set_cursor_position(Position {
            x: area.x + snapshot.cursor.col.min(area.width.saturating_sub(1)),
            y: area.y + snapshot.cursor.row.min(area.height.saturating_sub(1)),
        });
    }
}

/// Copies a snapshot into the whole frame, cell by cell.
pub fn paint_frame(frame: &mut Frame, snapshot: &ScreenSnapshot) {
    let area = frame.area();
    paint_frame_area(frame, area, snapshot);
}

/// Paints a pane-sized viewport of a snapshot.
///
/// `offset` is the snapshot cell shown at the viewport's top-left corner and
/// `live` is the size of the child PTY. Old scrollback can be wider than the
/// PTY after a resize; limiting the view to `live` keeps stale columns hidden.
/// The whole `area` is cleared first, so a scroll or a resize cannot leave
/// previous cells behind.
pub fn paint_frame_area_viewport(
    frame: &mut Frame,
    area: Rect,
    snapshot: &ScreenSnapshot,
    offset: (u16, u16),
    live: (u16, u16),
) {
    let buffer = frame.buffer_mut();
    for y in 0..area.height {
        for x in 0..area.width {
            buffer[(area.x + x, area.y + y)] = Cell::default();
        }
    }

    let cols = area
        .width
        .min(live.0)
        .min(snapshot.cols.saturating_sub(offset.0));
    let rows = area
        .height
        .min(live.1)
        .min(snapshot.rows.saturating_sub(offset.1));

    for row in 0..rows {
        for col in 0..cols {
            let index =
                (offset.1 + row) as usize * snapshot.cols as usize + (offset.0 + col) as usize;
            let Some(source) = snapshot.cells.get(index) else {
                break;
            };
            let mut cell = Cell::default();
            cell.set_symbol(&source.text);
            cell.fg = paint_to_ratatui(source.fg);
            cell.bg = paint_to_ratatui(source.bg);

            let flags = source.flags;
            let mut modifier = Modifier::empty();
            if flags.bold {
                modifier |= Modifier::BOLD;
            }
            if flags.dim {
                modifier |= Modifier::DIM;
            }
            if flags.italic {
                modifier |= Modifier::ITALIC;
            }
            if flags.underline || flags.double_underline {
                modifier |= Modifier::UNDERLINED;
            }
            if flags.blink {
                modifier |= Modifier::SLOW_BLINK;
            }
            if flags.reverse {
                modifier |= Modifier::REVERSED;
            }
            if flags.strike {
                modifier |= Modifier::CROSSED_OUT;
            }
            cell.modifier = modifier;
            buffer[(area.x + col, area.y + row)] = cell;
        }
    }
}

/// Cursor coordinates relative to a viewport. `None` means the cursor is not
/// visible or the offset has not caught up with it yet; callers must not clamp
/// it to the edge, because that would draw a cursor over unrelated text.
pub fn viewport_cursor(snapshot: &ScreenSnapshot, offset: (u16, u16)) -> Option<Position> {
    if !snapshot.cursor.visible {
        return None;
    }
    Some(Position {
        x: snapshot.cursor.col.checked_sub(offset.0)?,
        y: snapshot.cursor.row.checked_sub(offset.1)?,
    })
}

/// Counters collected by [`Renderer`].
#[derive(Debug, Default, Clone, Serialize)]
pub struct RenderStats {
    pub frames_drawn: u64,
    pub frames_skipped_unchanged: u64,
    /// Snapshots older than the last drawn version, always discarded.
    pub frames_skipped_stale: u64,
    pub frames_skipped_fps: u64,
    pub frame_ms_total: f64,
    pub frame_ms_max: f64,
}

/// Wraps a ratatui `Terminal` with an FPS cap and a snapshot-version cache.
pub struct Renderer<B: Backend> {
    terminal: Terminal<B>,
    last_version: Option<u64>,
    last_overlay: u8,
    last_bar: String,
    last_copy: String,
    last_search: String,
    last_draw: Option<Instant>,
    min_interval: Duration,
}

/// Buffer access for backends used in comparisons and tests.
pub trait BackendBuffer {
    fn buffer_ref(&self) -> &ratatui::buffer::Buffer;
}

impl BackendBuffer for ratatui::backend::TestBackend {
    fn buffer_ref(&self) -> &ratatui::buffer::Buffer {
        self.buffer()
    }
}

impl<B: Backend + BackendBuffer> Renderer<B> {
    pub fn buffer(&self) -> &ratatui::buffer::Buffer {
        self.terminal.backend().buffer_ref()
    }
}

impl<B: Backend> Renderer<B>
where
    B::Error: Send + Sync + 'static,
{
    pub fn new(backend: B, fps: u16) -> Result<Self> {
        let mut terminal = Terminal::new(backend)?;
        terminal.hide_cursor()?;
        Ok(Self {
            terminal,
            last_version: None,
            last_overlay: 0,
            last_bar: String::new(),
            last_copy: String::new(),
            last_search: String::new(),
            last_draw: None,
            min_interval: Duration::from_micros(1_000_000 / fps.max(1) as u64),
        })
    }

    /// Draws only when the snapshot version changed and the FPS cap allows it.
    pub fn draw_if_changed(
        &mut self,
        snapshot: &ScreenSnapshot,
        stats: &mut RenderStats,
    ) -> Result<bool> {
        self.draw_inner(snapshot, stats, true, None, false)
    }

    /// Same cache, with the fixed help panel drawn over the snapshot. Opening
    /// or closing the overlay forces one redraw even if the PTY is idle, so the
    /// panel never lingers after the last key.
    pub fn draw_if_changed_with_help(
        &mut self,
        snapshot: &ScreenSnapshot,
        stats: &mut RenderStats,
        help: Option<(&str, &[String])>,
    ) -> Result<bool> {
        self.last_bar.clear();
        self.last_copy.clear();
        self.last_search.clear();
        self.draw_inner(
            snapshot,
            stats,
            true,
            help.map(|(title, lines)| Overlay::Help { title, lines }),
            false,
        )
    }

    /// Same cache, with the search bar drawn over the snapshot. Switching
    /// between the bar and the help panel also forces one redraw.
    pub fn draw_if_changed_with_bar(
        &mut self,
        snapshot: &ScreenSnapshot,
        stats: &mut RenderStats,
        bar: Option<&str>,
    ) -> Result<bool> {
        // Typing changes the bar while the PTY snapshot stays on the same
        // version, so the text itself must invalidate the draw cache. With no
        // bar, the cache stays intact so idle frames remain skipped.
        let force = bar.is_some_and(|text| text != self.last_bar.as_str());
        if let Some(text) = bar {
            if force {
                self.last_bar = text.to_owned();
            }
        } else {
            self.last_bar.clear();
        }
        self.last_copy.clear();
        self.last_search.clear();
        self.draw_inner(snapshot, stats, true, bar.map(Overlay::Bar), force)
    }

    /// Same cache, with the search bar and the frozen match cells painted over
    /// the snapshot. Other matches are underlined and the selected one is
    /// reversed. A changed query, selection or clip forces one redraw while the
    /// PTY is idle; closing the search leaves the idle cache untouched.
    pub fn draw_if_changed_with_search(
        &mut self,
        snapshot: &ScreenSnapshot,
        stats: &mut RenderStats,
        bar: Option<&str>,
        marks: &HighlightRows,
    ) -> Result<bool> {
        self.last_bar.clear();
        self.last_copy.clear();
        let signature = format!(
            "{}|{:?}|{:?}",
            bar.unwrap_or(""),
            marks.matches,
            marks.current
        );
        let force = bar.is_some_and(|_| signature != self.last_search);
        if force {
            self.last_search = signature;
        } else if bar.is_none() {
            self.last_search.clear();
        }
        self.draw_inner(
            snapshot,
            stats,
            true,
            bar.map(|text| Overlay::Search { text, marks }),
            force,
        )
    }

    /// Same cache, with a copy-mode status line and a reversed selection drawn
    /// over the snapshot. Moving the head changes the signature even when the
    /// PTY is idle; closing the mode leaves the idle cache untouched.
    pub fn draw_if_changed_with_copy(
        &mut self,
        snapshot: &ScreenSnapshot,
        stats: &mut RenderStats,
        status: Option<&str>,
        rows: &[(u16, u16, u16)],
    ) -> Result<bool> {
        self.last_bar.clear();
        self.last_search.clear();
        let signature = format!("{}|{rows:?}", status.unwrap_or(""));
        let force = status.is_some_and(|_| signature != self.last_copy);
        if force {
            self.last_copy = signature;
        } else if status.is_none() {
            self.last_copy.clear();
        }
        self.draw_inner(
            snapshot,
            stats,
            true,
            status.map(|text| Overlay::Copy { status: text, rows }),
            force,
        )
    }

    /// Final draw: respects the version cache but ignores the FPS cap.
    pub fn draw_now(&mut self, snapshot: &ScreenSnapshot, stats: &mut RenderStats) -> Result<bool> {
        self.draw_inner(snapshot, stats, false, None, false)
    }

    pub fn terminal_mut(&mut self) -> &mut Terminal<B> {
        &mut self.terminal
    }

    fn draw_inner(
        &mut self,
        snapshot: &ScreenSnapshot,
        stats: &mut RenderStats,
        respect_fps: bool,
        overlay: Option<Overlay<'_>>,
        force: bool,
    ) -> Result<bool> {
        let kind = overlay.as_ref().map_or(0, Overlay::kind);
        let overlay_changed = kind != self.last_overlay || force;
        if let Some(last) = self.last_version {
            if snapshot.version < last {
                stats.frames_skipped_stale += 1;
                return Ok(false);
            }
        }
        if self.last_version == Some(snapshot.version) && !overlay_changed {
            stats.frames_skipped_unchanged += 1;
            return Ok(false);
        }

        let now = Instant::now();
        if respect_fps && !overlay_changed {
            if let Some(previous) = self.last_draw {
                if now.duration_since(previous) < self.min_interval {
                    stats.frames_skipped_fps += 1;
                    return Ok(false);
                }
            }
        }

        let started = Instant::now();
        self.terminal.draw(|frame| {
            paint_frame(frame, snapshot);
            match overlay {
                Some(Overlay::Help { title, lines }) => {
                    render_help_panel(frame, frame.area(), title, lines);
                }
                Some(Overlay::Bar(text)) => render_search_bar(frame, frame.area(), text),
                Some(Overlay::Copy { status, rows }) => {
                    let buffer = frame.buffer_mut();
                    for &(row, first, last) in rows {
                        for col in first..=last {
                            buffer[(col, row)].modifier |= Modifier::REVERSED;
                        }
                    }
                    render_search_bar(frame, frame.area(), status);
                }
                Some(Overlay::Search { text, marks }) => {
                    let buffer = frame.buffer_mut();
                    for &(row, first, last) in &marks.matches {
                        for col in first..=last {
                            buffer[(col, row)].modifier |= Modifier::UNDERLINED;
                        }
                    }
                    for &(row, first, last) in &marks.current {
                        for col in first..=last {
                            buffer[(col, row)].modifier |= Modifier::REVERSED;
                        }
                    }
                    render_search_bar(frame, frame.area(), text);
                }
                None => {}
            }
        })?;
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;

        stats.frames_drawn += 1;
        stats.frame_ms_total += elapsed_ms;
        if elapsed_ms > stats.frame_ms_max {
            stats.frame_ms_max = elapsed_ms;
        }
        self.last_version = Some(snapshot.version);
        self.last_overlay = kind;
        self.last_draw = Some(now);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use harpe_emulator::Emulator;
    use ratatui::backend::TestBackend;

    #[test]
    fn renderer_no_redibuja_sin_cambios() {
        let mut emulator = Emulator::new(10, 3, 10);
        emulator.process(b"x").unwrap();
        let snapshot = emulator.snapshot();

        let mut renderer = Renderer::new(TestBackend::new(10, 3), 10_000).unwrap();
        let mut stats = RenderStats::default();
        assert!(renderer.draw_if_changed(&snapshot, &mut stats).unwrap());
        assert!(!renderer.draw_if_changed(&snapshot, &mut stats).unwrap());
        assert_eq!(stats.frames_drawn, 1);
        assert_eq!(stats.frames_skipped_unchanged, 1);
    }

    #[test]
    fn draw_now_ignorea_el_tope_de_fps() {
        let mut emulator = Emulator::new(10, 3, 10);
        emulator.process(b"A").unwrap();
        let first = emulator.snapshot();

        let mut renderer = Renderer::new(TestBackend::new(10, 3), 1).unwrap();
        let mut stats = RenderStats::default();
        assert!(renderer.draw_if_changed(&first, &mut stats).unwrap());

        emulator.process(b"\x1b[HB").unwrap();
        let last = emulator.snapshot();
        assert!(!renderer.draw_if_changed(&last, &mut stats).unwrap());
        assert!(stats.frames_skipped_fps >= 1);
        assert!(renderer.draw_now(&last, &mut stats).unwrap());
        assert_eq!(renderer.buffer()[(0, 0)].symbol(), "B");
    }

    #[test]
    fn paint_frame_maps_cells_and_colors() {
        let mut emulator = Emulator::new(10, 3, 10);
        emulator.process(b"\x1b[1;31mR\x1b[0m").unwrap();
        let snapshot = emulator.snapshot();

        let mut renderer = Renderer::new(TestBackend::new(10, 3), 60).unwrap();
        let mut stats = RenderStats::default();
        renderer.draw_now(&snapshot, &mut stats).unwrap();

        let cell = &renderer.buffer()[(0, 0)];
        assert_eq!(cell.symbol(), "R");
        assert_eq!(cell.fg, Rc::Indexed(1));
        assert!(cell.modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn paint_frame_area_offsets_and_clips_a_snapshot() {
        let mut emulator = Emulator::new(4, 2, 10);
        emulator.process(b"ABCD").unwrap();
        let snapshot = emulator.snapshot();

        let mut renderer = Renderer::new(TestBackend::new(10, 5), 60).unwrap();
        let mut stats = RenderStats::default();
        renderer
            .terminal_mut()
            .draw(|frame| paint_frame_area(frame, Rect::new(2, 1, 4, 2), &snapshot))
            .unwrap();
        let _ = &mut stats;

        assert_eq!(renderer.buffer()[(2, 1)].symbol(), "A");
        assert_eq!(renderer.buffer()[(5, 1)].symbol(), "D");
        assert_eq!(renderer.buffer()[(0, 0)].symbol(), " ");
    }

    #[test]
    fn paint_frame_area_clips_when_snapshot_is_larger_than_panel() {
        let mut emulator = Emulator::new(10, 4, 10);
        emulator.process(b"0123456789").unwrap();
        let snapshot = emulator.snapshot();

        let mut renderer = Renderer::new(TestBackend::new(10, 4), 60).unwrap();
        renderer
            .terminal_mut()
            .draw(|frame| paint_frame_area(frame, Rect::new(0, 0, 4, 2), &snapshot))
            .unwrap();

        assert_eq!(renderer.buffer()[(3, 0)].symbol(), "3");
        assert_eq!(renderer.buffer()[(4, 0)].symbol(), " ");
    }

    #[test]
    fn viewport_muestra_la_zona_solicitada_y_limpia_el_resto() {
        let mut emulator = Emulator::new(10, 3, 10);
        emulator.process(b"0123456789").unwrap();
        let snapshot = emulator.snapshot();

        let mut renderer = Renderer::new(TestBackend::new(6, 2), 60).unwrap();
        renderer
            .terminal_mut()
            .draw(|frame| {
                paint_frame_area_viewport(frame, Rect::new(0, 0, 4, 2), &snapshot, (5, 0), (10, 3))
            })
            .unwrap();

        assert_eq!(renderer.buffer()[(0, 0)].symbol(), "5");
        assert_eq!(renderer.buffer()[(3, 0)].symbol(), "8");
        assert_eq!(renderer.buffer()[(4, 0)].symbol(), " ");
    }

    #[test]
    fn viewport_no_muestra_columnas_viejas_fuera_del_pty_vivo() {
        let mut emulator = Emulator::new(80, 3, 10);
        emulator.process(b"ABCD").unwrap();
        let snapshot = emulator.snapshot();

        let mut renderer = Renderer::new(TestBackend::new(4, 2), 60).unwrap();
        renderer
            .terminal_mut()
            .draw(|frame| {
                paint_frame_area_viewport(frame, Rect::new(0, 0, 4, 2), &snapshot, (0, 0), (4, 3))
            })
            .unwrap();

        // Only the live 4-column PTY is drawn; the rest of the wide grid is
        // stale scrollback from before the resize.
        assert_eq!(renderer.buffer()[(0, 0)].symbol(), "A");
        assert_eq!(renderer.buffer()[(3, 0)].symbol(), "D");
    }

    #[test]
    fn viewport_cursor_es_relativo_al_desplazamiento() {
        let mut emulator = Emulator::new(10, 3, 10);
        emulator.process(b"ABCDEFGH").unwrap();
        let snapshot = emulator.snapshot();
        assert_eq!(snapshot.cursor.col, 8);

        assert_eq!(
            viewport_cursor(&snapshot, (0, 0)),
            Some(Position { x: 8, y: 0 })
        );
        assert_eq!(
            viewport_cursor(&snapshot, (4, 0)),
            Some(Position { x: 4, y: 0 })
        );
        assert_eq!(viewport_cursor(&snapshot, (9, 0)), None);
    }

    #[test]
    fn el_overlay_de_ayuda_se_dibuja_y_se_quita_sin_cambiar_el_snapshot() {
        let mut emulator = Emulator::new(24, 8, 24);
        emulator.process(b"hola").unwrap();
        let snapshot = emulator.snapshot();
        let mut renderer = Renderer::new(TestBackend::new(24, 8), 10_000).unwrap();
        let mut stats = RenderStats::default();

        renderer.draw_if_changed(&snapshot, &mut stats).unwrap();
        let lines = vec![
            " Ayuda del visor".to_owned(),
            "Controles".to_owned(),
            " F1 cierra".to_owned(),
        ];
        assert!(renderer
            .draw_if_changed_with_help(&snapshot, &mut stats, Some((" Ayuda ", &lines)))
            .unwrap());
        let with_help = flat_buffer(renderer.buffer());
        assert!(with_help.contains("Ayuda del visor"));
        assert!(with_help.contains("hola"));

        emulator.process(b"\x1b[2Jmundo").unwrap();
        let newer = emulator.snapshot();
        assert!(renderer
            .draw_if_changed_with_help(&newer, &mut stats, Some((" Ayuda ", &lines)))
            .unwrap());
        let with_new_output = flat_buffer(renderer.buffer());
        assert!(with_new_output.contains("Ayuda del visor"));
        assert!(with_new_output.contains("mundo"));

        assert!(renderer
            .draw_if_changed_with_help(&newer, &mut stats, None)
            .unwrap());
        let without_help = flat_buffer(renderer.buffer());
        assert!(!without_help.contains("Ayuda del visor"));
        assert!(without_help.contains("mundo"));
        assert!(!renderer.draw_if_changed(&snapshot, &mut stats).unwrap());
        assert_eq!(
            stats.frames_skipped_stale, 1,
            "the older snapshot is discarded by version, not by chance"
        );
    }

    #[test]
    fn la_barra_de_busqueda_reemplaza_a_la_ayuda_sin_dejar_restos() {
        let mut emulator = Emulator::new(24, 8, 24);
        emulator.process(b"hola").unwrap();
        let snapshot = emulator.snapshot();
        let mut renderer = Renderer::new(TestBackend::new(24, 8), 10_000).unwrap();
        let mut stats = RenderStats::default();
        let lines = vec![" Ayuda del visor".to_owned()];

        renderer
            .draw_if_changed_with_help(&snapshot, &mut stats, Some((" Ayuda ", &lines)))
            .unwrap();
        assert!(flat_buffer(renderer.buffer()).contains("Ayuda del visor"));

        assert!(renderer
            .draw_if_changed_with_bar(&snapshot, &mut stats, Some("/zz  ?1/1"))
            .unwrap());
        let with_bar = flat_buffer(renderer.buffer());
        assert!(with_bar.contains("/zz  ?1/1"));
        assert!(!with_bar.contains("Ayuda del visor"));

        assert!(renderer
            .draw_if_changed_with_bar(&snapshot, &mut stats, Some("/zza  ?1/1"))
            .unwrap());
        assert!(flat_buffer(renderer.buffer()).contains("/zza  ?1/1"));

        assert!(renderer
            .draw_if_changed_with_bar(&snapshot, &mut stats, None)
            .unwrap());
        let without_overlays = flat_buffer(renderer.buffer());
        assert!(!without_overlays.contains("/zz  ?1/1"));
        assert!(without_overlays.contains("hola"));
    }

    #[test]
    fn la_barra_cerrada_no_rompe_la_cache_de_frames() {
        let mut emulator = Emulator::new(24, 8, 24);
        emulator.process(b"hola").unwrap();
        let snapshot = emulator.snapshot();
        let mut renderer = Renderer::new(TestBackend::new(24, 8), 10_000).unwrap();
        let mut stats = RenderStats::default();

        renderer
            .draw_if_changed_with_bar(&snapshot, &mut stats, Some("/a  ?1/1"))
            .unwrap();
        renderer
            .draw_if_changed_with_bar(&snapshot, &mut stats, None)
            .unwrap();
        let skipped = stats.frames_skipped_unchanged;

        assert!(!renderer
            .draw_if_changed_with_bar(&snapshot, &mut stats, None)
            .unwrap());
        assert!(!renderer
            .draw_if_changed_with_bar(&snapshot, &mut stats, None)
            .unwrap());
        assert_eq!(stats.frames_skipped_unchanged, skipped + 2);
    }

    #[test]
    fn older_snapshots_are_never_repainted() {
        let mut emulator = Emulator::new(10, 3, 10);
        emulator.process(b"N").unwrap();
        let n = emulator.snapshot();
        let mut n1 = n.clone();
        n1.version += 1;
        let mut n2 = n.clone();
        n2.version += 2;

        let mut renderer = Renderer::new(TestBackend::new(10, 3), 10_000).unwrap();
        let mut stats = RenderStats::default();

        assert!(draw_ignoring_fps(&mut renderer, &n, &mut stats));
        assert!(draw_ignoring_fps(&mut renderer, &n1, &mut stats));
        assert!(
            !draw_ignoring_fps(&mut renderer, &n, &mut stats),
            "an older version is never repainted"
        );
        assert_eq!(stats.frames_skipped_stale, 1);
        assert!(
            !draw_ignoring_fps(&mut renderer, &n1, &mut stats),
            "the same version and overlay stay cached"
        );
        assert_eq!(stats.frames_skipped_unchanged, 1);
        assert!(draw_ignoring_fps(&mut renderer, &n2, &mut stats));
        assert!(!draw_ignoring_fps(&mut renderer, &n1, &mut stats));
        assert_eq!(stats.frames_skipped_stale, 2);
        assert_eq!(stats.frames_drawn, 3);
    }

    #[test]
    fn draw_now_respects_the_same_monotonic_cache() {
        let mut emulator = Emulator::new(10, 3, 10);
        emulator.process(b"A").unwrap();
        let n = emulator.snapshot();
        let mut n1 = n.clone();
        n1.version += 1;
        let mut n2 = n.clone();
        n2.version += 2;

        // 1 fps: draw_now must still ignore the cap, but not the version guard.
        let mut renderer = Renderer::new(TestBackend::new(10, 3), 1).unwrap();
        let mut stats = RenderStats::default();
        assert!(renderer.draw_now(&n, &mut stats).unwrap());
        assert!(renderer.draw_now(&n1, &mut stats).unwrap());
        assert!(!renderer.draw_now(&n, &mut stats).unwrap());
        assert_eq!(stats.frames_skipped_stale, 1);
        assert!(renderer.draw_now(&n2, &mut stats).unwrap());
        assert_eq!(stats.frames_drawn, 3);
    }

    fn draw_ignoring_fps(
        renderer: &mut Renderer<TestBackend>,
        snapshot: &ScreenSnapshot,
        stats: &mut RenderStats,
    ) -> bool {
        // Isolate the version cache from the FPS cap: the test checks the
        // cache, not the wall clock.
        renderer.last_draw = None;
        renderer.draw_if_changed(snapshot, stats).unwrap()
    }

    fn flat_buffer(buffer: &ratatui::buffer::Buffer) -> String {
        let mut out = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                out.push_str(buffer[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }
}

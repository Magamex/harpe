//! Pipe client: control commands plus an attached interactive viewer.

use std::io::{self, BufWriter, Write};
use std::sync::Once;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use crossterm::cursor::{Hide, MoveTo, SetCursorStyle, Show};
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event as CtEvent, KeyCode, KeyEvent,
    KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crossterm::{execute, queue};
use crossterm::style::{
    Attribute, Color as Cc, Print, ResetColor, SetAttribute, SetBackgroundColor,
    SetForegroundColor,
};
use crossterm::terminal::{
    self, Clear, ClearType as CcClear, EnterAlternateScreen, LeaveAlternateScreen,
};
use harpe_emulator::{CursorShape, CursorStyle, Emulator, Modes, Paint, ScreenSnapshot};
use ratatui::backend::{Backend, ClearType, WindowSize};
use ratatui::buffer::Cell as RenderCell;
use ratatui::layout::{Position, Size};
use ratatui::style::{Color as Rc, Modifier};
use ratatui::{Frame, Terminal};
use serde_json::{json, Value};
use tokio::io::BufReader;

#[cfg(windows)]
use tokio::net::windows::named_pipe::ClientOptions;
#[cfg(unix)]
use tokio::net::UnixStream;

use crate::protocol;
use crate::session::SCROLLBACK_LIMIT;

#[cfg(windows)]
type PipeStream = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
type PipeStream = UnixStream;

/// One connection to the daemon. A single connection handles either request/
/// response messages or the event stream after `session.attach`.
pub struct Client {
    reader: BufReader<PipeStream>,
}

impl Client {
    pub async fn open(pipe: &str) -> Result<Self> {
        #[cfg(windows)]
        let stream = ClientOptions::new()
            .open(pipe)
            .with_context(|| format!("open pipe {pipe}"))?;
        #[cfg(unix)]
        let stream = UnixStream::connect(protocol::socket_path(pipe))
            .await
            .with_context(|| format!("connect to {pipe}"))?;
        Ok(Self {
            reader: BufReader::new(stream),
        })
    }

    /// Opens with short retries so callers can start the daemon first.
    pub async fn open_retry(pipe: &str, tries: u32) -> Result<Self> {
        if tries == 0 {
            bail!("connection attempts must be greater than zero");
        }
        for attempt in 1..=tries {
            match Self::open(pipe).await {
                Ok(client) => return Ok(client),
                Err(error) if attempt == tries => {
                    return Err(error).context(format!("cannot reach daemon at {pipe}"));
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
        unreachable!("the last attempt always returns")
    }

    pub async fn request(&mut self, request: Value) -> Result<Value> {
        protocol::send(self.reader.get_mut(), &request).await?;
        let mut buffer = String::new();
        protocol::receive(&mut self.reader, &mut buffer)
            .await?
            .context("pipe closed before a response arrived")
    }

    pub async fn send_event(&mut self, event: Value) -> Result<()> {
        protocol::send(self.reader.get_mut(), &event).await
    }

    pub async fn next_event(&mut self) -> Result<Option<Value>> {
        let mut buffer = String::new();
        protocol::receive(&mut self.reader, &mut buffer).await
    }
}

pub fn request(method: &str, params: Value) -> Value {
    json!({ "method": method, "params": params })
}

pub async fn list(pipe: &str) -> Result<()> {
    let mut client = Client::open_retry(pipe, 40).await?;
    let response = client.request(request("session.list", json!({}))).await?;
    println!("{}", serde_json::to_string_pretty(&response)?);
    Ok(())
}

pub async fn new(pipe: &str, command: &[String], cols: u16, rows: u16) -> Result<()> {
    let mut client = Client::open_retry(pipe, 40).await?;
    let response = client
        .request(request(
            "session.create",
            json!({ "command": command, "cols": cols, "rows": rows }),
        ))
        .await?;
    if let Some(error) = response.get("error") {
        bail!("session.create failed: {error}");
    }
    println!("{response}");
    Ok(())
}

pub async fn stats(pipe: &str, id: &str) -> Result<()> {
    let mut client = Client::open_retry(pipe, 40).await?;
    let response = client
        .request(request("session.stats", json!({ "id": id })))
        .await?;
    println!("{}", serde_json::to_string_pretty(&response)?);
    Ok(())
}

pub async fn shutdown(pipe: &str) -> Result<()> {
    let mut client = Client::open_retry(pipe, 40).await?;
    let response = client.request(json!({ "method": "shutdown" })).await?;
    println!("{response}");
    Ok(())
}

// ---------------------------------------------------------------------------
// Input translation: crossterm events to bytes for the child PTY.
// ---------------------------------------------------------------------------

/// Reserved detach chord. `Esc` is left to the child because agents use it.
pub const DETACH_HINT: &str = "Ctrl+Shift+Q";

pub fn is_exit_key(key: KeyEvent) -> bool {
    key.kind != KeyEventKind::Release
        && matches!(key.code, KeyCode::Char('q' | 'Q'))
        && key.modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT)
}

/// Windows reports key releases; forwarding them would duplicate the action.
pub fn is_ignored(key: KeyEvent) -> bool {
    key.kind == KeyEventKind::Release
        || matches!(
            key.code,
            KeyCode::Null
                | KeyCode::CapsLock
                | KeyCode::ScrollLock
                | KeyCode::NumLock
                | KeyCode::PrintScreen
                | KeyCode::Pause
                | KeyCode::Menu
        )
}

fn modifier_param(modifiers: KeyModifiers) -> u8 {
    let mut value = 1u8;
    if modifiers.contains(KeyModifiers::SHIFT) {
        value += 1;
    }
    if modifiers.contains(KeyModifiers::ALT) {
        value += 2;
    }
    if modifiers.contains(KeyModifiers::CONTROL) {
        value += 4;
    }
    if modifiers.contains(KeyModifiers::SUPER) {
        value += 8;
    }
    value
}

fn csi_sequence(final_byte: u8, modifiers: KeyModifiers, app_cursor: bool) -> Vec<u8> {
    let parameter = modifier_param(modifiers);
    if app_cursor && parameter == 1 {
        vec![0x1b, b'O', final_byte]
    } else if parameter == 1 {
        vec![0x1b, b'[', final_byte]
    } else {
        format!("\x1b[1;{parameter}{}", final_byte as char).into_bytes()
    }
}

fn tilde_sequence(number: u8, modifiers: KeyModifiers) -> Vec<u8> {
    let parameter = modifier_param(modifiers);
    if parameter == 1 {
        format!("\x1b[{number}~").into_bytes()
    } else {
        format!("\x1b[{number};{parameter}~").into_bytes()
    }
}

pub fn key_to_bytes(key: KeyEvent, modes: Modes) -> Vec<u8> {
    if is_ignored(key) || is_exit_key(key) {
        return Vec::new();
    }

    let modifiers = key.modifiers;
    let alt = modifiers.contains(KeyModifiers::ALT);
    let control = modifiers.contains(KeyModifiers::CONTROL);
    let mut prefixed_by_alt = false;
    let mut bytes = match key.code {
        KeyCode::Up => csi_sequence(b'A', modifiers, modes.app_cursor),
        KeyCode::Down => csi_sequence(b'B', modifiers, modes.app_cursor),
        KeyCode::Right => csi_sequence(b'C', modifiers, modes.app_cursor),
        KeyCode::Left => csi_sequence(b'D', modifiers, modes.app_cursor),
        KeyCode::Home => csi_sequence(b'H', modifiers, modes.app_cursor),
        KeyCode::End => csi_sequence(b'F', modifiers, modes.app_cursor),
        KeyCode::PageUp => tilde_sequence(5, modifiers),
        KeyCode::PageDown => tilde_sequence(6, modifiers),
        KeyCode::Insert => tilde_sequence(2, modifiers),
        KeyCode::Delete => tilde_sequence(3, modifiers),
        KeyCode::Tab | KeyCode::BackTab => {
            if modifiers.contains(KeyModifiers::SHIFT) || key.code == KeyCode::BackTab {
                b"\x1b[Z".to_vec()
            } else {
                b"\t".to_vec()
            }
        }
        KeyCode::Enter => {
            prefixed_by_alt = true;
            b"\r".to_vec()
        }
        KeyCode::Backspace => {
            prefixed_by_alt = true;
            if control {
                vec![0x08]
            } else {
                vec![0x7f]
            }
        }
        KeyCode::Esc => vec![0x1b],
        KeyCode::F(number) => {
            let parameter = modifier_param(modifiers);
            match number {
                1..=4 => {
                    let final_byte = b"PQRS"[(number - 1) as usize];
                    if parameter == 1 {
                        vec![0x1b, b'O', final_byte]
                    } else {
                        format!("\x1b[1;{parameter}{}", final_byte as char).into_bytes()
                    }
                }
                5..=12 => {
                    let number = [15u8, 17, 18, 19, 20, 21, 23, 24][(number - 5) as usize];
                    tilde_sequence(number, modifiers)
                }
                _ => Vec::new(),
            }
        }
        KeyCode::Char(character) => {
            prefixed_by_alt = true;
            if control && character.is_ascii() {
                vec![(character as u8) & 0x1f]
            } else {
                character.to_string().into_bytes()
            }
        }
        _ => Vec::new(),
    };

    if alt && prefixed_by_alt && !bytes.is_empty() && key.code != KeyCode::Esc {
        let mut prefixed = vec![0x1b];
        prefixed.append(&mut bytes);
        bytes = prefixed;
    }
    bytes
}

pub fn paste_to_bytes(text: &str, modes: Modes) -> Vec<u8> {
    if !modes.bracketed_paste {
        return text.as_bytes().to_vec();
    }
    let mut bytes = b"\x1b[200~".to_vec();
    bytes.extend_from_slice(text.as_bytes());
    bytes.extend_from_slice(b"\x1b[201~");
    bytes
}

pub fn focus_to_bytes(gained: bool, modes: Modes) -> Vec<u8> {
    if !modes.focus {
        return Vec::new();
    }
    if gained {
        b"\x1b[I".to_vec()
    } else {
        b"\x1b[O".to_vec()
    }
}

pub fn mouse_to_bytes(event: MouseEvent, modes: Modes) -> Vec<u8> {
    if !modes.mouse() {
        return Vec::new();
    }

    let mut code = match event.kind {
        MouseEventKind::Down(MouseButton::Left) => 0,
        MouseEventKind::Down(MouseButton::Middle) => 1,
        MouseEventKind::Down(MouseButton::Right) => 2,
        MouseEventKind::Up(_) => 3,
        MouseEventKind::Drag(MouseButton::Left) => 32,
        MouseEventKind::Drag(MouseButton::Middle) => 33,
        MouseEventKind::Drag(MouseButton::Right) => 34,
        MouseEventKind::Moved => 35,
        MouseEventKind::ScrollUp => 64,
        MouseEventKind::ScrollDown => 65,
        MouseEventKind::ScrollLeft => 66,
        MouseEventKind::ScrollRight => 67,
    };
    if event.modifiers.contains(KeyModifiers::SHIFT) {
        code += 4;
    }
    if event.modifiers.contains(KeyModifiers::ALT) {
        code += 8;
    }
    if event.modifiers.contains(KeyModifiers::CONTROL) {
        code += 16;
    }
    let column = event.column.saturating_add(1);
    let row = event.row.saturating_add(1);

    if modes.sgr_mouse {
        let terminator = if matches!(event.kind, MouseEventKind::Up(_)) {
            b'm'
        } else {
            b'M'
        };
        format!("\x1b[<{code};{column};{row}{}", terminator as char).into_bytes()
    } else {
        let encode = |value: u16| value.min(223).saturating_add(32) as u8;
        vec![0x1b, b'M', encode(code as u16), encode(column), encode(row)]
    }
}

// ---------------------------------------------------------------------------
// Rendering: snapshot cells into a ratatui frame through crossterm 0.28.
// ---------------------------------------------------------------------------

struct CrosstermBackend<W: Write> {
    writer: BufWriter<W>,
    cursor: Position,
}

impl<W: Write> CrosstermBackend<W> {
    fn new(writer: W) -> Self {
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
        I: Iterator<Item = (u16, u16, &'a RenderCell)>,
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
    match color {
        Rc::Reset => Cc::Reset,
        Rc::Black => Cc::AnsiValue(0),
        Rc::Red => Cc::AnsiValue(1),
        Rc::Green => Cc::AnsiValue(2),
        Rc::Yellow => Cc::AnsiValue(3),
        Rc::Blue => Cc::AnsiValue(4),
        Rc::Magenta => Cc::AnsiValue(5),
        Rc::Cyan => Cc::AnsiValue(6),
        Rc::Gray => Cc::AnsiValue(7),
        Rc::DarkGray => Cc::AnsiValue(8),
        Rc::LightRed => Cc::AnsiValue(9),
        Rc::LightGreen => Cc::AnsiValue(10),
        Rc::LightYellow => Cc::AnsiValue(11),
        Rc::LightBlue => Cc::AnsiValue(12),
        Rc::LightMagenta => Cc::AnsiValue(13),
        Rc::LightCyan => Cc::AnsiValue(14),
        Rc::White => Cc::AnsiValue(15),
        Rc::Indexed(index) => Cc::AnsiValue(index),
        Rc::Rgb(red, green, blue) => Cc::Rgb {
            r: red,
            g: green,
            b: blue,
        },
    }
}

fn paint_to_ratatui(paint: Paint) -> Rc {
    match paint {
        Paint::Reset => Rc::Reset,
        Paint::Indexed(index) => Rc::Indexed(index),
        Paint::Rgb(red, green, blue) => Rc::Rgb(red, green, blue),
    }
}

fn paint_frame(frame: &mut Frame, snapshot: &ScreenSnapshot) {
    let buffer = frame.buffer_mut();
    let area = buffer.area;
    for row in 0..snapshot.rows.min(area.height) {
        for col in 0..snapshot.cols.min(area.width) {
            let Some(source) = snapshot
                .cells
                .get(row as usize * snapshot.cols as usize + col as usize)
            else {
                break;
            };
            let mut cell = RenderCell::default();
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
            buffer[(col, row)] = cell;
        }
    }
    if snapshot.cursor.visible && area.width > 0 && area.height > 0 {
        frame.set_cursor_position(Position {
            x: snapshot.cursor.col.min(area.width - 1),
            y: snapshot.cursor.row.min(area.height - 1),
        });
    }
}

struct Renderer<B: Backend> {
    terminal: Terminal<B>,
    last_version: Option<u64>,
    last_draw: Option<Instant>,
    min_interval: Duration,
}

impl<B: Backend> Renderer<B>
where
    B::Error: Send + Sync + 'static,
{
    fn new(backend: B, fps: u16) -> Result<Self> {
        let mut terminal = Terminal::new(backend)?;
        terminal.hide_cursor()?;
        Ok(Self {
            terminal,
            last_version: None,
            last_draw: None,
            min_interval: Duration::from_micros(1_000_000 / fps.max(1) as u64),
        })
    }

    fn draw_if_changed(&mut self, snapshot: &ScreenSnapshot) -> Result<()> {
        if self.last_version == Some(snapshot.version) {
            return Ok(());
        }
        if let Some(previous) = self.last_draw {
            if previous.elapsed() < self.min_interval {
                return Ok(());
            }
        }
        self.terminal.draw(|frame| paint_frame(frame, snapshot))?;
        self.last_version = Some(snapshot.version);
        self.last_draw = Some(Instant::now());
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Attached viewer.
// ---------------------------------------------------------------------------

fn restore_terminal() {
    let mut stdout = io::stdout();
    let _ = terminal::disable_raw_mode();
    let _ = execute!(
        stdout,
        DisableMouseCapture,
        LeaveAlternateScreen,
        SetCursorStyle::DefaultUserShape,
        Show
    );
    let _ = stdout.flush();
}

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

fn install_panic_restore() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            previous(info);
        }));
    });
}

fn cursor_command(style: CursorStyle) -> SetCursorStyle {
    match (style.shape, style.blinking) {
        (CursorShape::Block, true) => SetCursorStyle::BlinkingBlock,
        (CursorShape::Block, false) => SetCursorStyle::SteadyBlock,
        (CursorShape::Underline, true) => SetCursorStyle::BlinkingUnderScore,
        (CursorShape::Underline, false) => SetCursorStyle::SteadyUnderScore,
        (CursorShape::Bar, true) => SetCursorStyle::BlinkingBar,
        (CursorShape::Bar, false) => SetCursorStyle::SteadyBar,
        _ => SetCursorStyle::DefaultUserShape,
    }
}

/// Attaches to a session and runs the full-screen viewer. Detaching with
/// Ctrl+Shift+Q leaves the session running on the daemon.
pub async fn attach_view(pipe: &str, id: &str, cols: u16, rows: u16, fps: u16) -> Result<()> {
    install_panic_restore();
    terminal::enable_raw_mode().context("enable raw mode")?;
    let mut stdout = io::stdout();
    execute!(
        stdout,
        EnterAlternateScreen,
        EnableMouseCapture,
        SetCursorStyle::DefaultUserShape
    )
    .context("enter alternate screen")?;
    let _guard = TerminalGuard;

    let mut client = Client::open(pipe).await?;
    let response = client
        .request(request("session.attach", json!({ "id": id })))
        .await?;
    if response.get("ok") != Some(&Value::Bool(true)) {
        bail!("session.attach failed: {response}");
    }

    let mut emulator = Emulator::new(cols, rows, SCROLLBACK_LIMIT);
    let backend = CrosstermBackend::new(io::stdout());
    let mut renderer = Renderer::new(backend, fps)?;
    let mut last_style = emulator.snapshot().cursor.style;
    let started = Instant::now();
    let mut first_output_ms = 0u128;
    let mut detach_requested = false;

    loop {
        match tokio::time::timeout(Duration::from_millis(16), client.next_event()).await {
            Ok(Ok(Some(event))) => {
                if let Some(data) = event.get("data").and_then(Value::as_str) {
                    let bytes = protocol::b64_decode(data)?;
                    if first_output_ms == 0 {
                        first_output_ms = started.elapsed().as_millis();
                    }
                    emulator.process(&bytes)?;
                }
            }
            Ok(Ok(None)) => break,
            Ok(Err(error)) => return Err(error),
            Err(_) => {}
        }

        while event::poll(Duration::ZERO)? {
            let input_event = event::read()?;
            match input_event {
                CtEvent::Key(key) => {
                    if is_exit_key(key) {
                        detach_requested = true;
                        break;
                    }
                    let modes = emulator.snapshot().modes;
                    if key.modifiers.contains(KeyModifiers::SHIFT)
                        && !modes.alt_screen
                        && matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
                    {
                        if key.code == KeyCode::PageUp {
                            emulator.scroll_page_up();
                        } else {
                            emulator.scroll_page_down();
                        }
                        continue;
                    }
                    if !emulator.snapshot().scrollback.at_bottom() && !is_ignored(key) {
                        emulator.scroll_bottom();
                    }
                    let bytes = key_to_bytes(key, modes);
                    if !bytes.is_empty() {
                        client
                            .send_event(json!({
                                "event": "input",
                                "data": protocol::b64_encode(&bytes),
                            }))
                            .await?;
                    }
                }
                CtEvent::Paste(text) => {
                    let bytes = paste_to_bytes(&text, emulator.snapshot().modes);
                    if !bytes.is_empty() {
                        client
                            .send_event(json!({
                                "event": "input",
                                "data": protocol::b64_encode(&bytes),
                            }))
                            .await?;
                    }
                }
                CtEvent::Mouse(mouse) => {
                    let bytes = mouse_to_bytes(mouse, emulator.snapshot().modes);
                    if !bytes.is_empty() {
                        client
                            .send_event(json!({
                                "event": "input",
                                "data": protocol::b64_encode(&bytes),
                            }))
                            .await?;
                    }
                }
                CtEvent::FocusGained | CtEvent::FocusLost => {
                    let gained = matches!(input_event, CtEvent::FocusGained);
                    let bytes = focus_to_bytes(gained, emulator.snapshot().modes);
                    if !bytes.is_empty() {
                        client
                            .send_event(json!({
                                "event": "input",
                                "data": protocol::b64_encode(&bytes),
                            }))
                            .await?;
                    }
                }
                CtEvent::Resize(width, height) => {
                    emulator.resize(width, height);
                    let _ = client
                        .send_event(json!({
                            "event": "resize",
                            "cols": width,
                            "rows": height,
                        }))
                        .await;
                }
            }
        }
        if detach_requested {
            break;
        }

        let snapshot = emulator.snapshot();
        if snapshot.cursor.style != last_style {
            execute!(io::stdout(), cursor_command(snapshot.cursor.style))?;
            last_style = snapshot.cursor.style;
        }
        renderer.draw_if_changed(&snapshot)?;
    }

    if detach_requested {
        let _ = client.send_event(json!({ "event": "detach" })).await;
    }
    eprintln!("viewer detached after {first_output_ms} ms to first output");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn common_keys_map_to_ansi() {
        let normal = Modes::default();
        let cases = [
            (key(KeyCode::Enter, KeyModifiers::NONE), "\r"),
            (key(KeyCode::Backspace, KeyModifiers::NONE), "\x7f"),
            (key(KeyCode::Tab, KeyModifiers::NONE), "\t"),
            (key(KeyCode::BackTab, KeyModifiers::SHIFT), "\x1b[Z"),
            (key(KeyCode::Esc, KeyModifiers::NONE), "\x1b"),
            (key(KeyCode::Up, KeyModifiers::NONE), "\x1b[A"),
            (key(KeyCode::Left, KeyModifiers::NONE), "\x1b[D"),
            (key(KeyCode::PageUp, KeyModifiers::NONE), "\x1b[5~"),
            (key(KeyCode::Delete, KeyModifiers::NONE), "\x1b[3~"),
            (key(KeyCode::F(1), KeyModifiers::NONE), "\x1bOP"),
            (key(KeyCode::F(5), KeyModifiers::NONE), "\x1b[15~"),
        ];
        for (event, expected) in cases {
            assert_eq!(key_to_bytes(event, normal), expected.as_bytes(), "{event:?}");
        }
    }

    #[test]
    fn modifiers_and_application_cursor() {
        let app_cursor = Modes {
            app_cursor: true,
            ..Modes::default()
        };
        assert_eq!(
            key_to_bytes(key(KeyCode::Up, KeyModifiers::NONE), app_cursor),
            b"\x1bOA"
        );
        assert_eq!(
            key_to_bytes(key(KeyCode::Up, KeyModifiers::SHIFT), app_cursor),
            b"\x1b[1;2A"
        );
        assert_eq!(
            key_to_bytes(key(KeyCode::Char('a'), KeyModifiers::CONTROL), Modes::default()),
            b"\x01"
        );
        assert_eq!(
            key_to_bytes(key(KeyCode::Char('x'), KeyModifiers::ALT), Modes::default()),
            b"\x1bx"
        );
    }

    #[test]
    fn detach_chord_is_reserved() {
        let chord = key(KeyCode::Char('q'), KeyModifiers::CONTROL | KeyModifiers::SHIFT);
        assert!(is_exit_key(chord));
        assert!(key_to_bytes(chord, Modes::default()).is_empty());
    }

    #[test]
    fn paste_focus_and_mouse() {
        let mut modes = Modes::default();
        assert_eq!(paste_to_bytes("hi", modes), b"hi");
        modes.bracketed_paste = true;
        assert_eq!(paste_to_bytes("hi", modes), b"\x1b[200~hi\x1b[201~");
        modes.focus = true;
        assert_eq!(focus_to_bytes(true, modes), b"\x1b[I");
        assert_eq!(focus_to_bytes(false, modes), b"\x1b[O");

        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 3,
            modifiers: KeyModifiers::NONE,
        };
        assert!(mouse_to_bytes(click, modes).is_empty());
        modes.mouse_click = true;
        modes.sgr_mouse = true;
        assert_eq!(mouse_to_bytes(click, modes), b"\x1b[<0;3;4M");
    }
}

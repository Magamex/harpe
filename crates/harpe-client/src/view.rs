//! Attached viewer: terminal lifecycle and the daemon-side interactive loop.

use std::io::{self, Write};
use std::sync::Once;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use crossterm::cursor::{SetCursorStyle, Show};
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event as CtEvent, KeyCode, KeyModifiers,
    MouseButton, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use harpe_emulator::{CursorShape, CursorStyle, Emulator, TextRange};
// The recording codec is the canonical base64 representation on the wire;
// `tests/server_conformance.rs` checks it matches `crate::protocol`.
use harpe_pty::recording::{b64_decode, b64_encode};
use serde_json::{json, Value};

use crate::copy::{
    clears_copy_notice, copy_bounds, point_at, selection_rows, viewer_copy_action, write_clipboard,
    CopyAction, CopyState, ViewerCopyAction,
};
use crate::help::{viewer_help_action, viewer_help_lines, ViewerHelpAction, VIEWER_HELP_TITLE};
use crate::input::{
    focus_to_bytes, is_exit_key, is_ignored, key_to_bytes, mouse_to_bytes, paste_to_bytes,
    wheel_action, WheelAction, WHEEL_LINES,
};
use crate::pipe::{request, Client};
use crate::render::{CrosstermBackend, RenderStats, Renderer};
use crate::search::{
    highlight_rows, viewer_search_action, HighlightRows, SearchState, ViewerSearchAction,
};
use crate::SCROLLBACK_LIMIT;

/// Restores raw mode, mouse capture, alternate screen and cursor shape.
pub fn restore_terminal() {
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

/// Restores the terminal on every exit path via `Drop`.
pub struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

/// Installs a one-shot panic hook that restores the terminal before reporting.
pub fn install_panic_restore() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            previous(info);
        }));
    });
}

/// Maps an emulator cursor style to a crossterm command.
pub fn cursor_command(style: CursorStyle) -> SetCursorStyle {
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
    attach_view_with_token(pipe, id, None, cols, rows, fps).await
}

/// Same viewer, with the scoped token required by a delegated panel. The
/// token stays on this connection and authorises its `input`/`resize` events.
pub async fn attach_view_with_token(
    pipe: &str,
    id: &str,
    token: Option<&str>,
    cols: u16,
    rows: u16,
    fps: u16,
) -> Result<()> {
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
        .request(request(
            "session.attach",
            json!({ "id": id, "token": token }),
        ))
        .await?;
    if response.get("ok") != Some(&Value::Bool(true)) {
        bail!("session.attach failed: {response}");
    }

    let mut emulator = Emulator::new(cols, rows, SCROLLBACK_LIMIT);
    let backend = CrosstermBackend::new(io::stdout());
    let mut renderer = Renderer::new(backend, fps)?;
    let mut render_stats = RenderStats::default();
    let mut last_style = emulator.snapshot().cursor.style;
    let started = Instant::now();
    let mut first_output_ms = 0u128;
    let mut detach_requested = false;
    let mut help_open = false;
    let mut search = SearchState::default();
    let mut copy = CopyState::default();
    let mut copy_notice: Option<String> = None;

    loop {
        match tokio::time::timeout(Duration::from_millis(16), client.next_event()).await {
            Ok(Ok(Some(event))) => {
                if let Some(data) = event.get("data").and_then(Value::as_str) {
                    let bytes = b64_decode(data)?;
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
            // Only keys and resizes matter while an overlay is up. Paste,
            // mouse and focus would otherwise leak into the child PTY.
            if (help_open || search.open || copy.active)
                && !matches!(input_event, CtEvent::Key(_) | CtEvent::Resize(_, _))
            {
                continue;
            }
            match input_event {
                CtEvent::Key(key) => {
                    if clears_copy_notice(key) {
                        copy_notice = None;
                    }
                    if copy.active {
                        if let ViewerCopyAction::Action(action) =
                            viewer_copy_action(key, true, copy.anchor.is_some())
                        {
                            let snapshot = emulator.snapshot();
                            let (top, bottom, max_col) = copy_bounds(&snapshot);
                            match action {
                                CopyAction::Move(lines, cols) => {
                                    copy.move_by(lines, cols, top, bottom, max_col);
                                }
                                CopyAction::PageUp | CopyAction::PageDown => {
                                    let up = action == CopyAction::PageUp;
                                    if up {
                                        emulator.scroll_page_up();
                                    } else {
                                        emulator.scroll_page_down();
                                    }
                                    let (top, bottom, max_col) = copy_bounds(&emulator.snapshot());
                                    copy.move_by(
                                        if up { i32::MIN } else { i32::MAX },
                                        0,
                                        top,
                                        bottom,
                                        max_col,
                                    );
                                }
                                CopyAction::Select => copy.toggle_select(),
                                CopyAction::Cancel => copy.cancel_selection(),
                                CopyAction::Exit => copy.exit(),
                                CopyAction::Copy => {
                                    let range = if copy.anchor.is_some() {
                                        copy.range()
                                    } else {
                                        TextRange {
                                            start_line: copy.head.line,
                                            start_col: 0,
                                            end_line: copy.head.line,
                                            end_col: max_col,
                                        }
                                    };
                                    let text = emulator.selected_text(range);
                                    if text.is_empty() {
                                        copy_notice = Some("nada que copiar".to_owned());
                                    } else {
                                        let lines = text.lines().count();
                                        let bytes = text.len();
                                        match write_clipboard(&text).await {
                                            Ok(()) => {
                                                copy_notice = Some(format!(
                                                    "copiadas {lines} líneas · {bytes} bytes"
                                                ));
                                            }
                                            Err(error) => {
                                                copy_notice = Some(format!(
                                                    "portapapeles: {}",
                                                    error
                                                        .to_string()
                                                        .chars()
                                                        .take(60)
                                                        .collect::<String>()
                                                ));
                                            }
                                        }
                                    }
                                    copy.exit();
                                }
                                CopyAction::Ignore => {}
                            }
                        } else if matches!(
                            viewer_copy_action(key, true, copy.anchor.is_some()),
                            ViewerCopyAction::Exit
                        ) {
                            copy.exit();
                        }
                        // Copy mode consumes every key except the detach
                        // chord, which still reaches the viewer below.
                        if !is_exit_key(key) {
                            continue;
                        }
                    }
                    if search.open {
                        match viewer_search_action(key, true) {
                            ViewerSearchAction::Close => search.close(),
                            ViewerSearchAction::Jump => {
                                if let Some(found) = search.current() {
                                    emulator.scroll_to_line(found.line);
                                }
                            }
                            ViewerSearchAction::Next => {
                                search.next_match();
                            }
                            ViewerSearchAction::Prev => {
                                search.prev_match();
                            }
                            ViewerSearchAction::Input(ch) => {
                                if search.push(ch) {
                                    search.refresh(&emulator);
                                }
                            }
                            ViewerSearchAction::Backspace => {
                                if search.pop() {
                                    search.refresh(&emulator);
                                }
                            }
                            ViewerSearchAction::Open | ViewerSearchAction::Ignore => {}
                            ViewerSearchAction::Pass => {}
                        }
                        // The detach chord still reaches the viewer; every
                        // other key is consumed by the bar.
                        if !is_exit_key(key) {
                            continue;
                        }
                    }
                    match viewer_help_action(key, help_open) {
                        ViewerHelpAction::Open => {
                            help_open = true;
                            continue;
                        }
                        ViewerHelpAction::Close => {
                            help_open = false;
                            continue;
                        }
                        ViewerHelpAction::Pass => {}
                    }
                    if matches!(viewer_search_action(key, false), ViewerSearchAction::Open) {
                        copy.exit();
                        search.restart();
                        search.refresh(&emulator);
                        continue;
                    }
                    if matches!(
                        viewer_copy_action(key, false, false),
                        ViewerCopyAction::Open
                    ) {
                        search.close();
                        let (top, _, _) = copy_bounds(&emulator.snapshot());
                        copy.enter(top);
                        continue;
                    }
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
                                "data": b64_encode(&bytes),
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
                                "data": b64_encode(&bytes),
                            }))
                            .await?;
                    }
                }
                CtEvent::Mouse(mouse) => {
                    if copy.active {
                        let snapshot = emulator.snapshot();
                        let (top, bottom, max_col) = copy_bounds(&snapshot);
                        let point = point_at(
                            mouse.column,
                            mouse.row,
                            ratatui::layout::Rect::new(0, 0, snapshot.cols, snapshot.rows),
                            (0, 0),
                            snapshot.scrollback.display_offset,
                        );
                        match mouse.kind {
                            MouseEventKind::Down(MouseButton::Left) => {
                                if let Some(point) = point {
                                    copy.head = point;
                                    copy.anchor = Some(point);
                                }
                            }
                            MouseEventKind::Drag(MouseButton::Left) => {
                                if let Some(point) = point {
                                    copy.head = point;
                                    copy.move_by(0, 0, top, bottom, max_col);
                                }
                            }
                            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                                let up = mouse.kind == MouseEventKind::ScrollUp;
                                copy.move_by(
                                    if up {
                                        -(WHEEL_LINES as i32)
                                    } else {
                                        WHEEL_LINES as i32
                                    },
                                    0,
                                    top,
                                    bottom,
                                    max_col,
                                );
                                if up {
                                    emulator.scroll_up_lines(WHEEL_LINES);
                                } else {
                                    emulator.scroll_down_lines(WHEEL_LINES);
                                }
                                let (top, bottom, max_col) = copy_bounds(&emulator.snapshot());
                                copy.move_by(0, 0, top, bottom, max_col);
                            }
                            _ => {}
                        }
                    } else {
                        let modes = emulator.snapshot().modes;
                        match wheel_action(mouse, modes) {
                            WheelAction::ScrollUp => emulator.scroll_up_lines(WHEEL_LINES),
                            WheelAction::ScrollDown => emulator.scroll_down_lines(WHEEL_LINES),
                            WheelAction::Forward => {
                                let bytes = mouse_to_bytes(mouse, modes);
                                if !bytes.is_empty() {
                                    client
                                        .send_event(json!({
                                            "event": "input",
                                            "data": b64_encode(&bytes),
                                        }))
                                        .await?;
                                }
                            }
                            WheelAction::Ignore => {}
                        }
                    }
                }
                CtEvent::FocusGained | CtEvent::FocusLost => {
                    let gained = matches!(input_event, CtEvent::FocusGained);
                    let bytes = focus_to_bytes(gained, emulator.snapshot().modes);
                    if !bytes.is_empty() {
                        client
                            .send_event(json!({
                                "event": "input",
                                "data": b64_encode(&bytes),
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
        let help_lines = if help_open {
            Some(viewer_help_lines())
        } else {
            None
        };
        if let Some(lines) = help_lines.as_ref() {
            let help = Some((VIEWER_HELP_TITLE, lines.as_slice()));
            renderer.draw_if_changed_with_help(&snapshot, &mut render_stats, help)?;
        } else if copy.active || copy_notice.is_some() {
            let status: Option<String> = if let Some(notice) = copy_notice.as_deref() {
                Some(format!("copia · {notice}"))
            } else if copy.active {
                Some(copy.status_line())
            } else {
                None
            };
            let rows = if copy.active {
                selection_rows(
                    &copy,
                    snapshot.scrollback.display_offset,
                    snapshot.rows,
                    snapshot.cols,
                    (0, 0),
                )
            } else {
                Vec::new()
            };
            renderer.draw_if_changed_with_copy(
                &snapshot,
                &mut render_stats,
                status.as_deref(),
                &rows,
            )?;
        } else {
            let bar = search.open.then(|| search.input_line());
            let marks = if search.open {
                highlight_rows(
                    &search,
                    snapshot.scrollback.display_offset,
                    snapshot.rows,
                    snapshot.cols,
                    (0, 0),
                )
            } else {
                HighlightRows::default()
            };
            renderer.draw_if_changed_with_search(
                &snapshot,
                &mut render_stats,
                bar.as_deref(),
                &marks,
            )?;
        }
    }

    if detach_requested {
        let _ = client.send_event(json!({ "event": "detach" })).await;
    }
    eprintln!("viewer detached after {first_output_ms} ms to first output");
    Ok(())
}

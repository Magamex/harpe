//! Interactive viewer loop and offline replay of PTY recordings.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use crossterm::cursor::{SetCursorStyle, Show};
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event as CtEvent, KeyEventKind, MouseButton,
    MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use harpe_client::copy::write_clipboard;
use harpe_client::pipe::{request, Client};
use harpe_emulator::{CellFlags, CursorShape, CursorStyle, Emulator, ScreenSnapshot};
use harpe_profile::{CostReport, ProfileConfig};
use harpe_pty::recording::{b64_decode, read_jsonl, Event as RecordingEvent};
use harpe_server::session::SessionInfo;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;
use ratatui::layout::Rect;
use ratatui::style::{Color, Color as Rc, Modifier, Style};
use ratatui::widgets::Paragraph;
use ratatui::Terminal;
use serde::Serialize;
use serde_json::json;

use crate::agents::{render_dashboard_with_help, AgentDashboard, AgentFilterMemory};
use crate::annotations::AnnotationWatcher;
use crate::help::{help_action, HelpAction, HelpState};
use crate::render::{paint_to_ratatui, BackendBuffer, Crossterm28Backend, Renderer};
use crate::review::{ReviewStatus, ReviewWatcher, REVIEW_REFRESH};
use crate::session::{PumpOutcome, ViewSession, ViewStats};
use crate::trace::TraceWatcher;
use crate::workflow::observe;

const DEFAULT_SCROLLBACK: usize = 10_000;
const DEFAULT_FPS: u16 = 60;
const POLL_INTERVAL: Duration = Duration::from_millis(16);

/// Parameters for an attached viewer session.
#[derive(Debug, Clone)]
pub struct ViewOptions {
    pub command: Vec<String>,
    pub cols: u16,
    pub rows: u16,
    pub fps: u16,
    pub scrollback_lines: usize,
    pub record: Option<PathBuf>,
    pub max_ms: Option<u64>,
}

/// One cell-level discrepancy found while replaying a recording.
#[derive(Debug, Clone, Serialize)]
pub struct ReplayDiff {
    pub kind: String,
    pub row: usize,
    pub col: usize,
    pub view: String,
    pub replay: String,
}

/// Outcome of an offline replay, including a plain-text rendering of the last frame.
#[derive(Debug, Clone, Serialize)]
pub struct ReplayReport {
    pub input: String,
    pub events: usize,
    pub text_equal: bool,
    pub attrs_equal: bool,
    pub cursor_equal: bool,
    pub alt_screen_equal: bool,
    pub diffs: Vec<ReplayDiff>,
    pub lines: Vec<String>,
    pub stats: ViewStats,
}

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

pub(crate) struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

pub(crate) fn install_panic_restore() {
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

enum DashboardExit {
    Quit,
    Attach(String),
}

pub(crate) fn enter_dashboard_terminal() -> Result<()> {
    terminal::enable_raw_mode().context("enable raw mode")?;
    let mut stdout = io::stdout();
    execute!(
        stdout,
        EnterAlternateScreen,
        EnableMouseCapture,
        SetCursorStyle::DefaultUserShape
    )
    .context("enter alternate screen")?;
    stdout.flush().context("flush terminal setup")?;
    Ok(())
}

/// Live agent sidebar, driven by `session.list` polling. The terminal is
/// restored before attaching so `attach_view` owns it exclusively.
pub async fn run_agents(
    pipe: &str,
    interval: Duration,
    workflow_dir: &Path,
    review_repo: &Path,
) -> Result<()> {
    install_panic_restore();
    let mut client = Client::open_retry(pipe, 40).await?;
    let (cols, rows) = harpe_client::pipe::terminal_size();
    let mut filter_memory = AgentFilterMemory::default();
    loop {
        enter_dashboard_terminal()?;
        let result = dashboard_screen(
            &mut client,
            interval,
            workflow_dir,
            review_repo,
            &filter_memory,
        )
        .await;
        restore_terminal();
        let (outcome, next_memory) = result?;
        filter_memory = next_memory;
        match outcome {
            DashboardExit::Quit => break,
            DashboardExit::Attach(id) => {
                harpe_client::view::attach_view(pipe, &id, cols, rows, 60).await?;
            }
        }
    }
    Ok(())
}

async fn dashboard_screen(
    client: &mut Client,
    interval: Duration,
    workflow_dir: &Path,
    review_repo: &Path,
    memory: &AgentFilterMemory,
) -> Result<(DashboardExit, AgentFilterMemory)> {
    let backend = Crossterm28Backend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    let mut dashboard = AgentDashboard::default();
    let mut pending_restore = true;
    let mut help = HelpState::default();
    let mut notice: Option<String> = None;
    let mut review = ReviewWatcher::new(
        review_repo.to_path_buf(),
        workflow_dir.to_path_buf(),
        REVIEW_REFRESH,
    );
    let mut annotations = AnnotationWatcher::new(workflow_dir.to_path_buf(), REVIEW_REFRESH);
    let mut trace = TraceWatcher::new(workflow_dir.to_path_buf(), REVIEW_REFRESH);

    loop {
        let response = client
            .request(request("session.list", json!({})))
            .await
            .context("poll session.list")?;
        if response.get("error").is_some() {
            bail!("session.list failed: {response}");
        }
        let infos: Vec<SessionInfo> =
            serde_json::from_value(response).context("invalid session.list response")?;
        let observations = observe(workflow_dir);
        let cost = CostReport::read(workflow_dir).unwrap_or_default();
        let config_result = ProfileConfig::load(workflow_dir);
        let review_enabled = match &config_result {
            Ok(config) => {
                config.plan(None).review_required
                    || config
                        .panels
                        .keys()
                        .any(|id| config.plan(Some(id)).review_required)
            }
            Err(_) => true,
        };
        let review_status = review.current(Instant::now(), review_enabled);
        let review_candidate = match &review_status {
            ReviewStatus::Ready(view) => Some(view.candidate.clone()),
            _ => None,
        };
        let annotation_status =
            annotations.current(Instant::now(), review_enabled, review_candidate.as_deref());
        let trace_enabled = match &config_result {
            Ok(config) => {
                config.plan(None).notices
                    || config.panels.keys().any(|id| config.plan(Some(id)).notices)
            }
            Err(_) => true,
        };
        let trace_status = trace.current(Instant::now(), trace_enabled);
        match config_result {
            Ok(config) => {
                dashboard.update_with_workflow_and_profiles(&infos, &observations, &config);
                dashboard.update_profiles(&config, &cost);
                dashboard.update_review(&review_status, Some(&config));
                dashboard.update_annotations(&annotation_status, Some(&config));
                dashboard.update_trace(&trace_status, Some(&config));
            }
            Err(error) => {
                dashboard.update_with_workflow(&infos, &observations);
                dashboard.set_profile_error(error.to_string());
                dashboard.update_review(&review_status, None);
                dashboard.update_annotations(&annotation_status, None);
                dashboard.update_trace(&trace_status, None);
            }
        }
        if pending_restore {
            dashboard.restore_filter(memory);
            pending_restore = false;
        }
        terminal.draw(|frame| {
            render_dashboard_with_help(frame, frame.area(), &dashboard, &help);
            if let Some(text) = notice.as_deref() {
                let area = frame.area();
                let width = area.width.min(text.chars().count() as u16 + 2);
                let rect = Rect {
                    x: area.x + area.width.saturating_sub(width),
                    y: area.y + area.height.saturating_sub(2),
                    width,
                    height: 1,
                };
                frame.render_widget(
                    Paragraph::new(text).style(Style::default().bg(Color::DarkGray)),
                    rect,
                );
            }
        })?;

        if event::poll(interval)? {
            match event::read()? {
                CtEvent::Key(key) if help.open => {
                    if help_action(key) == HelpAction::Close {
                        help.close();
                        notice = None;
                    }
                }
                CtEvent::Key(key)
                    if key.kind == KeyEventKind::Press
                        && key.code == crossterm::event::KeyCode::Char('?') =>
                {
                    help.open();
                }
                CtEvent::Key(key) if key.kind == KeyEventKind::Press => {
                    match crate::help::agents_filter_action(key, dashboard.filter.open) {
                        crate::help::AgentsFilterAction::Open => {
                            dashboard.filter_start();
                            notice = None;
                            continue;
                        }
                        crate::help::AgentsFilterAction::Close => {
                            dashboard.filter_cancel();
                            notice = None;
                            continue;
                        }
                        crate::help::AgentsFilterAction::Input(ch) => {
                            dashboard.filter_push(ch);
                            notice = None;
                            continue;
                        }
                        crate::help::AgentsFilterAction::Backspace => {
                            dashboard.filter_pop();
                            notice = None;
                            continue;
                        }
                        crate::help::AgentsFilterAction::Move(delta) => {
                            dashboard.select_relative(delta);
                            notice = None;
                            continue;
                        }
                        crate::help::AgentsFilterAction::Attach => {
                            if let Some(row) = dashboard.selected() {
                                return Ok((
                                    DashboardExit::Attach(row.id.clone()),
                                    dashboard.filter_memory(),
                                ));
                            }
                            continue;
                        }
                        crate::help::AgentsFilterAction::Ignore => {}
                    }
                    match crate::help::agents_copy_action(key) {
                        crate::help::AgentsCopyAction::Ignore => {}
                        action => {
                            let detail = action == crate::help::AgentsCopyAction::Detail;
                            if let Some(text) = dashboard.clipboard(detail) {
                                match write_clipboard(&text).await {
                                    Ok(()) => {
                                        notice = Some(format!(
                                            "copiado {} · {} bytes",
                                            if detail { "detalle" } else { "id" },
                                            text.len()
                                        ));
                                    }
                                    Err(error) => {
                                        notice = Some(format!(
                                            "portapapeles: {}",
                                            error.to_string().chars().take(80).collect::<String>()
                                        ));
                                    }
                                }
                            }
                            continue;
                        }
                    }
                    match key.code {
                        crossterm::event::KeyCode::Char('q') | crossterm::event::KeyCode::Esc => {
                            return Ok((DashboardExit::Quit, dashboard.filter_memory()))
                        }
                        crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k') => {
                            dashboard.select_relative(-1);
                            notice = None;
                        }
                        crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j') => {
                            dashboard.select_relative(1);
                            notice = None;
                        }
                        crossterm::event::KeyCode::Enter => {
                            if let Some(row) = dashboard.selected() {
                                return Ok((
                                    DashboardExit::Attach(row.id.clone()),
                                    dashboard.filter_memory(),
                                ));
                            }
                        }
                        _ => {}
                    }
                }
                CtEvent::Mouse(mouse)
                    if !help.open
                        && mouse.kind == MouseEventKind::Down(MouseButton::Left)
                        && mouse.column < 37 =>
                {
                    dashboard.select_at(usize::from(mouse.row.saturating_sub(1) / 2));
                    notice = None;
                }
                _ => {}
            }
        }
    }
}

/// Runs a full-screen viewer. Terminal state is restored on every exit path,
/// including a panic. Interactive use is manual; tests drive [`ViewSession`].
pub fn run(opts: ViewOptions) -> Result<ViewStats> {
    install_panic_restore();
    let host_size = terminal::size().ok();
    let cols = host_size.map(|size| size.0).unwrap_or(opts.cols);
    let rows = host_size.map(|size| size.1).unwrap_or(opts.rows);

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

    let backend = Crossterm28Backend::new(stdout);
    let mut session = ViewSession::spawn(
        &opts.command,
        cols,
        rows,
        opts.scrollback_lines,
        opts.fps,
        backend,
    )?;

    let mut last_style = session.last_snapshot.cursor.style;
    let mut reason = "child_exit".to_owned();
    let started = Instant::now();

    loop {
        if session.pump()? != PumpOutcome::Running {
            break;
        }

        let style = session.last_snapshot.cursor.style;
        if style != last_style {
            execute!(io::stdout(), cursor_command(style))?;
            last_style = style;
        }

        if opts
            .max_ms
            .is_some_and(|limit| started.elapsed() >= Duration::from_millis(limit))
        {
            reason = "max_ms".to_owned();
            break;
        }

        if event::poll(POLL_INTERVAL)? && !session.handle_event(event::read()?)? {
            reason = "reserved_key".to_owned();
            break;
        }
    }

    let mut stats = session.finish(opts.record.as_deref())?;
    stats.exit_reason = reason;
    Ok(stats)
}

/// Replays a recording through the same emulator and renderer as the viewer.
///
/// The reference is a second emulator fed with the same bytes in the same
/// process: no separate replay engine is needed, so differences isolate the
/// presentation path (buffer text, colors, attributes and cursor).
pub fn run_replay(
    input: &Path,
    out: Option<&Path>,
    stats_path: Option<&Path>,
    max_render_events: usize,
) -> Result<ReplayReport> {
    let events = read_jsonl(input)?;
    let (cols, rows) = events
        .iter()
        .find_map(|event| match event {
            RecordingEvent::Start { cols, rows, .. } => Some((*cols, *rows)),
            _ => None,
        })
        .unwrap_or((80, 24));

    let mut view = Emulator::new(cols, rows, DEFAULT_SCROLLBACK);
    let mut reference = Emulator::new(cols, rows, DEFAULT_SCROLLBACK);
    let mut renderer = Renderer::new(TestBackend::new(cols, rows), DEFAULT_FPS)?;
    let mut stats = ViewStats::default();
    let started = Instant::now();

    for (index, event) in events.iter().enumerate() {
        match event {
            RecordingEvent::Output { data_b64, .. } => {
                let bytes = b64_decode(data_b64)?;
                stats.pty_bytes += bytes.len() as u64;
                stats.pty_chunks += 1;

                let draw_started = Instant::now();
                view.process(&bytes)?;
                reference.process(&bytes)?;
                let elapsed_ms = draw_started.elapsed().as_secs_f64() * 1000.0;
                stats.emulator_ms_total += elapsed_ms;
                if elapsed_ms > stats.emulator_ms_max {
                    stats.emulator_ms_max = elapsed_ms;
                }
            }
            RecordingEvent::Resize { cols, rows, .. } => {
                view.resize(*cols, *rows);
                reference.resize(*cols, *rows);
                renderer = Renderer::new(TestBackend::new(*cols, *rows), DEFAULT_FPS)?;
            }
            RecordingEvent::Start { .. } | RecordingEvent::End { .. } => {}
        }

        if index % max_render_events.max(1) == 0 {
            let snapshot = view.snapshot();
            let _ = renderer.draw_if_changed(&snapshot, &mut stats.render);
        }
    }

    let last = view.snapshot();
    let _ = renderer.draw_now(&last, &mut stats.render);
    let expected = reference.snapshot();
    stats.elapsed_ms = started.elapsed().as_millis() as u64;
    stats.exit_reason = "replay".to_owned();

    let (buffer_cols, buffer_rows) = {
        let buffer = renderer.buffer();
        (buffer.area.width as usize, buffer.area.height as usize)
    };
    let compare_cols = buffer_cols.min(expected.cols as usize);
    let compare_rows = buffer_rows.min(expected.rows as usize);

    let mut diffs = Vec::new();
    for row in 0..compare_rows {
        let rendered = normalize_text(&rendered_line(&renderer, row, compare_cols));
        let replayed = normalize_text(&expected_line(&expected, row, compare_cols));
        if rendered != replayed {
            diffs.push(ReplayDiff {
                kind: "text_line".to_owned(),
                row,
                col: 0,
                view: rendered,
                replay: replayed,
            });
        }
    }

    for row in 0..compare_rows {
        for col in 0..compare_cols {
            let cell = renderer.buffer()[(col as u16, row as u16)].clone();
            let source_index = row * expected.cols as usize + col;
            let Some(source) = expected.cells.get(source_index) else {
                break;
            };
            let view_attrs = cell_attributes(&cell);
            let replay_attrs = expected_attributes(source);
            if view_attrs != replay_attrs {
                diffs.push(ReplayDiff {
                    kind: "attr".to_owned(),
                    row,
                    col,
                    view: format!("{view_attrs:?}"),
                    replay: format!("{replay_attrs:?}"),
                });
            }
        }
    }

    let text_equal = !diffs.iter().any(|diff| diff.kind == "text_line");
    let attrs_equal = !diffs.iter().any(|diff| diff.kind == "attr");
    let cursor_equal = cursor_key(&last.cursor) == cursor_key(&expected.cursor);
    let alt_screen_equal = last.modes.alt_screen == expected.modes.alt_screen;

    let report = ReplayReport {
        input: input.display().to_string(),
        events: events.len(),
        text_equal,
        attrs_equal,
        cursor_equal,
        alt_screen_equal,
        diffs,
        lines: (0..buffer_rows)
            .map(|row| rendered_line(&renderer, row, buffer_cols))
            .collect(),
        stats,
    };

    if let Some(path) = out {
        write_json(path, &report)?;
    }
    if let Some(path) = stats_path {
        write_json(path, &report.stats)?;
    }
    Ok(report)
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(value)?;
    std::fs::write(path, text).with_context(|| format!("write {}", path.display()))
}

fn rendered_line<B: ratatui::backend::Backend + BackendBuffer>(
    renderer: &Renderer<B>,
    row: usize,
    cols: usize,
) -> String {
    let buffer = renderer.buffer();
    let mut line = String::new();
    for col in 0..cols {
        line.push_str(buffer[(col as u16, row as u16)].symbol());
    }
    line.trim_end().to_owned()
}

fn expected_line(snapshot: &ScreenSnapshot, row: usize, cols: usize) -> String {
    let mut line = String::new();
    for col in 0..cols {
        let index = row * snapshot.cols as usize + col;
        if let Some(cell) = snapshot.cells.get(index) {
            line.push_str(&cell.text);
        }
    }
    line.trim_end().to_owned()
}

fn cell_attributes(cell: &Cell) -> (Rc, Rc, Modifier) {
    (cell.fg, cell.bg, cell.modifier)
}

fn expected_attributes(source: &harpe_emulator::ScreenCell) -> (Rc, Rc, Modifier) {
    let flags: CellFlags = source.flags;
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
    (
        paint_to_ratatui(source.fg),
        paint_to_ratatui(source.bg),
        modifier,
    )
}

fn cursor_key(cursor: &harpe_emulator::Cursor) -> (u16, u16, bool) {
    (cursor.row, cursor.col, cursor.visible)
}

fn normalize_text(text: &str) -> String {
    text.chars()
        .filter(|character| {
            !matches!(
                *character as u32,
                0x0300..=0x036F
                    | 0x1AB0..=0x1AFF
                    | 0x1DC0..=0x1DFF
                    | 0x20D0..=0x20FF
                    | 0xFE20..=0xFE2F
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::RenderStats;
    use harpe_pty::recording::{b64_encode, write_jsonl};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("harpe-tui-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn replay_compares_snapshot_against_rendered_buffer() {
        let dir = temp_dir("replay");
        let input = dir.join("session.jsonl");
        let bytes = b"hola\x1b[1;31mROJO\x1b[0m";
        write_jsonl(
            &input,
            &[
                RecordingEvent::Start {
                    t_ms: 0,
                    cols: 20,
                    rows: 3,
                    command: vec!["fake".to_owned()],
                },
                RecordingEvent::Output {
                    t_ms: 1,
                    data_b64: b64_encode(bytes),
                },
                RecordingEvent::End { t_ms: 2 },
            ],
        )
        .unwrap();

        let out = dir.join("report.json");
        let stats = dir.join("stats.json");
        let report = run_replay(&input, Some(&out), Some(&stats), 1).unwrap();

        assert!(report.text_equal, "{:?}", report.diffs);
        assert!(report.attrs_equal, "{:?}", report.diffs);
        assert!(report.cursor_equal);
        assert!(report.alt_screen_equal);
        assert_eq!(report.events, 3);
        assert_eq!(report.lines[0], "holaROJO");
        assert!(out.is_file());
        assert!(stats.is_file());
    }

    #[test]
    fn replay_detects_render_mismatch() {
        let mut view = Emulator::new(4, 1, 10);
        view.process(b"ABCD").unwrap();
        let view_snapshot = view.snapshot();
        let reference = Emulator::new(4, 1, 10);
        let reference_snapshot = reference.snapshot();

        let mut renderer = Renderer::new(TestBackend::new(4, 1), 60).unwrap();
        renderer
            .draw_now(&view_snapshot, &mut RenderStats::default())
            .unwrap();

        let rendered = rendered_line(&renderer, 0, 4);
        assert_eq!(rendered, "ABCD");
        assert_ne!(rendered, expected_line(&reference_snapshot, 0, 4));
        let source = &view_snapshot.cells[0];
        assert_eq!(
            expected_attributes(source),
            (Rc::Reset, Rc::Reset, Modifier::empty())
        );
    }
}

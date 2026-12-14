//! Interactive multiplexor: one daemon connection per pane, one ratatui frame
//! for all of them. Pure decisions live in `layout` and `mux`; only I/O is here.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use crossterm::event::{
    self, Event as CtEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};
use harpe_client::pipe::{request, Client, Handshake};
use harpe_client::protocol::PROTOCOL;
use harpe_delegate::{
    apply as apply_delegation, candidate as delegate_candidate,
    fan_targets as delegate_fan_targets, list as delegation_list, plan as plan_delegation,
    record as record_delegation, remove as remove_delegation, Request as DelegateRequest,
};
use harpe_emulator::{Emulator, ScreenSnapshot, TextRange};
use harpe_profile::{panel_path, CostReport, PanelMode, ProfileConfig};
use harpe_pty::recording::{b64_decode, b64_encode};
use harpe_server::resources::ResourceUsage;
use harpe_server::session::SessionInfo;
use harpe_tasks::TaskStore;
use harpe_workflow::{
    derive as derive_workflow, next as next_workflow, DelegationSummary, NextKind, NextStep,
    WorkflowInputs, WorkflowState,
};
use ratatui::layout::{Alignment, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Terminal;
use serde_json::{json, Value};
use tokio::time::timeout;

use crate::activity::{self, Activity};
use crate::agents::{format_bytes, resource_level, resource_style, state_icon};
use crate::annotations::{
    marker_with as annotation_marker_for, observe as observe_annotations, AnnotationSeverity,
    AnnotationStatus, AnnotationWatcher,
};
use crate::broadcast::{self as broadcast_plan, Broadcast};
use crate::capabilities::{self, Row as CapabilityRow};
use crate::command::split_command_line;
use crate::compose::{compose as compose_prompt, delegation_summary};
use crate::copy::{
    self, copy_action, copy_bounds, copy_marker as copy_marker_for, point_at, selection_rows,
    CopyAction, CopyState,
};
use crate::cross_search::{self, Report};
use crate::delegation::{project_paths, with_handoff};
use crate::diff::{collect as collect_diff, DiffLine, DiffView, Status as DiffStatus};
use crate::diff_annotations::{self as annotation_notes, Annotations, PanelRef, Slot};
use crate::diff_overlay::{self, AnnotationEditor, DiffKey, DiffState, DiffUi};
use crate::fan::{
    compare as compare_fans, summary as fan_summary, Cell as FanCell, FanEntry, FanRow, FanTarget,
};
use crate::fanout::{self, FAN_MAX};
use crate::flow;
use crate::help::{self, help_action, help_lines, help_rect, HelpAction, HelpState};
use crate::history::{
    age_label, detail_lines as history_lines, visible as history_visible, NoticeEntry, NoticeLog,
};
use crate::inbox::{self, InboxRow};
use crate::input::{
    focus_to_bytes, is_ignored, key_to_bytes, mouse_to_bytes, paste_to_bytes, wheel_action,
    WheelAction, WHEEL_LINES,
};
use crate::layout::{
    divider_at_with, pty_size, resize_pair, Divider, DividerAxis, LayoutMode, Split,
};
use crate::layout_store::{self, FILE_NAME};
use crate::memory::{preview as memory_preview, with_memory};
use crate::message::{self, KeyResult};
use crate::mux::{is_detach_chord, is_primary_click, MuxAction, MuxState, Prefix};
use crate::mux_last;
use crate::notices::{notice_text, DecisionNotice, DecisionNotices};
use crate::notify::{Mode as NotifyMode, Notifier};
use crate::output::{self, Stats, Window};
use crate::palette::Palette;
use crate::panel_trust::{
    assisted_notice, autonomous_notice, expired_notice, manual_notice, pass_question, Cycle,
    InputDecision, Level, PanelTrust, Payload, TextAction, Tokens, HUMAN_NOTICE, NO_TOKEN_NOTICE,
    PASS_SECONDS,
};
use crate::picker::{
    flat_bounded, notice_first, picker_rect, picker_row_at, wrap_route, DelegateField,
    DelegateFormRequest, FanInfo, InventoryRow, InventoryView, NewSessionField, PendingDelegate,
    PendingRetire, Picker, PickerEntry, PickerInput, PickerMode, TaskChoice,
};
use crate::providers::{self, Providers};
use crate::providers_detect;
use crate::queue::{self, Drain, Queue};
use crate::ratios_store;
use crate::relay::{self, RelayInput};
use crate::rename::{RenameForm, RenameTarget};
use crate::render::{paint_frame_area_viewport, viewport_cursor, Crossterm28Backend};
use crate::review::{
    observe as observe_review, panel_repo, PanelReview, ReviewStatus, REVIEW_REFRESH,
};
use crate::routing;
use crate::run::{enter_dashboard_terminal, install_panic_restore, TerminalGuard};
use crate::search::{highlight_rows, SearchState};
use crate::trace::{marker as trace_marker_for, TraceStatus, TraceWatcher};
use crate::workflow::{bind_receipt, filter_for_plan, observe, observe_for, observe_with_status};
use crate::workspaces::{
    parse_tab_spec, tab_bar_width, tab_ranges, topbar_controls, topbar_hit, TabSpec, TopbarHit,
    Workspaces, CLOSE_TAB_LABEL, NEW_TAB_LABEL,
};
use harpe_review::rdd;

const EVENT_TIMEOUT: Duration = Duration::from_millis(8);
const STATE_POLL: Duration = Duration::from_secs(1);
const SCROLLBACK: usize = 10_000;
/// The PTY follows the pane size instead of keeping a full-terminal grid: a
/// wide PTY clipped into a narrow pane shows half a TUI and hides what you
/// type. Very narrow panes still get a usable floor and scroll horizontally.
struct Pane {
    client: Client,
    emu: Emulator,
    snapshot: ScreenSnapshot,
    /// Last size sent to the PTY. The local emulator is resized to match, so
    /// ANSI clears and wraps are decoded with the child's geometry.
    cols: u16,
    rows: u16,
    /// Viewport origin inside the emulator grid, following the cursor.
    scroll_x: u16,
    scroll_y: u16,
}

/// Resolves explicit ids, or takes every live session when none was given.
pub async fn resolve_ids(pipe: &str, ids: Vec<String>) -> Result<Vec<String>> {
    if !ids.is_empty() {
        return Ok(ids);
    }
    let mut client = Client::open_retry(pipe, 40).await?;
    let response = client
        .request(request("session.list", json!({})))
        .await
        .context("poll session.list")?;
    let infos: Vec<SessionInfo> =
        serde_json::from_value(response).context("invalid session.list response")?;
    let live: Vec<String> = infos
        .into_iter()
        .filter(|info| info.alive)
        .map(|info| info.id)
        .collect();
    if live.is_empty() {
        bail!("no hay sesiones vivas; crea una con scripts\\new.ps1");
    }
    Ok(live)
}

/// Turns `--tab` arguments (or the legacy flat id list) into tab groups.
pub async fn resolve_tabs(
    pipe: &str,
    tab_args: Vec<String>,
    ids: Vec<String>,
) -> Result<Vec<TabSpec>> {
    if !tab_args.is_empty() {
        if !ids.is_empty() {
            bail!("use either --tab groups or session ids, not both");
        }
        return tab_args
            .iter()
            .enumerate()
            .map(|(index, spec)| parse_tab_spec(spec, index + 1))
            .collect();
    }
    let ids = resolve_ids(pipe, ids).await?;
    Ok(vec![parse_tab_spec(&ids.join(","), 1)?])
}

/// Fresh snapshot for the picker. The control connection is a plain request
/// client, so this does not disturb the attached output streams.
async fn fetch_sessions(client: &mut Client) -> Result<Vec<SessionInfo>> {
    let response = client
        .request(request("session.list", json!({})))
        .await
        .context("poll session.list")?;
    serde_json::from_value(response).context("invalid session.list response")
}

fn set_notice(notice: &mut NoticeLog, text: impl Into<String>) {
    notice.push(text);
}

/// Mirror the picker's inventory footer into the notice history. Only changes
/// are appended; closing the picker clears the remembered text.
fn mirror_picker_notice(picker: &Option<Picker>, log: &mut NoticeLog, last: &mut Option<String>) {
    let current = picker
        .as_ref()
        .and_then(|active| active.inventory_notice.clone());
    match current {
        Some(text) => {
            if last.as_deref() != Some(text.as_str()) {
                log.push_from("picker", &text);
            }
            *last = Some(text);
        }
        None => *last = None,
    }
}

/// Re-pin the history cursor to the entry it was on, not to its position: a
/// new notice at the top (or a filter change) must not change the selection.
/// If the entry is gone, the cursor falls to the nearest visible one.
fn sync_history_cursor(
    log: &NoticeLog,
    query: &str,
    cursor: &mut usize,
    focus: &mut Option<NoticeEntry>,
) {
    let visible = history_visible(log.entries(), query);
    if visible.is_empty() {
        *cursor = 0;
        return;
    }
    if let Some(entry) = focus.as_ref() {
        if let Some(position) = visible
            .iter()
            .position(|&index| &log.entries()[index] == entry)
        {
            *cursor = position;
            return;
        }
    }
    *cursor = (*cursor).min(visible.len() - 1);
    *focus = Some(log.entries()[visible[*cursor]].clone());
}

/// One full-width row under the top bar for the ephemeral notice.
fn toast_rect(area: Rect) -> Option<Rect> {
    (area.height > 1).then(|| Rect::new(area.x, area.y.saturating_add(1), area.width, 1))
}

/// Toast text inside the one-column margins. Short text is untouched; long
/// text keeps its head (or its tail when it carries a route), like 0092.
fn toast_label(text: &str, width: u16) -> String {
    clip_tail(text, usize::from(width).saturating_sub(2))
}

/// Full toast row: one space, the bounded label and padding spaces, so every
/// cell of the yellow row is written and no glyph from the panel shows through.
fn toast_line(text: &str, width: u16) -> String {
    if width == 0 {
        return String::new();
    }
    if width == 1 {
        return " ".to_owned();
    }
    let inner = usize::from(width.saturating_sub(2));
    let label = toast_label(text, width);
    let padding = inner.saturating_sub(label.chars().count());
    format!(" {label}{} ", " ".repeat(padding))
}

/// The worktree name for a notice; the full route stays in `list` and `trace`.
fn worktree_name(worktree: &Path) -> String {
    worktree
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| "worktree".to_owned())
}

fn retire_notice(worktree: &Path) -> String {
    format!("retirada: {}", clip_tail(&worktree_name(worktree), 80))
}

/// One-line text for the right side of the top bar. Control characters are
/// flattened. A normal notice that does not fit keeps its beginning and ends
/// in `…`; a notice carrying a route keeps its tail and prepends `…`, because
/// the end of a route is what identifies it.
pub(crate) fn clip_tail(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let flat: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let count = flat.chars().count();
    if count <= width {
        return flat;
    }
    if !flat.contains('\\') && !flat.contains('/') {
        let mut head: String = flat.chars().take(width.saturating_sub(1)).collect();
        head.push('…');
        return head;
    }
    let keep = width.saturating_sub(1);
    let tail: String = flat.chars().skip(count.saturating_sub(keep)).collect();
    format!("…{tail}")
}

/// Collect one entry per panel of the active tab. Sequential by design: no
/// polling and no git work per frame.
fn collect_fan_entries(
    tree: &Workspaces,
    infos: &HashMap<String, SessionInfo>,
    tokens: &Tokens,
    mux_cwd: Option<&Path>,
) -> (Vec<FanEntry>, u128) {
    let started = Instant::now();
    let mut entries = Vec::new();
    for target in crate::fan::targets(tree, infos, tokens, &HashMap::new()) {
        let info = infos.get(&target.id);
        let dir = match info {
            Some(info) if info.delegated => info.worktree.clone(),
            Some(_) => mux_cwd.map(Path::to_path_buf),
            None => None,
        };
        let (view, problem) = if target.problem.is_some() {
            (None, target.problem)
        } else if let Some(dir) = &dir {
            if !dir.exists() {
                (None, Some("sin worktree".to_owned()))
            } else {
                let view = collect_diff(dir);
                let problem = view
                    .notes
                    .iter()
                    .any(|note| note.contains("repositorio git"))
                    .then(|| "no es un repositorio git".to_owned());
                (Some(view), problem)
            }
        } else {
            (None, Some("sin worktree".to_owned()))
        };
        entries.push(FanEntry {
            label: target.label,
            id: target.id,
            dir,
            view,
            problem,
        });
    }
    (entries, started.elapsed().as_millis())
}

pub fn fan_entry_label(
    id: &str,
    pane_label: &str,
    info: Option<&SessionInfo>,
    dir: Option<&Path>,
) -> String {
    crate::fan::entry_label(id, pane_label, info, dir)
}

/// Label used by trust notices and the pass prompt: the same one the title
/// uses, but without the level badge. Hidden tabs are searched too.
fn panel_notice_label(tree: &Workspaces, infos: &HashMap<String, SessionInfo>, id: &str) -> String {
    let meta = tree
        .workspaces
        .iter()
        .flat_map(|workspace| &workspace.tabs)
        .find_map(|tab| tab.state.panes.iter().find(|meta| meta.id == id));
    let Some(meta) = meta else {
        return id.chars().take(8).collect();
    };
    let info = infos.get(id);
    let dir = info
        .filter(|info| info.delegated)
        .and_then(|info| info.worktree.as_deref());
    fan_entry_label(id, &meta.label, info, dir)
}

/// Background loopback detection shared with `K`. The TUI only clones a
/// finished report under a short lock; it never waits for a socket.
struct DetectCache {
    report: Option<providers_detect::Report>,
    started: Option<Instant>,
    running: bool,
    /// Bumped whenever a finished probe changes the cache, so the open `K`
    /// overlay can refresh its `local:` lines without another `r`.
    revision: u64,
}

type DetectHandle = Arc<Mutex<DetectCache>>;

/// A result older than this is refreshed by `r`; the first `K` may still show it.
const DETECT_TTL: Duration = Duration::from_secs(30);

fn new_detect_cache() -> DetectHandle {
    Arc::new(Mutex::new(DetectCache {
        report: None,
        started: None,
        running: false,
        revision: 0,
    }))
}

/// Stores a finished probe and bumps the revision. A failed probe keeps the
/// previous report (and still wakes the overlay); without a previous report it
/// leaves the cache untouched.
fn store_report(state: &mut DetectCache, report: Option<providers_detect::Report>) -> bool {
    match report {
        Some(report) => {
            state.report = Some(report);
            state.revision += 1;
            true
        }
        None if state.report.is_some() => {
            state.revision += 1;
            true
        }
        None => false,
    }
}

/// Whether a probe is worth starting: nothing cached, older than `DETECT_TTL`
/// (`r` refreshes), and never two at once.
fn detect_due(state: &DetectCache) -> bool {
    if state.running {
        return false;
    }
    match (&state.report, state.started) {
        (None, _) => true,
        (Some(_), Some(started)) => started.elapsed() > DETECT_TTL,
        (Some(_), None) => true,
    }
}

/// Starts a probe in its own thread when there is no result yet or the last one
/// is older than `DETECT_TTL`. Returns immediately: no join and no I/O under
/// the lock, so the caller (the TUI loop) never waits for the network.
fn refresh_detect(cache: &DetectHandle, dir: &Path) {
    let mut state = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !detect_due(&state) {
        return;
    }
    state.running = true;
    let dir = dir.to_path_buf();
    let worker = Arc::clone(cache);
    drop(state);
    std::thread::spawn(move || {
        let report = providers_detect::detect(&dir).ok();
        let mut state = worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // An invalid providers.json keeps the last good report instead of
        // blanking the panel; `r` retries on demand.
        store_report(&mut state, report);
        state.started = Some(Instant::now());
        state.running = false;
    });
}

/// Cached `local:` lines plus the revision they belong to, read under one short
/// lock. Never probes: the overlay only renders what the worker stored.
fn detect_view(cache: &DetectHandle, width: usize) -> (u64, Vec<String>) {
    let state = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let lines = match &state.report {
        Some(report) => providers_detect::capability_lines(report, width),
        None => vec!["local: detectando…".to_owned()],
    };
    (state.revision, lines)
}

/// Re-read one panel's capabilities. `r` calls this again so the modes come
/// from the attached pane, never from a stale copy. Returns the declaration
/// lines only; the caller appends the `local:` block from the detection cache.
fn capabilities_snapshot(
    tree: &Workspaces,
    infos: &HashMap<String, SessionInfo>,
    tokens: &Tokens,
    panes: &[Pane],
    providers: &Result<Providers, String>,
    id: &str,
    width: usize,
) -> (
    String,
    String,
    Vec<CapabilityRow>,
    Vec<String>,
    Option<String>,
) {
    let declaration = capabilities::declaration_lines(&providers::status_of(providers, id), width);
    let fallback_label: String = id.chars().take(8).collect();
    let Some(index) = tree.tab().state.panes.iter().position(|meta| meta.id == id) else {
        return (
            fallback_label,
            "sin panel".to_owned(),
            Vec::new(),
            declaration,
            None,
        );
    };
    let meta = &tree.tab().state.panes[index];
    let label = fan_entry_label(id, &meta.label, infos.get(id), None);
    let Some(pane) = panes.get(index) else {
        return (label, "sin panel".to_owned(), Vec::new(), declaration, None);
    };
    let Some(info) = infos.get(id) else {
        return (label, "sin panel".to_owned(), Vec::new(), declaration, None);
    };
    if !info.alive {
        return (label, "sin panel".to_owned(), Vec::new(), declaration, None);
    }
    let dir = if info.delegated {
        info.worktree.as_deref()
    } else {
        None
    };
    let label = fan_entry_label(id, &meta.label, Some(info), dir);
    let agent = capabilities::detect_agent(&info.command);
    let rows = match capabilities::rows(
        Some(info),
        agent.as_deref(),
        Some(&pane.snapshot.modes),
        tokens.contains_key(id),
    ) {
        Ok(rows) => rows,
        Err(reason) => return (label, reason.to_owned(), Vec::new(), declaration, None),
    };
    (label, capabilities::header(info), rows, declaration, None)
}

fn diff_slot(state: &DiffState) -> Option<Slot> {
    let file = state.view.files.get(state.file)?;
    let row = file.lines.get(state.line)?;
    if file.status == DiffStatus::Binary || matches!(row.kind, DiffLine::Hunk | DiffLine::Meta) {
        return None;
    }
    Some(Slot {
        dir: state.view.dir.clone(),
        path: file.path.clone(),
        kind: row.kind,
        text: row.text.clone(),
        occurrence: annotation_notes::occurrence_at(file, state.line),
        index: state.line,
        file_line: row.line,
    })
}

/// `path:line` for the selected diff row, or the exact notice when the row is
/// Hunk/Meta/binary and therefore has no real number.
pub fn diff_line_ref(state: &DiffState) -> Result<String, &'static str> {
    let file = state
        .view
        .files
        .get(state.file)
        .ok_or("esta línea no tiene número")?;
    let row = file
        .lines
        .get(state.line)
        .ok_or("esta línea no tiene número")?;
    if file.status == DiffStatus::Binary
        || matches!(row.kind, DiffLine::Hunk | DiffLine::Meta)
        || row.line.is_none()
    {
        return Err("esta línea no tiene número");
    }
    Ok(annotation_notes::line_ref(&file.path, row.line))
}

#[allow(clippy::too_many_arguments)]
fn annotation_key(
    code: KeyCode,
    state: &DiffState,
    notes: &mut Annotations,
    editor: &mut Option<AnnotationEditor>,
    list: &mut bool,
    cursor: &mut usize,
    notice: &mut Option<String>,
    copy: &mut Option<String>,
    filter: &mut String,
    editing: &mut bool,
) -> bool {
    if let Some(mut current) = editor.take() {
        match code {
            KeyCode::Enter => match notes.put(current.slot.clone(), &current.text) {
                Ok(()) => *notice = Some("anotación guardada".to_owned()),
                Err(error) => {
                    current.error = Some(error.to_owned());
                    *notice = None;
                    *editor = Some(current);
                }
            },
            KeyCode::Esc => *notice = None,
            KeyCode::Backspace => {
                current.text.pop();
                current.error = None;
                *editor = Some(current);
            }
            KeyCode::Char(ch)
                if !ch.is_control()
                    && current.text.chars().count() < annotation_notes::MAX_NOTE_CHARS =>
            {
                current.text.push(ch);
                current.error = None;
                *editor = Some(current);
            }
            _ => *editor = Some(current),
        }
        return true;
    }
    if *list {
        let all = notes.of_dir(&state.view.dir);
        if *editing {
            let mut changed = false;
            match code {
                KeyCode::Enter => *editing = false,
                KeyCode::Esc => {
                    filter.clear();
                    *editing = false;
                    *cursor = 0;
                    changed = true;
                }
                KeyCode::Backspace => {
                    changed = filter.pop().is_some();
                }
                KeyCode::Char(ch)
                    if !ch.is_control() && !ch.is_whitespace() && filter.chars().count() < 64 =>
                {
                    filter.push(ch);
                    changed = true;
                }
                _ => {}
            }
            if changed {
                let items = annotation_notes::filter_annotations(&all, filter);
                *cursor = (*cursor).min(items.len().saturating_sub(1));
            }
            return true;
        }
        let items = annotation_notes::filter_annotations(&all, filter);
        match code {
            KeyCode::Esc => {
                *list = false;
                filter.clear();
                *editing = false;
                *cursor = 0;
                *notice = None;
            }
            KeyCode::Char('/') | KeyCode::Char('f') => {
                *editing = true;
                *notice = None;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                *cursor = (*cursor + 1).min(items.len().saturating_sub(1));
            }
            KeyCode::Char('k') | KeyCode::Up => {
                *cursor = cursor.saturating_sub(1);
            }
            KeyCode::Char('x') => {
                if let Some(annotation) = items.get(*cursor) {
                    let slot = Slot {
                        dir: annotation.dir.clone(),
                        path: annotation.path.clone(),
                        kind: annotation.kind,
                        text: annotation.text.clone(),
                        occurrence: annotation.occurrence,
                        index: annotation.index,
                        file_line: annotation.file_line,
                    };
                    notes.remove(&slot);
                    let remaining = notes.of_dir(&state.view.dir);
                    let items = annotation_notes::filter_annotations(&remaining, filter);
                    *cursor = (*cursor).min(items.len().saturating_sub(1));
                    *notice = Some("anotación borrada".to_owned());
                }
            }
            KeyCode::Char('y') => {
                if let Some(annotation) = items.get(*cursor) {
                    *copy = Some(annotation_notes::line_ref(
                        &annotation.path,
                        if annotation.stale {
                            None
                        } else {
                            annotation.file_line
                        },
                    ));
                }
            }
            _ => {}
        }
        return true;
    }
    match code {
        KeyCode::Char('A') => {
            *list = true;
            *cursor = 0;
            filter.clear();
            *editing = false;
            *notice = None;
            true
        }
        KeyCode::Char('a') => {
            let Some(file) = state.view.files.get(state.file) else {
                return true;
            };
            if file.status == DiffStatus::Binary {
                *notice = Some("anotar: un binario no tiene líneas".to_owned());
                return true;
            }
            let Some(row) = file.lines.get(state.line) else {
                return true;
            };
            if matches!(row.kind, DiffLine::Hunk | DiffLine::Meta) {
                *notice = Some("anotar: elegí una línea de contenido".to_owned());
                return true;
            }
            if let Some(slot) = diff_slot(state) {
                *editor = Some(AnnotationEditor {
                    slot,
                    text: String::new(),
                    error: None,
                });
                *notice = None;
            }
            true
        }
        KeyCode::Char('e') => {
            let Some(slot) = diff_slot(state) else {
                *notice = Some("anotar: elegí una línea de contenido".to_owned());
                return true;
            };
            match notes.get(&slot) {
                Some(annotation) => {
                    *editor = Some(AnnotationEditor {
                        slot,
                        text: annotation.note.clone(),
                        error: None,
                    });
                    *notice = None;
                }
                None => *notice = Some("anotar: no hay una nota en esta línea".to_owned()),
            }
            true
        }
        KeyCode::Char('x') => {
            let Some(slot) = diff_slot(state) else {
                *notice = Some("anotar: elegí una línea de contenido".to_owned());
                return true;
            };
            if notes.remove(&slot) {
                *notice = Some("anotación borrada".to_owned());
            } else {
                *notice = Some("anotar: no hay una nota en esta línea".to_owned());
            }
            true
        }
        _ => false,
    }
}

pub fn write_annotations(
    repo: &Path,
    profile_dir: &Path,
    view: &DiffView,
    panel: &PanelRef,
    notes: &Annotations,
) -> Result<PathBuf, String> {
    let text = annotation_notes::export(view, panel, notes)?;
    let dir = profile_dir.join("annotations");
    let id8: String = panel.id.chars().take(8).collect();
    let target = dir.join(format!("{id8}.md"));
    harpe_guard::require_safe(repo, &target, false).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let _ = harpe_guard::backup(&target).map_err(|error| error.to_string())?;
    let temporary = target.with_file_name(format!(".{id8}.harpe-tmp"));
    std::fs::write(&temporary, &text).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, &target).map_err(|error| error.to_string())?;
    Ok(target)
}

/// Session ids owning a panel in any workspace or tab. A blocked session
/// outside the mux must not page or leave a stale notice behind.
fn visible_ids(tree: &Workspaces) -> HashSet<String> {
    tree.workspaces
        .iter()
        .flat_map(|workspace| &workspace.tabs)
        .flat_map(|tab| &tab.state.panes)
        .map(|pane| pane.id.clone())
        .collect()
}

/// A delegated panel cannot be attached without its token. Drop it from the
/// picker and from every tab instead of letting `session.attach` fail later.
fn attachable(info: &SessionInfo, tokens: &Tokens) -> bool {
    info.alive && (!info.delegated || tokens.contains_key(&info.id))
}

/// Why an inbox row cannot be focused yet, using the same rules as `g`.
fn inbox_jump_problem(
    tree: &Workspaces,
    infos: &HashMap<String, SessionInfo>,
    tokens: &Tokens,
    id: &str,
) -> Option<&'static str> {
    let Some(info) = infos.get(id) else {
        return Some("sin panel");
    };
    if !info.alive {
        return Some("sesión cerrada");
    }
    if !attachable(info, tokens) {
        return Some("sin token");
    }
    if tree.locate_session(id).is_none() {
        return Some("sin panel");
    }
    None
}

/// Explain why the initial tree has no panels. Pure so the CLI can fail before
/// entering the alternate screen and the tests can cover each cause.
pub fn empty_tree_reason(
    requested: &[String],
    infos: &HashMap<String, SessionInfo>,
    tokens: &Tokens,
    restored: bool,
) -> String {
    if restored {
        return "el layout guardado no tiene sesiones vivas".to_owned();
    }
    let alive: Vec<&String> = requested
        .iter()
        .filter(|id| infos.get(*id).is_some_and(|info| info.alive))
        .collect();
    let dead: Vec<&String> = requested
        .iter()
        .filter(|id| !infos.get(*id).is_some_and(|info| info.alive))
        .collect();
    let untokened: Vec<&String> = alive
        .iter()
        .copied()
        .filter(|id| {
            infos
                .get(*id)
                .is_some_and(|info| info.delegated && !tokens.contains_key(*id))
        })
        .collect();

    let mut reason = if !untokened.is_empty() {
        "las sesiones delegadas necesitan --token ID=TOKEN".to_owned()
    } else if requested.is_empty() {
        "no hay sesiones vivas para el mux".to_owned()
    } else if alive.is_empty() {
        format!(
            "ninguna de las sesiones pedidas está viva: {} · crea una con scripts\\new.ps1",
            short_ids(&dead)
        )
    } else {
        "no hay sesiones vivas para el mux".to_owned()
    };
    if !untokened.is_empty() && !dead.is_empty() {
        reason.push_str(&format!(" · {} omitidas", dead.len()));
    }
    bound_reason(&reason, 160)
}

fn short_ids(ids: &[&String]) -> String {
    let shown: Vec<String> = ids
        .iter()
        .take(3)
        .map(|id| id.chars().take(8).collect())
        .collect();
    let mut text = shown.join(", ");
    if ids.len() > 3 {
        text.push_str(", …");
    }
    text
}

fn bound_reason(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(max.saturating_sub(1)).collect();
    clipped.push('…');
    clipped
}

/// In-flight panic guard: the tree was pruned to nothing, so leave with an
/// error instead of letting `tab()` index empty vectors. The sidecar is
/// flushed first, so the last state is not lost on this exit either.
fn empty_tree_exit(
    notice: &mut NoticeLog,
    profile_dir: &Path,
    tree: &Workspaces,
    infos: &std::collections::HashMap<String, harpe_server::session::SessionInfo>,
    previously_live: &std::collections::HashSet<String>,
) -> Result<()> {
    flush_last(profile_dir, tree, infos, previously_live);
    set_notice(notice, "no queda ningún panel; saliendo");
    bail!("no queda ningún panel; saliendo")
}

/// How many panels the initial prune removed and why. Dead panels and
/// delegated panels without a token are different messages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    pub dead: usize,
    pub untokened: usize,
}

impl Pruned {
    pub fn total(self) -> usize {
        self.dead + self.untokened
    }
}

/// One notice for the initial prune, never calling a dead panel delegated.
pub fn prune_notice(pruned: Pruned) -> String {
    fn count(n: usize, one: &str, many: &str) -> String {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    }
    match (pruned.dead, pruned.untokened) {
        (0, untokened) => format!(
            "{}: {}",
            count(
                untokened,
                "panel delegado sin token",
                "paneles delegados sin token"
            ),
            if untokened == 1 {
                "omitido"
            } else {
                "omitidos"
            }
        ),
        (dead, 0) => format!(
            "{}: {}",
            count(dead, "panel ya no vivo", "paneles ya no vivos"),
            if dead == 1 { "omitido" } else { "omitidos" }
        ),
        (dead, untokened) => format!(
            "{} ({dead} ya no vivos, {untokened} sin token)",
            count(dead + untokened, "panel omitido", "paneles omitidos")
        ),
    }
}

/// Prune unattachable panels while keeping each tab's focus in range.
fn prune_unattachable(
    tree: &mut Workspaces,
    infos: &HashMap<String, SessionInfo>,
    tokens: &Tokens,
) -> Pruned {
    let mut pruned = Pruned::default();
    for workspace in &mut tree.workspaces {
        for tab in &mut workspace.tabs {
            tab.state.panes.retain(|meta| match infos.get(&meta.id) {
                Some(info) if info.alive && (!info.delegated || tokens.contains_key(&meta.id)) => {
                    true
                }
                Some(info) if info.alive => {
                    pruned.untokened += 1;
                    false
                }
                _ => {
                    pruned.dead += 1;
                    false
                }
            });
            if tab.state.focused >= tab.state.panes.len() {
                tab.state.focused = tab.state.panes.len().saturating_sub(1);
            }
        }
    }
    pruned
}

/// Gate one user event. A delegated panel with a token asks once and drops the
/// triggering keystroke; without a token it was pruned before attach.
fn gate_input(
    trust: &mut PanelTrust,
    id: &str,
    tokens: &Tokens,
    pending: &mut Option<String>,
    notice: &mut NoticeLog,
    now: Instant,
    payload: Payload<'_>,
) -> bool {
    match trust.decision(id, tokens.contains_key(id), now, payload) {
        InputDecision::Allow => true,
        InputDecision::Confirm => {
            *pending = Some(id.to_owned());
            false
        }
        InputDecision::NoToken => {
            set_notice(notice, "panel delegado sin token");
            false
        }
    }
}

/// Shift+PageUp/Down scrolls the local emulator only, so it never needs a
/// foreign-panel confirmation.
fn key_reaches_pty(key: KeyEvent, pane: &Pane) -> bool {
    let modes = pane.snapshot.modes;
    if key.modifiers.contains(KeyModifiers::SHIFT)
        && !modes.alt_screen
        && matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
    {
        return false;
    }
    !key_to_bytes(key, modes).is_empty()
}

/// Small centred overlay for the foreign-panel question.
fn confirm_rect(area: Rect) -> Rect {
    let width = area.width.min(64);
    let height = area.height.min(5);
    Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    )
}

/// Decides the next mode for `Prefijo+f`. Turning the flow off remembers the
/// panel's previous mode for this session; turning it back on restores that
/// mode, not always the inherited project profile.
fn toggle_panel_mode(
    config: &ProfileConfig,
    id: &str,
    remembered: Option<PanelMode>,
) -> (PanelMode, Option<PanelMode>) {
    if config.plan(Some(id)).enabled {
        let previous = config.panels.get(id).copied().unwrap_or(PanelMode::Inherit);
        (PanelMode::Off, Some(previous))
    } else {
        (remembered.unwrap_or(PanelMode::Inherit), None)
    }
}

/// Persist one panel override through the path guardrail. The in-memory config
/// is rolled back if the write fails, so the title bar never lies.
fn save_panel_mode(
    config: &mut ProfileConfig,
    dir: &Path,
    id: &str,
    mode: PanelMode,
) -> Result<String> {
    let previous = config.panels.get(id).copied();
    config.set_panel(id, mode);
    let relative = panel_path(dir);
    let repo = std::env::current_dir()?;
    let check = harpe_guard::require_safe(&repo, &relative, false)?;
    let result = (|| -> Result<()> {
        let _backup = harpe_guard::backup(&check.path)?;
        config.write(dir)?;
        Ok(())
    })();
    if let Err(error) = result {
        match previous {
            Some(mode) => {
                config.panels.insert(id.to_owned(), mode);
            }
            None => {
                config.panels.remove(id);
            }
        }
        return Err(error);
    }
    Ok(config.plan(Some(id)).label())
}

/// In-progress border drag. The sizes are frozen when the threshold is crossed
/// so repeated drag events stay anchored to the same geometry.
struct Resize {
    divider: Divider,
    start: (u16, u16),
    active: bool,
    sizes: Option<Vec<u16>>,
}

/// Persist the client-side layout, ratios and sidecar through the same
/// guardrail used by profiles. The files hold session ids, names, focus, cwd and
/// command: no tokens or content. A failure in ratios or the sidecar does not
/// discard the layout that was already written; the notice says which part
/// failed.
fn save_layout(
    repo: &Path,
    dir: &Path,
    tree: &Workspaces,
    infos: &std::collections::HashMap<String, harpe_server::session::SessionInfo>,
    saved_at: u64,
) -> Result<String> {
    {
        let relative = layout_store::path(dir);
        let check = harpe_guard::require_safe(repo, &relative, false)?;
        let _backup = harpe_guard::backup(&check.path)?;
        layout_store::write(dir, &layout_store::capture(tree))?;
    }
    let mut text = "layout guardado".to_owned();
    if let Err(error) = save_ratios(repo, dir, tree) {
        text.push_str(&format!("; ratios no: {}", error.root_cause()));
    }
    match save_last(repo, dir, tree, infos, saved_at) {
        Ok((kept, 0)) => text.push_str(&format!("; reabrir: {kept} sesiones")),
        Ok((_, omitted)) => text.push_str(&format!("; reabrir: {omitted} sin guardar")),
        Err(error) => text.push_str(&format!("; reabrir no: {}", error.root_cause())),
    }
    Ok(text)
}

/// The sidecar of live human sessions that `Prefijo+o` and the web can reopen.
/// It goes through the guardrail and keeps one backup, like the layout.
fn save_last(
    repo: &Path,
    dir: &Path,
    tree: &Workspaces,
    infos: &std::collections::HashMap<String, harpe_server::session::SessionInfo>,
    saved_at: u64,
) -> Result<(usize, usize)> {
    let relative = mux_last::path(dir);
    let check = harpe_guard::require_safe(repo, &relative, false)?;
    let _backup = harpe_guard::backup(&check.path)?;
    let (file, omitted) = mux_last::capture(tree, infos, saved_at);
    let kept = file.sessions.len();
    mux_last::write(dir, &file)?;
    Ok((kept, omitted))
}

fn save_ratios(repo: &Path, dir: &Path, tree: &Workspaces) -> Result<PathBuf> {
    let relative = ratios_store::path(dir);
    let check = harpe_guard::require_safe(repo, &relative, false)?;
    let _backup = harpe_guard::backup(&check.path)?;
    ratios_store::write(dir, &ratios_store::capture(tree))
}

/// The silent autosave: only the sidecar, fused with the file it replaces so a
/// closed session survives its TTL. The guard and one backup are the manual
/// save's; the caller swallows a failure, the mux never stops for it.
fn autosave_last(
    repo: &Path,
    dir: &Path,
    tree: &Workspaces,
    infos: &std::collections::HashMap<String, harpe_server::session::SessionInfo>,
    previously_live: &std::collections::HashSet<String>,
    saved_at: u64,
) -> Result<()> {
    let relative = mux_last::path(dir);
    let check = harpe_guard::require_safe(repo, &relative, false)?;
    let _backup = harpe_guard::backup(&check.path)?;
    let (live, _) = mux_last::capture(tree, infos, saved_at);
    let previous = mux_last::load(dir);
    let (sessions, _) = mux_last::merge(&previous, live.sessions, previously_live, saved_at);
    mux_last::write(
        dir,
        &mux_last::LastFile {
            schema: mux_last::SCHEMA.to_owned(),
            sessions,
        },
    )?;
    Ok(())
}

/// Flush the sidecar before a path that leaves the mux. Silent: an unwritable
/// profile never turns into a crash.
fn flush_last(
    profile_dir: &Path,
    tree: &Workspaces,
    infos: &std::collections::HashMap<String, harpe_server::session::SessionInfo>,
    previously_live: &std::collections::HashSet<String>,
) {
    if let Ok(repo) = std::env::current_dir() {
        let _ = autosave_last(
            repo.as_path(),
            profile_dir,
            tree,
            infos,
            previously_live,
            mux_last::now_secs(),
        );
    }
}

/// Compact deterministic step for a pane title. Tmux-pure mode drops it along
/// with the detector icon; it is named here, never executed.
pub fn step_marker(plain: bool, step: Option<NextKind>) -> String {
    if plain {
        return String::new();
    }
    step.map_or_else(String::new, |kind| format!(" p:{}", kind.label()))
}

/// Search marker for a pane title. It follows the pane that owns the search,
/// not the detector: a match count is view geometry and stays visible in
/// `--plain`. An empty query draws no marker.
pub fn search_marker(owner: &str, selected: Option<&str>, state: &SearchState) -> String {
    if selected != Some(owner) || state.query.is_empty() {
        return String::new();
    }
    format!(" {}", state.marker())
}

/// Compact annotation count for a pane title. `High` counts only `alto` and
/// `medio`; the marker still follows `plain` and the per-panel profile, and
/// notes and file names never reach the border.
pub fn annotation_marker_severity(
    plain: bool,
    status: Option<&AnnotationStatus>,
    severity: AnnotationSeverity,
) -> String {
    if plain {
        return String::new();
    }
    status.map_or_else(String::new, |status| {
        annotation_marker_for(status, severity)
    })
}

/// Default pane marker: every finding counts, as in the agent sidebar.
pub fn annotation_marker(plain: bool, status: Option<&AnnotationStatus>) -> String {
    annotation_marker_severity(plain, status, AnnotationSeverity::All)
}

/// Answer to the paste gate. Only an explicit yes writes to the pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmAnswer {
    Yes,
    No,
}

/// The mux gate uses the same answer for a foreign panel and for a pasted
/// prompt. Kept pure so the destructive choice is testable without a terminal.
pub fn confirm_answer(key: KeyEvent) -> ConfirmAnswer {
    match key.code {
        KeyCode::Char('y' | 'Y') | KeyCode::Enter => ConfirmAnswer::Yes,
        _ => ConfirmAnswer::No,
    }
}

/// Flatten the multi-line report into one pasteable line. An unbracketed paste
/// would otherwise turn each newline into a submitted turn; this keeps the
/// same words while guaranteeing that no Enter reaches the child.
pub fn flatten_for_paste(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Characters of the block shown in the paste gate before the person answers.
pub const PREVIEW_MAX_CHARS: usize = 52;

/// Bounded view of the prompt waiting for confirmation. The excerpt comes from
/// the flattened text (the bytes that will actually reach the panel), while the
/// counts describe the full composed block. No note, path or hash beyond the
/// cap can cross into the modal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptPreview {
    pub excerpt: String,
    pub truncated: bool,
    pub lines: usize,
    pub bytes: usize,
    pub pasted_bytes: usize,
}

/// Build the preview from the original block and its flattened form. Kept pure
/// so the gate is testable without a terminal, a daemon or a model call.
pub fn prompt_preview(source: &str, flat: &str) -> PromptPreview {
    let mut chars = flat.chars();
    let mut excerpt: String = chars.by_ref().take(PREVIEW_MAX_CHARS).collect();
    let truncated = chars.next().is_some();
    if truncated {
        excerpt = excerpt.trim_end().to_owned();
        excerpt.push('…');
    }
    PromptPreview {
        excerpt,
        truncated,
        lines: source.lines().count(),
        bytes: source.len(),
        pasted_bytes: flat.len(),
    }
}

/// What the gate is holding while it waits for `y/N`. Only memory: nothing is
/// persisted and the profile label is frozen at compose time.
struct PendingPrompt {
    text: String,
    preview: PromptPreview,
    profile: String,
}

/// Native notification state, boxed so the mux future does not grow its stack
/// frame: in debug builds it is already close to the main thread limit.
struct NativeNotifications {
    notifier: Notifier,
    pending: Vec<DecisionNotice>,
}

/// The fan comparison overlay: one collected entry per panel and the optional
/// diff of the selected one.
struct FanCompareState {
    entries: Vec<FanEntry>,
    rows: Vec<FanRow>,
    summary: String,
    cursor: usize,
    elapsed_ms: u128,
    diff: Option<DiffState>,
    diff_notice: Option<String>,
}

struct QueueUi {
    id: String,
    label: String,
    editor: message::Editor,
    list: bool,
    cursor: usize,
    confirm: Option<u64>,
    editing_id: Option<u64>,
}

struct BroadcastUi {
    targets: Vec<FanTarget>,
    editor: message::Editor,
    pending: Option<(String, Vec<String>)>,
    notice: Option<String>,
}

struct InboxUi {
    rows: Vec<InboxRow>,
    cursor: usize,
}

/// The modal flow overlay. It reads the steps of the last poll; `r` rebuilds
/// this snapshot from a fresh synchronous observation.
struct FlowUi {
    rows: Vec<flow::Row>,
    cursor: usize,
    inputs: HashMap<String, WorkflowInputs>,
    notice: Option<String>,
}

impl FlowUi {
    fn selected(&self) -> Option<&flow::Row> {
        self.rows.get(self.cursor)
    }

    fn clamp(&mut self) {
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
    }
}

#[allow(clippy::too_many_arguments)]
fn build_flow(
    dir: &Path,
    tree: &Workspaces,
    infos: &HashMap<String, SessionInfo>,
    steps: &HashMap<String, NextStep>,
    config: Option<&ProfileConfig>,
    reviews: &mut PanelReview,
    providers: &Result<Providers, String>,
    mux_cwd: &Path,
    now: Instant,
) -> FlowUi {
    let (base, evidence) = observe_with_status(dir);
    let (workflow, workflow_error) = harpe_workflow::Config::load(dir);
    let fallback = ProfileConfig::default();
    let mut review_map = HashMap::new();
    for pane in &tree.tab().state.panes {
        let plan = config.unwrap_or(&fallback).plan(Some(pane.id.as_str()));
        if !plan.review_required {
            continue;
        }
        let Some(info) = infos.get(&pane.id) else {
            continue;
        };
        if !info.alive {
            continue;
        }
        let Some(repo) = panel_repo(Some(info), mux_cwd) else {
            continue;
        };
        if let ReviewStatus::Ready(view) = reviews.current(&repo, dir, now, true) {
            let candidate = view.candidate.clone();
            review_map.insert(
                pane.id.clone(),
                flow::ReviewRow {
                    ack: rdd::read_ack(dir, &candidate).is_some(),
                    frozen: rdd::read_freeze(dir, &candidate).is_ok(),
                    candidate,
                    level: view.level,
                    lenses: view.lenses,
                },
            );
        }
    }
    let mut rows = flow::rows(tree, infos, steps, &review_map, config);
    let (browser_summaries, _) = crate::browser::evidence::summaries(dir);
    for row in &mut rows {
        let plan = config.unwrap_or(&fallback).plan(Some(row.id.as_str()));
        row.browser = flow::browser_row(
            &browser_summaries,
            plan.review_required,
            row.review.as_ref().map(|review| review.candidate.as_str()),
        );
    }
    let empty = Providers::empty();
    let loaded = providers.as_ref().unwrap_or(&empty);
    let routings = rows
        .iter()
        .filter_map(|row| {
            let plan = config.unwrap_or(&fallback).plan(Some(row.id.as_str()));
            if !plan.enabled {
                return None;
            }
            let worktree = infos.get(&row.id).and_then(|info| info.worktree.as_deref());
            let size = match worktree {
                Some(worktree) => routing::size_for_worktree(dir, worktree),
                None => routing::size_from_project(dir),
            };
            let level = row.review.as_ref().map(|review| review.level);
            Some((row.id.clone(), routing::plan(level, size, loaded, &row.id)))
        })
        .collect();
    flow::attach_routing(&mut rows, routings);
    flow::attach_evidence(&mut rows, evidence.as_deref());
    let inputs = rows
        .iter()
        .map(|row| {
            let plan = config.unwrap_or(&fallback).plan(Some(row.id.as_str()));
            let mut filtered = filter_for_plan(&base, &plan);
            filtered.review_on = plan.review_required;
            filtered.ack_required = workflow.gates.ack_required;
            if let Some(review) = &row.review {
                bind_receipt(&mut filtered, dir, &review.candidate);
            }
            (row.id.clone(), filtered)
        })
        .collect();
    FlowUi {
        rows,
        cursor: 0,
        inputs,
        notice: workflow_error.map(|error| format!("workflow.json: {error}")),
    }
}

#[allow(clippy::too_many_arguments)]
fn refresh_flow(
    ui: &mut FlowUi,
    dir: &Path,
    tree: &Workspaces,
    infos: &HashMap<String, SessionInfo>,
    steps: &HashMap<String, NextStep>,
    config: Option<&ProfileConfig>,
    reviews: &mut PanelReview,
    providers: &Result<Providers, String>,
    mux_cwd: &Path,
    now: Instant,
) {
    let cursor = ui.cursor;
    *ui = build_flow(
        dir, tree, infos, steps, config, reviews, providers, mux_cwd, now,
    );
    ui.cursor = cursor;
    ui.clamp();
}

/// Centred modal that leaves the top bar and the yellow notice row uncovered.
fn flow_rect(area: Rect) -> Rect {
    let width = area.width.min(88);
    let available = area.height.saturating_sub(2);
    let height = available.min(20);
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + 2 + available.saturating_sub(height) / 2;
    Rect::new(x, y, width, height)
}

struct CapabilitiesUi {
    id: Option<String>,
    label: String,
    header: String,
    rows: Vec<CapabilityRow>,
    /// Declaration plus `local:` lines, ready to draw.
    declaration: Vec<String>,
    /// Declaration without `local:` lines; the overlay rebuilds from here.
    base: Vec<String>,
    /// Width the lines were built for.
    width: usize,
    /// Last detection revision drawn; a newer one refreshes without `r`.
    seen_revision: u64,
    notice: Option<String>,
}

impl CapabilitiesUi {
    /// Rebuilds the `local:` lines when the background probe stored a new
    /// report. One short lock, no I/O and no join: the render never waits.
    /// Returns whether the drawn lines changed.
    fn refresh_detection(&mut self, cache: &DetectHandle) -> bool {
        let (revision, local) = detect_view(cache, self.width);
        if revision == self.seen_revision {
            return false;
        }
        let mut declaration = self.base.clone();
        declaration.extend(local);
        self.declaration = declaration;
        self.seen_revision = revision;
        true
    }
}

/// Lines visible at once in the output filter; independent of the terminal
/// height so `j`/`G` stay predictable.
const OUTPUT_PAGE: usize = 14;

struct OutputUi {
    id: Option<String>,
    label: String,
    window: Window,
    filtered: String,
    stats: Stats,
    filtered_mode: bool,
    scroll: usize,
    notice: Option<String>,
    dead: bool,
    search_query: String,
    matches: Vec<usize>,
    search_cursor: usize,
    editing_search: bool,
}

impl OutputUi {
    fn line_count(&self) -> usize {
        if self.filtered_mode {
            self.filtered.lines().count()
        } else {
            self.window.lines.len()
        }
    }

    fn lines(&self) -> Vec<String> {
        if self.filtered_mode {
            self.filtered.lines().map(str::to_owned).collect()
        } else {
            self.window.lines.clone()
        }
    }

    fn clamp_scroll(&mut self) {
        self.scroll = self
            .scroll
            .min(self.line_count().saturating_sub(OUTPUT_PAGE));
    }

    fn recompute_search(&mut self) {
        self.matches = output::find_matches(&self.window.lines, &self.search_query);
        self.search_cursor = self.search_cursor.min(self.matches.len().saturating_sub(1));
    }
}

fn output_options(area: Rect) -> output::Options {
    output::Options {
        max_cols: usize::from(help_rect(area, 18).width.saturating_sub(2)),
        ..output::Options::default()
    }
}

/// Index of the zoom target in the active tab, if it still exists.
pub fn zoom_index(tree: &Workspaces, zoom: &Option<String>) -> Option<usize> {
    zoom.as_ref().and_then(|id| {
        tree.tab()
            .state
            .panes
            .iter()
            .position(|meta| &meta.id == id)
    })
}

/// Toggle zoom for one panel id.
pub fn toggle_zoom(zoom: &mut Option<String>, id: &str) {
    if zoom.as_deref() == Some(id) {
        *zoom = None;
    } else {
        *zoom = Some(id.to_owned());
    }
}

/// A zoom survives only while its pane stays in the active tab and keeps the
/// focus. Tab changes, focus changes and removals drop it.
pub fn prune_zoom(tree: &Workspaces, zoom: &mut Option<String>) {
    let focused = tree
        .tab()
        .state
        .panes
        .get(tree.tab().state.focused)
        .map(|meta| meta.id.as_str());
    if zoom.as_deref() != focused {
        *zoom = None;
        return;
    }
    if zoom_index(tree, zoom).is_none() {
        *zoom = None;
    }
}

const CROSS_PAGE: usize = 12;

struct CrossSearchUi {
    query: String,
    report: Report,
    /// Actual tab pane index for each searched panel, in tab order.
    indices: Vec<usize>,
    history: Vec<usize>,
    cursor: usize,
    scroll: usize,
    notice: Option<String>,
}

fn cross_search_build(
    tree: &Workspaces,
    infos: &HashMap<String, SessionInfo>,
    panes: &[Pane],
    query: &str,
) -> (Report, Vec<usize>, Vec<usize>) {
    let mut searched: Vec<(String, &Emulator)> = Vec::new();
    let mut indices = Vec::new();
    let mut history = Vec::new();
    for (index, meta) in tree.tab().state.panes.iter().enumerate() {
        let Some(pane) = panes.get(index) else {
            continue;
        };
        if infos.get(&meta.id).is_none_or(|info| !info.alive) {
            continue;
        }
        searched.push((panel_notice_label(tree, infos, &meta.id), &pane.emu));
        indices.push(index);
        history.push(pane.snapshot.scrollback.total_lines);
    }
    let report = cross_search::collect(&searched, query, 200);
    (report, indices, history)
}

/// Rows of the grouped list. `Some(hit)` is a selectable hit; `None` is a
/// panel heading.
fn cross_rows(ui: &CrossSearchUi) -> Vec<(Option<usize>, String)> {
    let mut rows = Vec::new();
    let mut current: Option<&str> = None;
    for (index, hit) in ui.report.hits.iter().enumerate() {
        if current != Some(hit.label.as_str()) {
            rows.push((None, hit.label.clone()));
            current = Some(hit.label.as_str());
        }
        let history = ui.history.get(hit.panel).copied().unwrap_or(0);
        rows.push((
            Some(index),
            format!(
                "  línea {} · {}",
                cross_search::display_line(hit.line, history),
                hit.text
            ),
        ));
    }
    rows
}

fn cross_keep_cursor_visible(ui: &mut CrossSearchUi) {
    let rows = cross_rows(ui);
    let Some(row) = rows.iter().position(|(hit, _)| *hit == Some(ui.cursor)) else {
        ui.scroll = 0;
        return;
    };
    if row < ui.scroll {
        ui.scroll = row;
    } else if row >= ui.scroll + CROSS_PAGE {
        ui.scroll = row + 1 - CROSS_PAGE;
    }
}

/// Re-read the attached pane. A dead panel keeps its last frame untouched.
fn refresh_output(
    ui: &mut OutputUi,
    tree: &Workspaces,
    infos: &HashMap<String, SessionInfo>,
    panes: &[Pane],
    area: Rect,
) {
    let Some(id) = ui.id.as_deref() else {
        return;
    };
    if ui.dead {
        return;
    }
    let Some(index) = tree.tab().state.panes.iter().position(|meta| meta.id == id) else {
        ui.dead = true;
        ui.label = output::NO_SESSION.to_owned();
        return;
    };
    let Some(pane) = panes.get(index) else {
        ui.dead = true;
        ui.label = output::NO_SESSION.to_owned();
        return;
    };
    if infos.get(id).is_none_or(|info| !info.alive) {
        ui.dead = true;
        ui.label = output::NO_SESSION.to_owned();
        return;
    }
    ui.window = output::tail(
        &pane.emu,
        pane.snapshot.rows,
        pane.snapshot.scrollback.total_lines,
        output::MAX_WINDOW_LINES,
        output::MAX_WINDOW_BYTES,
    );
    let (filtered, stats) = output::filter(&ui.window.lines.join("\n"), &output_options(area));
    ui.filtered = filtered;
    ui.stats = stats;
    ui.notice = ui.window.truncated.then(|| {
        format!(
            "ventana: {} de {} líneas",
            ui.window.lines.len(),
            pane.snapshot.scrollback.total_lines + usize::from(pane.snapshot.rows)
        )
    });
    ui.recompute_search();
    ui.clamp_scroll();
}

/// Whether at least one panel still shows the review piece, including its
/// annotations. A project `minimo` can be overridden per panel.
fn annotations_enabled(config: Option<&ProfileConfig>) -> bool {
    match config {
        Some(config) => {
            config.plan(None).review_required
                || config
                    .panels
                    .keys()
                    .any(|id| config.plan(Some(id)).review_required)
        }
        None => true,
    }
}

/// Filter one shared annotation observation through each panel's profile.
fn annotations_for(
    status: &AnnotationStatus,
    infos: &HashMap<String, SessionInfo>,
    config: Option<&ProfileConfig>,
) -> HashMap<String, AnnotationStatus> {
    let fallback = ProfileConfig::default();
    infos
        .keys()
        .map(|id| {
            let plan = config.unwrap_or(&fallback).plan(Some(id));
            (
                id.clone(),
                if plan.review_required {
                    status.clone()
                } else {
                    AnnotationStatus::Off
                },
            )
        })
        .collect()
}

/// Compact delegation count for a pane title. It follows `plain` and the
/// per-panel profile; notes, tokens and worktree paths never reach the border.
pub fn trace_marker(plain: bool, status: Option<&TraceStatus>) -> String {
    if plain {
        return String::new();
    }
    status.map_or_else(String::new, trace_marker_for)
}

/// Whether at least one panel still shows file-derived notices, including the
/// delegation trace. A project `minimo` can be overridden per panel.
fn trace_enabled(config: Option<&ProfileConfig>) -> bool {
    match config {
        Some(config) => {
            config.plan(None).notices
                || config.panels.keys().any(|id| config.plan(Some(id)).notices)
        }
        None => true,
    }
}

/// Filter one shared trace observation through each panel's profile.
fn trace_for(
    status: &TraceStatus,
    infos: &HashMap<String, SessionInfo>,
    config: Option<&ProfileConfig>,
) -> HashMap<String, TraceStatus> {
    let fallback = ProfileConfig::default();
    infos
        .keys()
        .map(|id| {
            let plan = config.unwrap_or(&fallback).plan(Some(id));
            (
                id.clone(),
                if plan.notices {
                    status.clone()
                } else {
                    TraceStatus::Off
                },
            )
        })
        .collect()
}

/// Derive the one valid step per panel from shared file observations, each
/// panel's detector state and its effective profile. Nothing is executed.
#[allow(clippy::too_many_arguments)]
pub fn steps_for(
    dir: &Path,
    tree: &Workspaces,
    infos: &HashMap<String, SessionInfo>,
    config: Option<&ProfileConfig>,
    previous: &HashMap<String, NextStep>,
    reviews: &mut PanelReview,
    mux_cwd: &Path,
    now: Instant,
) -> HashMap<String, NextStep> {
    let (base, _) = observe_with_status(dir);
    let (workflow, _) = harpe_workflow::Config::load(dir);
    let fallback = ProfileConfig::default();
    let active: HashSet<&str> = tree
        .tab()
        .state
        .panes
        .iter()
        .map(|pane| pane.id.as_str())
        .collect();
    // Start from the last known steps: ids the daemon no longer lists keep the
    // step they had, so a closed pane is not mistaken for a missing session.
    let mut steps = previous.clone();
    for (id, info) in infos {
        let plan = config.unwrap_or(&fallback).plan(Some(id));
        // An off profile has no step anywhere, including the title.
        if !plan.enabled {
            steps.remove(id);
            continue;
        }
        // A dead detector must not produce a new step: keep the last one.
        if !info.alive && steps.contains_key(id) {
            continue;
        }
        let mut inputs = filter_for_plan(&base, &plan);
        inputs.agent_state = info.state.clone();
        inputs.ack_required = workflow.gates.ack_required;
        if info.alive && active.contains(id.as_str()) && plan.review_required {
            inputs.review_on = true;
            if let Some(repo) = panel_repo(Some(info), mux_cwd) {
                if let ReviewStatus::Ready(view) = reviews.current(&repo, dir, now, true) {
                    inputs.current_candidate = Some(view.candidate.clone());
                    bind_receipt(&mut inputs, dir, &view.candidate);
                    inputs.ack = rdd::read_ack(dir, &view.candidate).is_some();
                }
            }
        } else {
            // Hidden tabs and dead panels do not require an ack.
            inputs.review_on = false;
            inputs.current_candidate = None;
            inputs.ack = false;
        }
        steps.insert(id.clone(), harpe_workflow::next_with(&inputs, &workflow));
    }
    steps
}

/// Evidence carried by picker rows only. It is assembled when the picker opens
/// from the same profile-filtered observations the panel titles use, so a
/// per-second poll never pays for an extra git diff.
#[derive(Default)]
struct PickerFilterEvidence {
    steps: HashMap<String, NextStep>,
    workflows: HashMap<String, WorkflowState>,
    review: HashMap<String, ReviewStatus>,
    annotations: HashMap<String, AnnotationStatus>,
    trace: HashMap<String, TraceStatus>,
}

#[allow(clippy::too_many_arguments)]
fn picker_evidence(
    dir: &Path,
    sessions: &[SessionInfo],
    config: Option<&ProfileConfig>,
    steps: &HashMap<String, NextStep>,
    annotations: &HashMap<String, AnnotationStatus>,
    trace: &HashMap<String, TraceStatus>,
) -> PickerFilterEvidence {
    let base = observe(dir);
    let fallback = ProfileConfig::default();
    let repo = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let review = observe_review(&repo, dir);
    let mut evidence = PickerFilterEvidence {
        steps: steps.clone(),
        workflows: HashMap::new(),
        review: HashMap::new(),
        annotations: annotations.clone(),
        trace: trace.clone(),
    };
    for info in sessions {
        let id = &info.id;
        let plan = config.unwrap_or(&fallback).plan(Some(id));
        let mut inputs = base.clone();
        inputs.agent_state = info.state.clone();
        evidence.workflows.insert(
            id.clone(),
            derive_workflow(&filter_for_plan(&inputs, &plan)).state,
        );
        evidence.review.insert(
            id.clone(),
            if plan.review_required {
                review.clone()
            } else {
                ReviewStatus::Off
            },
        );
    }
    evidence
}

/// Compose the bounded prompt for one panel on demand. It reuses the cached,
/// profile-filtered trace and annotation observations where possible, freezes a
/// fresh review candidate for the text, and never writes or executes anything.
pub fn pane_prompt(
    dir: &Path,
    id: &str,
    infos: &HashMap<String, SessionInfo>,
    config: Option<&ProfileConfig>,
    trace: Option<&TraceStatus>,
    mux_cwd: &Path,
) -> String {
    let fallback = ProfileConfig::default();
    let plan = config.unwrap_or(&fallback).plan(Some(id));
    let mut inputs = observe_for(dir, &plan);
    inputs.agent_state = infos
        .get(id)
        .map(|info| info.state.clone())
        .unwrap_or_default();
    let step = next_workflow(&inputs);
    let value = match harpe_delegate::value(dir) {
        Ok(report) => delegation_summary(&report),
        Err(_) => DelegationSummary::default(),
    };
    let annotations = if plan.review_required {
        let repo = panel_repo(infos.get(id), mux_cwd).unwrap_or_else(|| PathBuf::from("."));
        let candidate = match observe_review(&repo, dir) {
            ReviewStatus::Ready(view) => Some(view.candidate.clone()),
            _ => None,
        };
        observe_annotations(dir, candidate.as_deref())
    } else {
        AnnotationStatus::Off
    };
    let trace = trace.cloned().unwrap_or(TraceStatus::Off);
    compose_prompt(&step, &value, &annotations, &trace, &plan.label()).prompt
}

/// Short flow label for a pane title: profile plus the bytes it would read.
fn flow_label(config: Option<&ProfileConfig>, cost: &CostReport, id: &str) -> String {
    let Some(config) = config else {
        return "error".to_owned();
    };
    let plan = config.plan(Some(id));
    if plan.enabled {
        format!(
            "{} {}",
            plan.label(),
            harpe_profile::format_bytes(plan.enabled_bytes(cost))
        )
    } else {
        "off".to_owned()
    }
}

#[allow(clippy::too_many_arguments)]
fn picker_entries(
    sessions: &[SessionInfo],
    plain: bool,
    tokens: &Tokens,
    evidence: &PickerFilterEvidence,
) -> Vec<PickerEntry> {
    let mut entries: Vec<PickerEntry> = sessions
        .iter()
        .filter(|info| attachable(info, tokens))
        .map(|info| {
            let mut entry = PickerEntry::new(
                info.id.clone(),
                info.command.join(" "),
                visible_state(plain, Some(&info.state)).to_owned(),
            );
            // The row carries the same derived fields the panel titles use.
            // `--plain` still hides them on screen, but the filter is a client
            // control and keeps working over screened counts and levels: no
            // note, path, token or hash is ever copied into a row.
            entry.row.state = info.state.clone();
            entry.row.needs_decision = info.needs_decision;
            entry.row.usage = info.usage;
            entry.delegated = info.delegated;
            entry.row.delegated = info.delegated;
            entry.row.workflow = evidence
                .workflows
                .get(&info.id)
                .cloned()
                .unwrap_or(WorkflowState::Working);
            entry.row.step = evidence
                .steps
                .get(&info.id)
                .map(|step| step.kind)
                .unwrap_or(NextKind::Continue);
            entry.row.review = evidence
                .review
                .get(&info.id)
                .cloned()
                .unwrap_or(ReviewStatus::NoCandidates);
            entry.row.annotations = evidence
                .annotations
                .get(&info.id)
                .cloned()
                .unwrap_or(AnnotationStatus::NoFindings);
            entry.row.trace = evidence
                .trace
                .get(&info.id)
                .cloned()
                .unwrap_or(TraceStatus::NoEvents);
            entry
        })
        .collect();
    if !plain {
        notice_first(&mut entries);
    }
    entries
}

#[allow(clippy::too_many_arguments)]
async fn load_picker_entries(
    control: &mut Client,
    infos: &mut HashMap<String, SessionInfo>,
    states: &mut HashMap<String, String>,
    profile_dir: &Path,
    profile_config: Option<&ProfileConfig>,
    plain: bool,
    tokens: &Tokens,
    steps: &HashMap<String, NextStep>,
    annotations: &HashMap<String, AnnotationStatus>,
    trace: &HashMap<String, TraceStatus>,
) -> Result<Vec<PickerEntry>> {
    let sessions = fetch_sessions(control).await?;
    *infos = sessions
        .iter()
        .cloned()
        .map(|info| (info.id.clone(), info))
        .collect();
    *states = sessions
        .iter()
        .map(|info| (info.id.clone(), info.state.clone()))
        .collect();
    let evidence = picker_evidence(
        profile_dir,
        &sessions,
        profile_config,
        steps,
        annotations,
        trace,
    );
    Ok(picker_entries(&sessions, plain, tokens, &evidence))
}

#[allow(clippy::too_many_arguments)]
async fn open_picker(
    control: &mut Client,
    mode: PickerMode,
    infos: &mut HashMap<String, SessionInfo>,
    states: &mut HashMap<String, String>,
    profile_dir: &Path,
    profile_config: Option<&ProfileConfig>,
    plain: bool,
    tokens: &Tokens,
    steps: &HashMap<String, NextStep>,
    annotations: &HashMap<String, AnnotationStatus>,
    trace: &HashMap<String, TraceStatus>,
) -> Result<Option<Picker>> {
    let entries = load_picker_entries(
        control,
        infos,
        states,
        profile_dir,
        profile_config,
        plain,
        tokens,
        steps,
        annotations,
        trace,
    )
    .await?;
    if entries.is_empty() {
        return Ok(None);
    }
    Ok(Some(Picker::new(mode, entries)))
}

#[allow(clippy::too_many_arguments)]
async fn open_picker_or_notice(
    control: &mut Client,
    mode: PickerMode,
    infos: &mut HashMap<String, SessionInfo>,
    states: &mut HashMap<String, String>,
    picker: &mut Option<Picker>,
    notice: &mut NoticeLog,
    profile_dir: &Path,
    profile_config: Option<&ProfileConfig>,
    plain: bool,
    tokens: &Tokens,
    steps: &HashMap<String, NextStep>,
    annotations: &HashMap<String, AnnotationStatus>,
    trace: &HashMap<String, TraceStatus>,
) -> Result<()> {
    match open_picker(
        control,
        mode,
        infos,
        states,
        profile_dir,
        profile_config,
        plain,
        tokens,
        steps,
        annotations,
        trace,
    )
    .await?
    {
        Some(active) => *picker = Some(active),
        None => set_notice(notice, "sin sesiones"),
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn close_tab(
    tree: &mut Workspaces,
    panes: &mut Vec<Pane>,
    pipe: &str,
    infos: &HashMap<String, SessionInfo>,
    tokens: &Tokens,
    (cols, rows): (u16, u16),
    terminal_focused: bool,
    notice: &mut NoticeLog,
) -> Result<()> {
    match tree.close_active_tab() {
        Ok(()) => {
            reattach_active(
                panes,
                tree,
                pipe,
                infos,
                tokens,
                (cols, rows),
                terminal_focused,
            )
            .await
        }
        Err(_) => {
            set_notice(notice, "queda un tab");
            Ok(())
        }
    }
}

/// Build the retire confirmation from the public session info. Only the id
/// and the program are shown: the command in `session.list` already carries
/// the injected handoff, and 0091 keeps it out of the prompt. Without a known
/// worktree there is nothing to confirm.
fn retire_pending(
    pending: PendingRetire,
    infos: &HashMap<String, SessionInfo>,
) -> Option<PendingRetire> {
    let info = infos.get(&pending.id)?;
    info.worktree.as_ref()?;
    Some(PendingRetire {
        id: pending.id,
        command: info
            .command
            .first()
            .cloned()
            .unwrap_or_else(|| pending.command.clone()),
    })
}

/// Path comparison shared with the CLI: separators and case do not matter.
fn worktree_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

/// Live delegated sessions whose worktree matches, sorted by id. A human
/// session never counts, even if it carries the same path.
fn live_delegations<'a>(
    worktree: &Path,
    infos: &'a HashMap<String, SessionInfo>,
) -> Vec<&'a SessionInfo> {
    let wanted = worktree_key(worktree);
    let mut found: Vec<&SessionInfo> = infos
        .values()
        .filter(|info| info.delegated && info.alive)
        .filter(|info| {
            info.worktree
                .as_deref()
                .is_some_and(|candidate| worktree_key(candidate) == wanted)
        })
        .collect();
    found.sort_by(|left, right| left.id.cmp(&right.id));
    found
}

/// How an inventory row's worktree relates to the live delegated panels.
#[derive(Debug, Clone, PartialEq, Eq)]
enum InventoryRetirePlan {
    SinPanel,
    Vivo { id: String, token: String },
    SinToken { id: String },
    Ambiguo,
}

/// Resolve one inventory worktree against `session.list`. A human session or
/// one without `worktree` never counts.
fn inventario_retire_plan(
    worktree: &Path,
    infos: &HashMap<String, SessionInfo>,
    tokens: &Tokens,
) -> InventoryRetirePlan {
    let live = live_delegations(worktree, infos);
    match live.len() {
        0 => InventoryRetirePlan::SinPanel,
        1 => {
            let info = live[0];
            match tokens.get(&info.id) {
                Some(token) => InventoryRetirePlan::Vivo {
                    id: info.id.clone(),
                    token: token.clone(),
                },
                None => InventoryRetirePlan::SinToken {
                    id: info.id.clone(),
                },
            }
        }
        _ => InventoryRetirePlan::Ambiguo,
    }
}

#[cfg(test)]
fn live_worktree<'a>(
    worktree: &Path,
    infos: &'a HashMap<String, SessionInfo>,
) -> Option<&'a SessionInfo> {
    live_delegations(worktree, infos).into_iter().next()
}

/// Footer text when an inventory row still has a live panel.
fn live_panel_notice(info: &SessionInfo, tokens: &Tokens) -> String {
    if tokens.contains_key(&info.id) {
        return "panel vivo; usa b en la lista de sesiones".to_owned();
    }
    let short: String = info.id.chars().take(8).collect();
    format!(
        "panel vivo {short}; usa harpe server retire {} --token <token>",
        info.id
    )
}

/// The worktree and repo of a delegated panel, needed to write the local
/// verdict in `<repo>/.harpe`. A human panel or a delegated one without the
/// public paths has no target.
fn outcome_target(id: &str, infos: &HashMap<String, SessionInfo>) -> Option<(PathBuf, PathBuf)> {
    let info = infos.get(id)?;
    let worktree = info.worktree.clone()?;
    let repo = info.repo.clone()?;
    Some((worktree, repo))
}

/// Compact view of `delegate list` for the picker. The full worktree is kept
/// only for `y`; rows with `sin ruta` keep no path.
fn inventory_view(inventory: &harpe_delegate::Inventory) -> InventoryView {
    InventoryView {
        rows: inventory
            .rows
            .iter()
            .map(|row| InventoryRow {
                estado: row.estado.to_owned(),
                reason: row.reason.clone(),
                candidate: if row.candidate == "no legible" {
                    "no legible".to_owned()
                } else {
                    row.candidate.chars().take(8).collect()
                },
                files: row.files,
                bytes: row.bytes,
                panels: row.paneles,
                verdict: row.verdict.clone(),
                worktree: (row.worktree != "sin ruta").then(|| PathBuf::from(&row.worktree)),
            })
            .collect(),
        delegaciones: inventory.delegaciones,
        abiertas: inventory.activas,
        ausentes: inventory.ausentes,
        sin_ruta: inventory.sin_ruta,
        ocultas: inventory.ocultas,
        warnings: inventory.warnings.clone(),
    }
}

/// Short summary that fits the modal. If `delegaciones` makes it overflow,
/// `deleg` keeps every count visible; `sin ruta` only appears when non-zero.
fn inventory_summary(view: &InventoryView, width: usize) -> String {
    let sin_ruta = if view.sin_ruta > 0 {
        format!(" · {} sin ruta", view.sin_ruta)
    } else {
        String::new()
    };
    let long = format!(
        "{} delegaciones · {} abiertas · {} ausentes · {} ocultas{}",
        view.delegaciones, view.abiertas, view.ausentes, view.ocultas, sin_ruta
    );
    if long.chars().count() <= width {
        return long;
    }
    format!(
        "{} deleg · {} abiertas · {} ausentes · {} ocultas{}",
        view.delegaciones, view.abiertas, view.ausentes, view.ocultas, sin_ruta
    )
}

/// Summary line, one line per delegation and the report warnings. The route is
/// never drawn: only the worktree basename, right after the state so it
/// survives a narrow line.
fn inventory_lines(view: &InventoryView, width: usize) -> Vec<String> {
    let mut lines = vec![flat_bounded(&inventory_summary(view, width), width)];
    if view.rows.is_empty() {
        lines.push(if view.delegaciones > 0 {
            "Sin coincidencias".to_owned()
        } else {
            "Sin delegaciones".to_owned()
        });
    }
    for row in &view.rows {
        let verdict = row.verdict.as_deref().unwrap_or("sin veredicto");
        let name = row
            .worktree
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("sin ruta");
        lines.push(flat_bounded(
            &format!(
                "{} · {} · {} · {} · {}/{} B · {} paneles · {}",
                row.estado,
                name,
                row.reason,
                row.candidate,
                row.files,
                row.bytes,
                row.panels,
                verdict
            ),
            width,
        ));
    }
    for warning in &view.warnings {
        lines.push(flat_bounded(&format!("aviso: {warning}"), width));
    }
    lines
}

/// Params for `session.close`. A delegated panel carries its one-shot token and
/// the explicit approval; a human panel carries neither value.
fn close_params(id: &str, tokens: &Tokens) -> Value {
    json!({
        "id": id,
        "token": tokens.get(id),
        "approve": tokens.contains_key(id),
    })
}

/// Task options for the delegate form. The picker never reads files.
fn task_choices(dir: &Path) -> Result<Vec<TaskChoice>> {
    let docs = TaskStore::new(dir.join(".harpe/tasks")).list()?;
    Ok(docs
        .into_iter()
        .map(|doc| TaskChoice {
            id: doc.id,
            title: doc.title,
        })
        .collect())
}

/// A store that cannot be read never blocks delegating: the form opens with
/// `sin tarea` and a bounded notice explains why.
fn tasks_or_notice(dir: &Path, notice: &mut NoticeLog) -> Vec<TaskChoice> {
    match task_choices(dir) {
        Ok(tasks) => tasks,
        Err(error) => {
            let reason: String = error.root_cause().to_string().chars().take(80).collect();
            set_notice(notice, format!("tareas: {reason}"));
            Vec::new()
        }
    }
}

fn delegate_request(repo: &Path, form: &DelegateFormRequest) -> DelegateRequest {
    let task = form.task.trim();
    DelegateRequest {
        repo: repo.to_path_buf(),
        dir: repo.join(".harpe"),
        task: (!task.is_empty()).then(|| task.to_owned()),
        reason: Some(form.reason.trim().to_ascii_lowercase()),
        worktree: None,
        allow_inside: false,
        depth: 0,
        panels: 0,
        paths: form.paths.clone(),
    }
}

fn delegate_apply_request(repo: &Path, pending: &PendingDelegate) -> DelegateRequest {
    DelegateRequest {
        repo: repo.to_path_buf(),
        dir: repo.join(".harpe"),
        task: pending.task.clone(),
        reason: Some(pending.reason.clone()),
        worktree: Some(pending.worktree.clone()),
        allow_inside: false,
        depth: 0,
        panels: pending.panel_index,
        paths: pending.paths.clone(),
    }
}

/// Plan every sibling before any apply. The first plan's candidate is frozen
/// for the group; `fan_targets` names the worktrees and the prompts stay equal
/// except for the `Worktree aislado:` line.
fn plan_fan_batch(
    repo: &Path,
    form: &DelegateFormRequest,
    parent: &str,
) -> Result<Vec<PendingDelegate>> {
    let commands = form.commands.clone();
    if commands.is_empty() {
        bail!("comando vacío");
    }
    if commands.len() > FAN_MAX {
        bail!("fan-out: máximo {FAN_MAX} comandos");
    }
    let (hash, _, _) = delegate_candidate(repo, &form.paths)?;
    let task = form.task.trim();
    let task_opt = (!task.is_empty()).then(|| task.to_owned());
    let targets = delegate_fan_targets(repo, task_opt.as_deref(), &hash, commands.len())?;
    let reason = form.reason.trim().to_ascii_lowercase();
    let mut parsed_commands = Vec::with_capacity(commands.len());
    let mut plans = Vec::with_capacity(commands.len());
    for (index, text) in commands.iter().enumerate() {
        let command = match split_command_line(text) {
            Ok(command) if command.first().is_some_and(|program| !program.is_empty()) => command,
            Ok(_) => bail!("comando vacío"),
            Err(message) => bail!("{message}"),
        };
        let request = DelegateRequest {
            repo: repo.to_path_buf(),
            dir: repo.join(".harpe"),
            task: task_opt.clone(),
            reason: Some(reason.clone()),
            worktree: Some(targets[index].clone()),
            allow_inside: false,
            depth: 0,
            panels: index,
            paths: form.paths.clone(),
        };
        let plan = plan_delegation(&request)?;
        parsed_commands.push(command);
        plans.push(plan);
    }
    let frozen = fanout::fan_preflight(&plans)?;
    let total = plans.len();
    let files: usize = plans.iter().map(|plan| plan.files).sum();
    let bytes: u64 = plans.iter().map(|plan| plan.bytes).sum();
    let fan = FanInfo {
        total,
        hash: frozen,
        files,
        bytes,
        commands: commands.clone(),
    };
    let mut pending = Vec::with_capacity(total);
    for (index, plan) in plans.into_iter().enumerate() {
        let command = with_handoff(parsed_commands[index].clone(), &plan.prompt)?;
        pending.push(PendingDelegate {
            parent: parent.to_owned(),
            command,
            original_command: commands[index].clone(),
            reason: plan.reason.label().to_owned(),
            task: plan.task.clone(),
            paths: form.paths.clone(),
            worktree: plan.worktree.clone(),
            candidate: plan.candidate.clone(),
            files: plan.files,
            bytes: plan.bytes,
            panel_index: index,
            warnings: plan.warnings.clone(),
            prompt: plan.prompt.clone(),
            fan: Some(fan.clone()),
        });
    }
    Ok(pending)
}

/// Runs a full-screen multiplexor until the prefix quit/detach action.
#[allow(clippy::too_many_arguments)]
pub async fn run_mux(
    pipe: &str,
    specs: Vec<TabSpec>,
    layout: LayoutMode,
    mut prefix: Prefix,
    fps: u16,
    plain: bool,
    annotation_severity: AnnotationSeverity,
    profile_dir: PathBuf,
    memory_dir: Option<PathBuf>,
    restore_layout: bool,
    notify_mode: Option<NotifyMode>,
    tokens: &mut Tokens,
) -> Result<()> {
    let (mut profile_config, mut profile_error) = match ProfileConfig::load(&profile_dir) {
        Ok(config) => (Some(config), None),
        Err(error) => (None, Some(format!("perfil.json: {}", error.root_cause()))),
    };
    let cost = CostReport::read(&profile_dir).unwrap_or_default();
    // Declared providers are read once; an invalid file is shown in `e`/`K`,
    // never a reason to stop the mux.
    let providers = providers::load(&profile_dir);
    // Loopback detection starts in the background: the first `K` shows
    // `detectando…` and the next render uses the finished report.
    let detect_cache = new_detect_cache();
    refresh_detect(&detect_cache, &profile_dir);
    let (memory_limit, memory_max_chars) = match profile_config.as_ref() {
        Some(config) => config.plan(None).memory_budget(None, None),
        None => (10, 2_000),
    };
    // A new session inherits the directory where this mux was started, not the
    // daemon's directory. If the cwd is unavailable, the daemon default stays.
    let mux_cwd = std::env::current_dir().ok();
    // Only this client remembers what `Prefijo+f` bypassed. The file records
    // the effective override, not the mode to restore after a temporary off.
    let mut remembered_modes: HashMap<String, PanelMode> = HashMap::new();
    // Restoring is read-only: a bad or stale file only removes entries, and
    // the mux still falls back to live sessions when no file exists.
    let saved_layout = if restore_layout {
        layout_store::load(&profile_dir)?
    } else {
        None
    };
    // Ratios are a separate optional file: a broken one becomes a bounded
    // notice, never a reason to abort the mux. They are applied after dead
    // sessions are pruned so a tab that lost panes cannot restore stale slots.
    let saved_ratios = if restore_layout {
        Some(ratios_store::load(&profile_dir))
    } else {
        None
    };
    let requested: Vec<String> = specs
        .iter()
        .flat_map(|spec| spec.ids.iter().cloned())
        .collect();
    let restored = saved_layout.is_some();
    let mut tree = match &saved_layout {
        Some(file) => layout_store::restore(file)?,
        None => Workspaces::from_specs(specs)?,
    };
    if saved_layout.is_none() {
        for workspace in &mut tree.workspaces {
            for tab in &mut workspace.tabs {
                tab.state.layout = layout;
            }
        }
    }

    // A separate control connection polls agent states; attached connections
    // only carry the output stream plus input/resize frames. It also gives us
    // the size each PTY had before the mux clipped it into a pane.
    let mut control = Client::open(pipe).await?;
    match control.handshake().await? {
        Handshake::Compatible => {}
        Handshake::DaemonNewer { protocol } => bail!(
            "el daemon habla protocolo {protocol} y esta CLI entiende hasta {PROTOCOL}; actualizá la CLI o reiniciá el daemon"
        ),
        Handshake::Legacy { reason } => {
            if reason == harpe_client::pipe::TIMEOUT_REASON {
                eprintln!(
                    "aviso: daemon anterior a 0.2.0 (sin versión); si algo falla, reinicialo con la CLI actual · no respondió a server.info"
                );
            } else {
                eprintln!(
                    "aviso: daemon anterior a 0.2.0 (sin versión); si algo falla, reinicialo con la CLI actual"
                );
            }
        }
    }
    let response = control
        .request(request("session.list", json!({})))
        .await
        .context("poll session.list")?;
    let mut infos: HashMap<String, SessionInfo> =
        serde_json::from_value::<Vec<SessionInfo>>(response)
            .context("invalid session.list response")?
            .into_iter()
            .map(|info| (info.id.clone(), info))
            .collect();
    let mut states: HashMap<String, String> = infos
        .iter()
        .map(|(id, info)| (id.clone(), info.state.clone()))
        .collect();
    let mut trust = PanelTrust::new(&infos);
    let mut panel_reviews = PanelReview::default();
    let mut steps = steps_for(
        &profile_dir,
        &tree,
        &infos,
        profile_config.as_ref(),
        &HashMap::new(),
        &mut panel_reviews,
        mux_cwd.as_deref().unwrap_or_else(|| Path::new(".")),
        Instant::now(),
    );
    let mut annotations = AnnotationWatcher::new(profile_dir.clone(), REVIEW_REFRESH);
    let mut annotation_status = annotations.current(
        Instant::now(),
        annotations_enabled(profile_config.as_ref()),
        None,
    );
    let mut pane_annotations = annotations_for(&annotation_status, &infos, profile_config.as_ref());
    let mut trace = TraceWatcher::new(profile_dir.clone(), REVIEW_REFRESH);
    let mut trace_status = trace.current(Instant::now(), trace_enabled(profile_config.as_ref()));
    let mut pane_trace = trace_for(&trace_status, &infos, profile_config.as_ref());
    let pruned_panels = if saved_layout.is_some() {
        Pruned::default()
    } else {
        prune_unattachable(&mut tree, &infos, tokens)
    };
    let (dropped, dropped_label) = if saved_layout.is_some() {
        let live: std::collections::HashSet<String> = infos
            .iter()
            .filter(|(_, info)| attachable(info, tokens))
            .map(|(id, _)| id.clone())
            .collect();
        (
            layout_store::retain_live(&mut tree, &live),
            "sesiones del layout ya no vivas: omitidas",
        )
    } else {
        (pruned_panels.total(), "")
    };
    let pruned = tree.prune_empty();
    if let Some(Ok(Some(file))) = &saved_ratios {
        ratios_store::apply(&mut tree, file);
    }
    if tree.is_empty() {
        // Fail as a CLI error before touching the alternate screen.
        bail!(
            "{}",
            empty_tree_reason(&requested, &infos, tokens, restored)
        );
    }

    install_panic_restore();
    enter_dashboard_terminal()?;
    let _guard = TerminalGuard;

    let (mut cols, mut rows) = harpe_client::pipe::terminal_size();
    let prefix_label = prefix.label();

    let mut pending_confirm: Option<String> = None;
    let mut pending_pass: Option<String> = None;
    let mut zoom: Option<String> = None;
    let mut palette: Option<Palette> = None;
    let mut palette_action: Option<MuxAction> = None;
    let mut activity = Activity::default();
    let mut pending_text = false;
    let mut pending_prompt: Option<PendingPrompt> = None;
    let mut pending_save = false;
    let mut resize: Option<Resize> = None;
    let mut hover: Option<Divider> = None;
    let mut search = SearchState::default();
    let mut search_pane: Option<String> = None;
    let mut copy = CopyState::default();
    let mut copy_pane: Option<String> = None;
    let mut help = HelpState::default();
    let mut history_open = false;
    let mut history_cursor = 0_usize;
    let mut history_focus: Option<NoticeEntry> = None;
    let mut history_filter = String::new();
    let mut history_editing = false;
    let mut history_detail: Option<NoticeEntry> = None;
    let mut history_scroll = 0_usize;
    let mut history_notice: Option<String> = None;
    let mut diff_open: Option<DiffState> = None;
    let mut diff_notice: Option<String> = None;
    let mut diff_notes = Annotations::default();
    let mut diff_editor: Option<AnnotationEditor> = None;
    let mut diff_annotation_list = false;
    let mut diff_annotation_cursor = 0_usize;
    let mut diff_annotation_filter = String::new();
    let mut diff_annotation_editing = false;
    let mut diff_export: Option<PathBuf> = None;
    let mut fan_compare: Option<FanCompareState> = None;
    let mut queues: HashMap<String, Queue> = HashMap::new();
    let mut queue_ui: Option<QueueUi> = None;
    let mut broadcast_ui: Option<BroadcastUi> = None;
    let mut inbox_ui: Option<InboxUi> = None;
    let mut flow_ui: Option<FlowUi> = None;
    let mut capabilities_ui: Option<CapabilitiesUi> = None;
    let mut output_ui: Option<OutputUi> = None;
    let mut cross_search_ui: Option<CrossSearchUi> = None;
    let mut prev_states: HashMap<String, String> = HashMap::new();
    let mut rename: Option<RenameForm> = None;
    let mut last_state_poll = Some(Instant::now());
    // The autosave compares this once per state poll; the first set seeds it.
    let mut last_sidecar = mux_last::Signature::default();
    // Live ids at the previous observation: one that leaves this set is stamped
    // with the closure time by the autosave.
    let mut last_live: HashSet<String> = HashSet::new();
    // crossterm can report a spurious FocusLost. Any real input means the
    // terminal is focused again, so re-announce it before forwarding keys.
    let mut terminal_focused = true;
    let mut picker: Option<Picker> = None;
    // The sibling plans of an approved fan-out; boxed to keep the mux future
    // stack-neutral. Cleared on cancel, a new form or a completed delegate.
    let mut fan_pending: Option<Box<Vec<PendingDelegate>>> = None;
    let mut notice = NoticeLog::default();
    let mut last_picker_notice: Option<String> = None;
    // Boxed so the very large mux future does not grow its stack frame.
    let mut notifications = notify_mode.map(|mode| {
        Box::new(NativeNotifications {
            notifier: Notifier::new(mode),
            pending: Vec::new(),
        })
    });
    if let Some(error) = profile_error.take() {
        set_notice(&mut notice, error);
    }
    if dropped > 0 && saved_layout.is_some() {
        set_notice(&mut notice, format!("{dropped} {dropped_label}"));
    } else if saved_layout.is_some() {
        set_notice(&mut notice, "layout restaurado");
    } else if dropped > 0 {
        set_notice(&mut notice, prune_notice(pruned_panels));
    } else if pruned > 0 {
        set_notice(&mut notice, format!("{pruned} grupos vacíos: omitidos"));
    }
    if let Some(Err(error)) = &saved_ratios {
        set_notice(
            &mut notice,
            format!("ratios ignorados: {}", error.root_cause()),
        );
    }

    // A panel already waiting when the mux attaches still needs to be seen.
    let mut decision_notices = DecisionNotices::default();
    let fresh = decision_notices.observe_visible(&infos, &steps, &visible_ids(&tree));
    if !fresh.is_empty() && !plain {
        set_notice(&mut notice, notice_text(decision_notices.pending()));
    }

    // Only the active tab is attached. Hidden tabs keep no connection and no
    // emulator, so N tabs do not multiply the daemon's broadcast work or the
    // client's scrollback buffers.
    let mut panes = attach_tab(pipe, &tree, &infos, tokens, (cols, rows)).await?;
    send_focus(&mut panes[tree.tab().state.focused], true).await?;

    let backend = Crossterm28Backend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    let frame_interval = Duration::from_micros(1_000_000 / fps.max(1) as u64);
    let mut last_frame = Instant::now();

    loop {
        // Safety net: a branch that pruned the last panel must exit cleanly,
        // never index an empty workspace tree.
        if tree.is_empty() {
            empty_tree_exit(&mut notice, &profile_dir, &tree, &infos, &last_live)?;
        }
        // A picker footer notice belongs to the same history as the toast,
        // even though it is not a toast itself.
        mirror_picker_notice(&picker, &mut notice, &mut last_picker_notice);
        // A fan is only armed while its form or confirmation is on screen.
        if picker.as_ref().is_some_and(|active| {
            active.delegate_form.is_none() && active.pending_delegate.is_none()
        }) {
            fan_pending = None;
        }
        // Every pane gets its own slice of the budget. With a single shared
        // deadline an idle first pane consumed all 8 ms and later panes were
        // never polled; their output only appeared after the first pane had
        // activity and returned early.
        let per_pane = pane_timeout(panes.len());
        for (index, pane) in panes.iter_mut().enumerate() {
            match timeout(per_pane, pane.client.next_event()).await {
                Ok(Ok(Some(event))) => {
                    let focus_mode_started = feed_event(pane, event)?;
                    // When a child enables mode 1004 after attach, it needs an
                    // immediate focus state or it keeps ignoring keystrokes.
                    if focus_mode_started {
                        send_focus(pane, terminal_focused && index == tree.tab().state.focused)
                            .await?;
                    }
                }
                Ok(Ok(None)) => {}
                Ok(Err(error)) => return Err(error),
                Err(_) => {}
            }
        }

        let now = Instant::now();
        prune_zoom(&tree, &mut zoom);
        activity.clear_lines();
        for (index, meta) in tree.tab().state.panes.iter().enumerate() {
            if let Some(pane) = panes.get(index) {
                if let Some(line) = last_snapshot_line(&pane.snapshot) {
                    activity.note_line(&meta.id, line);
                }
            }
        }
        if last_state_poll.is_none_or(|when| now.duration_since(when) >= STATE_POLL) {
            let response = control
                .request(request("session.list", json!({})))
                .await
                .context("poll session.list")?;
            if let Ok(next) = serde_json::from_value::<Vec<SessionInfo>>(response) {
                infos = next
                    .into_iter()
                    .map(|info| (info.id.clone(), info))
                    .collect();
                states = infos
                    .iter()
                    .map(|(id, info)| (id.clone(), info.state.clone()))
                    .collect();
                activity.observe(&infos, now);
                // The silent autosave: only on a changed live set, only the
                // sidecar, and never fatal. The first set seeds the signature.
                let live_ids = mux_last::live_ids(&tree, &infos);
                if last_sidecar.observe(mux_last::signature(&tree, &infos)) {
                    if let Ok(repo) = std::env::current_dir() {
                        let _ = autosave_last(
                            repo.as_path(),
                            &profile_dir,
                            &tree,
                            &infos,
                            &last_live,
                            mux_last::now_secs(),
                        );
                    }
                }
                last_live = live_ids;
                let dead: Vec<String> = queues
                    .keys()
                    .filter(|id| infos.get(*id).is_none_or(|info| !info.alive))
                    .cloned()
                    .collect();
                for id in dead {
                    if let Some(queue) = queues.remove(&id) {
                        let lost = queue.len();
                        prev_states.remove(&id);
                        if lost > 0 {
                            let label = infos
                                .get(&id)
                                .map(|info| fan_entry_label(&id, &id, Some(info), None))
                                .unwrap_or_else(|| id.chars().take(8).collect());
                            set_notice(
                                &mut notice,
                                format!("cola descartada: {label} ({lost} mensajes)"),
                            );
                        }
                    }
                }
                let visible = visible_ids(&tree);
                let detached: Vec<String> = queues
                    .keys()
                    .filter(|id| !visible.contains(*id))
                    .cloned()
                    .collect();
                for id in detached {
                    if let Some(queue) = queues.remove(&id) {
                        let lost = queue.len();
                        prev_states.remove(&id);
                        if lost > 0 {
                            let label = infos
                                .get(&id)
                                .map(|info| fan_entry_label(&id, &id, Some(info), None))
                                .unwrap_or_else(|| id.chars().take(8).collect());
                            set_notice(
                                &mut notice,
                                format!("cola descartada: {label} ({lost} mensajes)"),
                            );
                        }
                    }
                }
                for id in trust.expire_due(now) {
                    let label = panel_notice_label(&tree, &infos, &id);
                    set_notice(&mut notice, expired_notice(&label));
                }
                let pane_targets: Vec<(usize, String, String)> = tree
                    .tab()
                    .state
                    .panes
                    .iter()
                    .enumerate()
                    .map(|(index, meta)| (index, meta.id.clone(), meta.label.clone()))
                    .collect();
                for (index, id, pane_label) in pane_targets {
                    let state = states.get(&id).cloned().unwrap_or_default();
                    let prev = prev_states
                        .get(&id)
                        .cloned()
                        .unwrap_or_else(|| state.clone());
                    if state != prev {
                        trust.allow_retry(&id);
                    }
                    let ready = queues.get(&id).is_some_and(|queue| queue.ready(&state));
                    let action = trust.text_action(
                        &id,
                        tokens.contains_key(&id),
                        ready,
                        pending_confirm.is_some()
                            || pending_pass.is_some()
                            || output_ui.is_some()
                            || cross_search_ui.is_some(),
                        now,
                    );
                    match action {
                        TextAction::Send => {
                            let supports_paste = panes
                                .get(index)
                                .is_some_and(|pane| pane.snapshot.modes.bracketed_paste);
                            let drain = queues
                                .get_mut(&id)
                                .map(|queue| queue::decide(queue, &state, &prev, supports_paste));
                            match drain {
                                Some(Drain::Send(text)) => {
                                    if let Some(pane) = panes.get_mut(index) {
                                        let label =
                                            fan_entry_label(&id, &pane_label, infos.get(&id), None);
                                        match send_queue_text(pane, &text).await {
                                            Ok(()) => {
                                                let first: String = text.chars().take(40).collect();
                                                set_notice(
                                                    &mut notice,
                                                    format!("enviado a {label}: {first}"),
                                                );
                                            }
                                            Err(error) => set_notice(
                                                &mut notice,
                                                format!(
                                                    "no se pudo enviar: {}",
                                                    error.root_cause()
                                                ),
                                            ),
                                        }
                                    }
                                }
                                Some(Drain::Unsupported) => {
                                    let label =
                                        fan_entry_label(&id, &pane_label, infos.get(&id), None);
                                    set_notice(
                                        &mut notice,
                                        format!("cola descartada: {label} dejó de aceptar pegado"),
                                    );
                                }
                                _ => {}
                            }
                        }
                        TextAction::Confirm => {
                            pending_confirm = Some(id.clone());
                            pending_text = true;
                        }
                        TextAction::Discard => {
                            if let Some(queue) = queues.get_mut(&id) {
                                queue.discard();
                            }
                            let label = fan_entry_label(&id, &pane_label, infos.get(&id), None);
                            set_notice(&mut notice, format!("cola descartada: {label} sin token"));
                        }
                        TextAction::None => {}
                    }
                    prev_states.insert(id, state);
                }
                trust.observe(&infos);
                steps = steps_for(
                    &profile_dir,
                    &tree,
                    &infos,
                    profile_config.as_ref(),
                    &steps,
                    &mut panel_reviews,
                    mux_cwd.as_deref().unwrap_or_else(|| Path::new(".")),
                    now,
                );
                if let Some(ui) = flow_ui.as_mut() {
                    let notice = ui.notice.take();
                    refresh_flow(
                        ui,
                        &profile_dir,
                        &tree,
                        &infos,
                        &steps,
                        profile_config.as_ref(),
                        &mut panel_reviews,
                        &providers,
                        mux_cwd.as_deref().unwrap_or_else(|| Path::new(".")),
                        now,
                    );
                    ui.notice = notice;
                }
                annotation_status =
                    annotations.current(now, annotations_enabled(profile_config.as_ref()), None);
                pane_annotations =
                    annotations_for(&annotation_status, &infos, profile_config.as_ref());
                trace_status = trace.current(now, trace_enabled(profile_config.as_ref()));
                pane_trace = trace_for(&trace_status, &infos, profile_config.as_ref());
                let fresh = decision_notices.observe_visible(&infos, &steps, &visible_ids(&tree));
                if !fresh.is_empty() {
                    if !plain {
                        set_notice(&mut notice, notice_text(decision_notices.pending()));
                    }
                    if let Some(state) = notifications.as_mut() {
                        state.pending.extend(fresh);
                    }
                }
            }
            last_state_poll = Some(now);
        }

        while event::poll(Duration::ZERO)? {
            let input = event::read()?;
            // Real input implies terminal focus even if crossterm delivered a
            // spurious FocusLost just before it.
            if matches!(
                input,
                CtEvent::Key(_) | CtEvent::Mouse(_) | CtEvent::Paste(_)
            ) && !terminal_focused
            {
                terminal_focused = true;
                send_focus(&mut panes[tree.tab().state.focused], true).await?;
            }
            match input {
                CtEvent::Key(key) if key.kind == KeyEventKind::Press => {
                    // A lost mouse Up must never leave the divider glued to the
                    // pointer: any key releases the pending drag and then takes
                    // its normal course.
                    resize = None;
                    if palette.is_some() && !is_detach_chord(key) {
                        let mut current = palette.take().expect("checked");
                        let mut close = false;
                        let mut dispatch = None;
                        match key.code {
                            KeyCode::Esc => close = true,
                            KeyCode::Enter => {
                                dispatch = current.accept();
                                close = true;
                            }
                            KeyCode::Down => current.move_by(1),
                            KeyCode::Up => current.move_by(-1),
                            KeyCode::PageDown => current.move_by(6),
                            KeyCode::PageUp => current.move_by(-6),
                            KeyCode::Backspace => {
                                current.query.pop();
                                current.clamp();
                            }
                            KeyCode::Char(ch)
                                if !ch.is_control() && current.query.chars().count() < 64 =>
                            {
                                current.query.push(ch);
                                current.clamp();
                            }
                            _ => {}
                        }
                        if close {
                            palette = None;
                        } else {
                            palette = Some(current);
                        }
                        if let Some(action) = dispatch {
                            palette_action = Some(action);
                        } else {
                            continue;
                        }
                    }
                    if pending_pass.is_some() && !is_detach_chord(key) {
                        let id = pending_pass.take().expect("checked");
                        if confirm_answer(key) == ConfirmAnswer::Yes {
                            trust.set_level(
                                &id,
                                Level::Autonomous {
                                    until: now + Duration::from_secs(PASS_SECONDS),
                                },
                            );
                            set_notice(
                                &mut notice,
                                autonomous_notice(&panel_notice_label(&tree, &infos, &id)),
                            );
                        }
                        continue;
                    }
                    if cross_search_ui.is_some() && !is_detach_chord(key) {
                        let mut ui = cross_search_ui.take().expect("checked");
                        let mut close = false;
                        let mut recalc = false;
                        let last = ui.report.hits.len().saturating_sub(1);
                        match key.code {
                            KeyCode::Esc | KeyCode::Char('q') => close = true,
                            KeyCode::Char('r') => recalc = true,
                            KeyCode::Enter => {
                                if let Some(hit) = ui.report.hits.get(ui.cursor).cloned() {
                                    let actual = ui.indices.get(hit.panel).copied();
                                    let meta =
                                        actual.and_then(|index| tree.tab().state.panes.get(index));
                                    match (actual, meta) {
                                        (Some(actual), Some(meta))
                                            if panes.get(actual).is_some() =>
                                        {
                                            let meta_id = meta.id.clone();
                                            if tree.locate_session(&meta_id).is_none()
                                                || !infos
                                                    .get(&meta_id)
                                                    .is_some_and(|info| info.alive)
                                            {
                                                ui.notice =
                                                    Some(cross_search::PANEL_GONE.to_owned());
                                            } else {
                                                close = true;
                                                set_focus(
                                                    &mut panes,
                                                    &mut tree.tab_mut().state,
                                                    actual,
                                                    terminal_focused,
                                                )
                                                .await?;
                                                let _ = tree.focus_session(&meta_id);
                                                panes[actual].emu.scroll_to_line(hit.line);
                                                panes[actual].snapshot =
                                                    panes[actual].emu.snapshot();
                                            }
                                        }
                                        _ => {
                                            ui.notice = Some(cross_search::PANEL_GONE.to_owned());
                                        }
                                    }
                                }
                            }
                            KeyCode::Char('j') | KeyCode::Down => {
                                ui.cursor = (ui.cursor + 1).min(last);
                                cross_keep_cursor_visible(&mut ui);
                            }
                            KeyCode::Char('k') | KeyCode::Up => {
                                ui.cursor = ui.cursor.saturating_sub(1);
                                cross_keep_cursor_visible(&mut ui);
                            }
                            KeyCode::PageUp => {
                                ui.cursor = ui.cursor.saturating_sub(CROSS_PAGE);
                                cross_keep_cursor_visible(&mut ui);
                            }
                            KeyCode::PageDown => {
                                ui.cursor = (ui.cursor + CROSS_PAGE).min(last);
                                cross_keep_cursor_visible(&mut ui);
                            }
                            KeyCode::Backspace => {
                                if ui.query.pop().is_some() {
                                    recalc = true;
                                }
                            }
                            KeyCode::Char(ch)
                                if !ch.is_control()
                                    && !key
                                        .modifiers
                                        .contains(KeyModifiers::CONTROL | KeyModifiers::ALT)
                                    && ui.query.chars().count() < 64 =>
                            {
                                ui.query.push(ch);
                                recalc = true;
                            }
                            _ => {}
                        }
                        if recalc {
                            let (report, indices, history) =
                                cross_search_build(&tree, &infos, &panes, &ui.query);
                            ui.report = report;
                            ui.indices = indices;
                            ui.history = history;
                            ui.cursor = 0;
                            ui.scroll = 0;
                            ui.notice = None;
                        }
                        if !close {
                            cross_search_ui = Some(ui);
                        }
                        continue;
                    }
                    if output_ui.is_some() && !is_detach_chord(key) {
                        let mut ui = output_ui.take().expect("checked");
                        let mut close = false;
                        let page = OUTPUT_PAGE;
                        let last = ui.line_count().saturating_sub(page);
                        if ui.editing_search {
                            match key.code {
                                KeyCode::Enter => {
                                    ui.editing_search = false;
                                    if ui.matches.is_empty() {
                                        ui.notice = Some("sin coincidencias".to_owned());
                                    } else {
                                        ui.search_cursor = 0;
                                        ui.scroll = ui.matches[0].min(last);
                                    }
                                }
                                KeyCode::Esc => {
                                    ui.editing_search = false;
                                    ui.search_query.clear();
                                    ui.matches.clear();
                                    ui.search_cursor = 0;
                                }
                                KeyCode::Backspace => {
                                    ui.search_query.pop();
                                    ui.recompute_search();
                                }
                                KeyCode::Char(ch)
                                    if !ch.is_control()
                                        && !ch.is_whitespace()
                                        && ui.search_query.chars().count() < 64 =>
                                {
                                    ui.search_query.push(ch);
                                    ui.recompute_search();
                                }
                                _ => {}
                            }
                            output_ui = Some(ui);
                            continue;
                        }
                        match key.code {
                            KeyCode::Char('/') => {
                                if ui.filtered_mode {
                                    ui.filtered_mode = false;
                                    ui.notice = Some("búsqueda en crudo".to_owned());
                                    ui.clamp_scroll();
                                }
                                ui.editing_search = true;
                            }
                            KeyCode::Char('n') => {
                                if ui.matches.is_empty() {
                                    ui.notice = Some("sin coincidencias".to_owned());
                                } else {
                                    ui.search_cursor = (ui.search_cursor + 1) % ui.matches.len();
                                    ui.scroll = ui.matches[ui.search_cursor].min(last);
                                }
                            }
                            KeyCode::Char('p') => {
                                if ui.matches.is_empty() {
                                    ui.notice = Some("sin coincidencias".to_owned());
                                } else {
                                    ui.search_cursor = if ui.search_cursor == 0 {
                                        ui.matches.len() - 1
                                    } else {
                                        ui.search_cursor - 1
                                    };
                                    ui.scroll = ui.matches[ui.search_cursor].min(last);
                                }
                            }
                            KeyCode::Enter => {
                                if ui.matches.is_empty() {
                                    ui.notice = Some("sin coincidencias".to_owned());
                                } else {
                                    let index = ui.matches[ui.search_cursor];
                                    let line = ui.window.first + index as i32;
                                    let id = ui.id.clone();
                                    let pane_index = id.as_deref().and_then(|id| {
                                        tree.tab().state.panes.iter().position(|meta| meta.id == id)
                                    });
                                    match (id.as_deref(), pane_index) {
                                        (Some(id), Some(index))
                                            if panes.get(index).is_some()
                                                && infos.get(id).is_some_and(|info| info.alive) =>
                                        {
                                            close = true;
                                            let _ = tree.focus_session(id);
                                            set_focus(
                                                &mut panes,
                                                &mut tree.tab_mut().state,
                                                index,
                                                terminal_focused,
                                            )
                                            .await?;
                                            panes[index].emu.scroll_to_line(line);
                                            panes[index].snapshot = panes[index].emu.snapshot();
                                        }
                                        _ => {
                                            ui.notice = Some(output::NO_SESSION.to_owned());
                                        }
                                    }
                                }
                            }
                            KeyCode::Esc | KeyCode::Char('q') => close = true,
                            KeyCode::Char('t') => {
                                ui.filtered_mode = !ui.filtered_mode;
                                ui.clamp_scroll();
                            }
                            KeyCode::Char('y') => {
                                if ui.id.is_none() {
                                    ui.notice = Some("sin panel".to_owned());
                                } else {
                                    let text = output::copy_text(
                                        ui.filtered_mode,
                                        &ui.window,
                                        &ui.filtered,
                                    );
                                    match copy::write_clipboard(&text).await {
                                        Ok(()) => {
                                            ui.notice = Some(
                                                output::copy_notice(ui.filtered_mode).to_owned(),
                                            )
                                        }
                                        Err(error) => {
                                            ui.notice = Some(format!(
                                                "no se pudo copiar: {}",
                                                error.root_cause()
                                            ))
                                        }
                                    }
                                }
                            }
                            KeyCode::Char('w') => {
                                let result = mux_cwd
                                    .as_deref()
                                    .ok_or_else(|| "sin directorio de trabajo".to_owned())
                                    .and_then(|repo| {
                                        output::write_raw_log(
                                            repo,
                                            &profile_dir,
                                            ui.id.as_deref(),
                                            &ui.window,
                                        )
                                    });
                                match result {
                                    Ok(Some(path)) => {
                                        ui.notice = Some(output::log_notice(&path, &ui.window));
                                    }
                                    Ok(None) => {
                                        ui.notice = Some("sin panel".to_owned());
                                    }
                                    Err(error) => {
                                        ui.notice = Some(format!("no se pudo guardar: {error}"));
                                    }
                                }
                            }
                            KeyCode::Char('r') => {
                                if ui.dead {
                                    ui.notice = Some(output::NO_SESSION.to_owned());
                                } else {
                                    let area = Rect::new(0, 0, cols, rows);
                                    refresh_output(&mut ui, &tree, &infos, &panes, area);
                                }
                            }
                            KeyCode::Char('j') | KeyCode::Down => {
                                ui.scroll = (ui.scroll + 1).min(last);
                            }
                            KeyCode::Char('k') | KeyCode::Up => {
                                ui.scroll = ui.scroll.saturating_sub(1);
                            }
                            KeyCode::PageUp => {
                                ui.scroll = ui.scroll.saturating_sub(page);
                            }
                            KeyCode::PageDown => {
                                ui.scroll = (ui.scroll + page).min(last);
                            }
                            KeyCode::Char('g') => ui.scroll = 0,
                            KeyCode::Char('G') => ui.scroll = last,
                            _ => {}
                        }
                        if !close {
                            output_ui = Some(ui);
                        }
                        continue;
                    }
                    if capabilities_ui.is_some() && !is_detach_chord(key) {
                        let mut ui = capabilities_ui.take().expect("checked");
                        let mut close = false;
                        match key.code {
                            KeyCode::Esc | KeyCode::Char('q') => close = true,
                            KeyCode::Char('r') => match ui.id.as_deref() {
                                Some(id) => {
                                    let width = usize::from(cols.min(64).saturating_sub(2));
                                    // `r` also re-probes if the result is older
                                    // than 30 s; the call never blocks.
                                    refresh_detect(&detect_cache, &profile_dir);
                                    let (label, header, rows, base, notice) = capabilities_snapshot(
                                        &tree, &infos, tokens, &panes, &providers, id, width,
                                    );
                                    let (revision, local) = detect_view(&detect_cache, width);
                                    let mut declaration = base.clone();
                                    declaration.extend(local);
                                    ui.label = label;
                                    ui.header = header;
                                    ui.rows = rows;
                                    ui.declaration = declaration;
                                    ui.base = base;
                                    ui.width = width;
                                    ui.seen_revision = revision;
                                    ui.notice = notice;
                                }
                                None => {
                                    ui.rows.clear();
                                    ui.declaration.clear();
                                    ui.base.clear();
                                    ui.header.clear();
                                    ui.notice = Some("sin panel".to_owned());
                                }
                            },
                            _ => {}
                        }
                        if !close {
                            capabilities_ui = Some(ui);
                        }
                        continue;
                    }
                    if flow_ui.is_some() && !is_detach_chord(key) {
                        let mut ui = flow_ui.take().expect("checked");
                        let mut close = false;
                        match key.code {
                            KeyCode::Esc | KeyCode::Char('q') => close = true,
                            KeyCode::Char('j') | KeyCode::Down => {
                                ui.cursor = (ui.cursor + 1).min(ui.rows.len().saturating_sub(1));
                            }
                            KeyCode::Char('k') | KeyCode::Up => {
                                ui.cursor = ui.cursor.saturating_sub(1);
                            }
                            KeyCode::Char('r') => {
                                steps = steps_for(
                                    &profile_dir,
                                    &tree,
                                    &infos,
                                    profile_config.as_ref(),
                                    &steps,
                                    &mut panel_reviews,
                                    mux_cwd.as_deref().unwrap_or_else(|| Path::new(".")),
                                    now,
                                );
                                refresh_flow(
                                    &mut ui,
                                    &profile_dir,
                                    &tree,
                                    &infos,
                                    &steps,
                                    profile_config.as_ref(),
                                    &mut panel_reviews,
                                    &providers,
                                    mux_cwd.as_deref().unwrap_or_else(|| Path::new(".")),
                                    now,
                                );
                                ui.notice = Some("flujo actualizado".to_owned());
                            }
                            KeyCode::Char('y') => {
                                let action: Option<(String, String)> =
                                    ui.selected().and_then(|row| {
                                        if let Some(review) = &row.review {
                                            let hash: String =
                                                review.candidate.chars().take(8).collect();
                                            if !review.frozen {
                                                return Some((
                                                    "harpe review freeze --approve".to_owned(),
                                                    format!("copiado: congelar {hash}"),
                                                ));
                                            }
                                            if !review.ack {
                                                return Some((
                                                    format!(
                                                        "harpe review ack --candidate {} --approve",
                                                        review.candidate
                                                    ),
                                                    format!("copiado: acuse {hash}"),
                                                ));
                                            }
                                        }
                                        row.step.as_ref().map(|step| {
                                            (
                                                flow::copy_block(step),
                                                format!("copiado: paso de {}", row.label),
                                            )
                                        })
                                    });
                                match action {
                                    Some((text, notice)) => {
                                        match copy::write_clipboard(&text).await {
                                            Ok(()) => ui.notice = Some(notice),
                                            Err(error) => {
                                                ui.notice =
                                                    Some(format!("no se pudo copiar: {error}"));
                                            }
                                        }
                                    }
                                    None => {
                                        ui.notice = Some("sin paso que copiar".to_owned());
                                    }
                                }
                            }
                            _ => {}
                        }
                        ui.clamp();
                        if !close {
                            flow_ui = Some(ui);
                        }
                        continue;
                    }
                    if inbox_ui.is_some() && !is_detach_chord(key) {
                        let mut ui = inbox_ui.take().expect("checked");
                        let mut close = false;
                        match key.code {
                            KeyCode::Esc | KeyCode::Char('q') => close = true,
                            KeyCode::Char('j') | KeyCode::Down => {
                                let shown = ui.rows.len().min(inbox::MAX_ROWS);
                                ui.cursor = (ui.cursor + 1).min(shown.saturating_sub(1));
                            }
                            KeyCode::Char('k') | KeyCode::Up => {
                                ui.cursor = ui.cursor.saturating_sub(1);
                            }
                            KeyCode::Char('r') => {
                                ui.rows =
                                    inbox::collect(&tree, &infos, &steps, &queues, &activity, now);
                                let shown = ui.rows.len().min(inbox::MAX_ROWS);
                                ui.cursor = ui.cursor.min(shown.saturating_sub(1));
                            }
                            KeyCode::Enter => {
                                let row = ui.rows.get(ui.cursor).cloned();
                                if let Some(row) = row {
                                    if let Some(reason) =
                                        inbox_jump_problem(&tree, &infos, tokens, &row.id)
                                    {
                                        set_notice(
                                            &mut notice,
                                            format!("no se puede saltar: {reason}"),
                                        );
                                    } else {
                                        close = true;
                                        tree.focus_session(&row.id);
                                        reattach_active(
                                            &mut panes,
                                            &mut tree,
                                            pipe,
                                            &infos,
                                            tokens,
                                            (cols, rows),
                                            terminal_focused,
                                        )
                                        .await?;
                                    }
                                }
                            }
                            _ => {}
                        }
                        if !close {
                            inbox_ui = Some(ui);
                        }
                        continue;
                    }
                    if broadcast_ui.is_some() && !is_detach_chord(key) {
                        let mut ui = broadcast_ui.take().expect("checked");
                        let mut close = false;
                        if let Some((message, ids)) = ui.pending.clone() {
                            match key.code {
                                KeyCode::Char('y' | 'Y') => {
                                    let mut failure = None;
                                    for id in &ids {
                                        if let Err(error) =
                                            queues.entry(id.clone()).or_default().enqueue(&message)
                                        {
                                            failure = Some(error);
                                            break;
                                        }
                                        trust.allow_retry(id);
                                    }
                                    if let Some(error) = failure {
                                        ui.notice = Some(format!("difundir: {error}"));
                                        ui.pending = None;
                                    } else {
                                        let first: String = message.chars().take(40).collect();
                                        set_notice(
                                            &mut notice,
                                            format!("difundido a {} paneles: {first}", ids.len()),
                                        );
                                        close = true;
                                    }
                                }
                                KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                                    ui.pending = None;
                                    ui.notice = None;
                                }
                                _ => {}
                            }
                        } else {
                            match ui.editor.handle_key(key.code, key.modifiers) {
                                KeyResult::Send => {
                                    match broadcast_plan::plan(
                                        &ui.targets,
                                        &queues,
                                        &ui.editor.text,
                                    ) {
                                        Broadcast::Queued { text, ids } => {
                                            ui.pending = Some((text, ids));
                                            ui.notice = None;
                                        }
                                        Broadcast::Rejected(reason) => ui.notice = Some(reason),
                                    }
                                }
                                KeyResult::Close => close = true,
                                _ => {}
                            }
                        }
                        if close {
                            broadcast_ui = None;
                        } else {
                            broadcast_ui = Some(ui);
                        }
                        continue;
                    }
                    if queue_ui.is_some() && !is_detach_chord(key) {
                        let mut ui = queue_ui.take().expect("checked");
                        let mut close = false;
                        if ui.list {
                            if let Some(expected) = ui.confirm {
                                match key.code {
                                    KeyCode::Char('y' | 'Y') => {
                                        let message = queues.get(&ui.id).and_then(|queue| {
                                            queue
                                                .entries()
                                                .iter()
                                                .find(|message| message.id == expected)
                                                .map(|message| message.text.clone())
                                        });
                                        if let Some(message) = message {
                                            let focused = tree.tab().state.focused;
                                            let attached = tree
                                                .tab()
                                                .state
                                                .panes
                                                .get(focused)
                                                .is_some_and(|meta| meta.id == ui.id);
                                            if attached {
                                                if let Some(pane) = panes.get_mut(focused) {
                                                    match send_queue_text(pane, &message).await {
                                                        Ok(()) => {
                                                            if let Some(queue) =
                                                                queues.get_mut(&ui.id)
                                                            {
                                                                if let Some(index) = queue
                                                                    .entries()
                                                                    .iter()
                                                                    .position(|entry| {
                                                                        entry.id == expected
                                                                    })
                                                                {
                                                                    queue.remove(index);
                                                                }
                                                            }
                                                            let first: String =
                                                                message.chars().take(40).collect();
                                                            set_notice(
                                                                &mut notice,
                                                                format!(
                                                                    "enviado a {}: {first}",
                                                                    ui.label
                                                                ),
                                                            );
                                                            ui.confirm = None;
                                                        }
                                                        Err(error) => set_notice(
                                                            &mut notice,
                                                            format!(
                                                                "no se pudo enviar: {}",
                                                                error.root_cause()
                                                            ),
                                                        ),
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                                        ui.confirm = None;
                                    }
                                    _ => {}
                                }
                            } else {
                                let count = queues.get(&ui.id).map_or(0, |queue| queue.len());
                                match key.code {
                                    KeyCode::Esc => ui.list = false,
                                    KeyCode::Char('j') | KeyCode::Down => {
                                        ui.cursor = (ui.cursor + 1).min(count.saturating_sub(1));
                                    }
                                    KeyCode::Char('k') | KeyCode::Up => {
                                        ui.cursor = ui.cursor.saturating_sub(1);
                                    }
                                    KeyCode::Char('x') => {
                                        if let Some(queue) = queues.get_mut(&ui.id) {
                                            if queue.remove(ui.cursor) {
                                                ui.cursor =
                                                    ui.cursor.min(queue.len().saturating_sub(1));
                                            }
                                        }
                                    }
                                    KeyCode::Char('e') => {
                                        if let Some(message) = queues
                                            .get(&ui.id)
                                            .and_then(|queue| queue.entries().get(ui.cursor))
                                        {
                                            ui.editor.load(&message.text);
                                            ui.editing_id = Some(message.id);
                                            ui.list = false;
                                        }
                                    }
                                    KeyCode::Enter => {
                                        if let Some(queue) = queues.get(&ui.id) {
                                            if let Some(message) = queue.entries().get(ui.cursor) {
                                                ui.confirm = Some(message.id);
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        } else {
                            if key.code == KeyCode::Tab && ui.editing_id.is_none() {
                                ui.list = true;
                            } else {
                                match ui.editor.handle_key(key.code, key.modifiers) {
                                    KeyResult::Send => {
                                        let supports = tree
                                            .tab()
                                            .state
                                            .panes
                                            .iter()
                                            .position(|meta| meta.id == ui.id)
                                            .and_then(|index| panes.get(index))
                                            .is_some_and(|pane| {
                                                pane.snapshot.modes.bracketed_paste
                                            });
                                        if let Some(id) = ui.editing_id {
                                            let result = queues
                                                .get_mut(&ui.id)
                                                .map(|queue| {
                                                    queue.replace(id, &ui.editor.text, supports)
                                                })
                                                .unwrap_or(Err("el mensaje ya no está"));
                                            match result {
                                                Ok(()) => {
                                                    trust.allow_retry(&ui.id);
                                                    ui.editor = message::Editor::new();
                                                    ui.editing_id = None;
                                                    ui.list = true;
                                                    ui.cursor = queues
                                                        .get(&ui.id)
                                                        .and_then(|queue| {
                                                            queue.entries().iter().position(
                                                                |message| message.id == id,
                                                            )
                                                        })
                                                        .unwrap_or(0);
                                                    set_notice(&mut notice, "mensaje actualizado");
                                                }
                                                Err(error) => {
                                                    set_notice(&mut notice, error.to_owned())
                                                }
                                            }
                                        } else {
                                            let queue = queues.entry(ui.id.clone()).or_default();
                                            match queue.enqueue_with(&ui.editor.text, supports) {
                                                Ok(()) => {
                                                    trust.allow_retry(&ui.id);
                                                    ui.editor = message::Editor::new();
                                                    ui.cursor = 0;
                                                    set_notice(&mut notice, "mensaje en cola");
                                                }
                                                Err(error) => {
                                                    set_notice(&mut notice, error.to_owned())
                                                }
                                            }
                                        }
                                    }
                                    KeyResult::Close => {
                                        if ui.editing_id.is_some() {
                                            ui.editing_id = None;
                                            ui.editor = message::Editor::new();
                                            ui.list = true;
                                        } else {
                                            close = true;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if close {
                            queue_ui = None;
                        } else {
                            queue_ui = Some(ui);
                        }
                        continue;
                    }
                    if fan_compare.is_some() && !is_detach_chord(key) {
                        let mut fan = fan_compare.take().expect("checked");
                        let mut close = false;
                        let mut copy: Option<String> = None;
                        if let Some(mut state) = fan.diff.take() {
                            let mut back = false;
                            let handled = annotation_key(
                                key.code,
                                &state,
                                &mut diff_notes,
                                &mut diff_editor,
                                &mut diff_annotation_list,
                                &mut diff_annotation_cursor,
                                &mut fan.diff_notice,
                                &mut copy,
                                &mut diff_annotation_filter,
                                &mut diff_annotation_editing,
                            );
                            if let Some(text) = copy.take() {
                                match copy::write_clipboard(&text).await {
                                    Ok(()) => fan.diff_notice = Some(format!("copiado: {text}")),
                                    Err(error) => {
                                        let reason: String = error
                                            .root_cause()
                                            .to_string()
                                            .chars()
                                            .take(80)
                                            .collect();
                                        fan.diff_notice = Some(format!("portapapeles: {reason}"));
                                    }
                                }
                            }
                            if !handled {
                                match key.code {
                                    KeyCode::Esc | KeyCode::Tab => back = true,
                                    KeyCode::Char('q') => close = true,
                                    KeyCode::Char('r') => {}
                                    KeyCode::Char('w') => {
                                        if let Some(entry) = fan.entries.get(fan.cursor) {
                                            let panel = PanelRef {
                                                label: entry.label.clone(),
                                                id: entry.id.clone(),
                                                dir: state.view.dir.clone(),
                                            };
                                            match mux_cwd
                                                .as_deref()
                                                .ok_or_else(|| {
                                                    "sin directorio de trabajo".to_owned()
                                                })
                                                .and_then(|repo| {
                                                    write_annotations(
                                                        repo,
                                                        &profile_dir,
                                                        &state.view,
                                                        &panel,
                                                        &diff_notes,
                                                    )
                                                }) {
                                                Ok(path) => {
                                                    fan.diff_notice = Some(format!(
                                                        "handoff en {}",
                                                        path.display()
                                                    ));
                                                    diff_export = Some(path);
                                                }
                                                Err(error) => {
                                                    fan.diff_notice = Some(error);
                                                    diff_export = None;
                                                }
                                            }
                                        }
                                    }
                                    _ => {
                                        if let Some(action) = diff_overlay::map_key(key.code) {
                                            diff_overlay::apply(&mut state, action);
                                            if action == DiffKey::CopyLine {
                                                match diff_line_ref(&state) {
                                                    Ok(text) => {
                                                        match copy::write_clipboard(&text).await {
                                                            Ok(()) => {
                                                                fan.diff_notice =
                                                                    Some(format!("copiado: {text}"))
                                                            }
                                                            Err(error) => {
                                                                let reason: String = error
                                                                    .root_cause()
                                                                    .to_string()
                                                                    .chars()
                                                                    .take(80)
                                                                    .collect();
                                                                fan.diff_notice = Some(format!(
                                                                    "portapapeles: {reason}"
                                                                ));
                                                            }
                                                        }
                                                    }
                                                    Err(error) => {
                                                        fan.diff_notice = Some(error.to_owned())
                                                    }
                                                }
                                            } else if action == DiffKey::Copy {
                                                if let Some(path) = diff_export
                                                    .as_ref()
                                                    .map(|path| path.display().to_string())
                                                    .or_else(|| {
                                                        state
                                                            .view
                                                            .files
                                                            .get(state.file)
                                                            .map(|file| file.path.clone())
                                                    })
                                                {
                                                    match copy::write_clipboard(&path).await {
                                                        Ok(()) => {
                                                            fan.diff_notice =
                                                                Some(format!("copiado: {path}"))
                                                        }
                                                        Err(error) => {
                                                            let reason: String = error
                                                                .root_cause()
                                                                .to_string()
                                                                .chars()
                                                                .take(80)
                                                                .collect();
                                                            fan.diff_notice = Some(format!(
                                                                "portapapeles: {reason}"
                                                            ));
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if back {
                                fan.diff = None;
                                fan.diff_notice = None;
                                diff_editor = None;
                                diff_annotation_list = false;
                                diff_annotation_filter.clear();
                                diff_annotation_editing = false;
                                diff_export = None;
                            } else if !close {
                                fan.diff = Some(state);
                            }
                        } else {
                            match key.code {
                                KeyCode::Esc | KeyCode::Char('q') => close = true,
                                KeyCode::Char('j') | KeyCode::Down => {
                                    fan.cursor =
                                        (fan.cursor + 1).min(fan.entries.len().saturating_sub(1));
                                }
                                KeyCode::Char('k') | KeyCode::Up => {
                                    fan.cursor = fan.cursor.saturating_sub(1);
                                }
                                KeyCode::Enter | KeyCode::Tab => {
                                    if let Some(entry) = fan.entries.get(fan.cursor) {
                                        if let Some(view) = &entry.view {
                                            diff_notes.reanchor(view);
                                            fan.diff = Some(DiffState {
                                                view: view.clone(),
                                                file: 0,
                                                line: 0,
                                            });
                                            fan.diff_notice = None;
                                            diff_editor = None;
                                            diff_annotation_list = false;
                                            diff_annotation_filter.clear();
                                            diff_annotation_editing = false;
                                            diff_export = None;
                                        }
                                    }
                                }
                                KeyCode::Char('r') => {
                                    let (entries, ms) = collect_fan_entries(
                                        &tree,
                                        &infos,
                                        tokens,
                                        mux_cwd.as_deref(),
                                    );
                                    for entry in &entries {
                                        if let Some(view) = &entry.view {
                                            diff_notes.reanchor(view);
                                        }
                                    }
                                    fan.rows = compare_fans(&entries);
                                    fan.summary = fan_summary(&fan.rows);
                                    fan.entries = entries;
                                    fan.elapsed_ms = ms;
                                    fan.cursor =
                                        fan.cursor.min(fan.entries.len().saturating_sub(1));
                                    fan.diff = None;
                                    fan.diff_notice = None;
                                }
                                _ => {}
                            }
                        }
                        if close {
                            fan_compare = None;
                        } else {
                            fan_compare = Some(fan);
                        }
                        continue;
                    }
                    if diff_open.is_some() && !is_detach_chord(key) {
                        let mut state = diff_open.take().expect("checked");
                        let mut close = false;
                        let mut copy: Option<String> = None;
                        let handled = annotation_key(
                            key.code,
                            &state,
                            &mut diff_notes,
                            &mut diff_editor,
                            &mut diff_annotation_list,
                            &mut diff_annotation_cursor,
                            &mut diff_notice,
                            &mut copy,
                            &mut diff_annotation_filter,
                            &mut diff_annotation_editing,
                        );
                        if !handled {
                            match key.code {
                                KeyCode::Char('w') => {
                                    let focused = tree.tab().state.focused;
                                    if let Some(meta) = tree.tab().state.panes.get(focused) {
                                        let id = meta.id.clone();
                                        let panel = PanelRef {
                                            label: "humano".to_owned(),
                                            id,
                                            dir: state.view.dir.clone(),
                                        };
                                        match mux_cwd
                                            .as_deref()
                                            .ok_or_else(|| "sin directorio de trabajo".to_owned())
                                            .and_then(|repo| {
                                                write_annotations(
                                                    repo,
                                                    &profile_dir,
                                                    &state.view,
                                                    &panel,
                                                    &diff_notes,
                                                )
                                            }) {
                                            Ok(path) => {
                                                diff_notice =
                                                    Some(format!("handoff en {}", path.display()));
                                                diff_export = Some(path);
                                            }
                                            Err(error) => {
                                                diff_notice = Some(error);
                                                diff_export = None;
                                            }
                                        }
                                    }
                                }
                                _ => {
                                    if let Some(action) = diff_overlay::map_key(key.code) {
                                        diff_overlay::apply(&mut state, action);
                                        match action {
                                            DiffKey::Close => close = true,
                                            DiffKey::Copy => {
                                                copy = diff_export
                                                    .as_ref()
                                                    .map(|path| path.display().to_string())
                                                    .or_else(|| {
                                                        state
                                                            .view
                                                            .files
                                                            .get(state.file)
                                                            .map(|file| file.path.clone())
                                                    });
                                            }
                                            DiffKey::CopyLine => match diff_line_ref(&state) {
                                                Ok(text) => copy = Some(text),
                                                Err(error) => diff_notice = Some(error.to_owned()),
                                            },
                                            DiffKey::Refresh => {
                                                state.view = collect_diff(&state.view.dir);
                                                diff_notes.reanchor(&state.view);
                                                state.file = 0;
                                                state.line = 0;
                                                diff_editor = None;
                                                diff_annotation_list = false;
                                                diff_annotation_filter.clear();
                                                diff_annotation_editing = false;
                                                diff_export = None;
                                                diff_notice = None;
                                            }
                                            DiffKey::Up
                                            | DiffKey::Down
                                            | DiffKey::PageUp
                                            | DiffKey::PageDown
                                            | DiffKey::First
                                            | DiffKey::Last
                                            | DiffKey::NextFile
                                            | DiffKey::PrevFile => {}
                                        }
                                    }
                                }
                            }
                        }
                        if close {
                            diff_notice = None;
                            diff_editor = None;
                            diff_annotation_list = false;
                            diff_annotation_filter.clear();
                            diff_annotation_editing = false;
                            diff_export = None;
                        } else {
                            if let Some(path) = copy {
                                match copy::write_clipboard(&path).await {
                                    Ok(()) => diff_notice = Some(format!("copiado: {path}")),
                                    Err(error) => {
                                        let reason: String = error
                                            .root_cause()
                                            .to_string()
                                            .chars()
                                            .take(80)
                                            .collect();
                                        diff_notice = Some(format!("portapapeles: {reason}"));
                                    }
                                }
                            }
                            diff_open = Some(state);
                        }
                        continue;
                    }
                    if history_open && !is_detach_chord(key) {
                        sync_history_cursor(
                            &notice,
                            &history_filter,
                            &mut history_cursor,
                            &mut history_focus,
                        );
                        if let Some(detail) = history_detail.clone() {
                            match key.code {
                                KeyCode::Char('y' | 'Y') => {
                                    let bytes = detail.text.len();
                                    match copy::write_clipboard(&detail.text).await {
                                        Ok(()) => {
                                            history_notice =
                                                Some(format!("copiado: {bytes} bytes"));
                                        }
                                        Err(error) => {
                                            let reason: String = error
                                                .root_cause()
                                                .to_string()
                                                .chars()
                                                .take(80)
                                                .collect();
                                            history_notice =
                                                Some(format!("portapapeles: {reason}"));
                                        }
                                    }
                                }
                                KeyCode::Char('i') | KeyCode::Esc => {
                                    history_detail = None;
                                    history_scroll = 0;
                                    history_notice = None;
                                }
                                KeyCode::Char('h') => {
                                    history_open = false;
                                    history_detail = None;
                                    history_notice = None;
                                    history_filter.clear();
                                    history_editing = false;
                                    history_focus = None;
                                }
                                KeyCode::Char('j') | KeyCode::Down => {
                                    history_scroll = history_scroll.saturating_add(1);
                                }
                                KeyCode::Char('k') | KeyCode::Up => {
                                    history_scroll = history_scroll.saturating_sub(1);
                                }
                                _ => {}
                            }
                            continue;
                        }
                        if history_editing {
                            match key.code {
                                KeyCode::Enter => {
                                    history_editing = false;
                                    history_notice = None;
                                }
                                KeyCode::Esc => {
                                    history_filter.clear();
                                    history_editing = false;
                                    history_notice = None;
                                }
                                KeyCode::Backspace => {
                                    history_filter.pop();
                                }
                                KeyCode::Char(ch)
                                    if !key
                                        .modifiers
                                        .contains(KeyModifiers::CONTROL | KeyModifiers::ALT)
                                        && history_filter.chars().count() < 40 =>
                                {
                                    history_filter.push(ch);
                                }
                                KeyCode::Down => {
                                    let visible =
                                        history_visible(notice.entries(), &history_filter);
                                    if !visible.is_empty() {
                                        history_cursor =
                                            (history_cursor + 1).min(visible.len() - 1);
                                        history_focus =
                                            Some(notice.entries()[visible[history_cursor]].clone());
                                    }
                                }
                                KeyCode::Up => {
                                    let visible =
                                        history_visible(notice.entries(), &history_filter);
                                    history_cursor = history_cursor.saturating_sub(1);
                                    history_focus = visible
                                        .get(history_cursor)
                                        .map(|&index| notice.entries()[index].clone());
                                }
                                _ => {}
                            }
                            sync_history_cursor(
                                &notice,
                                &history_filter,
                                &mut history_cursor,
                                &mut history_focus,
                            );
                            continue;
                        }
                        let visible = history_visible(notice.entries(), &history_filter);
                        let count = visible.len();
                        match key.code {
                            KeyCode::Esc | KeyCode::Char('h') => {
                                history_open = false;
                                history_notice = None;
                                history_filter.clear();
                                history_editing = false;
                                history_focus = None;
                            }
                            KeyCode::Char('/') => {
                                history_editing = true;
                                history_notice = None;
                            }
                            KeyCode::Char('j') | KeyCode::Down => {
                                if count > 0 {
                                    history_cursor = (history_cursor + 1).min(count - 1);
                                    history_focus =
                                        Some(notice.entries()[visible[history_cursor]].clone());
                                }
                            }
                            KeyCode::Char('k') | KeyCode::Up => {
                                history_cursor = history_cursor.saturating_sub(1);
                                history_focus = visible
                                    .get(history_cursor)
                                    .map(|&index| notice.entries()[index].clone());
                            }
                            KeyCode::Enter | KeyCode::Char('i') => {
                                if let Some(entry) = visible
                                    .get(history_cursor)
                                    .map(|&index| &notice.entries()[index])
                                {
                                    history_detail = Some(entry.clone());
                                    history_scroll = 0;
                                    history_notice = None;
                                }
                            }
                            KeyCode::Char('y') => {
                                if let Some(text) = visible
                                    .get(history_cursor)
                                    .map(|&index| notice.entries()[index].text.clone())
                                {
                                    let bytes = text.len();
                                    match copy::write_clipboard(&text).await {
                                        Ok(()) => {
                                            history_notice =
                                                Some(format!("copiado: {bytes} bytes"));
                                        }
                                        Err(error) => {
                                            let reason: String = error
                                                .root_cause()
                                                .to_string()
                                                .chars()
                                                .take(80)
                                                .collect();
                                            history_notice =
                                                Some(format!("portapapeles: {reason}"));
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                        continue;
                    }
                    if rename.is_some() && !is_detach_chord(key) {
                        let mut form = rename.take().expect("checked");
                        match key.code {
                            KeyCode::Enter => {
                                let outcome =
                                    crate::rename::validate(form.text()).and_then(|name| {
                                        match form.target {
                                            RenameTarget::Tab => tree.rename_active_tab(&name),
                                            RenameTarget::Workspace => {
                                                tree.rename_active_workspace(&name)
                                            }
                                        }
                                        .map(|()| name)
                                    });
                                match outcome {
                                    Ok(name) => {
                                        set_notice(
                                            &mut notice,
                                            format!("{} renombrado a {name}", form.target.label()),
                                        );
                                    }
                                    Err(error) => {
                                        form.error = Some(error.to_string());
                                        rename = Some(form);
                                    }
                                }
                            }
                            KeyCode::Esc => {}
                            KeyCode::Backspace => {
                                form.backspace();
                                form.error = None;
                                rename = Some(form);
                            }
                            KeyCode::Char(ch)
                                if !key
                                    .modifiers
                                    .contains(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                            {
                                if form.push(ch) {
                                    form.error = None;
                                }
                                rename = Some(form);
                            }
                            _ => rename = Some(form),
                        }
                        continue;
                    }
                    if help.open && !is_detach_chord(key) {
                        if help_action(key) == HelpAction::Close {
                            help.close();
                            set_notice(&mut notice, "ayuda cerrada");
                        }
                        continue;
                    }
                    if copy.active && !is_detach_chord(key) {
                        let focused = tree.tab().state.focused;
                        let id = tree.tab().state.panes[focused].id.clone();
                        if copy_pane.as_deref() != Some(id.as_str()) {
                            copy.exit();
                            copy_pane = None;
                            continue;
                        }
                        let (top, bottom, max_col) = copy_bounds(&panes[focused].snapshot);
                        let action = copy_action(key, copy.anchor.is_some());
                        match action {
                            CopyAction::Move(lines, cols) => {
                                copy.move_by(lines, cols, top, bottom, max_col);
                            }
                            CopyAction::PageUp | CopyAction::PageDown => {
                                let up = action == CopyAction::PageUp;
                                if up {
                                    panes[focused].emu.scroll_page_up();
                                } else {
                                    panes[focused].emu.scroll_page_down();
                                }
                                panes[focused].snapshot = panes[focused].emu.snapshot();
                                // The cursor follows the page: oldest visible
                                // line going up, newest visible line coming back.
                                let (top, bottom, max_col) = copy_bounds(&panes[focused].snapshot);
                                copy.move_by(
                                    if up { i32::MIN } else { i32::MAX },
                                    0,
                                    top,
                                    bottom,
                                    max_col,
                                );
                            }
                            CopyAction::Select => {
                                copy.toggle_select();
                                set_notice(
                                    &mut notice,
                                    if copy.anchor.is_some() {
                                        "selección iniciada"
                                    } else {
                                        "selección liberada"
                                    },
                                );
                            }
                            CopyAction::Cancel => {
                                copy.cancel_selection();
                                set_notice(&mut notice, "selección cancelada");
                            }
                            CopyAction::Exit => {
                                copy.exit();
                                copy_pane = None;
                                set_notice(&mut notice, "copia cerrada");
                            }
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
                                let text = panes[focused].emu.selected_text(range);
                                if text.is_empty() {
                                    set_notice(&mut notice, "nada que copiar");
                                } else {
                                    let lines = text.lines().count();
                                    let bytes = text.len();
                                    match copy::write_clipboard(&text).await {
                                        Ok(()) => set_notice(
                                            &mut notice,
                                            format!("copiadas {lines} líneas · {bytes} bytes"),
                                        ),
                                        Err(error) => set_notice(
                                            &mut notice,
                                            format!(
                                                "portapapeles: {}",
                                                error
                                                    .to_string()
                                                    .chars()
                                                    .take(80)
                                                    .collect::<String>()
                                            ),
                                        ),
                                    }
                                }
                                copy.exit();
                                copy_pane = None;
                            }
                            CopyAction::Ignore => {}
                        }
                        continue;
                    }
                    if search.open && !is_detach_chord(key) {
                        let focused = tree.tab().state.focused;
                        match key.code {
                            KeyCode::Esc => {
                                search.close();
                                set_notice(&mut notice, "búsqueda cerrada");
                            }
                            KeyCode::Enter => {
                                search.refresh(&panes[focused].emu);
                                match search.current() {
                                    Some(hit) => {
                                        panes[focused].emu.scroll_to_line(hit.line);
                                        panes[focused].snapshot = panes[focused].emu.snapshot();
                                        search_pane =
                                            Some(tree.tab().state.panes[focused].id.clone());
                                        set_notice(
                                            &mut notice,
                                            format!(
                                                "coincidencia {}/{}",
                                                search.index + 1,
                                                search.matches.len()
                                            ),
                                        );
                                    }
                                    None => set_notice(&mut notice, "sin coincidencias"),
                                }
                                search.close();
                            }
                            KeyCode::Backspace => {
                                if search.pop() {
                                    search.refresh(&panes[focused].emu);
                                }
                            }
                            KeyCode::Char(ch)
                                if !key
                                    .modifiers
                                    .contains(KeyModifiers::CONTROL | KeyModifiers::ALT)
                                    && search.push(ch) =>
                            {
                                search.refresh(&panes[focused].emu);
                            }
                            _ => {}
                        }
                        continue;
                    }
                    if pending_save {
                        pending_save = false;
                        if confirm_answer(key) == ConfirmAnswer::Yes {
                            let saved_at = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|elapsed| elapsed.as_secs())
                                .unwrap_or(0);
                            match save_layout(
                                &std::env::current_dir()?,
                                &profile_dir,
                                &tree,
                                &infos,
                                saved_at,
                            ) {
                                Ok(text) => {
                                    set_notice(&mut notice, text);
                                }
                                Err(error) => set_notice(
                                    &mut notice,
                                    format!("no se pudo guardar: {}", error.root_cause()),
                                ),
                            }
                        } else {
                            set_notice(&mut notice, "layout no guardado");
                        }
                        continue;
                    }
                    if let Some(id) = pending_confirm.take() {
                        let was_text = pending_text;
                        pending_text = false;
                        if confirm_answer(key) == ConfirmAnswer::Yes {
                            // The same yes also unlocks a delegated panel for
                            // this mux run. `confirm` ignores human panels.
                            trust.confirm(&id);
                            if let Some(pending) = pending_prompt.take() {
                                let text = pending.text;
                                let index =
                                    tree.tab().state.panes.iter().position(|pane| pane.id == id);
                                if let Some(index) = index {
                                    let bytes = paste_to_bytes(&text, panes[index].snapshot.modes);
                                    send_bytes(&mut panes[index], bytes).await?;
                                    set_notice(&mut notice, "prompt pegado (sin Enter)");
                                } else {
                                    set_notice(&mut notice, "panel ya no disponible");
                                }
                            } else if was_text {
                                set_notice(
                                    &mut notice,
                                    "panel habilitado; el mensaje sale al estar idle",
                                );
                            } else {
                                set_notice(&mut notice, "panel ajeno habilitado");
                            }
                        } else {
                            pending_prompt = None;
                            trust.decline(&id);
                            if was_text {
                                set_notice(
                                    &mut notice,
                                    "envío cancelado; el mensaje sigue en cola",
                                );
                            } else {
                                set_notice(&mut notice, "tecla descartada");
                            }
                        }
                        continue;
                    }
                    if picker.is_some() && !is_detach_chord(key) {
                        let (handled, mode) = {
                            let active = picker.as_mut().expect("picker checked above");
                            let handled = active.handle_key(key);
                            // Fill the form's read-only memory summary once, on
                            // the same keystroke that opens it. Later keys edit
                            // fields and never re-read the store.
                            if let Some(form) = active.new_session.as_mut() {
                                if form.memory.is_none() {
                                    form.memory = Some(memory_preview(
                                        memory_dir.as_deref(),
                                        memory_limit,
                                        memory_max_chars,
                                    ));
                                }
                            }
                            (handled, active.mode)
                        };
                        match handled {
                            PickerInput::None => {}
                            PickerInput::Cancel => {
                                fan_pending = None;
                                picker = None;
                            }
                            PickerInput::Confirm(ids) => {
                                // The reason has to be read before the picker goes.
                                let blocked = picker.as_ref().and_then(Picker::blocked_reason);
                                picker = None;
                                // Saved sessions are reopened from the sidecar:
                                // the entry id is not a live session id.
                                if mode == PickerMode::Reopen {
                                    // One row at a time: a disabled row opens
                                    // nothing and says why.
                                    if ids.is_empty() {
                                        let text = blocked.map_or_else(
                                            || "sin selección".to_owned(),
                                            |reason| format!("no se puede reabrir: {reason}"),
                                        );
                                        set_notice(&mut notice, text);
                                        continue;
                                    }
                                    let saved = ids.first().and_then(|id| {
                                        mux_last::load(&profile_dir)
                                            .into_iter()
                                            .find(|entry| &entry.id == id)
                                    });
                                    // The sidecar stores a canonical cwd; resolving
                                    // it again means the spawn directory is the one
                                    // that was checked, never a relative guess.
                                    let ready = saved.map(|entry| {
                                        let cwd = std::fs::canonicalize(&entry.cwd)
                                            .ok()
                                            .filter(|path| path.is_dir())
                                            // cmd.exe rejects `\\?\` as its
                                            // working directory.
                                            .map(crate::serve::projects::share_path);
                                        (entry, cwd)
                                    });
                                    match ready {
                                        Some((entry, Some(cwd))) => {
                                            let params = json!({
                                                "command": entry.command,
                                                "cols": cols,
                                                "rows": rows,
                                                "cwd": cwd.to_string_lossy(),
                                                "title": entry.title,
                                            });
                                            match control
                                                .request(request("session.create", params))
                                                .await
                                            {
                                                Ok(response) => {
                                                    if let Some(error) = response.get("error") {
                                                        let reason = error.as_str().map_or_else(
                                                            || error.to_string(),
                                                            str::to_owned,
                                                        );
                                                        set_notice(
                                                            &mut notice,
                                                            format!("no se pudo crear: {reason}"),
                                                        );
                                                    } else {
                                                        match serde_json::from_value::<SessionInfo>(
                                                            response,
                                                        ) {
                                                            Ok(info) => {
                                                                let id = info.id.clone();
                                                                states.insert(
                                                                    id.clone(),
                                                                    info.state.clone(),
                                                                );
                                                                infos.insert(id.clone(), info);
                                                                let layout =
                                                                    tree.tab().state.layout;
                                                                match tree
                                                                    .add_tab(vec![id], layout)
                                                                {
                                                                    Ok(()) => set_notice(
                                                                        &mut notice,
                                                                        "sesión reabierta · tab nuevo",
                                                                    ),
                                                                    Err(error) => set_notice(
                                                                        &mut notice,
                                                                        format!(
                                                                            "reabierta, pero no en tab: {}",
                                                                            error.root_cause()
                                                                        ),
                                                                    ),
                                                                }
                                                                reattach_active(
                                                                    &mut panes,
                                                                    &mut tree,
                                                                    pipe,
                                                                    &infos,
                                                                    tokens,
                                                                    (cols, rows),
                                                                    terminal_focused,
                                                                )
                                                                .await?;
                                                            }
                                                            Err(error) => set_notice(
                                                                &mut notice,
                                                                format!(
                                                                    "respuesta inválida: {error}"
                                                                ),
                                                            ),
                                                        }
                                                    }
                                                }
                                                Err(error) => set_notice(
                                                    &mut notice,
                                                    format!(
                                                        "no se pudo crear: {}",
                                                        error.root_cause()
                                                    ),
                                                ),
                                            }
                                        }
                                        Some((_, None)) => set_notice(&mut notice, "cwd no existe"),
                                        None => set_notice(&mut notice, "sesión desconocida"),
                                    }
                                    continue;
                                }
                                let ids: Vec<String> = ids
                                    .into_iter()
                                    .filter(|id| {
                                        infos.get(id).is_none_or(|info| attachable(info, tokens))
                                    })
                                    .collect();
                                if ids.is_empty() {
                                    set_notice(&mut notice, "sin selección");
                                } else {
                                    match mode {
                                        PickerMode::NewTab => {
                                            let layout = tree.tab().state.layout;
                                            tree.add_tab(ids, layout)?;
                                            set_notice(&mut notice, "tab creado");
                                        }
                                        PickerMode::AddToTab => {
                                            let added = tree.add_ids_to_active_tab(ids);
                                            set_notice(&mut notice, format!("{added} agregadas"));
                                        }
                                        // Reopen is handled before this branch:
                                        // its ids are sidecar entries, not live
                                        // sessions.
                                        PickerMode::Reopen => {}
                                    }
                                    reattach_active(
                                        &mut panes,
                                        &mut tree,
                                        pipe,
                                        &infos,
                                        tokens,
                                        (cols, rows),
                                        terminal_focused,
                                    )
                                    .await?;
                                }
                            }
                            PickerInput::Copy(text) => {
                                let bytes = text.len();
                                match copy::write_clipboard(&text).await {
                                    Ok(()) => {
                                        let message = format!("copiado: {bytes} bytes");
                                        match picker
                                            .as_mut()
                                            .filter(|active| active.inventory.is_some())
                                        {
                                            Some(active) => active.set_inventory_notice(message),
                                            None => set_notice(&mut notice, message),
                                        }
                                    }
                                    Err(error) => {
                                        let reason: String = error
                                            .root_cause()
                                            .to_string()
                                            .chars()
                                            .take(80)
                                            .collect();
                                        let message = format!("portapapeles: {reason}");
                                        match picker
                                            .as_mut()
                                            .filter(|active| active.inventory.is_some())
                                        {
                                            Some(active) => active.set_inventory_notice(message),
                                            None => set_notice(&mut notice, message),
                                        }
                                    }
                                }
                            }
                            PickerInput::Refresh => {
                                let entries = load_picker_entries(
                                    &mut control,
                                    &mut infos,
                                    &mut states,
                                    &profile_dir,
                                    profile_config.as_ref(),
                                    plain,
                                    tokens,
                                    &steps,
                                    &pane_annotations,
                                    &pane_trace,
                                )
                                .await?;
                                let live: HashSet<String> = infos.keys().cloned().collect();
                                let removed = tree.retain_sessions(&live);
                                let pruned = tree.prune_empty();
                                if removed > 0 || pruned > 0 {
                                    if tree.is_empty() {
                                        empty_tree_exit(
                                            &mut notice,
                                            &profile_dir,
                                            &tree,
                                            &infos,
                                            &last_live,
                                        )?;
                                    }
                                    reattach_active(
                                        &mut panes,
                                        &mut tree,
                                        pipe,
                                        &infos,
                                        tokens,
                                        (cols, rows),
                                        terminal_focused,
                                    )
                                    .await?;
                                }
                                if entries.is_empty() {
                                    picker = None;
                                    set_notice(&mut notice, "sin sesiones");
                                } else if let Some(active) = picker.as_mut() {
                                    active.replace_entries(entries);
                                    set_notice(
                                        &mut notice,
                                        if removed > 0 {
                                            format!("picker actualizado · {removed} muertos")
                                        } else {
                                            "picker actualizado".to_owned()
                                        },
                                    );
                                }
                            }
                            PickerInput::Close(ids) => {
                                let mut wanted: Vec<String> = Vec::new();
                                for id in ids {
                                    if infos.contains_key(&id) && !wanted.contains(&id) {
                                        wanted.push(id);
                                    }
                                }
                                if wanted.is_empty() {
                                    set_notice(&mut notice, "la sesión ya no está");
                                    continue;
                                }
                                if wanted.iter().any(|id| {
                                    infos.get(id).is_some_and(|info| {
                                        info.delegated && !tokens.contains_key(id)
                                    })
                                }) {
                                    set_notice(
                                        &mut notice,
                                        "paneles delegados sin token: usa --token ID=TOKEN",
                                    );
                                    continue;
                                }
                                let in_tree = wanted
                                    .iter()
                                    .filter(|id| tree.locate_session(id).is_some())
                                    .count();
                                if tree.pane_count() > 0 && in_tree == tree.pane_count() {
                                    set_notice(
                                        &mut notice,
                                        "no se puede cerrar el último panel del mux",
                                    );
                                    continue;
                                }
                                let mut closed = 0;
                                let mut failures: Vec<String> = Vec::new();
                                for id in &wanted {
                                    match control
                                        .request(request("session.close", close_params(id, tokens)))
                                        .await
                                    {
                                        Ok(response)
                                            if response.get("ok").and_then(Value::as_bool)
                                                == Some(true) =>
                                        {
                                            infos.remove(id);
                                            states.remove(id);
                                            steps.remove(id);
                                            pane_annotations.remove(id);
                                            pane_trace.remove(id);
                                            tree.remove_session(id);
                                            closed += 1;
                                        }
                                        Ok(response) => {
                                            let reason = response
                                                .get("error")
                                                .and_then(Value::as_str)
                                                .unwrap_or("sin confirmación");
                                            failures.push(reason.chars().take(80).collect());
                                        }
                                        Err(error) => failures.push(
                                            error
                                                .root_cause()
                                                .to_string()
                                                .chars()
                                                .take(80)
                                                .collect(),
                                        ),
                                    }
                                }
                                let pruned = tree.prune_empty();
                                if closed > 0 {
                                    picker = None;
                                    if tree.is_empty() {
                                        empty_tree_exit(
                                            &mut notice,
                                            &profile_dir,
                                            &tree,
                                            &infos,
                                            &last_live,
                                        )?;
                                    }
                                    if in_tree > 0 || pruned > 0 {
                                        reattach_active(
                                            &mut panes,
                                            &mut tree,
                                            pipe,
                                            &infos,
                                            tokens,
                                            (cols, rows),
                                            terminal_focused,
                                        )
                                        .await?;
                                    }
                                }
                                if failures.is_empty() {
                                    set_notice(
                                        &mut notice,
                                        if closed == 1 {
                                            "sesión cerrada".to_owned()
                                        } else {
                                            format!("{closed} sesiones cerradas")
                                        },
                                    );
                                } else if closed == 0 {
                                    set_notice(
                                        &mut notice,
                                        format!("no se pudo cerrar: {}", failures[0]),
                                    );
                                } else {
                                    set_notice(
                                        &mut notice,
                                        format!(
                                            "cerradas {closed} · {} falló: {}",
                                            failures.len(),
                                            failures[0]
                                        ),
                                    );
                                }
                            }
                            PickerInput::Retire(pending) => match retire_pending(pending, &infos) {
                                Some(pending) => {
                                    if let Some(active) = picker.as_mut() {
                                        active.begin_retire_confirm(pending);
                                    }
                                }
                                None => set_notice(
                                    &mut notice,
                                    "worktree desconocido; usa harpe delegate list",
                                ),
                            },
                            PickerInput::RetireConfirmed(id) => {
                                let Some(worktree) =
                                    infos.get(&id).and_then(|info| info.worktree.clone())
                                else {
                                    set_notice(
                                        &mut notice,
                                        "worktree desconocido; usa harpe delegate list",
                                    );
                                    continue;
                                };
                                let Some(token) = tokens.get(&id).cloned() else {
                                    set_notice(
                                        &mut notice,
                                        "panel delegado sin token: usa --token ID=TOKEN",
                                    );
                                    continue;
                                };
                                // The daemon closes first and then removes the
                                // worktree with the same motor as the CLI.
                                let response = match control
                                    .request(request(
                                        "session.retire",
                                        json!({
                                            "id": id,
                                            "token": token,
                                            "approve": true,
                                        }),
                                    ))
                                    .await
                                {
                                    Ok(response) => response,
                                    Err(error) => {
                                        set_notice(
                                            &mut notice,
                                            format!("retirar: {}", error.root_cause()),
                                        );
                                        continue;
                                    }
                                };
                                let worktree = response
                                    .get("worktree")
                                    .and_then(Value::as_str)
                                    .map(PathBuf::from)
                                    .unwrap_or(worktree);
                                let ok = response.get("ok").and_then(Value::as_bool) == Some(true);
                                let closed =
                                    response.get("closed").and_then(Value::as_bool) == Some(true);
                                if !ok && !closed {
                                    let reason = response
                                        .get("error")
                                        .and_then(Value::as_str)
                                        .unwrap_or("sin confirmación");
                                    set_notice(
                                        &mut notice,
                                        format!(
                                            "retirar: {}",
                                            reason.chars().take(80).collect::<String>()
                                        ),
                                    );
                                    continue;
                                }
                                // The daemon already closed the panel; on
                                // success it also removed the worktree.
                                infos.remove(&id);
                                states.remove(&id);
                                steps.remove(&id);
                                pane_annotations.remove(&id);
                                pane_trace.remove(&id);
                                tokens.remove(&id);
                                tree.remove_session(&id);
                                tree.prune_empty();
                                if tree.is_empty() {
                                    empty_tree_exit(
                                        &mut notice,
                                        &profile_dir,
                                        &tree,
                                        &infos,
                                        &last_live,
                                    )?;
                                }
                                reattach_active(
                                    &mut panes,
                                    &mut tree,
                                    pipe,
                                    &infos,
                                    tokens,
                                    (cols, rows),
                                    terminal_focused,
                                )
                                .await?;
                                picker = None;
                                if ok {
                                    set_notice(&mut notice, retire_notice(&worktree));
                                } else {
                                    let reason = response
                                        .get("error")
                                        .and_then(Value::as_str)
                                        .unwrap_or("sin confirmación");
                                    set_notice(
                                        &mut notice,
                                        format!(
                                            "panel cerrado; {} queda en disco: {}",
                                            worktree_name(&worktree),
                                            reason.chars().take(80).collect::<String>()
                                        ),
                                    );
                                }
                            }
                            PickerInput::Outcome(id) => {
                                if outcome_target(&id, &infos).is_none() {
                                    set_notice(
                                        &mut notice,
                                        "worktree desconocido; usa harpe delegate outcome",
                                    );
                                    continue;
                                }
                                if let Some(active) = picker.as_mut() {
                                    active.begin_outcome(id);
                                }
                            }
                            PickerInput::RecordOutcome { id, verdict, note } => {
                                let Some((worktree, repo)) = outcome_target(&id, &infos) else {
                                    let message =
                                        "worktree desconocido; usa harpe delegate outcome";
                                    if let Some(active) = picker.as_mut() {
                                        active.set_outcome_error(message);
                                    } else {
                                        set_notice(&mut notice, message);
                                    }
                                    continue;
                                };
                                // Same local audit and validations as the CLI
                                // `delegate outcome`; no daemon method.
                                match record_delegation(
                                    &repo.join(".harpe"),
                                    &worktree,
                                    None,
                                    verdict,
                                    &note,
                                ) {
                                    Ok(_) => {
                                        picker = None;
                                        set_notice(
                                            &mut notice,
                                            format!("resultado: {}", verdict.label()),
                                        );
                                    }
                                    Err(error) => {
                                        if let Some(active) = picker.as_mut() {
                                            active
                                                .set_outcome_error(error.root_cause().to_string());
                                        }
                                    }
                                }
                            }
                            PickerInput::Inventory => {
                                let Some(repo) = mux_cwd.clone() else {
                                    set_notice(&mut notice, "delegaciones: cwd desconocido");
                                    continue;
                                };
                                match delegation_list(&repo.join(".harpe")) {
                                    Ok(inventory) => {
                                        if let Some(active) = picker.as_mut() {
                                            active.show_inventory(inventory_view(&inventory));
                                        }
                                    }
                                    Err(error) => set_notice(
                                        &mut notice,
                                        format!("delegaciones: {}", error.root_cause()),
                                    ),
                                }
                            }
                            PickerInput::InventoryRetire(row) => {
                                let Some(worktree) = row.worktree.clone() else {
                                    if let Some(active) = picker.as_mut() {
                                        active.set_inventory_notice("sin ruta; no se retira");
                                    }
                                    continue;
                                };
                                match inventario_retire_plan(&worktree, &infos, tokens) {
                                    InventoryRetirePlan::SinPanel => {
                                        if let Some(active) = picker.as_mut() {
                                            active.begin_inventory_retire(row, None);
                                        }
                                    }
                                    InventoryRetirePlan::Vivo { id, .. } => {
                                        if let Some(active) = picker.as_mut() {
                                            active.begin_inventory_retire(row, Some(id));
                                        }
                                    }
                                    InventoryRetirePlan::SinToken { id } => {
                                        let short: String = id.chars().take(8).collect();
                                        if let Some(active) = picker.as_mut() {
                                            active.set_inventory_notice(format!(
                                                "panel vivo {short}; usa harpe server retire \
                                                 {id} --token <token>"
                                            ));
                                        }
                                    }
                                    InventoryRetirePlan::Ambiguo => {
                                        if let Some(active) = picker.as_mut() {
                                            active.set_inventory_notice(
                                                "varias sesiones vivas sobre esa ruta; no se retira",
                                            );
                                        }
                                    }
                                }
                            }
                            PickerInput::InventoryRetireConfirmed { worktree, session } => {
                                // Repeat the check against a fresh session.list
                                // right before closing or removing anything.
                                let fresh = control
                                    .request(request("session.list", json!({})))
                                    .await
                                    .ok()
                                    .and_then(|response| {
                                        serde_json::from_value::<Vec<SessionInfo>>(response).ok()
                                    });
                                let Some(fresh) = fresh else {
                                    if let Some(active) = picker.as_mut() {
                                        active.cancel_inventory_retire();
                                        active.set_inventory_notice(
                                            "no se pudo releer session.list; no se retira",
                                        );
                                    }
                                    continue;
                                };
                                let fresh: HashMap<String, SessionInfo> = fresh
                                    .into_iter()
                                    .map(|info| (info.id.clone(), info))
                                    .collect();
                                let live = live_delegations(&worktree, &fresh);
                                if live.len() > 1 {
                                    if let Some(active) = picker.as_mut() {
                                        active.cancel_inventory_retire();
                                        active.set_inventory_notice(
                                            "varias sesiones vivas sobre esa ruta; no se retira",
                                        );
                                    }
                                    continue;
                                }
                                let Some(repo) = mux_cwd.clone() else {
                                    set_notice(&mut notice, "delegaciones: cwd desconocido");
                                    continue;
                                };

                                if let Some(focused) = &session {
                                    // A different live panel is not ours to close.
                                    if live.iter().any(|info| info.id != *focused) {
                                        if let Some(active) = picker.as_mut() {
                                            active.cancel_inventory_retire();
                                            active.set_inventory_notice(
                                                "varias sesiones vivas sobre esa ruta; no se retira",
                                            );
                                        }
                                        continue;
                                    }
                                    if live.is_empty() {
                                        if let Some(active) = picker.as_mut() {
                                            active.cancel_inventory_retire();
                                            match delegation_list(&repo.join(".harpe")) {
                                                Ok(inventory) => active
                                                    .show_inventory(inventory_view(&inventory)),
                                                Err(error) => active.set_inventory_notice(format!(
                                                    "delegaciones: {}",
                                                    error.root_cause()
                                                )),
                                            }
                                            active.set_inventory_notice(
                                                "la sesión ya no está; inventario recargado",
                                            );
                                        }
                                        continue;
                                    }
                                    let Some(token) = tokens.get(focused).cloned() else {
                                        let short: String = focused.chars().take(8).collect();
                                        if let Some(active) = picker.as_mut() {
                                            active.cancel_inventory_retire();
                                            active.set_inventory_notice(format!(
                                                "panel vivo {short}; usa harpe server retire \
                                                 {focused} --token <token>"
                                            ));
                                        }
                                        continue;
                                    };
                                    let response = match control
                                        .request(request(
                                            "session.retire",
                                            json!({
                                                "id": focused,
                                                "token": token,
                                                "approve": true,
                                            }),
                                        ))
                                        .await
                                    {
                                        Ok(response) => response,
                                        Err(error) => {
                                            if let Some(active) = picker.as_mut() {
                                                active.cancel_inventory_retire();
                                                active.set_inventory_notice(format!(
                                                    "no se retiró: {}",
                                                    error.root_cause()
                                                ));
                                            }
                                            continue;
                                        }
                                    };
                                    let ok =
                                        response.get("ok").and_then(Value::as_bool) == Some(true);
                                    let closed = response.get("closed").and_then(Value::as_bool)
                                        == Some(true);
                                    if !ok && !closed {
                                        let reason = response
                                            .get("error")
                                            .and_then(Value::as_str)
                                            .unwrap_or("sin confirmación");
                                        if let Some(active) = picker.as_mut() {
                                            active.cancel_inventory_retire();
                                            active.set_inventory_notice(format!(
                                                "no se retiró: {}",
                                                reason.chars().take(80).collect::<String>()
                                            ));
                                        }
                                        continue;
                                    }
                                    let worktree = response
                                        .get("worktree")
                                        .and_then(Value::as_str)
                                        .map(PathBuf::from)
                                        .unwrap_or(worktree);
                                    infos.remove(focused);
                                    states.remove(focused);
                                    steps.remove(focused);
                                    pane_annotations.remove(focused);
                                    pane_trace.remove(focused);
                                    tokens.remove(focused);
                                    tree.remove_session(focused);
                                    tree.prune_empty();
                                    if tree.is_empty() {
                                        empty_tree_exit(
                                            &mut notice,
                                            &profile_dir,
                                            &tree,
                                            &infos,
                                            &last_live,
                                        )?;
                                    }
                                    reattach_active(
                                        &mut panes,
                                        &mut tree,
                                        pipe,
                                        &infos,
                                        tokens,
                                        (cols, rows),
                                        terminal_focused,
                                    )
                                    .await?;
                                    let message = if ok {
                                        retire_notice(&worktree)
                                    } else {
                                        let reason = response
                                            .get("error")
                                            .and_then(Value::as_str)
                                            .unwrap_or("sin confirmación");
                                        format!(
                                            "panel cerrado; {} queda en disco: {}",
                                            worktree_name(&worktree),
                                            reason.chars().take(80).collect::<String>()
                                        )
                                    };
                                    if let Some(active) = picker.as_mut() {
                                        active.cancel_inventory_retire();
                                        match delegation_list(&repo.join(".harpe")) {
                                            Ok(inventory) => {
                                                active.show_inventory(inventory_view(&inventory))
                                            }
                                            Err(error) => active.set_inventory_notice(format!(
                                                "delegaciones: {}",
                                                error.root_cause()
                                            )),
                                        }
                                        active.set_inventory_notice(message);
                                    }
                                } else {
                                    // No panel when the modal opened; one may
                                    // have appeared since.
                                    if !live.is_empty() {
                                        let message = if live.len() > 1 {
                                            "varias sesiones vivas sobre esa ruta; no se retira"
                                                .to_owned()
                                        } else {
                                            live_panel_notice(live[0], tokens)
                                        };
                                        if let Some(active) = picker.as_mut() {
                                            active.cancel_inventory_retire();
                                            active.set_inventory_notice(message);
                                        }
                                        continue;
                                    }
                                    match remove_delegation(
                                        &repo,
                                        &repo.join(".harpe"),
                                        &worktree,
                                        true,
                                    ) {
                                        Ok(_) => {
                                            let message = retire_notice(&worktree);
                                            if let Some(active) = picker.as_mut() {
                                                active.cancel_inventory_retire();
                                                match delegation_list(&repo.join(".harpe")) {
                                                    Ok(inventory) => active
                                                        .show_inventory(inventory_view(&inventory)),
                                                    Err(error) => {
                                                        active.set_inventory_notice(format!(
                                                            "delegaciones: {}",
                                                            error.root_cause()
                                                        ))
                                                    }
                                                }
                                                active.set_inventory_notice(message);
                                            }
                                        }
                                        Err(error) => {
                                            if let Some(active) = picker.as_mut() {
                                                active.cancel_inventory_retire();
                                                active.set_inventory_notice(format!(
                                                    "no se retiró: {}",
                                                    error.root_cause()
                                                ));
                                            }
                                        }
                                    }
                                }
                            }
                            PickerInput::BeginDelegate { id, command } => {
                                fan_pending = None;
                                if infos.get(&id).is_some_and(|info| info.delegated)
                                    || tokens.contains_key(&id)
                                {
                                    if let Err(error) = fanout::fan_allowed(true) {
                                        set_notice(&mut notice, error.to_string());
                                    }
                                    continue;
                                }
                                let Some(repo) = mux_cwd.clone() else {
                                    set_notice(&mut notice, "delegar: cwd desconocido");
                                    continue;
                                };
                                let paths = project_paths(&repo);
                                let tasks = tasks_or_notice(&repo, &mut notice);
                                if let Some(active) = picker.as_mut() {
                                    active.begin_delegate_form(command, paths, tasks);
                                }
                            }
                            PickerInput::PlanDelegate(form) => {
                                fan_pending = None;
                                let Some(repo) = mux_cwd.clone() else {
                                    set_notice(&mut notice, "delegar: cwd desconocido");
                                    continue;
                                };
                                if form.commands.is_empty() {
                                    set_notice(&mut notice, "comando vacío");
                                    continue;
                                }
                                let focused = tree.tab().state.focused;
                                let Some(parent) = tree
                                    .tab()
                                    .state
                                    .panes
                                    .get(focused)
                                    .map(|pane| pane.id.clone())
                                else {
                                    set_notice(&mut notice, "delegar: sin panel padre");
                                    continue;
                                };
                                if form.commands.len() > 1 {
                                    if form.command.trim().is_empty() {
                                        set_notice(
                                            &mut notice,
                                            "fan-out: el comando 1 no puede estar vacío",
                                        );
                                        continue;
                                    }
                                    if let Err(error) = fanout::fan_allowed(
                                        infos.get(&parent).is_some_and(|info| info.delegated),
                                    ) {
                                        set_notice(&mut notice, error.to_string());
                                        continue;
                                    }
                                    let batch = match plan_fan_batch(&repo, &form, &parent) {
                                        Ok(batch) => batch,
                                        Err(error) => {
                                            set_notice(
                                                &mut notice,
                                                format!("fan: {}", error.root_cause()),
                                            );
                                            continue;
                                        }
                                    };
                                    let base = fanout::fan_tab_name(&batch[0].candidate, &[]);
                                    let taken = tree.workspaces.iter().flat_map(|workspace| {
                                        workspace.tabs.iter().map(|tab| tab.name.clone())
                                    });
                                    if taken.into_iter().any(|name| name == base) {
                                        set_notice(
                                            &mut notice,
                                            format!("fan: ya hay un tab {base}"),
                                        );
                                        continue;
                                    }
                                    let first = batch[0].clone();
                                    fan_pending = Some(Box::new(batch));
                                    if let Some(active) = picker.as_mut() {
                                        active.begin_delegate_confirm(first);
                                    }
                                    continue;
                                }
                                let original_command = form.command.clone();
                                let command = match split_command_line(&form.command) {
                                    Ok(command)
                                        if command
                                            .first()
                                            .is_some_and(|program| !program.is_empty()) =>
                                    {
                                        command
                                    }
                                    Ok(_) => {
                                        set_notice(&mut notice, "comando vacío");
                                        continue;
                                    }
                                    Err(message) => {
                                        set_notice(&mut notice, message);
                                        continue;
                                    }
                                };
                                let request = delegate_request(&repo, &form);
                                let plan = match plan_delegation(&request) {
                                    Ok(plan) => plan,
                                    Err(error) => {
                                        set_notice(
                                            &mut notice,
                                            format!("delegar: {}", error.root_cause()),
                                        );
                                        continue;
                                    }
                                };
                                if !plan.safe {
                                    set_notice(&mut notice, "delegar: el worktree ya existe");
                                    continue;
                                }
                                let command = match with_handoff(command, &plan.prompt) {
                                    Ok(command) => command,
                                    Err(error) => {
                                        set_notice(
                                            &mut notice,
                                            format!("delegar: {}", error.root_cause()),
                                        );
                                        continue;
                                    }
                                };
                                let pending = PendingDelegate {
                                    parent,
                                    command,
                                    original_command,
                                    reason: plan.reason.label().to_owned(),
                                    task: plan.task.clone(),
                                    paths: request.paths.clone(),
                                    worktree: plan.worktree,
                                    candidate: plan.candidate,
                                    files: plan.files,
                                    bytes: plan.bytes,
                                    panel_index: 0,
                                    warnings: plan.warnings,
                                    prompt: plan.prompt,
                                    fan: None,
                                };
                                if let Some(active) = picker.as_mut() {
                                    active.begin_delegate_confirm(pending);
                                }
                            }
                            PickerInput::Delegate(pending) => {
                                let batch = fan_pending
                                    .take()
                                    .map(|batch| *batch)
                                    .unwrap_or_else(|| vec![pending.clone()]);
                                let multi = batch.len() > 1;
                                let total = batch.len();
                                let frozen = batch[0].candidate.clone();
                                let Some(repo) = mux_cwd.clone() else {
                                    set_notice(&mut notice, "delegar: cwd desconocido");
                                    continue;
                                };

                                // Apply every sibling before launching any panel:
                                // a later failure leaves worktrees, never orphan
                                // panels from a half-applied group.
                                let mut applied_group = Vec::with_capacity(total);
                                let mut aborted = false;
                                for (index, sibling) in batch.iter().enumerate() {
                                    let apply_request = delegate_apply_request(&repo, sibling);
                                    let applied = match apply_delegation(&apply_request, true) {
                                        Ok(applied) => applied,
                                        Err(error) => {
                                            set_notice(
                                                &mut notice,
                                                if multi {
                                                    fanout::fan_partial(
                                                        index,
                                                        total,
                                                        &error.root_cause().to_string(),
                                                    )
                                                } else {
                                                    format!("delegar: {}", error.root_cause())
                                                },
                                            );
                                            aborted = true;
                                            break;
                                        }
                                    };
                                    if applied.candidate != frozen {
                                        set_notice(
                                            &mut notice,
                                            if multi {
                                                fanout::fan_partial(
                                                    index,
                                                    total,
                                                    "el candidato cambió",
                                                )
                                            } else {
                                                format!(
                                                    "delegar: el candidato cambió; worktree en {}",
                                                    applied.worktree.display()
                                                )
                                            },
                                        );
                                        aborted = true;
                                        break;
                                    }
                                    applied_group.push((sibling.clone(), applied));
                                }
                                if aborted {
                                    continue;
                                }

                                let mut launched: Vec<(String, usize)> = Vec::new();
                                for (index, (sibling, applied)) in applied_group.iter().enumerate()
                                {
                                    let worktree = applied.worktree.clone();
                                    let worktree_label = worktree.display().to_string();
                                    let params = json!({
                                        "id": sibling.parent,
                                        "token": tokens.get(&sibling.parent).cloned(),
                                        "worktree": worktree.clone(),
                                        "repo": repo,
                                        "allow_inside": false,
                                        "command": sibling.command.clone(),
                                        "prompt": sibling.prompt,
                                        "reason": sibling.reason,
                                        "task": sibling.task,
                                        "candidate": sibling.candidate,
                                        "approve": true,
                                        "panels": index + 1,
                                        "cols": cols,
                                        "rows": rows,
                                    });
                                    match control.request(request("session.delegate", params)).await
                                    {
                                        Ok(response) => {
                                            if let Some(error) = response.get("error") {
                                                let reason = error.as_str().map_or_else(
                                                    || error.to_string(),
                                                    str::to_owned,
                                                );
                                                set_notice(
                                                    &mut notice,
                                                    format!(
                                                        "worktree {worktree_label}; panel no lanzado: {reason}"
                                                    ),
                                                );
                                                continue;
                                            }
                                            let Some(id) = response
                                                .get("id")
                                                .and_then(Value::as_str)
                                                .map(str::to_owned)
                                            else {
                                                set_notice(
                                                    &mut notice,
                                                    "delegar: respuesta sin id de panel",
                                                );
                                                continue;
                                            };
                                            let Some(token) =
                                                response.get("token").and_then(Value::as_str)
                                            else {
                                                set_notice(
                                                    &mut notice,
                                                    "delegar: respuesta sin token de panel",
                                                );
                                                continue;
                                            };
                                            tokens.insert(id.clone(), token.to_owned());
                                            launched.push((id, index));
                                        }
                                        Err(error) => set_notice(
                                            &mut notice,
                                            format!(
                                                "worktree {worktree_label}; panel no lanzado: {}",
                                                error.root_cause()
                                            ),
                                        ),
                                    }
                                }
                                if launched.is_empty() {
                                    set_notice(&mut notice, "delegar: sin paneles nuevos");
                                    continue;
                                }

                                // Refresh once so attach and rendering see the
                                // delegated flag; fall back to synthetic entries.
                                let mut refreshed = false;
                                if let Ok(response) =
                                    control.request(request("session.list", json!({}))).await
                                {
                                    if let Ok(list) =
                                        serde_json::from_value::<Vec<SessionInfo>>(response)
                                    {
                                        infos = list
                                            .into_iter()
                                            .map(|info| (info.id.clone(), info))
                                            .collect();
                                        states = infos
                                            .iter()
                                            .map(|(id, info)| (id.clone(), info.state.clone()))
                                            .collect();
                                        activity.observe(&infos, now);
                                        trust.observe(&infos);
                                        refreshed = true;
                                    }
                                }
                                if !refreshed {
                                    for (id, index) in &launched {
                                        let sibling = &applied_group[*index].0;
                                        infos.insert(
                                            id.clone(),
                                            SessionInfo {
                                                id: id.clone(),
                                                command: sibling.command.clone(),
                                                alive: true,
                                                cols,
                                                rows,
                                                state: "Unknown".to_owned(),
                                                needs_decision: false,
                                                lines: 0,
                                                bytes: 0,
                                                limit_lines: 0,
                                                pid: None,
                                                usage: ResourceUsage::default(),
                                                delegated: true,
                                                worktree: Some(sibling.worktree.clone()),
                                                repo: Some(repo.clone()),
                                                cwd: None,
                                                title: None,
                                                declared: None,
                                            },
                                        );
                                        states.insert(id.clone(), "Unknown".to_owned());
                                    }
                                    trust.observe(&infos);
                                }

                                picker = None;
                                let layout = tree.tab().state.layout;
                                if multi {
                                    let names: Vec<String> = tree
                                        .workspaces
                                        .iter()
                                        .flat_map(|workspace| {
                                            workspace.tabs.iter().map(|tab| tab.name.clone())
                                        })
                                        .collect();
                                    let tab_name = fanout::fan_tab_name(&frozen, &names);
                                    let ids: Vec<String> =
                                        launched.iter().map(|(id, _)| id.clone()).collect();
                                    match tree.add_named_tab(tab_name.clone(), ids, layout) {
                                        Ok(()) => {
                                            reattach_active(
                                                &mut panes,
                                                &mut tree,
                                                pipe,
                                                &infos,
                                                tokens,
                                                (cols, rows),
                                                terminal_focused,
                                            )
                                            .await?;
                                            set_notice(
                                                &mut notice,
                                                if launched.len() == total {
                                                    format!("fan: {total} paneles en {tab_name}")
                                                } else {
                                                    format!(
                                                        "fan: {} de {total} paneles en {tab_name}",
                                                        launched.len()
                                                    )
                                                },
                                            );
                                        }
                                        Err(error) => set_notice(
                                            &mut notice,
                                            format!("fan: {}", error.root_cause()),
                                        ),
                                    }
                                } else {
                                    let id = launched[0].0.clone();
                                    match mode {
                                        PickerMode::NewTab => {
                                            if let Err(error) =
                                                tree.add_tab(vec![id.clone()], layout)
                                            {
                                                set_notice(
                                                    &mut notice,
                                                    format!(
                                                        "delegado fuera de tab: {}",
                                                        error.root_cause()
                                                    ),
                                                );
                                            }
                                        }
                                        PickerMode::AddToTab => {
                                            tree.add_ids_to_active_tab(vec![id.clone()]);
                                        }
                                        PickerMode::Reopen => {}
                                    }
                                    reattach_active(
                                        &mut panes,
                                        &mut tree,
                                        pipe,
                                        &infos,
                                        tokens,
                                        (cols, rows),
                                        terminal_focused,
                                    )
                                    .await?;
                                    set_notice(&mut notice, "delegado creado · panel aislado");
                                }
                            }
                            PickerInput::Create(new_session) => {
                                let command = match split_command_line(&new_session.command) {
                                    Ok(command)
                                        if command
                                            .first()
                                            .is_some_and(|program| !program.is_empty()) =>
                                    {
                                        command
                                    }
                                    Ok(_) => {
                                        set_notice(&mut notice, "comando vacío");
                                        continue;
                                    }
                                    Err(message) => {
                                        set_notice(&mut notice, message);
                                        continue;
                                    }
                                };
                                let command = match with_memory(
                                    command,
                                    memory_dir.as_deref(),
                                    memory_limit,
                                    memory_max_chars,
                                ) {
                                    Ok(command) => command,
                                    Err(error) => {
                                        set_notice(
                                            &mut notice,
                                            format!("memoria: {}", error.root_cause()),
                                        );
                                        continue;
                                    }
                                };
                                let typed_cwd = new_session.cwd.trim();
                                let cwd = if typed_cwd.is_empty() {
                                    mux_cwd.clone()
                                } else {
                                    let path = PathBuf::from(typed_cwd);
                                    Some(if path.is_absolute() {
                                        path
                                    } else {
                                        mux_cwd
                                            .as_ref()
                                            .map(|base| base.join(&path))
                                            .unwrap_or(path)
                                    })
                                };
                                let params = json!({
                                    "command": command,
                                    "cols": cols,
                                    "rows": rows,
                                    "cwd": cwd
                                        .as_ref()
                                        .map(|path| path.to_string_lossy().to_string()),
                                });
                                match control.request(request("session.create", params)).await {
                                    Ok(response) => {
                                        if let Some(error) = response.get("error") {
                                            let reason = error
                                                .as_str()
                                                .map_or_else(|| error.to_string(), str::to_owned);
                                            set_notice(
                                                &mut notice,
                                                format!("no se pudo crear: {reason}"),
                                            );
                                            continue;
                                        }
                                        match serde_json::from_value::<SessionInfo>(response) {
                                            Ok(info) => {
                                                let id = info.id.clone();
                                                states.insert(id.clone(), info.state.clone());
                                                infos.insert(id.clone(), info);
                                                picker = None;
                                                match mode {
                                                    PickerMode::NewTab => {
                                                        let layout = tree.tab().state.layout;
                                                        match tree.add_tab(vec![id], layout) {
                                                            Ok(()) => set_notice(
                                                                &mut notice,
                                                                "sesión creada · tab nuevo",
                                                            ),
                                                            Err(error) => set_notice(
                                                                &mut notice,
                                                                format!(
                                                                    "creada, pero no en tab: {}",
                                                                    error.root_cause()
                                                                ),
                                                            ),
                                                        }
                                                    }
                                                    PickerMode::AddToTab => {
                                                        let added =
                                                            tree.add_ids_to_active_tab(vec![id]);
                                                        set_notice(
                                                            &mut notice,
                                                            if added == 1 {
                                                                "sesión creada · agregada"
                                                            } else {
                                                                "sesión creada · ya estaba"
                                                            },
                                                        );
                                                    }
                                                    PickerMode::Reopen => {}
                                                }
                                                reattach_active(
                                                    &mut panes,
                                                    &mut tree,
                                                    pipe,
                                                    &infos,
                                                    tokens,
                                                    (cols, rows),
                                                    terminal_focused,
                                                )
                                                .await?;
                                            }
                                            Err(error) => set_notice(
                                                &mut notice,
                                                format!("respuesta inválida: {error}"),
                                            ),
                                        }
                                    }
                                    Err(error) => set_notice(
                                        &mut notice,
                                        format!("no se pudo crear: {}", error.root_cause()),
                                    ),
                                }
                            }
                        }
                        continue;
                    }
                    if zoom.is_some() && key.code == KeyCode::Esc && !is_detach_chord(key) {
                        zoom = None;
                        continue;
                    }
                    let action = palette_action.take().unwrap_or_else(|| prefix.handle(key));
                    match action {
                        MuxAction::PassThrough => {
                            let focused = tree.tab().state.focused;
                            if key_reaches_pty(key, &panes[focused]) {
                                let id = tree.tab().state.panes[focused].id.clone();
                                pending_text = false;
                                if !gate_input(
                                    &mut trust,
                                    &id,
                                    tokens,
                                    &mut pending_confirm,
                                    &mut notice,
                                    now,
                                    Payload::Keys(&key),
                                ) {
                                    continue;
                                }
                            }
                            send_key(&mut panes[focused], key).await?
                        }
                        MuxAction::FocusNext | MuxAction::FocusPrev => {
                            let delta = if action == MuxAction::FocusNext {
                                1
                            } else {
                                -1
                            };
                            let index = (tree.tab().state.focused as isize + delta).max(0) as usize;
                            focus_pane(&mut panes, &mut tree, index, terminal_focused).await?;
                        }
                        MuxAction::FocusIndex(index) => {
                            focus_pane(&mut panes, &mut tree, index, terminal_focused).await?;
                        }
                        MuxAction::FocusNotice => {
                            if plain {
                                set_notice(&mut notice, "avisos ocultos en --plain");
                                continue;
                            }
                            let mut jumped = false;
                            while let Some(candidate) = decision_notices.take_next() {
                                // Hidden tabs and workspaces are searched too;
                                // stale notices for removed panels are dropped.
                                if tree.focus_session(&candidate.id).is_some() {
                                    reattach_active(
                                        &mut panes,
                                        &mut tree,
                                        pipe,
                                        &infos,
                                        tokens,
                                        (cols, rows),
                                        terminal_focused,
                                    )
                                    .await?;
                                    set_notice(
                                        &mut notice,
                                        notice_text(std::slice::from_ref(&candidate)),
                                    );
                                    jumped = true;
                                    break;
                                }
                            }
                            if !jumped {
                                set_notice(&mut notice, "sin avisos pendientes");
                            }
                            continue;
                        }
                        MuxAction::StartSearch => {
                            let focused = tree.tab().state.focused;
                            copy.exit();
                            copy_pane = None;
                            search.restart();
                            search_pane = Some(tree.tab().state.panes[focused].id.clone());
                            continue;
                        }
                        MuxAction::StartCopy => {
                            let focused = tree.tab().state.focused;
                            search.close();
                            search_pane = None;
                            let (top, _, _) = copy_bounds(&panes[focused].snapshot);
                            copy.enter(top);
                            copy_pane = Some(tree.tab().state.panes[focused].id.clone());
                            set_notice(&mut notice, "modo copia · v marca · y copia · Esc sale");
                            continue;
                        }
                        MuxAction::ShowHelp => {
                            // The overlay is a view: no transient mode stays
                            // active behind it and no pane receives a key.
                            copy.exit();
                            copy_pane = None;
                            search.close();
                            search_pane = None;
                            help.open();
                            continue;
                        }
                        MuxAction::TrustLevel => {
                            if picker.is_some()
                                || help.open
                                || copy.active
                                || history_open
                                || search.open
                                || diff_open.is_some()
                                || fan_compare.is_some()
                                || queue_ui.is_some()
                                || broadcast_ui.is_some()
                                || inbox_ui.is_some()
                                || capabilities_ui.is_some()
                                || rename.is_some()
                                || pending_confirm.is_some()
                                || pending_pass.is_some()
                                || pending_prompt.is_some()
                            {
                                continue;
                            }
                            let focused = tree.tab().state.focused;
                            let Some(meta) = tree.tab().state.panes.get(focused) else {
                                continue;
                            };
                            let id = meta.id.clone();
                            let label = panel_notice_label(&tree, &infos, &id);
                            match trust.cycle(&id, tokens.contains_key(&id), now) {
                                Cycle::Human => set_notice(&mut notice, HUMAN_NOTICE),
                                Cycle::NoToken => set_notice(&mut notice, NO_TOKEN_NOTICE),
                                Cycle::ConfirmPass => pending_pass = Some(id),
                                Cycle::Set(level) => {
                                    trust.set_level(&id, level);
                                    let text = match level {
                                        Level::Manual => manual_notice(&label),
                                        _ => assisted_notice(&label),
                                    };
                                    set_notice(&mut notice, text);
                                }
                            }
                            continue;
                        }
                        MuxAction::Output => {
                            if picker.is_some()
                                || help.open
                                || copy.active
                                || history_open
                                || search.open
                                || diff_open.is_some()
                                || fan_compare.is_some()
                                || queue_ui.is_some()
                                || broadcast_ui.is_some()
                                || inbox_ui.is_some()
                                || capabilities_ui.is_some()
                                || output_ui.is_some()
                                || rename.is_some()
                                || pending_confirm.is_some()
                                || pending_pass.is_some()
                                || pending_prompt.is_some()
                            {
                                continue;
                            }
                            let area = Rect::new(0, 0, cols, rows);
                            let focused = tree.tab().state.focused;
                            let Some(meta) = tree.tab().state.panes.get(focused) else {
                                output_ui = Some(OutputUi {
                                    id: None,
                                    label: output::NO_SESSION.to_owned(),
                                    window: Window::default(),
                                    filtered: String::new(),
                                    stats: Stats::default(),
                                    filtered_mode: true,
                                    scroll: 0,
                                    notice: Some("sin panel".to_owned()),
                                    dead: true,
                                    search_query: String::new(),
                                    matches: Vec::new(),
                                    search_cursor: 0,
                                    editing_search: false,
                                });
                                continue;
                            };
                            let info = infos.get(&meta.id);
                            let dead = info.is_none_or(|info| !info.alive);
                            let label = if dead {
                                output::NO_SESSION.to_owned()
                            } else {
                                panel_notice_label(&tree, &infos, &meta.id)
                            };
                            let Some(pane) = panes.get(focused) else {
                                output_ui = Some(OutputUi {
                                    id: None,
                                    label: output::NO_SESSION.to_owned(),
                                    window: Window::default(),
                                    filtered: String::new(),
                                    stats: Stats::default(),
                                    filtered_mode: true,
                                    scroll: 0,
                                    notice: Some("sin panel".to_owned()),
                                    dead: true,
                                    search_query: String::new(),
                                    matches: Vec::new(),
                                    search_cursor: 0,
                                    editing_search: false,
                                });
                                continue;
                            };
                            let window = output::tail(
                                &pane.emu,
                                pane.snapshot.rows,
                                pane.snapshot.scrollback.total_lines,
                                output::MAX_WINDOW_LINES,
                                output::MAX_WINDOW_BYTES,
                            );
                            let (filtered, stats) =
                                output::filter(&window.lines.join("\n"), &output_options(area));
                            let notice = if window.truncated {
                                Some(format!(
                                    "ventana: {} de {} líneas",
                                    window.lines.len(),
                                    pane.snapshot.scrollback.total_lines
                                        + usize::from(pane.snapshot.rows)
                                ))
                            } else if dead {
                                Some(output::NO_SESSION.to_owned())
                            } else {
                                None
                            };
                            let scroll = filtered.lines().count().saturating_sub(OUTPUT_PAGE);
                            output_ui = Some(OutputUi {
                                id: Some(meta.id.clone()),
                                label,
                                window,
                                filtered,
                                stats,
                                filtered_mode: true,
                                scroll,
                                notice,
                                dead,
                                search_query: String::new(),
                                matches: Vec::new(),
                                search_cursor: 0,
                                editing_search: false,
                            });
                            continue;
                        }
                        MuxAction::CrossSearch => {
                            if picker.is_some()
                                || help.open
                                || copy.active
                                || history_open
                                || search.open
                                || diff_open.is_some()
                                || fan_compare.is_some()
                                || queue_ui.is_some()
                                || broadcast_ui.is_some()
                                || inbox_ui.is_some()
                                || capabilities_ui.is_some()
                                || output_ui.is_some()
                                || cross_search_ui.is_some()
                                || rename.is_some()
                                || pending_confirm.is_some()
                                || pending_pass.is_some()
                                || pending_prompt.is_some()
                            {
                                continue;
                            }
                            let (report, indices, history) =
                                cross_search_build(&tree, &infos, &panes, "");
                            cross_search_ui = Some(CrossSearchUi {
                                query: String::new(),
                                report,
                                indices,
                                history,
                                cursor: 0,
                                scroll: 0,
                                notice: None,
                            });
                            continue;
                        }
                        MuxAction::Zoom => {
                            let focused = tree.tab().state.focused;
                            let Some(meta) = tree.tab().state.panes.get(focused) else {
                                continue;
                            };
                            let id = meta.id.clone();
                            toggle_zoom(&mut zoom, &id);
                            continue;
                        }
                        MuxAction::Relay => {
                            let focused = tree.tab().state.focused;
                            let Some(meta) = tree.tab().state.panes.get(focused) else {
                                set_notice(&mut notice, relay::HUMAN_NOTICE);
                                continue;
                            };
                            let info = infos.get(&meta.id);
                            let worktree = match relay::worktree_for(info) {
                                Ok(path) => path,
                                Err(message) => {
                                    set_notice(&mut notice, message);
                                    continue;
                                }
                            };
                            let Some(info) = info else {
                                continue;
                            };
                            let repo = info.repo.clone().unwrap_or_else(|| worktree.clone());
                            let task = relay::task_for(&repo, &worktree);
                            let candidate = relay::candidate_for(&repo, &worktree);
                            let view = collect_diff(&worktree);
                            let files = view.files.len();
                            let added: usize = view.files.iter().map(|file| file.added).sum();
                            let removed: usize = view.files.iter().map(|file| file.removed).sum();
                            let handoff = worktree
                                .join(".harpe-delegation.md")
                                .exists()
                                .then(|| worktree.join(".harpe-delegation.md"));
                            let label =
                                fan_entry_label(&meta.id, &meta.label, Some(info), Some(&worktree));
                            let input = RelayInput {
                                panel_label: &label,
                                panel_id: &meta.id,
                                worktree: &worktree,
                                repo: &repo,
                                task: task.as_ref().map(|(task, _)| task.as_str()),
                                task_file: task.as_ref().map(|(_, file)| file.as_path()),
                                handoff: handoff.as_deref(),
                                candidate: candidate.as_deref(),
                                files,
                                added,
                                removed,
                                annotations: &diff_notes,
                            };
                            let result = mux_cwd
                                .as_deref()
                                .ok_or_else(|| "sin directorio de trabajo".to_owned())
                                .and_then(|repo| {
                                    relay::render(&input).and_then(|text| {
                                        relay::write(repo, &profile_dir, &meta.id, &text)
                                    })
                                });
                            match result {
                                Ok(path) => {
                                    let copied = path.display().to_string();
                                    let _ = copy::write_clipboard(&copied).await;
                                    set_notice(
                                        &mut notice,
                                        format!("relevo en {}", path.display()),
                                    );
                                }
                                Err(error) => set_notice(
                                    &mut notice,
                                    format!("no se pudo escribir el relevo: {error}"),
                                ),
                            }
                            continue;
                        }
                        MuxAction::Palette => {
                            if picker.is_some()
                                || help.open
                                || copy.active
                                || history_open
                                || search.open
                                || diff_open.is_some()
                                || fan_compare.is_some()
                                || queue_ui.is_some()
                                || broadcast_ui.is_some()
                                || inbox_ui.is_some()
                                || capabilities_ui.is_some()
                                || output_ui.is_some()
                                || cross_search_ui.is_some()
                                || rename.is_some()
                                || palette.is_some()
                                || pending_confirm.is_some()
                                || pending_pass.is_some()
                                || pending_prompt.is_some()
                            {
                                continue;
                            }
                            palette = Some(Palette::new());
                            continue;
                        }
                        MuxAction::Flow => {
                            if picker.is_some()
                                || help.open
                                || copy.active
                                || history_open
                                || search.open
                                || diff_open.is_some()
                                || fan_compare.is_some()
                                || queue_ui.is_some()
                                || broadcast_ui.is_some()
                                || inbox_ui.is_some()
                                || capabilities_ui.is_some()
                                || output_ui.is_some()
                                || cross_search_ui.is_some()
                                || rename.is_some()
                                || flow_ui.is_some()
                            {
                                continue;
                            }
                            flow_ui = Some(build_flow(
                                &profile_dir,
                                &tree,
                                &infos,
                                &steps,
                                profile_config.as_ref(),
                                &mut panel_reviews,
                                &providers,
                                mux_cwd.as_deref().unwrap_or_else(|| Path::new(".")),
                                now,
                            ));
                            continue;
                        }
                        MuxAction::Inbox => {
                            if picker.is_some()
                                || help.open
                                || copy.active
                                || history_open
                                || search.open
                                || diff_open.is_some()
                                || fan_compare.is_some()
                                || queue_ui.is_some()
                                || broadcast_ui.is_some()
                                || inbox_ui.is_some()
                                || rename.is_some()
                            {
                                continue;
                            }
                            inbox_ui = Some(InboxUi {
                                rows: inbox::collect(
                                    &tree, &infos, &steps, &queues, &activity, now,
                                ),
                                cursor: 0,
                            });
                            continue;
                        }
                        MuxAction::Capabilities => {
                            if picker.is_some()
                                || help.open
                                || copy.active
                                || history_open
                                || search.open
                                || diff_open.is_some()
                                || fan_compare.is_some()
                                || queue_ui.is_some()
                                || broadcast_ui.is_some()
                                || inbox_ui.is_some()
                                || capabilities_ui.is_some()
                                || rename.is_some()
                            {
                                continue;
                            }
                            let focused = tree.tab().state.focused;
                            let id = tree
                                .tab()
                                .state
                                .panes
                                .get(focused)
                                .map(|meta| meta.id.clone());
                            let width = usize::from(cols.min(64).saturating_sub(2));
                            let (label, header, rows, base, notice) = match id.as_deref() {
                                None => (
                                    "sin panel".to_owned(),
                                    String::new(),
                                    Vec::new(),
                                    Vec::new(),
                                    Some("sin panel".to_owned()),
                                ),
                                Some(id) => capabilities_snapshot(
                                    &tree, &infos, tokens, &panes, &providers, id, width,
                                ),
                            };
                            let (seen_revision, local) = detect_view(&detect_cache, width);
                            let mut declaration = base.clone();
                            declaration.extend(local);
                            capabilities_ui = Some(CapabilitiesUi {
                                id,
                                label,
                                header,
                                rows,
                                declaration,
                                base,
                                width,
                                seen_revision,
                                notice,
                            });
                            continue;
                        }
                        MuxAction::Broadcast => {
                            if picker.is_some()
                                || help.open
                                || copy.active
                                || history_open
                                || search.open
                                || diff_open.is_some()
                                || fan_compare.is_some()
                                || queue_ui.is_some()
                                || broadcast_ui.is_some()
                                || rename.is_some()
                            {
                                continue;
                            }
                            let tab_name = tree.tab().name.clone();
                            if !tab_name.starts_with("fan-") {
                                set_notice(&mut notice, "difundir: este tab no es un fan");
                                continue;
                            }
                            if tree.tab().state.panes.len() < 2 {
                                set_notice(
                                    &mut notice,
                                    "difundir: el fan necesita 2 o más paneles",
                                );
                                continue;
                            }
                            let paste: HashMap<String, bool> = tree
                                .tab()
                                .state
                                .panes
                                .iter()
                                .enumerate()
                                .map(|(index, meta)| {
                                    (
                                        meta.id.clone(),
                                        panes.get(index).is_some_and(|pane| {
                                            pane.snapshot.modes.bracketed_paste
                                        }),
                                    )
                                })
                                .collect();
                            let targets = crate::fan::targets(&tree, &infos, tokens, &paste);
                            broadcast_ui = Some(BroadcastUi {
                                targets,
                                editor: message::Editor::new(),
                                pending: None,
                                notice: None,
                            });
                            continue;
                        }
                        MuxAction::Queue => {
                            if picker.is_some()
                                || help.open
                                || copy.active
                                || history_open
                                || search.open
                                || diff_open.is_some()
                                || fan_compare.is_some()
                                || queue_ui.is_some()
                                || rename.is_some()
                            {
                                continue;
                            }
                            let focused = tree.tab().state.focused;
                            let Some(meta) = tree.tab().state.panes.get(focused) else {
                                continue;
                            };
                            let label =
                                fan_entry_label(&meta.id, &meta.label, infos.get(&meta.id), None);
                            queue_ui = Some(QueueUi {
                                id: meta.id.clone(),
                                label,
                                editor: message::Editor::new(),
                                list: false,
                                cursor: 0,
                                confirm: None,
                                editing_id: None,
                            });
                            continue;
                        }
                        MuxAction::Compare => {
                            if picker.is_some()
                                || help.open
                                || copy.active
                                || history_open
                                || search.open
                                || diff_open.is_some()
                                || fan_compare.is_some()
                            {
                                continue;
                            }
                            let tab_name = tree.tab().name.clone();
                            if !tab_name.starts_with("fan-") || tree.tab().state.panes.len() < 2 {
                                set_notice(&mut notice, "comparar: este tab no es un fan");
                                continue;
                            }
                            let (entries, elapsed_ms) =
                                collect_fan_entries(&tree, &infos, tokens, mux_cwd.as_deref());
                            let rows = compare_fans(&entries);
                            let summary = fan_summary(&rows);
                            fan_compare = Some(FanCompareState {
                                entries,
                                rows,
                                summary,
                                cursor: 0,
                                elapsed_ms,
                                diff: None,
                                diff_notice: None,
                            });
                            diff_editor = None;
                            diff_annotation_list = false;
                            diff_annotation_filter.clear();
                            diff_annotation_editing = false;
                            diff_export = None;
                            continue;
                        }
                        MuxAction::Diff => {
                            if picker.is_some()
                                || help.open
                                || copy.active
                                || history_open
                                || search.open
                            {
                                continue;
                            }
                            let focused = tree.tab().state.focused;
                            let Some(meta) = tree.tab().state.panes.get(focused) else {
                                continue;
                            };
                            let dir = match infos.get(&meta.id) {
                                Some(info) if info.delegated => info.worktree.clone(),
                                _ => mux_cwd.clone(),
                            };
                            let Some(dir) = dir else {
                                set_notice(&mut notice, "diff: no sé el directorio del panel");
                                continue;
                            };
                            let view = collect_diff(&dir);
                            diff_notes.reanchor(&view);
                            diff_open = Some(DiffState {
                                view,
                                file: 0,
                                line: 0,
                            });
                            diff_editor = None;
                            diff_annotation_list = false;
                            diff_annotation_filter.clear();
                            diff_annotation_editing = false;
                            diff_export = None;
                            diff_notice = None;
                            continue;
                        }
                        MuxAction::History => {
                            if picker.is_some() || help.open || copy.active {
                                continue;
                            }
                            copy.exit();
                            copy_pane = None;
                            search.close();
                            search_pane = None;
                            history_open = true;
                            history_cursor = 0;
                            history_focus = notice.entries().front().cloned();
                            history_filter.clear();
                            history_editing = false;
                            history_detail = None;
                            history_scroll = 0;
                            history_notice = None;
                            continue;
                        }
                        MuxAction::NextMatch | MuxAction::PrevMatch => {
                            let focused = tree.tab().state.focused;
                            let id = tree.tab().state.panes[focused].id.clone();
                            if search.query.is_empty() {
                                set_notice(&mut notice, "sin búsqueda activa");
                                continue;
                            }
                            if search_pane.as_deref() != Some(id.as_str()) {
                                search.refresh(&panes[focused].emu);
                                search.index = 0;
                                search_pane = Some(id);
                            } else if action == MuxAction::NextMatch {
                                search.next_match();
                            } else {
                                search.prev_match();
                            }
                            if let Some(hit) = search.current() {
                                panes[focused].emu.scroll_to_line(hit.line);
                                panes[focused].snapshot = panes[focused].emu.snapshot();
                                set_notice(
                                    &mut notice,
                                    format!(
                                        "coincidencia {}/{}",
                                        search.index + 1,
                                        search.matches.len()
                                    ),
                                );
                            } else {
                                set_notice(&mut notice, "sin coincidencias");
                            }
                            continue;
                        }
                        MuxAction::CycleLayout => tree.tab_mut().state.cycle_layout(),
                        MuxAction::NextTab => {
                            tree.next_tab();
                            reattach_active(
                                &mut panes,
                                &mut tree,
                                pipe,
                                &infos,
                                tokens,
                                (cols, rows),
                                terminal_focused,
                            )
                            .await?;
                        }
                        MuxAction::PrevTab => {
                            tree.prev_tab();
                            reattach_active(
                                &mut panes,
                                &mut tree,
                                pipe,
                                &infos,
                                tokens,
                                (cols, rows),
                                terminal_focused,
                            )
                            .await?;
                        }
                        MuxAction::NextWorkspace => {
                            tree.next_workspace();
                            reattach_active(
                                &mut panes,
                                &mut tree,
                                pipe,
                                &infos,
                                tokens,
                                (cols, rows),
                                terminal_focused,
                            )
                            .await?;
                        }
                        MuxAction::PrevWorkspace => {
                            tree.prev_workspace();
                            reattach_active(
                                &mut panes,
                                &mut tree,
                                pipe,
                                &infos,
                                tokens,
                                (cols, rows),
                                terminal_focused,
                            )
                            .await?;
                        }
                        MuxAction::NewTab => {
                            open_picker_or_notice(
                                &mut control,
                                PickerMode::NewTab,
                                &mut infos,
                                &mut states,
                                &mut picker,
                                &mut notice,
                                &profile_dir,
                                profile_config.as_ref(),
                                plain,
                                tokens,
                                &steps,
                                &pane_annotations,
                                &pane_trace,
                            )
                            .await?;
                        }
                        MuxAction::AddToTab => {
                            open_picker_or_notice(
                                &mut control,
                                PickerMode::AddToTab,
                                &mut infos,
                                &mut states,
                                &mut picker,
                                &mut notice,
                                &profile_dir,
                                profile_config.as_ref(),
                                plain,
                                tokens,
                                &steps,
                                &pane_annotations,
                                &pane_trace,
                            )
                            .await?;
                        }
                        MuxAction::CloseTab => {
                            close_tab(
                                &mut tree,
                                &mut panes,
                                pipe,
                                &infos,
                                tokens,
                                (cols, rows),
                                terminal_focused,
                                &mut notice,
                            )
                            .await?;
                        }
                        MuxAction::MoveToNextTab | MuxAction::MoveToPrevTab => {
                            if picker.is_some() || help.open || copy.active || history_open {
                                continue;
                            }
                            let delta = if action == MuxAction::MoveToNextTab {
                                1
                            } else {
                                -1
                            };
                            match tree.move_focused_to_tab(delta) {
                                Ok(moved) => {
                                    reattach_active(
                                        &mut panes,
                                        &mut tree,
                                        pipe,
                                        &infos,
                                        tokens,
                                        (cols, rows),
                                        terminal_focused,
                                    )
                                    .await?;
                                    set_notice(&mut notice, format!("movido a {}", moved.name));
                                }
                                Err(error) => {
                                    set_notice(&mut notice, error.to_string());
                                }
                            }
                            continue;
                        }
                        MuxAction::MoveToNextWorkspace | MuxAction::MoveToPrevWorkspace => {
                            if picker.is_some() || help.open || copy.active || history_open {
                                continue;
                            }
                            let delta = if action == MuxAction::MoveToNextWorkspace {
                                1
                            } else {
                                -1
                            };
                            match tree.move_focused_to_workspace(delta) {
                                Ok(name) => {
                                    reattach_active(
                                        &mut panes,
                                        &mut tree,
                                        pipe,
                                        &infos,
                                        tokens,
                                        (cols, rows),
                                        terminal_focused,
                                    )
                                    .await?;
                                    set_notice(&mut notice, format!("movido a {name}"));
                                }
                                Err(error) => {
                                    set_notice(&mut notice, error.to_string());
                                }
                            }
                            continue;
                        }
                        MuxAction::MoveTabLeft | MuxAction::MoveTabRight => {
                            if picker.is_some() || help.open || copy.active || history_open {
                                continue;
                            }
                            let delta = if action == MuxAction::MoveTabLeft {
                                -1
                            } else {
                                1
                            };
                            match tree.move_active_tab(delta) {
                                Ok(name) => {
                                    let position = tree.workspaces[tree.active].active + 1;
                                    set_notice(
                                        &mut notice,
                                        format!("tab {name} movido a la posición {position}"),
                                    );
                                }
                                Err(error) => {
                                    set_notice(&mut notice, error.to_string());
                                }
                            }
                            continue;
                        }
                        MuxAction::RenameTab | MuxAction::RenameWorkspace => {
                            if picker.is_some() || help.open || copy.active || history_open {
                                continue;
                            }
                            let target = if action == MuxAction::RenameTab {
                                RenameTarget::Tab
                            } else {
                                RenameTarget::Workspace
                            };
                            let current = match target {
                                RenameTarget::Tab => tree.tab().name.clone(),
                                RenameTarget::Workspace => {
                                    tree.workspaces[tree.active].name.clone()
                                }
                            };
                            rename = Some(RenameForm::new(target, &current));
                            continue;
                        }
                        MuxAction::NewWorkspaceWithPanel => {
                            if picker.is_some()
                                || help.open
                                || copy.active
                                || history_open
                                || rename.is_some()
                            {
                                continue;
                            }
                            match tree.new_workspace_with_focused() {
                                Ok(name) => {
                                    reattach_active(
                                        &mut panes,
                                        &mut tree,
                                        pipe,
                                        &infos,
                                        tokens,
                                        (cols, rows),
                                        terminal_focused,
                                    )
                                    .await?;
                                    set_notice(&mut notice, format!("workspace nuevo: {name}"));
                                }
                                Err(error) => {
                                    set_notice(&mut notice, error.to_string());
                                }
                            }
                            continue;
                        }
                        MuxAction::ToggleFlow => {
                            let id = tree
                                .tab()
                                .state
                                .panes
                                .get(tree.tab().state.focused)
                                .map(|pane| pane.id.clone());
                            if let (Some(config), Some(id)) = (profile_config.as_mut(), id) {
                                let remembered = remembered_modes.remove(&id);
                                let (next, remember) = toggle_panel_mode(config, &id, remembered);
                                match save_panel_mode(config, &profile_dir, &id, next) {
                                    Ok(label) => {
                                        if let Some(mode) = remember {
                                            remembered_modes.insert(id.clone(), mode);
                                        }
                                        set_notice(
                                            &mut notice,
                                            format!(
                                                "flujo {label} en {}",
                                                id.chars().take(8).collect::<String>()
                                            ),
                                        );
                                    }
                                    Err(error) => {
                                        if let Some(mode) = remembered {
                                            remembered_modes.insert(id.clone(), mode);
                                        }
                                        set_notice(
                                            &mut notice,
                                            format!("no se pudo guardar: {}", error.root_cause()),
                                        );
                                    }
                                }
                            } else {
                                set_notice(&mut notice, "perfil no disponible");
                            }
                            annotation_status = annotations.current(
                                Instant::now(),
                                annotations_enabled(profile_config.as_ref()),
                                None,
                            );
                            pane_annotations = annotations_for(
                                &annotation_status,
                                &infos,
                                profile_config.as_ref(),
                            );
                            trace_status = trace
                                .current(Instant::now(), trace_enabled(profile_config.as_ref()));
                            pane_trace = trace_for(&trace_status, &infos, profile_config.as_ref());
                        }
                        MuxAction::SaveLayout => {
                            pending_save = true;
                            continue;
                        }
                        MuxAction::Reopen => {
                            let saved = mux_last::load(&profile_dir);
                            if saved.is_empty() {
                                set_notice(&mut notice, "sin sesiones guardadas");
                                continue;
                            }
                            let entries = saved
                                .into_iter()
                                .map(|entry| {
                                    let label = entry
                                        .title
                                        .clone()
                                        .unwrap_or_else(|| entry.command.join(" "));
                                    // The same resolution the spawn uses: a
                                    // stored canonical cwd always matches.
                                    let exists = std::fs::canonicalize(&entry.cwd)
                                        .is_ok_and(|path| path.is_dir());
                                    let row = PickerEntry::new(
                                        entry.id.clone(),
                                        label,
                                        if exists { "guardada" } else { "sin cwd" },
                                    );
                                    if exists {
                                        row
                                    } else {
                                        row.with_reason("cwd no existe")
                                    }
                                })
                                .collect();
                            picker = Some(Picker::new(PickerMode::Reopen, entries));
                            continue;
                        }
                        MuxAction::ComposePrompt => {
                            if plain {
                                set_notice(&mut notice, "flujo oculto en --plain");
                                continue;
                            }
                            let focused = tree.tab().state.focused;
                            let id = tree.tab().state.panes[focused].id.clone();
                            let block = pane_prompt(
                                &profile_dir,
                                &id,
                                &infos,
                                profile_config.as_ref(),
                                pane_trace.get(&id),
                                mux_cwd.as_deref().unwrap_or_else(|| Path::new(".")),
                            );
                            let text = flatten_for_paste(&block);
                            let fallback = ProfileConfig::default();
                            let profile = profile_config
                                .as_ref()
                                .unwrap_or(&fallback)
                                .plan(Some(&id))
                                .label();
                            let preview = prompt_preview(&block, &text);
                            // Always ask, even for a human panel. A delegated
                            // panel needs no second gate: the same `y` unlocks
                            // it for this mux run and pastes the block.
                            pending_prompt = Some(PendingPrompt {
                                text,
                                preview,
                                profile,
                            });
                            pending_confirm = Some(id);
                            continue;
                        }
                        MuxAction::Detach | MuxAction::Quit => {
                            // Leave with the last state in the sidecar, before
                            // the window of the 1 s poll can lose it.
                            flush_last(&profile_dir, &tree, &infos, &last_live);
                            return Ok(());
                        }
                        MuxAction::Ignored => {}
                    }
                }
                CtEvent::Key(_) => {}
                CtEvent::Mouse(mouse) => {
                    if help.open
                        || history_open
                        || rename.is_some()
                        || queue_ui.is_some()
                        || broadcast_ui.is_some()
                        || pending_confirm.is_some()
                        || pending_pass.is_some()
                        || pending_save
                        || flow_ui.is_some()
                    {
                        continue;
                    }
                    let size = terminal.size()?;
                    let area = Rect::new(0, 0, size.width, size.height);
                    let click = is_primary_click(mouse.kind);
                    let body = body_area(area);

                    // A primary click on the toast row hides it and is never
                    // forwarded to a panel.
                    if click {
                        if let Some(rect) = toast_rect(area) {
                            let visible = notice
                                .current
                                .as_ref()
                                .is_some_and(|entry| entry.at.elapsed() < Duration::from_secs(4));
                            if visible && rect.contains(Position::new(mouse.column, mouse.row)) {
                                notice.dismiss_current();
                                continue;
                            }
                        }
                    }

                    if let Some(active) = picker.as_mut() {
                        if click && active.new_session.is_none() {
                            let rect = picker_rect(area);
                            let rows = usize::from(rect.height.saturating_sub(2));
                            let start = active.window_start(rows);
                            let count = active.filter.visible().len().saturating_sub(start);
                            if let Some(row) = picker_row_at(mouse.column, mouse.row, rect, count) {
                                if let Some(index) = active.entry_at_window_row(row, rows) {
                                    active.cursor = index;
                                    active.toggle();
                                }
                            }
                        }
                        continue;
                    }

                    if click {
                        match topbar_hit(mouse.column, mouse.row, area, &tree.tab_labels()) {
                            Some(TopbarHit::Tab(index)) => {
                                tree.select_tab(index);
                                reattach_active(
                                    &mut panes,
                                    &mut tree,
                                    pipe,
                                    &infos,
                                    tokens,
                                    (cols, rows),
                                    terminal_focused,
                                )
                                .await?;
                                continue;
                            }
                            Some(TopbarHit::NewTab) => {
                                open_picker_or_notice(
                                    &mut control,
                                    PickerMode::NewTab,
                                    &mut infos,
                                    &mut states,
                                    &mut picker,
                                    &mut notice,
                                    &profile_dir,
                                    profile_config.as_ref(),
                                    plain,
                                    tokens,
                                    &steps,
                                    &pane_annotations,
                                    &pane_trace,
                                )
                                .await?;
                                continue;
                            }
                            Some(TopbarHit::CloseTab) => {
                                close_tab(
                                    &mut tree,
                                    &mut panes,
                                    pipe,
                                    &infos,
                                    tokens,
                                    (cols, rows),
                                    terminal_focused,
                                    &mut notice,
                                )
                                .await?;
                                continue;
                            }
                            None => {}
                        }
                    }

                    if copy.active {
                        let focused = tree.tab().state.focused;
                        let id = tree.tab().state.panes[focused].id.clone();
                        if copy_pane.as_deref() != Some(id.as_str()) {
                            copy.exit();
                            copy_pane = None;
                            continue;
                        }
                        let rects = tree.tab().state.rects(body);
                        let zoomed = zoom_index(&tree, &zoom);
                        let rect = if zoomed == Some(focused) {
                            Some(body)
                        } else {
                            rects.get(focused).copied()
                        };
                        if let Some(rect) = rect.map(pane_area) {
                            let (top, bottom, max_col) = copy_bounds(&panes[focused].snapshot);
                            let point = point_at(
                                mouse.column,
                                mouse.row,
                                rect,
                                (panes[focused].scroll_x, panes[focused].scroll_y),
                                panes[focused].snapshot.scrollback.display_offset,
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
                                    let lines = WHEEL_LINES as i32;
                                    copy.move_by(
                                        if up { -lines } else { lines },
                                        0,
                                        top,
                                        bottom,
                                        max_col,
                                    );
                                    if up {
                                        panes[focused].emu.scroll_up_lines(WHEEL_LINES);
                                    } else {
                                        panes[focused].emu.scroll_down_lines(WHEEL_LINES);
                                    }
                                    panes[focused].snapshot = panes[focused].emu.snapshot();
                                    let (top, bottom, max_col) =
                                        copy_bounds(&panes[focused].snapshot);
                                    copy.move_by(0, 0, top, bottom, max_col);
                                }
                                _ => {}
                            }
                        }
                        continue;
                    }

                    // Divider hit-test. It comes after the top bar, picker and
                    // copy mode so they keep precedence, and never fires while
                    // a pane is zoomed: there is no internal edge to drag.
                    let layout_now = tree.tab().state.layout;
                    let count_now = tree.tab().state.panes.len();
                    let zoom_now = zoom_index(&tree, &zoom);
                    let split_now = tree.tab().state.split.clone();
                    let point = (mouse.column, mouse.row);
                    let hit = if zoom_now.is_none() {
                        divider_at_with(layout_now, body, count_now, split_now.as_ref(), point)
                    } else {
                        None
                    };
                    if !matches!(mouse.kind, MouseEventKind::Drag(MouseButton::Left)) {
                        hover = hit;
                    }
                    match mouse.kind {
                        MouseEventKind::Down(MouseButton::Left) => {
                            if let Some(divider) = hit {
                                resize = Some(Resize {
                                    divider,
                                    start: point,
                                    active: false,
                                    sizes: None,
                                });
                                hover = Some(divider);
                                continue;
                            }
                            // A stale drag whose Up was lost dies on the next
                            // click instead of swallowing it.
                            resize = None;
                        }
                        MouseEventKind::Drag(MouseButton::Left) => {
                            if let Some(state) = resize.as_mut() {
                                let axis = match state.divider.axis {
                                    DividerAxis::X => mouse.column,
                                    DividerAxis::Y => mouse.row,
                                };
                                let start_axis = match state.divider.axis {
                                    DividerAxis::X => state.start.0,
                                    DividerAxis::Y => state.start.1,
                                };
                                let delta = i64::from(axis) - i64::from(start_axis);
                                if !state.active && delta.unsigned_abs() > 2 {
                                    state.active = true;
                                    let rects = tree.tab().state.rects(body);
                                    state.sizes = Some(match state.divider.axis {
                                        DividerAxis::X => {
                                            rects.iter().map(|rect| rect.width).collect()
                                        }
                                        DividerAxis::Y => {
                                            rects.iter().map(|rect| rect.height).collect()
                                        }
                                    });
                                }
                                if state.active {
                                    if let Some(mut sizes) = state.sizes.clone() {
                                        // A pane can shrink to one cell and be
                                        // dragged back; only zero is forbidden.
                                        // The 40/24 minimum stays in `pty_size`.
                                        let min = 1;
                                        if resize_pair(
                                            &mut sizes,
                                            state.divider.index,
                                            delta as i32,
                                            min,
                                        ) {
                                            // Main layouts carry only the
                                            // principal|rest pair; the stack
                                            // side stays evenly split.
                                            let weights = if matches!(
                                                layout_now,
                                                LayoutMode::MainHorizontal
                                                    | LayoutMode::MainVertical
                                            ) {
                                                sizes[..2].to_vec()
                                            } else {
                                                sizes
                                            };
                                            let split = match state.divider.axis {
                                                DividerAxis::X => Split {
                                                    mode: layout_now,
                                                    widths: weights,
                                                    heights: Vec::new(),
                                                },
                                                DividerAxis::Y => Split {
                                                    mode: layout_now,
                                                    widths: Vec::new(),
                                                    heights: weights,
                                                },
                                            };
                                            tree.tab_mut().state.split = Some(split);
                                            let current = tree.tab().state.split.clone();
                                            hover = divider_at_with(
                                                layout_now,
                                                body,
                                                count_now,
                                                current.as_ref(),
                                                point,
                                            );
                                        }
                                    }
                                }
                                hover = hover.or(Some(state.divider));
                                continue;
                            }
                        }
                        MouseEventKind::Up(MouseButton::Left) => {
                            if let Some(state) = resize.take() {
                                if state.active {
                                    let sizes = tree.tab().state.rects(body);
                                    let text = match state.divider.axis {
                                        DividerAxis::X => {
                                            let left = sizes
                                                .get(state.divider.index)
                                                .map_or(0, |rect| rect.width);
                                            let right = sizes
                                                .get(state.divider.index + 1)
                                                .map_or(0, |rect| rect.width);
                                            format!("layout: {left}/{right}")
                                        }
                                        DividerAxis::Y => {
                                            let top = sizes
                                                .get(state.divider.index)
                                                .map_or(0, |rect| rect.height);
                                            let bottom = sizes
                                                .get(state.divider.index + 1)
                                                .map_or(0, |rect| rect.height);
                                            format!("alto {top}/{bottom}")
                                        }
                                    };
                                    set_notice(&mut notice, text);
                                } else if let Some(index) =
                                    tree.tab().state.pane_at(state.start.0, state.start.1, body)
                                {
                                    focus_pane(&mut panes, &mut tree, index, terminal_focused)
                                        .await?;
                                }
                                hover = hit;
                                continue;
                            }
                        }
                        _ => {}
                    }

                    // Hover and other mouse kinds never change focus. They are
                    // still forwarded to the focused pane so scroll works there.
                    let mut rects = tree.tab().state.rects(body);
                    let zoomed = zoom_index(&tree, &zoom);
                    if let Some(index) = zoomed {
                        if let Some(rect) = rects.get_mut(index) {
                            *rect = body;
                        }
                    }
                    let index = if let Some(index) = zoomed {
                        if !body.contains(Position::new(mouse.column, mouse.row)) {
                            continue;
                        }
                        index
                    } else if click {
                        tree.tab()
                            .state
                            .pane_at(mouse.column, mouse.row, body)
                            .unwrap_or(tree.tab().state.focused)
                    } else {
                        tree.tab().state.focused
                    };
                    if click {
                        focus_pane(&mut panes, &mut tree, index, terminal_focused).await?;
                    }
                    // Local history is not child input: it must not need the
                    // foreign-panel confirmation, exactly like Shift+PageUp.
                    match wheel_action(mouse, panes[index].snapshot.modes) {
                        WheelAction::ScrollUp => {
                            panes[index].emu.scroll_up_lines(WHEEL_LINES);
                            panes[index].snapshot = panes[index].emu.snapshot();
                            continue;
                        }
                        WheelAction::ScrollDown => {
                            panes[index].emu.scroll_down_lines(WHEEL_LINES);
                            panes[index].snapshot = panes[index].emu.snapshot();
                            continue;
                        }
                        WheelAction::Ignore => continue,
                        WheelAction::Forward => {}
                    }
                    let id = tree.tab().state.panes[index].id.clone();
                    pending_text = false;
                    if !gate_input(
                        &mut trust,
                        &id,
                        tokens,
                        &mut pending_confirm,
                        &mut notice,
                        now,
                        Payload::Text,
                    ) {
                        continue;
                    }
                    // The child sees coordinates relative to its own pane.
                    send_mouse(&mut panes[index], local_mouse(mouse, &rects, index)).await?;
                }
                CtEvent::Paste(text) => {
                    if let Some(active) = picker.as_mut() {
                        if let Some(form) = active.new_session.as_mut() {
                            for ch in text.chars() {
                                form.push(ch);
                            }
                        }
                    }
                    if let Some(ui) = broadcast_ui.as_mut() {
                        if ui.pending.is_none() {
                            ui.editor.paste(&text);
                        }
                        continue;
                    }
                    if let Some(ui) = queue_ui.as_mut() {
                        if !ui.list && ui.confirm.is_none() {
                            ui.editor.paste(&text);
                        }
                        continue;
                    }
                    if help.open
                        || history_open
                        || picker.is_some()
                        || pending_confirm.is_some()
                        || pending_pass.is_some()
                        || pending_save
                        || copy.active
                        || search.open
                        || rename.is_some()
                        || diff_open.is_some()
                        || fan_compare.is_some()
                        || flow_ui.is_some()
                    {
                        continue;
                    }
                    let focused = tree.tab().state.focused;
                    let bytes = paste_to_bytes(&text, panes[focused].snapshot.modes);
                    if !bytes.is_empty() {
                        let id = tree.tab().state.panes[focused].id.clone();
                        pending_text = false;
                        if !gate_input(
                            &mut trust,
                            &id,
                            tokens,
                            &mut pending_confirm,
                            &mut notice,
                            now,
                            Payload::Text,
                        ) {
                            continue;
                        }
                        panes[focused]
                            .client
                            .send_event(json!({
                                "event": "input",
                                "data": b64_encode(&bytes),
                            }))
                            .await?;
                    }
                }
                CtEvent::FocusGained => {
                    terminal_focused = true;
                    send_focus(&mut panes[tree.tab().state.focused], true).await?;
                }
                CtEvent::FocusLost => {
                    terminal_focused = false;
                    send_focus(&mut panes[tree.tab().state.focused], false).await?;
                }
                CtEvent::Resize(width, height) => {
                    cols = width;
                    rows = height;
                }
            }
        }

        let size = terminal.size()?;
        let area = Rect::new(0, 0, size.width, size.height);
        let body = body_area(area);
        let labels = tree.tab_labels();
        let focused = tree.tab().state.focused;
        let active_tab = tree.workspaces[tree.active].active;
        let layout = tree.tab().state.layout;
        let metas = &tree.tab().state.panes;
        let zoomed = zoom_index(&tree, &zoom);
        let mut rects = tree.tab().state.rects(body);
        if let Some(index) = zoomed {
            if let Some(rect) = rects.get_mut(index) {
                *rect = body;
            }
        }
        let visible = crate::layout::visible_rects_with(
            layout,
            body,
            metas.len(),
            tree.tab().state.split.as_ref(),
            zoomed,
        );
        for &(index, rect) in &visible {
            let pane = &mut panes[index];
            let inner = pane_area(rect);
            if resize.is_none() && should_resize(infos.get(&metas[index].id).map(|info| info.alive))
            {
                let (width, height) = pty_size(rect, (cols, rows));
                if pane.cols != width || pane.rows != height {
                    // The emulator must use the same geometry as the child:
                    // with a 204-column grid decoding an 89-column redraw,
                    // line clears and wraps land in the wrong place. Only a
                    // closed session keeps its original grid and last frame.
                    pane.cols = width;
                    pane.rows = height;
                    pane.emu.resize(width, height);
                    pane.snapshot = pane.emu.snapshot();
                    pane.scroll_x = 0;
                    pane.scroll_y = 0;
                    pane.client
                        .send_event(json!({
                            "event": "resize",
                            "cols": width,
                            "rows": height,
                        }))
                        .await?;
                }
            }
            if inner.width > 0 && inner.height > 0 {
                // A history view must not be cropped by the live cursor: the
                // caret is hidden while scrolled and the whole snapshot is the
                // older window.
                if pane.snapshot.scrollback.at_bottom() {
                    let (x, y) = viewport_offset(
                        (pane.snapshot.cursor.col, pane.snapshot.cursor.row),
                        (inner.width, inner.height),
                        (pane.cols, pane.rows),
                        (pane.scroll_x, pane.scroll_y),
                    );
                    pane.scroll_x = x;
                    pane.scroll_y = y;
                } else {
                    pane.scroll_x = 0;
                    pane.scroll_y = 0;
                }
            }
        }

        if last_frame.elapsed() >= frame_interval {
            let tab_ranges = tab_ranges(&labels, tab_bar_width(area));
            let (plus, close, ws) = topbar_controls(area);
            // The top bar only carries the workspace label; while a divider is
            // being dragged it shows the two sizes that are changing.
            let right_label = if let Some(state) = resize.as_ref().filter(|state| state.active) {
                let sizes = tree.tab().state.rects(body);
                match state.divider.axis {
                    DividerAxis::X => format!(
                        "{}/{}",
                        sizes.get(state.divider.index).map_or(0, |rect| rect.width),
                        sizes
                            .get(state.divider.index + 1)
                            .map_or(0, |rect| rect.width)
                    ),
                    DividerAxis::Y => format!(
                        "alto {}/{}",
                        sizes.get(state.divider.index).map_or(0, |rect| rect.height),
                        sizes
                            .get(state.divider.index + 1)
                            .map_or(0, |rect| rect.height)
                    ),
                }
            } else {
                tree.workspace_label()
            };
            terminal.draw(|frame| {
                let blank = " ".repeat(usize::from(area.width));
                frame.render_widget(
                    Paragraph::new(blank),
                    Rect::new(area.x, area.y, area.width, 1),
                );
                for (index, label) in labels.iter().enumerate() {
                    let Some(&(start, end)) = tab_ranges.get(index) else {
                        continue;
                    };
                    let style = if index == active_tab {
                        Style::default().add_modifier(Modifier::REVERSED)
                    } else {
                        Style::default()
                    };
                    frame.render_widget(
                        Paragraph::new(label.clone()).style(style),
                        Rect::new(area.x + start, area.y, end - start, 1),
                    );
                }
                let button_style = Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD);
                frame.render_widget(Paragraph::new(NEW_TAB_LABEL).style(button_style), plus);
                frame.render_widget(Paragraph::new(CLOSE_TAB_LABEL).style(button_style), close);
                frame.render_widget(Paragraph::new(right_label).alignment(Alignment::Right), ws);

                for &(index, rect) in &visible {
                    let pane = &panes[index];
                    let inner = pane_area(rect);
                    if inner.width > 0 && inner.height > 0 {
                        paint_frame_area_viewport(
                            frame,
                            inner,
                            &pane.snapshot,
                            (pane.scroll_x, pane.scroll_y),
                            (pane.cols, pane.rows),
                        );
                        if search.open && search_pane.as_deref() == Some(metas[index].id.as_str()) {
                            let cols = inner
                                .width
                                .min(pane.cols)
                                .min(pane.snapshot.cols.saturating_sub(pane.scroll_x));
                            let rows = inner
                                .height
                                .min(pane.rows)
                                .min(pane.snapshot.rows.saturating_sub(pane.scroll_y));
                            let marks = highlight_rows(
                                &search,
                                pane.snapshot.scrollback.display_offset,
                                rows,
                                cols,
                                (pane.scroll_x, pane.scroll_y),
                            );
                            let buffer = frame.buffer_mut();
                            for &(row, first, last) in &marks.matches {
                                for col in first..=last {
                                    buffer[(inner.x + col, inner.y + row)].modifier |=
                                        Modifier::UNDERLINED;
                                }
                            }
                            for &(row, first, last) in &marks.current {
                                for col in first..=last {
                                    buffer[(inner.x + col, inner.y + row)].modifier |=
                                        Modifier::REVERSED;
                                }
                            }
                        }
                        if copy.active && copy_pane.as_deref() == Some(metas[index].id.as_str()) {
                            let cols = inner
                                .width
                                .min(pane.cols)
                                .min(pane.snapshot.cols.saturating_sub(pane.scroll_x));
                            let rows = inner
                                .height
                                .min(pane.rows)
                                .min(pane.snapshot.rows.saturating_sub(pane.scroll_y));
                            let buffer = frame.buffer_mut();
                            for (row, first, last) in selection_rows(
                                &copy,
                                pane.snapshot.scrollback.display_offset,
                                rows,
                                cols,
                                (pane.scroll_x, pane.scroll_y),
                            ) {
                                for col in first..=last {
                                    buffer[(inner.x + col, inner.y + row)].modifier |=
                                        Modifier::REVERSED;
                                }
                            }
                        }
                    }
                    let meta = &metas[index];
                    let usage = infos
                        .get(&meta.id)
                        .map(|info| info.usage)
                        .unwrap_or_default();
                    let label =
                        trust.label(&meta.label, &meta.id, tokens.contains_key(&meta.id), now);
                    let queued = queues.get(&meta.id).map_or(0, Queue::len);
                    let label = if queued == 0 {
                        label
                    } else {
                        format!("{label} · {queued} en cola")
                    };
                    let prefix = pane_title(
                        &label,
                        index,
                        focused,
                        states.get(&meta.id).map(String::as_str),
                        layout.as_str(),
                        pane.cols,
                        pane.rows,
                        pane.scroll_x,
                        pane.snapshot.scrollback.display_offset,
                        plain,
                    );
                    let suffix = format!(
                        " f:{}{}{}{}{}{} ",
                        flow_label(profile_config.as_ref(), &cost, &meta.id),
                        annotation_marker_severity(
                            plain,
                            pane_annotations.get(&meta.id),
                            annotation_severity,
                        ),
                        trace_marker(plain, pane_trace.get(&meta.id)),
                        step_marker(plain, steps.get(&meta.id).map(|step| step.kind)),
                        search_marker(&meta.id, search_pane.as_deref(), &search),
                        copy_marker_for(&meta.id, copy_pane.as_deref(), &copy),
                    );
                    let title = pane_title_line(prefix, &usage, suffix);
                    let border = if index == focused {
                        Style::default().fg(Color::Cyan)
                    } else {
                        Style::default()
                    };
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::ALL)
                            .title(title)
                            .border_style(border),
                        rect,
                    );
                }
                if let Some(divider) = hover {
                    if body.width > 0 && body.height > 0 {
                        let style = Style::default().bg(Color::Cyan);
                        match divider.axis {
                            DividerAxis::X => {
                                if divider.boundary > body.x && divider.boundary < body.right() {
                                    for x in [divider.boundary - 1, divider.boundary] {
                                        frame.render_widget(
                                            Paragraph::new(" ").style(style),
                                            Rect::new(x, body.y, 1, body.height),
                                        );
                                    }
                                }
                            }
                            DividerAxis::Y => {
                                if divider.boundary > body.y && divider.boundary < body.bottom() {
                                    for y in [divider.boundary - 1, divider.boundary] {
                                        frame.render_widget(
                                            Paragraph::new(" ".repeat(usize::from(body.width)))
                                                .style(style),
                                            Rect::new(body.x, y, body.width, 1),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                // The visible cursor is the focused pane's, at its viewport
                // position. Never clamp it to the pane edge: that would draw a
                // caret over text that has nothing to do with the child.
                if picker.is_none() && pending_confirm.is_none() && !help.open && flow_ui.is_none()
                {
                    if let Some(rect) = rects.get(focused) {
                        let pane = &panes[focused];
                        let inner = pane_area(*rect);
                        let copying =
                            copy.active && copy_pane.as_deref() == Some(metas[focused].id.as_str());
                        let position = if copying {
                            let row = i64::from(copy.head.line)
                                + i64::try_from(pane.snapshot.scrollback.display_offset)
                                    .unwrap_or(i64::MAX)
                                - i64::from(pane.scroll_y);
                            let col = i64::from(copy.head.col) - i64::from(pane.scroll_x);
                            (row >= 0 && col >= 0).then_some(Position {
                                x: col as u16,
                                y: row as u16,
                            })
                        } else {
                            viewport_cursor(&pane.snapshot, (pane.scroll_x, pane.scroll_y))
                        };
                        if let Some(position) = position {
                            if position.x < inner.width && position.y < inner.height {
                                frame.set_cursor_position(Position {
                                    x: inner.x + position.x,
                                    y: inner.y + position.y,
                                });
                            }
                        }
                    }
                }

                // The toast paints over the panels and under every overlay.
                if let Some(rect) = toast_rect(area) {
                    if let Some(entry) = notice
                        .current
                        .as_ref()
                        .filter(|entry| entry.at.elapsed() < Duration::from_secs(4))
                    {
                        let line = toast_line(&entry.text, rect.width);
                        frame.render_widget(
                            Paragraph::new(line)
                                .style(Style::default().fg(Color::Black).bg(Color::Yellow)),
                            rect,
                        );
                    }
                }

                if let Some(active) = picker.as_ref() {
                    let rect = picker_rect(area);
                    let rows = usize::from(rect.height.saturating_sub(2));
                    frame.render_widget(Clear, rect);
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Cyan))
                            .title(active.title(rows)),
                        rect,
                    );
                    if let Some(pending) = &active.pending_delegate {
                        let inner_width = rect.width.saturating_sub(2);
                        let visible = usize::from(rect.height.saturating_sub(2));
                        if active.handoff_view {
                            let lines = pending.handoff_lines(usize::from(inner_width).max(1));
                            let page = visible.saturating_sub(1).max(1);
                            let start = active.handoff_scroll.min(lines.len().saturating_sub(page));
                            for (index, line) in lines.iter().skip(start).take(page).enumerate() {
                                frame.render_widget(
                                    Paragraph::new(line.as_str())
                                        .style(Style::default().fg(Color::Gray)),
                                    Rect::new(
                                        rect.x + 1,
                                        rect.y + 1 + index as u16,
                                        inner_width,
                                        1,
                                    ),
                                );
                            }
                            if rect.height >= 3 {
                                frame.render_widget(
                                    Paragraph::new(format!(
                                        "v resumen · y crea · n/Esc vuelve · {}/{}",
                                        start + 1,
                                        lines.len()
                                    ))
                                    .alignment(Alignment::Center)
                                    .style(Style::default().fg(Color::Gray)),
                                    Rect::new(rect.x + 1, rect.y + rect.height - 1, inner_width, 1),
                                );
                            }
                        } else {
                            let lines = pending.summary();
                            for (index, line) in
                                lines.iter().take(visible.saturating_sub(1)).enumerate()
                            {
                                let style = if index == 0 {
                                    Style::default().fg(Color::Yellow)
                                } else {
                                    Style::default().fg(Color::Gray)
                                };
                                frame.render_widget(
                                    Paragraph::new(line.as_str()).style(style),
                                    Rect::new(
                                        rect.x + 1,
                                        rect.y + 1 + index as u16,
                                        inner_width,
                                        1,
                                    ),
                                );
                            }
                            if rect.height >= 3 {
                                frame.render_widget(
                                    Paragraph::new("v handoff · y crea · n/Esc vuelve")
                                        .alignment(Alignment::Center)
                                        .style(Style::default().fg(Color::Gray)),
                                    Rect::new(rect.x + 1, rect.y + rect.height - 1, inner_width, 1),
                                );
                            }
                        }
                    } else if let Some(form) = &active.delegate_form {
                        let inner_width = rect.width.saturating_sub(2);
                        let reason_prompt = "motivo: ";
                        let reason_available =
                            usize::from(inner_width).saturating_sub(reason_prompt.chars().count());
                        for slot in 0..3 {
                            let prompt = format!("comando {}: ", slot + 1);
                            let available =
                                usize::from(inner_width).saturating_sub(prompt.chars().count());
                            let preview = form.command_preview(slot, available);
                            let style = if form.field == DelegateField::Command
                                && form.command_slot == slot
                            {
                                Style::default().fg(Color::Yellow)
                            } else {
                                Style::default()
                            };
                            frame.render_widget(
                                Paragraph::new(format!("{prompt}{preview}")).style(style),
                                Rect::new(rect.x + 1, rect.y + 1 + slot as u16, inner_width, 1),
                            );
                        }
                        let reason_preview = form.preview(DelegateField::Reason, reason_available);
                        let reason_style = if form.field == DelegateField::Reason {
                            Style::default().fg(Color::Yellow)
                        } else {
                            Style::default()
                        };
                        frame.render_widget(
                            Paragraph::new(format!("{reason_prompt}{reason_preview}"))
                                .style(reason_style),
                            Rect::new(rect.x + 1, rect.y + 4, inner_width, 1),
                        );

                        let tasks_focused = form.field == DelegateField::Task;
                        let paths_focused = form.field == DelegateField::Paths;
                        let selected_paths = form.selected_paths();
                        let total_paths = form.paths.len();
                        if rect.height >= 9 {
                            if tasks_focused {
                                frame.render_widget(
                                    Paragraph::new(format!(
                                        "tareas: {} · j/k elige · Enter planifica",
                                        form.task_count()
                                    ))
                                    .style(Style::default().fg(Color::Yellow)),
                                    Rect::new(rect.x + 1, rect.y + 5, inner_width, 1),
                                );
                                let available = usize::from(rect.height.saturating_sub(7));
                                let start = form.task_window(available);
                                for (offset, index) in
                                    (start..form.task_count()).take(available).enumerate()
                                {
                                    let y = rect.y.saturating_add(6).saturating_add(offset as u16);
                                    if y >= rect.y.saturating_add(rect.height).saturating_sub(1) {
                                        break;
                                    }
                                    let style = if index == form.task_cursor {
                                        Style::default().fg(Color::Yellow)
                                    } else {
                                        Style::default()
                                    };
                                    frame.render_widget(
                                        Paragraph::new(
                                            form.task_row(index, usize::from(inner_width)),
                                        )
                                        .style(style),
                                        Rect::new(rect.x + 1, y, inner_width, 1),
                                    );
                                }
                            } else {
                                frame.render_widget(
                                    Paragraph::new(form.task_summary(usize::from(inner_width)))
                                        .style(Style::default().fg(Color::Gray)),
                                    Rect::new(rect.x + 1, rect.y + 5, inner_width, 1),
                                );
                            }
                        }
                        if !tasks_focused && rect.height >= 9 {
                            if paths_focused {
                                frame.render_widget(
                                    Paragraph::new(format!(
                                        "rutas: {selected_paths}/{total_paths} · espacio marca · \
                                         a todas · Enter planifica"
                                    ))
                                    .style(Style::default().fg(Color::Yellow)),
                                    Rect::new(rect.x + 1, rect.y + 6, inner_width, 1),
                                );
                                let available = usize::from(rect.height.saturating_sub(8));
                                let start = form.path_window(available);
                                for (offset, index) in
                                    (start..total_paths).take(available).enumerate()
                                {
                                    let y = rect.y.saturating_add(7).saturating_add(offset as u16);
                                    if y >= rect.y.saturating_add(rect.height).saturating_sub(1) {
                                        break;
                                    }
                                    let style = if index == form.path_cursor {
                                        Style::default().fg(Color::Yellow)
                                    } else {
                                        Style::default()
                                    };
                                    frame.render_widget(
                                        Paragraph::new(
                                            form.path_row(index, usize::from(inner_width)),
                                        )
                                        .style(style),
                                        Rect::new(rect.x + 1, y, inner_width, 1),
                                    );
                                }
                            } else {
                                frame.render_widget(
                                    Paragraph::new(format!(
                                        "rutas: {selected_paths}/{total_paths} · Tab para elegir"
                                    ))
                                    .style(Style::default().fg(Color::Gray)),
                                    Rect::new(rect.x + 1, rect.y + 6, inner_width, 1),
                                );
                            }
                        }
                        if rect.height >= 3 {
                            frame.render_widget(
                                Paragraph::new(
                                    "sin escribir aún · motivo explorar/paralelo/verificar",
                                )
                                .alignment(Alignment::Center)
                                .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + rect.height - 1, inner_width, 1),
                            );
                        }
                        if !paths_focused && !tasks_focused {
                            let (prompt, preview, line) = match form.field {
                                DelegateField::Command => {
                                    let prompt = format!("comando {}: ", form.command_slot + 1);
                                    let available = usize::from(inner_width)
                                        .saturating_sub(prompt.chars().count());
                                    (
                                        prompt,
                                        form.command_preview(form.command_slot, available),
                                        1 + form.command_slot as u16,
                                    )
                                }
                                DelegateField::Reason => {
                                    (reason_prompt.to_owned(), reason_preview, 4)
                                }
                                DelegateField::Task | DelegateField::Paths => {
                                    (String::new(), String::new(), 0)
                                }
                            };
                            let cursor_x = rect
                                .x
                                .saturating_add(1)
                                .saturating_add(prompt.chars().count() as u16)
                                .saturating_add(preview.chars().count() as u16)
                                .min(rect.right().saturating_sub(1));
                            let cursor_y = rect.y.saturating_add(line);
                            if cursor_y < rect.y.saturating_add(rect.height).saturating_sub(1) {
                                frame.set_cursor_position(Position {
                                    x: cursor_x,
                                    y: cursor_y,
                                });
                            }
                        }
                    } else if let Some(form) = &active.new_session {
                        let inner_width = rect.width.saturating_sub(2);
                        let command_prompt = "comando: ";
                        let cwd_prompt = "cwd: ";
                        let command_available =
                            usize::from(inner_width).saturating_sub(command_prompt.chars().count());
                        let cwd_available =
                            usize::from(inner_width).saturating_sub(cwd_prompt.chars().count());
                        let command_preview =
                            form.preview(NewSessionField::Command, command_available);
                        let cwd_preview = form.preview(NewSessionField::Cwd, cwd_available);
                        let command_style = if form.field == NewSessionField::Command {
                            Style::default().fg(Color::Yellow)
                        } else {
                            Style::default()
                        };
                        let cwd_style = if form.field == NewSessionField::Cwd {
                            Style::default().fg(Color::Yellow)
                        } else {
                            Style::default()
                        };
                        frame.render_widget(
                            Paragraph::new(format!("{command_prompt}{command_preview}"))
                                .style(command_style),
                            Rect::new(rect.x + 1, rect.y + 1, inner_width, 1),
                        );
                        if rect.height >= 4 {
                            frame.render_widget(
                                Paragraph::new(format!("{cwd_prompt}{cwd_preview}"))
                                    .style(cwd_style),
                                Rect::new(rect.x + 1, rect.y + 2, inner_width, 1),
                            );
                        }
                        let memory_line = form.memory.as_ref().map(|preview| preview.label());
                        if let Some(line) = &memory_line {
                            if rect.height >= 5 {
                                frame.render_widget(
                                    Paragraph::new(line.as_str())
                                        .style(Style::default().fg(Color::Gray)),
                                    Rect::new(rect.x + 1, rect.y + 3, inner_width, 1),
                                );
                            }
                        }
                        let hint_line = if memory_line.is_some() { 4 } else { 3 };
                        if rect.height >= hint_line + 2 {
                            frame.render_widget(
                                Paragraph::new("Tab campo · cwd vacío = cwd de este mux")
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + hint_line, inner_width, 1),
                            );
                        }
                        if rect.height >= 3 {
                            frame.render_widget(
                                Paragraph::new("Enter crea · Esc vuelve")
                                    .alignment(Alignment::Center)
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + rect.height - 1, inner_width, 1),
                            );
                        }
                        let (prompt, preview, line) = match form.field {
                            NewSessionField::Command => {
                                (command_prompt, command_preview.as_str(), 1)
                            }
                            NewSessionField::Cwd => (cwd_prompt, cwd_preview.as_str(), 2),
                        };
                        let cursor_x = rect
                            .x
                            .saturating_add(1)
                            .saturating_add(prompt.chars().count() as u16)
                            .saturating_add(preview.chars().count() as u16)
                            .min(rect.right().saturating_sub(1));
                        let cursor_y = rect.y.saturating_add(line);
                        if cursor_y < rect.y.saturating_add(rect.height).saturating_sub(1) {
                            frame.set_cursor_position(Position {
                                x: cursor_x,
                                y: cursor_y,
                            });
                        }
                    } else if let Some(pending) = &active.pending_outcome {
                        let inner_width = rect.width.saturating_sub(2);
                        if pending.verdict.is_none() {
                            frame.render_widget(
                                Paragraph::new(
                                    "¿valió? 1 valió · 2 no valió · 3 incierto · Esc vuelve",
                                )
                                .style(Style::default().fg(Color::Yellow)),
                                Rect::new(rect.x + 1, rect.y + 1, inner_width, 1),
                            );
                        } else {
                            frame.render_widget(
                                Paragraph::new(pending.note_line(usize::from(inner_width)))
                                    .style(Style::default().fg(Color::Yellow)),
                                Rect::new(rect.x + 1, rect.y + 1, inner_width, 1),
                            );
                            if let Some(error) = &pending.error {
                                if rect.height >= 4 {
                                    frame.render_widget(
                                        Paragraph::new(flat_bounded(
                                            error,
                                            usize::from(inner_width),
                                        ))
                                        .style(Style::default().fg(Color::Red)),
                                        Rect::new(rect.x + 1, rect.y + 2, inner_width, 1),
                                    );
                                }
                            }
                            if rect.height >= 3 {
                                frame.render_widget(
                                    Paragraph::new("Enter registra · Esc vuelve")
                                        .alignment(Alignment::Center)
                                        .style(Style::default().fg(Color::Gray)),
                                    Rect::new(rect.x + 1, rect.y + rect.height - 1, inner_width, 1),
                                );
                            }
                        }
                    } else if let Some(pending) = &active.pending_retire {
                        let inner_width = rect.width.saturating_sub(2);
                        let short: String = pending.id.chars().take(8).collect();
                        let route = infos
                            .get(&pending.id)
                            .and_then(|info| info.worktree.clone())
                            .map(|worktree| worktree.display().to_string())
                            .unwrap_or_else(|| {
                                "worktree desconocido; usa harpe delegate list".to_owned()
                            });
                        let inner = usize::from(inner_width).max(1);
                        let mut lines = vec![format!("¿retirar {short}? y/N")];
                        lines.push(flat_bounded(&pending.command, inner));
                        lines.extend(wrap_route(&route, inner, 4));
                        lines.push("cierra el panel y borra el worktree".to_owned());
                        for (index, line) in lines.iter().enumerate() {
                            let y = rect.y.saturating_add(1).saturating_add(index as u16);
                            if y < rect.y.saturating_add(rect.height).saturating_sub(1) {
                                frame.render_widget(
                                    Paragraph::new(line.as_str()).style(if index == 0 {
                                        Style::default().fg(Color::Yellow)
                                    } else {
                                        Style::default().fg(Color::Gray)
                                    }),
                                    Rect::new(rect.x + 1, y, inner_width, 1),
                                );
                            }
                        }
                        if rect.height >= 3 {
                            frame.render_widget(
                                Paragraph::new("y retira · n/Esc vuelve")
                                    .alignment(Alignment::Center)
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + rect.height - 1, inner_width, 1),
                            );
                        }
                    } else if let Some(pending) = &active.pending_close {
                        let inner_width = rect.width.saturating_sub(2);
                        let question = if pending.ids.len() == 1 {
                            let short: String = pending.ids[0].chars().take(8).collect();
                            format!("¿cerrar {short}? y/N")
                        } else {
                            format!("¿cerrar {} sesiones? y/N", pending.ids.len())
                        };
                        frame.render_widget(
                            Paragraph::new(question).style(Style::default().fg(Color::Yellow)),
                            Rect::new(rect.x + 1, rect.y + 1, inner_width, 1),
                        );
                        if rect.height >= 4 {
                            frame.render_widget(
                                Paragraph::new(pending.detail.clone())
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + 2, inner_width, 1),
                            );
                        }
                        if rect.height >= 3 {
                            frame.render_widget(
                                Paragraph::new("y cierra · n/Esc vuelve")
                                    .alignment(Alignment::Center)
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + rect.height - 1, inner_width, 1),
                            );
                        }
                    } else if let Some(pending) = &active.pending_inventory_retire {
                        let inner_width = rect.width.saturating_sub(2);
                        let inner = usize::from(inner_width).max(1);
                        let mut lines = vec![
                            flat_bounded(&pending.question(), inner),
                            flat_bounded(&format!("estado: {}", pending.estado), inner),
                        ];
                        lines.extend(wrap_route(
                            &pending.worktree.display().to_string(),
                            inner,
                            4,
                        ));
                        for (index, line) in lines.iter().enumerate() {
                            let y = rect.y.saturating_add(1).saturating_add(index as u16);
                            if y >= rect.y.saturating_add(rect.height).saturating_sub(1) {
                                break;
                            }
                            frame.render_widget(
                                Paragraph::new(line.clone()).style(if index == 0 {
                                    Style::default().fg(Color::Yellow)
                                } else {
                                    Style::default().fg(Color::Gray)
                                }),
                                Rect::new(rect.x + 1, y, inner_width, 1),
                            );
                        }
                        if rect.height >= 3 {
                            frame.render_widget(
                                Paragraph::new(if pending.session.is_some() {
                                    "y retira · n/Esc vuelve"
                                } else {
                                    "y borra el worktree · n/Esc vuelve"
                                })
                                .alignment(Alignment::Center)
                                .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + rect.height - 1, inner_width, 1),
                            );
                        }
                    } else if active.inventory_detail.is_some() {
                        let inner_width = rect.width.saturating_sub(2);
                        let lines = active.detail_lines(usize::from(inner_width));
                        let content_rows = usize::from(rect.height.saturating_sub(2));
                        for (offset, line) in lines.iter().take(content_rows).enumerate() {
                            frame.render_widget(
                                Paragraph::new(line.clone())
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + 1 + offset as u16, inner_width, 1),
                            );
                        }
                        if rect.height >= 3 {
                            frame.render_widget(
                                Paragraph::new("y copia · i/Esc vuelve")
                                    .alignment(Alignment::Center)
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + rect.height - 1, inner_width, 1),
                            );
                        }
                    } else if let Some(view) = &active.inventory {
                        let inner_width = rect.width.saturating_sub(2);
                        let visible_rows = active.inventory_visible_rows();
                        let mut filtered = view.clone();
                        filtered.rows = visible_rows.clone();
                        let lines = inventory_lines(&filtered, usize::from(inner_width));
                        let content_rows = usize::from(rect.height.saturating_sub(2));
                        let cursor_line = if visible_rows.is_empty() {
                            usize::MAX
                        } else {
                            1 + active.inventory_cursor
                        };
                        let start = if visible_rows.is_empty() {
                            0
                        } else {
                            cursor_line.saturating_sub(content_rows.saturating_sub(1))
                        };
                        for (offset, line) in
                            lines.iter().skip(start).take(content_rows).enumerate()
                        {
                            let index = start + offset;
                            let style = if index == cursor_line {
                                Style::default()
                                    .fg(Color::Yellow)
                                    .add_modifier(Modifier::REVERSED)
                            } else {
                                Style::default()
                            };
                            frame.render_widget(
                                Paragraph::new(line.clone()).style(style),
                                Rect::new(rect.x + 1, rect.y + 1 + offset as u16, inner_width, 1),
                            );
                        }
                        if rect.height >= 3 {
                            frame.render_widget(
                                Paragraph::new(active.inventory_footer(usize::from(inner_width)))
                                    .alignment(Alignment::Center)
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + rect.height - 1, inner_width, 1),
                            );
                        }
                    } else {
                        let start = active.window_start(rows);
                        for (offset, index) in active
                            .filter
                            .visible()
                            .iter()
                            .skip(start)
                            .take(rows)
                            .enumerate()
                        {
                            let entry = &active.entries[*index];
                            let y = rect.y.saturating_add(1).saturating_add(offset as u16);
                            let marker = if active.selected.contains(&entry.id) {
                                "●"
                            } else if *index == active.cursor {
                                ">"
                            } else {
                                " "
                            };
                            let style = if *index == active.cursor {
                                Style::default()
                                    .fg(Color::Yellow)
                                    .add_modifier(Modifier::REVERSED)
                            } else {
                                Style::default()
                            };
                            let line = picker_row_line(entry, plain, annotation_severity, marker);
                            frame.render_widget(
                                Paragraph::new(line).style(style),
                                Rect::new(rect.x + 1, y, rect.width.saturating_sub(2), 1),
                            );
                        }
                        if rect.height >= 3 {
                            let footer = active.footer(usize::from(rect.width.saturating_sub(2)));
                            frame.render_widget(
                                Paragraph::new(footer)
                                    .alignment(Alignment::Center)
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(
                                    rect.x + 1,
                                    rect.y + rect.height - 1,
                                    rect.width.saturating_sub(2),
                                    1,
                                ),
                            );
                        }
                    }
                }

                if let Some(id) = pending_pass.as_deref() {
                    let rect = confirm_rect(area);
                    let inner = rect.width.saturating_sub(2);
                    let label = panel_notice_label(&tree, &infos, id);
                    frame.render_widget(Clear, rect);
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Yellow))
                            .title(" confianza "),
                        rect,
                    );
                    let prefix = "¿pase de 15 min para ";
                    let suffix = "? y/N";
                    let label_width = usize::from(inner)
                        .saturating_sub(prefix.chars().count() + suffix.chars().count());
                    let short_label = diff_overlay::fit_diff(&label, label_width as u16);
                    let question = pass_question(&short_label);
                    frame.render_widget(
                        Paragraph::new(diff_overlay::fit_diff(&question, inner))
                            .style(Style::default().fg(Color::Yellow)),
                        Rect::new(rect.x + 1, rect.y + 1, inner, 1),
                    );
                }

                if let Some(id) = pending_confirm.as_deref() {
                    let rect = confirm_rect(area);
                    let inner = rect.width.saturating_sub(2);
                    let label = metas
                        .iter()
                        .find(|meta| meta.id == id)
                        .map(|meta| fan_entry_label(id, &meta.label, infos.get(id), None))
                        .unwrap_or_else(|| id.chars().take(8).collect());
                    frame.render_widget(Clear, rect);
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Yellow))
                            .title(if pending_prompt.is_some() {
                                " pegar prompt "
                            } else if pending_text {
                                " mensaje en cola "
                            } else {
                                " panel ajeno "
                            }),
                        rect,
                    );
                    let prefix = if pending_prompt.is_some() {
                        "Pegar prompt en "
                    } else if pending_text {
                        "Enviar el mensaje a "
                    } else {
                        "Teclear en "
                    };
                    let suffix = if pending_prompt.is_some() {
                        "? y/N · sin Enter"
                    } else {
                        "? y/N · sólo esta sesión"
                    };
                    let label_width = usize::from(inner)
                        .saturating_sub(prefix.chars().count() + suffix.chars().count());
                    let short_label = diff_overlay::fit_diff(&label, label_width as u16);
                    let question = format!("{prefix}{short_label}{suffix}");
                    frame.render_widget(
                        Paragraph::new(question).style(Style::default().fg(Color::Yellow)),
                        Rect::new(rect.x + 1, rect.y + 1, inner, 1),
                    );
                    if let Some(pending) = pending_prompt.as_ref() {
                        frame.render_widget(
                            Paragraph::new(format!("Vista: {}", pending.preview.excerpt)),
                            Rect::new(rect.x + 1, rect.y + 2, inner, 1),
                        );
                        let mut counts = format!(
                            "{} líneas · {} bytes · {} pegados · {}",
                            pending.preview.lines,
                            pending.preview.bytes,
                            pending.preview.pasted_bytes,
                            pending.profile
                        );
                        if pending.preview.truncated {
                            counts.push_str(" · acotado");
                        }
                        frame.render_widget(
                            Paragraph::new(counts).style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, rect.y + 3, inner, 1),
                        );
                    }
                }

                if pending_save {
                    let rect = confirm_rect(area);
                    let inner = rect.width.saturating_sub(2);
                    frame.render_widget(Clear, rect);
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Yellow))
                            .title(" guardar layout "),
                        rect,
                    );
                    frame.render_widget(
                        Paragraph::new(format!("Guardar {FILE_NAME} en el repo? y/N"))
                            .style(Style::default().fg(Color::Yellow)),
                        Rect::new(rect.x + 1, rect.y + 1, inner, 1),
                    );
                    frame.render_widget(
                        Paragraph::new("ids, foco y layout · sin tokens ni contenido")
                            .style(Style::default().fg(Color::Gray)),
                        Rect::new(rect.x + 1, rect.y + 2, inner, 1),
                    );
                }

                if help.open {
                    let lines = help_lines(&prefix_label);
                    let rect = help_rect(area, lines.len());
                    frame.render_widget(Clear, rect);
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Cyan))
                            .title(format!(" ayuda · {prefix_label}+? ")),
                        rect,
                    );
                    let inner_width = rect.width.saturating_sub(2);
                    let visible = usize::from(rect.height.saturating_sub(2));
                    for (index, line) in lines.iter().take(visible).enumerate() {
                        let style = if index == 0 {
                            Style::default().fg(Color::Cyan)
                        } else if help::is_heading(line) {
                            Style::default().fg(Color::Yellow)
                        } else {
                            Style::default()
                        };
                        frame.render_widget(
                            Paragraph::new(help::fit_line(line, usize::from(inner_width)))
                                .style(style),
                            Rect::new(rect.x + 1, rect.y + 1 + index as u16, inner_width, 1),
                        );
                    }
                }

                if history_open {
                    sync_history_cursor(
                        &notice,
                        &history_filter,
                        &mut history_cursor,
                        &mut history_focus,
                    );
                    let entries = notice.entries();
                    let visible = history_visible(entries, &history_filter);
                    let rect = help_rect(area, 14);
                    frame.render_widget(Clear, rect);
                    let inner_width = rect.width.saturating_sub(2);
                    if let Some(detail) = &history_detail {
                        let wrapped = history_lines(&detail.text, usize::from(inner_width));
                        let page = usize::from(rect.height.saturating_sub(3)).max(1);
                        let start = history_scroll.min(wrapped.len().saturating_sub(1));
                        frame.render_widget(
                            Block::default()
                                .borders(Borders::ALL)
                                .border_style(Style::default().fg(Color::Cyan))
                                .title(" Aviso · detalle "),
                            rect,
                        );
                        frame.render_widget(
                            Paragraph::new(format!("origen: {}", detail.origin))
                                .style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, rect.y + 1, inner_width, 1),
                        );
                        for (index, line) in wrapped.iter().skip(start).take(page).enumerate() {
                            frame.render_widget(
                                Paragraph::new(line.clone())
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + 2 + index as u16, inner_width, 1),
                            );
                        }
                        if rect.height >= 3 {
                            frame.render_widget(
                                Paragraph::new(
                                    history_notice
                                        .clone()
                                        .unwrap_or_else(|| "y copia · i/Esc vuelve".to_owned()),
                                )
                                .alignment(Alignment::Center)
                                .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + rect.height - 1, inner_width, 1),
                            );
                        }
                    } else {
                        let page = usize::from(rect.height.saturating_sub(2)).max(1);
                        let start = history_cursor.saturating_sub(page.saturating_sub(1));
                        let title = if history_filter.is_empty() {
                            format!(" Avisos · {} ", entries.len())
                        } else {
                            format!(" Avisos · {}/{} ", visible.len(), entries.len())
                        };
                        frame.render_widget(
                            Block::default()
                                .borders(Borders::ALL)
                                .border_style(Style::default().fg(Color::Cyan))
                                .title(title),
                            rect,
                        );
                        if visible.is_empty() && !history_filter.is_empty() {
                            frame.render_widget(
                                Paragraph::new("Sin coincidencias")
                                    .alignment(Alignment::Center)
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + 1, inner_width, 1),
                            );
                        }
                        for (offset, &entry_index) in
                            visible.iter().skip(start).take(page).enumerate()
                        {
                            let position = start + offset;
                            let entry = &entries[entry_index];
                            let age = age_label(entry.at.elapsed());
                            let prefix = if entry.origin == "picker" {
                                "picker · "
                            } else {
                                ""
                            };
                            let available = usize::from(inner_width)
                                .saturating_sub(age.chars().count() + 3 + prefix.chars().count());
                            let text = clip_tail(&entry.text, available);
                            let style = if position == history_cursor {
                                Style::default().fg(Color::Yellow)
                            } else {
                                Style::default()
                            };
                            frame.render_widget(
                                Paragraph::new(format!("{age} · {prefix}{text}")).style(style),
                                Rect::new(rect.x + 1, rect.y + 1 + offset as u16, inner_width, 1),
                            );
                        }
                        if rect.height >= 3 {
                            let footer = if history_editing {
                                format!("/{} · Enter aplica · Esc limpia", history_filter)
                            } else if !history_filter.is_empty() {
                                match history_notice.clone() {
                                    Some(message) => {
                                        format!("filtro: {} · {message}", history_filter)
                                    }
                                    None => format!("filtro: {}", history_filter),
                                }
                            } else {
                                history_notice.clone().unwrap_or_else(|| {
                                    "j/k mover · Enter/i detalle · y copia · Esc/h vuelve"
                                        .to_owned()
                                })
                            };
                            frame.render_widget(
                                Paragraph::new(footer)
                                    .alignment(Alignment::Center)
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + rect.height - 1, inner_width, 1),
                            );
                        }
                    }
                }

                if let Some(ui) = &broadcast_ui {
                    let rect = help_rect(area, 12);
                    frame.render_widget(Clear, rect);
                    let inner_width = rect.width.saturating_sub(2);
                    let footer_y = rect.y + rect.height - 1;
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Cyan))
                            .title(" difundir al fan "),
                        rect,
                    );
                    let mut y = rect.y + 1;
                    for target in &ui.targets {
                        if y >= footer_y {
                            break;
                        }
                        let text = if let Some(problem) = &target.problem {
                            format!("{} · {problem}", target.label)
                        } else {
                            format!("{} · disponible", target.label)
                        };
                        frame.render_widget(
                            Paragraph::new(diff_overlay::fit_diff(&text, inner_width))
                                .style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, y, inner_width, 1),
                        );
                        y = y.saturating_add(1);
                    }
                    render_message_editor(frame, rect.x + 1, inner_width, y, footer_y, &ui.editor);
                    if let Some(notice) = &ui.notice {
                        if footer_y > y {
                            frame.render_widget(
                                Paragraph::new(diff_overlay::fit_diff(notice, inner_width))
                                    .style(Style::default().fg(Color::Red)),
                                Rect::new(rect.x + 1, footer_y.saturating_sub(1), inner_width, 1),
                            );
                        }
                    }
                    let footer = if let Some((_, ids)) = &ui.pending {
                        let labels: Vec<&str> = ui
                            .targets
                            .iter()
                            .map(|target| target.label.as_str())
                            .collect();
                        format!(
                            "difundir a {} paneles ({})? y/N",
                            ids.len(),
                            labels.join(", ")
                        )
                    } else {
                        ui.editor.footer()
                    };
                    if rect.height >= 3 {
                        frame.render_widget(
                            Paragraph::new(diff_overlay::fit_diff(&footer, inner_width))
                                .alignment(Alignment::Center)
                                .style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, footer_y, inner_width, 1),
                        );
                    }
                }

                if let Some(ui) = &queue_ui {
                    let rect = help_rect(area, 8);
                    frame.render_widget(Clear, rect);
                    let inner_width = rect.width.saturating_sub(2);
                    let queue = queues.get(&ui.id);
                    let count = queue.map_or(0, Queue::len);
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Cyan))
                            .title(format!(
                                " cola: {} · {count}{} ",
                                ui.label,
                                if ui.editing_id.is_some() {
                                    " · editando mensaje"
                                } else {
                                    ""
                                }
                            )),
                        rect,
                    );
                    if ui.list {
                        let footer_y = rect.y + rect.height - 1;
                        let items: Vec<&crate::queue::Message> = queue
                            .map(|queue| queue.entries().iter().collect())
                            .unwrap_or_default();
                        let start_y = rect.y + 1;
                        let page = usize::from(footer_y.saturating_sub(start_y)).max(1);
                        let start = ui.cursor.saturating_sub(page.saturating_sub(1));
                        for (offset, message) in items.iter().skip(start).take(page).enumerate() {
                            let index = start + offset;
                            let text = format!(
                                "{}. {}",
                                index + 1,
                                diff_overlay::fit_diff(&queue::preview(&message.text), inner_width)
                            );
                            let mut style = Style::default().fg(Color::Gray);
                            if index == ui.cursor {
                                style = style.add_modifier(Modifier::REVERSED);
                            }
                            frame.render_widget(
                                Paragraph::new(diff_overlay::fit_diff(&text, inner_width))
                                    .style(style),
                                Rect::new(rect.x + 1, start_y + offset as u16, inner_width, 1),
                            );
                        }
                        if items.is_empty() {
                            frame.render_widget(
                                Paragraph::new("cola vacía")
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, start_y, inner_width, 1),
                            );
                        }
                        let footer = if let Some(expected) = ui.confirm {
                            let text = items
                                .iter()
                                .find(|message| message.id == expected)
                                .map(|message| message.text.as_str())
                                .unwrap_or("");
                            let prefix = "enviar ya: ";
                            let suffix = "? y/N";
                            let available = usize::from(inner_width)
                                .saturating_sub(prefix.chars().count() + suffix.chars().count());
                            let shown = if text.chars().count() <= available {
                                text.to_owned()
                            } else if available == 0 {
                                String::new()
                            } else {
                                let skip = text
                                    .chars()
                                    .count()
                                    .saturating_sub(available.saturating_sub(1));
                                format!("…{}", text.chars().skip(skip).collect::<String>())
                            };
                            format!("{prefix}{shown}{suffix}")
                        } else {
                            "j/k · x borra · e edita · Enter enviar ya · Esc editor".to_owned()
                        };
                        if rect.height >= 3 {
                            frame.render_widget(
                                Paragraph::new(diff_overlay::fit_diff(&footer, inner_width))
                                    .alignment(Alignment::Center)
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, footer_y, inner_width, 1),
                            );
                        }
                    } else {
                        let footer_y = rect.y + rect.height - 1;
                        let hint_y = footer_y.saturating_sub(1);
                        render_message_editor(
                            frame,
                            rect.x + 1,
                            inner_width,
                            rect.y + 1,
                            hint_y,
                            &ui.editor,
                        );
                        let hint =
                            ui.editor
                                .warning
                                .as_deref()
                                .unwrap_or(if ui.editing_id.is_some() {
                                    "F2 guarda · Esc cancela"
                                } else {
                                    "Enter salto · Tab lista · Esc cierra"
                                });
                        frame.render_widget(
                            Paragraph::new(diff_overlay::fit_diff(hint, inner_width))
                                .alignment(Alignment::Center)
                                .style(Style::default().fg(if ui.editor.warning.is_some() {
                                    Color::Yellow
                                } else {
                                    Color::Gray
                                })),
                            Rect::new(rect.x + 1, hint_y, inner_width, 1),
                        );
                        if rect.height >= 3 {
                            frame.render_widget(
                                Paragraph::new(diff_overlay::fit_diff(
                                    &ui.editor.footer(),
                                    inner_width,
                                ))
                                .alignment(Alignment::Center)
                                .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, footer_y, inner_width, 1),
                            );
                        }
                    }
                }

                if let Some(ui) = &cross_search_ui {
                    let rect = help_rect(area, 18);
                    frame.render_widget(Clear, rect);
                    let inner_width = rect.width.saturating_sub(2);
                    let footer_y = rect.y + rect.height - 1;
                    let panes_count = ui.indices.len();
                    let noun = if panes_count == 1 { "panel" } else { "paneles" };
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Cyan))
                            .title(format!(" buscar en el tab · {panes_count} {noun} ")),
                        rect,
                    );
                    let start_y = rect.y + 1;
                    frame.render_widget(
                        Paragraph::new(diff_overlay::fit_diff(
                            &format!("buscar: {}", ui.query),
                            inner_width,
                        ))
                        .style(Style::default().fg(Color::Yellow)),
                        Rect::new(rect.x + 1, start_y, inner_width, 1),
                    );
                    let notice_space = u16::from(ui.notice.is_some());
                    let view_bottom = footer_y.saturating_sub(1 + notice_space);
                    let rows = cross_rows(ui);
                    if rows.is_empty() {
                        frame.render_widget(
                            Paragraph::new("sin resultados")
                                .style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, start_y + 1, inner_width, 1),
                        );
                    } else {
                        let page =
                            usize::from(view_bottom.saturating_sub(start_y + 1)).min(CROSS_PAGE);
                        for (offset, (hit, text)) in
                            rows.iter().skip(ui.scroll).take(page).enumerate()
                        {
                            let mut style = if hit.is_none() {
                                Style::default().fg(Color::Yellow)
                            } else {
                                Style::default().fg(Color::Gray)
                            };
                            if *hit == Some(ui.cursor) {
                                style = style.add_modifier(Modifier::REVERSED);
                            }
                            frame.render_widget(
                                Paragraph::new(diff_overlay::fit_diff(text, inner_width))
                                    .style(style),
                                Rect::new(rect.x + 1, start_y + 1 + offset as u16, inner_width, 1),
                            );
                        }
                    }
                    let panels = if panes_count == 1 {
                        "1 panel".to_owned()
                    } else {
                        format!("{panes_count} paneles")
                    };
                    let results = if ui.report.total == 1 {
                        "1 resultado".to_owned()
                    } else {
                        format!("{} resultados", ui.report.total)
                    };
                    let footer = if ui.report.omitted > 0 {
                        format!("{panels} · {results} · +{}", ui.report.omitted)
                    } else {
                        format!("{panels} · {results}")
                    };
                    if rect.height >= 3 {
                        frame.render_widget(
                            Paragraph::new(diff_overlay::fit_diff(&footer, inner_width))
                                .alignment(Alignment::Center)
                                .style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, footer_y, inner_width, 1),
                        );
                    }
                    if let Some(notice) = &ui.notice {
                        if rect.height >= 4 {
                            frame.render_widget(
                                Paragraph::new(diff_overlay::fit_diff(notice, inner_width))
                                    .style(Style::default().fg(Color::Red)),
                                Rect::new(rect.x + 1, footer_y.saturating_sub(1), inner_width, 1),
                            );
                        }
                    }
                }

                if let Some(palette) = &palette {
                    let rect = help_rect(area, 20);
                    frame.render_widget(Clear, rect);
                    let inner_width = rect.width.saturating_sub(2);
                    let footer_y = rect.y + rect.height - 1;
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Cyan))
                            .title(" paleta "),
                        rect,
                    );
                    let start_y = rect.y + 1;
                    frame.render_widget(
                        Paragraph::new(diff_overlay::fit_diff(
                            &format!("› {}", palette.query),
                            inner_width,
                        ))
                        .style(Style::default().fg(Color::Yellow)),
                        Rect::new(rect.x + 1, start_y, inner_width, 1),
                    );
                    let entries = palette.visible();
                    let total = palette.total();
                    let mut y = start_y + 1;
                    let mut group = None;
                    for (index, entry) in entries.iter().enumerate() {
                        if group != Some(entry.group) {
                            group = Some(entry.group);
                            if y < footer_y {
                                frame.render_widget(
                                    Paragraph::new(diff_overlay::fit_diff(
                                        entry.group,
                                        inner_width,
                                    ))
                                    .style(Style::default().fg(Color::DarkGray)),
                                    Rect::new(rect.x + 1, y, inner_width, 1),
                                );
                                y += 1;
                            }
                        }
                        if y >= footer_y {
                            break;
                        }
                        let shortcut = entry.shortcut;
                        let reserved = shortcut.chars().count() as u16 + 1;
                        let name_width = inner_width.saturating_sub(reserved);
                        let name = diff_overlay::fit_diff(entry.name, name_width);
                        let padding = usize::from(inner_width)
                            .saturating_sub(name.chars().count() + shortcut.chars().count());
                        let mut style = Style::default().fg(Color::Gray);
                        if index == palette.cursor {
                            style = style.add_modifier(Modifier::REVERSED);
                        }
                        frame.render_widget(
                            Paragraph::new(Line::from(vec![
                                Span::styled(name, style),
                                Span::raw(" ".repeat(padding)),
                                Span::styled(
                                    shortcut.to_owned(),
                                    Style::default().fg(Color::DarkGray),
                                ),
                            ])),
                            Rect::new(rect.x + 1, y, inner_width, 1),
                        );
                        y += 1;
                    }
                    if entries.is_empty() {
                        frame.render_widget(
                            Paragraph::new("sin coincidencias")
                                .style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, y, inner_width, 1),
                        );
                        y += 1;
                    }
                    if total > entries.len() && y < footer_y {
                        frame.render_widget(
                            Paragraph::new(format!("+{} más", total - entries.len()))
                                .style(Style::default().fg(Color::DarkGray)),
                            Rect::new(rect.x + 1, y, inner_width, 1),
                        );
                        y += 1;
                    }
                    let selected = entries.get(palette.cursor).map(|entry| entry.description);
                    if let Some(description) = selected {
                        if y < footer_y {
                            frame.render_widget(
                                Paragraph::new(diff_overlay::fit_diff(description, inner_width))
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, y, inner_width, 1),
                            );
                        }
                    }
                    if rect.height >= 3 {
                        frame.render_widget(
                            Paragraph::new(diff_overlay::fit_diff(
                                &format!(
                                    "{}/{} · Enter ejecuta · Esc cierra",
                                    entries.len(),
                                    total
                                ),
                                inner_width,
                            ))
                            .alignment(Alignment::Center)
                            .style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, footer_y, inner_width, 1),
                        );
                    }
                }

                if let Some(ui) = &output_ui {
                    let rect = help_rect(area, 18);
                    frame.render_widget(Clear, rect);
                    let inner_width = rect.width.saturating_sub(2);
                    let footer_y = rect.y + rect.height - 1;
                    let title_label =
                        clip_tail(&ui.label, usize::from(rect.width.saturating_sub(13)));
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Cyan))
                            .title(format!(" salida · {title_label} ")),
                        rect,
                    );
                    let start_y = rect.y + 1;
                    let show_search = ui.editing_search || !ui.search_query.is_empty();
                    let search_space = u16::from(show_search);
                    let notice_space = u16::from(ui.notice.is_some());
                    let view_bottom = footer_y.saturating_sub(2 + search_space + notice_space);
                    let line_start = if show_search { start_y + 1 } else { start_y };
                    if show_search {
                        frame.render_widget(
                            Paragraph::new(diff_overlay::fit_diff(
                                &format!(
                                    "buscar: {} · {} coincidencia(s)",
                                    ui.search_query,
                                    ui.matches.len()
                                ),
                                inner_width,
                            ))
                            .style(Style::default().fg(Color::Yellow)),
                            Rect::new(rect.x + 1, start_y, inner_width, 1),
                        );
                    }
                    let view_height =
                        usize::from(view_bottom.saturating_sub(line_start)).min(OUTPUT_PAGE);
                    let lines = ui.lines();
                    if lines.is_empty() {
                        let text = if ui.dead {
                            output::NO_SESSION
                        } else {
                            "sin salida"
                        };
                        frame.render_widget(
                            Paragraph::new(text).style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, line_start, inner_width, 1),
                        );
                    } else {
                        for (offset, line) in
                            lines.iter().skip(ui.scroll).take(view_height).enumerate()
                        {
                            let absolute = ui.scroll + offset;
                            let current = !ui.filtered_mode
                                && ui.matches.get(ui.search_cursor) == Some(&absolute);
                            let style = if current {
                                Style::default().fg(Color::Yellow)
                            } else {
                                Style::default().fg(Color::Gray)
                            };
                            frame.render_widget(
                                Paragraph::new(diff_overlay::fit_diff(line, inner_width))
                                    .style(style),
                                Rect::new(rect.x + 1, line_start + offset as u16, inner_width, 1),
                            );
                        }
                    }
                    let stats =
                        output::stats_line(ui.filtered_mode, &ui.stats, ui.window.lines.len());
                    if rect.height >= 4 {
                        frame.render_widget(
                            Paragraph::new(diff_overlay::fit_diff(&stats, inner_width))
                                .style(Style::default().fg(Color::Yellow)),
                            Rect::new(rect.x + 1, footer_y.saturating_sub(1), inner_width, 1),
                        );
                        frame.render_widget(
                            Paragraph::new(output::SECRETS)
                                .alignment(Alignment::Center)
                                .style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, footer_y, inner_width, 1),
                        );
                    }
                    if show_search && rect.height >= 5 {
                        let footer = if ui.editing_search {
                            "Enter aplica · Esc limpia"
                        } else {
                            "n/p coincidencia · Enter salta · / busca · Esc cierra"
                        };
                        frame.render_widget(
                            Paragraph::new(footer)
                                .alignment(Alignment::Center)
                                .style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, footer_y.saturating_sub(2), inner_width, 1),
                        );
                    }
                    if let Some(notice) = &ui.notice {
                        if rect.height >= 5 {
                            frame.render_widget(
                                Paragraph::new(diff_overlay::fit_diff(notice, inner_width))
                                    .style(Style::default().fg(Color::Yellow)),
                                Rect::new(
                                    rect.x + 1,
                                    footer_y.saturating_sub(2 + search_space),
                                    inner_width,
                                    1,
                                ),
                            );
                        }
                    }
                }

                // The probe finishes in its own thread: pick the new lines up
                // here so `K` updates without a second `r`.
                if let Some(ui) = capabilities_ui.as_mut() {
                    ui.refresh_detection(&detect_cache);
                }
                if let Some(ui) = &capabilities_ui {
                    let count = if ui.notice.is_some() {
                        1
                    } else {
                        1 + ui.declaration.len() + ui.rows.len()
                    };
                    let rect = help_rect(area, count + 1);
                    frame.render_widget(Clear, rect);
                    let inner_width = rect.width.saturating_sub(2);
                    let footer_y = rect.y + rect.height - 1;
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Cyan))
                            .title(format!(" capacidades · {} ", ui.label)),
                        rect,
                    );
                    let start_y = rect.y + 1;
                    if let Some(notice) = &ui.notice {
                        frame.render_widget(
                            Paragraph::new(diff_overlay::fit_diff(notice, inner_width))
                                .style(Style::default().fg(Color::Red)),
                            Rect::new(rect.x + 1, start_y, inner_width, 1),
                        );
                    } else {
                        let lines = capabilities::render(&ui.header, &ui.rows, inner_width);
                        let mut y = start_y;
                        if let Some(header) = lines.first() {
                            frame.render_widget(
                                Paragraph::new(header.clone())
                                    .style(Style::default().fg(Color::Yellow)),
                                Rect::new(rect.x + 1, y, inner_width, 1),
                            );
                            y += 1;
                        }
                        for declaration in &ui.declaration {
                            if y >= footer_y {
                                break;
                            }
                            frame.render_widget(
                                Paragraph::new(diff_overlay::fit_diff(declaration, inner_width))
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, y, inner_width, 1),
                            );
                            y += 1;
                        }
                        for line in lines.iter().skip(1) {
                            if y >= footer_y {
                                break;
                            }
                            frame.render_widget(
                                Paragraph::new(line.clone())
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, y, inner_width, 1),
                            );
                            y += 1;
                        }
                    }
                    if rect.height >= 3 {
                        frame.render_widget(
                            Paragraph::new("r refresca · Esc/q cierra")
                                .alignment(Alignment::Center)
                                .style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, footer_y, inner_width, 1),
                        );
                    }
                }

                if let Some(ui) = &flow_ui {
                    let rect = flow_rect(area);
                    if rect.width >= 4 && rect.height >= 3 {
                        frame.render_widget(Clear, rect);
                        let inner_width = rect.width.saturating_sub(2);
                        let start_y = rect.y + 1;
                        let footer_y = rect.y + rect.height - 1;
                        let title = format!(
                            "flujo · {}/{}",
                            tree.workspaces[tree.active].name,
                            tree.tab().name
                        );
                        frame.render_widget(
                            Block::default()
                                .borders(Borders::ALL)
                                .border_style(Style::default().fg(Color::Cyan))
                                .title(title),
                            rect,
                        );
                        let focused_id = tree
                            .tab()
                            .state
                            .panes
                            .get(tree.tab().state.focused)
                            .map(|pane| pane.id.as_str());
                        let shown = ui.rows.len().min(flow::MAX_ROWS);
                        let offset = ui.cursor.saturating_sub(shown.saturating_sub(1));
                        for (row_offset, row) in ui.rows.iter().skip(offset).take(shown).enumerate()
                        {
                            let marker = if Some(row.id.as_str()) == focused_id {
                                "● "
                            } else {
                                "  "
                            };
                            let text = format!(
                                "{marker}{}",
                                flow::row_text(row, usize::from(inner_width).saturating_sub(2))
                            );
                            let mut style = Style::default().fg(Color::Gray);
                            if offset + row_offset == ui.cursor {
                                style = style.add_modifier(Modifier::REVERSED);
                            }
                            frame.render_widget(
                                Paragraph::new(text).style(style),
                                Rect::new(rect.x + 1, start_y + row_offset as u16, inner_width, 1),
                            );
                        }
                        let mut next_y = start_y + shown as u16;
                        let hidden = ui.rows.len().saturating_sub(shown);
                        if hidden > 0 {
                            frame.render_widget(
                                Paragraph::new(format!("+{hidden}"))
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, next_y, inner_width, 1),
                            );
                            next_y += 1;
                        }
                        if let Some(row) = ui.selected() {
                            let fallback = ProfileConfig::default();
                            let plan = profile_config
                                .as_ref()
                                .unwrap_or(&fallback)
                                .plan(Some(row.id.as_str()));
                            let state = infos
                                .get(&row.id)
                                .map(|info| info.state.as_str())
                                .unwrap_or("");
                            let inputs = ui.inputs.get(&row.id).cloned().unwrap_or_default();
                            let provider_line = providers::line(
                                &providers::status_of(&providers, &row.id),
                                usize::from(inner_width),
                            );
                            for line in flow::detail_lines(
                                row,
                                &inputs,
                                state,
                                &plan.label(),
                                Some(&provider_line),
                                usize::from(inner_width),
                            ) {
                                if next_y >= footer_y {
                                    break;
                                }
                                frame.render_widget(
                                    Paragraph::new(line).style(Style::default().fg(Color::Gray)),
                                    Rect::new(rect.x + 1, next_y, inner_width, 1),
                                );
                                next_y += 1;
                            }
                        }
                        if rect.height >= 2 {
                            if let Some(notice) = &ui.notice {
                                frame.render_widget(
                                    Paragraph::new(notice.as_str())
                                        .alignment(Alignment::Center)
                                        .style(Style::default().fg(Color::Yellow)),
                                    Rect::new(rect.x + 1, footer_y, inner_width, 1),
                                );
                            } else {
                                frame.render_widget(
                                    Paragraph::new(flow::footer(usize::from(inner_width)))
                                        .alignment(Alignment::Center)
                                        .style(Style::default().fg(Color::Gray)),
                                    Rect::new(rect.x + 1, footer_y, inner_width, 1),
                                );
                            }
                        }
                    }
                }

                if let Some(ui) = &inbox_ui {
                    let rect = help_rect(area, 14);
                    frame.render_widget(Clear, rect);
                    let inner_width = rect.width.saturating_sub(2);
                    let footer_y = rect.y + rect.height - 1;
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Cyan))
                            .title(format!(" Bandeja · {} pendientes ", ui.rows.len())),
                        rect,
                    );
                    let start_y = rect.y + 1;
                    let (shown, extra) = inbox::visible(&ui.rows);
                    if shown.is_empty() {
                        frame.render_widget(
                            Paragraph::new(inbox::EMPTY_TEXT)
                                .style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, start_y, inner_width, 1),
                        );
                    } else {
                        for (offset, row) in shown.iter().enumerate() {
                            let mut style = Style::default().fg(Color::Gray);
                            if offset == ui.cursor {
                                style = style.add_modifier(Modifier::REVERSED);
                            }
                            frame.render_widget(
                                Paragraph::new(inbox::row_text(row, inner_width)).style(style),
                                Rect::new(rect.x + 1, start_y + offset as u16, inner_width, 1),
                            );
                        }
                    }
                    let detail_y = start_y + shown.len() as u16;
                    if let Some(row) = ui.rows.get(ui.cursor) {
                        let active_place =
                            format!("{}/{}", tree.workspaces[tree.active].name, tree.tab().name);
                        let last = match &row.last {
                            Some(text) => format!("última: {}", diff_overlay::fit_diff(text, 60)),
                            None if row.place == active_place => {
                                "última: (sin salida todavía)".to_owned()
                            }
                            None => "última: sin vista (tab no cargado)".to_owned(),
                        };
                        let ages = match (row.output_age, row.age) {
                            (Some(output), Some(condition)) => format!(
                                "actividad: hace {} · espera: hace {}",
                                activity::format_age(output).trim(),
                                activity::format_age(condition).trim()
                            ),
                            (None, Some(condition)) => {
                                format!("espera: hace {}", activity::format_age(condition).trim())
                            }
                            (Some(output), None) => {
                                format!("actividad: hace {}", activity::format_age(output).trim())
                            }
                            (None, None) => String::new(),
                        };
                        let detail = if ages.is_empty() {
                            last
                        } else {
                            format!("{ages} · {last}")
                        };
                        if detail_y < footer_y {
                            frame.render_widget(
                                Paragraph::new(diff_overlay::fit_diff(&detail, inner_width))
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, detail_y, inner_width, 1),
                            );
                        }
                    }
                    let extra_text = inbox::footer(extra);
                    let controls = "j/k · Enter salta · r refresca · Esc cierra";
                    let footer = if extra_text.is_empty() {
                        controls.to_owned()
                    } else {
                        format!("{extra_text} · {controls}")
                    };
                    if rect.height >= 3 {
                        frame.render_widget(
                            Paragraph::new(diff_overlay::fit_diff(&footer, inner_width))
                                .alignment(Alignment::Center)
                                .style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, footer_y, inner_width, 1),
                        );
                    }
                }

                if let Some(fan) = &fan_compare {
                    if let Some(state) = &fan.diff {
                        let label = fan
                            .entries
                            .get(fan.cursor)
                            .map(|entry| entry.label.as_str())
                            .unwrap_or("?");
                        let raw_prefix = format!("diff: {label} · ");
                        let width = usize::from(help_rect(area, 20).width.saturating_sub(2));
                        let path_width =
                            width.saturating_sub(raw_prefix.chars().count().saturating_add(2));
                        let path = clip_tail(&state.view.dir.display().to_string(), path_width);
                        let title = format!(" {raw_prefix}{path} ");
                        let ui = DiffUi {
                            annotations: &diff_notes,
                            editor: diff_editor.as_ref(),
                            list: diff_annotation_list,
                            cursor: diff_annotation_cursor,
                            filter: &diff_annotation_filter,
                            editing_filter: diff_annotation_editing,
                        };
                        diff_overlay::render(
                            frame,
                            area,
                            &title,
                            state,
                            fan.diff_notice.as_deref(),
                            &ui,
                        );
                    } else {
                        let rect = help_rect(area, 20);
                        frame.render_widget(Clear, rect);
                        let inner_width = rect.width.saturating_sub(2);
                        frame.render_widget(
                            Block::default()
                                .borders(Borders::ALL)
                                .border_style(Style::default().fg(Color::Cyan))
                                .title(" comparar "),
                            rect,
                        );
                        frame.render_widget(
                            Paragraph::new(diff_overlay::fit_diff(
                                &format!(
                                    "comparar: {} paneles · {} ms",
                                    fan.entries.len(),
                                    fan.elapsed_ms
                                ),
                                inner_width,
                            ))
                            .style(Style::default().fg(Color::Yellow)),
                            Rect::new(rect.x + 1, rect.y + 1, inner_width, 1),
                        );
                        let footer_y = rect.y + rect.height - 1;
                        let inner_height = rect.height.saturating_sub(2);
                        let show_summary = inner_height >= 6;
                        if show_summary {
                            frame.render_widget(
                                Paragraph::new(diff_overlay::fit_diff(&fan.summary, inner_width))
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, rect.y + 2, inner_width, 1),
                            );
                        }
                        let panels_y = if show_summary { rect.y + 3 } else { rect.y + 2 };
                        let available = usize::from(footer_y.saturating_sub(panels_y));
                        let panels = fan.entries.len().min(available);
                        for (index, entry) in fan.entries.iter().take(panels).enumerate() {
                            let text = if let Some(problem) = &entry.problem {
                                format!("{} · {problem}", entry.label)
                            } else {
                                let view = entry.view.as_ref();
                                let files = view.map_or(0, |view| view.files.len());
                                let added: usize =
                                    view.map_or(0, |view| view.files.iter().map(|f| f.added).sum());
                                let removed: usize = view
                                    .map_or(0, |view| view.files.iter().map(|f| f.removed).sum());
                                let status = if files == 0 { "sin cambios" } else { "cambió" };
                                format!(
                                    "{} · {files} archivos · +{added} −{removed} · {status}",
                                    entry.label
                                )
                            };
                            let mut style = Style::default().fg(Color::Gray);
                            if index == fan.cursor {
                                style = style.add_modifier(Modifier::REVERSED);
                            }
                            frame.render_widget(
                                Paragraph::new(diff_overlay::fit_diff(&text, inner_width))
                                    .style(style),
                                Rect::new(rect.x + 1, panels_y + index as u16, inner_width, 1),
                            );
                        }
                        let after_panels = panels_y + panels as u16;
                        if footer_y > after_panels + 1 {
                            frame.render_widget(
                                Paragraph::new("─".repeat(usize::from(inner_width)))
                                    .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, after_panels, inner_width, 1),
                            );
                            let routes_y = after_panels + 1;
                            let available = usize::from(footer_y.saturating_sub(routes_y));
                            let mut shown = 0;
                            for row in &fan.rows {
                                if shown >= 12 || shown >= available {
                                    break;
                                }
                                let detail = if let Some(index) =
                                    row.cells.iter().position(|cell| *cell == FanCell::Only)
                                {
                                    Some(format!(
                                        "solo en {}",
                                        fan.entries
                                            .get(index)
                                            .map(|entry| entry.label.as_str())
                                            .unwrap_or("?")
                                    ))
                                } else if row.cells.contains(&FanCell::Differs) {
                                    Some("difiere".to_owned())
                                } else {
                                    None
                                };
                                let Some(detail) = detail else {
                                    continue;
                                };
                                frame.render_widget(
                                    Paragraph::new(diff_overlay::fit_diff(
                                        &format!("{} · {detail}", row.path),
                                        inner_width,
                                    ))
                                    .style(Style::default().fg(Color::Gray)),
                                    Rect::new(rect.x + 1, routes_y + shown as u16, inner_width, 1),
                                );
                                shown += 1;
                            }
                            if shown == 0 && available > 0 {
                                frame.render_widget(
                                    Paragraph::new("sin diferencias")
                                        .style(Style::default().fg(Color::Gray)),
                                    Rect::new(rect.x + 1, routes_y, inner_width, 1),
                                );
                            }
                        }
                        if rect.height >= 3 {
                            frame.render_widget(
                                Paragraph::new(
                                    "j/k panel · Enter/Tab diff · r refresca · Esc/q cierra",
                                )
                                .alignment(Alignment::Center)
                                .style(Style::default().fg(Color::Gray)),
                                Rect::new(rect.x + 1, footer_y, inner_width, 1),
                            );
                        }
                    }
                }

                if let Some(state) = &diff_open {
                    let title = diff_overlay::title(&state.view.dir, help_rect(area, 20).width);
                    let ui = DiffUi {
                        annotations: &diff_notes,
                        editor: diff_editor.as_ref(),
                        list: diff_annotation_list,
                        cursor: diff_annotation_cursor,
                        filter: &diff_annotation_filter,
                        editing_filter: diff_annotation_editing,
                    };
                    diff_overlay::render(frame, area, &title, state, diff_notice.as_deref(), &ui);
                }

                if let Some(form) = &rename {
                    let rect = help_rect(area, 3);
                    frame.render_widget(Clear, rect);
                    let inner_width = rect.width.saturating_sub(2);
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Cyan))
                            .title(format!(" {} ", form.target.title())),
                        rect,
                    );
                    frame.render_widget(
                        Paragraph::new(format!("{}▏", form.text())),
                        Rect::new(rect.x + 1, rect.y + 1, inner_width, 1),
                    );
                    if let Some(error) = &form.error {
                        frame.render_widget(
                            Paragraph::new(error.clone()).style(Style::default().fg(Color::Red)),
                            Rect::new(rect.x + 1, rect.y + 2, inner_width, 1),
                        );
                    }
                    if rect.height >= 4 {
                        frame.render_widget(
                            Paragraph::new("Enter guarda · Esc vuelve")
                                .alignment(Alignment::Center)
                                .style(Style::default().fg(Color::Gray)),
                            Rect::new(rect.x + 1, rect.y + rect.height - 2, inner_width, 1),
                        );
                    }
                }

                if copy.active || search.open {
                    let rect = Rect::new(area.x, area.y + area.height - 1, area.width, 1);
                    frame.render_widget(Clear, rect);
                    let line = if copy.active {
                        copy.status_line()
                    } else {
                        search.input_line()
                    };
                    frame.render_widget(Paragraph::new(line), rect);
                }
            })?;
            last_frame = Instant::now();
            // The OSC 9 bytes are written only after the frame is committed,
            // never from inside the draw closure.
            if let Some(state) = notifications.as_mut() {
                if !state.pending.is_empty() {
                    let batch = std::mem::take(&mut state.pending);
                    if let Some(text) =
                        state
                            .notifier
                            .on_decision(&batch, terminal_focused, Instant::now())
                    {
                        // Keep an echo in the notice history without a toast.
                        notice.push_from("mux", text);
                    }
                }
            }
        }
    }
}

/// The first terminal row is the tab bar; panes only use the rows below it.
fn body_area(area: Rect) -> Rect {
    Rect::new(
        area.x,
        area.y.saturating_add(1),
        area.width,
        area.height.saturating_sub(1),
    )
}

/// Attaches exactly the active tab's panes. Hidden tabs keep no connection and
/// no emulator, so they do not accumulate scrollback or daemon subscribers.
async fn attach_tab(
    pipe: &str,
    tree: &Workspaces,
    infos: &HashMap<String, SessionInfo>,
    tokens: &Tokens,
    (cols, rows): (u16, u16),
) -> Result<Vec<Pane>> {
    let mut panes = Vec::with_capacity(tree.tab().state.panes.len());
    for id in tree.active_ids() {
        let mut client = Client::open(pipe).await?;
        let response = client
            .request(request(
                "session.attach",
                json!({ "id": id, "token": tokens.get(&id) }),
            ))
            .await?;
        if response.get("ok") != Some(&Value::Bool(true)) {
            bail!("session.attach failed for {id}: {response}");
        }
        let (session_cols, session_rows) = infos
            .get(&id)
            .map(|info| (info.cols, info.rows))
            .unwrap_or((cols, rows));
        // Start at the session's own size so the first snapshot is decoded
        // with the geometry that produced it. The first frame resizes both the
        // PTY and this emulator to the pane.
        let emu = Emulator::new(session_cols.max(1), session_rows.max(1), SCROLLBACK);
        let snapshot = emu.snapshot();
        panes.push(Pane {
            client,
            emu,
            snapshot,
            cols: session_cols,
            rows: session_rows,
            scroll_x: 0,
            scroll_y: 0,
        });
    }
    Ok(panes)
}

/// Promptly releases the daemon subscribers before dropping their clients.
async fn detach_panes(panes: &mut Vec<Pane>) {
    for pane in panes.iter_mut() {
        let _ = pane.client.send_event(json!({ "event": "detach" })).await;
    }
    panes.clear();
}

async fn reattach_active(
    panes: &mut Vec<Pane>,
    tree: &mut Workspaces,
    pipe: &str,
    infos: &HashMap<String, SessionInfo>,
    tokens: &Tokens,
    (cols, rows): (u16, u16),
    terminal_focused: bool,
) -> Result<()> {
    if tree.is_empty() {
        detach_panes(panes).await;
        panes.clear();
        return Ok(());
    }
    detach_panes(panes).await;
    *panes = attach_tab(pipe, tree, infos, tokens, (cols, rows)).await?;
    let focused = tree
        .tab_mut()
        .state
        .focused
        .min(panes.len().saturating_sub(1));
    tree.tab_mut().state.focused = focused;
    if let Some(pane) = panes.get_mut(focused) {
        send_focus(pane, terminal_focused).await?;
    }
    Ok(())
}

async fn focus_pane(
    panes: &mut [Pane],
    tree: &mut Workspaces,
    index: usize,
    terminal_focused: bool,
) -> Result<()> {
    set_focus(panes, &mut tree.tab_mut().state, index, terminal_focused).await
}

/// Per-pane polling slice. Keeps the total idle cost near `EVENT_TIMEOUT`
/// while guaranteeing that every pane is actually polled each iteration.
fn pane_timeout(count: usize) -> Duration {
    EVENT_TIMEOUT
        .checked_div(count.max(1) as u32)
        .unwrap_or(EVENT_TIMEOUT)
        .max(Duration::from_millis(1))
}

/// `Done` is the detector's "idle, waiting for input" state: the process is
/// alive and must still be resized. Only a dead child keeps its last frame.
/// The decision uses `alive`, not the detector state, so `--plain` can resize
/// the same way without subscribing to agent awareness.
fn should_resize(alive: Option<bool>) -> bool {
    alive != Some(false)
}

/// In tmux-pure mode no agent state reaches the screen: titles, picker rows
/// and notices must not depend on the detector.
pub fn visible_state(plain: bool, state: Option<&str>) -> &str {
    if plain {
        ""
    } else {
        state.unwrap_or("?")
    }
}

/// Pane title shared by interactive rendering and contract tests. Tmux-pure
/// mode keeps focus, layout, geometry and scroll markers, and drops only the
/// state icon.
// Keeping the formatter flat makes the render call and the contracts read the
// same way; grouping nine values in a struct would hide that correspondence.
#[allow(clippy::too_many_arguments)]
pub fn pane_title(
    label: &str,
    index: usize,
    focused: usize,
    state: Option<&str>,
    layout: &str,
    cols: u16,
    rows: u16,
    scroll_x: u16,
    scrollback_offset: usize,
    plain: bool,
) -> String {
    let marker = if index == focused { ">" } else { " " };
    let icon = if plain {
        String::new()
    } else {
        format!(" {}", state_icon(state.unwrap_or("?")))
    };
    let scroll = if scroll_x == 0 {
        String::new()
    } else {
        format!(" +{scroll_x}")
    };
    let history = if scrollback_offset == 0 {
        String::new()
    } else {
        format!(" ↕{scrollback_offset}")
    };
    format!(" {marker} {label}{icon} · {layout} · {cols}x{rows}{scroll}{history} ")
}

/// Compact per-pane resource panel. CPU is a sum over the process tree and can
/// exceed 100%; the suffix `p` is the number of descendant processes.
pub fn resource_summary(usage: &ResourceUsage) -> String {
    let cpu = if usage.cpu_percent.is_finite() {
        usage.cpu_percent.max(0.0)
    } else {
        0.0
    };
    format!(
        "{} · {cpu:.0}% · {}p",
        format_bytes(usage.memory_bytes),
        usage.children
    )
}

/// Pane title with the resource sample as its own span, so only that segment
/// carries the threshold colour. The text is identical to concatenating the
/// three strings.
pub fn pane_title_line(prefix: String, usage: &ResourceUsage, suffix: String) -> Line<'static> {
    Line::from(vec![
        Span::raw(prefix),
        Span::styled(
            resource_summary(usage),
            resource_style(resource_level(usage)),
        ),
        Span::raw(suffix),
    ])
}

/// One picker row with the resource sample isolated in its own coloured span.
/// The plain concatenation is exactly `PickerEntry::body_line`.
pub fn picker_row_line(
    entry: &PickerEntry,
    plain: bool,
    severity: AnnotationSeverity,
    marker: &str,
) -> Line<'static> {
    let (head, resources, tail) = entry.body_parts(plain, severity);
    let mut spans = vec![Span::raw(format!("{marker} {head}"))];
    if let Some(resources) = resources {
        spans.push(Span::raw(" · "));
        spans.push(Span::styled(
            resources,
            resource_style(resource_level(&entry.row.usage)),
        ));
    }
    spans.push(Span::raw(tail));
    Line::from(spans)
}

/// Drawable area of a bordered pane.
fn pane_area(rect: Rect) -> Rect {
    Rect::new(
        rect.x + 1,
        rect.y + 1,
        rect.width.saturating_sub(2),
        rect.height.saturating_sub(2),
    )
}

/// Last non-empty rendered row of one active snapshot.
fn last_snapshot_line(snapshot: &ScreenSnapshot) -> Option<String> {
    for row in (0..snapshot.rows).rev() {
        let mut text = String::new();
        for col in 0..snapshot.cols {
            let index = usize::from(row) * usize::from(snapshot.cols) + usize::from(col);
            if let Some(cell) = snapshot.cells.get(index) {
                text.push_str(&cell.text);
            }
        }
        let trimmed = text.trim_end();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    None
}

/// Mouse coordinates as the child expects them: relative to its own pane.
fn local_mouse(event: MouseEvent, rects: &[Rect], index: usize) -> MouseEvent {
    let inner = rects
        .get(index)
        .map(|rect| pane_area(*rect))
        .unwrap_or_else(|| Rect::new(0, 0, 1, 1));
    MouseEvent {
        kind: event.kind,
        column: event.column.saturating_sub(inner.x),
        row: event.row.saturating_sub(inner.y),
        modifiers: event.modifiers,
    }
}

/// Viewport origin that keeps the child's cursor visible without scrolling
/// past the live PTY area. The offset moves only when the cursor leaves the
/// window, so typing one character does not jump the whole screen.
fn viewport_offset(
    cursor: (u16, u16),
    view: (u16, u16),
    live: (u16, u16),
    current: (u16, u16),
) -> (u16, u16) {
    let (view_w, view_h) = view;
    let x = axis_offset(cursor.0, view_w, live.0, current.0);
    let y = axis_offset(cursor.1, view_h, live.1, current.1);
    (x, y)
}

fn axis_offset(cursor: u16, view: u16, live: u16, current: u16) -> u16 {
    if view == 0 || live == 0 {
        return 0;
    }
    let cursor = cursor.min(live - 1);
    let max = live.saturating_sub(view);
    let next = if cursor < current {
        cursor
    } else if cursor >= current.saturating_add(view) {
        cursor.saturating_sub(view - 1)
    } else {
        current
    };
    next.min(max)
}

/// Returns true when this chunk turned focus reporting (mode 1004) on.
fn feed_event(pane: &mut Pane, event: Value) -> Result<bool> {
    let focus_was_enabled = pane.snapshot.modes.focus;
    if let Some(data) = event.get("data").and_then(Value::as_str) {
        let bytes = b64_decode(data)?;
        pane.emu.process(&bytes)?;
        pane.snapshot = pane.emu.snapshot();
    }
    Ok(!focus_was_enabled && pane.snapshot.modes.focus)
}

async fn send_bytes(pane: &mut Pane, bytes: Vec<u8>) -> Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    pane.client
        .send_event(json!({
            "event": "input",
            "data": b64_encode(&bytes),
        }))
        .await
}

/// Send one queued line as the same two frames a typed message would use:
/// text, then the panel's Enter sequence.
/// Draw the six-line message editor and, when present, its paste warning just
/// above the footer. Lines are clipped, never scrolled horizontally.
fn render_message_editor(
    frame: &mut ratatui::Frame,
    x: u16,
    width: u16,
    top: u16,
    bottom: u16,
    editor: &message::Editor,
) {
    let warning_space = u16::from(editor.warning.is_some());
    let available = bottom.saturating_sub(top).saturating_sub(warning_space);
    let cursor_line = editor.cursor_line().saturating_sub(editor.scroll);
    let cursor_column = editor.cursor_column();
    for (offset, text) in editor.visible().iter().enumerate() {
        if offset as u16 >= available {
            break;
        }
        let y = top.saturating_add(offset as u16);
        if offset == cursor_line {
            let chars: Vec<char> = text.chars().collect();
            let before: String = chars.iter().take(cursor_column).collect();
            let cursor: String = chars
                .get(cursor_column)
                .map(char::to_string)
                .unwrap_or_else(|| " ".to_owned());
            let after: String = chars.iter().skip(cursor_column.saturating_add(1)).collect();
            let spans = vec![
                Span::raw(before),
                Span::styled(
                    cursor,
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(after),
            ];
            frame.render_widget(Paragraph::new(Line::from(spans)), Rect::new(x, y, width, 1));
        } else {
            frame.render_widget(
                Paragraph::new(diff_overlay::fit_diff(text, width))
                    .style(Style::default().fg(Color::Gray)),
                Rect::new(x, y, width, 1),
            );
        }
    }
    if let Some(warning) = &editor.warning {
        if bottom > top {
            frame.render_widget(
                Paragraph::new(diff_overlay::fit_diff(warning, width))
                    .style(Style::default().fg(Color::Yellow)),
                Rect::new(x, bottom.saturating_sub(1), width, 1),
            );
        }
    }
}

async fn send_queue_text(pane: &mut Pane, text: &str) -> Result<()> {
    let modes = pane.snapshot.modes;
    if modes.bracketed_paste {
        return send_bytes(pane, queue::paste_bytes(text)).await;
    }
    send_bytes(pane, text.as_bytes().to_vec()).await?;
    let enter = key_to_bytes(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), modes);
    send_bytes(pane, enter).await
}

/// Reports focus to a pane only when the child requested mode 1004.
async fn send_focus(pane: &mut Pane, gained: bool) -> Result<()> {
    let bytes = focus_to_bytes(gained, pane.snapshot.modes);
    send_bytes(pane, bytes).await
}

/// Moves mux focus and tells both PTYs about the change. Without the focus
/// sequences a TUI that enabled mode 1004 keeps ignoring keys on the new pane.
/// A terminal without focus must not claim a pane is focused.
async fn set_focus(
    panes: &mut [Pane],
    state: &mut MuxState,
    index: usize,
    terminal_focused: bool,
) -> Result<()> {
    if panes.is_empty() {
        return Ok(());
    }
    let old = state.focused;
    let next = index.min(panes.len() - 1);
    if next == old {
        return Ok(());
    }
    state.focused = next;

    let lost = focus_to_bytes(false, panes[old].snapshot.modes);
    let gained = if terminal_focused {
        focus_to_bytes(true, panes[next].snapshot.modes)
    } else {
        Vec::new()
    };
    send_bytes(&mut panes[old], lost).await?;
    send_bytes(&mut panes[next], gained).await
}

async fn send_key(pane: &mut Pane, key: KeyEvent) -> Result<()> {
    let modes = pane.snapshot.modes;
    if key.modifiers.contains(KeyModifiers::SHIFT)
        && !modes.alt_screen
        && matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
    {
        if key.code == KeyCode::PageUp {
            pane.emu.scroll_page_up();
        } else {
            pane.emu.scroll_page_down();
        }
        pane.snapshot = pane.emu.snapshot();
        return Ok(());
    }
    if !pane.snapshot.scrollback.at_bottom() && !is_ignored(key) {
        pane.emu.scroll_bottom();
        pane.snapshot = pane.emu.snapshot();
    }
    let bytes = key_to_bytes(key, modes);
    if !bytes.is_empty() {
        pane.client
            .send_event(json!({
                "event": "input",
                "data": b64_encode(&bytes),
            }))
            .await?;
    }
    Ok(())
}

async fn send_mouse(pane: &mut Pane, mouse: crossterm::event::MouseEvent) -> Result<()> {
    let bytes = mouse_to_bytes(mouse, pane.snapshot.modes);
    if !bytes.is_empty() {
        pane.client
            .send_event(json!({
                "event": "input",
                "data": b64_encode(&bytes),
            }))
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{MouseButton, MouseEventKind};

    #[test]
    fn flow_label_reflects_profile_and_bypass() {
        let mut config = ProfileConfig::default();
        let cost = CostReport::default();
        assert_eq!(flow_label(Some(&config), &cost, "s1"), "equilibrado 0 B");
        config.set_panel("s1", PanelMode::Off);
        assert_eq!(flow_label(Some(&config), &cost, "s1"), "off");
        assert_eq!(flow_label(None, &cost, "s1"), "error");
    }

    #[test]
    fn flow_toggle_restores_an_explicit_panel_profile() {
        use harpe_profile::Profile;

        let mut config = ProfileConfig::default();
        config.set_panel("s1", PanelMode::Profile(Profile::Rigorous));
        let (off, remembered) = toggle_panel_mode(&config, "s1", None);
        assert_eq!(off, PanelMode::Off);
        assert_eq!(remembered, Some(PanelMode::Profile(Profile::Rigorous)));

        config.set_panel("s1", off);
        let (back, cleared) = toggle_panel_mode(&config, "s1", remembered);
        assert_eq!(back, PanelMode::Profile(Profile::Rigorous));
        assert_eq!(cleared, None);

        let mut inherited = ProfileConfig::default();
        let (off, remembered) = toggle_panel_mode(&inherited, "s2", None);
        inherited.set_panel("s2", off);
        let (back, _) = toggle_panel_mode(&inherited, "s2", remembered);
        assert_eq!(back, PanelMode::Inherit);
    }

    #[test]
    fn narrow_panes_keep_a_readable_minimum_pty() {
        assert_eq!(pty_size(Rect::new(0, 0, 20, 10), (200, 50)), (40, 24));
        assert_eq!(pty_size(Rect::new(0, 0, 120, 50), (200, 50)), (118, 48));
        assert_eq!(pty_size(Rect::new(0, 0, 40, 20), (60, 20)), (40, 20));
    }

    #[test]
    fn el_emulador_debe_seguir_el_ancho_del_redraw() {
        let mut emu = Emulator::new(204, 47, SCROLLBACK);
        emu.process(b"X").unwrap();
        emu.resize(89, 41);
        // Column 89 exists in the child's grid but wraps in a 204-column one.
        emu.process(b"\x1b[1;89HZ").unwrap();
        let snapshot = emu.snapshot();
        assert_eq!(snapshot.cols, 89);
        assert_eq!(snapshot.cursor.col, 88);
        assert_eq!(snapshot.cursor.row, 0);
    }

    #[test]
    fn todos_los_paneles_tienen_presupuesto_de_lectura() {
        assert_eq!(pane_timeout(1), Duration::from_millis(8));
        assert_eq!(pane_timeout(2), Duration::from_millis(4));
        assert_eq!(pane_timeout(4), Duration::from_millis(2));
        assert_eq!(pane_timeout(100), Duration::from_millis(1));
    }

    #[test]
    fn el_click_se_traduce_a_coordenadas_del_panel() {
        let rects = vec![Rect::new(0, 0, 40, 20), Rect::new(40, 0, 40, 20)];
        let event = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 55,
            row: 9,
            modifiers: KeyModifiers::NONE,
        };
        let local = local_mouse(event, &rects, 1);
        assert_eq!(local.column, 14);
        assert_eq!(local.row, 8);
    }

    #[test]
    fn la_barra_de_pestanas_no_quita_espacio_a_los_paneles() {
        assert_eq!(body_area(Rect::new(0, 0, 80, 24)), Rect::new(0, 1, 80, 23));
        assert_eq!(body_area(Rect::new(0, 0, 80, 1)), Rect::new(0, 1, 80, 0));
    }

    #[test]
    fn done_es_idle_y_tambien_se_redimensiona() {
        assert!(should_resize(None));
        assert!(should_resize(Some(true)));
        assert!(!should_resize(Some(false)));
    }

    #[test]
    fn viewport_sigue_al_cursor_y_no_se_pasa_del_pty() {
        // Cursor beyond the pane width: scroll just enough to reveal it.
        assert_eq!(viewport_offset((45, 5), (39, 22), (80, 24), (0, 0)), (7, 0));
        // One more character scrolls by one column, not a whole screen.
        assert_eq!(viewport_offset((46, 5), (39, 22), (80, 24), (7, 0)), (8, 0));
        // Moving back to the left follows immediately.
        assert_eq!(viewport_offset((3, 5), (39, 22), (80, 24), (8, 0)), (3, 0));
        // Clamped at the live PTY edge and at the bottom.
        assert_eq!(
            viewport_offset((79, 23), (39, 22), (80, 24), (0, 0)),
            (41, 2)
        );
        // A viewport bigger than the PTY never scrolls.
        assert_eq!(
            viewport_offset((39, 10), (80, 24), (40, 24), (0, 0)),
            (0, 0)
        );
    }

    fn session_info(id: &str, delegated: bool) -> SessionInfo {
        SessionInfo {
            id: id.to_owned(),
            command: vec!["opencode".to_owned()],
            alive: true,
            cols: 80,
            rows: 24,
            state: "working".to_owned(),
            needs_decision: false,
            lines: 0,
            bytes: 0,
            limit_lines: 10_000,
            pid: None,
            usage: Default::default(),
            delegated,
            worktree: delegated.then(|| PathBuf::from("C:/repo-harpe-t1")),
            repo: delegated.then(|| PathBuf::from("C:/repo")),
            cwd: None,
            title: None,
            declared: None,
        }
    }

    #[test]
    fn steps_skip_off_profiles_and_keep_dead_steps() {
        let dir = std::env::temp_dir().join(format!(
            "harpe-mux-steps-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp");
        let mut off = session_info("a", false);
        off.alive = true;
        let mut dead = session_info("b", false);
        dead.alive = false;
        let infos = HashMap::from([("a".to_owned(), off), ("b".to_owned(), dead)]);
        let config = ProfileConfig {
            panels: std::collections::BTreeMap::from([("a".to_owned(), PanelMode::Off)]),
            ..ProfileConfig::default()
        };
        let previous_step = next_workflow(&WorkflowInputs::default());
        let previous = HashMap::from([
            ("b".to_owned(), previous_step.clone()),
            ("gone".to_owned(), previous_step.clone()),
        ]);
        let tree = Workspaces::from_specs(vec![parse_tab_spec("repo/tab1:a,b", 1).unwrap()])
            .expect("tree");
        let mut reviews = PanelReview::default();

        let steps = steps_for(
            &dir,
            &tree,
            &infos,
            Some(&config),
            &previous,
            &mut reviews,
            Path::new("."),
            Instant::now(),
        );

        assert!(!steps.contains_key("a"), "an off profile has no step");
        assert_eq!(
            steps.get("b"),
            Some(&previous_step),
            "a dead panel keeps it"
        );
        assert_eq!(
            steps.get("gone"),
            Some(&previous_step),
            "an id absent from infos keeps its last step"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_writes_layout_and_last_sidecar() {
        let dir = std::env::temp_dir().join(format!("harpe-save-last-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let profile = dir.join(".harpe");
        std::fs::create_dir_all(&profile).expect("profile");
        let tree = Workspaces::from_specs(vec![parse_tab_spec("repo/tab1:aaa", 1).unwrap()])
            .expect("tree");
        let info = SessionInfo {
            id: "aaa".to_owned(),
            command: vec!["opencode".to_owned()],
            alive: true,
            cols: 80,
            rows: 24,
            state: "Working".to_owned(),
            needs_decision: false,
            lines: 0,
            bytes: 0,
            limit_lines: 0,
            pid: None,
            usage: Default::default(),
            delegated: false,
            worktree: None,
            repo: None,
            cwd: Some(dir.clone()),
            title: Some("shell".to_owned()),
            declared: None,
        };
        let infos = HashMap::from([("aaa".to_owned(), info)]);
        let text = save_layout(&dir, &profile, &tree, &infos, 9).expect("save");
        assert!(text.contains("layout guardado"), "{text}");
        assert!(text.contains("reabrir: 1 sesiones"), "{text}");
        assert!(profile.join("mux-layout.json").is_file());
        let saved = mux_last::load(&profile);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id, "aaa");
        assert_eq!(saved[0].title.as_deref(), Some("shell"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// AC-2/AC-4/AC-5: the autosave writes only the sidecar, fuses with the
    /// previous file, and an empty live set does not empty it. The manual save
    /// still writes the three.
    #[test]
    fn autosave_writes_only_the_sidecar_and_merges() {
        let dir = std::env::temp_dir().join(format!("harpe-auto-last-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let profile = dir.join(".harpe");
        std::fs::create_dir_all(&profile).expect("profile");
        let tree = Workspaces::from_specs(vec![parse_tab_spec("repo/tab1:aaa", 1).unwrap()])
            .expect("tree");
        let info = SessionInfo {
            id: "aaa".to_owned(),
            command: vec!["opencode".to_owned()],
            alive: true,
            cols: 80,
            rows: 24,
            state: "Working".to_owned(),
            needs_decision: false,
            lines: 0,
            bytes: 0,
            limit_lines: 0,
            pid: None,
            usage: Default::default(),
            delegated: false,
            worktree: None,
            repo: None,
            cwd: Some(dir.clone()),
            title: Some("shell".to_owned()),
            declared: None,
        };
        let infos = HashMap::from([("aaa".to_owned(), info)]);
        autosave_last(&dir, &profile, &tree, &infos, &HashSet::new(), 100).expect("autosave");
        assert!(profile.join("mux-last.json").is_file());
        assert!(!profile.join("mux-layout.json").exists(), "sólo el sidecar");
        assert!(!profile.join("mux-ratios.json").exists(), "sólo el sidecar");
        let saved = mux_last::load(&profile);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id, "aaa");

        // A previous closed entry survives the next autosave by id and TTL.
        let closed = mux_last::LastSession {
            id: "cerrada".to_owned(),
            title: None,
            cwd: dir.to_string_lossy().into_owned(),
            command: vec!["sh".to_owned()],
            saved_at: 100,
        };
        mux_last::write(
            &profile,
            &mux_last::LastFile {
                schema: mux_last::SCHEMA.to_owned(),
                sessions: vec![closed],
            },
        )
        .expect("sidecar previo");
        autosave_last(&dir, &profile, &tree, &infos, &HashSet::new(), 200)
            .expect("autosave fusionado");
        let saved = mux_last::load(&profile);
        let ids: Vec<&str> = saved.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, vec!["aaa", "cerrada"], "{saved:?}");

        // No live sessions never wipes the file.
        autosave_last(
            &dir,
            &profile,
            &tree,
            &HashMap::new(),
            &HashSet::from(["aaa".to_owned()]),
            300,
        )
        .expect("autosave vacío");
        let saved = mux_last::load(&profile);
        let ids: Vec<&str> = saved.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, vec!["aaa", "cerrada"], "{saved:?}");
        let closed_now = saved.iter().find(|entry| entry.id == "aaa").expect("aaa");
        assert_eq!(closed_now.saved_at, 300, "TTL desde el cierre");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn capabilities_keep_the_declaration_without_a_session() {
        let tree = Workspaces::from_specs(vec![parse_tab_spec("repo/tab1:aaa", 1).unwrap()])
            .expect("tree");
        let providers: Result<Providers, String> = Err("json".to_owned());
        let cache = new_detect_cache();
        let (label, header, rows, base, notice) = capabilities_snapshot(
            &tree,
            &HashMap::new(),
            &Tokens::new(),
            &[],
            &providers,
            "aaa",
            62,
        );
        assert!(label.contains("aaa"), "{label}");
        assert_eq!(header, "sin panel");
        assert!(notice.is_none());
        assert!(rows.is_empty());
        assert_eq!(base, vec!["proveedor inválido: json".to_owned()]);
        let (revision, local) = detect_view(&cache, 62);
        assert_eq!(revision, 0);
        assert_eq!(local, vec!["local: detectando…".to_owned()]);
    }

    #[test]
    fn capabilities_show_the_cached_runtimes() {
        let tree = Workspaces::from_specs(vec![parse_tab_spec("repo/tab1:aaa", 1).unwrap()])
            .expect("tree");
        let providers: Result<Providers, String> = Ok(Providers::empty());
        let cache = new_detect_cache();
        {
            let mut state = cache.lock().expect("cache");
            store_report(
                &mut state,
                Some(providers_detect::Report {
                    schema: providers_detect::SCHEMA,
                    runtimes: vec![providers_detect::RuntimeReport {
                        runtime: "ollama".to_owned(),
                        endpoint: "127.0.0.1:11434".to_owned(),
                        reachable: true,
                        models: vec!["llama3.1:8b".to_owned(), "qwen2.5:7b".to_owned()],
                        error: None,
                    }],
                }),
            );
            state.started = Some(Instant::now());
        }
        let (_, _, _, base, _) = capabilities_snapshot(
            &tree,
            &HashMap::new(),
            &Tokens::new(),
            &[],
            &providers,
            "aaa",
            62,
        );
        assert_eq!(base, vec!["proveedor: sin declarar".to_owned()]);
        let (revision, local) = detect_view(&cache, 62);
        assert_eq!(revision, 1);
        assert_eq!(
            local,
            vec!["local: ollama 127.0.0.1:11434 · 2 modelos".to_owned()]
        );
    }

    #[test]
    fn capabilities_overlay_refreshes_when_the_probe_finishes() {
        let cache = new_detect_cache();
        let mut ui = CapabilitiesUi {
            id: None,
            label: String::new(),
            header: String::new(),
            rows: Vec::new(),
            declaration: vec![
                "proveedor: sin declarar".to_owned(),
                "local: detectando…".to_owned(),
            ],
            base: vec!["proveedor: sin declarar".to_owned()],
            width: 62,
            seen_revision: 0,
            notice: None,
        };
        assert!(!ui.refresh_detection(&cache), "no hay revisión nueva");
        {
            let mut state = cache.lock().expect("cache");
            store_report(
                &mut state,
                Some(providers_detect::Report {
                    schema: providers_detect::SCHEMA,
                    runtimes: Vec::new(),
                }),
            );
            state.started = Some(Instant::now());
        }
        assert!(
            ui.refresh_detection(&cache),
            "la revisión nueva despierta K"
        );
        assert_eq!(
            ui.declaration,
            vec![
                "proveedor: sin declarar".to_owned(),
                "local: sin runtimes".to_owned()
            ]
        );
        assert_eq!(ui.seen_revision, 1);
        let drawn = ui.declaration.clone();
        assert!(
            !ui.refresh_detection(&cache),
            "la misma revisión no redibuja"
        );
        assert_eq!(ui.declaration, drawn);
    }

    #[test]
    fn store_report_bumps_the_revision() {
        let mut state = DetectCache {
            report: None,
            started: None,
            running: false,
            revision: 0,
        };
        assert!(!store_report(&mut state, None), "error sin reporte previo");
        assert_eq!(state.revision, 0);
        let report = || providers_detect::Report {
            schema: providers_detect::SCHEMA,
            runtimes: Vec::new(),
        };
        assert!(store_report(&mut state, Some(report())));
        assert_eq!(state.revision, 1);
        assert!(store_report(&mut state, Some(report())));
        assert_eq!(state.revision, 2);
        assert!(
            store_report(&mut state, None),
            "un error con reporte previo también avisa"
        );
        assert_eq!(state.revision, 3);
        assert!(state.report.is_some(), "conserva el último reporte bueno");
    }

    #[test]
    fn detect_refresh_is_due_only_without_a_fresh_report() {
        let mut state = DetectCache {
            report: None,
            started: None,
            running: false,
            revision: 0,
        };
        assert!(detect_due(&state), "sin reporte");
        state.running = true;
        assert!(!detect_due(&state), "una detección en curso no se duplica");
        state.running = false;
        state.report = Some(providers_detect::Report {
            schema: providers_detect::SCHEMA,
            runtimes: Vec::new(),
        });
        state.started = Some(Instant::now());
        assert!(!detect_due(&state), "un reporte fresco se reusa");
        state.started = Some(Instant::now() - DETECT_TTL - Duration::from_secs(1));
        assert!(detect_due(&state), "más de 30 s pide refresco");
        state.started = None;
        assert!(detect_due(&state), "sin marca de tiempo se refresca");
    }

    #[test]
    fn flow_overlay_geometry_reaches_the_wide_row() {
        let narrow = flow_rect(Rect::new(0, 0, 62, 40));
        assert_eq!(narrow.width, 62);
        assert_eq!(narrow.height, 20);
        assert!(narrow.y >= 2, "the notice row stays visible");

        let standard = flow_rect(Rect::new(0, 0, 80, 40));
        assert_eq!(standard.width, 80);
        // Borders (2) + focus marker (2) leave the real row width at 76.
        assert_eq!(
            usize::from(standard.width.saturating_sub(4)),
            flow::WIDE_WIDTH
        );
        assert_eq!(standard.x, 0);

        let wide = flow_rect(Rect::new(0, 0, 120, 40));
        assert_eq!(wide.width, 88);
        assert_eq!(wide.x, 16);

        let short = flow_rect(Rect::new(0, 0, 120, 24));
        assert_eq!(short.height, 20);
        assert_eq!(short.y, 3);
    }

    #[test]
    fn unattachable_delegated_panels_are_pruned_and_focus_stays_valid() {
        let infos: HashMap<String, SessionInfo> = HashMap::from([
            ("humano".to_owned(), "h".to_owned()),
            ("sin-token".to_owned(), String::new()),
            ("con-token".to_owned(), "t".to_owned()),
        ])
        .into_keys()
        .map(|id| (id.clone(), session_info(&id, id != "humano")))
        .collect();
        let tokens = HashMap::from([("con-token".to_owned(), "t".to_owned())]);
        let mut tree = Workspaces::from_specs(vec![TabSpec {
            workspace: "w".to_owned(),
            name: "tab1".to_owned(),
            ids: vec![
                "humano".to_owned(),
                "sin-token".to_owned(),
                "con-token".to_owned(),
            ],
        }])
        .unwrap();
        tree.tab_mut().state.focused = 2;

        assert_eq!(
            prune_unattachable(&mut tree, &infos, &tokens),
            Pruned {
                dead: 0,
                untokened: 1
            }
        );
        assert_eq!(tree.active_ids(), ["humano", "con-token"]);
        assert_eq!(tree.tab().state.focused, 1);
    }

    #[test]
    fn dead_and_untokened_panels_are_counted_and_named_separately() {
        let mut muerto = session_info("muerto", false);
        muerto.alive = false;
        let infos: HashMap<String, SessionInfo> = HashMap::from([
            ("vivo".to_owned(), session_info("vivo", false)),
            ("muerto".to_owned(), muerto),
            ("sin-token".to_owned(), session_info("sin-token", true)),
            ("con-token".to_owned(), session_info("con-token", true)),
        ]);
        let tokens = HashMap::from([("con-token".to_owned(), "t".to_owned())]);
        let mut tree = Workspaces::from_specs(vec![TabSpec {
            workspace: "w".to_owned(),
            name: "tab1".to_owned(),
            ids: ["vivo", "muerto", "sin-token", "con-token"]
                .iter()
                .map(|id| (*id).to_owned())
                .collect(),
        }])
        .unwrap();

        let pruned = prune_unattachable(&mut tree, &infos, &tokens);
        assert_eq!(
            pruned,
            Pruned {
                dead: 1,
                untokened: 1
            }
        );
        assert_eq!(tree.active_ids(), ["vivo", "con-token"]);
        assert_eq!(
            prune_notice(pruned),
            "2 paneles omitidos (1 ya no vivos, 1 sin token)"
        );
        assert!(prune_notice(Pruned {
            dead: 1,
            untokened: 0
        })
        .contains("ya no vivo"));
        assert!(prune_notice(Pruned {
            dead: 0,
            untokened: 1
        })
        .contains("delegado sin token"));
    }

    #[test]
    fn the_picker_only_offers_delegated_panels_with_a_token() {
        let sessions = vec![
            session_info("humano", false),
            session_info("sin-token", true),
            session_info("con-token", true),
        ];
        let tokens = HashMap::from([("con-token".to_owned(), "t".to_owned())]);
        let entries = picker_entries(&sessions, false, &tokens, &PickerFilterEvidence::default());
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            ["humano", "con-token"]
        );
        let human = entries.iter().find(|entry| entry.id == "humano").unwrap();
        let delegated = entries
            .iter()
            .find(|entry| entry.id == "con-token")
            .unwrap();
        assert!(!human.delegated);
        assert!(delegated.delegated);
        assert!(delegated
            .body_line(false, AnnotationSeverity::All)
            .contains("[delegado]"));
    }

    #[test]
    fn picker_puts_notices_first_unless_plain() {
        let mut second = session_info("second", false);
        second.needs_decision = true;
        let sessions = vec![session_info("first", false), second];
        let tokens = HashMap::new();
        let evidence = PickerFilterEvidence::default();

        let readable = picker_entries(&sessions, false, &tokens, &evidence);
        assert_eq!(
            readable
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            ["second", "first"]
        );

        let plain = picker_entries(&sessions, true, &tokens, &evidence);
        assert_eq!(
            plain
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            ["first", "second"]
        );
    }

    #[test]
    fn the_first_key_to_a_foreign_panel_is_dropped_and_confirmed_once() {
        let mut trust = PanelTrust::new(&HashMap::from([(
            "ajeno".to_owned(),
            session_info("ajeno", true),
        )]));
        let tokens = HashMap::from([("ajeno".to_owned(), "t".to_owned())]);
        let mut pending = None;
        let mut notice = NoticeLog::default();
        let now = Instant::now();
        let key = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE);

        assert!(!gate_input(
            &mut trust,
            "ajeno",
            &tokens,
            &mut pending,
            &mut notice,
            now,
            Payload::Keys(&key),
        ));
        assert_eq!(pending.as_deref(), Some("ajeno"));

        trust.confirm("ajeno");
        pending = None; // the main loop consumed the `y` before confirming
        assert!(gate_input(
            &mut trust,
            "ajeno",
            &tokens,
            &mut pending,
            &mut notice,
            now,
            Payload::Keys(&key),
        ));
        assert!(pending.is_none());
    }

    #[test]
    fn pane_title_colours_only_the_resource_sample() {
        let usage = ResourceUsage {
            memory_bytes: 512 * 1024 * 1024,
            cpu_percent: 0.0,
            children: 1,
        };
        let line = pane_title_line("pre ".to_owned(), &usage, " post".to_owned());
        assert_eq!(line.spans.len(), 3);
        assert_eq!(line.spans[0].content.as_ref(), "pre ");
        assert_eq!(line.spans[1].content.as_ref(), "512.0 MiB · 0% · 1p");
        assert_eq!(line.spans[1].style.fg, Some(Color::Yellow));
        assert_eq!(line.spans[2].content.as_ref(), " post");
    }

    #[test]
    fn picker_row_colours_only_the_resource_sample() {
        let mut entry = PickerEntry::new("id", "cmd.exe", "Done");
        entry.row.usage = ResourceUsage {
            memory_bytes: 0,
            cpu_percent: 95.0,
            children: 2,
        };
        let line = picker_row_line(&entry, true, AnnotationSeverity::All, ">");
        assert_eq!(line.spans[0].content.as_ref(), "> id");
        assert_eq!(line.spans[2].content.as_ref(), "0 B · 95.0% · 2p");
        assert_eq!(line.spans[2].style.fg, Some(Color::Red));
        assert_eq!(line.spans[3].content.as_ref(), " · cmd.exe");
    }

    #[test]
    fn reopen_picker_shows_a_disabled_row_and_never_confirms_it() {
        let entry = PickerEntry::new("guardada", "shell", "sin cwd").with_reason("cwd no existe");
        let (_, _, tail) = entry.body_parts(true, AnnotationSeverity::All);
        assert!(tail.contains("deshabilitada: cwd no existe"), "{tail}");
        let picker = Picker::new(PickerMode::Reopen, vec![entry]);
        assert_eq!(PickerMode::Reopen.title(), " Reabrir sesión ");
        // The row stays visible with its reason, and Enter can never pick it.
        assert_eq!(picker.blocked_reason().as_deref(), Some("cwd no existe"));
        assert!(picker.ids().is_empty());

        // One entry at a time: a stale multi-selection never reopens the rest.
        let mut open = Picker::new(
            PickerMode::Reopen,
            vec![
                PickerEntry::new("guardada", "shell", "guardada"),
                PickerEntry::new("otra", "shell", "guardada"),
            ],
        );
        open.selected = vec!["guardada".to_owned(), "otra".to_owned()];
        assert_eq!(open.ids(), vec!["guardada".to_owned()]);
    }

    #[test]
    fn delegate_requests_normalise_reason_and_keep_task_optional() {
        let repo = Path::new("C:/repo");
        let form = DelegateFormRequest {
            command: "opencode".to_owned(),
            commands: vec!["opencode".to_owned()],
            reason: "  Verificar ".to_owned(),
            task: "   ".to_owned(),
            paths: vec!["src/lib.rs".to_owned()],
        };
        let request = delegate_request(repo, &form);
        assert_eq!(request.repo, repo);
        assert_eq!(request.dir, Path::new("C:/repo/.harpe"));
        assert_eq!(request.reason.as_deref(), Some("verificar"));
        assert_eq!(request.task, None);
        assert!(request.worktree.is_none());
        assert!(!request.allow_inside);
        // The form's selection is what travels, not `project_paths(repo)`.
        assert_eq!(request.paths, ["src/lib.rs"]);

        let form = DelegateFormRequest {
            command: "opencode".to_owned(),
            commands: vec!["opencode".to_owned()],
            reason: "explorar".to_owned(),
            task: " t1 ".to_owned(),
            paths: Vec::new(),
        };
        let request = delegate_request(repo, &form);
        assert_eq!(request.task.as_deref(), Some("t1"));
        assert!(request.paths.is_empty());
    }

    #[test]
    fn delegate_apply_request_reuses_the_planned_worktree() {
        let pending = PendingDelegate {
            parent: "parent".to_owned(),
            command: vec!["opencode".to_owned()],
            original_command: "opencode".to_owned(),
            reason: "explorar".to_owned(),
            task: Some("t1".to_owned()),
            paths: vec!["src/lib.rs".to_owned()],
            worktree: PathBuf::from("C:/repo-harpe-t1"),
            candidate: "a".repeat(64),
            files: 1,
            bytes: 10,
            panel_index: 1,
            warnings: Vec::new(),
            prompt: "HANDOFF".to_owned(),
            fan: None,
        };
        let request = delegate_apply_request(Path::new("C:/repo"), &pending);
        assert_eq!(request.panels, 1);
        assert_eq!(
            request.worktree.as_deref(),
            Some(Path::new("C:/repo-harpe-t1"))
        );
        assert_eq!(request.reason.as_deref(), Some("explorar"));
        assert_eq!(request.task.as_deref(), Some("t1"));
        assert_eq!(request.paths, ["src/lib.rs"]);
        assert_eq!(request.dir, Path::new("C:/repo/.harpe"));
    }

    #[test]
    fn close_params_only_approve_a_panel_with_a_token() {
        let tokens = HashMap::from([("delegado".to_owned(), "t".to_owned())]);
        let delegated = close_params("delegado", &tokens);
        assert_eq!(delegated["token"], "t");
        assert_eq!(delegated["approve"], true);

        let human = close_params("humano", &tokens);
        assert_eq!(human["token"], Value::Null);
        assert_eq!(human["approve"], false);
    }

    #[test]
    fn the_retire_confirmation_uses_the_program_and_the_session_worktree() {
        let infos = HashMap::from([("panel-1".to_owned(), session_info("panel-1", true))]);
        let pending = PendingRetire {
            id: "panel-1".to_owned(),
            // What the picker entry carries: the already injected command.
            command: "opencode --prompt Delegación con motivo: explorar".to_owned(),
        };
        let confirmed = retire_pending(pending, &infos).unwrap();
        assert_eq!(confirmed.id, "panel-1");
        assert_eq!(confirmed.command, "opencode");
        assert_eq!(
            infos["panel-1"].worktree.as_deref(),
            Some(Path::new("C:/repo-harpe-t1"))
        );

        // A human session has no worktree: there is nothing to confirm.
        let infos = HashMap::from([("humano-1".to_owned(), session_info("humano-1", false))]);
        let unknown = retire_pending(
            PendingRetire {
                id: "humano-1".to_owned(),
                command: "bash".to_owned(),
            },
            &infos,
        );
        assert!(unknown.is_none());
    }

    #[test]
    fn clip_tail_keeps_the_head_of_text_and_the_tail_of_a_route() {
        // Short text is untouched and controls are flattened.
        assert_eq!(clip_tail("sesión cerrada", 20), "sesión cerrada");
        assert_eq!(clip_tail("a\nb", 10), "a b");
        assert_eq!(clip_tail("recortado", 0), "");

        // A normal notice keeps its beginning and marks the cut with `…`.
        let notice = "sesión cerrada tras retirar el panel delegado";
        let clipped = clip_tail(notice, 10);
        assert_eq!(clipped.chars().count(), 10);
        assert!(clipped.starts_with("sesión"), "{clipped}");
        assert!(clipped.ends_with('…'), "{clipped}");

        // A notice carrying a route keeps its tail: that is what identifies it.
        let route = "delegación retirada: C:/repos/harpe/repo-harpe-dd9b80db";
        let clipped = clip_tail(route, 20);
        assert_eq!(clipped.chars().count(), 20);
        assert!(clipped.starts_with('…'));
        assert!(clipped.ends_with("repo-harpe-dd9b80db"), "{clipped}");
        assert!(route.ends_with(clipped.trim_start_matches('…')));

        // A backslash route is treated the same way.
        let route = "layout guardado en C:\\repos\\harpe\\repo-harpe-dd9b80db";
        assert!(clip_tail(route, 20).ends_with("repo-harpe-dd9b80db"));
    }

    #[test]
    fn the_form_receives_the_task_store_and_a_bad_store_only_warns() {
        use harpe_tasks::{Risk, TaskRequest, Understanding};
        use std::time::{SystemTime, UNIX_EPOCH};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("harpe-mux-tasks-{}-{nanos}", std::process::id()));
        let store = TaskStore::new(root.join(".harpe/tasks"));
        let created = store
            .create(&TaskRequest {
                title: "Recorrer el parser".to_owned(),
                understanding: Understanding::Unclear,
                risk: Risk::Low,
                spec: "No se entiende el flujo actual.".to_owned(),
                resumable_from_diff: false,
                now: SystemTime::now(),
            })
            .unwrap();
        let tasks = task_choices(&root).unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(Some(&tasks[0].id), created.id.as_ref());
        assert_eq!(tasks[0].title, "Recorrer el parser");

        // A store that cannot be read opens `sin tarea` and leaves a notice.
        let bad = root.join("bad");
        std::fs::create_dir_all(bad.join(".harpe")).unwrap();
        std::fs::write(bad.join(".harpe/tasks"), "no es un directorio").unwrap();
        let mut notice = NoticeLog::default();
        assert!(tasks_or_notice(&bad, &mut notice).is_empty());
        let entry = notice.current.expect("notice");
        assert!(entry.text.starts_with("tareas: "), "{}", entry.text);

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn toast_rect_and_label_keep_the_notice_readable() {
        let area = Rect::new(0, 0, 80, 24);
        assert_eq!(toast_rect(area), Some(Rect::new(0, 1, 80, 1)));
        assert_eq!(toast_rect(Rect::new(0, 0, 80, 1)), None);

        assert_eq!(toast_label("sesión cerrada", 40), "sesión cerrada");
        let long = "x".repeat(80);
        let label = toast_label(&long, 20);
        assert_eq!(label.chars().count(), 18);
        assert!(label.ends_with('…'));

        // A notice with a route keeps its tail, like 0092.
        let route = "retirada: C:/repos/harpe/repo-harpe-dd9b80db";
        let label = toast_label(route, 20);
        assert!(label.starts_with('…'), "{label}");
        assert!(label.ends_with("dd9b80db"), "{label}");

        // The toast row is full width: every cell overwrites the panel glyph.
        let line = toast_line("sesión cerrada", 20);
        assert_eq!(line.chars().count(), 20);
        assert!(line.starts_with(' '), "{line}");
        assert!(line.ends_with(' '), "{line}");
        let line = toast_line(&"x".repeat(80), 20);
        assert_eq!(line.chars().count(), 20);
        assert!(line.ends_with(' '), "{line}");
        assert_eq!(toast_line("x", 1), " ");
    }

    #[test]
    fn retire_notice_uses_the_worktree_name() {
        let notice = retire_notice(Path::new("C:/repos/harpe/repo-harpe-dd9b80db"));
        assert_eq!(notice, "retirada: repo-harpe-dd9b80db");
        assert!(!notice.contains("C:/repos"));

        // A path without a name falls back to bounded text, without panic.
        let nameless = retire_notice(Path::new(""));
        assert_eq!(nameless, "retirada: worktree");
        assert!(nameless.chars().count() <= 80);
    }

    #[test]
    fn outcome_target_needs_the_worktree_and_repo_of_a_delegated_panel() {
        let infos = HashMap::from([("panel".to_owned(), session_info("panel", true))]);
        let (worktree, repo) = outcome_target("panel", &infos).unwrap();
        assert_eq!(worktree, Path::new("C:/repo-harpe-t1"));
        assert_eq!(repo, Path::new("C:/repo"));

        let infos = HashMap::from([("humano".to_owned(), session_info("humano", false))]);
        assert!(outcome_target("humano", &infos).is_none());

        let mut info = session_info("panel", true);
        info.worktree = None;
        let infos = HashMap::from([("panel".to_owned(), info)]);
        assert!(outcome_target("panel", &infos).is_none());
    }

    #[test]
    fn inventory_lines_keep_the_summary_the_row_and_the_copyable_route() {
        let inventory = harpe_delegate::Inventory {
            schema: "harpe-delegate-list/v1".to_owned(),
            delegaciones: 2,
            activas: 1,
            ausentes: 1,
            sin_ruta: 1,
            con_resultado: 1,
            sin_resultado: 1,
            paneles: 1,
            archivos: 3,
            bytes: 40,
            ocultas: 0,
            ilegibles: 0,
            warnings: vec!["1 aviso".to_owned()],
            rows: vec![
                harpe_delegate::ListRow {
                    worktree: "C:/repos/harpe/repo-harpe-tarea".to_owned(),
                    candidate: "ab".repeat(32),
                    reason: "explorar".to_owned(),
                    date: "2026-12-01".to_owned(),
                    estado: "con resultado",
                    paneles: 1,
                    files: 2,
                    bytes: 40,
                    verdict: Some("valió".to_owned()),
                    task: None,
                    existe: Some(true),
                },
                harpe_delegate::ListRow {
                    worktree: "sin ruta".to_owned(),
                    candidate: "no legible".to_owned(),
                    reason: "sin motivo".to_owned(),
                    date: "no legible".to_owned(),
                    estado: "sin ruta",
                    paneles: 0,
                    files: 0,
                    bytes: 0,
                    verdict: None,
                    task: None,
                    existe: None,
                },
            ],
            text: String::new(),
        };
        let view = inventory_view(&inventory);
        assert_eq!(
            view.rows[0].worktree.as_deref(),
            Some(Path::new("C:/repos/harpe/repo-harpe-tarea"))
        );
        assert_eq!(view.rows[1].worktree, None);
        assert_eq!(view.rows[0].candidate, "abababab");

        let lines = inventory_lines(&view, 120);
        assert!(lines[0].contains("2 delegaciones"), "{lines:?}");
        assert!(lines[0].contains("1 sin ruta"), "{lines:?}");
        let row = &lines[1];
        for needle in [
            "con resultado",
            "repo-harpe-tarea",
            "explorar",
            "abababab",
            "2/40 B",
            "1 paneles",
            "valió",
        ] {
            assert!(row.contains(needle), "missing {needle}: {row}");
        }
        assert!(!row.contains("C:/repos"), "{row}");
        assert!(
            lines.iter().any(|line| line.starts_with("aviso:")),
            "{lines:?}"
        );

        // The name comes early: a 70-column line cuts the tail, not the name.
        let modal = inventory_lines(&view, 70);
        assert!(modal[1].contains("repo-harpe-tarea"), "{:?}", modal[1]);
        assert!(modal[1].ends_with('…'), "{:?}", modal[1]);
        let narrow = inventory_lines(&view, 24);
        assert!(narrow[1].ends_with('…'), "{:?}", narrow[1]);

        // Two-digit counts fit in 68 columns: the long word yields to `deleg`.
        let wide = InventoryView {
            delegaciones: 99,
            abiertas: 99,
            ausentes: 99,
            sin_ruta: 99,
            ocultas: 99,
            ..view.clone()
        };
        let summary = &inventory_lines(&wide, 68)[0];
        assert!(summary.chars().count() <= 68, "{summary}");
        assert!(summary.contains("99 deleg"), "{summary}");
        assert!(summary.contains("99 ocultas"), "{summary}");
        assert!(summary.contains("99 sin ruta"), "{summary}");

        // No visible rows: a filter with a total says `Sin coincidencias`, a
        // genuinely empty report says `Sin delegaciones`.
        let filtered = InventoryView {
            rows: Vec::new(),
            ..view.clone()
        };
        assert!(
            inventory_lines(&filtered, 68)
                .iter()
                .any(|line| line == "Sin coincidencias"),
            "missing filtered empty text"
        );
        let empty = InventoryView {
            rows: Vec::new(),
            delegaciones: 0,
            ..filtered
        };
        assert!(
            inventory_lines(&empty, 68)
                .iter()
                .any(|line| line == "Sin delegaciones"),
            "missing empty text"
        );
    }

    #[test]
    fn live_worktree_matches_only_a_live_delegated_session() {
        let mut delegated = session_info("panel-1", true);
        delegated.worktree = Some(PathBuf::from("C:/Repo/Harpe/Wt"));
        let mut human = session_info("humano-1", false);
        human.worktree = Some(PathBuf::from("c:/repo/harpe/wt"));
        let infos = HashMap::from([
            ("panel-1".to_owned(), delegated),
            ("humano-1".to_owned(), human),
        ]);

        let found = live_worktree(Path::new("c:\\repo\\harpe\\wt\\"), &infos).unwrap();
        assert_eq!(found.id, "panel-1");
        assert!(live_worktree(Path::new("C:/otro"), &infos).is_none());

        let mut dead = session_info("panel-2", true);
        dead.alive = false;
        let infos = HashMap::from([("panel-2".to_owned(), dead)]);
        assert!(live_worktree(Path::new("C:/repo-harpe-t1"), &infos).is_none());
    }

    #[test]
    fn inventario_retire_plan_distinguishes_live_panels_and_ambiguity() {
        let path = Path::new("C:/repo-harpe-t1");
        let human = HashMap::from([("humano".to_owned(), session_info("humano", false))]);
        let no_tokens: Tokens = HashMap::new();
        assert_eq!(
            inventario_retire_plan(path, &human, &no_tokens),
            InventoryRetirePlan::SinPanel
        );

        let with_token: Tokens = HashMap::from([("panel-1".to_owned(), "t".to_owned())]);
        let infos = HashMap::from([("panel-1".to_owned(), session_info("panel-1", true))]);
        assert_eq!(
            inventario_retire_plan(path, &infos, &with_token),
            InventoryRetirePlan::Vivo {
                id: "panel-1".to_owned(),
                token: "t".to_owned()
            }
        );
        assert_eq!(
            inventario_retire_plan(path, &infos, &no_tokens),
            InventoryRetirePlan::SinToken {
                id: "panel-1".to_owned()
            }
        );

        let two = HashMap::from([
            ("panel-1".to_owned(), session_info("panel-1", true)),
            ("panel-2".to_owned(), session_info("panel-2", true)),
        ]);
        assert_eq!(
            inventario_retire_plan(path, &two, &with_token),
            InventoryRetirePlan::Ambiguo
        );

        let mut no_worktree = session_info("panel-3", true);
        no_worktree.worktree = None;
        let infos = HashMap::from([("panel-3".to_owned(), no_worktree)]);
        assert_eq!(
            inventario_retire_plan(path, &infos, &with_token),
            InventoryRetirePlan::SinPanel
        );
    }

    #[test]
    fn mirror_picker_notice_pushes_changes_without_replacing_the_toast() {
        let mut log = NoticeLog::default();
        log.push("copiado del mux");
        let mut last = None;
        let mut picker = Some(Picker::new(PickerMode::NewTab, Vec::new()));

        mirror_picker_notice(&picker, &mut log, &mut last);
        assert_eq!(log.len(), 1);

        picker
            .as_mut()
            .unwrap()
            .set_inventory_notice("no se retiró: en uso");
        mirror_picker_notice(&picker, &mut log, &mut last);
        let newest = log.entries().front().unwrap();
        assert_eq!(newest.origin, "picker");
        assert_eq!(newest.text, "no se retiró: en uso");
        assert_eq!(log.current.as_ref().unwrap().text, "copiado del mux");

        let len = log.len();
        mirror_picker_notice(&picker, &mut log, &mut last);
        assert_eq!(log.len(), len, "an unchanged footer is not repeated");

        picker
            .as_mut()
            .unwrap()
            .set_inventory_notice("retirada: uno");
        mirror_picker_notice(&picker, &mut log, &mut last);
        assert_eq!(log.len(), len + 1);

        mirror_picker_notice(&None, &mut log, &mut last);
        assert!(last.is_none());
        assert_eq!(log.len(), len + 1);
    }
}

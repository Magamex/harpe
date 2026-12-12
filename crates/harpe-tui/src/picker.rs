//! Pure state for the session picker used when adding tabs or panes.
//!
//! The picker never talks to the daemon: the interactive loop feeds it a
//! snapshot of `session.list`. Keeping selection, hit-testing and the filter
//! here lets the mouse, keyboard and overlay rendering share the same decisions.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use harpe_client::help::agents_row_clipboard;
use harpe_client::search::MAX_QUERY_CHARS;
use harpe_delegate::{Verdict, MAX_NOTE_CHARS};
use ratatui::layout::Rect;

use crate::agents::{
    filter_indices, format_bytes, format_resources, normalized_cpu, state_icon, AgentRow,
};
use crate::annotations::{marker_with as annotation_marker, AnnotationSeverity};
use crate::command::MAX_COMMAND_CHARS;
use crate::memory::MemoryPreview;
use crate::review::marker as review_marker;
use crate::trace::marker as trace_marker;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerMode {
    NewTab,
    AddToTab,
    /// Sessions saved in the sidecar, reopened in a new tab.
    Reopen,
}

impl PickerMode {
    pub fn title(self) -> &'static str {
        match self {
            Self::NewTab => " Nuevo tab ",
            Self::AddToTab => " Agregar al tab ",
            Self::Reopen => " Reabrir sesión ",
        }
    }

    /// Title while the new-session form is open. It names the destination so
    /// Enter is never ambiguous: a new tab or the current one.
    pub fn new_session_title(self) -> &'static str {
        match self {
            Self::NewTab => " Nueva sesión · tab nuevo ",
            Self::AddToTab => " Nueva sesión · agregar ",
            Self::Reopen => " Nueva sesión · tab nuevo ",
        }
    }
}

/// Order of the picker rows. `Daemon` keeps the snapshot order (with the
/// notice-first partition the mux applies); memory and CPU sort descending and
/// keep daemon order for ties. Explicit sorting replaces notice-first: the
/// operator asked for consumption, so the title/footer names the choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PickerSort {
    #[default]
    Daemon,
    Memory,
    Cpu,
}

impl PickerSort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Daemon => "daemon",
            Self::Memory => "memoria",
            Self::Cpu => "cpu",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Daemon => Self::Memory,
            Self::Memory => Self::Cpu,
            Self::Cpu => Self::Daemon,
        }
    }
}

/// Sort the visible indices without moving the entries themselves. `sort_by`
/// is stable, so equal samples keep the daemon order.
fn sort_visible(visible: &mut [usize], entries: &[PickerEntry], sort: PickerSort) {
    match sort {
        PickerSort::Daemon => {}
        PickerSort::Memory => visible.sort_by(|left, right| {
            entries[*right]
                .row
                .usage
                .memory_bytes
                .cmp(&entries[*left].row.usage.memory_bytes)
        }),
        PickerSort::Cpu => visible.sort_by(|left, right| {
            normalized_cpu(&entries[*right].row.usage)
                .total_cmp(&normalized_cpu(&entries[*left].row.usage))
        }),
    }
}

/// What the picker wants the caller to do after a keystroke.
#[derive(Debug, PartialEq, Eq)]
pub enum PickerInput {
    None,
    Confirm(Vec<String>),
    /// Command and optional cwd typed in the new-session form. The caller
    /// parses the command, asks the daemon to create the session and decides
    /// whether to close the picker; the picker never talks to the daemon.
    Create(NewSessionRequest),
    /// Already-bounded text for the system clipboard (id or command). The
    /// picker keeps the clipboard handoff in the caller, like the sidebar.
    Copy(String),
    /// The operator confirmed closing these sessions. The mux checks
    /// delegation, the last pane and the daemon; the picker never closes
    /// anything itself.
    Close(Vec<String>),
    /// The operator asked to retire the focused delegated panel. The mux
    /// checks that this mux launched its worktree and opens the `y/N` prompt;
    /// the picker never removes anything itself.
    Retire(PendingRetire),
    /// The operator confirmed retiring this delegated panel. The mux closes
    /// the session and then removes the worktree.
    RetireConfirmed(String),
    /// The operator asked to value the focused delegated panel. The mux
    /// checks the worktree and repo before opening the two-step modal.
    Outcome(String),
    /// The operator asked for the delegation inventory. The mux reads
    /// `delegate list` and hands the picker a compact view.
    Inventory,
    /// A row of the inventory without a live panel asked to be retired. The
    /// mux checks again that no session uses its worktree.
    InventoryRetire(InventoryRow),
    /// The operator confirmed retiring that inventory row. `session` is the
    /// live delegated panel to close first, or `None` for a panel-less row.
    InventoryRetireConfirmed {
        worktree: PathBuf,
        session: Option<String>,
    },
    /// The operator finished the verdict modal with a bounded note.
    RecordOutcome {
        id: String,
        verdict: Verdict,
        note: String,
    },
    /// Reload `session.list` and rebuild rows, preserving the query and the
    /// selected id. The mux owns the request and the evidence rebuild.
    Refresh,
    /// The operator asked for the delegate form. The mux freezes the project
    /// paths and calls `begin_delegate_form`; the picker never touches git.
    /// The id lets the mux reject a delegated parent before opening the form.
    BeginDelegate {
        id: String,
        command: String,
    },
    /// The operator finished the delegate form. The mux builds a read-only
    /// plan and asks for `y/N`; nothing has been written yet.
    PlanDelegate(DelegateFormRequest),
    /// The operator approved the plan. The mux applies the worktree and asks
    /// the daemon for a delegated panel; the picker only carries the values.
    Delegate(PendingDelegate),
    Cancel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PickerEntry {
    pub id: String,
    pub label: String,
    pub state: String,
    /// Delegated panels keep their trust marker in the picker; it is a
    /// permission fact, not agent state, so `--plain` keeps it visible.
    pub delegated: bool,
    /// In the reopen list: why this entry cannot be chosen. It stays visible
    /// and is never confirmed.
    pub disabled: Option<String>,
    /// Already-derived row used by the shared composite filter. Notes, paths
    /// and hashes are never copied here: only the screened fields a row holds.
    pub row: AgentRow,
}

impl PickerEntry {
    pub fn new(id: impl Into<String>, label: impl Into<String>, state: impl Into<String>) -> Self {
        let row = AgentRow::for_picker(id.into(), label.into(), state.into());
        Self {
            id: row.id.clone(),
            label: row.label.clone(),
            state: row.state.clone(),
            delegated: false,
            disabled: None,
            row,
        }
    }

    /// A saved session that cannot be reopened (for example, its cwd is gone).
    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.disabled = Some(reason.into());
        self
    }

    /// One picker row: short id, state icon and the same screened evidence the
    /// filter queries, then the command. Markers come before the command so a
    /// narrow overlay clips the text, never the reason a row matched. `--plain`
    /// hides state and evidence, like the pane title; quiet or disabled
    /// statuses simply contribute no marker. Notes, paths, tokens and hashes
    /// are never part of this line.
    pub fn body_line(&self, plain: bool, severity: AnnotationSeverity) -> String {
        let (head, resources, tail) = self.body_parts(plain, severity);
        match resources {
            Some(resources) => format!("{head} · {resources}{tail}"),
            None => format!("{head}{tail}"),
        }
    }

    /// Same row split into the part before the resource sample, the sample
    /// itself and the tail. The renderer colours only the sample; the plain
    /// line keeps the exact same characters.
    pub fn body_parts(
        &self,
        plain: bool,
        severity: AnnotationSeverity,
    ) -> (String, Option<String>, String) {
        let short: String = self.id.chars().take(8).collect();
        let mut parts = Vec::new();
        if !plain {
            parts.push(state_icon(&self.state).to_owned());
            let review = review_marker(&self.row.review);
            if !review.is_empty() {
                parts.push(review);
            }
            let annotations = annotation_marker(&self.row.annotations, severity);
            if !annotations.is_empty() {
                parts.push(annotations.trim_start().to_owned());
            }
            let trace = trace_marker(&self.row.trace);
            if !trace.is_empty() {
                parts.push(trace.trim_start().to_owned());
            }
            parts.push(format!("p:{}", self.row.step.label()));
        }
        let head = if parts.is_empty() {
            short
        } else {
            format!("{short} {}", parts.join(" "))
        };
        let resources = if self.row.usage.memory_bytes > 0
            || self.row.usage.children > 0
            || self.row.usage.cpu_percent > 0.0
        {
            Some(format_resources(&self.row.usage))
        } else {
            None
        };
        let mut tail = String::new();
        if self.delegated {
            tail.push_str(" [delegado]");
        }
        if let Some(reason) = &self.disabled {
            tail.push_str(&format!(" [deshabilitada: {reason}]"));
        }
        tail.push_str(" · ");
        tail.push_str(&self.label);
        (head, resources, tail)
    }
}

/// Longest motive accepted by the delegate form.
pub const MAX_DELEGATE_REASON_CHARS: usize = 20;
/// Longest task id accepted by the delegate form.
pub const MAX_DELEGATE_TASK_CHARS: usize = 80;

/// Tail of a field that fits in `width` characters. A long value is shown from
/// its end so the cursor and the most recent path/arguments stay visible.
fn tail_preview(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= width {
        return text.to_owned();
    }
    let keep = width.saturating_sub(1);
    let start = chars.len() - keep;
    let mut out = String::from("…");
    out.extend(chars.into_iter().skip(start));
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DelegateField {
    Command,
    Reason,
    Task,
    Paths,
}

/// One candidate path in the delegate form. Selected by default; the operator
/// can deselect it before planning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathChoice {
    pub path: String,
    pub selected: bool,
}

/// One task option in the delegate form. Row 0 of the list is always the
/// synthetic `sin tarea`; real choices come from the mux's `TaskStore`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskChoice {
    pub id: String,
    pub title: String,
}

/// Bounded inputs for a delegation. The mux turns this into a plan; the form
/// itself never touches the filesystem, git or the daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DelegateForm {
    pub command: String,
    pub command2: String,
    pub command3: String,
    pub command_slot: usize,
    pub reason: String,
    /// Snapshot of the task documents, in `TaskStore::list` order. The cursor
    /// starts at 0, which means `sin tarea`.
    pub tasks: Vec<TaskChoice>,
    pub task_cursor: usize,
    /// Snapshot of the project paths, in `project_paths` order.
    pub paths: Vec<PathChoice>,
    pub path_cursor: usize,
    pub field: DelegateField,
}

impl DelegateForm {
    pub fn new(command: impl Into<String>, paths: Vec<String>, tasks: Vec<TaskChoice>) -> Self {
        Self {
            command: command.into(),
            command2: String::new(),
            command3: String::new(),
            command_slot: 0,
            reason: "explorar".to_owned(),
            tasks,
            task_cursor: 0,
            paths: paths
                .into_iter()
                .map(|path| PathChoice {
                    path,
                    selected: true,
                })
                .collect(),
            path_cursor: 0,
            field: DelegateField::Command,
        }
    }

    fn active_mut(&mut self) -> Option<(&mut String, usize)> {
        match self.field {
            DelegateField::Command => match self.command_slot {
                0 => Some((&mut self.command, MAX_COMMAND_CHARS)),
                1 => Some((&mut self.command2, MAX_COMMAND_CHARS)),
                _ => Some((&mut self.command3, MAX_COMMAND_CHARS)),
            },
            DelegateField::Reason => Some((&mut self.reason, MAX_DELEGATE_REASON_CHARS)),
            DelegateField::Task | DelegateField::Paths => None,
        }
    }

    pub fn push(&mut self, ch: char) -> bool {
        let Some((target, limit)) = self.active_mut() else {
            return false;
        };
        if target.chars().count() >= limit || ch.is_control() {
            return false;
        }
        target.push(ch);
        true
    }

    pub fn pop(&mut self) -> bool {
        let Some((target, _)) = self.active_mut() else {
            return false;
        };
        target.pop().is_some()
    }

    pub fn next_field(&mut self) {
        match self.field {
            DelegateField::Command if self.command_slot < 2 => {
                self.command_slot += 1;
            }
            DelegateField::Command => {
                self.command_slot = 0;
                self.field = DelegateField::Reason;
            }
            DelegateField::Reason => self.field = DelegateField::Task,
            DelegateField::Task => self.field = DelegateField::Paths,
            DelegateField::Paths => self.field = DelegateField::Command,
        }
    }

    pub fn previous_field(&mut self) {
        match self.field {
            DelegateField::Command if self.command_slot > 0 => {
                self.command_slot -= 1;
            }
            DelegateField::Command => self.field = DelegateField::Paths,
            DelegateField::Reason => {
                self.field = DelegateField::Command;
                self.command_slot = 2;
            }
            DelegateField::Task => self.field = DelegateField::Reason,
            DelegateField::Paths => self.field = DelegateField::Task,
        }
    }

    /// The command shown on slot `index` (0-based).
    pub fn command_at(&self, index: usize) -> &str {
        match index {
            0 => &self.command,
            1 => &self.command2,
            _ => &self.command3,
        }
    }

    /// Preview for one command slot, with the same tail clipping as typing.
    pub fn command_preview(&self, slot: usize, width: usize) -> String {
        tail_preview(self.command_at(slot), width)
    }

    /// Non-empty commands, trimmed and in slot order. `slots` rejects an
    /// empty first slot; the mux already reports that case with its own text,
    /// so here it only means there is nothing to fan out.
    pub fn commands(&self) -> Vec<String> {
        crate::fanout::slots(&[&self.command, &self.command2, &self.command3]).unwrap_or_default()
    }

    pub fn preview(&self, field: DelegateField, width: usize) -> String {
        let text = match field {
            DelegateField::Command => self.command_at(self.command_slot),
            DelegateField::Reason => &self.reason,
            DelegateField::Task | DelegateField::Paths => return String::new(),
        };
        tail_preview(text, width)
    }

    /// `sin tarea` plus every task document.
    pub fn task_count(&self) -> usize {
        self.tasks.len().saturating_add(1)
    }

    /// The id that travels with the request; empty means `sin tarea`.
    pub fn selected_task_id(&self) -> &str {
        if self.task_cursor == 0 {
            ""
        } else {
            self.tasks
                .get(self.task_cursor - 1)
                .map(|task| task.id.as_str())
                .unwrap_or("")
        }
    }

    /// One-line task summary for the form when the list is not focused.
    pub fn task_summary(&self, width: usize) -> String {
        if self.task_cursor == 0 {
            return "tarea: sin tarea".to_owned();
        }
        let Some(task) = self.tasks.get(self.task_cursor - 1) else {
            return "tarea: sin tarea".to_owned();
        };
        flat_bounded(&format!("tarea: {} · {}", task.id, task.title), width)
    }

    pub fn move_task(&mut self, delta: isize) {
        let last = self.task_count().saturating_sub(1);
        self.task_cursor = (self.task_cursor as isize + delta).clamp(0, last as isize) as usize;
    }

    /// First visible task row for a window of `rows`, keeping the cursor in.
    pub fn task_window(&self, rows: usize) -> usize {
        if rows == 0 || self.tasks.is_empty() {
            return 0;
        }
        let rows = rows.min(self.task_count());
        let cursor = self.task_cursor.min(self.task_count() - 1);
        if cursor < rows {
            0
        } else {
            cursor + 1 - rows
        }
    }

    /// One task row: `> ` plus id and the bounded title. Row 0 is `sin tarea`.
    pub fn task_row(&self, index: usize, width: usize) -> String {
        if index == 0 {
            return "> sin tarea".to_owned();
        }
        let Some(task) = self.tasks.get(index - 1) else {
            return String::new();
        };
        let prefix = format!("> {} ", task.id);
        let available = width.saturating_sub(prefix.chars().count()).max(1);
        format!("{prefix}{}", flat_bounded(&task.title, available))
    }

    pub fn selected_paths(&self) -> usize {
        self.paths.iter().filter(|choice| choice.selected).count()
    }

    /// Move the path cursor without leaving the list.
    pub fn move_path(&mut self, delta: isize) {
        if self.paths.is_empty() {
            return;
        }
        let last = self.paths.len() - 1;
        self.path_cursor = (self.path_cursor as isize + delta).clamp(0, last as isize) as usize;
    }

    pub fn toggle_path(&mut self) {
        if let Some(choice) = self.paths.get_mut(self.path_cursor) {
            choice.selected = !choice.selected;
        }
    }

    /// `a`: select every path, or clear the selection when all are already on.
    pub fn toggle_all_paths(&mut self) {
        let all = !self.paths.is_empty() && self.paths.iter().all(|choice| choice.selected);
        for choice in &mut self.paths {
            choice.selected = !all;
        }
    }

    /// First visible path row for a window of `rows`, keeping the cursor in.
    pub fn path_window(&self, rows: usize) -> usize {
        if rows == 0 || self.paths.is_empty() {
            return 0;
        }
        let rows = rows.min(self.paths.len());
        let cursor = self.path_cursor.min(self.paths.len() - 1);
        if cursor < rows {
            0
        } else {
            cursor + 1 - rows
        }
    }

    /// One path row: `[x]`/`[ ]` plus the bounded relative route.
    pub fn path_row(&self, index: usize, width: usize) -> String {
        let Some(choice) = self.paths.get(index) else {
            return String::new();
        };
        let marker = if choice.selected { "x" } else { " " };
        let available = width.saturating_sub(4).max(1);
        format!("[{marker}] {}", flat_bounded(&choice.path, available))
    }

    pub fn request(&self) -> DelegateFormRequest {
        DelegateFormRequest {
            command: self.command.clone(),
            commands: self.commands(),
            reason: self.reason.clone(),
            task: self.selected_task_id().to_owned(),
            paths: self
                .paths
                .iter()
                .filter(|choice| choice.selected)
                .map(|choice| choice.path.clone())
                .collect(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DelegateFormRequest {
    /// Slot 1, kept for callers that only read the first command.
    pub command: String,
    /// Every non-empty slot, in order (1 to 3 commands).
    pub commands: Vec<String>,
    pub reason: String,
    pub task: String,
    pub paths: Vec<String>,
}

/// A completed, read-only plan waiting for `y/N`. It carries the already
/// injected command and the bounded handoff; the picker shows a summary but
/// never the handoff body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingDelegate {
    pub parent: String,
    /// Command with the handoff already injected; what the panel will run.
    pub command: Vec<String>,
    /// The line the operator typed, before the handoff was injected. This is
    /// the only command the retire confirmation may show.
    pub original_command: String,
    pub reason: String,
    pub task: Option<String>,
    pub paths: Vec<String>,
    pub worktree: PathBuf,
    pub candidate: String,
    pub files: usize,
    pub bytes: u64,
    /// Sibling index in the plan (0-based); the apply audits `next_panels`.
    pub panel_index: usize,
    pub warnings: Vec<String>,
    pub prompt: String,
    /// Present when this is a fan-out: the shared totals and every command.
    pub fan: Option<FanInfo>,
}

/// Shared data for the fan confirmation; each sibling keeps its own worktree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FanInfo {
    pub total: usize,
    pub hash: String,
    pub files: usize,
    pub bytes: u64,
    pub commands: Vec<String>,
}

pub(crate) fn flat_bounded(text: &str, max: usize) -> String {
    let mut out: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if out.chars().count() > max {
        out = out.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
    }
    out
}

/// Wrap a route into at most `max_lines` lines of `width` characters. Control
/// characters are flattened and a break prefers the last `\` or `/` before the
/// limit, so a component is not split when it can be avoided. A component
/// longer than the width is split by character. When the text does not fit,
/// the last line ends with `…`; the marker is never duplicated.
pub fn wrap_route(route: &str, width: usize, max_lines: usize) -> Vec<String> {
    if width == 0 || max_lines == 0 {
        return Vec::new();
    }
    let flat: Vec<char> = route
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let mut lines: Vec<String> = Vec::new();
    let mut start = 0;
    while start < flat.len() && lines.len() < max_lines {
        if flat.len() - start <= width {
            lines.push(flat[start..].iter().collect());
            start = flat.len();
            break;
        }
        let limit = start + width;
        let mut cut = None;
        let mut index = limit;
        while index > start {
            index -= 1;
            if matches!(flat[index], '\\' | '/') {
                cut = Some(index + 1);
                break;
            }
        }
        let end = cut.unwrap_or(limit);
        lines.push(flat[start..end].iter().collect());
        start = end;
    }
    if start < flat.len() {
        if let Some(last) = lines.last_mut() {
            if last.chars().count() >= width {
                *last = last.chars().take(width.saturating_sub(1)).collect();
            }
            last.push('…');
        }
    }
    lines
}

impl PendingDelegate {
    /// Lines for the confirmation modal. Notes, prompt body, tokens and the
    /// full command are not copied beyond the bounded command summary.
    pub fn summary(&self) -> Vec<String> {
        let mut lines = Vec::new();
        let task = self
            .task
            .as_deref()
            .map(|task| format!(" · tarea: {}", flat_bounded(task, 24)))
            .unwrap_or_default();
        lines.push(format!("motivo: {}{task}", flat_bounded(&self.reason, 24)));
        lines.push(format!(
            "worktree: {}",
            flat_bounded(&self.worktree.display().to_string(), 56)
        ));
        lines.push(format!(
            "candidato: {} · {} archivos · {}",
            self.candidate.chars().take(8).collect::<String>(),
            self.files,
            format_bytes(self.bytes)
        ));
        let program = self
            .command
            .first()
            .map(|program| flat_bounded(program, 48))
            .unwrap_or_default();
        if let Some(fan) = &self.fan {
            lines.push(format!(
                "fan: {} worktrees · hash {} · {} archivos · {}",
                fan.total,
                fan.hash.chars().take(8).collect::<String>(),
                fan.files,
                format_bytes(fan.bytes)
            ));
            for (index, command) in fan.commands.iter().take(3).enumerate() {
                lines.push(format!(
                    "comando {}: {} · handoff oculto",
                    index + 1,
                    flat_bounded(command, 36)
                ));
            }
        } else {
            lines.push(format!("comando: {program} · handoff oculto"));
        }
        if let Some(warning) = self.warnings.first() {
            lines.push(format!("aviso: {}", flat_bounded(warning, 56)));
        }
        lines
    }

    /// Wrapped handoff lines for the on-demand view. The text is already
    /// bounded by `delegate::plan`; this only replaces control characters and
    /// wraps at `width` so the modal can scroll it.
    pub fn handoff_lines(&self, width: usize) -> Vec<String> {
        let width = width.max(1);
        let mut lines = Vec::new();
        for raw in self.prompt.lines() {
            let mut rest: Vec<char> = raw
                .chars()
                .map(|ch| if ch.is_control() { ' ' } else { ch })
                .collect();
            if rest.is_empty() {
                lines.push(String::new());
                continue;
            }
            while !rest.is_empty() {
                let take = rest.len().min(width);
                let chunk: String = rest.drain(..take).collect();
                lines.push(chunk);
            }
        }
        if lines.is_empty() {
            lines.push(String::new());
        }
        lines
    }
}

/// One session waiting for a close confirmation inside the picker. It stores
/// the label only for the prompt; nothing is closed until `y`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingClose {
    pub ids: Vec<String>,
    /// Command for one session, short-id summary for a selection.
    pub detail: String,
}

/// One delegated panel waiting for the retire confirmation inside the picker.
/// The worktree path is not stored here: only the mux knows which one it
/// launched, and it never guesses a route from the audit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingRetire {
    pub id: String,
    /// Command of the delegated panel, shown for recognition.
    pub command: String,
}

/// Two-step human verdict for one delegated panel. `verdict: None` is the
/// first step; the note is edited in the second step and nothing is written
/// until the operator presses Enter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingOutcome {
    pub id: String,
    pub verdict: Option<Verdict>,
    pub note: String,
    pub error: Option<String>,
}

impl PendingOutcome {
    /// `nota (N/200): ...` with the tail visible while typing.
    pub fn note_line(&self, width: usize) -> String {
        let prompt = format!("nota ({}/{}): ", self.note.chars().count(), MAX_NOTE_CHARS);
        let available = width.saturating_sub(prompt.chars().count()).max(1);
        format!("{prompt}{}", tail_preview(&self.note, available))
    }
}

/// One row of the delegation inventory. The full worktree is kept only so `y`
/// can copy the same route `list` shows; it is never drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InventoryRow {
    pub estado: String,
    pub reason: String,
    /// Eight hex characters, or `no legible`.
    pub candidate: String,
    pub files: u64,
    pub bytes: u64,
    pub panels: usize,
    pub verdict: Option<String>,
    /// Full worktree for `y`, or `None` when the row has `sin ruta`.
    pub worktree: Option<PathBuf>,
}

/// Compact, read-only snapshot of `harpe delegate list` for the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InventoryView {
    pub rows: Vec<InventoryRow>,
    pub delegaciones: usize,
    pub abiertas: usize,
    pub ausentes: usize,
    pub sin_ruta: usize,
    pub ocultas: usize,
    pub warnings: Vec<String>,
}

/// Inventory row waiting for the `y/N` confirmation of a local retire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingInventoryRetire {
    pub worktree: PathBuf,
    pub name: String,
    pub estado: String,
    /// Live delegated session to close first, if one is on this worktree.
    pub session: Option<String>,
}

impl PendingInventoryRetire {
    /// First line of the confirmation: names the panel when it exists.
    pub fn question(&self) -> String {
        match &self.session {
            Some(id) => {
                let short: String = id.chars().take(8).collect();
                format!(
                    "¿retirar {}? · cierra el panel {short} y borra el worktree",
                    self.name
                )
            }
            None => format!("¿retirar {}? · no tiene panel", self.name),
        }
    }
}

/// A short literal query; the inventory has no grammar.
const MAX_INVENTORY_QUERY: usize = 40;

/// Stable identity of a row across a reload: the worktree route when there is
/// one, otherwise the declared hash/state/reason of a `sin ruta` row.
fn inventory_row_key(row: &InventoryRow) -> String {
    match &row.worktree {
        Some(path) => format!("p:{}", path.to_string_lossy().to_lowercase()),
        None => format!(
            "h:{}:{}:{}",
            row.candidate.to_lowercase(),
            row.estado.to_lowercase(),
            row.reason.to_lowercase()
        ),
    }
}

/// Case-insensitive literal match over the declared row fields and the route.
fn inventory_matches(row: &InventoryRow, lower_query: &str) -> bool {
    let route = row
        .worktree
        .as_ref()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = row
        .worktree
        .as_ref()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("");
    format!(
        "{} {} {} {} {} {}",
        row.estado,
        row.reason,
        row.candidate,
        row.verdict.as_deref().unwrap_or(""),
        route,
        name
    )
    .to_lowercase()
    .contains(lower_query)
}

/// Longest working directory accepted by the form.
pub const MAX_CWD_CHARS: usize = 260;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewSessionField {
    Command,
    Cwd,
}

/// What the form hands to the mux. An empty `cwd` means the mux's directory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewSessionRequest {
    pub command: String,
    pub cwd: String,
}

/// Bounded command line and optional working directory for a new session. The
/// parser and the daemon call stay in the mux; this type only collects text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSessionForm {
    pub command: String,
    pub cwd: String,
    pub field: NewSessionField,
    /// Read-only memory digest summary. The mux fills it when the form opens;
    /// `None` means it has not been computed yet.
    pub memory: Option<MemoryPreview>,
}

impl Default for NewSessionForm {
    fn default() -> Self {
        Self {
            command: String::new(),
            cwd: String::new(),
            field: NewSessionField::Command,
            memory: None,
        }
    }
}

impl NewSessionForm {
    fn active_mut(&mut self) -> (&mut String, usize) {
        match self.field {
            NewSessionField::Command => (&mut self.command, MAX_COMMAND_CHARS),
            NewSessionField::Cwd => (&mut self.cwd, MAX_CWD_CHARS),
        }
    }

    pub fn push(&mut self, ch: char) -> bool {
        let (target, limit) = self.active_mut();
        if target.chars().count() >= limit || ch.is_control() {
            return false;
        }
        target.push(ch);
        true
    }

    pub fn pop(&mut self) -> bool {
        let (target, _) = self.active_mut();
        target.pop().is_some()
    }

    pub fn toggle_field(&mut self) {
        self.field = match self.field {
            NewSessionField::Command => NewSessionField::Cwd,
            NewSessionField::Cwd => NewSessionField::Command,
        };
    }

    pub fn request(&self) -> NewSessionRequest {
        NewSessionRequest {
            command: self.command.clone(),
            cwd: self.cwd.clone(),
        }
    }

    /// Tail of a field that fits in `width` characters. A long value is shown
    /// from its end so the cursor and the most recent path/arguments stay
    /// visible.
    pub fn preview(&self, field: NewSessionField, width: usize) -> String {
        let text = match field {
            NewSessionField::Command => &self.command,
            NewSessionField::Cwd => &self.cwd,
        };
        tail_preview(text, width)
    }
}

/// Stable partition for the session picker: rows that need a decision come
/// first and everything else keeps the daemon order. The mux skips it in
/// `--plain`, where the state that explains the order is hidden.
pub fn notice_first(entries: &mut [PickerEntry]) {
    entries.sort_by_key(|entry| !entry.row.blocked());
}

/// The picker's bounded filter bar. It uses the same query grammar as the agent
/// sidebar: space-separated clauses joined with AND, free text kept together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickerFilter {
    pub open: bool,
    pub query: String,
    pub sort: PickerSort,
    visible: Vec<usize>,
}

impl PickerFilter {
    pub fn restart(&mut self) {
        self.query.clear();
        self.visible.clear();
        self.open = true;
    }

    pub fn cancel(&mut self) {
        self.open = false;
        self.query.clear();
        self.visible.clear();
    }

    pub fn push(&mut self, ch: char) -> bool {
        if !self.open || self.query.chars().count() >= MAX_QUERY_CHARS {
            return false;
        }
        self.query.push(ch);
        true
    }

    pub fn pop(&mut self) -> bool {
        if !self.open || self.query.is_empty() {
            return false;
        }
        self.query.pop();
        true
    }

    pub fn recompute(&mut self, entries: &[PickerEntry]) {
        self.visible = filter_indices(entries.iter().map(|entry| &entry.row), &self.query);
        sort_visible(&mut self.visible, entries, self.sort);
    }

    pub fn cycle_sort(&mut self) {
        self.sort = self.sort.next();
    }

    pub fn visible(&self) -> &[usize] {
        &self.visible
    }
}

#[derive(Debug)]
pub struct Picker {
    pub mode: PickerMode,
    pub entries: Vec<PickerEntry>,
    pub cursor: usize,
    pub selected: Vec<String>,
    pub filter: PickerFilter,
    /// New-session form. While present, keys edit the command instead of the
    /// list; the caller decides what to do with `PickerInput::Create`.
    pub new_session: Option<NewSessionForm>,
    /// Delegation form and its read-only plan confirmation.
    pub delegate_form: Option<DelegateForm>,
    pub pending_delegate: Option<PendingDelegate>,
    /// On-demand handoff view inside the delegate confirmation.
    pub handoff_view: bool,
    pub handoff_scroll: usize,
    /// Close confirmation. While present, only y/n/Esc are meaningful.
    pub pending_close: Option<PendingClose>,
    /// Retire confirmation for one delegated panel. While present, only
    /// y/n/Esc are meaningful.
    pub pending_retire: Option<PendingRetire>,
    /// Two-step verdict modal for one delegated panel.
    pub pending_outcome: Option<PendingOutcome>,
    /// Delegation inventory overlay. While present, `j/k` move, `r` reloads,
    /// `y` copies the focused route and `L`/Esc return to the session list.
    pub inventory: Option<InventoryView>,
    pub inventory_cursor: usize,
    pub inventory_notice: Option<String>,
    /// Literal filter over the inventory rows (case-insensitive).
    pub inventory_query: String,
    /// True while the one-line filter bar is being edited.
    pub inventory_filter_active: bool,
    /// Full notice while the `i` detail view is open.
    pub inventory_detail: Option<String>,
    /// Inventory row waiting for the `y/N` retire confirmation.
    pub pending_inventory_retire: Option<PendingInventoryRetire>,
    dismissed: bool,
}

impl Picker {
    pub fn new(mode: PickerMode, entries: Vec<PickerEntry>) -> Self {
        let mut filter = PickerFilter::default();
        filter.recompute(&entries);
        Self {
            mode,
            entries,
            cursor: 0,
            selected: Vec::new(),
            filter,
            new_session: None,
            delegate_form: None,
            pending_delegate: None,
            handoff_view: false,
            handoff_scroll: 0,
            pending_close: None,
            pending_retire: None,
            pending_outcome: None,
            inventory: None,
            inventory_cursor: 0,
            inventory_notice: None,
            inventory_query: String::new(),
            inventory_filter_active: false,
            inventory_detail: None,
            pending_inventory_retire: None,
            dismissed: false,
        }
    }

    /// Open the delegate form on the focused row's command. It only collects
    /// text; no plan is computed and nothing is written.
    pub fn begin_delegate_form(
        &mut self,
        command: String,
        paths: Vec<String>,
        tasks: Vec<TaskChoice>,
    ) {
        self.delegate_form = Some(DelegateForm::new(command, paths, tasks));
        self.handoff_view = false;
        self.handoff_scroll = 0;
    }

    /// Attach the read-only plan after the mux computed it. The form stays
    /// behind the confirmation so `n`/Esc can return to the edited values.
    pub fn begin_delegate_confirm(&mut self, pending: PendingDelegate) {
        self.pending_delegate = Some(pending);
        self.handoff_view = false;
        self.handoff_scroll = 0;
    }

    /// Open the retire confirmation after the mux found the worktree it
    /// launched for this session. Without a known worktree the mux warns and
    /// never opens this prompt.
    pub fn begin_retire_confirm(&mut self, pending: PendingRetire) {
        self.pending_retire = Some(pending);
    }

    /// Open the two-step verdict modal after the mux found the worktree and
    /// the repo that owns it. Nothing is written until Enter.
    pub fn begin_outcome(&mut self, id: String) {
        self.pending_outcome = Some(PendingOutcome {
            id,
            verdict: None,
            note: String::new(),
            error: None,
        });
    }

    /// Keep the modal open and show the bounded error from `record`, without
    /// echoing the note.
    pub fn set_outcome_error(&mut self, message: impl Into<String>) {
        if let Some(pending) = self.pending_outcome.as_mut() {
            pending.error = Some(flat_bounded(&message.into(), 160));
        }
    }

    /// Show a fresh inventory snapshot. Reopening from scratch clears the
    /// filter; reloading with `r` keeps it.
    /// Show a fresh inventory snapshot. Reopening from scratch clears the
    /// filter; reloading with `r` keeps it and the focused row when that row is
    /// still visible.
    pub fn show_inventory(&mut self, view: InventoryView) {
        let reload = self.inventory.is_some();
        let previous = if reload {
            self.focused_inventory_row()
                .map(|row| (inventory_row_key(&row), self.inventory_cursor))
        } else {
            None
        };
        if !reload {
            self.inventory_query.clear();
            self.inventory_filter_active = false;
        }
        self.inventory = Some(view);
        self.inventory_notice = None;
        self.inventory_detail = None;
        let visible = self.inventory_visible_rows();
        self.inventory_cursor = match previous {
            Some((key, old_cursor)) => visible
                .iter()
                .position(|row| inventory_row_key(row) == key)
                .unwrap_or_else(|| old_cursor.min(visible.len().saturating_sub(1))),
            None => 0,
        };
    }

    pub fn set_inventory_notice(&mut self, text: impl Into<String>) {
        self.inventory_notice = Some(flat_bounded(&text.into(), 160));
    }

    /// Rows matching the literal query, in report order.
    pub fn inventory_visible_rows(&self) -> Vec<InventoryRow> {
        let Some(view) = &self.inventory else {
            return Vec::new();
        };
        if self.inventory_query.is_empty() {
            return view.rows.clone();
        }
        let query = self.inventory_query.to_lowercase();
        view.rows
            .iter()
            .filter(|row| inventory_matches(row, &query))
            .cloned()
            .collect()
    }

    pub fn inventory_visible_count(&self) -> usize {
        self.inventory_visible_rows().len()
    }

    fn reset_inventory_filter(&mut self) {
        self.inventory_query.clear();
        self.inventory_filter_active = false;
        self.inventory_cursor = 0;
    }

    /// Footer of the inventory: the filter bar, the last copy/retire result,
    /// or the key hint. A notice that does not fit leaves room for `i detalle`.
    pub fn inventory_footer(&self, width: usize) -> String {
        let width = width.max(1);
        if self.inventory_filter_active {
            return flat_bounded(
                &format!(
                    "filtro: {} · Enter aplica · Esc limpia",
                    self.inventory_query
                ),
                width,
            );
        }
        if let Some(notice) = &self.inventory_notice {
            if notice.chars().count() <= width {
                return notice.clone();
            }
            let suffix = " · i detalle";
            let available = width.saturating_sub(suffix.chars().count()).max(1);
            return format!("{}{suffix}", flat_bounded(notice, available));
        }
        if !self.inventory_query.is_empty() {
            return flat_bounded(&format!("filtro: {}", self.inventory_query), width);
        }
        "b retira · y copia ruta · r recarga · L/Esc vuelve".to_owned()
    }

    /// The full notice wrapped by characters to the interior width.
    pub fn detail_lines(&self, width: usize) -> Vec<String> {
        let Some(text) = &self.inventory_detail else {
            return Vec::new();
        };
        let width = width.max(1);
        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() {
            return vec![String::new()];
        }
        chars
            .chunks(width)
            .map(|chunk| chunk.iter().collect())
            .collect()
    }

    pub fn move_inventory(&mut self, delta: isize) {
        let count = self.inventory_visible_count();
        if count == 0 {
            self.inventory_cursor = 0;
            return;
        }
        let last = count - 1;
        self.inventory_cursor =
            (self.inventory_cursor as isize + delta).clamp(0, last as isize) as usize;
    }

    /// Full worktree of the focused inventory row, the same string `list` uses.
    pub fn focused_inventory_route(&self) -> Option<String> {
        self.focused_inventory_row()?
            .worktree
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
    }

    pub fn focused_inventory_row(&self) -> Option<InventoryRow> {
        self.inventory_visible_rows()
            .get(self.inventory_cursor)
            .cloned()
    }

    /// Open the `y/N` modal for one inventory row. `session` is the live
    /// delegated panel (if any) the mux resolved for its worktree.
    pub fn begin_inventory_retire(&mut self, row: InventoryRow, session: Option<String>) {
        let Some(worktree) = row.worktree else {
            return;
        };
        let name = worktree
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("sin ruta")
            .to_owned();
        self.pending_inventory_retire = Some(PendingInventoryRetire {
            worktree,
            name,
            estado: row.estado,
            session,
        });
    }

    pub fn cancel_inventory_retire(&mut self) {
        self.pending_inventory_retire = None;
    }

    /// Swap the rows after a refresh, keeping the filter query and the focused
    /// id when they still exist. Missing selections are dropped; the cursor
    /// always lands on a visible row.
    pub fn replace_entries(&mut self, entries: Vec<PickerEntry>) {
        let focused = self.focused_entry().map(|entry| entry.id.clone());
        self.entries = entries;
        self.selected
            .retain(|id| self.entries.iter().any(|entry| &entry.id == id));
        self.filter.recompute(&self.entries);
        self.cursor = focused
            .as_deref()
            .and_then(|id| {
                self.filter
                    .visible()
                    .iter()
                    .copied()
                    .find(|index| self.entries.get(*index).is_some_and(|entry| entry.id == id))
            })
            .or_else(|| self.filter.visible().first().copied())
            .unwrap_or(0);
    }

    /// Navigation walks the visible rows; `cursor` stays an index into all
    /// entries so the renderer and hit-testing keep their usual meaning.
    pub fn move_cursor(&mut self, delta: isize) {
        let visible = self.filter.visible.clone();
        if visible.is_empty() {
            self.cursor = 0;
            return;
        }
        let position = visible
            .iter()
            .position(|index| *index == self.cursor)
            .unwrap_or(0);
        let next = (position as isize + delta).rem_euclid(visible.len() as isize) as usize;
        self.cursor = visible[next];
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

    /// Explicit selection wins, but never leaks a row the filter hides. When
    /// every selected row is hidden, Enter falls back to the focused visible
    /// row instead of confirming something the operator cannot see.
    pub fn ids(&self) -> Vec<String> {
        if self.dismissed {
            return Vec::new();
        }
        let visible = self.filter.visible();
        if visible.is_empty() {
            return Vec::new();
        }
        let focus = visible
            .iter()
            .copied()
            .find(|index| *index == self.cursor)
            .unwrap_or(visible[0]);
        // Reopen works one entry at a time: the focused row, never a stale
        // multi-selection, and never a disabled row.
        if self.mode == PickerMode::Reopen {
            return self
                .entries
                .get(focus)
                .filter(|entry| entry.disabled.is_none())
                .map(|entry| vec![entry.id.clone()])
                .unwrap_or_default();
        }
        let mut ids: Vec<String> = visible
            .iter()
            .filter_map(|index| self.entries.get(*index))
            .filter(|entry| entry.disabled.is_none())
            .filter(|entry| self.selected.contains(&entry.id))
            .map(|entry| entry.id.clone())
            .collect();
        if ids.is_empty() {
            let entry = &self.entries[focus];
            // A disabled row (a saved session whose cwd is gone) is visible
            // with its reason but can never be confirmed.
            if entry.disabled.is_none() {
                ids.push(entry.id.clone());
            }
        }
        ids
    }

    /// Why the focused row cannot be confirmed, when it cannot: the mux shows
    /// it instead of a generic "sin selección".
    pub fn blocked_reason(&self) -> Option<String> {
        let visible = self.filter.visible();
        let focus = visible
            .iter()
            .copied()
            .find(|index| *index == self.cursor)
            .or_else(|| visible.first().copied())?;
        self.entries
            .get(focus)
            .and_then(|entry| entry.disabled.clone())
    }

    /// Ids in filter order, for contracts and the overlay footer only.
    pub fn visible_ids(&self) -> Vec<&str> {
        self.filter
            .visible()
            .iter()
            .filter_map(|index| self.entries.get(*index))
            .map(|entry| entry.id.as_str())
            .collect()
    }

    /// `?i/n` for the picker footer: the position of the focused visible row.
    /// `?0` appears only when the query hides every row.
    pub fn filter_marker(&self) -> String {
        let visible = self.filter.visible();
        if visible.is_empty() {
            return "?0".to_owned();
        }
        let position = visible
            .iter()
            .position(|index| *index == self.cursor)
            .map_or(0, |index| index + 1);
        format!("?{position}/{}", visible.len())
    }

    /// `/query  ?i/n` for the picker footer. An empty query still shows all
    /// rows, so it reports `?1/n` rather than the sidebar's closed-bar `?0`.
    pub fn filter_line(&self) -> String {
        let marker = self.filter_marker();
        if self.filter.query.is_empty() {
            format!("/  {marker}")
        } else {
            format!("/{}  {marker}", self.filter.query)
        }
    }

    /// One-line footer for an overlay `width` columns wide. It sheds the
    /// navigation hint first and then the query, but keeps the match count so
    /// a narrow terminal still shows whether the filter found anything.
    pub fn filter_footer(&self, width: usize) -> String {
        let line = self.filter_line();
        let hint = "↑↓ mover · Enter confirma · Esc cierra filtro";
        if line.chars().count() + hint.chars().count() + 3 <= width {
            format!("{line} · {hint}")
        } else if line.chars().count() <= width {
            line
        } else {
            self.filter_marker()
        }
    }

    /// First visible row drawn in an overlay holding `rows` entries. Keeping
    /// the cursor inside that window means Enter can never confirm a row the
    /// operator cannot see.
    pub fn window_start(&self, rows: usize) -> usize {
        if rows == 0 {
            return 0;
        }
        match self
            .filter
            .visible()
            .iter()
            .position(|index| *index == self.cursor)
        {
            Some(position) if position >= rows => position + 1 - rows,
            _ => 0,
        }
    }

    /// Map a click on the `row`-th drawn line to an entry index, applying the
    /// same window the renderer uses.
    pub fn entry_at_window_row(&self, row: usize, rows: usize) -> Option<usize> {
        self.filter
            .visible()
            .get(self.window_start(rows).saturating_add(row))
            .copied()
    }

    /// Range of visible rows currently drawn, like `2-13/20`. Empty when every
    /// row fits or when the form replaces the list.
    pub fn window_label(&self, rows: usize) -> String {
        let total = self.filter.visible().len();
        if rows == 0 || total <= rows {
            return String::new();
        }
        let start = self.window_start(rows);
        let first = start + 1;
        let last = (start + rows).min(total);
        format!("{first}-{last}/{total}")
    }

    /// Block title. The list adds its scroll range only when the rows do not
    /// fit; the new-session form keeps its own title.
    pub fn title(&self, rows: usize) -> String {
        if self.pending_inventory_retire.is_some() {
            return " Retirar del inventario ".to_owned();
        }
        if self.inventory_detail.is_some() {
            return " Aviso · detalle ".to_owned();
        }
        if let Some(view) = &self.inventory {
            if self.inventory_query.is_empty() {
                return " Delegaciones ".to_owned();
            }
            return format!(
                " Delegaciones · {}/{} ",
                self.inventory_visible_count(),
                view.delegaciones
            );
        }
        if let Some(pending) = &self.pending_outcome {
            return format!(" Resultado · {} ", pending.id);
        }
        let base = if self.pending_delegate.is_some() {
            if self.handoff_view {
                " Delegar · handoff "
            } else {
                " Delegar · confirmar "
            }
        } else if self.pending_retire.is_some() {
            " Retirar delegación "
        } else if let Some(pending) = &self.pending_close {
            if pending.ids.len() > 1 {
                " Cerrar sesiones "
            } else {
                " Cerrar sesión "
            }
        } else if self.new_session.is_some() {
            self.mode.new_session_title()
        } else if let Some(form) = &self.delegate_form {
            if form.field == DelegateField::Paths {
                " Delegar · rutas "
            } else {
                " Delegar sesión "
            }
        } else {
            self.mode.title()
        };
        let label = if self.new_session.is_some()
            || self.pending_close.is_some()
            || self.pending_retire.is_some()
            || self.pending_outcome.is_some()
            || self.delegate_form.is_some()
            || self.pending_delegate.is_some()
        {
            String::new()
        } else {
            self.window_label(rows)
        };
        if label.is_empty() {
            base.to_owned()
        } else {
            format!("{} · {label} ", base.trim_end())
        }
    }

    /// Bottom line: the filter bar when open, otherwise the focused position
    /// plus navigation. A narrow overlay keeps at least `?i/n`.
    pub fn footer(&self, width: usize) -> String {
        if self.filter.open {
            return self.filter_footer(width);
        }
        let marker = self.filter_marker();
        let marker = if self.filter.sort == PickerSort::Daemon {
            marker
        } else {
            format!("{marker} · orden: {}", self.filter.sort.label())
        };
        let hint = "o orden · D delega · r · ↑↓ · espacio · Enter · Esc";
        if marker.chars().count() + hint.chars().count() + 3 <= width {
            format!("{marker} · {hint}")
        } else {
            marker
        }
    }

    pub fn dismiss(&mut self) {
        self.filter.cancel();
        self.new_session = None;
        self.delegate_form = None;
        self.pending_delegate = None;
        self.handoff_view = false;
        self.handoff_scroll = 0;
        self.pending_close = None;
        self.pending_retire = None;
        self.pending_outcome = None;
        self.inventory = None;
        self.inventory_cursor = 0;
        self.inventory_notice = None;
        self.inventory_query.clear();
        self.inventory_filter_active = false;
        self.inventory_detail = None;
        self.pending_inventory_retire = None;
        self.dismissed = true;
        self.selected.clear();
    }

    pub fn is_dismissed(&self) -> bool {
        self.dismissed
    }

    /// The focused row that is actually visible. Copying never reaches a row
    /// hidden by the filter, and an empty picker copies nothing.
    fn focused_entry(&self) -> Option<&PickerEntry> {
        self.filter
            .visible()
            .iter()
            .copied()
            .find(|index| *index == self.cursor)
            .and_then(|index| self.entries.get(index))
    }

    fn selected_visible(&self) -> Vec<&PickerEntry> {
        self.filter
            .visible()
            .iter()
            .filter_map(|index| self.entries.get(*index))
            .filter(|entry| self.selected.contains(&entry.id))
            .collect()
    }

    fn begin_close(&mut self, many: bool) {
        let mut chosen: Vec<(String, String)> = if many {
            self.selected_visible()
                .into_iter()
                .map(|entry| (entry.id.clone(), entry.label.clone()))
                .collect()
        } else {
            Vec::new()
        };
        if chosen.is_empty() {
            if let Some(entry) = self.focused_entry() {
                chosen.push((entry.id.clone(), entry.label.clone()));
            }
        }
        if chosen.is_empty() {
            return;
        }
        let ids: Vec<String> = chosen.iter().map(|(id, _)| id.clone()).collect();
        let detail = if chosen.len() == 1 {
            chosen[0].1.clone()
        } else {
            let mut text = ids
                .iter()
                .map(|id| id.chars().take(8).collect::<String>())
                .collect::<Vec<_>>()
                .join(", ");
            if text.chars().count() > 160 {
                text = text.chars().take(159).collect::<String>() + "…";
            }
            text
        };
        self.pending_close = Some(PendingClose { ids, detail });
    }

    fn copy_focused(&self, id: bool) -> PickerInput {
        match self.focused_entry() {
            Some(entry) => {
                let text = agents_row_clipboard(if id { &entry.id } else { &entry.label });
                if text.is_empty() {
                    PickerInput::None
                } else {
                    PickerInput::Copy(text)
                }
            }
            None => PickerInput::None,
        }
    }

    /// Navigation, selection and confirm/cancel keys. Everything else is
    /// swallowed while the overlay is open. With the filter bar open, `j`/`k`
    /// are query text and only the arrow keys move the cursor. Modified
    /// characters are left alone: Ctrl+B must not become a `b` in the query,
    /// and the reserved detach chord is filtered by the caller.
    pub fn handle_key(&mut self, key: KeyEvent) -> PickerInput {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
        {
            return PickerInput::None;
        }
        if let Some(pending) = self.pending_delegate.clone() {
            match key.code {
                KeyCode::Char('y' | 'Y') => {
                    self.pending_delegate = None;
                    self.delegate_form = None;
                    return PickerInput::Delegate(pending);
                }
                KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                    self.pending_delegate = None;
                    return PickerInput::None;
                }
                KeyCode::Char('v' | 'V') => {
                    self.handoff_view = !self.handoff_view;
                    return PickerInput::None;
                }
                KeyCode::Char('j') | KeyCode::Down if self.handoff_view => {
                    self.handoff_scroll = self.handoff_scroll.saturating_add(1);
                    return PickerInput::None;
                }
                KeyCode::Char('k') | KeyCode::Up if self.handoff_view => {
                    self.handoff_scroll = self.handoff_scroll.saturating_sub(1);
                    return PickerInput::None;
                }
                _ => return PickerInput::None,
            }
        }
        if let Some(pending) = self.pending_outcome.clone() {
            if pending.verdict.is_none() {
                let verdict = match key.code {
                    KeyCode::Char('1') => Some(Verdict::Valio),
                    KeyCode::Char('2') => Some(Verdict::NoValio),
                    KeyCode::Char('3') => Some(Verdict::Incierto),
                    _ => None,
                };
                if let Some(verdict) = verdict {
                    if let Some(active) = self.pending_outcome.as_mut() {
                        active.verdict = Some(verdict);
                        active.error = None;
                    }
                } else if key.code == KeyCode::Esc {
                    self.pending_outcome = None;
                }
                return PickerInput::None;
            }
            match key.code {
                KeyCode::Esc => {
                    self.pending_outcome = None;
                    return PickerInput::None;
                }
                KeyCode::Enter => {
                    let note = pending.note.trim().to_owned();
                    if note.is_empty() {
                        if let Some(active) = self.pending_outcome.as_mut() {
                            active.error = Some("la nota no puede estar vacía".to_owned());
                        }
                        return PickerInput::None;
                    }
                    let Some(verdict) = pending.verdict else {
                        return PickerInput::None;
                    };
                    // Keep the modal until the mux confirms the record: a
                    // failed `record` needs the note on screen to correct it.
                    return PickerInput::RecordOutcome {
                        id: pending.id,
                        verdict,
                        note,
                    };
                }
                KeyCode::Backspace => {
                    if let Some(active) = self.pending_outcome.as_mut() {
                        active.note.pop();
                        active.error = None;
                    }
                    return PickerInput::None;
                }
                KeyCode::Char(ch) => {
                    if let Some(active) = self.pending_outcome.as_mut() {
                        if !ch.is_control() && active.note.chars().count() < MAX_NOTE_CHARS {
                            active.note.push(ch);
                            active.error = None;
                        }
                    }
                    return PickerInput::None;
                }
                _ => return PickerInput::None,
            }
        }
        if let Some(pending) = self.pending_inventory_retire.clone() {
            match key.code {
                KeyCode::Char('y' | 'Y') => {
                    self.pending_inventory_retire = None;
                    return PickerInput::InventoryRetireConfirmed {
                        worktree: pending.worktree,
                        session: pending.session,
                    };
                }
                KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                    self.pending_inventory_retire = None;
                    return PickerInput::None;
                }
                _ => return PickerInput::None,
            }
        }
        if self.inventory_detail.is_some() {
            match key.code {
                KeyCode::Char('y' | 'Y') => {
                    let text = self.inventory_detail.take().unwrap_or_default();
                    return PickerInput::Copy(text);
                }
                KeyCode::Char('i') | KeyCode::Esc => {
                    self.inventory_detail = None;
                    return PickerInput::None;
                }
                _ => return PickerInput::None,
            }
        }
        if self.inventory.is_some() {
            if self.inventory_filter_active {
                match key.code {
                    KeyCode::Enter => {
                        self.inventory_filter_active = false;
                        return PickerInput::None;
                    }
                    KeyCode::Esc => {
                        self.reset_inventory_filter();
                        return PickerInput::None;
                    }
                    KeyCode::Backspace => {
                        self.inventory_query.pop();
                        self.inventory_cursor = 0;
                        return PickerInput::None;
                    }
                    KeyCode::Up => {
                        self.move_inventory(-1);
                        return PickerInput::None;
                    }
                    KeyCode::Down => {
                        self.move_inventory(1);
                        return PickerInput::None;
                    }
                    KeyCode::Char(ch) => {
                        if !ch.is_control()
                            && self.inventory_query.chars().count() < MAX_INVENTORY_QUERY
                        {
                            self.inventory_query.push(ch);
                            self.inventory_cursor = 0;
                        }
                        return PickerInput::None;
                    }
                    _ => return PickerInput::None,
                }
            }
            match key.code {
                KeyCode::Esc | KeyCode::Char('L') => {
                    self.inventory = None;
                    self.reset_inventory_filter();
                    self.inventory_notice = None;
                    self.inventory_detail = None;
                    self.pending_inventory_retire = None;
                    return PickerInput::None;
                }
                KeyCode::Char('/') => {
                    self.inventory_filter_active = true;
                    return PickerInput::None;
                }
                KeyCode::Char('j') | KeyCode::Down => {
                    self.move_inventory(1);
                    return PickerInput::None;
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.move_inventory(-1);
                    return PickerInput::None;
                }
                KeyCode::Char('r') => return PickerInput::Inventory,
                KeyCode::Char('i') => {
                    if let Some(notice) = self.inventory_notice.clone() {
                        self.inventory_detail = Some(notice);
                    }
                    return PickerInput::None;
                }
                KeyCode::Char('b') => {
                    return match self.focused_inventory_row() {
                        None => PickerInput::None,
                        Some(row) if row.worktree.is_some() => PickerInput::InventoryRetire(row),
                        Some(_) => {
                            self.set_inventory_notice("sin ruta; no se retira");
                            PickerInput::None
                        }
                    };
                }
                KeyCode::Char('y') => {
                    return match self.focused_inventory_route() {
                        Some(route) => PickerInput::Copy(route),
                        None => PickerInput::None,
                    };
                }
                _ => return PickerInput::None,
            }
        }
        if self.delegate_form.is_some() {
            let list_field = self
                .delegate_form
                .as_ref()
                .map(|form| form.field)
                .filter(|field| matches!(field, DelegateField::Task | DelegateField::Paths));
            if let Some(field) = list_field {
                match key.code {
                    KeyCode::Esc => {
                        self.delegate_form = None;
                        return PickerInput::None;
                    }
                    KeyCode::Enter => {
                        let request = self
                            .delegate_form
                            .as_ref()
                            .map(DelegateForm::request)
                            .unwrap_or_default();
                        return PickerInput::PlanDelegate(request);
                    }
                    KeyCode::Tab => {
                        if let Some(form) = self.delegate_form.as_mut() {
                            form.next_field();
                        }
                        return PickerInput::None;
                    }
                    KeyCode::BackTab => {
                        if let Some(form) = self.delegate_form.as_mut() {
                            form.previous_field();
                        }
                        return PickerInput::None;
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        if let Some(form) = self.delegate_form.as_mut() {
                            if field == DelegateField::Task {
                                form.move_task(-1);
                            } else {
                                form.move_path(-1);
                            }
                        }
                        return PickerInput::None;
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        if let Some(form) = self.delegate_form.as_mut() {
                            if field == DelegateField::Task {
                                form.move_task(1);
                            } else {
                                form.move_path(1);
                            }
                        }
                        return PickerInput::None;
                    }
                    KeyCode::Char(' ') if field == DelegateField::Paths => {
                        if let Some(form) = self.delegate_form.as_mut() {
                            form.toggle_path();
                        }
                        return PickerInput::None;
                    }
                    KeyCode::Char('a') if field == DelegateField::Paths => {
                        if let Some(form) = self.delegate_form.as_mut() {
                            form.toggle_all_paths();
                        }
                        return PickerInput::None;
                    }
                    // No character reaches the text fields while a list is
                    // focused.
                    _ => return PickerInput::None,
                }
            }
            match key.code {
                KeyCode::Esc => {
                    self.delegate_form = None;
                    return PickerInput::None;
                }
                KeyCode::Enter => {
                    let request = self
                        .delegate_form
                        .as_ref()
                        .map(DelegateForm::request)
                        .unwrap_or_default();
                    return PickerInput::PlanDelegate(request);
                }
                KeyCode::Tab => {
                    if let Some(form) = self.delegate_form.as_mut() {
                        form.next_field();
                    }
                    return PickerInput::None;
                }
                KeyCode::BackTab => {
                    if let Some(form) = self.delegate_form.as_mut() {
                        form.previous_field();
                    }
                    return PickerInput::None;
                }
                KeyCode::Backspace => {
                    if let Some(form) = self.delegate_form.as_mut() {
                        form.pop();
                    }
                    return PickerInput::None;
                }
                KeyCode::Char(ch) => {
                    if let Some(form) = self.delegate_form.as_mut() {
                        form.push(ch);
                    }
                    return PickerInput::None;
                }
                _ => return PickerInput::None,
            }
        }
        if let Some(pending) = self.pending_close.clone() {
            match key.code {
                KeyCode::Char('y' | 'Y') => {
                    self.pending_close = None;
                    return PickerInput::Close(pending.ids);
                }
                KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                    self.pending_close = None;
                    return PickerInput::None;
                }
                _ => return PickerInput::None,
            }
        }
        if let Some(pending) = self.pending_retire.clone() {
            match key.code {
                KeyCode::Char('y' | 'Y') => {
                    self.pending_retire = None;
                    return PickerInput::RetireConfirmed(pending.id);
                }
                KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                    self.pending_retire = None;
                    return PickerInput::None;
                }
                _ => return PickerInput::None,
            }
        }
        if self.new_session.is_some() {
            match key.code {
                KeyCode::Esc => {
                    self.new_session = None;
                    return PickerInput::None;
                }
                KeyCode::Enter => {
                    let request = self
                        .new_session
                        .as_ref()
                        .map(NewSessionForm::request)
                        .unwrap_or_default();
                    return PickerInput::Create(request);
                }
                KeyCode::Tab | KeyCode::BackTab => {
                    if let Some(form) = self.new_session.as_mut() {
                        form.toggle_field();
                    }
                    return PickerInput::None;
                }
                KeyCode::Backspace => {
                    if let Some(form) = self.new_session.as_mut() {
                        form.pop();
                    }
                    return PickerInput::None;
                }
                KeyCode::Char(ch) => {
                    if let Some(form) = self.new_session.as_mut() {
                        form.push(ch);
                    }
                    return PickerInput::None;
                }
                _ => return PickerInput::None,
            }
        }
        if self.filter.open {
            match key.code {
                KeyCode::Esc => {
                    self.filter.cancel();
                    self.filter.recompute(&self.entries);
                    self.cursor = self.filter.visible().first().copied().unwrap_or(0);
                    return PickerInput::None;
                }
                KeyCode::Enter => return PickerInput::Confirm(self.ids()),
                KeyCode::Backspace => {
                    if self.filter.pop() {
                        self.filter.recompute(&self.entries);
                        self.move_cursor(0);
                    }
                    return PickerInput::None;
                }
                KeyCode::Up => {
                    self.move_cursor(-1);
                    return PickerInput::None;
                }
                KeyCode::Down => {
                    self.move_cursor(1);
                    return PickerInput::None;
                }
                KeyCode::Char(ch) => {
                    if self.filter.push(ch) {
                        self.filter.recompute(&self.entries);
                        self.cursor = self.filter.visible().first().copied().unwrap_or(0);
                    }
                    return PickerInput::None;
                }
                _ => return PickerInput::None,
            }
        }
        match key.code {
            KeyCode::Char('/') => {
                self.filter.restart();
                self.filter.recompute(&self.entries);
                self.cursor = self.filter.visible().first().copied().unwrap_or(0);
                PickerInput::None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.move_cursor(-1);
                PickerInput::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.move_cursor(1);
                PickerInput::None
            }
            KeyCode::Char('y' | 'Y') => self.copy_focused(true),
            KeyCode::Char('c' | 'C') => self.copy_focused(false),
            KeyCode::Char('o' | 'O') => {
                let focused = self.focused_entry().map(|entry| entry.id.clone());
                self.filter.cycle_sort();
                self.filter.recompute(&self.entries);
                self.cursor = focused
                    .as_deref()
                    .and_then(|id| {
                        self.filter.visible().iter().copied().find(|index| {
                            self.entries.get(*index).is_some_and(|entry| entry.id == id)
                        })
                    })
                    .or_else(|| self.filter.visible().first().copied())
                    .unwrap_or(0);
                PickerInput::None
            }
            KeyCode::Char('r' | 'R') => PickerInput::Refresh,
            KeyCode::Char('x') => {
                self.begin_close(false);
                PickerInput::None
            }
            KeyCode::Char('X') => {
                self.begin_close(true);
                PickerInput::None
            }
            KeyCode::Char('b') => {
                // Only one delegated row at a time; `b` never joins the
                // multi-selection and never touches a human panel.
                match self.focused_entry() {
                    Some(entry) if entry.delegated => PickerInput::Retire(PendingRetire {
                        id: entry.id.clone(),
                        command: entry.label.clone(),
                    }),
                    _ => PickerInput::None,
                }
            }
            KeyCode::Char(' ') => {
                self.toggle();
                PickerInput::None
            }
            KeyCode::Char('n' | 'N') => {
                self.new_session = Some(NewSessionForm::default());
                PickerInput::None
            }
            KeyCode::Char('D') => match self.focused_entry() {
                Some(entry) => PickerInput::BeginDelegate {
                    id: entry.id.clone(),
                    command: entry.label.clone(),
                },
                None => PickerInput::None,
            },
            KeyCode::Char('V') => match self.focused_entry() {
                Some(entry) if entry.delegated => PickerInput::Outcome(entry.id.clone()),
                _ => PickerInput::None,
            },
            KeyCode::Char('L') => PickerInput::Inventory,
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

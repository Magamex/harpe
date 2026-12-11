//! Agent sidebar: state-aware list, decision notices and bounded resources.
//!
//! Pure model and rendering live here so the dashboard can be tested with a
//! `TestBackend`; the interactive loop in `run::run_agents` only drives it.

use std::collections::HashSet;

use harpe_client::search::{render_search_bar, MAX_QUERY_CHARS};
use harpe_profile::{CostReport, ProfileConfig};
use harpe_review::Level;
use harpe_server::resources::ResourceUsage;
use harpe_server::session::SessionInfo;
use harpe_workflow::{next, NextKind, WorkflowInputs, WorkflowState};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};
use ratatui::Frame;

use crate::annotations::{format_annotations, marker as annotation_marker, AnnotationStatus};
use crate::help::{agents_help_lines, agents_row_clipboard, render_help_panel, HelpState};
use crate::review::{format_review, ReviewStatus};
use crate::trace::{format_trace, marker as trace_marker, TraceStatus};
use crate::workflow::filter_for_plan;

const MAX_NOTICES: usize = 8;
/// The detail pane is narrow; a long trace must not push resources off screen.
const MAX_TRACE_DETAIL_CHARS: usize = 60;

fn bound_detail(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let keep = max.saturating_sub(1);
    let mut short: String = text.chars().take(keep).collect();
    short.push('…');
    short
}

/// One agent in the sidebar, derived from a daemon session.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentRow {
    pub id: String,
    pub label: String,
    pub command: String,
    pub state: String,
    pub needs_decision: bool,
    /// Status the program declared through OSC 7501, if any. Shown in the
    /// detail pane; it never grants or removes permissions.
    pub declared: Option<harpe_server::session::Declared>,
    /// Delegated panel: shown in the sidebar as `[delegado]`. It is a
    /// permission fact, not agent state, so `--plain` does not hide it.
    pub delegated: bool,
    /// State derived from files plus the detector, with its rule id.
    pub workflow: WorkflowState,
    pub workflow_rule: &'static str,
    /// The one valid step for this state; named here, never executed.
    pub step: NextKind,
    pub alive: bool,
    pub lines: usize,
    pub bytes: usize,
    pub limit: usize,
    pub pid: Option<u32>,
    pub usage: ResourceUsage,
    /// Effective flow profile for this panel; filled from `profile.json`.
    pub profile: String,
    /// Deterministic review depth, filtered by the panel's flow plan.
    pub review: ReviewStatus,
    /// Reviewer findings, filtered by the same profile piece as `review`.
    pub annotations: AnnotationStatus,
    /// Delegation counts from the local audit, filtered by `notices`.
    pub trace: TraceStatus,
}

impl AgentRow {
    pub fn from_info(info: &SessionInfo) -> Self {
        Self {
            id: info.id.clone(),
            label: label(&info.command, &info.id),
            command: info.command.join(" "),
            state: info.state.clone(),
            needs_decision: info.needs_decision,
            declared: info.declared.clone(),
            delegated: info.delegated,
            workflow: WorkflowState::Working,
            workflow_rule: "working",
            step: NextKind::Continue,
            alive: info.alive,
            lines: info.lines,
            bytes: info.bytes,
            limit: info.limit_lines,
            pid: info.pid,
            usage: info.usage,
            profile: String::new(),
            review: ReviewStatus::NoCandidates,
            annotations: AnnotationStatus::NoFindings,
            trace: TraceStatus::NoEvents,
        }
    }

    /// A file-derived decision pages the operator just like a PTY permission
    /// prompt does. Either source is enough.
    pub fn blocked(&self) -> bool {
        self.needs_decision || self.workflow == WorkflowState::NeedsDecision
    }

    /// Minimal row for a session picker entry. The mux fills the evidence
    /// fields from the same profile-filtered watchers it uses for panel titles;
    /// a default row simply has no evidence yet.
    pub fn for_picker(id: String, label: String, state: String) -> Self {
        Self {
            id,
            label: label.clone(),
            command: label,
            state,
            needs_decision: false,
            declared: None,
            delegated: false,
            workflow: WorkflowState::Working,
            workflow_rule: "working",
            step: NextKind::Continue,
            alive: true,
            lines: 0,
            bytes: 0,
            limit: 0,
            pid: None,
            usage: ResourceUsage::default(),
            profile: String::new(),
            review: ReviewStatus::NoCandidates,
            annotations: AnnotationStatus::NoFindings,
            trace: TraceStatus::NoEvents,
        }
    }
}

/// A decision notice is emitted only when an agent *enters* the blocked state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub id: String,
    pub label: String,
}

/// Project-wide profile header shown in the detail pane.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileBanner {
    pub project: String,
    pub overrides: usize,
    pub cost: String,
    pub enabled_bytes: u64,
    pub error: Option<String>,
}

/// Which already-derived field a query addresses. An unknown prefix stays in
/// the free text field, so a colon in a command or an id is still literal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FilterField {
    Free,
    State,
    Flow,
    Step,
    Review,
    Annotations,
    Delegation,
    /// Trust flag: `delegado:si` or `delegado:no`, independent of the trace.
    Delegated,
    /// Resource bands: `memoria:`, `cpu:` and the combined `consumo:`.
    Memory,
    Cpu,
    Consumption,
}

/// One declared clause of a composite query. Free text is kept as a single
/// clause so a phrase like `cmd.exe /c` still searches the whole command.
#[derive(Clone, Debug, PartialEq, Eq)]
struct FilterClause {
    field: FilterField,
    needle: String,
    /// A leading `-` before a declared prefix excludes matching rows. Unknown
    /// prefixes and free text never become negated.
    negated: bool,
}

fn declared_prefix(prefix: &str) -> Option<FilterField> {
    match prefix.to_lowercase().as_str() {
        "estado" => Some(FilterField::State),
        "flujo" => Some(FilterField::Flow),
        "paso" => Some(FilterField::Step),
        "rev" => Some(FilterField::Review),
        "a" => Some(FilterField::Annotations),
        "d" => Some(FilterField::Delegation),
        "delegado" => Some(FilterField::Delegated),
        "memoria" | "mem" => Some(FilterField::Memory),
        "cpu" => Some(FilterField::Cpu),
        "consumo" => Some(FilterField::Consumption),
        _ => None,
    }
}

/// Body of a negated token, without its leading `-`, only when the token
/// actually starts with a declared prefix. `-foo:bar` and `-text` stay literal.
fn negated_body(token: &str) -> Option<&str> {
    let rest = token.strip_prefix('-')?;
    let (prefix, _) = rest.split_once(':')?;
    declared_prefix(prefix).map(|_| rest)
}

/// A few declared needles carry a space. Absorb the next token only for those
/// exact starters; everything else stays a separate clause or free text.
fn continuation(field: FilterField, needle: &str, next: &str) -> bool {
    match (field, needle) {
        (FilterField::Flow, "necesita") => matches!(next, "decision" | "decisión"),
        (FilterField::Review, "sin") => next == "candidatos",
        (FilterField::Annotations, "sin") => next == "anotaciones",
        (FilterField::Delegation, "sin") => next == "delegaciones",
        (FilterField::Delegation, "no") => matches!(next, "valio" | "valió"),
        _ => false,
    }
}

/// Split a query into clauses joined by AND. Whitespace separates clauses; an
/// unknown prefix is not interpreted, so `D:\path` and `foo:bar` stay literal.
fn split_filter_query(query: &str) -> Vec<FilterClause> {
    let tokens: Vec<&str> = query.split_whitespace().collect();
    let mut clauses = Vec::new();
    let mut free: Vec<&str> = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let token = tokens[index];
        let (negated, body) = match negated_body(token) {
            Some(body) => (true, body),
            None => (false, token),
        };
        let parts = body.split_once(':');
        let field = parts.and_then(|(prefix, _)| declared_prefix(prefix));
        if let Some(field) = field {
            let (_, rest) = parts.expect("declared prefix has a colon");
            let mut needle = rest.trim().to_lowercase();
            if index + 1 < tokens.len() {
                let next = tokens[index + 1].to_lowercase();
                if continuation(field, &needle, &next) {
                    needle.push(' ');
                    needle.push_str(&next);
                    index += 1;
                }
            }
            // An empty needle never restricts, negated or not. `-rev:` must not
            // exclude everything by accident.
            if !needle.is_empty() {
                clauses.push(FilterClause {
                    field,
                    needle,
                    negated,
                });
            }
        } else {
            free.push(token);
        }
        index += 1;
    }
    if !free.is_empty() {
        clauses.push(FilterClause {
            field: FilterField::Free,
            needle: free.join(" ").to_lowercase(),
            negated: false,
        });
    }
    clauses
}

/// The workflow label for NeedsDecision carries an accent; this small declared
/// alias lets an operator type `flujo:decision` instead.
fn flow_needle(value: &str) -> String {
    match value {
        "decision" | "decisión" | "necesita decision" => "necesita decisión".to_owned(),
        _ => value.to_owned(),
    }
}

/// `rev:` matches the declared level of a ready review, or its quiet state.
/// No note, hash, path or rule id is ever searched: only the level label.
fn review_matches(status: &ReviewStatus, needle: &str) -> bool {
    match status {
        ReviewStatus::Off => needle == "off",
        ReviewStatus::NoCandidates => needle == "sin" || needle == "sin candidatos",
        ReviewStatus::Error { .. } => needle == "error",
        ReviewStatus::Ready(view) => view.level.label().contains(needle),
    }
}

/// `a:` asks whether a severity is present, not how many findings it has. The
/// counts come from the same screened file as the `a:<n>` marker; notes and
/// paths never reach the filter.
fn annotation_matches(status: &AnnotationStatus, needle: &str) -> bool {
    match status {
        AnnotationStatus::Off => needle == "off",
        AnnotationStatus::NoFindings => needle == "sin" || needle == "sin anotaciones",
        AnnotationStatus::Error { .. } => needle == "error",
        AnnotationStatus::Ready(view) => match needle {
            "alto" => view.high > 0,
            "medio" => view.medium > 0,
            "bajo" => view.low > 0,
            _ => false,
        },
    }
}

/// `d:` asks whether a screened audit count is present. Verdicts use the same
/// names as `harpe delegate value`; unknown words match nothing instead of
/// falling back to free text.
fn delegation_matches(status: &TraceStatus, needle: &str) -> bool {
    match status {
        TraceStatus::Off => needle == "off",
        TraceStatus::NoEvents => needle == "sin" || needle == "sin delegaciones",
        TraceStatus::Error { .. } => needle == "error",
        TraceStatus::Ready(view) => match needle {
            "valio" | "valió" => view.valio > 0,
            "no_valio" | "no valió" => view.no_valio > 0,
            "incierto" => view.incierto > 0,
            "aplicar" => view.apply > 0,
            "lanzar" => view.launch > 0,
            "resultado" => view.outcome > 0,
            "cerrar" => view.remove > 0,
            "eventos" => view.events > 0,
            _ => false,
        },
    }
}

/// `memoria:`, `cpu:` and `consumo:` accept the three bands. "alta" is only
/// the high band; a sample in `High` does not also match `media`. Use negation
/// (`-memoria:baja`) to ask for "at least medium".
fn usage_band_matches(level: ResourceLevel, needle: &str) -> bool {
    match needle {
        "alta" | "alto" => level == ResourceLevel::High,
        "media" | "medio" => level == ResourceLevel::Warn,
        "baja" | "bajo" => level == ResourceLevel::Normal,
        _ => false,
    }
}

fn matches_filter(row: &AgentRow, field: FilterField, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    match field {
        FilterField::Free => {
            row.id.to_lowercase().contains(needle)
                || row.label.to_lowercase().contains(needle)
                || row.command.to_lowercase().contains(needle)
        }
        FilterField::State => {
            if needle == "bloqueado" && row.blocked() {
                return true;
            }
            row.state.to_lowercase().contains(needle)
        }
        FilterField::Flow => row
            .workflow
            .to_string()
            .to_lowercase()
            .contains(&flow_needle(needle)),
        FilterField::Step => row.step.label().contains(needle),
        FilterField::Review => review_matches(&row.review, needle),
        FilterField::Annotations => annotation_matches(&row.annotations, needle),
        FilterField::Delegation => delegation_matches(&row.trace, needle),
        FilterField::Delegated => match needle {
            "si" | "sí" | "yes" | "true" => row.delegated,
            "no" | "false" => !row.delegated,
            _ => false,
        },
        FilterField::Memory => usage_band_matches(memory_level(&row.usage), needle),
        FilterField::Cpu => usage_band_matches(cpu_level(&row.usage), needle),
        FilterField::Consumption => usage_band_matches(resource_level(&row.usage), needle),
    }
}

/// Indices of rows matching a composite query. The mux session picker reuses
/// this exact function, so the sidebar and the overlay cannot disagree about a
/// prefix, a continuation or the AND semantics. An empty query sees every row.
pub fn filter_indices<'a>(rows: impl IntoIterator<Item = &'a AgentRow>, query: &str) -> Vec<usize> {
    let rows: Vec<&AgentRow> = rows.into_iter().collect();
    if query.trim().is_empty() {
        return (0..rows.len()).collect();
    }
    let clauses = split_filter_query(query);
    rows.iter()
        .enumerate()
        .filter(|(_, row)| {
            clauses.iter().all(|clause| {
                let matched = matches_filter(row, clause.field, &clause.needle);
                if clause.negated {
                    !matched
                } else {
                    matched
                }
            })
        })
        .map(|(index, _)| index)
        .collect()
}

/// Literal row filter for the sidebar. `visible` holds indices into the
/// dashboard's rows, never ids or text, so it can be rebuilt after every poll
/// without changing which agent the operator was looking at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentFilter {
    pub open: bool,
    pub query: String,
    pub visible: Vec<usize>,
}

impl AgentFilter {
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

    pub fn recompute(&mut self, rows: &[AgentRow]) {
        self.visible = filter_indices(rows.iter(), &self.query);
    }

    /// `?i/n` for the bar: the position of the selected row among the visible
    /// ones, or `?0` when the query hides everything.
    pub fn marker(&self, selected: usize) -> String {
        if !self.open || self.query.is_empty() {
            return "?0".to_owned();
        }
        match self.visible.iter().position(|&index| index == selected) {
            Some(position) => format!("?{}/{}", position + 1, self.visible.len()),
            None => "?0".to_owned(),
        }
    }

    pub fn input_line(&self, selected: usize) -> String {
        format!("/{}  {}", self.query, self.marker(selected))
    }
}

/// What crosses an attach/detach round trip. The query is kept only while the
/// bar was open; the id survives even with a closed filter so the sidebar can
/// return to the same agent after a poll reorders the daemon's list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentFilterMemory {
    pub filter: AgentFilter,
    pub selected_id: Option<String>,
}

/// Observable dashboard state. `blocked` is private so notices stay edge
/// triggered no matter how often the daemon is polled.
#[derive(Debug, Default)]
pub struct AgentDashboard {
    pub rows: Vec<AgentRow>,
    pub selected: usize,
    pub notices: Vec<Notice>,
    pub profile: Option<ProfileBanner>,
    pub filter: AgentFilter,
    blocked: HashSet<String>,
}

impl AgentDashboard {
    /// Replaces the session snapshot with no file-based evidence.
    pub fn update(&mut self, infos: &[SessionInfo]) -> Vec<Notice> {
        self.update_with_workflow(infos, &WorkflowInputs::default())
    }

    /// Replaces the session snapshot and derives one workflow state per row.
    /// Returns newly blocked agents, so notices stay edge-triggered whether
    /// the decision came from the PTY or from a file.
    pub fn update_with_workflow(
        &mut self,
        infos: &[SessionInfo],
        observations: &WorkflowInputs,
    ) -> Vec<Notice> {
        self.replace_rows(infos, |info| {
            let mut inputs = observations.clone();
            inputs.agent_state = info.state.clone();
            inputs
        })
    }

    /// Same update, but each panel sees only the evidence its profile enables.
    /// A bypassed panel still follows the detector's PTY state.
    pub fn update_with_workflow_and_profiles(
        &mut self,
        infos: &[SessionInfo],
        observations: &WorkflowInputs,
        config: &ProfileConfig,
    ) -> Vec<Notice> {
        self.replace_rows(infos, |info| {
            let mut inputs = filter_for_plan(observations, &config.plan(Some(&info.id)));
            inputs.agent_state = info.state.clone();
            inputs
        })
    }

    fn replace_rows<F>(&mut self, infos: &[SessionInfo], mut inputs_for: F) -> Vec<Notice>
    where
        F: FnMut(&SessionInfo) -> WorkflowInputs,
    {
        let previous_id = self.rows.get(self.selected).map(|row| row.id.clone());
        self.rows = infos
            .iter()
            .map(|info| {
                let mut row = AgentRow::from_info(info);
                let step = next(&inputs_for(info));
                row.workflow = step.state;
                row.workflow_rule = step.rule;
                row.step = step.kind;
                row
            })
            .collect();
        self.selected = previous_id
            .and_then(|id| self.rows.iter().position(|row| row.id == id))
            .unwrap_or_else(|| self.selected.min(self.rows.len().saturating_sub(1)));
        self.filter.recompute(&self.rows);
        self.keep_selection_visible();

        let blocked: HashSet<String> = self
            .rows
            .iter()
            .filter(|row| row.blocked())
            .map(|row| row.id.clone())
            .collect();
        let mut fresh = Vec::new();
        for row in &self.rows {
            if row.blocked() && !self.blocked.contains(&row.id) {
                let notice = Notice {
                    id: row.id.clone(),
                    label: row.label.clone(),
                };
                self.notices.push(notice.clone());
                fresh.push(notice);
            }
        }
        while self.notices.len() > MAX_NOTICES {
            self.notices.remove(0);
        }
        self.blocked = blocked;
        fresh
    }

    fn keep_selection_visible(&mut self) {
        if self.filter.open
            && !self.filter.visible.is_empty()
            && !self.filter.visible.contains(&self.selected)
        {
            self.selected = self.filter.visible[0];
        }
    }

    /// File-derived evidence is attached *after* `replace_rows` recomputes the
    /// filter. Refresh it once more so `rev:`, `a:` and `d:` see this poll's
    /// status instead of the defaults used while rebuilding the rows.
    fn refresh_filter(&mut self) {
        self.filter.recompute(&self.rows);
        self.keep_selection_visible();
    }

    pub fn select_relative(&mut self, delta: isize) {
        let slots: Vec<usize> = if self.filter.open {
            self.filter.visible.clone()
        } else {
            (0..self.rows.len()).collect()
        };
        if slots.is_empty() {
            self.selected = 0;
            return;
        }
        let position = slots
            .iter()
            .position(|&index| index == self.selected)
            .unwrap_or(0);
        let next = (position as isize + delta).clamp(0, slots.len() as isize - 1) as usize;
        self.selected = slots[next];
    }

    pub fn select_at(&mut self, index: usize) {
        let target = if self.filter.open {
            self.filter.visible.get(index).copied()
        } else {
            (index < self.rows.len()).then_some(index)
        };
        if let Some(index) = target {
            self.selected = index;
        }
    }

    pub fn selected(&self) -> Option<&AgentRow> {
        if self.filter.open && !self.filter.visible.contains(&self.selected) {
            return None;
        }
        self.rows.get(self.selected)
    }

    /// Opens a fresh filter. The query never survives a previous bar, and the
    /// visible set is rebuilt immediately so the first keystroke can navigate.
    pub fn filter_start(&mut self) {
        self.filter.restart();
        self.filter.recompute(&self.rows);
        self.keep_selection_visible();
    }

    /// Closes the filter and shows every row again. The selected id is kept.
    pub fn filter_cancel(&mut self) {
        self.filter.cancel();
        self.filter.recompute(&self.rows);
    }

    pub fn filter_push(&mut self, ch: char) -> bool {
        if !self.filter.push(ch) {
            return false;
        }
        self.filter.recompute(&self.rows);
        self.keep_selection_visible();
        true
    }

    pub fn filter_pop(&mut self) -> bool {
        if !self.filter.pop() {
            return false;
        }
        self.filter.recompute(&self.rows);
        self.keep_selection_visible();
        true
    }

    /// Snapshot for an attach. The id comes from the row itself, not from
    /// `selected()`, which is `None` when the query hides the current row.
    pub fn filter_memory(&self) -> AgentFilterMemory {
        AgentFilterMemory {
            filter: self.filter.clone(),
            selected_id: self.rows.get(self.selected).map(|row| row.id.clone()),
        }
    }

    /// Restore the sidebar after an attach. Rows have already been refreshed
    /// from `session.list`, so the query is reapplied and the id re-located
    /// instead of trusting the old index.
    pub fn restore_filter(&mut self, memory: &AgentFilterMemory) {
        self.filter = memory.filter.clone();
        if let Some(id) = &memory.selected_id {
            if let Some(index) = self.rows.iter().position(|row| row.id == *id) {
                self.selected = index;
            }
        }
        self.filter.recompute(&self.rows);
        self.keep_selection_visible();
    }

    /// A one-line clipboard payload for the selected agent: a bare id or the
    /// bounded detail pane. No note, token or secret is added, and neither
    /// payload can inject a newline into a pasted shell command.
    pub fn clipboard(&self, detail: bool) -> Option<String> {
        let row = self.selected()?;
        let text = if detail {
            format!(
                "id: {}\ncommand: {}\nstate: {}\nflujo: {} ({})\npaso: {}{}\nrevisión: {}\nanotaciones: {}\ndelegación: {}\nresources: {}\npid: {}\nneeds decision: {}\nscrollback: {}/{} lines · {}\nalive: {}{}",
                row.id,
                agents_row_clipboard(&row.command),
                row.state,
                row.workflow,
                row.workflow_rule,
                row.step.label(),
                if row.step.is_human() {
                    " (decisión humana)"
                } else {
                    ""
                },
                format_review(&row.review),
                format_annotations(&row.annotations),
                bound_detail(&format_trace(&row.trace), MAX_TRACE_DETAIL_CHARS),
                format_resources(&row.usage),
                row.pid.map_or("?".to_owned(), |pid| pid.to_string()),
                if row.blocked() { "yes" } else { "no" },
                row.lines,
                row.limit,
                format_bytes(row.bytes as u64),
                if row.alive { "yes" } else { "no" },
                match &self.profile {
                    Some(banner) => match banner.error.as_deref() {
                        Some(error) => format!("\nperfil: error: {error}"),
                        None => format!(
                            "\nperfil: {} · panels: {} · costo: {}\npanel: {} · activo: {}",
                            banner.project,
                            banner.overrides,
                            banner.cost,
                            row.profile,
                            format_bytes(banner.enabled_bytes)
                        ),
                    },
                    None => String::new(),
                }
            )
        } else {
            row.id.clone()
        };
        Some(agents_row_clipboard(&text))
    }

    /// Attach the project profile, per-panel overrides and file-derived cost.
    /// The dashboard keeps rendering if the file is broken; the banner says so.
    pub fn update_profiles(&mut self, config: &ProfileConfig, cost: &CostReport) {
        let plan = config.plan(None);
        self.profile = Some(ProfileBanner {
            project: plan.label(),
            overrides: config.panels.len(),
            cost: cost.label(),
            enabled_bytes: plan.enabled_bytes(cost),
            error: None,
        });
        for row in &mut self.rows {
            row.profile = config.plan(Some(&row.id)).label();
        }
    }

    /// Attach one review observation to every row. A plan with review off sees
    /// `Off` even when the repository has a high-risk candidate; the PTY state
    /// and the workflow state are untouched.
    pub fn update_review(&mut self, status: &ReviewStatus, config: Option<&ProfileConfig>) {
        for row in &mut self.rows {
            let enabled = match config {
                Some(config) => config.plan(Some(&row.id)).review_required,
                None => true,
            };
            row.review = if enabled {
                status.clone()
            } else {
                ReviewStatus::Off
            };
        }
        self.refresh_filter();
    }

    /// Attach one annotation observation to every row. It follows the same
    /// `review` piece of the profile: `minimo` and per-panel `off` hide it
    /// without changing the PTY, workflow or review state.
    pub fn update_annotations(
        &mut self,
        status: &AnnotationStatus,
        config: Option<&ProfileConfig>,
    ) {
        for row in &mut self.rows {
            let enabled = match config {
                Some(config) => config.plan(Some(&row.id)).review_required,
                None => true,
            };
            row.annotations = if enabled {
                status.clone()
            } else {
                AnnotationStatus::Off
            };
        }
        self.refresh_filter();
    }

    /// Attach one delegation observation to every row. It follows the `notices`
    /// piece of the profile: `minimo` and per-panel `off` hide the counts
    /// without touching the PTY, the workflow state or any notification.
    pub fn update_trace(&mut self, status: &TraceStatus, config: Option<&ProfileConfig>) {
        for row in &mut self.rows {
            let enabled = match config {
                Some(config) => config.plan(Some(&row.id)).notices,
                None => true,
            };
            row.trace = if enabled {
                status.clone()
            } else {
                TraceStatus::Off
            };
        }
        self.refresh_filter();
    }

    /// Show a profile load error without hiding the daemon's session state.
    pub fn set_profile_error(&mut self, message: impl Into<String>) {
        self.profile = Some(ProfileBanner {
            error: Some(message.into()),
            ..Default::default()
        });
    }
}

/// Short human label for a session, shared with the mux's decision notices.
pub fn label(command: &[String], id: &str) -> String {
    command
        .iter()
        .rev()
        .find(|word| !word.starts_with('/') && !word.starts_with('-'))
        .cloned()
        .unwrap_or_else(|| id.chars().take(8).collect())
}

/// Single-glyph state indicator, safe in a one-cell-wide grid.
pub fn state_icon(state: &str) -> &'static str {
    match state {
        "Working" => "*",
        "Retrying" => "~",
        "Done" => "+",
        "WaitingPermission" => "!",
        "Blocked" => "?",
        "Error" => "x",
        "Closed" => "-",
        _ => ".",
    }
}

/// Declared status shown in the detail pane, in plain words and without
/// controls: the state, the kind of block and the bounded message.
pub fn declared_detail(declared: &harpe_server::session::Declared) -> String {
    let mut parts = vec![declared.state.as_str().to_owned()];
    if let Some(kind) = declared.kind {
        parts.push(kind.as_str().to_owned());
    }
    if let Some(msg) = declared.msg.as_deref() {
        parts.push(msg.to_owned());
    }
    format!("declarado: {}", parts.join(" · "))
}

/// View band for a resource sample. It only affects colour: the text keeps the
/// same units and labels in every band.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ResourceLevel {
    Normal,
    Warn,
    High,
}

/// Memory at or above this point turns the resource segment yellow.
pub const MEMORY_WARN_BYTES: u64 = 512 * 1024 * 1024;
/// Memory at or above this point turns the resource segment red.
pub const MEMORY_HIGH_BYTES: u64 = 1024 * 1024 * 1024;
/// Summed CPU at or above this percentage turns the resource segment yellow.
pub const CPU_WARN_PERCENT: f32 = 50.0;
/// Summed CPU at or above this percentage turns the resource segment red.
pub const CPU_HIGH_PERCENT: f32 = 90.0;

/// CPU exactly as the views read it: finite, non-negative, zero otherwise.
pub fn normalized_cpu(usage: &ResourceUsage) -> f32 {
    if usage.cpu_percent.is_finite() {
        usage.cpu_percent.max(0.0)
    } else {
        0.0
    }
}

/// Memory band alone. `512 MiB` is the warning edge and `1 GiB` the high edge.
pub fn memory_level(usage: &ResourceUsage) -> ResourceLevel {
    if usage.memory_bytes >= MEMORY_HIGH_BYTES {
        ResourceLevel::High
    } else if usage.memory_bytes >= MEMORY_WARN_BYTES {
        ResourceLevel::Warn
    } else {
        ResourceLevel::Normal
    }
}

/// Summed-CPU band alone. Values above 100% stay in the high band.
pub fn cpu_level(usage: &ResourceUsage) -> ResourceLevel {
    let cpu = normalized_cpu(usage);
    if cpu >= CPU_HIGH_PERCENT {
        ResourceLevel::High
    } else if cpu >= CPU_WARN_PERCENT {
        ResourceLevel::Warn
    } else {
        ResourceLevel::Normal
    }
}

/// Worst band across memory and summed CPU. Descendant count is context, not a
/// consumption signal, so it never raises the level.
pub fn resource_level(usage: &ResourceUsage) -> ResourceLevel {
    memory_level(usage).max(cpu_level(usage))
}

/// `None` keeps the terminal's default foreground for normal samples.
pub fn resource_color(level: ResourceLevel) -> Option<Color> {
    match level {
        ResourceLevel::Normal => None,
        ResourceLevel::Warn => Some(Color::Yellow),
        ResourceLevel::High => Some(Color::Red),
    }
}

/// Style for the resource segment itself; the rest of the line is untouched.
pub fn resource_style(level: ResourceLevel) -> Style {
    match resource_color(level) {
        Some(color) => Style::default().fg(color),
        None => Style::default(),
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let value = bytes as f64;
    if value < KIB {
        format!("{bytes} B")
    } else if value < KIB * KIB {
        format!("{:.1} KiB", value / KIB)
    } else {
        format!("{:.1} MiB", value / (KIB * KIB))
    }
}

/// Process-tree summary for the agents view. CPU is a sum and may exceed 100%
/// on multicore machines; that is why it is labelled, not normalised.
pub fn format_resources(usage: &ResourceUsage) -> String {
    let cpu = if usage.cpu_percent.is_finite() {
        usage.cpu_percent.max(0.0)
    } else {
        0.0
    };
    format!(
        "{} · {cpu:.1}% · {}p",
        format_bytes(usage.memory_bytes),
        usage.children
    )
}

/// Same dashboard, with the bounded `?` overlay drawn on top. The plain entry
/// point keeps its old signature for callers that do not offer help.
pub fn render_dashboard_with_help(
    frame: &mut Frame,
    area: Rect,
    dashboard: &AgentDashboard,
    help: &HelpState,
) {
    render_dashboard(frame, area, dashboard);
    if help.open {
        render_help_panel(frame, area, " Ayuda de agentes ", &agents_help_lines());
    }
}

/// Renders the sidebar, the selected agent's detail and the notice strip.
pub fn render_dashboard(frame: &mut Frame, area: Rect, dashboard: &AgentDashboard) {
    let [sidebar, rest] =
        Layout::horizontal([Constraint::Length(36), Constraint::Min(24)]).areas(area);
    let [detail, notices] =
        Layout::vertical([Constraint::Min(6), Constraint::Length(5)]).areas(rest);

    let items: Vec<ListItem> = dashboard
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let selected = index == dashboard.selected;
            let icon = if row.blocked() {
                "!"
            } else {
                state_icon(&row.state)
            };
            let style = if selected {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::REVERSED)
            } else if row.blocked() {
                Style::default().fg(Color::Yellow)
            } else {
                Style::default()
            };
            let mut head = vec![
                Span::styled(format!(" {icon} "), style),
                Span::styled(row.label.clone(), style),
            ];
            if row.delegated {
                head.push(Span::styled(
                    " [delegado]",
                    Style::default().fg(Color::Cyan),
                ));
            }
            if let ReviewStatus::Ready(view) = &row.review {
                let review_style = if selected {
                    style
                } else if view.level == Level::Alto {
                    Style::default().fg(Color::Yellow)
                } else {
                    Style::default().fg(Color::DarkGray)
                };
                head.push(Span::styled(
                    format!(" rev:{}", view.level.label()),
                    review_style,
                ));
            }
            let annotation = annotation_marker(&row.annotations);
            if !annotation.is_empty() {
                let annotation_style = if matches!(
                    &row.annotations,
                    AnnotationStatus::Ready(view) if view.high > 0
                ) {
                    Style::default().fg(Color::Yellow)
                } else {
                    Style::default().fg(Color::DarkGray)
                };
                head.push(Span::styled(annotation, annotation_style));
            }
            let trace = trace_marker(&row.trace);
            if !trace.is_empty() {
                head.push(Span::styled(trace, Style::default().fg(Color::DarkGray)));
            }
            let head = Line::from(head);
            let meta = Line::from(vec![Span::styled(
                format!(
                    "   {} · {} lines · {}",
                    row.state,
                    row.lines,
                    format_bytes(row.bytes as u64)
                ),
                Style::default().fg(Color::DarkGray),
            )]);
            ListItem::new(vec![head, meta]).style(style)
        })
        .collect();

    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Agentes ")
            .title_bottom(" up/down select · enter attach · q quit "),
    );
    frame.render_widget(list, sidebar);
    if dashboard.filter.open {
        render_search_bar(
            frame,
            sidebar,
            &dashboard.filter.input_line(dashboard.selected),
        );
    }

    let mut detail_lines = match dashboard.selected() {
        Some(row) => vec![
            Line::from(format!("id: {}", row.id)),
            Line::from(format!("command: {}", row.command)),
            Line::from(format!(
                "state: {}{}",
                row.state,
                if row.delegated {
                    " · delegado: sí"
                } else {
                    ""
                }
            )),
            Line::from(format!("flujo: {} ({})", row.workflow, row.workflow_rule)),
            Line::from(format!(
                "paso: {}{}",
                row.step.label(),
                if row.step.is_human() {
                    " (decisión humana)"
                } else {
                    ""
                }
            )),
            Line::from(format!("revisión: {}", format_review(&row.review))),
            Line::from(format!(
                "anotaciones: {}",
                format_annotations(&row.annotations)
            )),
            Line::from(format!(
                "delegación: {}",
                bound_detail(&format_trace(&row.trace), MAX_TRACE_DETAIL_CHARS)
            )),
            Line::from(vec![
                Span::raw("resources: "),
                Span::styled(
                    format_resources(&row.usage),
                    resource_style(resource_level(&row.usage)),
                ),
            ]),
            Line::from(format!(
                "pid: {}",
                row.pid.map_or("?".to_owned(), |pid| pid.to_string())
            )),
            Line::from(format!(
                "needs decision: {}",
                if row.blocked() { "yes" } else { "no" }
            )),
            Line::from(format!(
                "scrollback: {}/{} lines · {}",
                row.lines,
                row.limit,
                format_bytes(row.bytes as u64)
            )),
            Line::from(format!("alive: {}", if row.alive { "yes" } else { "no" })),
        ],
        None => vec![Line::from("No hay sesiones en el daemon.")],
    };
    if let (Some(_), Some(declared)) = (
        dashboard.selected(),
        dashboard.selected().and_then(|row| row.declared.as_ref()),
    ) {
        detail_lines.push(Line::from(declared_detail(declared)));
    }
    if let (Some(row), Some(banner)) = (dashboard.selected(), dashboard.profile.as_ref()) {
        match banner.error.as_deref() {
            Some(error) => detail_lines.push(Line::from(format!("perfil: error: {error}"))),
            None => {
                detail_lines.push(Line::from(format!(
                    "perfil: {} · panels: {} · costo: {}",
                    banner.project, banner.overrides, banner.cost
                )));
                detail_lines.push(Line::from(format!(
                    "panel: {} · activo: {}",
                    row.profile,
                    format_bytes(banner.enabled_bytes)
                )));
            }
        }
    }
    frame.render_widget(
        Paragraph::new(detail_lines)
            .block(Block::default().borders(Borders::ALL).title(" Detalle ")),
        detail,
    );

    let notice_lines: Vec<Line> = if dashboard.notices.is_empty() {
        vec![Line::from("Sin notificaciones pendientes.")]
    } else {
        dashboard
            .notices
            .iter()
            .rev()
            .take(3)
            .map(|notice| Line::from(format!("! {} necesita decision", notice.label)))
            .collect()
    };
    frame.render_widget(
        Paragraph::new(notice_lines).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Notificaciones "),
        ),
        notices,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use harpe_server::resources::ResourceUsage;
    use harpe_server::session::{Declared, DeclaredKind, DeclaredState, SessionInfo};

    fn info(state: &str, declared: Option<Declared>) -> SessionInfo {
        SessionInfo {
            id: "s1".to_owned(),
            command: vec!["opencode".to_owned()],
            alive: true,
            cols: 80,
            rows: 24,
            state: state.to_owned(),
            needs_decision: state == "WaitingPermission" || state == "Blocked",
            lines: 0,
            bytes: 0,
            limit_lines: 1000,
            pid: None,
            usage: ResourceUsage::default(),
            delegated: false,
            worktree: None,
            repo: None,
            cwd: None,
            title: None,
            declared,
        }
    }

    /// AC-10: a declared block has its own icon and shows in the detail
    /// without becoming a permission.
    #[test]
    fn blocked_has_its_own_icon_and_declared_detail() {
        assert_eq!(state_icon("Blocked"), "?");
        assert_ne!(state_icon("Blocked"), state_icon("WaitingPermission"));
        let declared = Declared {
            state: DeclaredState::Blocked,
            kind: Some(DeclaredKind::Permission),
            msg: Some("¿Permito el deploy?".to_owned()),
            at: 7,
        };
        let row = AgentRow::from_info(&info("Blocked", Some(declared.clone())));
        assert_eq!(row.declared, Some(declared.clone()));
        assert_eq!(
            declared_detail(&declared),
            "declarado: blocked · permission · ¿Permito el deploy?"
        );
        assert!(row.blocked());
        let plain = AgentRow::from_info(&info("Working", None));
        assert!(plain.declared.is_none());
        assert!(!plain.blocked());
    }

    /// AC-15: a state this build does not know is shown as it comes.
    #[test]
    fn an_unknown_state_is_shown_raw() {
        let row = AgentRow::from_info(&info("Hibernating", None));
        assert_eq!(row.state, "Hibernating");
        assert_eq!(state_icon(&row.state), ".");
    }
}

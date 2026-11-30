//! Agent sidebar: state-aware list, decision notices and bounded resources.
//!
//! Pure model and rendering live here so the dashboard can be tested with a
//! `TestBackend`; the interactive loop in `run::run_agents` only drives it.

use std::collections::HashSet;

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

/// Observable dashboard state. `blocked` is private so notices stay edge
/// triggered no matter how often the daemon is polled.
#[derive(Debug, Default)]
pub struct AgentDashboard {
    pub rows: Vec<AgentRow>,
    pub selected: usize,
    pub notices: Vec<Notice>,
    pub profile: Option<ProfileBanner>,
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
        if self.selected >= self.rows.len() {
            self.selected = self.rows.len().saturating_sub(1);
        }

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

    pub fn select_relative(&mut self, delta: isize) {
        if self.rows.is_empty() {
            self.selected = 0;
            return;
        }
        let next = self.selected as isize + delta;
        self.selected = next.clamp(0, self.rows.len() as isize - 1) as usize;
    }

    pub fn select_at(&mut self, index: usize) {
        if index < self.rows.len() {
            self.selected = index;
        }
    }

    pub fn selected(&self) -> Option<&AgentRow> {
        self.rows.get(self.selected)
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
        "Error" => "x",
        "Closed" => "-",
        _ => ".",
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

    let mut detail_lines = match dashboard.selected() {
        Some(row) => vec![
            Line::from(format!("id: {}", row.id)),
            Line::from(format!("command: {}", row.command)),
            Line::from(format!("state: {}", row.state)),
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
            Line::from(format!("resources: {}", format_resources(&row.usage))),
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

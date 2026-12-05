//! Read-only state for the web shell.
//!
//! It joins `session.list` with the project profile, the O3 review binding, the
//! saved layout, a bounded git summary and the routing suggestion. Nothing here
//! writes, executes a step or exposes paths. The inbox keeps only the three
//! reasons that need a person (`permiso`, `error`, `cerrado`); queues and last
//! lines are mux state and stay out of the web.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use harpe_profile::ProfileConfig;
use harpe_server::session::SessionInfo;
use harpe_workflow::WorkflowInputs;
use serde::Serialize;

use crate::agents;
use crate::commands;
use crate::layout_store;
use crate::providers::Providers;
use crate::review::{panel_repo, PanelReview, ReviewStatus};
use crate::workflow::{bind_receipt, filter_for_plan, observe_with_status};

use super::diff::{self, PanelDiff};
use super::routing::{self, SizeCache};

/// Root schema of `/api/state`.
pub const SCHEMA: &str = "harpe-web/v1";
pub const MAX_SESSIONS: usize = 50;
pub const MAX_BYTES: usize = 128 * 1024;
const MAX_ERROR_CHARS: usize = 120;
/// Sections may start until this point; after it they are omitted.
pub const SECTION_DEADLINE_MS: u64 = 700;
/// The whole budget; exceeding it marks the response partial.
pub const TOTAL_DEADLINE_MS: u64 = 900;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Daemon {
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Resources {
    pub memory_bytes: u64,
    pub cpu_percent: f32,
    pub children: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Flow {
    pub state: String,
    pub rule: String,
    pub next: String,
    pub ack: bool,
    /// False when `workflow.json` stopped requiring the explicit ack.
    pub ack_required: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Session {
    pub id: String,
    pub id8: String,
    pub label: String,
    pub alive: bool,
    pub state: String,
    pub needs_decision: bool,
    pub delegated: bool,
    pub resources: Resources,
    pub flow: Option<Flow>,
    pub diff: Option<diff::Summary>,
    pub routing: Option<routing::View>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tab {
    pub name: String,
    pub sessions: Vec<Session>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Workspace {
    pub name: String,
    pub tabs: Vec<Tab>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InboxItem {
    pub id: String,
    pub id8: String,
    pub label: String,
    pub reasons: Vec<String>,
    pub workspace: Option<String>,
    pub tab: Option<String>,
    /// Milliseconds in the current condition; `null` on the first observation.
    pub age_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VariableView {
    pub name: String,
    pub required: bool,
    pub default: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CommandView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub variables: Vec<VariableView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct State {
    pub schema: String,
    pub binary: String,
    pub daemon: Daemon,
    pub generated_at: u64,
    pub truncated: bool,
    pub partial: bool,
    pub partial_reason: Option<String>,
    pub workspaces: Vec<Workspace>,
    pub loose: Vec<Session>,
    pub inbox: Vec<InboxItem>,
    pub commands: Vec<CommandView>,
    pub commands_error: Option<String>,
    pub config: Vec<super::config::Summary>,
    /// Bounded reason when `workflow.json` was rejected; the default config is
    /// used instead.
    pub workflow_error: Option<String>,
    pub pending: usize,
}

/// Budget for the optional sections. Tests may construct it with a past start
/// to assert that a section is omitted without sleeping.
#[derive(Debug, Clone, Copy)]
pub struct Deadline {
    start: Instant,
}

impl Deadline {
    pub fn now() -> Self {
        Self {
            start: Instant::now(),
        }
    }

    pub fn from(start: Instant) -> Self {
        Self { start }
    }

    pub fn can_start(&self) -> bool {
        self.start.elapsed() < Duration::from_millis(SECTION_DEADLINE_MS)
    }

    pub fn expired(&self) -> bool {
        self.start.elapsed() >= Duration::from_millis(TOTAL_DEADLINE_MS)
    }
}

fn bounded(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if flat.chars().count() <= MAX_ERROR_CHARS {
        return flat;
    }
    let mut short: String = flat.chars().take(MAX_ERROR_CHARS - 1).collect();
    short.push('…');
    short
}

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

fn safe_label(info: &SessionInfo) -> String {
    let raw = agents::label(&info.command, &info.id);
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let clean: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .take(32)
        .collect();
    if clean.is_empty() {
        info.id.chars().take(8).collect()
    } else {
        clean
    }
}

#[allow(clippy::too_many_arguments)]
fn flow_for(
    info: &SessionInfo,
    dir: &Path,
    cwd: &Path,
    config: &ProfileConfig,
    workflow: &harpe_workflow::Config,
    base: &WorkflowInputs,
    reviews: &mut PanelReview,
    now: Instant,
) -> (Flow, Option<harpe_review::Level>) {
    let plan = config.plan(Some(info.id.as_str()));
    let mut inputs = filter_for_plan(base, &plan);
    inputs.agent_state = info.state.clone();
    inputs.review_on = plan.review_required;
    inputs.ack_required = workflow.gates.ack_required;
    let mut level = None;
    if plan.review_required {
        if let Some(repo) = panel_repo(Some(info), cwd) {
            if let ReviewStatus::Ready(view) = reviews.current(&repo, dir, now, true) {
                inputs.current_candidate = Some(view.candidate.clone());
                bind_receipt(&mut inputs, dir, &view.candidate);
                inputs.ack = harpe_review::rdd::read_ack(dir, &view.candidate).is_some();
                level = Some(view.level);
            }
        }
    }
    let step = harpe_workflow::next_with(&inputs, workflow);
    (
        Flow {
            state: step.state.to_string(),
            rule: step.rule.to_owned(),
            next: step.label.clone(),
            ack: inputs.ack,
            ack_required: workflow.gates.ack_required,
        },
        level,
    )
}

fn place_map(
    dir: &Path,
    live: &HashSet<String>,
) -> (
    HashMap<String, (String, String)>,
    Option<crate::workspaces::Workspaces>,
) {
    let mut places = HashMap::new();
    let Ok(Some(file)) = layout_store::load(dir) else {
        return (places, None);
    };
    let Ok(mut tree) = layout_store::restore(&file) else {
        return (places, None);
    };
    layout_store::retain_live(&mut tree, live);
    for workspace in &tree.workspaces {
        for tab in &workspace.tabs {
            for pane in &tab.state.panes {
                places.insert(pane.id.clone(), (workspace.name.clone(), tab.name.clone()));
            }
        }
    }
    (places, Some(tree))
}

fn reasons_for(session: &Session) -> Vec<String> {
    let mut reasons = Vec::new();
    if session.needs_decision || session.state == "WaitingPermission" {
        reasons.push("permiso".to_owned());
    }
    if session.state == "Error" {
        reasons.push("error".to_owned());
    }
    if session.state == "Closed" && session.delegated {
        reasons.push("cerrado".to_owned());
    }
    reasons
}

fn clear_routing(state: &mut State) -> bool {
    for session in state.loose.iter_mut().rev() {
        if session.routing.take().is_some() {
            return true;
        }
    }
    for workspace in state.workspaces.iter_mut().rev() {
        for tab in workspace.tabs.iter_mut().rev() {
            for session in tab.sessions.iter_mut().rev() {
                if session.routing.take().is_some() {
                    return true;
                }
            }
        }
    }
    false
}

fn clear_diff(state: &mut State) -> bool {
    for session in state.loose.iter_mut().rev() {
        if session.diff.take().is_some() {
            return true;
        }
    }
    for workspace in state.workspaces.iter_mut().rev() {
        for tab in workspace.tabs.iter_mut().rev() {
            for session in tab.sessions.iter_mut().rev() {
                if session.diff.take().is_some() {
                    return true;
                }
            }
        }
    }
    false
}

/// Condition ages for the inbox: one entry per live session. A change in
/// `state|needs_decision` resets the clock; the first observation has no age.
#[derive(Debug, Default)]
pub struct Ages {
    seen: HashMap<String, (String, Instant)>,
}

impl Ages {
    pub fn observe(
        &mut self,
        sessions: &[&SessionInfo],
        now: Instant,
    ) -> HashMap<String, Option<u64>> {
        let live: HashSet<&str> = sessions
            .iter()
            .filter(|info| info.alive)
            .map(|info| info.id.as_str())
            .collect();
        self.seen.retain(|id, _| live.contains(id.as_str()));
        let mut ages = HashMap::new();
        for info in sessions {
            if !info.alive {
                continue;
            }
            let condition = format!("{}|{}", info.state, info.needs_decision);
            match self.seen.get(&info.id) {
                Some((stored, since)) if stored == &condition => {
                    ages.insert(
                        info.id.clone(),
                        Some(now.saturating_duration_since(*since).as_millis() as u64),
                    );
                }
                _ => {
                    self.seen.insert(info.id.clone(), (condition, now));
                    ages.insert(info.id.clone(), None);
                }
            }
        }
        ages
    }
}

/// Caches shared by every request: review, diff, routing size and inbox ages.
#[derive(Default)]
pub struct Caches {
    pub reviews: PanelReview,
    pub diffs: PanelDiff,
    pub sizes: SizeCache,
    pub ages: Ages,
}

/// Build the JSON-ready state. `daemon_error` is bounded here.
#[allow(clippy::too_many_arguments)]
pub fn build(
    dir: &Path,
    cwd: &Path,
    sessions: &[SessionInfo],
    daemon_error: Option<String>,
    caches: &mut Caches,
    now: Instant,
) -> State {
    build_with(
        dir,
        cwd,
        sessions,
        daemon_error,
        caches,
        now,
        Deadline::now(),
    )
}

/// Same as `build`, with an explicit deadline for tests.
#[allow(clippy::too_many_arguments)]
pub fn build_with(
    dir: &Path,
    cwd: &Path,
    sessions: &[SessionInfo],
    daemon_error: Option<String>,
    caches: &mut Caches,
    now: Instant,
    deadline: Deadline,
) -> State {
    let config = ProfileConfig::load(dir).unwrap_or_default();
    let (workflow, workflow_error) = harpe_workflow::Config::load(dir);
    let (base, _) = observe_with_status(dir);
    let providers = crate::providers::load(dir).unwrap_or_else(|_| Providers::empty());
    let truncated = sessions.len() > MAX_SESSIONS;
    let listed: Vec<&SessionInfo> = sessions.iter().take(MAX_SESSIONS).collect();
    let live: HashSet<String> = sessions
        .iter()
        .filter(|info| info.alive)
        .map(|info| info.id.clone())
        .collect();
    let (places, layout_tree) = place_map(dir, &live);
    let ages = caches.ages.observe(&listed, now);

    let mut partial = false;
    let mut partial_reason = None;
    let mut views: Vec<Session> = Vec::new();
    for info in &listed {
        let (flow, level) = flow_for(
            info,
            dir,
            cwd,
            &config,
            &workflow,
            &base,
            &mut caches.reviews,
            now,
        );
        let worktree = info.worktree.as_deref();
        let repo = panel_repo(Some(info), cwd);
        let diff = if deadline.can_start() {
            repo.as_deref().map(|repo| caches.diffs.current(repo, now))
        } else {
            partial = true;
            partial_reason = Some("tiempo".to_owned());
            None
        };
        let routing = if deadline.can_start() {
            Some(routing::view(
                dir,
                worktree,
                level,
                &providers,
                &info.id,
                now,
                &mut caches.sizes,
            ))
        } else {
            partial = true;
            partial_reason = Some("tiempo".to_owned());
            None
        };
        views.push(Session {
            id: info.id.clone(),
            id8: info.id.chars().take(8).collect(),
            label: safe_label(info),
            alive: info.alive,
            state: info.state.clone(),
            needs_decision: info.needs_decision,
            delegated: info.delegated,
            resources: Resources {
                memory_bytes: info.usage.memory_bytes,
                cpu_percent: info.usage.cpu_percent,
                children: info.usage.children,
            },
            flow: Some(flow),
            diff,
            routing,
        });
    }
    if deadline.expired() && !partial {
        partial = true;
        partial_reason = Some("tiempo".to_owned());
    }

    let mut used: HashSet<String> = HashSet::new();
    let mut workspaces = Vec::new();
    if let Some(tree) = layout_tree {
        for workspace in tree.workspaces {
            let mut tabs = Vec::new();
            for tab in workspace.tabs {
                let mut in_tab = Vec::new();
                for pane in &tab.state.panes {
                    if let Some(index) = views
                        .iter()
                        .position(|session| session.id == pane.id && !used.contains(&pane.id))
                    {
                        used.insert(pane.id.clone());
                        in_tab.push(views[index].clone());
                    }
                }
                if !in_tab.is_empty() {
                    tabs.push(Tab {
                        name: tab.name,
                        sessions: in_tab,
                    });
                }
            }
            if !tabs.is_empty() {
                workspaces.push(Workspace {
                    name: workspace.name,
                    tabs,
                });
            }
        }
    }
    let loose: Vec<Session> = views
        .drain(..)
        .filter(|session| !used.contains(&session.id))
        .collect();

    let inbox: Vec<InboxItem> = loose
        .iter()
        .chain(
            workspaces
                .iter()
                .flat_map(|workspace| &workspace.tabs)
                .flat_map(|tab| &tab.sessions),
        )
        .filter_map(|session| {
            let reasons = reasons_for(session);
            if reasons.is_empty() {
                return None;
            }
            let place = places.get(&session.id);
            Some(InboxItem {
                id: session.id.clone(),
                id8: session.id8.clone(),
                label: session.label.clone(),
                reasons,
                workspace: place.map(|(workspace, _)| workspace.clone()),
                tab: place.map(|(_, tab)| tab.clone()),
                age_ms: ages.get(&session.id).copied().flatten(),
            })
        })
        .collect();
    let pending = inbox.len();
    let (command_views, commands_error) = match commands::load(dir) {
        Ok(doc) => (
            doc.commands
                .into_iter()
                .map(|command| CommandView {
                    id: command.id,
                    name: command.name,
                    description: command.description,
                    variables: command
                        .variables
                        .into_iter()
                        .map(|variable| VariableView {
                            name: variable.name,
                            required: variable.required,
                            default: variable.default,
                        })
                        .collect(),
                })
                .collect(),
            None,
        ),
        Err(error) => (Vec::new(), Some(bounded(&format!("{error:#}")))),
    };

    let mut state = State {
        schema: SCHEMA.to_owned(),
        binary: env!("CARGO_PKG_VERSION").to_owned(),
        daemon: Daemon {
            ok: daemon_error.is_none(),
            error: daemon_error.map(|error| bounded(&error)),
        },
        generated_at: epoch_ms(),
        truncated,
        partial,
        partial_reason,
        workspaces,
        loose,
        inbox,
        commands: command_views,
        commands_error,
        config: super::config::statuses(dir),
        workflow_error: workflow_error.map(|error| bounded(&error)),
        pending,
    };
    while serde_json::to_vec(&state).map_or(0, |bytes| bytes.len()) > MAX_BYTES {
        if !clear_routing(&mut state) && !clear_diff(&mut state) {
            break;
        }
        state.partial = true;
        state.partial_reason = Some("tope".to_owned());
    }
    state
}

#[cfg(test)]
mod tests;

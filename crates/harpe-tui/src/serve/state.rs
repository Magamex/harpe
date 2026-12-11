//! Read-only state for the web shell.
//!
//! It joins `session.list` with the project profile, the O3 review binding, the
//! saved layout, a bounded git summary and the routing suggestion. Nothing here
//! writes, executes a step or exposes paths. The inbox keeps only the reasons
//! that need a person (`permiso`, `error`, `acuse`, `cerrado`); queues and last
//! lines are mux state and stay out of the web.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use harpe_profile::ProfileConfig;
use harpe_server::session::{Declared, SessionInfo};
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
    /// Full SHA-256 of the review candidate, when the review is on and ready.
    pub candidate: Option<String>,
    /// True when `.harpe/reviews/<candidate>.json` already exists: the row
    /// offers `acusar` instead of `congelar`.
    pub frozen: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Session {
    pub id: String,
    pub id8: String,
    pub label: String,
    /// Server-derived name; `None` with an older daemon or for delegates.
    pub title: Option<String>,
    pub alive: bool,
    /// Project id when this run knows it: the map of what the page created, or
    /// the `repo` of a delegated panel. `None` means "no data", never a guess.
    pub project: Option<String>,
    pub state: String,
    pub needs_decision: bool,
    /// Status the program declared through OSC 7501, if any.
    pub declared: Option<Declared>,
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
    /// Task index from `.harpe/tasks`, oldest first, bounded to 50.
    pub tasks: Vec<super::tasks::TaskRow>,
    /// True when there were more than 50 task files.
    pub tasks_truncated: bool,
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

pub(crate) fn safe_label(info: &SessionInfo) -> String {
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

/// The name shown to a person: the daemon's `title` when it is sane, cleaned
/// again here because it ends in a browser. `None` means "use the label".
pub fn safe_title(raw: Option<&str>) -> Option<String> {
    crate::serve::home::normalize_title(raw?)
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
    let mut candidate = None;
    let mut frozen = false;
    if plan.review_required {
        if let Some(repo) = panel_repo(Some(info), cwd) {
            if let ReviewStatus::Ready(view) = reviews.current(&repo, dir, now, true) {
                candidate = Some(view.candidate.clone());
                frozen = harpe_review::rdd::read_freeze(dir, &view.candidate).is_ok();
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
            candidate,
            frozen,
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

/// The declaration is untrusted text, even when it comes from the daemon: the
/// web never renders controls, whatever a stray report carried.
fn safe_declared(declared: Option<&Declared>) -> Option<Declared> {
    declared.cloned().map(|mut value| {
        if let Some(msg) = value.msg.take() {
            let clean: String = msg
                .chars()
                .map(|ch| if ch.is_control() { ' ' } else { ch })
                .collect();
            let text = clean.trim();
            value.msg = (!text.is_empty()).then(|| text.chars().take(120).collect());
        }
        value
    })
}

fn reasons_for(session: &Session) -> Vec<String> {
    let mut reasons = Vec::new();
    // `permiso` is the plugin's permission prompt; a declared `blocked` is its
    // own reason and never doubles as a permission.
    if session.state == "WaitingPermission" {
        reasons.push("permiso".to_owned());
    }
    if session.state == "Blocked" {
        reasons.push("bloqueo".to_owned());
    }
    if session.state == "Error" {
        reasons.push("error".to_owned());
    }
    // RDD: a candidate waiting for the explicit ack is work for a person.
    if session
        .flow
        .as_ref()
        .is_some_and(|flow| flow.rule == "ack-required")
    {
        reasons.push("acuse".to_owned());
    }
    if session.state == "Closed" && session.delegated {
        reasons.push("cerrado".to_owned());
    }
    reasons
}

/// Inbox priority: permission, a declared block, an error, an ack, cleanup.
fn reason_priority(reasons: &[String]) -> usize {
    match reasons.first().map(String::as_str) {
        Some("permiso") => 0,
        Some("bloqueo") => 1,
        Some("error") => 2,
        Some("acuse") => 3,
        Some("cerrado") => 4,
        _ => 5,
    }
}

/// One row per session: priority first, then the oldest condition, then id.
fn sort_inbox(inbox: &mut [InboxItem]) {
    inbox.sort_by(|left, right| {
        reason_priority(&left.reasons)
            .cmp(&reason_priority(&right.reasons))
            .then_with(|| right.age_ms.unwrap_or(0).cmp(&left.age_ms.unwrap_or(0)))
            .then_with(|| left.id.cmp(&right.id))
    });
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

/// Condition ages for the inbox: one entry per live session. The key includes
/// the state, the decision flag, the workflow rule and the ack, so a new reason
/// (an `acuse`) does not inherit the age of the previous condition.
#[derive(Debug, Default)]
pub struct Ages {
    seen: HashMap<String, (String, Instant)>,
}

impl Ages {
    pub fn observe(&mut self, views: &[&Session], now: Instant) -> HashMap<String, Option<u64>> {
        let live: HashSet<&str> = views
            .iter()
            .filter(|view| view.alive)
            .map(|view| view.id.as_str())
            .collect();
        self.seen.retain(|id, _| live.contains(id.as_str()));
        let mut ages = HashMap::new();
        for view in views {
            if !view.alive {
                continue;
            }
            let flow = view.flow.as_ref();
            let condition = format!(
                "{}|{}|{}|{}",
                view.state,
                view.needs_decision,
                flow.map(|flow| flow.rule.as_str()).unwrap_or(""),
                flow.map(|flow| flow.ack).unwrap_or(false),
            );
            match self.seen.get(&view.id) {
                Some((stored, since)) if stored == &condition => {
                    ages.insert(
                        view.id.clone(),
                        Some(now.saturating_duration_since(*since).as_millis() as u64),
                    );
                }
                _ => {
                    self.seen.insert(view.id.clone(), (condition, now));
                    ages.insert(view.id.clone(), None);
                }
            }
        }
        ages
    }
}

/// Caches shared by every request: review, diff, routing size, inbox ages and
/// the task index.
#[derive(Default)]
pub struct Caches {
    pub reviews: PanelReview,
    pub diffs: PanelDiff,
    pub sizes: SizeCache,
    pub ages: Ages,
    pub tasks: super::tasks::TaskCache,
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

/// Who knows the project of a session. The daemon does not publish a human
/// session's cwd, so this run only knows what the page created (`created`) and,
/// for delegated panels, the declared repository (`repo`).
#[derive(Debug, Default)]
pub struct Attribution {
    created: HashMap<String, String>,
    /// Canonical root of each project of the run, with its stable id.
    projects: Vec<(PathBuf, String)>,
}

impl Attribution {
    pub fn new(
        created: HashMap<String, String>,
        projects: &[crate::serve::projects::Project],
    ) -> Self {
        let projects = projects
            .iter()
            .map(|project| {
                let root =
                    std::fs::canonicalize(&project.root).unwrap_or_else(|_| project.root.clone());
                (root, project.id.clone())
            })
            .collect();
        Self { created, projects }
    }

    /// Who owns a session: what this run created (older daemons and removed
    /// roots), then the daemon's `cwd`, then a delegated panel's `repo`.
    /// Only the project id leaves this module; the path never reaches the page.
    pub fn project_for(&self, info: &SessionInfo) -> Option<String> {
        if let Some(project) = self.created.get(&info.id) {
            return Some(project.clone());
        }
        if let Some(cwd) = info.cwd.as_deref() {
            // A relative cwd was resolved by the daemon against its own
            // directory; canonicalizing it here would be guessing.
            if cwd.is_absolute() {
                if let Some(project) = self.containing(cwd) {
                    return Some(project);
                }
            }
        }
        let repo = info.repo.as_deref()?;
        self.containing(repo)
    }

    /// Canonical root of a project of this run: the read-only diff reads it,
    /// never the page.
    pub fn root_of(&self, project: &str) -> Option<PathBuf> {
        self.projects
            .iter()
            .find(|(_, id)| id == project)
            .map(|(root, _)| root.clone())
    }

    /// The most specific project root that contains `path`, by components:
    /// `C:\repo\sub` wins over `C:\repo`, and `C:\repo2` is not inside
    /// `C:\repo`.
    fn containing(&self, path: &Path) -> Option<String> {
        let canonical = std::fs::canonicalize(path).ok()?;
        self.projects
            .iter()
            .filter(|(root, _)| canonical.starts_with(root))
            .max_by_key(|(root, _)| root.components().count())
            .map(|(_, id)| id.clone())
    }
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
    build_with_attribution(
        dir,
        cwd,
        sessions,
        daemon_error,
        &Attribution::default(),
        caches,
        now,
        deadline,
    )
}

/// `build_with` plus what this run knows about the project of each session.
#[allow(clippy::too_many_arguments)]
pub fn build_with_attribution(
    dir: &Path,
    cwd: &Path,
    sessions: &[SessionInfo],
    daemon_error: Option<String>,
    attribution: &Attribution,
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
            title: safe_title(info.title.as_deref()),
            alive: info.alive,
            project: attribution.project_for(info),
            state: info.state.clone(),
            needs_decision: info.needs_decision,
            declared: safe_declared(info.declared.as_ref()),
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
    let ages = caches
        .ages
        .observe(&views.iter().collect::<Vec<&Session>>(), now);
    // Tasks are files: they are listed even when the daemon is down, and a
    // broken one is skipped with a bounded reason instead of failing the JSON.
    let links = super::tasks::link_map(&views);
    let (task_rows, tasks_truncated, tasks_error) =
        super::tasks::list(&mut caches.tasks, dir, now, &links);
    if let Some(error) = tasks_error {
        if partial_reason.is_none() {
            partial = true;
            partial_reason = Some(error);
        }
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

    let mut inbox: Vec<InboxItem> = loose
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
    sort_inbox(&mut inbox);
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
        tasks: task_rows,
        tasks_truncated,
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

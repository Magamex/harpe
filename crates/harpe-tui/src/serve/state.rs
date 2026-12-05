//! Read-only state for the web shell.
//!
//! It joins `session.list` with the project profile, the O3 review binding and
//! the saved layout. Nothing here writes, executes a step or exposes paths.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use harpe_profile::ProfileConfig;
use harpe_server::session::SessionInfo;
use harpe_workflow::WorkflowInputs;
use serde::Serialize;

use crate::agents;
use crate::layout_store;
use crate::review::{panel_repo, PanelReview, ReviewStatus};
use crate::workflow::{bind_receipt, filter_for_plan, observe_with_status};

/// Root schema of `/api/state`.
pub const SCHEMA: &str = "harpe-web/v1";
pub const MAX_SESSIONS: usize = 50;
pub const MAX_BYTES: usize = 128 * 1024;
const MAX_ERROR_CHARS: usize = 120;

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
pub struct State {
    pub schema: String,
    pub binary: String,
    pub daemon: Daemon,
    pub generated_at: u64,
    pub truncated: bool,
    pub workspaces: Vec<Workspace>,
    pub loose: Vec<Session>,
    pub pending: usize,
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

fn flow_for(
    info: &SessionInfo,
    dir: &Path,
    cwd: &Path,
    config: &ProfileConfig,
    base: &WorkflowInputs,
    reviews: &mut PanelReview,
    now: Instant,
) -> Flow {
    let plan = config.plan(Some(info.id.as_str()));
    let mut inputs = filter_for_plan(base, &plan);
    inputs.agent_state = info.state.clone();
    inputs.review_on = plan.review_required;
    if plan.review_required {
        if let Some(repo) = panel_repo(Some(info), cwd) {
            if let ReviewStatus::Ready(view) = reviews.current(&repo, dir, now, true) {
                inputs.current_candidate = Some(view.candidate.clone());
                bind_receipt(&mut inputs, dir, &view.candidate);
                inputs.ack = harpe_review::rdd::read_ack(dir, &view.candidate).is_some();
            }
        }
    }
    let step = harpe_workflow::next(&inputs);
    Flow {
        state: step.state.to_string(),
        rule: step.rule.to_owned(),
        next: step.label.to_owned(),
        ack: inputs.ack,
    }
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

fn view(
    info: &SessionInfo,
    dir: &Path,
    cwd: &Path,
    config: &ProfileConfig,
    base: &WorkflowInputs,
    reviews: &mut PanelReview,
    now: Instant,
) -> Session {
    Session {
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
        flow: Some(flow_for(info, dir, cwd, config, base, reviews, now)),
    }
}

/// Build the JSON-ready state. `daemon_error` is already bounded by the caller.
#[allow(clippy::too_many_arguments)]
pub fn build(
    dir: &Path,
    cwd: &Path,
    sessions: &[SessionInfo],
    daemon_error: Option<String>,
    reviews: &mut PanelReview,
    now: Instant,
) -> State {
    let config = ProfileConfig::load(dir).unwrap_or_default();
    let (base, _) = observe_with_status(dir);
    let truncated = sessions.len() > MAX_SESSIONS;
    let listed: Vec<&SessionInfo> = sessions.iter().take(MAX_SESSIONS).collect();

    let mut views: Vec<Session> = listed
        .iter()
        .map(|info| view(info, dir, cwd, &config, &base, reviews, now))
        .collect();
    let pending = views
        .iter()
        .filter(|session| session.needs_decision)
        .count();

    let live: HashSet<String> = sessions
        .iter()
        .filter(|info| info.alive)
        .map(|info| info.id.clone())
        .collect();
    let mut used: HashSet<String> = HashSet::new();
    let mut workspaces = Vec::new();
    if let Ok(Some(file)) = layout_store::load(dir) {
        if let Ok(mut tree) = layout_store::restore(&file) {
            layout_store::retain_live(&mut tree, &live);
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
    }
    let loose: Vec<Session> = views
        .drain(..)
        .filter(|session| !used.contains(&session.id))
        .collect();

    let mut state = State {
        schema: SCHEMA.to_owned(),
        binary: env!("CARGO_PKG_VERSION").to_owned(),
        daemon: Daemon {
            ok: daemon_error.is_none(),
            error: daemon_error.map(|error| bounded(&error)),
        },
        generated_at: epoch_ms(),
        truncated,
        workspaces,
        loose,
        pending,
    };
    while serde_json::to_vec(&state).map_or(0, |bytes| bytes.len()) > MAX_BYTES {
        state.truncated = true;
        if state.loose.pop().is_some() {
            continue;
        }
        let mut popped = false;
        for workspace in state.workspaces.iter_mut().rev() {
            for tab in workspace.tabs.iter_mut().rev() {
                if tab.sessions.pop().is_some() {
                    popped = true;
                    break;
                }
            }
            if popped {
                break;
            }
        }
        if !popped {
            break;
        }
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use harpe_server::resources::ResourceUsage;
    use std::fs;
    use std::path::PathBuf;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "harpe-serve-state-{label}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("temp");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn session(id: &str, state: &str, alive: bool) -> SessionInfo {
        SessionInfo {
            id: id.to_owned(),
            command: vec!["C:/tools/opencode".to_owned(), "--flag".to_owned()],
            alive,
            cols: 120,
            rows: 40,
            state: state.to_owned(),
            needs_decision: state == "WaitingPermission",
            lines: 3,
            bytes: 30,
            limit_lines: 10_000,
            pid: Some(1),
            usage: ResourceUsage {
                memory_bytes: 10,
                cpu_percent: 1.5,
                children: 0,
            },
            delegated: false,
            worktree: None,
            repo: None,
        }
    }

    #[test]
    fn state_has_the_declared_shape_without_paths_or_commands() {
        let dir = TempDir::new("shape");
        let state = super::build(
            &dir.path,
            &dir.path,
            &[session("3f9a1c02-aaaa", "Working", true)],
            None,
            &mut PanelReview::default(),
            Instant::now(),
        );
        assert_eq!(state.schema, SCHEMA);
        assert!(!state.binary.is_empty());
        assert!(state.daemon.ok);
        assert_eq!(state.pending, 0);
        assert_eq!(state.loose.len(), 1);
        let view = &state.loose[0];
        assert_eq!(view.id8, "3f9a1c02");
        assert_eq!(view.label, "opencode");
        assert_eq!(view.resources.memory_bytes, 10);
        assert!(view.flow.is_some());

        let json = serde_json::to_string(&state).expect("json");
        for forbidden in ["worktree", "repo", "command", "C:/tools", "snapshot"] {
            assert!(!json.contains(forbidden), "{forbidden}: {json}");
        }
    }

    #[test]
    fn a_missing_daemon_is_data_not_an_error() {
        let dir = TempDir::new("daemon");
        let state = super::build(
            &dir.path,
            &dir.path,
            &[],
            Some("cannot reach daemon at pipe".to_owned()),
            &mut PanelReview::default(),
            Instant::now(),
        );
        assert!(!state.daemon.ok);
        assert_eq!(
            state.daemon.error.as_deref(),
            Some("cannot reach daemon at pipe")
        );
        assert!(state.loose.is_empty());
        assert_eq!(state.schema, SCHEMA);
    }

    #[test]
    fn a_saved_layout_groups_live_sessions_and_leaves_others_loose() {
        let dir = TempDir::new("layout");
        fs::write(
            dir.path.join("mux-layout.json"),
            r#"{
                "schema": "harpe-mux-layout/v1",
                "active": 0,
                "workspaces": [{
                    "name": "proyecto",
                    "active": 0,
                    "tabs": [{
                        "name": "uno",
                        "ids": ["live-one", "dead"],
                        "focused": 0,
                        "layout": "tiled"
                    }]
                }]
            }"#,
        )
        .expect("layout");
        let state = super::build(
            &dir.path,
            &dir.path,
            &[
                session("live-one", "Working", true),
                session("dead", "Closed", false),
                session("loose-one", "Done", true),
            ],
            None,
            &mut PanelReview::default(),
            Instant::now(),
        );
        assert_eq!(state.workspaces.len(), 1);
        assert_eq!(state.workspaces[0].name, "proyecto");
        assert_eq!(state.workspaces[0].tabs[0].name, "uno");
        assert_eq!(state.workspaces[0].tabs[0].sessions[0].id, "live-one");
        let loose: Vec<&str> = state.loose.iter().map(|row| row.id.as_str()).collect();
        assert!(loose.contains(&"dead"), "{loose:?}");
        assert!(loose.contains(&"loose-one"), "{loose:?}");
    }

    #[test]
    fn without_a_layout_everything_is_loose() {
        let dir = TempDir::new("nole");
        let state = super::build(
            &dir.path,
            &dir.path,
            &[session("a", "Working", true), session("b", "Working", true)],
            None,
            &mut PanelReview::default(),
            Instant::now(),
        );
        assert!(state.workspaces.is_empty());
        assert_eq!(state.loose.len(), 2);
    }

    #[test]
    fn fifty_sessions_fit_and_more_are_marked_truncated() {
        let dir = TempDir::new("limit");
        let sessions: Vec<SessionInfo> = (0..51)
            .map(|index| session(&format!("s{index:02}"), "Working", true))
            .collect();
        let state = super::build(
            &dir.path,
            &dir.path,
            &sessions,
            None,
            &mut PanelReview::default(),
            Instant::now(),
        );
        assert!(state.truncated);
        assert_eq!(state.loose.len(), 50);
        assert!(serde_json::to_vec(&state).expect("json").len() < MAX_BYTES);
    }

    #[test]
    fn a_waiting_permission_counts_as_pending() {
        let dir = TempDir::new("pending");
        let state = super::build(
            &dir.path,
            &dir.path,
            &[session("a", "WaitingPermission", true)],
            None,
            &mut PanelReview::default(),
            Instant::now(),
        );
        assert_eq!(state.pending, 1);
    }
}

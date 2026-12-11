//! Pending-work inbox across every workspace and tab.
//!
//! The rows are derived only from the last polled `SessionInfo`, the already
//! filtered workflow steps and the local queues. Nothing is persisted and the
//! inbox never polls by itself or talks to the daemon.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use harpe_server::session::SessionInfo;
use harpe_workflow::{NextKind, NextStep};

use crate::activity::{format_age, Activity};
use crate::agents::label as agent_label;
use crate::queue::Queue;
use crate::workspaces::Workspaces;

/// Rows shown before the `+N más` footer.
pub const MAX_ROWS: usize = 12;
pub const EMPTY_TEXT: &str = "nada pendiente";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    Permission,
    /// The program declared it cannot continue until a person acts.
    Blocked,
    Error,
    Queued {
        count: usize,
        waiting: bool,
    },
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboxRow {
    pub id: String,
    pub label: String,
    pub place: String,
    pub reasons: Vec<Reason>,
    pub age: Option<Duration>,
    pub output_age: Option<Duration>,
    pub last: Option<String>,
}

/// Text of one reason. Queued work says `(espera)` until the panel is `Done`.
pub fn reason_text(reason: &Reason) -> String {
    match reason {
        Reason::Permission => "permiso".to_owned(),
        Reason::Blocked => "bloqueo".to_owned(),
        Reason::Error => "error".to_owned(),
        Reason::Queued { count, waiting } if *waiting => {
            format!("{count} en cola (espera)")
        }
        Reason::Queued { count, .. } => format!("{count} en cola"),
        Reason::Closed => "cerrado".to_owned(),
    }
}

impl InboxRow {
    pub fn summary(&self) -> String {
        self.reasons
            .iter()
            .map(reason_text)
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// Exact overlay row: reasons, label and `workspace/tab`.
    pub fn line(&self) -> String {
        format!("{} · {} · {}", self.summary(), self.label, self.place)
    }
}

/// Footer suffix when more rows exist than the panel can show.
pub fn footer(extra: usize) -> String {
    if extra == 0 {
        String::new()
    } else {
        format!("+{extra} más")
    }
}

/// One rendered row: the normal line clipped first, then a five-column age at
/// the right. The age is never the part that gets clipped at normal widths.
pub fn row_text(row: &InboxRow, width: u16) -> String {
    let width = usize::from(width);
    let age = row.age.map(format_age).unwrap_or_else(|| "   —".to_owned());
    let age_width = 5usize;
    let base_width = width.saturating_sub(age_width);
    let base = crate::diff_overlay::fit_diff(&row.line(), base_width as u16);
    let padding = base_width.saturating_sub(base.chars().count()) + 1;
    format!("{base}{}{age}", " ".repeat(padding))
}

fn rank(row: &InboxRow) -> u8 {
    row.reasons
        .iter()
        .map(|reason| match reason {
            Reason::Permission => 0,
            Reason::Blocked => 1,
            Reason::Error => 2,
            Reason::Queued { .. } => 3,
            Reason::Closed => 4,
        })
        .min()
        .unwrap_or(5)
}

/// Walk the whole tree, including hidden tabs and workspaces, and keep only
/// panels with a pending reason. Ties follow workspace, tab, position and id.
pub fn collect(
    tree: &Workspaces,
    infos: &HashMap<String, SessionInfo>,
    steps: &HashMap<String, NextStep>,
    queues: &HashMap<String, Queue>,
    activity: &Activity,
    now: Instant,
) -> Vec<InboxRow> {
    let mut rows: Vec<(u8, Option<Duration>, usize, usize, usize, InboxRow)> = Vec::new();
    for (workspace_index, workspace) in tree.workspaces.iter().enumerate() {
        for (tab_index, tab) in workspace.tabs.iter().enumerate() {
            for (pane_index, pane) in tab.state.panes.iter().enumerate() {
                let info = infos.get(&pane.id);
                let state = info.map(|info| info.state.as_str()).unwrap_or_default();
                let queued = queues.get(&pane.id).map_or(0, Queue::len);
                let mut reasons = Vec::new();
                let decide = steps
                    .get(&pane.id)
                    .is_some_and(|step| step.kind == NextKind::Decide);
                // A declared block is its own reason: it is not a plugin
                // permission prompt. `needs_decision` is true for Blocked, so
                // it cannot feed `permiso` either; a file decision still shows.
                if state == "WaitingPermission"
                    || decide
                    || (state != "Blocked" && info.is_some_and(|info| info.needs_decision))
                {
                    reasons.push(Reason::Permission);
                }
                if state == "Blocked" {
                    reasons.push(Reason::Blocked);
                }
                if state == "Error" {
                    reasons.push(Reason::Error);
                }
                if queued > 0 {
                    reasons.push(Reason::Queued {
                        count: queued,
                        waiting: state != "Done",
                    });
                }
                if state == "Closed" && (info.is_some_and(|info| info.delegated) || queued > 0) {
                    reasons.push(Reason::Closed);
                }
                if reasons.is_empty() {
                    continue;
                }
                let short: String = pane.id.chars().take(8).collect();
                let label = info
                    .map(|info| format!("{} {short}", agent_label(&info.command, &pane.id)))
                    .unwrap_or(short);
                let row = InboxRow {
                    id: pane.id.clone(),
                    label,
                    place: format!("{}/{}", workspace.name, tab.name),
                    reasons,
                    age: activity.condition_age(&pane.id, now),
                    output_age: activity.output_age(&pane.id, now),
                    last: activity.last_line(&pane.id).map(str::to_owned),
                };
                let priority = rank(&row);
                let age = row.age;
                rows.push((priority, age, workspace_index, tab_index, pane_index, row));
            }
        }
    }
    rows.sort_by(|left, right| {
        (left.0, Reverse(left.1), left.2, left.3, left.4, &left.5.id).cmp(&(
            right.0,
            Reverse(right.1),
            right.2,
            right.3,
            right.4,
            &right.5.id,
        ))
    });
    rows.into_iter().map(|(_, _, _, _, _, row)| row).collect()
}

/// First `MAX_ROWS` rows plus how many were left out.
pub fn visible(rows: &[InboxRow]) -> (&[InboxRow], usize) {
    let shown = rows.len().min(MAX_ROWS);
    (&rows[..shown], rows.len() - shown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspaces::parse_tab_spec;
    use harpe_server::resources::ResourceUsage;

    fn info(id: &str, state: &str, delegated: bool, needs_decision: bool) -> SessionInfo {
        SessionInfo {
            id: id.to_owned(),
            command: vec!["opencode".to_owned()],
            alive: true,
            cols: 80,
            rows: 24,
            state: state.to_owned(),
            needs_decision,
            lines: 1,
            bytes: 16,
            limit_lines: 10_000,
            pid: None,
            usage: ResourceUsage::default(),
            delegated,
            worktree: delegated.then(|| std::path::PathBuf::from("C:/repo-fan1")),
            repo: delegated.then(|| std::path::PathBuf::from("C:/repo")),
            cwd: None,
            title: None,
            declared: None,
        }
    }

    fn decide_step() -> NextStep {
        NextStep {
            schema: "harpe-workflow-next/v1".to_owned(),
            state: harpe_workflow::WorkflowState::NeedsDecision,
            rule: "decision-pending",
            kind: NextKind::Decide,
            label: "decidir".to_owned(),
            command: "harpe agents".to_owned(),
            prompt: String::new(),
            automatic: false,
            human_decision: true,
        }
    }

    fn collect_rows(
        tree: &Workspaces,
        infos: &HashMap<String, SessionInfo>,
        steps: &HashMap<String, NextStep>,
        queues: &HashMap<String, Queue>,
    ) -> Vec<InboxRow> {
        collect(
            tree,
            infos,
            steps,
            queues,
            &Activity::default(),
            Instant::now(),
        )
    }

    fn tree(specs: &[&str]) -> Workspaces {
        Workspaces::from_specs(
            specs
                .iter()
                .enumerate()
                .map(|(index, spec)| parse_tab_spec(spec, index + 1).unwrap())
                .collect(),
        )
        .unwrap()
    }

    #[test]
    fn permission_and_a_pending_message_share_one_row() {
        let tree = tree(&["ws/fan-1:aaa,bbb"]);
        let mut infos = HashMap::from([(
            "aaa".to_owned(),
            info("aaa", "WaitingPermission", false, true),
        )]);
        infos.insert("bbb".to_owned(), info("bbb", "Working", false, false));
        let mut steps = HashMap::new();
        steps.insert("aaa".to_owned(), decide_step());
        let mut queues: HashMap<String, Queue> = HashMap::new();
        queues
            .entry("aaa".to_owned())
            .or_default()
            .enqueue("uno")
            .unwrap();
        let rows = collect_rows(&tree, &infos, &steps, &queues);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "aaa");
        assert_eq!(
            rows[0].reasons,
            vec![
                Reason::Permission,
                Reason::Queued {
                    count: 1,
                    waiting: true
                }
            ]
        );
        assert_eq!(rows[0].summary(), "permiso · 1 en cola (espera)");
    }

    #[test]
    fn a_stale_notice_without_a_reason_does_not_enter() {
        let tree = tree(&["ws/uno:aaa"]);
        let infos = HashMap::from([
            ("aaa".to_owned(), info("aaa", "Working", false, false)),
            ("viejo".to_owned(), info("viejo", "Done", false, true)),
        ]);
        let rows = collect_rows(&tree, &infos, &HashMap::new(), &HashMap::new());
        assert!(rows.is_empty());
    }

    #[test]
    fn an_error_without_a_queue_enters_and_working_without_reasons_does_not() {
        let tree = tree(&["ws/fan-1:aaa,bbb"]);
        let infos = HashMap::from([
            ("aaa".to_owned(), info("aaa", "Error", false, false)),
            ("bbb".to_owned(), info("bbb", "Working", false, false)),
        ]);
        let rows = collect_rows(&tree, &infos, &HashMap::new(), &HashMap::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "aaa");
        assert_eq!(rows[0].reasons, vec![Reason::Error]);
    }

    #[test]
    fn closed_humans_do_not_enter_but_delegated_or_queued_ones_do() {
        let tree = tree(&["ws/fan-1:hum,del,que"]);
        let infos = HashMap::from([
            ("hum".to_owned(), info("hum", "Closed", false, false)),
            ("del".to_owned(), info("del", "Closed", true, false)),
            ("que".to_owned(), info("que", "Closed", false, false)),
        ]);
        let mut queues: HashMap<String, Queue> = HashMap::new();
        queues
            .entry("que".to_owned())
            .or_default()
            .enqueue("uno")
            .unwrap();
        let rows = collect_rows(&tree, &infos, &HashMap::new(), &queues);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.id != "hum"));
        let delegated = rows.iter().find(|row| row.id == "del").unwrap();
        assert_eq!(delegated.reasons, vec![Reason::Closed]);
        let queued = rows.iter().find(|row| row.id == "que").unwrap();
        assert_eq!(
            queued.reasons,
            vec![
                Reason::Queued {
                    count: 1,
                    waiting: true
                },
                Reason::Closed
            ]
        );
    }

    #[test]
    fn priority_then_workspace_tab_position_and_id_is_stable() {
        let tree = tree(&["w1/fan-1:aaa,bbb", "w1/otro:ccc,ddd", "w2/fan-2:eee,fff"]);
        let infos = HashMap::from([
            ("aaa".to_owned(), info("aaa", "Working", false, false)),
            ("bbb".to_owned(), info("bbb", "Error", false, false)),
            ("ccc".to_owned(), info("ccc", "Working", false, false)),
            ("ddd".to_owned(), info("ddd", "Working", false, true)),
            ("eee".to_owned(), info("eee", "Working", false, false)),
            ("fff".to_owned(), info("fff", "Working", false, false)),
        ]);
        let mut queues: HashMap<String, Queue> = HashMap::new();
        queues
            .entry("aaa".to_owned())
            .or_default()
            .enqueue("uno")
            .unwrap();
        queues
            .entry("eee".to_owned())
            .or_default()
            .enqueue("uno")
            .unwrap();
        queues
            .entry("fff".to_owned())
            .or_default()
            .enqueue("uno")
            .unwrap();
        let rows = collect_rows(&tree, &infos, &HashMap::new(), &queues);
        let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        // Permission first, then error, then queues in tree order.
        assert_eq!(ids, vec!["ddd", "bbb", "aaa", "eee", "fff"]);
    }

    #[test]
    fn queued_waiting_follows_done_and_a_session_without_a_panel_is_absent() {
        let tree = tree(&["ws/fan-1:aaa,bbb"]);
        let infos = HashMap::from([
            ("aaa".to_owned(), info("aaa", "Working", false, false)),
            ("bbb".to_owned(), info("bbb", "Done", false, false)),
            (
                "sinpanel".to_owned(),
                info("sinpanel", "Working", false, true),
            ),
        ]);
        let mut queues: HashMap<String, Queue> = HashMap::new();
        queues
            .entry("aaa".to_owned())
            .or_default()
            .enqueue("uno")
            .unwrap();
        queues
            .entry("bbb".to_owned())
            .or_default()
            .enqueue("dos")
            .unwrap();
        let rows = collect_rows(&tree, &infos, &HashMap::new(), &queues);
        assert_eq!(rows.len(), 2);
        let aaa = rows.iter().find(|row| row.id == "aaa").unwrap();
        assert_eq!(
            aaa.reasons,
            vec![Reason::Queued {
                count: 1,
                waiting: true
            }]
        );
        assert_eq!(aaa.summary(), "1 en cola (espera)");
        let bbb = rows.iter().find(|row| row.id == "bbb").unwrap();
        assert_eq!(
            bbb.reasons,
            vec![Reason::Queued {
                count: 1,
                waiting: false
            }]
        );
        assert_eq!(bbb.summary(), "1 en cola");
        assert!(rows.iter().all(|row| row.id != "sinpanel"));
    }

    #[test]
    fn older_rows_come_first_within_a_priority_group_and_equal_ages_are_stable() {
        let tree = tree(&["ws/fan-1:aaa,bbb"]);
        let start = Instant::now();
        let mut activity = Activity::default();
        let mut infos = HashMap::from([
            ("aaa".to_owned(), info("aaa", "Working", false, true)),
            ("bbb".to_owned(), info("bbb", "Working", false, true)),
        ]);
        activity.observe(&infos, start);
        let later = start + Duration::from_secs(10);
        infos.insert("bbb".to_owned(), info("bbb", "Done", false, true));
        activity.observe(&infos, later);
        let rows = collect(
            &tree,
            &infos,
            &HashMap::new(),
            &HashMap::new(),
            &activity,
            later,
        );
        let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, vec!["aaa", "bbb"]);
        assert!(rows[0].age.unwrap() > rows[1].age.unwrap());

        let equal = collect_rows(&tree, &infos, &HashMap::new(), &HashMap::new());
        assert_eq!(equal[0].id, "aaa");
        assert_eq!(equal[1].id, "bbb");
    }

    #[test]
    fn only_the_active_panel_has_a_last_line() {
        let tree = tree(&["ws/fan-1:aaa", "ws/fan-2:bbb"]);
        let start = Instant::now();
        let mut activity = Activity::default();
        let infos = HashMap::from([
            ("aaa".to_owned(), info("aaa", "Working", false, true)),
            ("bbb".to_owned(), info("bbb", "Working", false, true)),
        ]);
        activity.observe(&infos, start);
        activity.note_line("aaa", "última activa".to_owned());
        let rows = collect(
            &tree,
            &infos,
            &HashMap::new(),
            &HashMap::new(),
            &activity,
            start,
        );
        let aaa = rows.iter().find(|row| row.id == "aaa").unwrap();
        let bbb = rows.iter().find(|row| row.id == "bbb").unwrap();
        assert_eq!(aaa.last.as_deref(), Some("última activa"));
        assert!(aaa.age.is_some());
        assert!(bbb.last.is_none());
        assert!(bbb.age.is_some());
    }

    #[test]
    fn line_visible_and_footer_keep_their_shape() {
        let tree = tree(&["ws/fan-1:aaa"]);
        let start = Instant::now();
        let mut activity = Activity::default();
        let infos = HashMap::from([("aaa".to_owned(), info("aaa", "Working", false, true))]);
        activity.observe(&infos, start);
        let rows = collect(
            &tree,
            &infos,
            &HashMap::new(),
            &HashMap::new(),
            &activity,
            start,
        );
        assert_eq!(rows[0].line(), "permiso · opencode aaa · ws/fan-1");
        assert_eq!(visible(&rows).0.len(), 1);
        assert_eq!(footer(1), "+1 más");
    }
}

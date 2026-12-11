//! Contracts for the agent sidebar: state mapping, edge-triggered decisions,
//! bounded selection and a render that shows the information an operator needs.

use harpe_profile::{CostReport, PanelMode, ProfileConfig};
use harpe_review::Level;
use harpe_server::resources::ResourceUsage;
use harpe_server::session::SessionInfo;
use harpe_tui::agents::{format_bytes, render_dashboard, AgentDashboard};
use harpe_tui::annotations::{AnnotationStatus, AnnotationView};
use harpe_tui::review::{ReviewStatus, ReviewView};
use harpe_tui::trace::{TraceStatus, TraceSummary};
use harpe_workflow::{NextKind, WorkflowInputs, WorkflowState};
use ratatui::backend::TestBackend;
use ratatui::Terminal;

fn info(id: &str, command: &[&str], state: &str, needs_decision: bool) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        command: command.iter().map(|text| (*text).to_owned()).collect(),
        alive: true,
        cols: 120,
        rows: 40,
        state: state.to_owned(),
        needs_decision,
        lines: 42,
        bytes: 2_048,
        limit_lines: 10_000,
        pid: Some(4242),
        usage: ResourceUsage {
            memory_bytes: 20_971_520,
            cpu_percent: 3.5,
            children: 2,
        },
        delegated: false,
        worktree: None,
        repo: None,
        cwd: None,
        title: None,
        declared: None,
    }
}

fn flat(terminal: &Terminal<TestBackend>) -> String {
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            out.push_str(buffer[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

#[test]
fn sessions_become_rows_with_bounded_resources() {
    let mut dashboard = AgentDashboard::default();
    let notices = dashboard.update(&[
        info("s1", &["cmd.exe", "/c", "opencode"], "Working", false),
        info("s2", &["opencode"], "WaitingPermission", true),
    ]);

    assert_eq!(dashboard.rows.len(), 2);
    assert_eq!(dashboard.rows[0].label, "opencode");
    assert_eq!(dashboard.rows[0].state, "Working");
    assert_eq!(dashboard.rows[0].lines, 42);
    assert_eq!(dashboard.rows[0].limit, 10_000);
    assert_eq!(notices.len(), 1, "a blocked agent is announced once");
    assert_eq!(notices[0].id, "s2");
}

#[test]
fn rows_expose_the_sampled_process_tree() {
    let mut dashboard = AgentDashboard::default();
    dashboard.update(&[info("s1", &["opencode"], "Working", false)]);
    let row = dashboard.selected().unwrap();

    assert_eq!(row.pid, Some(4242));
    assert_eq!(row.usage.memory_bytes, 20_971_520);
    assert_eq!(row.usage.cpu_percent, 3.5);
    assert_eq!(row.usage.children, 2);
}

#[test]
fn decision_notice_is_edge_triggered() {
    let mut dashboard = AgentDashboard::default();
    let blocked = [info("s1", &["opencode"], "WaitingPermission", true)];

    assert_eq!(dashboard.update(&blocked).len(), 1);
    assert!(dashboard.update(&blocked).is_empty());

    let working = [info("s1", &["opencode"], "Working", false)];
    assert!(dashboard.update(&working).is_empty());
    assert_eq!(dashboard.update(&blocked).len(), 1);
}

#[test]
fn a_file_decision_pages_once_and_is_shown_in_the_detail() {
    let mut dashboard = AgentDashboard::default();
    let sessions = [info("s1", &["opencode"], "Working", false)];
    let observations = WorkflowInputs {
        decision_pending: true,
        ..Default::default()
    };

    assert_eq!(
        dashboard
            .update_with_workflow(&sessions, &observations)
            .len(),
        1
    );
    assert_eq!(dashboard.rows[0].workflow, WorkflowState::NeedsDecision);
    assert_eq!(dashboard.rows[0].workflow_rule, "decision_pending");
    assert!(dashboard.rows[0].blocked());
    assert!(dashboard
        .update_with_workflow(&sessions, &observations)
        .is_empty());

    dashboard.select_at(0);
    let mut terminal = Terminal::new(TestBackend::new(100, 18)).unwrap();
    terminal
        .draw(|frame| render_dashboard(frame, frame.area(), &dashboard))
        .unwrap();
    let text = flat(&terminal);
    assert!(text.contains("flujo: necesita decisión"), "{text}");
    assert!(text.contains("decision_pending"), "{text}");
    assert!(text.contains("needs decision: yes"), "{text}");
}

#[test]
fn a_passing_receipt_turns_an_open_task_into_verifying() {
    let mut dashboard = AgentDashboard::default();
    let sessions = [info("s1", &["opencode"], "Working", false)];
    let observations = WorkflowInputs {
        open_tasks: 1,
        latest_receipt_verdict: Some("ok".to_owned()),
        ..Default::default()
    };

    assert!(dashboard
        .update_with_workflow(&sessions, &observations)
        .is_empty());
    assert_eq!(dashboard.rows[0].workflow, WorkflowState::Verifying);
    assert!(!dashboard.rows[0].blocked());
}

#[test]
fn selection_survives_updates_and_mouse_clicks() {
    let mut dashboard = AgentDashboard::default();
    dashboard.update(&[
        info("s1", &["opencode"], "Working", false),
        info("s2", &["codex"], "Done", false),
        info("s3", &["claude"], "Error", false),
    ]);

    assert_eq!(dashboard.selected().unwrap().id, "s1");
    dashboard.select_relative(1);
    assert_eq!(dashboard.selected().unwrap().id, "s2");
    dashboard.select_at(2);
    dashboard.select_relative(5);
    assert_eq!(dashboard.selected().unwrap().id, "s3");

    dashboard.update(&[info("s9", &["opencode"], "Working", false)]);
    assert_eq!(dashboard.selected().unwrap().id, "s9");
    dashboard.select_relative(-5);
    assert_eq!(dashboard.selected().unwrap().id, "s9");
}

#[test]
fn bytes_are_human_readable() {
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(2_048), "2.0 KiB");
    assert_eq!(format_bytes(5_242_880), "5.0 MiB");
}

#[test]
fn a_bypassed_panel_ignores_file_evidence_but_not_the_pty() {
    let mut dashboard = AgentDashboard::default();
    let sessions = [
        info("s1", &["opencode"], "Working", false),
        info("s2", &["opencode"], "WaitingPermission", true),
    ];
    let observations = WorkflowInputs {
        decision_pending: true,
        ..Default::default()
    };
    let mut config = ProfileConfig::default();
    config.set_panel("s1", harpe_profile::PanelMode::Off);

    let notices = dashboard.update_with_workflow_and_profiles(&sessions, &observations, &config);
    assert_eq!(dashboard.rows[0].workflow, WorkflowState::Working);
    assert_eq!(dashboard.rows[1].workflow, WorkflowState::NeedsDecision);
    assert_eq!(
        notices.len(),
        1,
        "the PTY decision still pages the operator"
    );
    assert_eq!(notices[0].id, "s2");
}

#[test]
fn profile_banner_is_visible_and_panel_override_is_labeled() {
    let mut dashboard = AgentDashboard::default();
    dashboard.update(&[info("s1", &["opencode"], "Working", false)]);
    let mut config = ProfileConfig::default();
    dashboard.update_profiles(&config, &CostReport::default());
    assert_eq!(dashboard.rows[0].profile, "equilibrado");

    let mut terminal = Terminal::new(TestBackend::new(110, 22)).unwrap();
    terminal
        .draw(|frame| render_dashboard(frame, frame.area(), &dashboard))
        .unwrap();
    let text = flat(&terminal);
    assert!(text.contains("perfil: equilibrado"), "{text}");
    assert!(text.contains("panel: equilibrado"), "{text}");
    assert!(text.contains("costo: 0 archivos"), "{text}");

    config.set_panel("s1", PanelMode::Off);
    dashboard.update_profiles(&config, &CostReport::default());
    assert_eq!(dashboard.rows[0].profile, "off");
    terminal
        .draw(|frame| render_dashboard(frame, frame.area(), &dashboard))
        .unwrap();
    assert!(flat(&terminal).contains("panel: off"));
}

#[test]
fn delegated_rows_are_marked_and_detail_says_so() {
    let mut delegated = info("del", &["opencode"], "Working", false);
    delegated.delegated = true;
    let mut dashboard = AgentDashboard::default();
    dashboard.update(&[delegated]);

    assert!(dashboard.rows[0].delegated);
    let mut terminal = Terminal::new(TestBackend::new(110, 20)).unwrap();
    terminal
        .draw(|frame| render_dashboard(frame, frame.area(), &dashboard))
        .unwrap();
    let text = flat(&terminal);
    assert!(text.contains("[delegado]"), "{text}");
    assert!(text.contains("delegado: sí"), "{text}");
}

#[test]
fn render_shows_sidebar_detail_and_notice() {
    let mut dashboard = AgentDashboard::default();
    dashboard.update(&[
        info("s1", &["cmd.exe", "/c", "opencode"], "Working", false),
        info("s2", &["opencode"], "WaitingPermission", true),
    ]);
    dashboard.select_at(1);

    let mut terminal = Terminal::new(TestBackend::new(72, 18)).unwrap();
    terminal
        .draw(|frame| render_dashboard(frame, frame.area(), &dashboard))
        .unwrap();

    let text = flat(&terminal);
    assert!(text.contains("Agentes"), "{text}");
    assert!(text.contains("opencode"), "{text}");
    assert!(text.contains("WaitingPermission"), "{text}");
    assert!(text.contains("necesita decision"), "{text}");
    assert!(text.contains("2.0 KiB"), "{text}");
    assert!(text.contains("20.0 MiB"), "{text}");
    assert!(text.contains("3.5%"), "{text}");
    assert!(text.contains("2p"), "{text}");
    assert!(text.contains("s2"), "{text}");
}

fn review_status() -> ReviewStatus {
    ReviewStatus::Ready(ReviewView {
        level: Level::Alto,
        candidate: "0123456789abcdef".repeat(4),
        signals: 1,
        lenses: 2,
        independent: true,
        files: 3,
    })
}

#[test]
fn review_level_is_visible_in_the_sidebar_and_detail() {
    let mut dashboard = AgentDashboard::default();
    dashboard.update(&[info("s1", &["opencode"], "Working", false)]);
    dashboard.update_review(&review_status(), None);

    assert_eq!(dashboard.rows[0].review, review_status());

    let mut terminal = Terminal::new(TestBackend::new(110, 18)).unwrap();
    terminal
        .draw(|frame| render_dashboard(frame, frame.area(), &dashboard))
        .unwrap();
    let text = flat(&terminal);
    assert!(text.contains("rev:alto"), "{text}");
    assert!(text.contains("revisión: alto"), "{text}");
    assert!(text.contains("2 lentes"), "{text}");
    assert!(text.contains("independiente"), "{text}");
    assert!(text.contains("01234567"), "{text}");
}

#[test]
fn a_bypassed_panel_hides_review_but_not_the_pty_state() {
    let mut dashboard = AgentDashboard::default();
    dashboard.update(&[info("s1", &["opencode"], "WaitingPermission", true)]);
    let mut config = ProfileConfig::default();
    config.set_panel("s1", PanelMode::Off);
    dashboard.update_review(&review_status(), Some(&config));

    assert_eq!(dashboard.rows[0].review, ReviewStatus::Off);
    assert!(dashboard.rows[0].blocked(), "the PTY decision still pages");

    let mut terminal = Terminal::new(TestBackend::new(110, 18)).unwrap();
    terminal
        .draw(|frame| render_dashboard(frame, frame.area(), &dashboard))
        .unwrap();
    let text = flat(&terminal);
    assert!(text.contains("revisión: off"), "{text}");
    assert!(!text.contains("rev:alto"), "{text}");
}

fn drawn(dashboard: &AgentDashboard) -> String {
    let mut terminal = Terminal::new(TestBackend::new(110, 20)).unwrap();
    terminal
        .draw(|frame| render_dashboard(frame, frame.area(), dashboard))
        .unwrap();
    flat(&terminal)
}

#[test]
fn the_single_step_is_shown_in_the_detail() {
    let mut dashboard = AgentDashboard::default();
    let sessions = [info("s1", &["opencode"], "Working", false)];
    let observations = WorkflowInputs {
        open_tasks: 1,
        latest_receipt_verdict: Some("ok".to_owned()),
        ..Default::default()
    };

    dashboard.update_with_workflow(&sessions, &observations);
    dashboard.select_at(0);
    assert_eq!(dashboard.rows[0].step, NextKind::Verify);

    let text = drawn(&dashboard);
    assert!(text.contains("paso: verificar"), "{text}");
    assert!(!text.contains("decisión humana"), "{text}");
}

#[test]
fn a_human_step_is_marked_in_the_detail() {
    let mut dashboard = AgentDashboard::default();
    let sessions = [info("s1", &["opencode"], "WaitingPermission", true)];
    let observations = WorkflowInputs {
        decision_pending: true,
        ..Default::default()
    };

    dashboard.update_with_workflow(&sessions, &observations);
    dashboard.select_at(0);
    assert_eq!(dashboard.rows[0].step, NextKind::Decide);

    let text = drawn(&dashboard);
    assert!(text.contains("paso: decidir"), "{text}");
    assert!(text.contains("decisión humana"), "{text}");
}

#[test]
fn a_bypassed_panel_gets_the_total_step() {
    let mut dashboard = AgentDashboard::default();
    let sessions = [info("s1", &["opencode"], "Working", false)];
    let observations = WorkflowInputs {
        decision_pending: true,
        ..Default::default()
    };
    let mut config = ProfileConfig::default();
    config.set_panel("s1", PanelMode::Off);

    dashboard.update_with_workflow_and_profiles(&sessions, &observations, &config);
    dashboard.select_at(0);
    assert_eq!(dashboard.rows[0].step, NextKind::Continue);
    assert!(drawn(&dashboard).contains("paso: continuar"));
}

fn annotations() -> AnnotationStatus {
    AnnotationStatus::Ready(AnnotationView {
        findings: 3,
        high: 1,
        medium: 1,
        low: 1,
        candidate: "01234567".to_owned(),
    })
}

#[test]
fn annotation_counts_are_visible_in_the_sidebar_and_detail() {
    let mut dashboard = AgentDashboard::default();
    dashboard.update(&[info("s1", &["opencode"], "Working", false)]);
    dashboard.update_review(&review_status(), None);
    dashboard.update_annotations(&annotations(), None);

    assert_eq!(dashboard.rows[0].annotations, annotations());
    let text = drawn(&dashboard);
    assert!(text.contains("a:3"), "{text}");
    assert!(text.contains("anotaciones: 3 hallazgos"), "{text}");
    assert!(text.contains("1 alto"), "{text}");
    assert!(text.contains("01234567"), "{text}");
}

fn trace() -> TraceStatus {
    TraceStatus::Ready(TraceSummary {
        events: 3,
        apply: 2,
        launch: 1,
        outcome: 1,
        remove: 0,
        valio: 1,
        no_valio: 0,
        incierto: 0,
        hidden: 0,
        unreadable: 0,
    })
}

#[test]
fn delegation_counts_are_visible_in_the_sidebar_and_detail() {
    let mut dashboard = AgentDashboard::default();
    dashboard.update(&[info("s1", &["opencode"], "Working", false)]);
    dashboard.update_trace(&trace(), None);

    assert_eq!(dashboard.rows[0].trace, trace());
    let text = drawn(&dashboard);
    assert!(text.contains("d:3"), "{text}");
    assert!(text.contains("delegación: 3 eventos"), "{text}");
    assert!(text.contains("2 aplicar"), "{text}");
    assert!(text.contains("1 valio"), "{text}");
}

#[test]
fn a_bypassed_panel_hides_the_trace_but_keeps_the_pty_state() {
    let mut dashboard = AgentDashboard::default();
    dashboard.update(&[info("s1", &["opencode"], "WaitingPermission", true)]);
    let mut config = ProfileConfig::default();
    config.set_panel("s1", PanelMode::Off);
    dashboard.update_trace(&trace(), Some(&config));

    assert_eq!(dashboard.rows[0].trace, TraceStatus::Off);
    assert!(dashboard.rows[0].blocked(), "the PTY decision still pages");
    let text = drawn(&dashboard);
    assert!(!text.contains("d:3"), "{text}");
    assert!(text.contains("delegación: off"), "{text}");
}

#[test]
fn a_bypassed_panel_hides_annotations_but_keeps_the_pty_state() {
    let mut dashboard = AgentDashboard::default();
    dashboard.update(&[info("s1", &["opencode"], "WaitingPermission", true)]);
    dashboard.update_review(&review_status(), None);
    let mut config = ProfileConfig::default();
    config.set_panel("s1", PanelMode::Off);
    dashboard.update_annotations(&annotations(), Some(&config));

    assert_eq!(dashboard.rows[0].annotations, AnnotationStatus::Off);
    assert!(dashboard.rows[0].blocked(), "the PTY decision still pages");
    let text = drawn(&dashboard);
    assert!(!text.contains("a:3"), "{text}");
    assert!(text.contains("anotaciones: off"), "{text}");
}

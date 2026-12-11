//! Contracts for the sidebar's literal filter. It is view geometry over the
//! rows already supplied by the daemon: no session is created, attached or
//! closed, and closing it keeps the row the operator was looking at.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use harpe_client::help::{agents_filter_action, AgentsFilterAction};
use harpe_client::search::MAX_QUERY_CHARS;
use harpe_review::Level;
use harpe_server::resources::ResourceUsage;
use harpe_server::session::SessionInfo;
use harpe_tui::agents::{render_dashboard, AgentDashboard};
use harpe_tui::annotations::{AnnotationStatus, AnnotationView};
use harpe_tui::review::{ReviewStatus, ReviewView};
use harpe_tui::trace::{TraceStatus, TraceSummary};
use harpe_workflow::{NextKind, WorkflowState};
use ratatui::backend::TestBackend;
use ratatui::Terminal;

fn info(id: &str, command: &[&str], state: &str) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        command: command.iter().map(|text| (*text).to_owned()).collect(),
        alive: true,
        cols: 120,
        rows: 40,
        state: state.to_owned(),
        needs_decision: false,
        lines: 42,
        bytes: 2_048,
        limit_lines: 10_000,
        pid: Some(4242),
        usage: ResourceUsage::default(),
        delegated: false,
        worktree: None,
        repo: None,
        cwd: None,
        title: None,
        declared: None,
    }
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

fn action(code: KeyCode, open: bool) -> AgentsFilterAction {
    agents_filter_action(key(code, KeyModifiers::NONE), open)
}

fn dashboard() -> AgentDashboard {
    let mut dashboard = AgentDashboard::default();
    dashboard.update(&[
        info("aaa-opencode", &["cmd.exe", "/c", "opencode"], "Working"),
        info("bbb-codex", &["cmd.exe", "/c", "codex"], "Done"),
        info("ccc-claude", &["cmd.exe", "/c", "claude"], "Error"),
    ]);
    dashboard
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
fn slash_opens_and_the_bar_consumes_every_other_press() {
    assert_eq!(action(KeyCode::Char('/'), false), AgentsFilterAction::Open);
    assert_eq!(
        action(KeyCode::Char('q'), false),
        AgentsFilterAction::Ignore,
        "outside the bar q still belongs to the sidebar"
    );
    let mut open = dashboard();
    open.filter_start();
    assert_eq!(
        action(KeyCode::Char('q'), true),
        AgentsFilterAction::Input('q')
    );
    assert_eq!(
        action(KeyCode::Backspace, true),
        AgentsFilterAction::Backspace
    );
    assert_eq!(action(KeyCode::Up, true), AgentsFilterAction::Move(-1));
    assert_eq!(action(KeyCode::Down, true), AgentsFilterAction::Move(1));
    assert_eq!(
        action(KeyCode::Char('j'), true),
        AgentsFilterAction::Input('j'),
        "j is text inside the bar; only arrows navigate"
    );
    assert_eq!(
        action(KeyCode::Char('k'), true),
        AgentsFilterAction::Input('k')
    );
    assert_eq!(action(KeyCode::Enter, true), AgentsFilterAction::Attach);
    assert_eq!(action(KeyCode::Esc, true), AgentsFilterAction::Close);
    assert_eq!(
        agents_filter_action(key(KeyCode::Char('y'), KeyModifiers::CONTROL), true),
        AgentsFilterAction::Ignore
    );
    let release = KeyEvent::new_with_kind(
        KeyCode::Char('c'),
        KeyModifiers::NONE,
        KeyEventKind::Release,
    );
    assert_eq!(
        agents_filter_action(release, true),
        AgentsFilterAction::Ignore
    );
}

#[test]
fn filter_is_literal_case_insensitive_over_id_label_and_command() {
    let mut dashboard = dashboard();
    dashboard.filter_start();
    for ch in "CODEX".chars() {
        dashboard.filter_push(ch);
    }
    assert_eq!(dashboard.filter.query, "CODEX");
    assert_eq!(dashboard.filter.visible, vec![1]);
    assert_eq!(dashboard.selected().unwrap().id, "bbb-codex");

    dashboard.filter_pop();
    assert_eq!(
        dashboard.filter.visible,
        vec![0, 1],
        "CODE still matches opencode and codex"
    );

    dashboard.filter_cancel();
    assert!(dashboard.filter.query.is_empty());
    assert_eq!(dashboard.filter.visible, vec![0, 1, 2]);
}

#[test]
fn navigation_follows_only_visible_rows_and_cancel_keeps_the_selection() {
    let mut dashboard = dashboard();
    dashboard.filter_start();
    dashboard.filter_push('o'); // opencode and codex; not claude
    assert_eq!(dashboard.filter.visible, vec![0, 1]);
    dashboard.select_relative(1);
    assert_eq!(dashboard.selected().unwrap().id, "bbb-codex");
    dashboard.select_relative(1);
    assert_eq!(
        dashboard.selected().unwrap().id,
        "bbb-codex",
        "navigation clamps inside the filtered set"
    );

    dashboard.filter_cancel();
    assert_eq!(dashboard.selected().unwrap().id, "bbb-codex");
    assert_eq!(dashboard.filter.visible, vec![0, 1, 2]);
    dashboard.filter_start();
    assert!(dashboard.filter.query.is_empty(), "reopening starts clean");
    assert_eq!(dashboard.filter.visible, vec![0, 1, 2]);
}

#[test]
fn a_query_with_no_match_leaves_no_selection_to_attach() {
    let mut dashboard = dashboard();
    dashboard.filter_start();
    for ch in "nope".chars() {
        dashboard.filter_push(ch);
    }
    assert!(dashboard.filter.visible.is_empty());
    assert_eq!(dashboard.filter.marker(dashboard.selected), "?0");
    assert_eq!(dashboard.selected(), None);
}

#[test]
fn query_is_bounded() {
    let mut dashboard = dashboard();
    dashboard.filter_start();
    for _ in 0..MAX_QUERY_CHARS {
        assert!(dashboard.filter_push('x'));
    }
    assert_eq!(dashboard.filter.query.chars().count(), MAX_QUERY_CHARS);
    assert!(!dashboard.filter_push('y'));
}

#[test]
fn a_poll_keeps_the_selected_id_not_a_shifting_row_index() {
    let mut dashboard = dashboard();
    dashboard.select_at(1);
    dashboard.filter_start();
    for ch in "claude".chars() {
        dashboard.filter_push(ch);
    }
    assert_eq!(dashboard.selected().unwrap().id, "ccc-claude");

    dashboard.update(&[
        info("bbb-codex", &["cmd.exe", "/c", "codex"], "Working"),
        info("ccc-claude", &["cmd.exe", "/c", "claude"], "Done"),
        info("aaa-opencode", &["cmd.exe", "/c", "opencode"], "Error"),
    ]);
    assert_eq!(dashboard.selected().unwrap().id, "ccc-claude");
    assert_eq!(dashboard.filter.visible, vec![1]);
}

#[test]
fn the_bar_is_drawn_over_the_sidebar_and_disappears_on_cancel() {
    let mut dashboard = dashboard();
    let mut plain = Terminal::new(TestBackend::new(100, 30)).unwrap();
    plain
        .draw(|frame| render_dashboard(frame, frame.area(), &dashboard))
        .unwrap();

    dashboard.filter_start();
    for ch in "codex".chars() {
        dashboard.filter_push(ch);
    }
    let mut filtered = Terminal::new(TestBackend::new(100, 30)).unwrap();
    filtered
        .draw(|frame| render_dashboard(frame, frame.area(), &dashboard))
        .unwrap();
    let text = flat(&filtered);
    assert!(text.contains("/codex  ?1/1"), "{text}");
    assert!(
        !text.contains("up/down select"),
        "the bar covers the sidebar footer"
    );

    dashboard.filter_cancel();
    let mut closed = Terminal::new(TestBackend::new(100, 30)).unwrap();
    closed
        .draw(|frame| render_dashboard(frame, frame.area(), &dashboard))
        .unwrap();
    assert!(!flat(&closed).contains("/codex"));
}

fn type_query(dashboard: &mut AgentDashboard, query: &str) {
    dashboard.filter_start();
    for ch in query.chars() {
        dashboard.filter_push(ch);
    }
}

#[test]
fn estado_prefix_filters_the_detector_state_and_its_blocked_alias() {
    let mut dashboard = dashboard();
    dashboard.rows[1].needs_decision = true;

    type_query(&mut dashboard, "ESTADO:DONE");
    assert_eq!(dashboard.filter.query, "ESTADO:DONE");
    assert_eq!(dashboard.filter.visible, vec![1]);
    assert_eq!(dashboard.selected().unwrap().id, "bbb-codex");

    dashboard.filter_cancel();
    type_query(&mut dashboard, "estado:bloqueado");
    assert_eq!(dashboard.filter.visible, vec![1]);

    dashboard.filter_cancel();
    type_query(&mut dashboard, "estado:err");
    assert_eq!(dashboard.filter.visible, vec![2]);
}

#[test]
fn flujo_and_paso_prefixes_use_the_derived_labels() {
    let mut dashboard = dashboard();
    dashboard.rows[0].workflow = WorkflowState::Working;
    dashboard.rows[0].step = NextKind::Continue;
    dashboard.rows[1].workflow = WorkflowState::Verifying;
    dashboard.rows[1].step = NextKind::Verify;
    dashboard.rows[2].workflow = WorkflowState::NeedsDecision;
    dashboard.rows[2].step = NextKind::Decide;

    type_query(&mut dashboard, "flujo:verif");
    assert_eq!(dashboard.filter.visible, vec![1]);

    dashboard.filter_cancel();
    type_query(&mut dashboard, "FLUJO:decision");
    assert_eq!(
        dashboard.filter.visible,
        vec![2],
        "the alias reaches 'necesita decisión' without typing accents"
    );

    dashboard.filter_cancel();
    type_query(&mut dashboard, "paso:decidir");
    assert_eq!(dashboard.filter.visible, vec![2]);

    dashboard.filter_cancel();
    type_query(&mut dashboard, "paso:continuar");
    assert_eq!(dashboard.filter.visible, vec![0]);
}

#[test]
fn an_unknown_prefix_stays_literal_instead_of_guessing_a_field() {
    let mut dashboard = dashboard();
    type_query(&mut dashboard, "foo:codex");
    assert!(dashboard.filter.visible.is_empty());
    assert_eq!(dashboard.filter.marker(dashboard.selected), "?0");
}

#[test]
fn a_prefixed_query_survives_a_poll_by_selected_id() {
    let mut dashboard = dashboard();
    type_query(&mut dashboard, "estado:done");
    assert_eq!(dashboard.selected().unwrap().id, "bbb-codex");

    dashboard.update(&[
        info("ccc-claude", &["cmd.exe", "/c", "claude"], "Working"),
        info("bbb-codex", &["cmd.exe", "/c", "codex"], "Done"),
        info("aaa-opencode", &["cmd.exe", "/c", "opencode"], "Error"),
    ]);
    assert_eq!(dashboard.selected().unwrap().id, "bbb-codex");
    assert_eq!(dashboard.filter.visible, vec![1]);
}

#[test]
fn detach_memory_restores_the_query_and_the_selected_id() {
    let mut before = dashboard();
    before.rows[0].state = "Done".to_owned();
    before.rows[2].state = "Done".to_owned();
    type_query(&mut before, "estado:done");
    before.select_relative(2);
    assert_eq!(before.selected().unwrap().id, "ccc-claude");
    let memory = before.filter_memory();
    assert_eq!(memory.filter.query, "estado:done");
    assert_eq!(memory.selected_id.as_deref(), Some("ccc-claude"));

    let mut after = AgentDashboard::default();
    after.update(&[
        info("ccc-claude", &["cmd.exe", "/c", "claude"], "Done"),
        info("bbb-codex", &["cmd.exe", "/c", "codex"], "Working"),
        info("aaa-opencode", &["cmd.exe", "/c", "opencode"], "Done"),
    ]);
    after.restore_filter(&memory);
    assert!(after.filter.open);
    assert_eq!(after.filter.query, "estado:done");
    assert_eq!(after.filter.visible, vec![0, 2]);
    assert_eq!(after.selected().unwrap().id, "ccc-claude");
    assert_eq!(after.filter.marker(after.selected), "?1/2");
}

#[test]
fn detaching_without_a_filter_restores_a_clean_sidebar() {
    let before = dashboard();
    let memory = before.filter_memory();
    assert!(!memory.filter.open);
    assert_eq!(memory.selected_id.as_deref(), Some("aaa-opencode"));

    let mut after = AgentDashboard::default();
    after.update(&[
        info("bbb-codex", &["cmd.exe", "/c", "codex"], "Done"),
        info("aaa-opencode", &["cmd.exe", "/c", "opencode"], "Working"),
    ]);
    after.restore_filter(&memory);
    assert!(!after.filter.open);
    assert!(after.filter.query.is_empty());
    assert_eq!(after.filter.visible, vec![0, 1]);
    assert_eq!(after.selected().unwrap().id, "aaa-opencode");
}

#[test]
fn cancelling_before_attach_leaves_no_query_to_restore() {
    let mut before = dashboard();
    type_query(&mut before, "codex");
    before.filter_cancel();
    let memory = before.filter_memory();
    assert!(!memory.filter.open);
    assert!(memory.filter.query.is_empty());
}

fn review_view(level: Level) -> ReviewView {
    ReviewView {
        level,
        candidate: "0123456789abcdef".to_owned(),
        signals: 1,
        lenses: 1,
        independent: false,
        files: 1,
    }
}

#[test]
fn rev_prefix_filters_the_declared_review_levels() {
    let mut dashboard = dashboard();
    dashboard.rows[0].review = ReviewStatus::Ready(review_view(Level::Alto));
    dashboard.rows[1].review = ReviewStatus::Ready(review_view(Level::Medio));
    dashboard.rows[2].review = ReviewStatus::Off;

    type_query(&mut dashboard, "rev:alto");
    assert_eq!(dashboard.filter.visible, vec![0]);
    assert_eq!(dashboard.selected().unwrap().id, "aaa-opencode");

    dashboard.filter_cancel();
    type_query(&mut dashboard, "REV:MED");
    assert_eq!(dashboard.filter.visible, vec![1]);

    dashboard.filter_cancel();
    type_query(&mut dashboard, "rev:off");
    assert_eq!(dashboard.filter.visible, vec![2]);

    dashboard.filter_cancel();
    type_query(&mut dashboard, "rev:raro");
    assert!(dashboard.filter.visible.is_empty());
}

#[test]
fn annotation_prefix_filters_by_present_severity() {
    let mut dashboard = dashboard();
    dashboard.rows[0].annotations = AnnotationStatus::Ready(AnnotationView {
        findings: 2,
        high: 1,
        medium: 0,
        low: 1,
        candidate: "01234567".to_owned(),
    });
    dashboard.rows[1].annotations = AnnotationStatus::Ready(AnnotationView {
        findings: 1,
        high: 0,
        medium: 1,
        low: 0,
        candidate: "89abcdef".to_owned(),
    });
    dashboard.rows[2].annotations = AnnotationStatus::NoFindings;

    type_query(&mut dashboard, "a:alto");
    assert_eq!(dashboard.filter.visible, vec![0]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "a:medio");
    assert_eq!(dashboard.filter.visible, vec![1]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "a:bajo");
    assert_eq!(dashboard.filter.visible, vec![0]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "a:sin");
    assert_eq!(dashboard.filter.visible, vec![2]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "a:raro");
    assert!(dashboard.filter.visible.is_empty());
}

fn trace_view(valio: usize, no_valio: usize) -> TraceSummary {
    TraceSummary {
        events: valio + no_valio,
        valio,
        no_valio,
        ..TraceSummary::default()
    }
}

#[test]
fn delegation_prefix_filters_by_verdict_or_absence() {
    let mut dashboard = dashboard();
    dashboard.rows[0].trace = TraceStatus::Ready(trace_view(1, 0));
    dashboard.rows[1].trace = TraceStatus::Ready(trace_view(0, 1));
    dashboard.rows[2].trace = TraceStatus::NoEvents;

    type_query(&mut dashboard, "d:valio");
    assert_eq!(dashboard.filter.visible, vec![0]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "d:no_valio");
    assert_eq!(dashboard.filter.visible, vec![1]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "d:sin");
    assert_eq!(dashboard.filter.visible, vec![2]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "d:incierto");
    assert!(dashboard.filter.visible.is_empty());
}

#[test]
fn reattaching_evidence_after_a_poll_refreshes_the_visible_rows() {
    let mut dashboard = dashboard();
    type_query(&mut dashboard, "rev:alto");

    dashboard.update_review(&ReviewStatus::Ready(review_view(Level::Alto)), None);
    assert_eq!(dashboard.filter.visible, vec![0, 1, 2]);

    dashboard.update_review(&ReviewStatus::Off, None);
    assert!(
        dashboard.filter.visible.is_empty(),
        "a profile that hides review must also hide those filtered rows"
    );
}

fn composite_dashboard() -> AgentDashboard {
    let mut dashboard = dashboard();
    dashboard.rows[0].command = "foo:codex opencode".to_owned();
    dashboard.rows[0].workflow = WorkflowState::Verifying;
    dashboard.rows[0].review = ReviewStatus::Ready(review_view(Level::Alto));
    dashboard.rows[0].annotations = AnnotationStatus::Ready(AnnotationView {
        findings: 1,
        high: 0,
        medium: 0,
        low: 1,
        candidate: "01234567".to_owned(),
    });
    dashboard.rows[0].trace = TraceStatus::Ready(trace_view(1, 0));

    dashboard.rows[1].workflow = WorkflowState::Verifying;
    dashboard.rows[1].review = ReviewStatus::Ready(review_view(Level::Medio));
    dashboard.rows[1].annotations = AnnotationStatus::Ready(AnnotationView {
        findings: 1,
        high: 1,
        medium: 0,
        low: 0,
        candidate: "89abcdef".to_owned(),
    });
    dashboard.rows[1].trace = TraceStatus::Ready(trace_view(0, 1));

    dashboard.rows[2].state = "Done".to_owned();
    dashboard.rows[2].workflow = WorkflowState::NeedsDecision;
    dashboard.rows[2].review = ReviewStatus::Ready(review_view(Level::Alto));
    dashboard.rows[2].annotations = AnnotationStatus::Ready(AnnotationView {
        findings: 2,
        high: 1,
        medium: 0,
        low: 1,
        candidate: "abcdef01".to_owned(),
    });
    dashboard.rows[2].trace = TraceStatus::Ready(trace_view(1, 0));
    dashboard
}

#[test]
fn declared_prefixes_compose_with_and() {
    let mut dashboard = composite_dashboard();
    type_query(&mut dashboard, "estado:done rev:alto");
    assert_eq!(dashboard.filter.visible, vec![2]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "estado:done a:alto d:valio");
    assert_eq!(dashboard.filter.visible, vec![2]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "rev:alto a:alto");
    assert_eq!(dashboard.filter.visible, vec![2]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "estado:");
    assert_eq!(dashboard.filter.visible, vec![0, 1, 2]);
}

#[test]
fn free_text_composes_with_declared_prefixes() {
    let mut dashboard = composite_dashboard();
    type_query(&mut dashboard, "codex estado:done");
    assert_eq!(dashboard.filter.visible, vec![1]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "opencode rev:alto");
    assert_eq!(dashboard.filter.visible, vec![0]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "foo:codex rev:alto");
    assert_eq!(
        dashboard.filter.visible,
        vec![0],
        "an unknown prefix stays literal and is ANDed"
    );
    dashboard.filter_cancel();
    type_query(&mut dashboard, "foo:codex rev:medio");
    assert!(dashboard.filter.visible.is_empty());
}

#[test]
fn repeated_prefixes_require_every_clause() {
    let mut dashboard = composite_dashboard();
    type_query(&mut dashboard, "a:alto a:bajo");
    assert_eq!(dashboard.filter.visible, vec![2]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "d:valio d:no_valio");
    assert!(dashboard.filter.visible.is_empty());
}

#[test]
fn negated_prefixes_exclude_matching_rows() {
    let mut dashboard = composite_dashboard();
    type_query(&mut dashboard, "-estado:done");
    assert_eq!(dashboard.filter.visible, vec![0]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "rev:alto -a:alto");
    assert_eq!(dashboard.filter.visible, vec![0]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "-rev:medio");
    assert_eq!(dashboard.filter.visible, vec![0, 2]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "estado:done -rev:medio");
    assert_eq!(dashboard.filter.visible, vec![2]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "-rev:");
    assert_eq!(
        dashboard.filter.visible,
        vec![0, 1, 2],
        "an empty negated needle does not exclude everything"
    );
}

#[test]
fn a_negated_unknown_prefix_stays_literal() {
    let mut dashboard = composite_dashboard();
    dashboard.rows[0].command = "-foo:codex opencode".to_owned();
    type_query(&mut dashboard, "-foo:codex");
    assert_eq!(
        dashboard.filter.visible,
        vec![0],
        "only a declared prefix after the hyphen is a negation"
    );
}

#[test]
fn delegado_prefix_filters_the_trust_flag() {
    let mut dashboard = dashboard();
    dashboard.rows[1].delegated = true;

    type_query(&mut dashboard, "delegado:si");
    assert_eq!(dashboard.filter.visible, vec![1]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "DELEGADO:SÍ");
    assert_eq!(dashboard.filter.visible, vec![1]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "delegado:no");
    assert_eq!(dashboard.filter.visible, vec![0, 2]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "delegado:otro");
    assert!(dashboard.filter.visible.is_empty());
    dashboard.filter_cancel();
    type_query(&mut dashboard, "-delegado:si");
    assert_eq!(dashboard.filter.visible, vec![0, 2]);
}

#[test]
fn negated_multiword_needles_keep_their_declared_form() {
    let mut dashboard = composite_dashboard();
    type_query(&mut dashboard, "-d:no valió");
    assert_eq!(dashboard.filter.visible, vec![0, 2]);
}

#[test]
fn declared_multiword_needles_keep_working_inside_a_composite() {
    let mut dashboard = dashboard();
    dashboard.rows[0].workflow = WorkflowState::NeedsDecision;
    dashboard.rows[0].review = ReviewStatus::NoCandidates;
    dashboard.rows[0].trace = TraceStatus::NoEvents;
    dashboard.rows[1].review = ReviewStatus::Ready(review_view(Level::Medio));
    dashboard.rows[1].trace = TraceStatus::Ready(trace_view(0, 1));
    dashboard.rows[2].review = ReviewStatus::Ready(review_view(Level::Medio));
    dashboard.rows[2].trace = TraceStatus::Ready(trace_view(1, 0));

    type_query(&mut dashboard, "flujo:necesita decision");
    assert_eq!(dashboard.filter.visible, vec![0]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "rev:sin candidatos");
    assert_eq!(dashboard.filter.visible, vec![0]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "d:sin delegaciones");
    assert_eq!(dashboard.filter.visible, vec![0]);
    dashboard.filter_cancel();
    type_query(&mut dashboard, "d:no valió");
    assert_eq!(dashboard.filter.visible, vec![1]);
}

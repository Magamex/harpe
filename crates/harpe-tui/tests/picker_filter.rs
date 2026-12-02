//! Contracts for the mux session picker's composite filter. It is view
//! geometry over entries supplied by the interactive loop: no daemon, PTY,
//! token or file is touched here.

use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use harpe_delegate::Verdict;
use harpe_review::Level;
use harpe_server::resources::ResourceUsage;
use harpe_tui::annotations::{AnnotationSeverity, AnnotationStatus, AnnotationView};
use harpe_tui::command::MAX_COMMAND_CHARS;
use harpe_tui::picker::{
    notice_first, wrap_route, DelegateField, InventoryRow, InventoryView, NewSessionField,
    NewSessionForm, NewSessionRequest, PendingDelegate, Picker, PickerEntry, PickerInput,
    PickerMode, TaskChoice, MAX_CWD_CHARS, MAX_DELEGATE_REASON_CHARS,
};
use harpe_tui::review::{ReviewStatus, ReviewView};
use harpe_tui::trace::{TraceStatus, TraceSummary};
use harpe_workflow::{NextKind, WorkflowState};

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn type_query(picker: &mut Picker, query: &str) {
    picker.handle_key(key(KeyCode::Char('/')));
    for ch in query.chars() {
        picker.handle_key(key(KeyCode::Char(ch)));
    }
}

fn entry(id: &str, label: &str, state: &str) -> PickerEntry {
    PickerEntry::new(id, label, state)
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

fn annotations(high: usize, low: usize) -> AnnotationStatus {
    AnnotationStatus::Ready(AnnotationView {
        findings: high + low,
        high,
        medium: 0,
        low,
        candidate: "01234567".to_owned(),
    })
}

fn trace(valio: usize, no_valio: usize) -> TraceStatus {
    TraceStatus::Ready(TraceSummary {
        events: valio + no_valio,
        valio,
        no_valio,
        ..TraceSummary::default()
    })
}

fn evidence_entries() -> Vec<PickerEntry> {
    let mut aaa = entry("aaa", "cmd.exe /c foo:codex", "Done");
    aaa.row.state = "Done".to_owned();
    aaa.row.workflow = WorkflowState::Verifying;
    aaa.row.step = NextKind::Verify;
    aaa.row.review = ReviewStatus::Ready(review_view(Level::Alto));
    aaa.row.annotations = annotations(1, 1);
    aaa.row.trace = trace(1, 0);

    let mut bbb = entry("bbb", "cmd.exe /c codex", "Done");
    bbb.row.state = "Done".to_owned();
    bbb.row.workflow = WorkflowState::Verifying;
    bbb.row.step = NextKind::Verify;
    bbb.row.review = ReviewStatus::Ready(review_view(Level::Medio));
    bbb.row.annotations = annotations(1, 0);
    bbb.row.trace = trace(0, 1);

    let mut ccc = entry("ccc", "cmd.exe /c claude", "Error");
    ccc.row.state = "Error".to_owned();
    ccc.row.review = ReviewStatus::Off;
    ccc.row.annotations = AnnotationStatus::Off;
    ccc.row.trace = TraceStatus::Off;

    vec![aaa, bbb, ccc]
}

#[test]
fn slash_opens_the_filter_and_space_is_query_text() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    assert!(!picker.filter.open);

    picker.handle_key(key(KeyCode::Char('/')));
    assert!(picker.filter.open);
    picker.handle_key(key(KeyCode::Char('s')));
    picker.handle_key(key(KeyCode::Char(' ')));
    picker.handle_key(key(KeyCode::Char('1')));
    assert_eq!(picker.filter.query, "s 1");
    assert!(picker.filter_line().starts_with("/s 1  ?"));

    assert_eq!(picker.handle_key(key(KeyCode::Esc)), PickerInput::None);
    assert!(!picker.filter.open);
    assert!(!picker.is_dismissed());
    assert_eq!(picker.handle_key(key(KeyCode::Esc)), PickerInput::Cancel);
    assert!(picker.is_dismissed());
}

#[test]
fn only_visible_entries_are_confirmed() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    type_query(&mut picker, "foo:codex");

    assert_eq!(picker.visible_ids(), vec!["aaa"]);
    assert_eq!(
        picker.handle_key(key(KeyCode::Enter)),
        PickerInput::Confirm(vec!["aaa".to_owned()])
    );
}

#[test]
fn composite_prefixes_and_evidence_filter_the_picker() {
    let mut picker = Picker::new(PickerMode::AddToTab, evidence_entries());

    type_query(&mut picker, "estado:done rev:alto");
    assert_eq!(picker.visible_ids(), vec!["aaa"]);
    picker.handle_key(key(KeyCode::Esc));

    type_query(&mut picker, "rev:alto a:alto d:valio");
    assert_eq!(picker.visible_ids(), vec!["aaa"]);
    picker.handle_key(key(KeyCode::Esc));

    type_query(&mut picker, "a:alto a:bajo");
    assert_eq!(picker.visible_ids(), vec!["aaa"]);
    picker.handle_key(key(KeyCode::Esc));

    type_query(&mut picker, "foo:codex rev:alto");
    assert_eq!(picker.visible_ids(), vec!["aaa"]);
    picker.handle_key(key(KeyCode::Esc));

    type_query(&mut picker, "rev:off");
    assert_eq!(picker.visible_ids(), vec!["ccc"]);
}

#[test]
fn arrows_navigate_only_the_visible_entries() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    type_query(&mut picker, "codex");

    assert_eq!(picker.visible_ids(), vec!["aaa", "bbb"]);
    assert_eq!(picker.cursor, 0);
    picker.handle_key(key(KeyCode::Down));
    assert_eq!(picker.cursor, 1);
    picker.handle_key(key(KeyCode::Down));
    assert_eq!(picker.cursor, 0);
    picker.handle_key(key(KeyCode::Up));
    assert_eq!(picker.cursor, 1);
}

#[test]
fn a_hidden_explicit_selection_does_not_leak_into_the_confirmation() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    picker.toggle(); // aaa is explicitly selected
    assert_eq!(picker.ids(), vec!["aaa"]);

    type_query(&mut picker, "claude");
    assert_eq!(picker.visible_ids(), vec!["ccc"]);
    assert_eq!(picker.ids(), vec!["ccc"]);
}

#[test]
fn closing_the_filter_restores_every_row() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    type_query(&mut picker, "claude");
    assert_eq!(picker.visible_ids(), vec!["ccc"]);

    assert_eq!(picker.handle_key(key(KeyCode::Esc)), PickerInput::None);
    assert!(!picker.filter.open);
    assert_eq!(picker.visible_ids(), vec!["aaa", "bbb", "ccc"]);
    assert_eq!(picker.cursor, 0);
    assert!(picker.filter_line().starts_with("/  ?1/3"));
}

#[test]
fn the_rendered_window_follows_the_cursor() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    assert_eq!(picker.window_start(2), 0);

    picker.move_cursor(1);
    picker.move_cursor(1); // last entry; all three are visible
    assert_eq!(picker.window_start(2), 1);
    assert_eq!(picker.entry_at_window_row(0, 2), Some(1));
    assert_eq!(picker.entry_at_window_row(1, 2), Some(2));
    assert_eq!(picker.entry_at_window_row(2, 2), None);
}

#[test]
fn a_slash_is_query_text_once_the_filter_is_open() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    type_query(&mut picker, "/c codex");

    assert_eq!(picker.filter.query, "/c codex");
    assert_eq!(picker.visible_ids(), vec!["bbb"]);
}

#[test]
fn modified_characters_never_enter_the_query() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    picker.handle_key(key(KeyCode::Char('/')));
    picker.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    picker.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT));
    picker.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));

    assert!(picker.filter.query.is_empty());
    assert_eq!(picker.visible_ids(), vec!["aaa", "bbb", "ccc"]);
}

#[test]
fn the_footer_sheds_the_hint_then_the_query_but_keeps_the_count() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    type_query(&mut picker, "rev:alto");

    let wide = picker.filter_footer(120);
    assert!(wide.contains("/rev:alto"));
    assert!(wide.contains("?1/1"));
    assert!(wide.contains('↑'));
    assert_eq!(
        picker.filter_footer(picker.filter_line().chars().count()),
        picker.filter_line()
    );
    assert_eq!(picker.filter_footer(8), "?1/1");
}

#[test]
fn picker_rows_show_the_evidence_the_filter_queries() {
    let entries = evidence_entries();

    assert_eq!(
        entries[0].body_line(false, AnnotationSeverity::All),
        "aaa + rev:alto a:2 d:1 p:verificar · cmd.exe /c foo:codex"
    );
    assert_eq!(
        entries[0].body_line(false, AnnotationSeverity::High),
        "aaa + rev:alto a:1 d:1 p:verificar · cmd.exe /c foo:codex"
    );
    assert_eq!(
        entries[2].body_line(false, AnnotationSeverity::All),
        "ccc x p:continuar · cmd.exe /c claude"
    );
}

#[test]
fn plain_picker_rows_keep_only_the_short_id_and_label() {
    let entries = evidence_entries();

    assert_eq!(
        entries[0].body_line(true, AnnotationSeverity::All),
        "aaa · cmd.exe /c foo:codex"
    );
}

#[test]
fn picker_rows_shorten_long_ids_and_put_markers_before_the_command() {
    let mut entry = PickerEntry::new("a28d5ee8-7a59-4034-852c-e1c52d33f843", "opencode", "Done");
    entry.row.review = ReviewStatus::Ready(review_view(Level::Alto));

    let line = entry.body_line(false, AnnotationSeverity::All);
    assert_eq!(line, "a28d5ee8 + rev:alto p:continuar · opencode");
    assert!(!line.contains(" a:"));
    assert!(!line.contains(" d:"));
}

#[test]
fn notice_rows_keep_their_relative_order_at_the_front() {
    let mut entries = evidence_entries();
    notice_first(&mut entries);
    assert_eq!(ids(&entries), ["aaa", "bbb", "ccc"]);

    entries[2].row.needs_decision = true;
    notice_first(&mut entries);
    assert_eq!(ids(&entries), ["ccc", "aaa", "bbb"]);

    entries[1].row.workflow = WorkflowState::NeedsDecision;
    notice_first(&mut entries);
    assert_eq!(ids(&entries), ["ccc", "aaa", "bbb"]);
}

fn ids(entries: &[PickerEntry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.id.as_str()).collect()
}

#[test]
fn n_opens_the_new_session_form_and_enter_returns_its_command() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('n'))),
        PickerInput::None
    );
    assert!(picker.new_session.is_some());

    for ch in "cmd.exe /c echo hola".chars() {
        picker.handle_key(key(KeyCode::Char(ch)));
    }
    assert_eq!(
        picker.handle_key(key(KeyCode::Enter)),
        PickerInput::Create(NewSessionRequest {
            command: "cmd.exe /c echo hola".to_owned(),
            cwd: String::new(),
        })
    );
    // The mux closes the picker on success; until then the form stays editable.
    assert!(picker.new_session.is_some());
}

#[test]
fn escape_closes_the_form_without_cancelling_the_picker() {
    let mut picker = Picker::new(PickerMode::AddToTab, evidence_entries());
    picker.handle_key(key(KeyCode::Char('n')));

    assert_eq!(picker.handle_key(key(KeyCode::Esc)), PickerInput::None);
    assert!(picker.new_session.is_none());
    assert!(!picker.is_dismissed());

    assert_eq!(picker.handle_key(key(KeyCode::Esc)), PickerInput::Cancel);
    assert!(picker.is_dismissed());
}

#[test]
fn n_is_filter_text_while_the_filter_bar_is_open() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    type_query(&mut picker, "n");

    assert_eq!(picker.filter.query, "n");
    assert!(picker.new_session.is_none());
}

#[test]
fn negated_prefixes_filter_the_picker() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());

    type_query(&mut picker, "-rev:off");
    assert_eq!(picker.visible_ids(), vec!["aaa", "bbb"]);
    picker.handle_key(key(KeyCode::Esc));

    type_query(&mut picker, "-d:no valió");
    assert_eq!(picker.visible_ids(), vec!["aaa", "ccc"]);
    picker.handle_key(key(KeyCode::Esc));

    type_query(&mut picker, "-rev:");
    assert_eq!(picker.visible_ids(), vec!["aaa", "bbb", "ccc"]);
    picker.handle_key(key(KeyCode::Esc));

    let mut picker = Picker::new(
        PickerMode::NewTab,
        vec![
            PickerEntry::new("lit", "cmd.exe /c -foo:codex", "Done"),
            PickerEntry::new("other", "cmd.exe /c codex", "Done"),
        ],
    );
    type_query(&mut picker, "-foo:codex");
    assert_eq!(
        picker.visible_ids(),
        vec!["lit"],
        "only a declared prefix after the hyphen is a negation"
    );
}

#[test]
fn the_command_form_bounds_input_and_previews_the_tail() {
    let mut form = NewSessionForm::default();
    for _ in 0..MAX_COMMAND_CHARS + 10 {
        form.push('x');
    }
    assert_eq!(form.command.chars().count(), MAX_COMMAND_CHARS);
    assert_eq!(form.preview(NewSessionField::Command, 5), "…xxxx");
    assert!(form.pop());

    form.toggle_field();
    for _ in 0..MAX_CWD_CHARS + 10 {
        form.push('y');
    }
    assert_eq!(form.cwd.chars().count(), MAX_CWD_CHARS);
    assert_eq!(form.preview(NewSessionField::Cwd, 5), "…yyyy");
}

#[test]
fn tab_moves_to_the_cwd_field_and_enter_returns_both() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    picker.handle_key(key(KeyCode::Char('n')));
    for ch in "cmd.exe /c echo hola".chars() {
        picker.handle_key(key(KeyCode::Char(ch)));
    }
    picker.handle_key(key(KeyCode::Tab));
    for ch in "D:\\work".chars() {
        picker.handle_key(key(KeyCode::Char(ch)));
    }

    assert_eq!(
        picker.handle_key(key(KeyCode::Enter)),
        PickerInput::Create(NewSessionRequest {
            command: "cmd.exe /c echo hola".to_owned(),
            cwd: "D:\\work".to_owned(),
        })
    );
}

#[test]
fn the_title_and_footer_show_scroll_position_when_rows_do_not_fit() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    assert_eq!(picker.window_label(2), "1-2/3");
    picker.move_cursor(2);

    assert_eq!(picker.window_label(2), "2-3/3");
    assert_eq!(picker.window_label(5), "");
    assert!(picker.title(2).contains("2-3/3"));
    assert_eq!(picker.footer(8), "?3/3");
    assert!(picker.footer(80).contains("?3/3"));
    assert!(picker.footer(80).contains('↑'));

    picker.new_session = Some(NewSessionForm::default());
    assert!(!picker.title(2).contains("2-3/3"));
}

#[test]
fn picker_rows_show_process_resources_before_the_command() {
    let mut entry = PickerEntry::new("res", "cmd.exe /c ping", "Done");
    entry.row.usage = ResourceUsage {
        memory_bytes: 12 * 1024 * 1024,
        cpu_percent: 3.5,
        children: 2,
    };

    let line = entry.body_line(false, AnnotationSeverity::All);
    assert!(line.contains("12.0 MiB"), "{line}");
    assert!(line.contains("3.5%"), "{line}");
    assert!(line.contains("2p"), "{line}");
    let plain = entry.body_line(true, AnnotationSeverity::All);
    assert!(plain.contains("12.0 MiB"), "{plain}");
}

#[test]
fn picker_resources_are_a_separate_segment_for_colouring() {
    let mut entry = PickerEntry::new("res", "cmd.exe /c ping", "Done");
    entry.row.usage = ResourceUsage {
        memory_bytes: 900 * 1024 * 1024,
        cpu_percent: 65.0,
        children: 2,
    };

    let (head, resources, tail) = entry.body_parts(false, AnnotationSeverity::All);
    assert!(!head.contains("MiB"), "{head}");
    assert_eq!(resources.as_deref(), Some("900.0 MiB · 65.0% · 2p"));
    assert!(tail.ends_with("cmd.exe /c ping"), "{tail}");
    assert_eq!(
        format!("{head} · {}{tail}", resources.unwrap()),
        entry.body_line(false, AnnotationSeverity::All)
    );

    let empty = PickerEntry::new("zero", "cmd.exe", "Done");
    let (head, resources, tail) = empty.body_parts(false, AnnotationSeverity::All);
    assert!(resources.is_none());
    assert_eq!(
        format!("{head}{tail}"),
        empty.body_line(false, AnnotationSeverity::All)
    );
}

#[test]
fn delegated_rows_keep_the_marker_in_normal_and_plain_modes() {
    let mut entry = PickerEntry::new("id", "cmd.exe /c opencode", "Done");
    entry.delegated = true;

    assert!(entry
        .body_line(false, AnnotationSeverity::All)
        .contains("[delegado]"));
    assert!(entry
        .body_line(true, AnnotationSeverity::All)
        .contains("[delegado]"));
}

#[test]
fn r_requests_a_refresh_only_when_the_bar_is_closed() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('r'))),
        PickerInput::Refresh
    );

    type_query(&mut picker, "r");
    assert_eq!(picker.filter.query, "r");
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('r'))),
        PickerInput::None
    );
}

#[test]
fn refresh_keeps_the_query_selection_and_focus_by_id() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    picker.handle_key(key(KeyCode::Char('/')));
    for ch in "codex".chars() {
        picker.handle_key(key(KeyCode::Char(ch)));
    }
    picker.handle_key(key(KeyCode::Esc));
    picker.move_cursor(1);
    picker.toggle();

    let replacement = vec![
        PickerEntry::new("new", "cmd.exe /c new", "Working"),
        PickerEntry::new("bbb", "cmd.exe /c codex", "Done"),
        PickerEntry::new("aaa", "cmd.exe /c foo:codex", "Done"),
    ];
    picker.replace_entries(replacement);
    assert_eq!(picker.cursor, 1);
    assert_eq!(picker.selected, vec!["bbb"]);
    assert_eq!(picker.visible_ids(), vec!["new", "bbb", "aaa"]);

    picker.replace_entries(vec![PickerEntry::new("new", "cmd.exe /c new", "Working")]);
    assert_eq!(picker.cursor, 0);
    assert!(picker.selected.is_empty());
}

#[test]
fn delegado_prefix_filters_the_picker() {
    let mut entries = evidence_entries();
    entries[0].delegated = true;
    entries[0].row.delegated = true;
    let mut picker = Picker::new(PickerMode::NewTab, entries);

    type_query(&mut picker, "delegado:si");
    assert_eq!(picker.visible_ids(), vec!["aaa"]);
    picker.handle_key(key(KeyCode::Esc));

    type_query(&mut picker, "delegado:no");
    assert_eq!(picker.visible_ids(), vec!["bbb", "ccc"]);
    picker.handle_key(key(KeyCode::Esc));

    type_query(&mut picker, "-delegado:si");
    assert_eq!(picker.visible_ids(), vec!["bbb", "ccc"]);
}

#[test]
fn x_asks_before_closing_and_y_confirms() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('x'))),
        PickerInput::None
    );
    assert_eq!(picker.pending_close.as_ref().unwrap().ids, vec!["aaa"]);
    assert!(picker.title(12).contains("Cerrar sesión"));

    assert_eq!(
        picker.handle_key(key(KeyCode::Char('y'))),
        PickerInput::Close(vec!["aaa".to_owned()])
    );
    assert!(picker.pending_close.is_none());
}

#[test]
fn capital_x_closes_the_visible_selection() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    picker.toggle();
    picker.move_cursor(1);
    picker.toggle();

    assert_eq!(
        picker.handle_key(key(KeyCode::Char('X'))),
        PickerInput::None
    );
    let pending = picker.pending_close.as_ref().unwrap();
    assert_eq!(pending.ids, vec!["aaa", "bbb"]);
    assert!(picker.title(12).contains("Cerrar sesiones"));
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('y'))),
        PickerInput::Close(vec!["aaa".to_owned(), "bbb".to_owned()])
    );
}

#[test]
fn capital_x_is_filter_text_while_the_bar_is_open() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    type_query(&mut picker, "X");

    assert_eq!(picker.filter.query, "X");
    assert!(picker.pending_close.is_none());
}

#[test]
fn n_or_escape_cancels_the_close_prompt() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    picker.handle_key(key(KeyCode::Char('x')));
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('n'))),
        PickerInput::None
    );
    assert!(picker.pending_close.is_none());
    assert!(!picker.is_dismissed());

    picker.handle_key(key(KeyCode::Char('x')));
    assert_eq!(picker.handle_key(key(KeyCode::Esc)), PickerInput::None);
    assert!(picker.pending_close.is_none());
    assert!(!picker.is_dismissed());
}

#[test]
fn x_is_filter_text_while_the_bar_is_open() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    type_query(&mut picker, "x");

    assert_eq!(picker.filter.query, "x");
    assert!(picker.pending_close.is_none());
}

#[test]
fn y_and_c_copy_the_focused_visible_id_and_command() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('y'))),
        PickerInput::Copy("aaa".to_owned())
    );
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('c'))),
        PickerInput::Copy("cmd.exe /c foo:codex".to_owned())
    );

    picker.move_cursor(2);
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('y'))),
        PickerInput::Copy("ccc".to_owned())
    );
}

#[test]
fn y_and_c_are_filter_text_while_the_bar_is_open() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    type_query(&mut picker, "yc");

    assert_eq!(picker.filter.query, "yc");
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('y'))),
        PickerInput::None
    );
}

#[test]
fn copy_is_silent_with_no_visible_row_and_bounds_control_characters() {
    let mut picker = Picker::new(PickerMode::NewTab, evidence_entries());
    type_query(&mut picker, "zzz");
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('y'))),
        PickerInput::None
    );

    let long = format!("\u{1b}esc{}", "x".repeat(600));
    let mut picker = Picker::new(
        PickerMode::NewTab,
        vec![PickerEntry::new("id", long, "Done")],
    );
    match picker.handle_key(key(KeyCode::Char('c'))) {
        PickerInput::Copy(text) => {
            assert!(!text.contains('\u{1b}'));
            assert!(text.chars().count() <= 512);
        }
        other => panic!("expected a bounded copy, got {other:?}"),
    }
}

fn resource_entry(id: &str, memory_mib: u64, cpu_percent: f32) -> PickerEntry {
    let mut entry = PickerEntry::new(id, format!("cmd.exe /c {id}"), "Done");
    entry.row.usage = ResourceUsage {
        memory_bytes: memory_mib * 1024 * 1024,
        cpu_percent,
        children: 0,
    };
    entry
}

fn filtered_ids(entries: Vec<PickerEntry>, query: &str) -> Vec<String> {
    let mut picker = Picker::new(PickerMode::NewTab, entries);
    type_query(&mut picker, query);
    picker
        .visible_ids()
        .into_iter()
        .map(str::to_owned)
        .collect()
}

#[test]
fn resource_prefixes_filter_by_the_same_bands_as_the_colour() {
    let entries = vec![
        resource_entry("normal", 100, 1.0),
        resource_entry("warnmem", 600, 1.0),
        resource_entry("highmem", 1100, 1.0),
        resource_entry("highcpu", 100, 95.0),
    ];

    assert_eq!(filtered_ids(entries.clone(), "memoria:alta"), ["highmem"]);
    assert_eq!(filtered_ids(entries.clone(), "mem:media"), ["warnmem"]);
    assert_eq!(filtered_ids(entries.clone(), "cpu:alta"), ["highcpu"]);
    assert_eq!(
        filtered_ids(entries.clone(), "consumo:alto"),
        ["highmem", "highcpu"]
    );
    assert_eq!(
        filtered_ids(entries.clone(), "-memoria:baja"),
        ["warnmem", "highmem"]
    );
    assert_eq!(
        filtered_ids(entries.clone(), "-consumo:bajo"),
        ["warnmem", "highmem", "highcpu"]
    );
    assert_eq!(
        filtered_ids(entries.clone(), "memoria:baja"),
        ["normal", "highcpu"]
    );
    assert!(filtered_ids(entries, "memoria:enorme").is_empty());
}

#[test]
fn o_cycles_sort_by_memory_cpu_and_daemon_order() {
    let entries = vec![
        resource_entry("a", 300, 10.0),
        resource_entry("b", 900, 5.0),
        resource_entry("c", 100, 95.0),
    ];
    let mut picker = Picker::new(PickerMode::NewTab, entries);
    assert_eq!(picker.visible_ids(), ["a", "b", "c"]);

    assert_eq!(
        picker.handle_key(key(KeyCode::Char('o'))),
        PickerInput::None
    );
    assert_eq!(picker.visible_ids(), ["b", "a", "c"]);
    assert!(
        picker.footer(80).contains("orden: memoria"),
        "{}",
        picker.footer(80)
    );
    // The focused row follows its id, not its old index.
    assert_eq!(picker.ids(), ["a"]);

    picker.handle_key(key(KeyCode::Char('o')));
    assert_eq!(picker.visible_ids(), ["c", "a", "b"]);
    assert!(picker.footer(80).contains("orden: cpu"));

    picker.handle_key(key(KeyCode::Char('o')));
    assert_eq!(picker.visible_ids(), ["a", "b", "c"]);
    assert!(!picker.footer(80).contains("orden:"));
}

#[test]
fn o_is_query_text_while_the_filter_bar_is_open() {
    let entries = vec![resource_entry("a", 300, 10.0)];
    let mut picker = Picker::new(PickerMode::NewTab, entries);
    type_query(&mut picker, "o");
    assert_eq!(picker.filter.query, "o");
    assert_eq!(picker.filter.sort.label(), "daemon");
}

fn pending_delegate() -> PendingDelegate {
    PendingDelegate {
        parent: "parent".to_owned(),
        command: vec!["opencode".to_owned(), "HANDOFF".to_owned()],
        original_command: "opencode".to_owned(),
        reason: "explorar".to_owned(),
        task: Some("t1".to_owned()),
        paths: vec!["src/lib.rs".to_owned()],
        worktree: PathBuf::from("C:/repo-harpe-t1"),
        candidate: "0123456789abcdef".to_owned(),
        files: 3,
        bytes: 2048,
        panel_index: 0,
        warnings: vec!["worktree fuera del repo".to_owned()],
        prompt: "HANDOFF SECRETO".to_owned(),
        fan: None,
    }
}

#[test]
fn d_emits_begin_delegate_with_the_focused_command() {
    let mut picker = Picker::new(
        PickerMode::NewTab,
        vec![entry("id", "opencode --model x", "Done")],
    );
    match picker.handle_key(key(KeyCode::Char('D'))) {
        PickerInput::BeginDelegate { id, command } => {
            assert_eq!(id, "id");
            assert_eq!(command, "opencode --model x");
            // The mux freezes the paths and opens the form.
            picker.begin_delegate_form(command, vec!["src/a.rs".to_owned()], Vec::new());
        }
        other => panic!("expected BeginDelegate, got {other:?}"),
    }
    let form = picker.delegate_form.as_ref().expect("form");
    assert_eq!(form.command, "opencode --model x");
    assert_eq!(form.reason, "explorar");
    assert_eq!(form.field, DelegateField::Command);
    assert_eq!(form.paths.len(), 1);
    assert!(form.paths[0].selected);
    assert!(picker.title(10).contains("Delegar"));
}

#[test]
fn delegate_form_tabs_and_enter_returns_the_bounded_request() {
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.begin_delegate_form(
        "opencode".to_owned(),
        Vec::new(),
        vec![TaskChoice {
            id: "t1".to_owned(),
            title: "Primera".to_owned(),
        }],
    );
    for _ in 0..3 {
        picker.handle_key(key(KeyCode::Tab));
    }
    assert_eq!(
        picker.delegate_form.as_ref().map(|form| form.field),
        Some(DelegateField::Reason)
    );
    for _ in 0.."explorar".chars().count() {
        picker.handle_key(key(KeyCode::Backspace));
    }
    for ch in "verificar".chars() {
        picker.handle_key(key(KeyCode::Char(ch)));
    }
    picker.handle_key(key(KeyCode::Tab));
    assert_eq!(
        picker.delegate_form.as_ref().map(|form| form.field),
        Some(DelegateField::Task)
    );
    // The task is a list: a character is swallowed and `j` picks the first.
    picker.handle_key(key(KeyCode::Char('t')));
    picker.handle_key(key(KeyCode::Char('j')));

    match picker.handle_key(key(KeyCode::Enter)) {
        PickerInput::PlanDelegate(request) => {
            assert_eq!(request.command, "opencode");
            assert_eq!(request.reason, "verificar");
            assert_eq!(request.task, "t1");
            assert!(request.paths.is_empty());
        }
        other => panic!("expected a plan request, got {other:?}"),
    }

    // Bounds are per field, not per form.
    let mut form = harpe_tui::picker::DelegateForm::new("x", Vec::new(), Vec::new());
    form.field = DelegateField::Reason;
    for _ in 0..MAX_DELEGATE_REASON_CHARS + 5 {
        form.push('r');
    }
    assert_eq!(form.reason.chars().count(), MAX_DELEGATE_REASON_CHARS);
    // The task field is a list: characters never reach it.
    form.field = DelegateField::Task;
    assert!(!form.push('t'));
    assert_eq!(form.selected_task_id(), "");
}

#[test]
fn delegate_confirmation_requires_y_and_n_returns_to_the_form() {
    let pending = pending_delegate();
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.begin_delegate_form("opencode".to_owned(), Vec::new(), Vec::new());
    picker.begin_delegate_confirm(pending.clone());
    assert!(picker.title(10).contains("confirmar"));

    assert_eq!(
        picker.handle_key(key(KeyCode::Char('n'))),
        PickerInput::None
    );
    assert!(picker.pending_delegate.is_none());
    assert!(picker.delegate_form.is_some());

    picker.begin_delegate_confirm(pending.clone());
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('y'))),
        PickerInput::Delegate(pending)
    );
    assert!(picker.pending_delegate.is_none());
    assert!(picker.delegate_form.is_none());
}

#[test]
fn delegate_summary_never_copies_the_handoff_body() {
    let pending = pending_delegate();
    let lines = pending.summary();
    let text = lines.join("\n");
    assert!(text.contains("motivo: explorar"), "{text}");
    assert!(text.contains("t1"), "{text}");
    assert!(text.contains("repo-harpe-t1"), "{text}");
    assert!(text.contains("2.0 KiB"), "{text}");
    assert!(text.contains("handoff oculto"), "{text}");
    assert!(!text.contains("SECRETO"), "{text}");
    assert!(!text.contains("HANDOFF"), "{text}");
}

#[test]
fn capital_d_is_query_text_while_the_filter_bar_is_open() {
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    type_query(&mut picker, "D");
    assert_eq!(picker.filter.query, "D");
    assert!(picker.delegate_form.is_none());
}

#[test]
fn handoff_is_shown_on_demand_and_scrolls() {
    let mut pending = pending_delegate();
    pending.prompt = "uno\ndos\ntres\ncuatro".to_owned();
    let lines = pending.handoff_lines(3);
    assert!(lines.iter().all(|line| line.chars().count() <= 3));
    assert!(lines.iter().any(|line| line == "uno"), "{lines:?}");

    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.begin_delegate_form("opencode".to_owned(), Vec::new(), Vec::new());
    picker.begin_delegate_confirm(pending);
    assert!(picker.title(10).contains("confirmar"));
    picker.handle_key(key(KeyCode::Char('v')));
    assert!(picker.handoff_view);
    assert!(picker.title(10).contains("handoff"));
    picker.handle_key(key(KeyCode::Char('j')));
    assert_eq!(picker.handoff_scroll, 1);
    picker.handle_key(key(KeyCode::Char('k')));
    assert_eq!(picker.handoff_scroll, 0);
    picker.handle_key(key(KeyCode::Char('v')));
    assert!(!picker.handoff_view);
    picker.handle_key(key(KeyCode::Char('n')));
    assert!(picker.pending_delegate.is_none());
    assert!(picker.delegate_form.is_some());
}

#[test]
fn b_retires_only_a_delegated_row_after_y() {
    let mut delegated = entry("panel-1", "opencode", "Done");
    delegated.delegated = true;
    let human = entry("humano-1", "bash", "Running");
    let mut picker = Picker::new(PickerMode::NewTab, vec![delegated, human]);

    // A human row ignores `b` and never joins a selection.
    picker.move_cursor(1);
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('b'))),
        PickerInput::None
    );
    assert!(picker.pending_retire.is_none());

    // A delegated row emits the intent; the mux opens the confirmation.
    picker.move_cursor(-1);
    match picker.handle_key(key(KeyCode::Char('b'))) {
        PickerInput::Retire(pending) => {
            assert_eq!(pending.id, "panel-1");
            assert_eq!(pending.command, "opencode");
            picker.begin_retire_confirm(pending);
        }
        other => panic!("expected Retire, got {other:?}"),
    }
    assert!(picker.title(10).contains("Retirar delegación"));

    // n and Esc cancel without emitting.
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('n'))),
        PickerInput::None
    );
    assert!(picker.pending_retire.is_none());
    if let PickerInput::Retire(pending) = picker.handle_key(key(KeyCode::Char('b'))) {
        picker.begin_retire_confirm(pending);
    }
    assert_eq!(picker.handle_key(key(KeyCode::Esc)), PickerInput::None);
    assert!(picker.pending_retire.is_none());

    // y confirms that exact id and clears the prompt.
    if let PickerInput::Retire(pending) = picker.handle_key(key(KeyCode::Char('b'))) {
        picker.begin_retire_confirm(pending);
    }
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('y'))),
        PickerInput::RetireConfirmed("panel-1".to_owned())
    );
    assert!(picker.pending_retire.is_none());
}

#[test]
fn wrap_route_keeps_routes_readable_and_never_loses_text() {
    // A short route is untouched.
    assert_eq!(wrap_route("C:/repo/panel", 68, 4), vec!["C:/repo/panel"]);

    // A long route splits without losing a character and keeps its tail.
    let route = format!("C:/{}", ["componente"; 14].join("/"));
    assert!(route.chars().count() >= 150);
    let lines = wrap_route(&route, 68, 4);
    assert!(lines.len() <= 4);
    assert_eq!(lines.concat(), route);
    assert!(route.ends_with(lines.last().unwrap().as_str()));

    // A break prefers the last separator, so a component is not split.
    let lines = wrap_route("C:/repos/harpe-uno/src", 12, 4);
    assert_eq!(lines[0], "C:/repos/");

    // Both separators are accepted and controls are flattened.
    assert_eq!(
        wrap_route("C:\\repo\\panel\nx", 68, 4),
        vec!["C:\\repo\\panel x"]
    );

    // Over the budget: the last line is marked with the single ellipsis.
    let long = "x".repeat(40);
    let lines = wrap_route(&long, 10, 2);
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|line| line.chars().count() <= 10));
    assert!(lines.last().unwrap().ends_with('…'));
}

#[test]
fn the_path_field_starts_with_every_candidate_and_only_selected_paths_plan() {
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.begin_delegate_form(
        "opencode".to_owned(),
        vec![
            "src/a.rs".to_owned(),
            "src/b.rs".to_owned(),
            "tests/c.rs".to_owned(),
        ],
        Vec::new(),
    );
    let form = picker.delegate_form.as_ref().unwrap();
    assert_eq!(form.paths.len(), 3);
    assert!(form.paths.iter().all(|choice| choice.selected));

    // Command 1 -> Command 2 -> Command 3 -> Reason -> Task -> Paths.
    for _ in 0..5 {
        picker.handle_key(key(KeyCode::Tab));
    }
    assert_eq!(
        picker.delegate_form.as_ref().map(|form| form.field),
        Some(DelegateField::Paths)
    );

    // `j` moves and Space deselects the focused path.
    picker.handle_key(key(KeyCode::Char('j')));
    assert_eq!(picker.delegate_form.as_ref().unwrap().path_cursor, 1);
    picker.handle_key(key(KeyCode::Char(' ')));
    let form = picker.delegate_form.as_ref().unwrap();
    assert_eq!(form.selected_paths(), 2);
    assert!(!form.paths[1].selected);

    // `a` selects all when some are off, and clears when all are on.
    picker.handle_key(key(KeyCode::Char('a')));
    assert_eq!(picker.delegate_form.as_ref().unwrap().selected_paths(), 3);
    picker.handle_key(key(KeyCode::Char('a')));
    assert_eq!(picker.delegate_form.as_ref().unwrap().selected_paths(), 0);
    picker.handle_key(key(KeyCode::Char('a')));
    assert_eq!(picker.delegate_form.as_ref().unwrap().selected_paths(), 3);

    // BackTab returns to the previous field.
    picker.handle_key(key(KeyCode::BackTab));
    assert_eq!(
        picker.delegate_form.as_ref().map(|form| form.field),
        Some(DelegateField::Task)
    );
    picker.handle_key(key(KeyCode::Tab));

    // Deselect b again and plan: exactly a and c, in the original order.
    picker.handle_key(key(KeyCode::Char(' ')));
    match picker.handle_key(key(KeyCode::Enter)) {
        PickerInput::PlanDelegate(request) => {
            assert_eq!(
                request.paths,
                vec!["src/a.rs".to_owned(), "tests/c.rs".to_owned()]
            );
        }
        other => panic!("expected a plan request, got {other:?}"),
    }
}

#[test]
fn the_path_window_follows_the_cursor_and_the_title_names_it() {
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    let paths: Vec<String> = (0..12)
        .map(|index| format!("src/modulo-{index:02}.rs"))
        .collect();
    picker.begin_delegate_form("opencode".to_owned(), paths, Vec::new());
    for _ in 0..5 {
        picker.handle_key(key(KeyCode::Tab));
    }
    assert_eq!(
        picker.delegate_form.as_ref().map(|form| form.field),
        Some(DelegateField::Paths)
    );
    assert!(picker.title(10).contains("Delegar · rutas"));

    let form = picker.delegate_form.as_ref().unwrap();
    assert_eq!(form.selected_paths(), 12);
    assert_eq!(form.paths.len(), 12);
    assert_eq!(form.path_window(5), 0);

    for _ in 0..11 {
        picker.handle_key(key(KeyCode::Char('j')));
    }
    let form = picker.delegate_form.as_ref().unwrap();
    assert_eq!(form.path_cursor, 11);
    let start = form.path_window(5);
    assert!(start <= 11 && 11 < start + 5);

    // A long route is bounded with the single ellipsis.
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    let long = format!("src/{}", "x".repeat(80));
    picker.begin_delegate_form("opencode".to_owned(), vec![long], Vec::new());
    let form = picker.delegate_form.as_ref().unwrap();
    let row = form.path_row(0, 20);
    assert!(row.chars().count() <= 20);
    assert!(row.ends_with('…'));
}

#[test]
fn the_task_field_starts_at_none_and_plans_the_selected_id() {
    let tasks = vec![
        TaskChoice {
            id: "t1".to_owned(),
            title: "Primera".to_owned(),
        },
        TaskChoice {
            id: "t2".to_owned(),
            title: "Segunda".to_owned(),
        },
    ];
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.begin_delegate_form("opencode".to_owned(), Vec::new(), tasks.clone());
    let form = picker.delegate_form.as_ref().unwrap();
    assert_eq!(form.task_cursor, 0);
    assert_eq!(form.selected_task_id(), "");
    assert_eq!(form.task_summary(40), "tarea: sin tarea");
    assert_eq!(form.task_row(0, 40), "> sin tarea");

    // Command 1/2/3 -> Reason -> Task.
    for _ in 0..4 {
        picker.handle_key(key(KeyCode::Tab));
    }
    assert_eq!(
        picker.delegate_form.as_ref().map(|form| form.field),
        Some(DelegateField::Task)
    );

    picker.handle_key(key(KeyCode::Char('j')));
    assert_eq!(
        picker.delegate_form.as_ref().unwrap().selected_task_id(),
        "t1"
    );
    match picker.handle_key(key(KeyCode::Enter)) {
        PickerInput::PlanDelegate(request) => assert_eq!(request.task, "t1"),
        other => panic!("expected a plan request, got {other:?}"),
    }

    // Reopening and returning to row 0 plans without a task id.
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.begin_delegate_form("opencode".to_owned(), Vec::new(), tasks);
    for _ in 0..4 {
        picker.handle_key(key(KeyCode::Tab));
    }
    picker.handle_key(key(KeyCode::Char('j')));
    picker.handle_key(key(KeyCode::Char('k')));
    match picker.handle_key(key(KeyCode::Enter)) {
        PickerInput::PlanDelegate(request) => assert_eq!(request.task, ""),
        other => panic!("expected a plan request, got {other:?}"),
    }
}

#[test]
fn the_task_window_follows_the_cursor_and_bounds_titles() {
    let tasks: Vec<TaskChoice> = (0..12)
        .map(|index| TaskChoice {
            id: format!("t{index:02}"),
            title: format!("Título de la tarea {index:02}"),
        })
        .collect();
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.begin_delegate_form("opencode".to_owned(), Vec::new(), tasks);
    for _ in 0..4 {
        picker.handle_key(key(KeyCode::Tab));
    }
    let form = picker.delegate_form.as_ref().unwrap();
    assert_eq!(form.task_count(), 13);
    assert_eq!(form.task_window(5), 0);

    for _ in 0..12 {
        picker.handle_key(key(KeyCode::Char('j')));
    }
    let form = picker.delegate_form.as_ref().unwrap();
    assert_eq!(form.task_cursor, 12);
    let start = form.task_window(5);
    assert!(start <= 12 && 12 < start + 5);

    // A long title is bounded with the single ellipsis.
    let long = TaskChoice {
        id: "t99".to_owned(),
        title: "x".repeat(80),
    };
    let form = harpe_tui::picker::DelegateForm::new("opencode", Vec::new(), vec![long]);
    let row = form.task_row(1, 24);
    assert!(row.chars().count() <= 24);
    assert!(row.ends_with('…'));
    assert!(row.starts_with("> t99 "));
}

#[test]
fn v_asks_for_an_outcome_only_on_a_delegated_row() {
    let mut delegated = entry("panel-1", "opencode", "Done");
    delegated.delegated = true;
    let human = entry("humano-1", "bash", "Running");
    let mut picker = Picker::new(PickerMode::NewTab, vec![delegated, human]);

    picker.move_cursor(1);
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('V'))),
        PickerInput::None
    );

    picker.move_cursor(-1);
    match picker.handle_key(key(KeyCode::Char('V'))) {
        PickerInput::Outcome(id) => {
            assert_eq!(id, "panel-1");
            picker.begin_outcome(id);
        }
        other => panic!("expected Outcome, got {other:?}"),
    }
    assert!(
        picker.title(10).contains("Resultado · panel-1"),
        "{}",
        picker.title(10)
    );
}

#[test]
fn outcome_modal_takes_a_verdict_then_a_note() {
    let mut picker = Picker::new(
        PickerMode::NewTab,
        vec![entry("panel-1", "opencode", "Done")],
    );
    picker.begin_outcome("panel-1".to_owned());
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('1'))),
        PickerInput::None
    );
    assert_eq!(
        picker.pending_outcome.as_ref().unwrap().verdict,
        Some(Verdict::Valio)
    );

    for ch in "sirvió".chars() {
        picker.handle_key(key(KeyCode::Char(ch)));
    }
    picker.handle_key(key(KeyCode::Backspace));
    assert_eq!(picker.pending_outcome.as_ref().unwrap().note, "sirvi");

    match picker.handle_key(key(KeyCode::Enter)) {
        PickerInput::RecordOutcome { id, verdict, note } => {
            assert_eq!(id, "panel-1");
            assert_eq!(verdict, Verdict::Valio);
            assert_eq!(note, "sirvi");
            // The picker keeps the modal until the mux answers: a failed
            // record still has the note on screen to correct it.
            assert!(picker.pending_outcome.is_some());
        }
        other => panic!("expected RecordOutcome, got {other:?}"),
    }
    // The mux closes the modal on success.
    picker.pending_outcome = None;

    // Esc cancels without writing.
    picker.begin_outcome("panel-1".to_owned());
    picker.handle_key(key(KeyCode::Char('2')));
    assert_eq!(picker.handle_key(key(KeyCode::Esc)), PickerInput::None);
    assert!(picker.pending_outcome.is_none());

    // An empty note never emits and leaves the error visible.
    picker.begin_outcome("panel-1".to_owned());
    picker.handle_key(key(KeyCode::Char('3')));
    assert_eq!(picker.handle_key(key(KeyCode::Enter)), PickerInput::None);
    let pending = picker.pending_outcome.as_ref().expect("still open");
    assert!(pending.error.is_some());
    assert_eq!(pending.note, "");
}

fn inventory_view() -> InventoryView {
    InventoryView {
        rows: vec![
            InventoryRow {
                estado: "con resultado".to_owned(),
                reason: "explorar".to_owned(),
                candidate: "abababab".to_owned(),
                files: 2,
                bytes: 40,
                panels: 1,
                verdict: Some("valió".to_owned()),
                worktree: Some(PathBuf::from("C:/repos/harpe/repo-harpe-tarea")),
            },
            InventoryRow {
                estado: "sin ruta".to_owned(),
                reason: "sin motivo".to_owned(),
                candidate: "no legible".to_owned(),
                files: 0,
                bytes: 0,
                panels: 0,
                verdict: None,
                worktree: None,
            },
        ],
        delegaciones: 2,
        abiertas: 1,
        ausentes: 0,
        sin_ruta: 1,
        ocultas: 0,
        warnings: vec!["1 aviso".to_owned()],
    }
}

#[test]
fn l_opens_the_delegation_inventory_and_returns() {
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('L'))),
        PickerInput::Inventory
    );

    picker.show_inventory(inventory_view());
    assert_eq!(picker.title(10), " Delegaciones ");
    assert_eq!(picker.inventory_cursor, 0);
    picker.handle_key(key(KeyCode::Char('j')));
    assert_eq!(picker.inventory_cursor, 1);
    picker.handle_key(key(KeyCode::Char('j')));
    assert_eq!(picker.inventory_cursor, 1, "the cursor clamps to the list");
    picker.handle_key(key(KeyCode::Char('k')));
    assert_eq!(picker.inventory_cursor, 0);
    picker.handle_key(key(KeyCode::Down));
    assert_eq!(picker.inventory_cursor, 1);
    picker.handle_key(key(KeyCode::Up));
    assert_eq!(picker.inventory_cursor, 0);

    assert_eq!(
        picker.handle_key(key(KeyCode::Char('r'))),
        PickerInput::Inventory
    );

    assert_eq!(
        picker.handle_key(key(KeyCode::Char('L'))),
        PickerInput::None
    );
    assert!(picker.inventory.is_none());

    picker.show_inventory(inventory_view());
    assert_eq!(picker.handle_key(key(KeyCode::Esc)), PickerInput::None);
    assert!(picker.inventory.is_none());
}

#[test]
fn y_copies_the_full_route_from_the_inventory() {
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.show_inventory(inventory_view());
    match picker.handle_key(key(KeyCode::Char('y'))) {
        PickerInput::Copy(route) => assert_eq!(route, "C:/repos/harpe/repo-harpe-tarea"),
        other => panic!("expected Copy, got {other:?}"),
    }

    // The mux reports the clipboard result in the footer.
    picker.set_inventory_notice("copiado: 42 bytes");
    assert!(picker.inventory_footer(68).contains("copiado: 42 bytes"));

    // A `sin ruta` row copies nothing.
    picker.handle_key(key(KeyCode::Char('j')));
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('y'))),
        PickerInput::None
    );

    // An empty inventory (the summary only) copies nothing either.
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.show_inventory(InventoryView {
        rows: Vec::new(),
        ..inventory_view()
    });
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('y'))),
        PickerInput::None
    );
}

#[test]
fn the_inventory_b_confirms_a_row_without_a_panel() {
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.show_inventory(inventory_view());
    match picker.handle_key(key(KeyCode::Char('b'))) {
        PickerInput::InventoryRetire(row) => {
            assert_eq!(
                row.worktree.as_deref(),
                Some(Path::new("C:/repos/harpe/repo-harpe-tarea"))
            );
            picker.begin_inventory_retire(row, None);
        }
        other => panic!("expected InventoryRetire, got {other:?}"),
    }
    assert!(picker.title(10).contains("Retirar del inventario"));
    match picker.handle_key(key(KeyCode::Char('y'))) {
        PickerInput::InventoryRetireConfirmed { worktree, session } => {
            assert_eq!(worktree, PathBuf::from("C:/repos/harpe/repo-harpe-tarea"));
            assert!(session.is_none());
        }
        other => panic!("expected InventoryRetireConfirmed, got {other:?}"),
    }
    assert!(picker.pending_inventory_retire.is_none());

    picker.show_inventory(inventory_view());
    if let PickerInput::InventoryRetire(row) = picker.handle_key(key(KeyCode::Char('b'))) {
        picker.begin_inventory_retire(row, None);
    }
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('n'))),
        PickerInput::None
    );
    assert!(picker.pending_inventory_retire.is_none());

    picker.show_inventory(inventory_view());
    if let PickerInput::InventoryRetire(row) = picker.handle_key(key(KeyCode::Char('b'))) {
        picker.begin_inventory_retire(row, None);
    }
    assert_eq!(picker.handle_key(key(KeyCode::Esc)), PickerInput::None);
    assert!(picker.pending_inventory_retire.is_none());

    // A `sin ruta` row never opens the modal.
    picker.show_inventory(inventory_view());
    picker.handle_key(key(KeyCode::Char('j')));
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('b'))),
        PickerInput::None
    );
    assert!(picker.pending_inventory_retire.is_none());
    assert!(picker
        .inventory_footer(68)
        .contains("sin ruta; no se retira"));
}

#[test]
fn the_inventory_footer_names_b_and_keeps_the_copy_hint() {
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.show_inventory(inventory_view());
    let footer = picker.inventory_footer(68);
    assert!(footer.contains("b retira"), "{footer}");
    assert!(footer.contains("y copia ruta"), "{footer}");
}

#[test]
fn a_long_inventory_notice_is_short_and_i_opens_the_full_detail() {
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.show_inventory(inventory_view());
    let notice = "panel vivo 12345678; usa harpe server retire abcdefgh-1111-2222-3333-444455556666 --token <token>";
    picker.set_inventory_notice(notice);

    let footer = picker.inventory_footer(60);
    assert!(footer.chars().count() <= 60, "{footer}");
    assert!(footer.contains("i detalle"), "{footer}");
    assert!(footer.starts_with("panel vivo"), "{footer}");

    assert_eq!(
        picker.handle_key(key(KeyCode::Char('i'))),
        PickerInput::None
    );
    assert!(picker.inventory_detail.is_some());
    assert!(picker.title(10).contains("Aviso · detalle"));
    assert_eq!(picker.handle_key(key(KeyCode::Esc)), PickerInput::None);
    assert!(picker.inventory_detail.is_none());
    assert!(picker.inventory.is_some());

    // A short notice is shown exactly, with no suffix.
    picker.set_inventory_notice("copiado: 42 bytes");
    assert_eq!(picker.inventory_footer(60), "copiado: 42 bytes");
}

#[test]
fn the_detail_copies_the_full_notice_and_leaves_the_row_window() {
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.show_inventory(inventory_view());
    assert_eq!(picker.inventory_cursor, 0);
    let notice = "no se retiró: el directorio sigue en uso por otro proceso";
    picker.set_inventory_notice(notice);
    picker.handle_key(key(KeyCode::Char('i')));
    assert!(picker.inventory_detail.is_some());

    // While the detail is open, only y/i/Esc act.
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('b'))),
        PickerInput::None
    );
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('r'))),
        PickerInput::None
    );
    assert!(picker.inventory_detail.is_some());

    match picker.handle_key(key(KeyCode::Char('y'))) {
        PickerInput::Copy(text) => assert_eq!(text, notice),
        other => panic!("expected Copy, got {other:?}"),
    }
    assert!(picker.inventory_detail.is_none());
    assert_eq!(picker.inventory_cursor, 0);

    // Back in the list, `b` emits the row again and the cursor did not move.
    match picker.handle_key(key(KeyCode::Char('b'))) {
        PickerInput::InventoryRetire(row) => {
            assert_eq!(
                row.worktree.as_deref(),
                Some(Path::new("C:/repos/harpe/repo-harpe-tarea"))
            );
        }
        other => panic!("expected InventoryRetire, got {other:?}"),
    }
    assert_eq!(picker.inventory_cursor, 0);
}

fn filter_view() -> InventoryView {
    InventoryView {
        rows: vec![
            InventoryRow {
                estado: "con resultado".to_owned(),
                reason: "explorar".to_owned(),
                candidate: "aaaaaaaa".to_owned(),
                files: 1,
                bytes: 10,
                panels: 1,
                verdict: Some("valió".to_owned()),
                worktree: Some(PathBuf::from("C:/repos/harpe/repo-harpe-uno")),
            },
            InventoryRow {
                estado: "ausente".to_owned(),
                reason: "verificar".to_owned(),
                candidate: "bbbbbbbb".to_owned(),
                files: 2,
                bytes: 20,
                panels: 0,
                verdict: None,
                worktree: Some(PathBuf::from("C:/repos/harpe/repo-harpe-dos")),
            },
            InventoryRow {
                estado: "sin ruta".to_owned(),
                reason: "sin motivo".to_owned(),
                candidate: "no legible".to_owned(),
                files: 0,
                bytes: 0,
                panels: 0,
                verdict: None,
                worktree: None,
            },
        ],
        delegaciones: 3,
        abiertas: 0,
        ausentes: 1,
        sin_ruta: 1,
        ocultas: 0,
        warnings: Vec::new(),
    }
}

#[test]
fn slash_filters_the_inventory_by_state_name_reason_and_route() {
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.show_inventory(filter_view());

    assert_eq!(
        picker.handle_key(key(KeyCode::Char('/'))),
        PickerInput::None
    );
    assert!(picker.inventory_filter_active);
    for ch in "ausente".chars() {
        picker.handle_key(key(KeyCode::Char(ch)));
    }
    let rows = picker.inventory_visible_rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].estado, "ausente");

    assert_eq!(picker.handle_key(key(KeyCode::Enter)), PickerInput::None);
    assert!(!picker.inventory_filter_active);
    assert_eq!(picker.inventory_visible_rows().len(), 1);
    assert!(picker.inventory_footer(68).contains("filtro: ausente"));

    // Esc closes the inventory and clears the query.
    assert_eq!(picker.handle_key(key(KeyCode::Esc)), PickerInput::None);
    assert!(picker.inventory.is_none());
    picker.show_inventory(filter_view());
    assert_eq!(picker.inventory_visible_rows().len(), 3);

    for (query, estado) in [
        ("repo-harpe-uno", "con resultado"),
        ("verificar", "ausente"),
        ("bbbbbbbb", "ausente"),
    ] {
        picker.handle_key(key(KeyCode::Char('/')));
        for ch in query.chars() {
            picker.handle_key(key(KeyCode::Char(ch)));
        }
        let rows = picker.inventory_visible_rows();
        assert_eq!(rows.len(), 1, "query {query}");
        assert_eq!(rows[0].estado, estado, "query {query}");
        // Esc while editing clears and closes the bar, not the inventory.
        picker.handle_key(key(KeyCode::Esc));
        assert!(picker.inventory.is_some());
        assert!(picker.inventory_query.is_empty());
    }

    picker.handle_key(key(KeyCode::Char('/')));
    for ch in "zzzz".chars() {
        picker.handle_key(key(KeyCode::Char(ch)));
    }
    assert_eq!(picker.inventory_visible_count(), 0);
}

#[test]
fn the_filtered_inventory_keeps_b_and_y_on_the_visible_row_and_r_keeps_the_query() {
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.show_inventory(filter_view());
    picker.handle_key(key(KeyCode::Char('/')));
    for ch in "verificar".chars() {
        picker.handle_key(key(KeyCode::Char(ch)));
    }
    picker.handle_key(key(KeyCode::Enter));
    assert_eq!(picker.inventory_visible_rows().len(), 1);
    let visible = picker.inventory_visible_rows()[0].clone();

    match picker.handle_key(key(KeyCode::Char('b'))) {
        PickerInput::InventoryRetire(row) => assert_eq!(row.worktree, visible.worktree),
        other => panic!("expected InventoryRetire, got {other:?}"),
    }
    match picker.handle_key(key(KeyCode::Char('y'))) {
        PickerInput::Copy(route) => assert_eq!(route, "C:/repos/harpe/repo-harpe-dos"),
        other => panic!("expected Copy, got {other:?}"),
    }

    // `r` asks for a reload and keeps the query across it.
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('r'))),
        PickerInput::Inventory
    );
    picker.show_inventory(filter_view());
    assert_eq!(picker.inventory_query, "verificar");
    assert_eq!(picker.inventory_visible_rows().len(), 1);

    // With more than one visible row, a reload keeps the focused row.
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.show_inventory(filter_view());
    picker.handle_key(key(KeyCode::Char('/')));
    for ch in "harpe".chars() {
        picker.handle_key(key(KeyCode::Char(ch)));
    }
    picker.handle_key(key(KeyCode::Enter));
    assert_eq!(picker.inventory_visible_rows().len(), 2);
    picker.handle_key(key(KeyCode::Char('j')));
    assert_eq!(picker.inventory_cursor, 1);
    picker.show_inventory(filter_view());
    assert_eq!(picker.inventory_query, "harpe");
    assert_eq!(picker.inventory_cursor, 1);
    assert_eq!(
        picker.focused_inventory_route().as_deref(),
        Some("C:/repos/harpe/repo-harpe-dos")
    );

    // If the focused row disappears, the cursor lands on a valid visible row.
    let mut without_second = filter_view();
    without_second.rows.retain(|row| {
        row.worktree.as_deref() != Some(std::path::Path::new("C:/repos/harpe/repo-harpe-dos"))
    });
    picker.show_inventory(without_second);
    assert_eq!(picker.inventory_query, "harpe");
    assert_eq!(picker.inventory_visible_rows().len(), 1);
    assert_eq!(picker.inventory_cursor, 0);
    assert_eq!(
        picker.focused_inventory_route().as_deref(),
        Some("C:/repos/harpe/repo-harpe-uno")
    );

    // `L` closes and clears; a fresh open has no filter.
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('L'))),
        PickerInput::None
    );
    assert!(picker.inventory.is_none());
    picker.show_inventory(filter_view());
    assert!(picker.inventory_query.is_empty());

    // With the bar open, b/y/r are literal text.
    picker.handle_key(key(KeyCode::Char('/')));
    for ch in "byr".chars() {
        picker.handle_key(key(KeyCode::Char(ch)));
    }
    assert_eq!(picker.inventory_query, "byr");
    assert_eq!(picker.inventory_visible_rows().len(), 0);
}

#[test]
fn the_live_inventory_confirmation_names_the_panel_and_confirms_with_its_session() {
    let mut picker = Picker::new(PickerMode::NewTab, vec![entry("id", "opencode", "Done")]);
    picker.show_inventory(inventory_view());
    match picker.handle_key(key(KeyCode::Char('b'))) {
        PickerInput::InventoryRetire(row) => {
            picker.begin_inventory_retire(row, Some("panel-1".to_owned()));
        }
        other => panic!("expected InventoryRetire, got {other:?}"),
    }
    let pending = picker.pending_inventory_retire.as_ref().expect("modal");
    assert_eq!(pending.session.as_deref(), Some("panel-1"));
    assert!(pending.question().contains("cierra el panel panel-1"));
    assert!(picker.title(10).contains("Retirar del inventario"));

    match picker.handle_key(key(KeyCode::Char('y'))) {
        PickerInput::InventoryRetireConfirmed { worktree, session } => {
            assert_eq!(worktree, PathBuf::from("C:/repos/harpe/repo-harpe-tarea"));
            assert_eq!(session.as_deref(), Some("panel-1"));
        }
        other => panic!("expected InventoryRetireConfirmed, got {other:?}"),
    }
    assert!(picker.pending_inventory_retire.is_none());

    picker.show_inventory(inventory_view());
    if let PickerInput::InventoryRetire(row) = picker.handle_key(key(KeyCode::Char('b'))) {
        picker.begin_inventory_retire(row, Some("panel-1".to_owned()));
    }
    assert_eq!(
        picker.handle_key(key(KeyCode::Char('n'))),
        PickerInput::None
    );
    assert!(picker.pending_inventory_retire.is_none());

    picker.show_inventory(inventory_view());
    if let PickerInput::InventoryRetire(row) = picker.handle_key(key(KeyCode::Char('b'))) {
        picker.begin_inventory_retire(row, Some("panel-1".to_owned()));
    }
    assert_eq!(picker.handle_key(key(KeyCode::Esc)), PickerInput::None);
    assert!(picker.pending_inventory_retire.is_none());

    // Without a session the modal says `no tiene panel` and keeps None.
    picker.show_inventory(inventory_view());
    if let PickerInput::InventoryRetire(row) = picker.handle_key(key(KeyCode::Char('b'))) {
        picker.begin_inventory_retire(row, None);
    }
    let pending = picker.pending_inventory_retire.as_ref().expect("modal");
    assert!(pending.session.is_none());
    assert!(pending.question().contains("no tiene panel"));
}

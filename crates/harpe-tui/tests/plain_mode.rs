//! Contracts for tmux-pure mode: the same panes, without agent awareness.

use harpe_server::resources::ResourceUsage;
use harpe_tui::annotations::{AnnotationStatus, AnnotationView};
use harpe_tui::mux_run::{
    annotation_marker, pane_title, resource_summary, step_marker, trace_marker, visible_state,
};
use harpe_tui::trace::{TraceStatus, TraceSummary};
use harpe_workflow::NextKind;

fn title(plain: bool) -> String {
    pane_title(
        "aaa",
        0,
        0,
        Some("WaitingPermission"),
        "tiled",
        80,
        24,
        0,
        0,
        plain,
    )
}

#[test]
fn plain_panes_hide_the_agent_state() {
    let normal = title(false);
    let plain = title(true);

    assert!(normal.contains('!'), "{normal}");
    assert!(!plain.contains('!'), "{plain}");
    assert!(plain.contains("aaa"), "{plain}");
    assert!(plain.contains("tiled"), "{plain}");
    assert!(plain.contains("80x24"), "{plain}");
}

#[test]
fn plain_panes_keep_focus_and_scroll_markers() {
    let title = pane_title(
        "bbb",
        1,
        1,
        Some("Working"),
        "even-horizontal",
        40,
        24,
        7,
        0,
        true,
    );

    assert!(title.starts_with(" > bbb "), "{title}");
    assert!(title.contains("+7"), "{title}");
    assert!(!title.contains('*'), "{title}");
}

#[test]
fn plain_mode_also_hides_the_picker_state() {
    assert_eq!(visible_state(true, Some("WaitingPermission")), "");
    assert_eq!(
        visible_state(false, Some("WaitingPermission")),
        "WaitingPermission"
    );
}

#[test]
fn the_step_marker_is_hidden_in_plain_mode() {
    assert_eq!(step_marker(true, Some(NextKind::Decide)), "");
    assert_eq!(step_marker(false, None), "");
    assert_eq!(step_marker(false, Some(NextKind::Decide)), " p:decidir");
    assert_eq!(step_marker(false, Some(NextKind::Continue)), " p:continuar");
}

#[test]
fn the_trace_marker_is_hidden_in_plain_mode() {
    let status = TraceStatus::Ready(TraceSummary {
        events: 3,
        apply: 2,
        launch: 1,
        outcome: 0,
        remove: 0,
        valio: 0,
        no_valio: 0,
        incierto: 0,
        hidden: 0,
        unreadable: 0,
    });
    assert_eq!(trace_marker(false, Some(&status)), " d:3");
    assert_eq!(trace_marker(true, Some(&status)), "");
    assert_eq!(trace_marker(false, None), "");
}

#[test]
fn the_annotation_marker_is_hidden_in_plain_mode() {
    let ready = AnnotationStatus::Ready(AnnotationView {
        findings: 3,
        high: 1,
        medium: 1,
        low: 1,
        candidate: "01234567".to_owned(),
    });
    assert_eq!(annotation_marker(true, Some(&ready)), "");
    assert_eq!(annotation_marker(false, None), "");
    assert_eq!(annotation_marker(false, Some(&ready)), " a:3");
    assert_eq!(annotation_marker(false, Some(&AnnotationStatus::Off)), "");
    assert_eq!(
        annotation_marker(false, Some(&AnnotationStatus::NoFindings)),
        ""
    );
}

#[test]
fn resource_summary_is_compact_and_honest() {
    let usage = ResourceUsage {
        memory_bytes: 94_371_840,
        cpu_percent: 12.0,
        children: 3,
    };
    assert_eq!(resource_summary(&usage), "90.0 MiB · 12% · 3p");
    assert_eq!(resource_summary(&ResourceUsage::default()), "0 B · 0% · 0p");
}

//! The mux severity view filters the annotation marker to alto and medio.
//!
//! It changes only what a pane title counts. The stored observation, the agent
//! sidebar, profiles and tmux-pure mode keep their existing contracts: no
//! notes, paths or candidate hashes reach the border.

use std::process::Command;

use harpe_tui::annotations::{marker_with, AnnotationSeverity, AnnotationStatus, AnnotationView};
use harpe_tui::mux_run::annotation_marker_severity;

fn ready() -> AnnotationStatus {
    AnnotationStatus::Ready(AnnotationView {
        findings: 5,
        high: 1,
        medium: 2,
        low: 2,
        candidate: "01234567".to_owned(),
    })
}

#[test]
fn the_high_view_counts_only_alto_and_medio() {
    let status = ready();
    assert_eq!(marker_with(&status, AnnotationSeverity::All), " a:5");
    assert_eq!(marker_with(&status, AnnotationSeverity::High), " a:3");
    assert_eq!(marker_with(&status, AnnotationSeverity::High), " a:3");
}

#[test]
fn the_high_view_never_copies_free_text() {
    let marker = marker_with(&ready(), AnnotationSeverity::High);
    assert!(!marker.contains("01234567"));
    assert!(!marker.contains("src/"));
    assert!(marker
        .chars()
        .all(|c| c.is_ascii_digit() || c == ' ' || c == ':' || c == 'a'));
}

#[test]
fn the_high_view_keeps_quiet_and_error_statuses_quiet() {
    for status in [
        AnnotationStatus::Off,
        AnnotationStatus::NoFindings,
        AnnotationStatus::Error {
            message: "API_KEY at C:/temp/review-findings.json".to_owned(),
        },
    ] {
        assert_eq!(marker_with(&status, AnnotationSeverity::High), "");
    }
    let empty = AnnotationStatus::Ready(AnnotationView {
        findings: 4,
        high: 0,
        medium: 0,
        low: 4,
        candidate: "01234567".to_owned(),
    });
    assert_eq!(marker_with(&empty, AnnotationSeverity::High), " a:0");
}

#[test]
fn the_mux_marker_respects_plain_and_the_severity_choice() {
    let status = ready();
    assert_eq!(
        annotation_marker_severity(false, Some(&status), AnnotationSeverity::High),
        " a:3"
    );
    assert_eq!(
        annotation_marker_severity(true, Some(&status), AnnotationSeverity::High),
        ""
    );
    assert_eq!(
        annotation_marker_severity(false, None, AnnotationSeverity::High),
        ""
    );
    assert_eq!(
        annotation_marker_severity(false, Some(&status), AnnotationSeverity::All),
        " a:5"
    );
}

#[test]
fn the_mux_help_exposes_the_severity_choice() {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["mux", "--help"])
        .output()
        .expect("run harpe mux --help");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("--severity"), "{stdout}");
    assert!(stdout.contains("all"), "{stdout}");
    assert!(stdout.contains("high"), "{stdout}");
}

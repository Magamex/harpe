//! Contracts for the read-only annotation view in the agent sidebar.
//!
//! Reviewer findings are hand-editable JSON. The sidebar counts severities and
//! shows the current review hash; it never copies notes, files or prose into a
//! title and never writes anything.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use harpe_tui::annotations::{
    format_annotations, marker, observe, AnnotationStatus, AnnotationWatcher, FINDINGS_FILE,
};

fn temp(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "harpe-annotations-test-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn candidate() -> String {
    "0123456789abcdef".repeat(4)
}

fn findings(severities: &[&str], note: &str) -> String {
    let rows = severities
        .iter()
        .enumerate()
        .map(|(index, severity)| {
            format!(
                "{{\"lens\":\"lente{index}\",\"severity\":\"{severity}\",\"file\":\"src/x.rs\",\"note\":\"{note}\"}}"
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("{{\"schema\":\"harpe-review-findings/v1\",\"findings\":[{rows}]}}")
}

fn write(dir: &Path, body: &str) {
    fs::write(dir.join(FINDINGS_FILE), body).unwrap();
}

#[test]
fn an_absent_findings_file_is_a_quiet_status() {
    let dir = temp("vacio");
    let status = observe(&dir, Some(&candidate()));
    assert_eq!(status, AnnotationStatus::NoFindings);
    assert_eq!(format_annotations(&status), "sin anotaciones");
    assert_eq!(marker(&status), "");
    assert!(!dir.join(FINDINGS_FILE).exists());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn severities_are_counted_without_copying_notes() {
    let dir = temp("conteo");
    write(
        &dir,
        &findings(
            &["alto", "medio", "medio", "bajo"],
            "nota que no debe aparecer",
        ),
    );
    let status = observe(&dir, Some(&candidate()));
    let AnnotationStatus::Ready(view) = &status else {
        panic!("expected ready status: {status:?}");
    };
    assert_eq!(view.findings, 4);
    assert_eq!(view.high, 1);
    assert_eq!(view.medium, 2);
    assert_eq!(view.low, 1);
    assert_eq!(view.candidate, "01234567");

    let text = format_annotations(&status);
    assert!(text.contains("4 hallazgos"), "{text}");
    assert!(text.contains("1 alto"), "{text}");
    assert!(text.contains("2 medio"), "{text}");
    assert!(text.contains("1 bajo"), "{text}");
    assert!(text.contains("01234567"), "{text}");
    assert!(!text.contains("nota que no debe aparecer"), "{text}");
    assert!(!text.contains("src/x.rs"), "{text}");
    assert_eq!(marker(&status), " a:4");

    let before = fs::read(dir.join(FINDINGS_FILE)).unwrap();
    observe(&dir, None);
    assert_eq!(fs::read(dir.join(FINDINGS_FILE)).unwrap(), before);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_missing_or_invalid_review_hash_is_reported_honestly() {
    let dir = temp("hash");
    write(&dir, &findings(&["alto"], "nota"));
    let status = observe(&dir, None);
    let AnnotationStatus::Ready(view) = &status else {
        panic!("expected ready status: {status:?}");
    };
    assert_eq!(view.candidate, "sin candidato");
    assert!(format_annotations(&status).contains("sin candidato"));

    let status = observe(&dir, Some("no-es-un-hash"));
    let AnnotationStatus::Ready(view) = &status else {
        panic!("expected ready status: {status:?}");
    };
    assert_eq!(view.candidate, "sin candidato");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_broken_findings_file_is_a_bounded_error_without_secrets() {
    let dir = temp("roto");
    write(&dir, &findings(&["alto"], "API_KEY=abcdef1234567890"));
    let status = observe(&dir, Some(&candidate()));
    let AnnotationStatus::Error { message } = &status else {
        panic!("expected error status: {status:?}");
    };
    assert!(message.chars().count() <= 160);
    assert!(!message.contains('\n'));
    assert!(!message.contains("API_KEY"), "{message}");
    assert_eq!(format_annotations(&status), format!("error: {message}"));
    assert_eq!(marker(&status), "");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn state_without_findings_reports_a_quiet_annotation_status() {
    let work = temp("cli-vacio");
    let repo = work.join("repo");
    let dir = work.join("harpe");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&dir).unwrap();
    let _ = Command::new("git").args(["init", "-q"]).arg(&repo).status();
    fs::write(repo.join("auth.rs"), "fn session() {}").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["workflow", "--dir"])
        .arg(&dir)
        .args(["state", "--repo"])
        .arg(&repo)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["annotations"]["kind"], "no_findings");
    assert!(!dir.join(FINDINGS_FILE).exists());
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn state_reports_counts_and_the_frozen_candidate_prefix() {
    let work = temp("cli-conteo");
    let repo = work.join("repo");
    let dir = work.join("harpe");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&dir).unwrap();
    let _ = Command::new("git").args(["init", "-q"]).arg(&repo).status();
    fs::write(repo.join("auth.rs"), "fn session() {}").unwrap();
    write(
        &dir,
        &findings(&["alto", "medio", "bajo"], "SECRETO=abc123"),
    );

    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["workflow", "--dir"])
        .arg(&dir)
        .args(["state", "--repo"])
        .arg(&repo)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["annotations"]["kind"], "ready");
    assert_eq!(json["annotations"]["findings"], 3);
    assert_eq!(json["annotations"]["high"], 1);
    assert_eq!(json["annotations"]["medium"], 1);
    assert_eq!(json["annotations"]["low"], 1);
    let review = json["review"]["candidate"].as_str().unwrap();
    let short = &review[..8];
    assert_eq!(json["annotations"]["candidate"], short);
    assert!(!text.contains("SECRETO"), "{text}");
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn state_hides_annotations_when_the_profile_turns_review_off() {
    let work = temp("cli-off");
    let repo = work.join("repo");
    let dir = work.join("harpe");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&dir).unwrap();
    let _ = Command::new("git").args(["init", "-q"]).arg(&repo).status();
    fs::write(repo.join("auth.rs"), "fn session() {}").unwrap();
    write(&dir, &findings(&["alto"], "nota"));
    fs::write(
        dir.join("profile.json"),
        "{\"schema\":\"harpe-profile/v1\",\"project\":\"minimo\",\"panels\":{}}",
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["workflow", "--dir"])
        .arg(&dir)
        .args(["state", "--repo"])
        .arg(&repo)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["annotations"]["kind"], "off");
    assert_eq!(json["review"]["kind"], "off");
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn the_watcher_caches_for_five_seconds_and_off_never_reads() {
    let dir = temp("cache");
    write(&dir, &findings(&["bajo"], "nota"));
    let interval = Duration::from_secs(5);
    let mut watcher = AnnotationWatcher::new(dir.clone(), interval);
    let now = Instant::now();
    assert_eq!(
        watcher.current(now, false, Some(&candidate())),
        AnnotationStatus::Off
    );
    assert_eq!(
        watcher.current(now, true, Some(&candidate())),
        observe(&dir, Some(&candidate()))
    );
    assert_eq!(
        watcher.current(now + interval / 2, true, None),
        observe(&dir, Some(&candidate()))
    );

    write(&dir, &findings(&["alto", "alto"], "otra nota"));
    assert_eq!(
        watcher.current(now + interval, true, Some(&candidate())),
        observe(&dir, Some(&candidate()))
    );
    fs::remove_dir_all(&dir).unwrap();
}

//! Contracts for the read-only delegation trace in the agent sidebar.
//!
//! The audit is a hand-off artifact, not a source of instructions. The sidebar
//! counts declared actions and human verdicts; tokens, notes, worktrees and
//! hashes never reach a row, a detail line or a pane title.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use harpe_tui::trace::{
    format_trace, marker, observe, TraceStatus, TraceSummary, TraceWatcher, AUDIT_FILE,
};

fn temp(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "harpe-delegation-sidebar-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn hash(seed: char) -> String {
    seed.to_string().repeat(64)
}

fn audit_line(action: &str, extra: &str) -> String {
    format!("{{\"action\":\"{action}\",\"date\":\"2026-11-27\",{extra}}}")
}

fn write_audit(dir: &Path, lines: &[String]) {
    fs::write(dir.join(AUDIT_FILE), format!("{}\n", lines.join("\n"))).unwrap();
}

#[test]
fn an_absent_audit_is_a_quiet_status() {
    let dir = temp("vacio");
    assert_eq!(observe(&dir), TraceStatus::NoEvents);
    assert_eq!(format_trace(&TraceStatus::NoEvents), "sin delegaciones");
    assert_eq!(marker(&TraceStatus::NoEvents), "");
    assert!(!dir.join(AUDIT_FILE).exists());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn declared_actions_and_verdicts_are_counted_without_free_text() {
    let dir = temp("conteo");
    let candidate = hash('a');
    write_audit(
        &dir,
        &[
            audit_line(
                "apply",
                &format!(
                    "\"reason\":\"explorar\",\"candidate\":\"{candidate}\",\"worktree\":\"C:/temp/wt\",\"note\":\"API_KEY=abcdef123456\""
                ),
            ),
            audit_line("launch", "\"panels\":1"),
            audit_line("outcome", "\"verdict\":\"valio\""),
            audit_line("outcome", "\"verdict\":\"no_valio\""),
            audit_line("outcome", "\"verdict\":\"incierto\""),
            audit_line("remove", "\"worktree\":\"C:/temp/wt\""),
        ],
    );

    let status = observe(&dir);
    let TraceStatus::Ready(view) = &status else {
        panic!("expected ready status: {status:?}");
    };
    assert_eq!(view.events, 6);
    assert_eq!(view.apply, 1);
    assert_eq!(view.launch, 1);
    assert_eq!(view.outcome, 3);
    assert_eq!(view.remove, 1);
    assert_eq!(view.valio, 1);
    assert_eq!(view.no_valio, 1);
    assert_eq!(view.incierto, 1);
    assert_eq!(view.hidden, 0);
    assert_eq!(view.unreadable, 0);

    let text = format_trace(&status);
    assert!(text.contains("6 eventos"), "{text}");
    assert!(text.contains("1 aplicar"), "{text}");
    assert!(text.contains("1 lanzar"), "{text}");
    assert!(text.contains("3 resultado"), "{text}");
    assert!(text.contains("1 cerrar"), "{text}");
    assert!(text.contains("1 valio"), "{text}");
    assert!(text.contains("1 no valio"), "{text}");
    assert!(text.contains("1 incierto"), "{text}");
    assert!(!text.contains("API_KEY"), "{text}");
    assert!(!text.contains("C:/temp/wt"), "{text}");
    assert!(!text.contains(&candidate), "{text}");
    assert_eq!(marker(&status), " d:6");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn noisy_lines_are_counted_without_becoming_events() {
    let dir = temp("ruido");
    let mut lines = (0..45)
        .map(|_| audit_line("apply", "\"worktree\":\"C:/temp/wt\""))
        .collect::<Vec<_>>();
    lines.push("no es json".to_owned());
    lines.push("{\"action\":\"desconocida\"}".to_owned());
    write_audit(&dir, &lines);

    let status = observe(&dir);
    let TraceStatus::Ready(view) = &status else {
        panic!("expected ready status: {status:?}");
    };
    assert_eq!(view.events, 40);
    assert_eq!(view.hidden, 5);
    assert_eq!(view.unreadable, 2);
    let text = format_trace(&status);
    assert!(text.contains("40 eventos"), "{text}");
    assert!(text.contains("5 ocultos"), "{text}");
    assert!(text.contains("2 ilegibles"), "{text}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_unreadable_audit_is_a_bounded_error() {
    let dir = temp("roto");
    fs::write(dir.join(AUDIT_FILE), [0xff, 0xfe, 0x00]).unwrap();
    let status = observe(&dir);
    let TraceStatus::Error { message } = &status else {
        panic!("expected error status: {status:?}");
    };
    assert!(message.chars().count() <= 160);
    assert!(!message.contains('\n'));
    assert_eq!(format_trace(&status), format!("error: {message}"));
    assert_eq!(marker(&status), "");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_watcher_caches_for_five_seconds_and_off_never_reads() {
    let dir = temp("cache");
    write_audit(&dir, &[audit_line("apply", "\"worktree\":\"C:/temp/wt\"")]);
    let interval = Duration::from_secs(5);
    let mut watcher = TraceWatcher::new(dir.clone(), interval);
    let now = Instant::now();
    assert_eq!(watcher.current(now, false), TraceStatus::Off);
    let first = watcher.current(now, true);
    assert_eq!(first, observe(&dir));

    write_audit(
        &dir,
        &[
            audit_line("apply", "\"worktree\":\"C:/temp/wt\""),
            audit_line("outcome", "\"verdict\":\"valio\""),
        ],
    );
    assert_eq!(watcher.current(now + interval / 2, true), first);
    assert_eq!(watcher.current(now + interval, true), observe(&dir));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_copied_summary_holds_only_numbers() {
    let view = TraceSummary {
        events: 3,
        apply: 1,
        launch: 1,
        outcome: 1,
        remove: 0,
        valio: 1,
        no_valio: 0,
        incierto: 0,
        hidden: 0,
        unreadable: 0,
    };
    let json = serde_json::to_string(&view).unwrap();
    assert!(json.contains("\"events\":3"));
    assert!(!json.contains("api_key"));
    assert!(!json.contains("token"));
}

fn state(root: &Path, repo: &Path, extra: &[&str]) -> serde_json::Value {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["workflow", "--dir"])
        .arg(root)
        .args(["state", "--repo"])
        .arg(repo)
        .args(extra)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    serde_json::from_str(&text).unwrap()
}

#[test]
fn workflow_state_exposes_the_same_bounded_trace() {
    let work = temp("cli");
    let repo = work.join("repo");
    let dir = work.join("harpe");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&dir).unwrap();
    let _ = Command::new("git").args(["init", "-q"]).arg(&repo).status();
    fs::write(repo.join("auth.rs"), "fn session() {}").unwrap();
    assert_eq!(state(&dir, &repo, &[])["trace"]["kind"], "no_events");

    write_audit(
        &dir,
        &[
            audit_line("apply", &format!("\"candidate\":\"{}\"", hash('a'))),
            audit_line("outcome", "\"verdict\":\"valio\""),
        ],
    );
    let json = state(&dir, &repo, &[]);
    assert_eq!(json["trace"]["kind"], "ready");
    assert_eq!(json["trace"]["events"], 2);
    assert_eq!(json["trace"]["apply"], 1);
    assert_eq!(json["trace"]["outcome"], 1);
    assert_eq!(json["trace"]["valio"], 1);

    fs::write(
        dir.join("profile.json"),
        "{\"schema\":\"harpe-profile/v1\",\"project\":\"minimo\",\"panels\":{}}",
    )
    .unwrap();
    assert_eq!(state(&dir, &repo, &[])["trace"]["kind"], "off");

    fs::write(
        dir.join("profile.json"),
        "{\"schema\":\"harpe-profile/v1\",\"project\":\"riguroso\",\"panels\":{\"s1\":\"off\"}}",
    )
    .unwrap();
    assert_eq!(
        state(&dir, &repo, &["--panel", "s1"])["trace"]["kind"],
        "off"
    );
    assert_eq!(
        state(&dir, &repo, &["--panel", "s2"])["trace"]["kind"],
        "ready"
    );

    let before = fs::read(dir.join(AUDIT_FILE)).unwrap();
    state(&dir, &repo, &[]);
    assert_eq!(fs::read(dir.join(AUDIT_FILE)).unwrap(), before);
    fs::remove_dir_all(&work).unwrap();
}

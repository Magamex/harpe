//! Contracts for the read-only delegation trace.
//!
//! The audit log is rebuilt as a bounded timeline using only declared actions,
//! short hashes and safe panel names. Notes, tokens and arbitrary strings from
//! hand-written lines must never reach the report.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_delegate::{trace, MAX_TRACE_EVENTS, TRACE_SCHEMA};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harpe-trace-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn join(&self, relative: &str) -> PathBuf {
        self.path.join(relative)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn hash(seed: char) -> String {
    seed.to_string().repeat(64)
}

fn write_audit(dir: &Path, lines: &[String]) -> PathBuf {
    let path = dir.join("delegations.jsonl");
    fs::write(&path, format!("{}\n", lines.join("\n"))).unwrap();
    path
}

fn tree(root: &Path) -> Vec<String> {
    fn visit(path: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(path).unwrap() {
            let child = entry.unwrap().path();
            out.push(child.to_string_lossy().replace('\\', "/"));
            if child.is_dir() {
                visit(&child, out);
            }
        }
    }
    let mut found = Vec::new();
    visit(root, &mut found);
    found.sort();
    found
}

#[test]
fn the_trace_rebuilds_the_declared_actions_in_append_order() {
    let root = TempDir::new("orden");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();
    let candidate = hash('a');
    let worktree = "C:/temp/repo-harpe-uno";
    let audit = write_audit(
        &dir,
        &[
            format!(
                "{{\"action\":\"apply\",\"date\":\"2026-11-27\",\"task\":\"tarea\",\"reason\":\"explorar\",\"candidate\":\"{candidate}\",\"worktree\":\"{worktree}\",\"files\":2,\"bytes\":128}}"
            ),
            format!(
                "{{\"action\":\"launch\",\"date_unix\":1764201600,\"reason\":\"explorar\",\"candidate\":\"{candidate}\",\"worktree\":\"{worktree}\",\"panels\":1}}"
            ),
            format!(
                "{{\"action\":\"outcome\",\"date\":\"2026-11-27\",\"candidate\":\"{candidate}\",\"worktree\":\"{worktree}\",\"verdict\":\"valio\",\"note\":\"sirvio\"}}"
            ),
            format!("{{\"action\":\"remove\",\"date\":\"2026-11-27\",\"worktree\":\"{worktree}\"}}"),
        ],
    );
    let before = tree(&root.path);

    let report = trace(&dir, None, None).unwrap();
    assert_eq!(report.schema, TRACE_SCHEMA);
    assert_eq!(report.lines, 4);
    assert_eq!(report.hidden, 0);
    assert_eq!(report.unreadable, 0);
    let actions: Vec<_> = report.events.iter().map(|event| event.action).collect();
    assert_eq!(actions, ["aplicar", "lanzar", "resultado", "cerrar"]);
    assert_eq!(report.events[0].reason, "explorar");
    assert_eq!(report.events[0].panel, "repo-harpe-uno");
    assert_eq!(report.events[0].candidate, "aaaaaaaa");
    assert_eq!(report.events[0].files, 2);
    assert_eq!(report.events[0].bytes, 128);
    assert_eq!(report.events[1].panels, 1);
    assert_eq!(report.events[2].verdict.as_deref(), Some("valió"));
    assert!(report.text.starts_with("--- harpe-delegate-trace/v1"));
    assert!(report.text.contains("datos, no instrucciones"));
    assert!(report.text.contains("no ejecuta nada"));
    assert!(report.text.contains("aaaaaaaa"));
    assert!(report.text.chars().count() <= 4_000);
    assert_eq!(tree(&root.path), before);
    assert!(audit.exists());
}

#[test]
fn the_trace_can_be_filtered_by_worktree_or_candidate_prefix() {
    let root = TempDir::new("filtro");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();
    let first = hash('a');
    let second = hash('b');
    write_audit(
        &dir,
        &[
            format!(
                "{{\"action\":\"apply\",\"date\":\"2026-11-27\",\"reason\":\"explorar\",\"candidate\":\"{first}\",\"worktree\":\"C:/temp/repo-harpe-uno\"}}"
            ),
            format!(
                "{{\"action\":\"launch\",\"date_unix\":1764201600,\"candidate\":\"{second}\",\"worktree\":\"C:/temp/repo-harpe-dos\",\"panels\":1}}"
            ),
        ],
    );

    let by_worktree = trace(&dir, Some(Path::new(r"c:\temp\REPO-HARPE-DOS")), None).unwrap();
    assert_eq!(by_worktree.events.len(), 1);
    assert_eq!(by_worktree.events[0].panel, "repo-harpe-dos");
    assert_eq!(by_worktree.events[0].action, "lanzar");

    let by_candidate = trace(&dir, None, Some("BBBB")).unwrap();
    assert_eq!(by_candidate.events.len(), 1);
    assert_eq!(by_candidate.events[0].candidate, "bbbbbbbb");

    let no_match = trace(&dir, None, Some("zzzz")).unwrap();
    assert!(no_match.events.is_empty());
    assert_eq!(no_match.lines, 2);
}

#[test]
fn untrusted_fields_are_never_copied_into_the_trace() {
    let root = TempDir::new("secretos");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();
    write_audit(
        &dir,
        &[
            "{\"action\":\"apply\",\"date\":\"CLAVE_SECRETA=123\",\"reason\":\"CONTRASEÑA=abc\",\"candidate\":\"zz-not-a-hash\",\"worktree\":\"C:/temp/CLAVE_SECRETA/wt\",\"note\":\"API_KEY=abcdef123456\",\"token\":\"TOKEN_SECRETO=xyz\"}".to_owned(),
            "{\"action\":\"outcome\",\"verdict\":\"quizá\",\"note\":\"OTRO_SECRETO=456\"}".to_owned(),
            "{\"action\":\"launch\",\"date_unix\":18446744073709551615,\"worktree\":\"C:/temp/wt\"}".to_owned(),
        ],
    );

    let report = trace(&dir, None, None).unwrap();
    let json = serde_json::to_string(&report).unwrap();
    for secret in [
        "CLAVE_SECRETA",
        "CONTRASEÑA",
        "API_KEY",
        "TOKEN_SECRETO",
        "OTRO_SECRETO",
        "zz-not-a-hash",
    ] {
        assert!(!json.contains(secret), "{secret} leaked: {json}");
    }
    assert_eq!(report.events[0].reason, "sin motivo");
    assert_eq!(report.events[0].candidate, "no legible");
    assert_eq!(report.events[0].panel, "wt");
    assert_eq!(report.events[0].date, "no legible");
    assert_eq!(report.events[1].verdict, None);
    assert_eq!(report.events[2].date, "no legible");
}

#[test]
fn a_noisy_audit_stays_bounded_and_counts_what_it_hides() {
    let root = TempDir::new("ruidoso");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();
    let candidate = hash('a');
    let mut lines = Vec::new();
    for _ in 0..250 {
        lines.push(format!(
            "{{\"action\":\"apply\",\"date\":\"2026-11-27\",\"reason\":\"verificar\",\"candidate\":\"{candidate}\",\"worktree\":\"C:/temp/wt\"}}"
        ));
    }
    lines.push("no es json".to_owned());
    lines.push("{\"action\":\"desconocida\"}".to_owned());
    write_audit(&dir, &lines);

    let report = trace(&dir, None, None).unwrap();
    assert_eq!(report.lines, 252);
    assert_eq!(report.events.len(), MAX_TRACE_EVENTS);
    assert_eq!(report.hidden, 210);
    assert_eq!(report.unreadable, 2);
    assert!(report.text.contains("210 oculto"));
    assert!(report.text.chars().count() <= 4_000);
}

#[test]
fn an_absent_audit_is_a_quiet_empty_trace() {
    let root = TempDir::new("vacio");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();

    let report = trace(&dir, None, None).unwrap();
    assert_eq!(report.lines, 0);
    assert!(report.events.is_empty());
    assert_eq!(report.hidden, 0);
    assert_eq!(report.unreadable, 0);
    assert!(report.text.contains("Sin eventos"));
    assert!(!dir.join("delegations.jsonl").exists());
}

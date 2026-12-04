//! Contracts for decision 0088: the read-only delegation inventory.
//!
//! `list` groups one row per `(worktree, candidate)` pair, never interprets a
//! `remove` line, screens the worktree route before it crosses, and reports
//! bounded totals without writing anything.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_delegate::{list, LIST_SCHEMA, MAX_LIST_ROWS};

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
            "harpe-delegate-list-{label}-{}-{nanos}",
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

fn hash(seed: usize) -> String {
    format!("{seed:064x}")
}

fn route(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// A worktree that satisfies the same predicate as `validate_target`.
fn panel(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join(".git"), "gitdir: x\n").unwrap();
    path
}

fn entry(action: &str, worktree: &str, candidate: &str, extra: &str) -> String {
    format!(
        "{{\"schema\":\"harpe-delegate/v1\",\"action\":\"{action}\",\
         \"date\":\"2026-11-30\",\"worktree\":\"{}\",\"candidate\":\"{candidate}\"{extra}}}",
        worktree.replace('\\', "/")
    )
}

fn write_audit(dir: &Path, lines: &[String]) {
    fs::create_dir_all(dir).unwrap();
    let mut body = lines.join("\n");
    body.push('\n');
    fs::write(dir.join("delegations.jsonl"), body).unwrap();
}

fn find<'a>(rows: &'a [harpe_delegate::ListRow], candidate: &str) -> &'a harpe_delegate::ListRow {
    rows.iter()
        .find(|row| row.candidate == candidate)
        .unwrap_or_else(|| panic!("no row for candidate {candidate}"))
}

fn tree(root: &Path) -> Vec<String> {
    fn visit(path: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            let child = entry.path();
            out.push(child.to_string_lossy().replace('\\', "/"));
            if child.is_dir() {
                visit(&child, out);
            }
        }
    }
    let mut found = Vec::new();
    if root.exists() {
        visit(root, &mut found);
    }
    found.sort();
    found
}

#[test]
fn every_row_has_its_declared_state_and_the_totals_count_them_all() {
    let root = TempDir::new("estados");
    let dir = root.join("harpe");
    let en_curso = panel(&root.path, "panel-curso");
    let aplicada = panel(&root.path, "panel-aplicada");
    let resultado = panel(&root.path, "panel-resultado");
    let ausente = root.join("panel-ausente");
    let body = vec![
        entry(
            "apply",
            &route(&en_curso),
            &hash(1),
            ",\"approved\":true,\"reason\":\"explorar\",\"files\":2,\"bytes\":20",
        ),
        entry(
            "launch",
            &route(&en_curso),
            &hash(1),
            ",\"approved\":true,\"reason\":\"explorar\",\"paneles\":1",
        ),
        entry(
            "apply",
            &route(&aplicada),
            &hash(2),
            ",\"approved\":true,\"reason\":\"verificar\",\"files\":1,\"bytes\":5",
        ),
        entry(
            "apply",
            &route(&resultado),
            &hash(3),
            ",\"approved\":true,\"reason\":\"paralelo\",\"files\":3,\"bytes\":30",
        ),
        entry(
            "outcome",
            &route(&resultado),
            &hash(3),
            ",\"verdict\":\"valio\"",
        ),
        entry(
            "apply",
            &route(&ausente),
            &hash(4),
            ",\"approved\":true,\"reason\":\"explorar\",\"files\":4,\"bytes\":40",
        ),
        entry(
            "apply",
            "panel-relativo",
            &hash(5),
            ",\"approved\":true,\"reason\":\"explorar\"",
        ),
    ];
    write_audit(&dir, &body);

    let inventory = list(&dir).unwrap();
    assert_eq!(inventory.schema, LIST_SCHEMA);
    assert_eq!(inventory.delegaciones, 5);
    assert_eq!(inventory.activas, 3);
    assert_eq!(inventory.ausentes, 1);
    assert_eq!(inventory.sin_ruta, 1);
    assert_eq!(inventory.con_resultado, 1);
    assert_eq!(inventory.sin_resultado, 4);
    assert_eq!(inventory.paneles, 1);
    assert_eq!(inventory.archivos, 10);
    assert_eq!(inventory.bytes, 95);
    assert_eq!(inventory.ocultas, 0);
    assert!(inventory.ilegibles == 0 && inventory.warnings.is_empty());

    let estados: Vec<&str> = inventory.rows.iter().map(|row| row.estado).collect();
    assert_eq!(
        estados,
        vec![
            "en curso",
            "aplicada",
            "con resultado",
            "ausente",
            "sin ruta"
        ]
    );
    let en_curso_row = find(&inventory.rows, &hash(1));
    assert_eq!(en_curso_row.worktree, route(&en_curso));
    assert_eq!(en_curso_row.existe, Some(true));
    assert_eq!(en_curso_row.paneles, 1);
    assert_eq!(en_curso_row.reason, "explorar");
    assert_eq!(en_curso_row.date, "2026-11-30");
    assert_eq!(en_curso_row.verdict, None);

    let resultado_row = find(&inventory.rows, &hash(3));
    assert_eq!(resultado_row.estado, "con resultado");
    assert_eq!(resultado_row.verdict.as_deref(), Some("valió"));

    let ausente_row = find(&inventory.rows, &hash(4));
    assert_eq!(ausente_row.existe, Some(false));
    assert_eq!(ausente_row.estado, "ausente");

    let sin_ruta_row = find(&inventory.rows, &hash(5));
    assert_eq!(sin_ruta_row.worktree, "sin ruta");
    assert_eq!(sin_ruta_row.existe, None);
    assert!(inventory.text.contains("en curso"), "{}", inventory.text);

    // Notes, tokens and prompts never cross; the task id is declared data.
    let json = serde_json::to_value(&inventory).unwrap();
    let row = &json["rows"][0];
    for field in ["note", "token", "prompt", "handoff"] {
        assert!(row.get(field).is_none(), "field {field} leaked");
    }
    assert!(row["task"].is_null(), "no task on this audit");
}

#[test]
fn a_remove_line_neither_creates_a_row_nor_closes_the_pair() {
    let root = TempDir::new("remove");
    let dir = root.join("harpe");
    let live = panel(&root.path, "panel-vivo");
    let ghost = root.join("panel-fantasma");
    let body = vec![
        entry(
            "apply",
            &route(&live),
            &hash(5),
            ",\"approved\":true,\"reason\":\"explorar\",\"files\":1,\"bytes\":1",
        ),
        entry(
            "apply",
            &route(&ghost),
            &hash(6),
            ",\"approved\":true,\"reason\":\"explorar\",\"files\":1,\"bytes\":1",
        ),
        entry("remove", &route(&live), "", ",\"approved\":true"),
        entry("remove", &route(&ghost), "", ",\"approved\":true"),
    ];
    write_audit(&dir, &body);

    let inventory = list(&dir).unwrap();
    assert_eq!(inventory.delegaciones, 2);
    assert_eq!(inventory.rows.len(), 2);
    assert!(inventory
        .rows
        .iter()
        .all(|row| row.candidate != "no legible"));
    // The leftover worktree stays visible as applied: `remove` closes nothing.
    assert_eq!(find(&inventory.rows, &hash(5)).estado, "aplicada");

    fs::remove_dir_all(&live).unwrap();
    let after = list(&dir).unwrap();
    assert_eq!(after.delegaciones, 2);
    assert_eq!(find(&after.rows, &hash(5)).estado, "ausente");
    assert_eq!(find(&after.rows, &hash(6)).estado, "ausente");
}

#[test]
fn rows_are_ordered_by_priority_and_the_visible_list_is_bounded() {
    let root = TempDir::new("limite");
    let dir = root.join("harpe");
    let mut body = Vec::new();
    for index in 0..11 {
        let path = panel(&root.path, &format!("panel-curso-{index:02}"));
        body.push(entry(
            "apply",
            &route(&path),
            &hash(index + 1),
            ",\"approved\":true,\"reason\":\"explorar\",\"files\":1,\"bytes\":1",
        ));
        body.push(entry(
            "launch",
            &route(&path),
            &hash(index + 1),
            ",\"approved\":true,\"reason\":\"explorar\",\"paneles\":1",
        ));
    }
    for index in 0..11 {
        let path = panel(&root.path, &format!("panel-aplicada-{index:02}"));
        body.push(entry(
            "apply",
            &route(&path),
            &hash(100 + index),
            ",\"approved\":true,\"reason\":\"verificar\",\"files\":1,\"bytes\":2",
        ));
    }
    for index in 0..11 {
        let path = panel(&root.path, &format!("panel-resultado-{index:02}"));
        body.push(entry(
            "apply",
            &route(&path),
            &hash(200 + index),
            ",\"approved\":true,\"reason\":\"paralelo\",\"files\":1,\"bytes\":3",
        ));
        body.push(entry(
            "outcome",
            &route(&path),
            &hash(200 + index),
            ",\"verdict\":\"no_valio\"",
        ));
    }
    for index in 0..8 {
        let path = root.join(&format!("panel-ausente-{index:02}"));
        body.push(entry(
            "apply",
            &route(&path),
            &hash(300 + index),
            ",\"approved\":true,\"reason\":\"explorar\",\"files\":1,\"bytes\":4",
        ));
    }
    for index in 0..2 {
        let path = format!("repo-harpe-malo-{index:02}");
        body.push(entry(
            "apply",
            &path,
            &hash(400 + index),
            ",\"approved\":true,\"reason\":\"explorar\",\"files\":1,\"bytes\":5",
        ));
    }
    assert_eq!(body.len(), 43 + 11 + 11); // apply/launch pairs, results, applies
    write_audit(&dir, &body);

    let inventory = list(&dir).unwrap();
    assert_eq!(inventory.delegaciones, 43);
    assert_eq!(inventory.rows.len(), MAX_LIST_ROWS);
    assert_eq!(inventory.ocultas, 3);
    assert_eq!(inventory.activas, 33);
    assert_eq!(inventory.ausentes, 8);
    assert_eq!(inventory.sin_ruta, 2);
    assert_eq!(inventory.con_resultado, 11);
    assert_eq!(inventory.sin_resultado, 32);
    assert_eq!(inventory.paneles, 11);
    assert_eq!(inventory.archivos, 43);
    assert_eq!(inventory.bytes, 108);
    assert_eq!(inventory.rows[0].estado, "en curso");
    assert_eq!(inventory.rows[10].estado, "en curso");
    assert_eq!(inventory.rows[11].estado, "aplicada");
    assert_eq!(inventory.rows[21].estado, "aplicada");
    assert_eq!(inventory.rows[22].estado, "con resultado");
    assert_eq!(inventory.rows[32].estado, "con resultado");
    assert_eq!(inventory.rows[33].estado, "ausente");
    assert_eq!(inventory.rows[39].estado, "ausente");
    // Same state keeps the route order.
    let aplicadas: Vec<&str> = inventory.rows[11..22]
        .iter()
        .map(|row| row.worktree.as_str())
        .collect();
    let mut sorted = aplicadas.clone();
    sorted.sort_unstable();
    assert_eq!(aplicadas, sorted);
    assert!(inventory.text.chars().count() <= 4000);
    assert!(inventory.text.contains("ocultas: 3"), "{}", inventory.text);
}

#[test]
fn the_route_needs_approval_but_no_hash_and_accepts_wildcards() {
    let root = TempDir::new("pantalla");
    let dir = root.join("harpe");
    let ok = panel(&root.path, "panel-ok");
    let secret = panel(&root.path, "panel-ghp_abcdef");
    let wildcard = root.join("panel-?*x");
    let equals = root.join("panel=x");
    let long = root.join(&format!("panel-{}", "x".repeat(280)));
    let absent = root.join("panel-no-esta");
    let body = vec![
        entry(
            "apply",
            &route(&ok),
            &hash(1),
            ",\"approved\":true,\"reason\":\"explorar\"",
        ),
        entry(
            "apply",
            &route(&secret),
            &hash(2),
            ",\"approved\":true,\"reason\":\"explorar\"",
        ),
        entry(
            "apply",
            &route(&wildcard),
            &hash(3),
            ",\"approved\":true,\"reason\":\"explorar\"",
        ),
        entry(
            "apply",
            &route(&equals),
            &hash(4),
            ",\"approved\":true,\"reason\":\"explorar\"",
        ),
        entry(
            "apply",
            &route(&long),
            &hash(5),
            ",\"approved\":true,\"reason\":\"explorar\"",
        ),
        entry(
            "apply",
            "repo-harpe-relativo",
            &hash(6),
            ",\"approved\":true,\"reason\":\"explorar\"",
        ),
        // Explicit approval is required for the route; the hash is not.
        entry(
            "apply",
            &route(&ok),
            &hash(7),
            ",\"approved\":false,\"reason\":\"explorar\"",
        ),
        entry(
            "apply",
            &route(&ok),
            "zz",
            ",\"approved\":true,\"reason\":\"explorar\"",
        ),
        entry(
            "apply",
            &route(&absent),
            &hash(9),
            ",\"approved\":true,\"reason\":\"explorar\"",
        ),
    ];
    write_audit(&dir, &body);

    let inventory = list(&dir).unwrap();
    assert_eq!(inventory.delegaciones, 9);

    let ok_row = find(&inventory.rows, &hash(1));
    assert_eq!(ok_row.worktree, route(&ok));
    assert_eq!(ok_row.existe, Some(true));
    assert_eq!(ok_row.estado, "aplicada");

    let wildcard_row = find(&inventory.rows, &hash(3));
    assert_eq!(wildcard_row.worktree, route(&wildcard));
    assert_eq!(wildcard_row.existe, Some(false));
    assert_eq!(wildcard_row.estado, "ausente");

    for candidate in [&hash(2), &hash(4), &hash(5), &hash(6)] {
        let row = find(&inventory.rows, candidate);
        assert_eq!(row.estado, "sin ruta", "candidate {candidate}");
        assert_eq!(row.worktree, "sin ruta");
        assert_eq!(row.existe, None);
    }

    let unapproved = find(&inventory.rows, &hash(7));
    assert_eq!(unapproved.estado, "sin ruta");
    assert_eq!(unapproved.worktree, "sin ruta");
    assert_eq!(unapproved.existe, None);

    let invalid = find(&inventory.rows, "no legible");
    assert_eq!(invalid.worktree, route(&ok));
    assert_eq!(invalid.existe, Some(true));
    assert_eq!(invalid.estado, "aplicada");

    let absent_row = find(&inventory.rows, &hash(9));
    assert_eq!(absent_row.worktree, route(&absent));
    assert_eq!(absent_row.existe, Some(false));
    assert_eq!(absent_row.estado, "ausente");
}

#[test]
fn listing_is_read_only_and_an_absent_audit_is_quiet() {
    let root = TempDir::new("solo-lectura");
    let missing = root.join("sin-audit");

    let empty = list(&missing).unwrap();
    assert_eq!(empty.delegaciones, 0);
    assert!(empty.rows.is_empty());
    assert!(empty.warnings.is_empty());
    assert!(empty.text.contains("Sin delegaciones"));
    assert!(!missing.exists());

    let dir = root.join("harpe");
    let live = panel(&root.path, "panel-lectura");
    write_audit(
        &dir,
        &[entry(
            "apply",
            &route(&live),
            &hash(9),
            ",\"approved\":true,\"reason\":\"explorar\",\"files\":1,\"bytes\":1",
        )],
    );
    let body = fs::read_to_string(dir.join("delegations.jsonl")).unwrap();
    let before = tree(&root.path);
    list(&dir).unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("delegations.jsonl")).unwrap(),
        body
    );
    assert_eq!(tree(&root.path), before);
}

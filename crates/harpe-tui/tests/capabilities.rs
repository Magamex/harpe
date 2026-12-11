//! Capability overlay contracts: delegated headers, missing panels, runtime
//! refreshes, permission state and 64-column clipping.

use harpe_emulator::Modes;
use harpe_server::resources::ResourceUsage;
use harpe_server::session::SessionInfo;
use harpe_tui::capabilities::{self, Row, Source};

fn info(state: &str, delegated: bool, needs_decision: bool) -> SessionInfo {
    SessionInfo {
        id: "3f9a1c02".to_owned(),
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
        worktree: delegated.then(|| std::path::PathBuf::from("C:/repo/repo-harpe-t1-fan1")),
        repo: delegated.then(|| std::path::PathBuf::from("C:/repo")),
        cwd: None,
        title: None,
        declared: None,
    }
}

fn modes(bracketed_paste: bool, mouse: bool) -> Modes {
    Modes {
        app_cursor: true,
        bracketed_paste,
        focus: true,
        alt_screen: false,
        mouse_click: mouse,
        mouse_drag: false,
        mouse_motion: false,
        sgr_mouse: mouse,
    }
}

fn value(rows: &[Row], capability: &str) -> String {
    rows.iter()
        .find(|row| row.capability == capability)
        .map(|row| row.value.clone())
        .unwrap_or_default()
}

#[test]
fn a_delegated_panel_without_token_reports_its_worktree_and_missing_token() {
    let info = info("Working", true, false);
    let modes = modes(true, true);
    let rows = capabilities::rows(Some(&info), Some("opencode"), Some(&modes), false).unwrap();
    assert_eq!(value(&rows, "delegado"), "sí");
    assert_eq!(value(&rows, "worktree"), "repo-harpe-t1-fan1");
    assert_eq!(value(&rows, "token"), "ausente");
    let header = capabilities::header(&info);
    assert!(header.contains("estado: Working"));
    assert!(header.contains("delegado: sí"));
    assert!(header.contains("worktree: repo-harpe-t1-fan1"));

    let with_token = capabilities::rows(Some(&info), Some("opencode"), Some(&modes), true).unwrap();
    assert_eq!(value(&with_token, "token"), "presente");
}

#[test]
fn a_missing_or_dead_session_is_sin_panel_without_panicking() {
    assert_eq!(
        capabilities::rows(None, Some("opencode"), None, false).unwrap_err(),
        "sin panel"
    );
    let mut dead = info("Closed", true, false);
    dead.alive = false;
    assert_eq!(
        capabilities::rows(Some(&dead), Some("opencode"), None, false).unwrap_err(),
        "sin panel"
    );
    assert_eq!(capabilities::render("sin panel", &[], 64).len(), 1);
}

#[test]
fn refreshing_modes_changes_runtime_rows_and_keeps_static_ones() {
    let info = info("Working", false, false);
    let before = capabilities::rows(
        Some(&info),
        Some("opencode"),
        Some(&modes(false, false)),
        false,
    )
    .unwrap();
    let after = capabilities::rows(
        Some(&info),
        Some("opencode"),
        Some(&modes(true, true)),
        false,
    )
    .unwrap();
    assert_eq!(value(&before, "pegado"), "no");
    assert_eq!(value(&before, "mouse"), "no");
    assert_eq!(value(&after, "pegado"), "sí");
    assert_eq!(value(&after, "mouse"), "sí");
    for capability in ["instrucciones", "skills", "prompt inicial", "agente"] {
        let left = before
            .iter()
            .find(|row| row.capability == capability)
            .unwrap();
        let right = after
            .iter()
            .find(|row| row.capability == capability)
            .unwrap();
        assert_eq!(left, right, "{capability}");
    }
}

#[test]
fn waiting_permission_is_reported_as_a_runtime_state() {
    let info = info("WaitingPermission", false, true);
    let rows = capabilities::rows(
        Some(&info),
        Some("opencode"),
        Some(&modes(true, false)),
        false,
    )
    .unwrap();
    assert_eq!(value(&rows, "estado"), "WaitingPermission");
    assert_eq!(value(&rows, "permisos"), "sí");
    let permisos = rows
        .iter()
        .find(|row| row.capability == "permisos")
        .unwrap();
    assert_eq!(permisos.source, Source::Runtime);
}

/// AC-10: a declared block is not a permission; `capabilities` shows
/// `permisos: no` and its own `bloqueo` row.
#[test]
fn a_blocked_session_shows_bloqueo_and_no_permission() {
    let blocked = info("Blocked", false, true);
    let rows = capabilities::rows(
        Some(&blocked),
        Some("opencode"),
        Some(&modes(false, false)),
        false,
    )
    .unwrap();
    assert_eq!(value(&rows, "estado"), "Blocked");
    assert_eq!(value(&rows, "permisos"), "no");
    assert_eq!(value(&rows, "bloqueo"), "sí");

    let permission = info("WaitingPermission", false, true);
    let rows = capabilities::rows(
        Some(&permission),
        Some("opencode"),
        Some(&modes(false, false)),
        false,
    )
    .unwrap();
    assert_eq!(value(&rows, "permisos"), "sí");
    assert_eq!(value(&rows, "bloqueo"), "no");

    let working = info("Working", false, false);
    let rows = capabilities::rows(
        Some(&working),
        Some("opencode"),
        Some(&modes(false, false)),
        false,
    )
    .unwrap();
    assert_eq!(value(&rows, "permisos"), "no");
    assert_eq!(value(&rows, "bloqueo"), "no");
}

#[test]
fn render_fits_sixty_four_columns_without_extra_lines() {
    let info = info("Working", true, false);
    let rows = capabilities::rows(
        Some(&info),
        Some("opencode"),
        Some(&modes(true, true)),
        false,
    )
    .unwrap();
    let header = capabilities::header(&info);
    let lines = capabilities::render(&header, &rows, 64);
    assert_eq!(lines.len(), rows.len() + 1);
    assert!(lines.iter().all(|line| line.chars().count() <= 64));
    assert!(lines.iter().all(|line| !line.is_empty()));
    assert!(lines[0].starts_with("estado: Working"));
    assert!(lines[1].starts_with("agente"));
    assert!(lines.iter().any(|line| line.contains("verificado")));
}

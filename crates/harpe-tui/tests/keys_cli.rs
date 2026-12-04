//! The `harpe keys` control command is pure read-only text: no daemon, TUI,
//! config or file is involved, and each view prints only its own table.

use std::process::Command;

fn keys(args: &[&str]) -> (String, String, bool) {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .arg("keys")
        .args(args)
        .output()
        .expect("no se pudo ejecutar harpe keys");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.success(),
    )
}

#[test]
fn default_prints_the_three_tables_without_a_daemon() {
    let (stdout, stderr, ok) = keys(&[]);
    assert!(ok, "stderr: {stderr}");
    assert!(stderr.is_empty());
    for needle in [
        "mux",
        "agentes",
        "visor",
        "Prefijo Ctrl+B",
        "F4",
        "copiar el id",
        "filtra",
        "estado:",
        "flujo:",
        "paso:",
        "rev:",
        "a:",
        "d:",
        "delegado:",
        "prefijos con espacio",
        "en picker",
        "excluye",
        "V · L",
        "h historial",
        "G diff",
        "L ruta:línea",
        "C comparar",
        "i cola",
        "B difundir",
        "I bandeja",
        "K capacidades",
        "Y confianza",
        "O salida",
        "X buscar en el tab",
        "Z zoom",
        "H relevo",
        ": paleta",
        "m/M mueve",
        "</> mueve",
        ",/. reordena",
        "r/R renombra",
        "N nuevo",
    ] {
        assert!(stdout.contains(needle), "falta {needle}");
    }
    assert!(stdout.lines().count() > 30);
    assert!(stdout.lines().count() < 80);
}

#[test]
fn each_view_is_filtered_and_the_prefix_is_configurable() {
    let (viewer, _, ok) = keys(&["--view", "visor"]);
    assert!(ok);
    assert!(viewer.contains("F4"));
    assert!(!viewer.contains("Prefijo"));
    assert!(!viewer.contains("Ayuda de agentes"));

    let (agents, _, ok) = keys(&["--view", "agents"]);
    assert!(ok);
    assert!(agents.contains("Ayuda de agentes"));
    assert!(!agents.contains("Prefijo"));

    let (mux, _, ok) = keys(&["--view", "mux", "--prefix", "ctrl-a"]);
    assert!(ok);
    assert!(mux.contains("Prefijo ctrl-a"));
    assert!(!mux.contains("Ayuda del visor"));

    let (alias, _, ok) = keys(&["--view", "viewer"]);
    assert!(ok);
    assert_eq!(alias, viewer);
}

#[test]
fn an_unknown_view_is_rejected_without_printing_tables() {
    let (stdout, stderr, ok) = keys(&["--view", "nope"]);
    assert!(!ok);
    assert!(stdout.is_empty());
    assert!(stderr.contains("nope"));
}

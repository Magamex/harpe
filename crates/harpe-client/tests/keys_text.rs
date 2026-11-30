//! Contracts for the read-only key tables shared by `harpe keys` and the
//! overlays: bounded plain text, one table per view, no injected lines.

use harpe_client::help::{keys_lines, keys_text, KeyView, KEYS_MAX_CHARS, KEYS_MAX_LINES};

#[test]
fn all_views_are_complete_but_bounded() {
    let text = keys_text(&[KeyView::Mux, KeyView::Agents, KeyView::Viewer], "Ctrl+B");
    for needle in [
        "mux",
        "Prefijo Ctrl+B",
        "agentes",
        "Ayuda de agentes",
        "visor",
        "Ayuda del visor",
        "F4",
        "Ctrl+Shift+Q",
    ] {
        assert!(text.contains(needle), "falta {needle}");
    }
    assert!(text.lines().count() <= KEYS_MAX_LINES);
    assert!(text.chars().count() <= KEYS_MAX_CHARS);
    assert!(text.ends_with('\n'));
    assert!(!text.contains('\r'));
}

#[test]
fn one_view_never_leaks_another() {
    let mux = keys_text(&[KeyView::Mux], "Ctrl+B");
    assert!(mux.contains("Prefijo Ctrl+B"));
    assert!(!mux.contains("Ayuda del visor"));
    assert!(!mux.contains("Ayuda de agentes"));

    let agents = keys_text(&[KeyView::Agents], "Ctrl+B");
    assert!(agents.contains("Ayuda de agentes"));
    assert!(!agents.contains("Prefijo"));
    assert!(!agents.contains("F4"));

    let viewer = keys_text(&[KeyView::Viewer], "Ctrl+B");
    assert!(viewer.contains("F4"));
    assert!(!viewer.contains("Prefijo"));
    assert!(!viewer.contains("Ayuda de agentes"));
}

#[test]
fn a_prefix_cannot_inject_or_grow_the_table() {
    let normal = keys_lines(&[KeyView::Mux], "Ctrl+B").len();
    let injected = keys_text(&[KeyView::Mux], "Ctrl+B\nmalo\r\npeor");
    assert_eq!(injected.lines().count(), normal);
    let first = injected
        .lines()
        .find(|line| line.contains("Prefijo"))
        .unwrap();
    for needle in ["Ctrl+B", "malo", "peor"] {
        assert!(first.contains(needle), "el prefijo perdió {needle}");
    }
    assert!(!injected.lines().skip(2).any(|line| line.contains("malo")));

    let long = keys_text(&[KeyView::Mux], &"x".repeat(200));
    assert_eq!(long.lines().count(), normal);
    assert!(long.contains('…'));
    assert!(long.chars().count() <= KEYS_MAX_CHARS);
}

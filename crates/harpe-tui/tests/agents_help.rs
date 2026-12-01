//! Contracts for the sidebar's `?` help: bounded keys, toggle semantics and a
//! render overlay that does not depend on a daemon or any session state.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use harpe_tui::agents::{render_dashboard, render_dashboard_with_help, AgentDashboard};
use harpe_tui::help::{agents_help_lines, help_action, help_rect, HelpAction, HelpState};
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

fn flat(terminal: &Terminal<TestBackend>) -> String {
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            out.push_str(buffer[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

#[test]
fn agents_help_names_sidebar_keys_and_stays_bounded() {
    let lines = agents_help_lines();
    let joined = lines.join("\n");
    assert!(lines.len() <= 14);
    assert!(lines.iter().all(|line| line.chars().count() <= 64));
    for token in [
        "?",
        "/",
        "j",
        "k",
        "Enter",
        "clic",
        "q",
        "Esc",
        "cierra",
        "filtrar",
        "estado:",
        "flujo:",
        "paso:",
        "rev:",
        "a:",
        "d:",
        "delegado:",
        "prefijos",
        "(Y)",
        "y",
        "c",
    ] {
        assert!(joined.contains(token), "missing {token:?} in {joined}");
    }
    assert_eq!(
        help_action(key(KeyCode::Char('?'), KeyModifiers::SHIFT)),
        HelpAction::Close,
        "with the overlay open, even ? only closes it"
    );
}

#[test]
fn help_rect_shrinks_to_the_sidebar_terminal() {
    let rect = help_rect(Rect::new(0, 0, 60, 12), agents_help_lines().len());
    assert!(rect.width <= 60);
    assert!(rect.height <= 12);
    assert!(rect.x + rect.width <= 60);
    assert!(rect.y + rect.height <= 12);
}

#[test]
fn overlay_renders_over_the_dashboard_and_default_stays_unchanged() {
    let dashboard = AgentDashboard::default();
    let mut plain = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let mut with_help = Terminal::new(TestBackend::new(100, 30)).unwrap();

    plain
        .draw(|frame| render_dashboard(frame, frame.area(), &dashboard))
        .unwrap();
    with_help
        .draw(|frame| {
            let mut help = HelpState::default();
            help.open();
            render_dashboard_with_help(frame, frame.area(), &dashboard, &help)
        })
        .unwrap();

    let before = flat(&plain);
    let after = flat(&with_help);
    assert!(!before.contains("Ayuda de agentes"));
    assert!(after.contains("Ayuda de agentes"));
    assert!(after.contains("adjuntar"));
    assert_ne!(before, after);
}

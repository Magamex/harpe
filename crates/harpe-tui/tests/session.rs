//! End-to-end checks for the viewer session, input table and render cache.

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use harpe_emulator::{Emulator, Modes};
use harpe_tui::input::key_to_bytes;
use harpe_tui::render::{RenderStats, Renderer};
use harpe_tui::session::{PumpOutcome, ViewSession};
use ratatui::backend::TestBackend;

fn command(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

fn shell_command(script: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        command(&["cmd.exe", "/c", script])
    }
    #[cfg(not(windows))]
    {
        command(&["/bin/sh", "-c", script])
    }
}

fn sleep_command() -> Vec<String> {
    #[cfg(windows)]
    {
        shell_command("ping -n 30 127.0.0.1 >nul")
    }
    #[cfg(not(windows))]
    {
        shell_command("sleep 30")
    }
}

#[test]
fn test_spawn_and_exit() {
    let mut session = ViewSession::spawn(
        &shell_command("echo TUI_OK"),
        80,
        24,
        100,
        60,
        TestBackend::new(80, 24),
    )
    .unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut outcome = PumpOutcome::Running;
    while Instant::now() < deadline {
        outcome = session.pump().unwrap();
        if outcome != PumpOutcome::Running {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    assert!(
        matches!(outcome, PumpOutcome::ChildExited(_)),
        "child did not exit: {outcome:?}"
    );
    assert!(session.stats.pty_bytes > 0);
    let stats = session.finish(None).unwrap();
    assert!(stats.pty_bytes > 0);
}

#[test]
fn test_resize() {
    let mut session = ViewSession::spawn(
        &shell_command("echo R"),
        80,
        24,
        100,
        60,
        TestBackend::new(80, 24),
    )
    .unwrap();

    session.resize(100, 30).unwrap();
    assert_eq!(session.pty.size(), (100, 30));
    let _ = session.pump().unwrap();
}

#[test]
fn test_kill_timeout() {
    let mut session =
        ViewSession::spawn(&sleep_command(), 80, 24, 100, 60, TestBackend::new(80, 24)).unwrap();

    session.pty.kill();
    let started = Instant::now();
    session.finish(None).unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "shutdown took {:?}",
        started.elapsed()
    );
}

#[test]
fn test_input_table() {
    let normal = Modes::default();
    let cases = [
        (KeyCode::Enter, KeyModifiers::NONE, &b"\r"[..]),
        (KeyCode::Esc, KeyModifiers::NONE, &b"\x1b"[..]),
        (KeyCode::Up, KeyModifiers::NONE, &b"\x1b[A"[..]),
        (KeyCode::Down, KeyModifiers::NONE, &b"\x1b[B"[..]),
        (KeyCode::Right, KeyModifiers::NONE, &b"\x1b[C"[..]),
        (KeyCode::Left, KeyModifiers::NONE, &b"\x1b[D"[..]),
        (KeyCode::Char('c'), KeyModifiers::CONTROL, &b"\x03"[..]),
    ];
    for (code, modifiers, expected) in cases {
        let event = KeyEvent::new(code, modifiers);
        assert_eq!(key_to_bytes(event, normal), expected, "{event:?}");
    }
}

#[test]
fn test_render_no_redraw() {
    let mut emulator = Emulator::new(10, 3, 10);
    emulator.process(b"x").unwrap();
    let snapshot = emulator.snapshot();

    let mut renderer = Renderer::new(TestBackend::new(10, 3), 60).unwrap();
    let mut stats = RenderStats::default();
    assert!(renderer.draw_if_changed(&snapshot, &mut stats).unwrap());
    assert!(!renderer.draw_if_changed(&snapshot, &mut stats).unwrap());
    assert_eq!(stats.frames_drawn, 1);
    assert_eq!(stats.frames_skipped_unchanged, 1);
}

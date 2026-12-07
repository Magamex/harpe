//! The wheel belongs to the viewer unless the child asked for mouse reporting.

use std::time::{Duration, Instant};

use crossterm::event::{
    Event as CtEvent, KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind,
};
use harpe_tui::input::WHEEL_LINES;
use harpe_tui::mux_run::pane_title;
use harpe_tui::session::ViewSession;
use ratatui::backend::TestBackend;

fn command(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

fn long_output_command() -> Vec<String> {
    #[cfg(windows)]
    {
        command(&[
            "powershell.exe",
            "-NoProfile",
            "-Command",
            "1..40 | ForEach-Object { Write-Output ('line ' + ($_ - 1)) }; Start-Sleep -Seconds 30",
        ])
    }
    #[cfg(not(windows))]
    {
        command(&[
            "/bin/sh",
            "-c",
            "for i in $(seq 1 40); do echo line $i; done; sleep 30",
        ])
    }
}

fn wheel(kind: MouseEventKind) -> CtEvent {
    CtEvent::Mouse(MouseEvent {
        kind,
        column: 3,
        row: 2,
        modifiers: KeyModifiers::NONE,
    })
}

fn session_with_history() -> ViewSession<TestBackend> {
    let mut session = ViewSession::spawn(
        &long_output_command(),
        80,
        24,
        100,
        60,
        TestBackend::new(80, 24),
    )
    .unwrap();
    // PowerShell can take several seconds to start on a loaded CI runner; the
    // child keeps running afterwards, so a longer wait does not weaken the
    // check.
    let deadline = Instant::now() + Duration::from_secs(30);
    while session.last_snapshot.scrollback.total_lines < 10 && Instant::now() < deadline {
        let _ = session.pump().unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        session.last_snapshot.scrollback.total_lines >= 10,
        "the child did not fill the scrollback"
    );
    session
}

#[test]
fn wheel_scrolls_the_local_viewer_and_typing_returns_to_the_cursor() {
    let mut session = session_with_history();

    session
        .handle_event(wheel(MouseEventKind::ScrollUp))
        .unwrap();
    assert_eq!(session.last_snapshot.scrollback.display_offset, WHEEL_LINES);
    assert!(!session.last_snapshot.scrollback.at_bottom());
    assert_eq!(session.stats.mouse_events, 1);

    session
        .handle_event(CtEvent::Key(KeyEvent::new(
            KeyCode::Char('x'),
            KeyModifiers::NONE,
        )))
        .unwrap();
    assert!(session.last_snapshot.scrollback.at_bottom());

    session.pty.kill();
    let _ = session.finish(None);
}

#[test]
fn wheel_down_returns_to_the_bottom() {
    let mut session = session_with_history();
    session
        .handle_event(wheel(MouseEventKind::ScrollUp))
        .unwrap();
    session
        .handle_event(wheel(MouseEventKind::ScrollDown))
        .unwrap();
    assert!(session.last_snapshot.scrollback.at_bottom());

    session.pty.kill();
    let _ = session.finish(None);
}

#[test]
fn mouse_reporting_and_alt_screen_keep_the_wheel_away_from_local_history() {
    let mut session = session_with_history();

    session.emu.process(b"\x1b[?1000h").unwrap();
    session.last_snapshot = session.emu.snapshot();
    session
        .handle_event(wheel(MouseEventKind::ScrollUp))
        .unwrap();
    assert!(session.last_snapshot.scrollback.at_bottom());

    session.emu.process(b"\x1b[?1000l\x1b[?1049h").unwrap();
    session.last_snapshot = session.emu.snapshot();
    session
        .handle_event(wheel(MouseEventKind::ScrollUp))
        .unwrap();
    assert!(session.last_snapshot.scrollback.at_bottom());
    assert!(session.last_snapshot.modes.alt_screen);

    session.pty.kill();
    let _ = session.finish(None);
}

#[test]
fn the_pane_title_shows_where_the_history_view_is() {
    let at_bottom = pane_title("repo", 0, 0, None, "tiled", 80, 24, 0, 0, false);
    let scrolled = pane_title("repo", 0, 0, None, "tiled", 80, 24, 0, 7, false);
    let plain = pane_title("repo", 0, 0, None, "tiled", 80, 24, 0, 7, true);

    assert!(!at_bottom.contains('↕'), "{at_bottom}");
    assert!(scrolled.contains("↕7"), "{scrolled}");
    assert!(plain.contains("↕7"), "{plain}");
}

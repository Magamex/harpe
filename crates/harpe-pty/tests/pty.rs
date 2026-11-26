use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use harpe_pty::recording::{b64_encode, read_jsonl, write_jsonl, Event};
use harpe_pty::PtySession;

const COLS: u16 = 80;
const ROWS: u16 = 24;
const OUTPUT_TIMEOUT: Duration = Duration::from_secs(5);

fn command(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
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

fn wait_for(session: &PtySession, marker: &[u8]) -> Vec<u8> {
    let mut output = Vec::new();
    let deadline = Instant::now() + OUTPUT_TIMEOUT;

    while Instant::now() < deadline {
        match session.try_recv() {
            Some(chunk) => {
                output.extend_from_slice(&chunk);
                if output.windows(marker.len()).any(|window| window == marker) {
                    break;
                }
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }

    output
}

fn temp_recording_path(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "harpe-pty-{label}-{}-{nanos}.jsonl",
        std::process::id()
    ))
}

#[test]
fn test_spawn_echo() {
    let mut session = PtySession::spawn(&shell_command("echo PTY_OK"), COLS, ROWS).unwrap();

    let output = wait_for(&session, b"PTY_OK");
    let text = String::from_utf8_lossy(&output);
    assert!(text.contains("PTY_OK"), "unexpected PTY output: {text:?}");

    assert!(session.shutdown(Duration::from_secs(2)));
    assert!(session.reader_done());
}

#[test]
fn test_resize() {
    let mut session = PtySession::spawn(&shell_command("echo R"), COLS, ROWS).unwrap();

    session.resize(120, 40).unwrap();
    assert_eq!(session.size(), (120, 40));

    let _ = session.shutdown(Duration::from_secs(2));
}

#[test]
fn test_kill_timeout() {
    let mut session = PtySession::spawn(&sleep_command(), COLS, ROWS).unwrap();

    let started = Instant::now();
    session.kill();
    let _ = session.shutdown(Duration::from_millis(300));
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn test_shim_resolution() {
    #[cfg(not(windows))]
    {
        eprintln!("skipped: Windows shim resolution is only exercised on Windows");
        return;
    }

    #[cfg(windows)]
    {
        if !shim_installed("opencode") {
            eprintln!("skipped: opencode shim not found in PATH");
            return;
        }

        let spawned = PtySession::spawn(&command(&["opencode"]), COLS, ROWS);
        assert!(spawned.is_ok(), "shim spawn failed: {:?}", spawned.err());
        let mut session = spawned.unwrap();
        let _ = session.shutdown(Duration::from_millis(500));
    }
}

#[cfg(windows)]
fn shim_installed(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|directory| {
        ["exe", "cmd", "ps1"]
            .into_iter()
            .any(|extension| directory.join(format!("{name}.{extension}")).is_file())
    })
}

#[test]
fn test_recording_roundtrip() {
    let events = vec![
        Event::Start {
            t_ms: 0,
            cols: COLS,
            rows: ROWS,
            command: shell_command("echo hi"),
        },
        Event::Output {
            t_ms: 12,
            data_b64: b64_encode(b"hi\r\n"),
        },
        Event::End { t_ms: 34 },
    ];

    let path = temp_recording_path("roundtrip");
    write_jsonl(&path, &events).unwrap();
    let restored = read_jsonl(&path).unwrap();
    std::fs::remove_file(&path).unwrap();

    assert_eq!(restored, events);
}

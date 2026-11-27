use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use harpe_pty::PtySession;

fn shell_command(script: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        vec!["cmd.exe".into(), "/c".into(), script.into()]
    }
    #[cfg(not(windows))]
    {
        vec!["/bin/sh".into(), "-c".into(), script.into()]
    }
}

fn workdir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "harpe-pty-cwd-{label}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn wait_for(session: &PtySession, marker: &str) -> String {
    let mut output = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match session.try_recv() {
            Some(chunk) => {
                output.extend_from_slice(&chunk);
                let text = String::from_utf8_lossy(&output);
                if text.contains(marker) {
                    return text.into_owned();
                }
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

#[test]
fn a_delegated_pty_starts_in_its_worktree() {
    let dir = workdir("aislado");
    let script = if cfg!(windows) { "cd" } else { "pwd" };
    let mut session = PtySession::spawn_with(&shell_command(script), 80, 24, Some(&dir)).unwrap();

    let output = wait_for(&session, &dir.to_string_lossy());
    let normalised = output.replace('\\', "/").to_ascii_lowercase();
    let expected = dir
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    assert!(
        normalised.contains(&expected),
        "child did not start in {}: {output:?}",
        dir.display()
    );

    let _ = session.shutdown(Duration::from_secs(2));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_default_spawn_keeps_the_current_directory_contract() {
    let mut session = PtySession::spawn(&shell_command("echo DEFAULT_CWD"), 80, 24).unwrap();
    let output = wait_for(&session, "DEFAULT_CWD");
    assert!(output.contains("DEFAULT_CWD"));
    let _ = session.shutdown(Duration::from_secs(2));
}

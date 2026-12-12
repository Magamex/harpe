//! Client-side sidecar of the last live human sessions, so a mux or the web can
//! offer to reopen them after a daemon restart.
//!
//! The daemon keeps owning flat sessions. This file only stores what a new
//! session needs to be recreated: an id for the entry, its title, its cwd and
//! its command. It never holds a delegated token, a note or screen content.
//! Reading is always safe: a missing or broken file means "sin entradas".

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use harpe_server::session::SessionInfo;

use crate::workspaces::Workspaces;

/// Declared schema of the on-disk sidecar. Anything else is ignored instead of
/// guessed at.
pub const SCHEMA: &str = "harpe-mux-last/v1";
pub const FILE_NAME: &str = "mux-last.json";
/// At most this many entries are kept; the rest are omitted with a notice.
pub const MAX_ENTRIES: usize = 50;
/// A sidecar bigger than this is not trusted.
pub const MAX_BYTES: usize = 64 * 1024;
/// One command argument, in bytes.
pub const MAX_ARG_BYTES: usize = 200;
/// At most this many arguments per session.
pub const MAX_ARGS: usize = 16;
/// Bounded title, in characters.
pub const MAX_TITLE_CHARS: usize = 120;
/// Bounded cwd, in bytes.
pub const MAX_CWD_BYTES: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LastFile {
    pub schema: String,
    pub sessions: Vec<LastSession>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LastSession {
    /// Stable entry id, derived from the session id at capture time.
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    pub cwd: String,
    pub command: Vec<String>,
    /// Epoch seconds when the entry was written.
    pub saved_at: u64,
}

/// Path of the sidecar under a profile directory.
pub fn path(root: &Path) -> PathBuf {
    root.join(FILE_NAME)
}

/// Read the sidecar. A missing or unreadable file is `sin entradas`; so is a
/// different schema, bad JSON or an oversized file. It never fails.
pub fn load(root: &Path) -> Vec<LastSession> {
    let target = path(root);
    let Ok(metadata) = fs::metadata(&target) else {
        return Vec::new();
    };
    if metadata.len() as usize > MAX_BYTES {
        return Vec::new();
    }
    let Ok(raw) = fs::read_to_string(&target) else {
        return Vec::new();
    };
    let Ok(file) = serde_json::from_str::<LastFile>(&raw) else {
        return Vec::new();
    };
    if file.schema != SCHEMA {
        return Vec::new();
    }
    file.sessions
        .into_iter()
        .take(MAX_ENTRIES)
        .filter(valid)
        .collect()
}

/// Freeze the live human sessions: the ones in the mux tree first, in tree
/// order, then any other live session the daemon knows. Delegated, closed and
/// command-less sessions are skipped, and ids never repeat.
pub fn capture(tree: &Workspaces, infos: &HashMapOfInfos, saved_at: u64) -> (LastFile, usize) {
    let mut seen = HashSet::new();
    let mut sessions = Vec::new();
    let mut omitted = 0usize;
    let mut add = |id: &str, sessions: &mut Vec<LastSession>, omitted: &mut usize| {
        if !seen.insert(id.to_owned()) {
            return;
        }
        if let Some(entry) = entry_for(id, infos, saved_at) {
            if sessions.len() < MAX_ENTRIES && fits(&entry) {
                sessions.push(entry);
            } else {
                *omitted += 1;
            }
        }
    };
    for workspace in &tree.workspaces {
        for tab in &workspace.tabs {
            for pane in &tab.state.panes {
                add(&pane.id, &mut sessions, &mut omitted);
            }
        }
    }
    for id in infos.keys() {
        add(id, &mut sessions, &mut omitted);
    }
    (
        LastFile {
            schema: SCHEMA.to_owned(),
            sessions,
        },
        omitted,
    )
}

type HashMapOfInfos = std::collections::HashMap<String, SessionInfo>;

fn entry_for(id: &str, infos: &HashMapOfInfos, saved_at: u64) -> Option<LastSession> {
    let info = infos.get(id)?;
    if !info.alive || info.delegated || info.command.is_empty() {
        return None;
    }
    let cwd = info.cwd.as_deref()?.to_string_lossy().to_string();
    if cwd.is_empty() || cwd.len() > MAX_CWD_BYTES {
        return None;
    }
    if info.command.len() > MAX_ARGS
        || info
            .command
            .iter()
            .any(|argument| argument.len() > MAX_ARG_BYTES)
    {
        return None;
    }
    Some(LastSession {
        id: id.to_owned(),
        title: info
            .title
            .as_deref()
            .map(bounded_title)
            .filter(|t| !t.is_empty()),
        cwd,
        command: info.command.clone(),
        saved_at,
    })
}

fn bounded_title(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let trimmed = clean.trim();
    trimmed.chars().take(MAX_TITLE_CHARS).collect()
}

fn fits(entry: &LastSession) -> bool {
    valid(entry)
        && serde_json::to_string(entry)
            .map(|text| text.len() <= MAX_BYTES)
            .unwrap_or(false)
}

fn valid(entry: &LastSession) -> bool {
    !entry.id.is_empty()
        && !entry.cwd.is_empty()
        && entry.cwd.len() <= MAX_CWD_BYTES
        && !entry.command.is_empty()
        && entry.command.len() <= MAX_ARGS
        && entry
            .command
            .iter()
            .all(|argument| argument.len() <= MAX_ARG_BYTES)
}

/// Replace the sidecar atomically. The caller applies the guardrail and keeps
/// one backup before calling this.
pub fn write(root: &Path, file: &LastFile) -> Result<PathBuf> {
    let target = path(root);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let temporary = root.join(format!(".{FILE_NAME}.harpe-tmp"));
    let text = format!("{}\n", serde_json::to_string_pretty(file)?);
    if text.len() > MAX_BYTES {
        anyhow::bail!("el sidecar supera {} bytes", MAX_BYTES);
    }
    fs::write(&temporary, &text).with_context(|| format!("write {}", temporary.display()))?;
    if let Err(error) = fs::rename(&temporary, &target) {
        let _ = fs::remove_file(&temporary);
        return Err(error).with_context(|| format!("publish {}", target.display()));
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use harpe_server::resources::ResourceUsage;

    fn info(
        id: &str,
        cwd: Option<&str>,
        delegated: bool,
        alive: bool,
        command: &[&str],
    ) -> SessionInfo {
        SessionInfo {
            id: id.to_owned(),
            command: command.iter().map(|part| (*part).to_owned()).collect(),
            alive,
            cols: 80,
            rows: 24,
            state: "Working".to_owned(),
            needs_decision: false,
            lines: 0,
            bytes: 0,
            limit_lines: 0,
            pid: None,
            usage: ResourceUsage::default(),
            delegated,
            worktree: delegated.then(|| PathBuf::from("/tmp/wt")),
            repo: delegated.then(|| PathBuf::from("/tmp/repo")),
            cwd: cwd.map(PathBuf::from),
            title: Some(format!("sesión {id}")),
            declared: None,
        }
    }

    fn tree(ids: &[&str]) -> Workspaces {
        let mut tree = Workspaces::from_specs(vec![crate::workspaces::parse_tab_spec(
            &format!("ws/tab:{}", ids.join(",")),
            1,
        )
        .expect("spec")])
        .expect("tree");
        for tab in tree.workspaces.iter_mut().flat_map(|ws| ws.tabs.iter_mut()) {
            tab.state.focused = 0;
        }
        tree
    }

    /// AC-1: a round trip keeps cwd, command and title of the live human tree
    /// sessions in tree order, skips delegated/closed/command-less ones, and
    /// never repeats an id.
    #[test]
    fn last_sessions_round_trip_and_skip_delegated() {
        let tree = tree(&["a", "b"]);
        let mut infos = std::collections::HashMap::new();
        infos.insert(
            "a".to_owned(),
            info("a", Some("/tmp/a"), false, true, &["sh"]),
        );
        infos.insert(
            "b".to_owned(),
            info("b", Some("/tmp/b"), true, true, &["sh"]),
        );
        infos.insert(
            "c".to_owned(),
            info("c", Some("/tmp/c"), false, false, &["sh"]),
        );
        infos.insert("d".to_owned(), info("d", None, false, true, &["sh"]));
        infos.insert(
            "e".to_owned(),
            info("e", Some("/tmp/e"), false, true, &["sh"]),
        );
        infos.insert("f".to_owned(), info("f", Some("/tmp/f"), false, true, &[]));
        let (file, omitted) = capture(&tree, &infos, 7);
        assert_eq!(omitted, 0, "{file:?}");
        let ids: Vec<&str> = file.sessions.iter().map(|s| s.id.as_str()).collect();
        // Tree order first, then the loose session, no duplicates, and b/c/d/f
        // skipped for their own reasons.
        assert_eq!(ids, vec!["a", "e"], "{file:?}");
        assert_eq!(file.sessions[0].cwd, "/tmp/a");
        assert_eq!(file.sessions[0].command, vec!["sh".to_owned()]);
        assert_eq!(file.sessions[0].title.as_deref(), Some("sesión a"));
        assert_eq!(file.sessions[0].saved_at, 7);

        let dir = std::env::temp_dir().join(format!("harpe-last-rt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dir");
        write(&dir, &file).expect("write");
        let back = load(&dir);
        assert_eq!(back, file.sessions);
        let _ = fs::remove_dir_all(&dir);
    }

    /// AC-1: a missing, broken, foreign or oversized file is `sin entradas`.
    #[test]
    fn invalid_or_missing_is_empty() {
        let dir = std::env::temp_dir().join(format!("harpe-last-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dir");
        assert!(load(&dir).is_empty(), "sin archivo");

        fs::write(path(&dir), "{roto").expect("write");
        assert!(load(&dir).is_empty(), "json roto");

        fs::write(
            path(&dir),
            r#"{"schema":"harpe-mux-last/v2","sessions":[]}"#,
        )
        .expect("write");
        assert!(load(&dir).is_empty(), "schema ajeno");

        fs::write(
            path(&dir),
            r#"{"schema":"harpe-mux-last/v1","sessions":[{"id":"a","cwd":"/tmp/a","command":["sh"],"saved_at":1,"extra":true}]}"#,
        )
        .expect("write");
        assert!(load(&dir).is_empty(), "campo desconocido");

        let big = "x".repeat(MAX_BYTES + 1);
        fs::write(path(&dir), big).expect("write");
        assert!(load(&dir).is_empty(), "demasiado grande");
        let _ = fs::remove_dir_all(&dir);
    }
}

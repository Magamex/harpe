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
/// A session that is no longer live stays in the sidecar this long, measured
/// from its `saved_at`: the autosave merges instead of replacing.
pub const KEEP_SECS: u64 = 7 * 24 * 60 * 60;

/// Epoch seconds, the unit of `saved_at`.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

/// The set of live human ids the autosave keeps, in the same filter as
/// [`signature`]: alive, not delegated.
pub fn live_ids(tree: &Workspaces, infos: &HashMapOfInfos) -> HashSet<String> {
    let mut ids = HashSet::new();
    let add = |id: &str, ids: &mut HashSet<String>| {
        let Some(info) = infos.get(id) else {
            return;
        };
        if !info.alive || info.delegated {
            return;
        }
        ids.insert(id.to_owned());
    };
    for workspace in &tree.workspaces {
        for tab in &workspace.tabs {
            for pane in &tab.state.panes {
                add(&pane.id, &mut ids);
            }
        }
    }
    for id in infos.keys() {
        add(id, &mut ids);
    }
    ids
}

/// The autosave's set, fused with the file it replaces: the live entries come
/// first (in tree order, as `capture` built them), the previous ones follow
/// unless a live entry has their id, and one kept by the previous snapshot and
/// already closed is stamped with `now`, so its TTL runs from the closure. Any
/// other previous entry is dropped once it is older than [`KEEP_SECS`]. A set
/// with no live entries never empties the file. Caps apply after merging and
/// the dropped ones are counted.
pub fn merge(
    previous: &[LastSession],
    live: Vec<LastSession>,
    previously_live: &HashSet<String>,
    now: u64,
) -> (Vec<LastSession>, usize) {
    let live_ids: HashSet<String> = live.iter().map(|session| session.id.clone()).collect();
    let mut merged = live;
    for old in previous {
        if live_ids.contains(&old.id) {
            continue;
        }
        // The file does not keep a delegated mark, so a previous entry cannot
        // be filtered by it: that is the declared limit of this sidecar.
        let mut kept = old.clone();
        if previously_live.contains(&old.id) {
            // It was live in the previous snapshot and is not now: just closed.
            kept.saved_at = now;
        } else if now.saturating_sub(old.saved_at) > KEEP_SECS {
            continue;
        }
        merged.push(kept);
    }
    let mut kept = Vec::new();
    let mut omitted = 0;
    for entry in merged {
        kept.push(entry);
        if kept.len() > MAX_ENTRIES || file_len(&kept) > MAX_BYTES {
            kept.pop();
            omitted += 1;
        }
    }
    (kept, omitted)
}

/// A cheap signature of the live human set: ids, cwd, command and title. The
/// autosave compares it once per poll and only writes when it changes.
pub fn signature(tree: &Workspaces, infos: &HashMapOfInfos) -> String {
    const FIELD: char = '\u{1f}';
    const ARG: char = '\u{1e}';
    let mut parts: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let add = |id: &str, parts: &mut Vec<String>, seen: &mut HashSet<String>| {
        if !seen.insert(id.to_owned()) {
            return;
        }
        let Some(info) = infos.get(id) else {
            return;
        };
        if !info.alive || info.delegated {
            return;
        }
        let cwd = info
            .cwd
            .as_deref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Sanitized the same way `capture` stores them: an unbounded or
        // control-laden title is not a reason for an extra write.
        let title = info.title.as_deref().map(bounded_title).unwrap_or_default();
        let command = if info.command.len() > MAX_ARGS
            || info
                .command
                .iter()
                .any(|argument| argument.len() > MAX_ARG_BYTES)
        {
            String::new()
        } else {
            info.command.join(&ARG.to_string())
        };
        parts.push(format!("{id}{FIELD}{cwd}{FIELD}{command}{FIELD}{title}"));
    };
    for workspace in &tree.workspaces {
        for tab in &workspace.tabs {
            for pane in &tab.state.panes {
                add(&pane.id, &mut parts, &mut seen);
            }
        }
    }
    // The loose ids come from a map: a stable order keeps an unchanged set
    // from looking changed after a rehash.
    let mut loose: Vec<&String> = infos.keys().collect();
    loose.sort();
    for id in loose {
        add(id, &mut parts, &mut seen);
    }
    parts.join(&FIELD.to_string())
}

/// Seeds on the first observation and answers whether the next autosave must
/// run: the first set is never written (it is what the file already has).
#[derive(Default)]
pub struct Signature {
    current: Option<String>,
}

impl Signature {
    pub fn observe(&mut self, signature: String) -> bool {
        match &self.current {
            None => {
                self.current = Some(signature);
                false
            }
            Some(previous) if *previous == signature => false,
            Some(_) => {
                self.current = Some(signature);
                true
            }
        }
    }
}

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
        // A hand-edited file must not put an unbounded or control-laden title
        // into `/api/reopen` or the picker: the same rule as capture.
        .map(|mut session| {
            session.title = session
                .title
                .as_deref()
                .map(bounded_title)
                .filter(|title| !title.is_empty());
            // An older sidecar may hold a verbatim `\\?\` cwd: the page, the
            // picker and the tooltip always get the normal form.
            session.cwd = shareable_cwd(std::mem::take(&mut session.cwd));
            session
        })
        .collect()
}

/// Freeze the live human sessions: the ones in the mux tree first, in tree
/// order, then any other live session the daemon knows. Delegated, closed and
/// command-less sessions are skipped, ids never repeat, and an entry only goes
/// in if the whole pretty-printed file still fits [`MAX_BYTES`].
pub fn capture(tree: &Workspaces, infos: &HashMapOfInfos, saved_at: u64) -> (LastFile, usize) {
    let mut seen = HashSet::new();
    let mut sessions = Vec::new();
    let mut omitted = 0usize;
    {
        let mut add = |id: &str| {
            if !seen.insert(id.to_owned()) {
                return;
            }
            match entry_for(id, infos, saved_at) {
                // Delegated, closed or command-less: not a human session to reopen.
                Draft::Skipped => {}
                Draft::Omitted => omitted += 1,
                Draft::Entry(entry) => {
                    if sessions.len() >= MAX_ENTRIES {
                        omitted += 1;
                        return;
                    }
                    sessions.push(entry);
                    // `write` pretty-prints the file: cap that size here so a
                    // big batch is trimmed with a notice instead of failing
                    // the save.
                    if file_len(&sessions) > MAX_BYTES {
                        sessions.pop();
                        omitted += 1;
                    }
                }
            }
        };
        for workspace in &tree.workspaces {
            for tab in &workspace.tabs {
                for pane in &tab.state.panes {
                    add(&pane.id);
                }
            }
        }
        for id in infos.keys() {
            add(id);
        }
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

/// What one live session turns into for the sidecar.
enum Draft {
    /// It can be reopened: this is its entry.
    Entry(LastSession),
    /// A live human session that cannot be saved (no usable cwd, or a caps
    /// hit). It counts in the `N sin guardar` notice.
    Omitted,
    /// Not a human session to reopen: delegated, closed or command-less. It is
    /// not counted; it was never a candidate.
    Skipped,
}

fn entry_for(id: &str, infos: &HashMapOfInfos, saved_at: u64) -> Draft {
    let Some(info) = infos.get(id) else {
        return Draft::Skipped;
    };
    // A daemon of this same version reports `delegated`; an older one omits it
    // and a delegated panel could be stored. Same-version daemon is the limit.
    if !info.alive || info.delegated || info.command.is_empty() {
        return Draft::Skipped;
    }
    // Stored absolute and canonical: the mux and the web then validate the
    // same directory they will spawn in, whatever their own cwd is. A cwd that
    // is already gone cannot be reopened, so it is reported as not saved.
    let Some(cwd) = info
        .cwd
        .as_deref()
        .and_then(|raw| fs::canonicalize(raw).ok())
    else {
        return Draft::Omitted;
    };
    let cwd = shareable_cwd(cwd.to_string_lossy().to_string());
    if cwd.is_empty() || cwd.len() > MAX_CWD_BYTES {
        return Draft::Omitted;
    }
    if info.command.len() > MAX_ARGS
        || info
            .command
            .iter()
            .any(|argument| argument.len() > MAX_ARG_BYTES)
    {
        return Draft::Omitted;
    }
    Draft::Entry(LastSession {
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

/// Windows `canonicalize` yields `\\?\D:\…`; a child process (and the page,
/// the picker and the tooltip) needs the normal form. Unix is a no-op.
fn shareable_cwd(cwd: String) -> String {
    crate::serve::projects::share_path(PathBuf::from(cwd))
        .to_string_lossy()
        .to_string()
}

fn bounded_title(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let trimmed = clean.trim();
    trimmed.chars().take(MAX_TITLE_CHARS).collect()
}

/// Exact size `write` would publish: the pretty file plus its trailing newline.
fn file_len(sessions: &[LastSession]) -> usize {
    serde_json::to_string_pretty(&LastFile {
        schema: SCHEMA.to_owned(),
        sessions: sessions.to_vec(),
    })
    .map(|text| text.len() + 1)
    .unwrap_or(usize::MAX)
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
    /// never repeats an id. The stored cwd is the canonical absolute path.
    #[test]
    fn last_sessions_round_trip_and_skip_delegated() {
        let dir = std::env::temp_dir().join(format!("harpe-last-rt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut paths = std::collections::HashMap::new();
        for name in ["a", "b", "c", "d", "e", "f"] {
            let path = dir.join("cwd").join(name);
            fs::create_dir_all(&path).expect("cwd");
            paths.insert(name, path.to_string_lossy().into_owned());
        }
        let path = |name: &str| paths[name].as_str();

        let tree = tree(&["a", "b"]);
        let mut infos = std::collections::HashMap::new();
        infos.insert(
            "a".to_owned(),
            info("a", Some(path("a")), false, true, &["sh"]),
        );
        infos.insert(
            "b".to_owned(),
            info("b", Some(path("b")), true, true, &["sh"]),
        );
        infos.insert(
            "c".to_owned(),
            info("c", Some(path("c")), false, false, &["sh"]),
        );
        infos.insert("d".to_owned(), info("d", None, false, true, &["sh"]));
        infos.insert(
            "e".to_owned(),
            info("e", Some(path("e")), false, true, &["sh"]),
        );
        infos.insert("f".to_owned(), info("f", Some(path("f")), false, true, &[]));
        let (file, omitted) = capture(&tree, &infos, 7);
        // `d` has no cwd: a live human session that cannot be saved, so it is
        // counted; delegated/closed/command-less ones are not.
        assert_eq!(omitted, 1, "{file:?}");
        let ids: Vec<&str> = file.sessions.iter().map(|s| s.id.as_str()).collect();
        // Tree order first, then the loose session, no duplicates, and b/c/d/f
        // skipped for their own reasons.
        assert_eq!(ids, vec!["a", "e"], "{file:?}");
        let canonical =
            crate::serve::projects::share_path(fs::canonicalize(path("a")).expect("canonical"));
        assert_eq!(file.sessions[0].cwd, canonical.to_string_lossy());
        assert!(
            !file.sessions[0].cwd.starts_with(r"\\?\"),
            "sin prefijo verbatim: {}",
            file.sessions[0].cwd
        );
        assert_eq!(file.sessions[0].command, vec!["sh".to_owned()]);
        assert_eq!(file.sessions[0].title.as_deref(), Some("sesión a"));
        assert_eq!(file.sessions[0].saved_at, 7);

        write(&dir, &file).expect("write");
        let back = load(&dir);
        assert_eq!(back, file.sessions);
        let _ = fs::remove_dir_all(&dir);
    }

    /// AC-1/AC-2: the caps trim or skip entries instead of failing the save,
    /// and a hand-edited title is sanitized on load.
    #[test]
    fn caps_trim_titles_skip_oversize_and_keep_the_file_writable() {
        let dir = std::env::temp_dir().join(format!("harpe-last-caps-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cwd = dir.join("sala");
        fs::create_dir_all(&cwd).expect("cwd");
        let cwd_text = cwd.to_string_lossy().into_owned();

        // 52 sessions; one carries a 17th argument and is skipped, another sits
        // exactly at 16 x 200 and stays. The first 50 fit MAX_ENTRIES.
        let ids: Vec<String> = (0..52).map(|index| format!("s{index}")).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let first_tree = tree(&refs);
        let mut infos = std::collections::HashMap::new();
        for (index, id) in ids.iter().enumerate() {
            let mut entry = info(id, Some(&cwd_text), false, true, &["sh"]);
            if index == 0 {
                entry.title = Some(format!("{}\u{7}", "t".repeat(MAX_TITLE_CHARS + 50)));
            }
            if index == 1 {
                entry.command = vec!["a".repeat(MAX_ARG_BYTES); MAX_ARGS + 1];
            }
            if index == 2 {
                entry.command = vec!["a".repeat(MAX_ARG_BYTES); MAX_ARGS];
            }
            infos.insert(id.clone(), entry);
        }
        let (file, omitted) = capture(&first_tree, &infos, 1);
        assert_eq!(file.sessions.len(), MAX_ENTRIES);
        // Two are counted as not saved: `s1` (17 arguments) and the 51st entry
        // over MAX_ENTRIES.
        assert_eq!(omitted, 2, "{file:?}");
        assert!(!file.sessions.iter().any(|entry| entry.id == "s1"));
        let first = &file.sessions[0];
        assert_eq!(
            first.title.as_deref().unwrap().chars().count(),
            MAX_TITLE_CHARS
        );
        assert!(!first.title.as_deref().unwrap().contains('\u{7}'));
        assert_eq!(
            file.sessions
                .iter()
                .find(|entry| entry.id == "s2")
                .unwrap()
                .command
                .len(),
            MAX_ARGS
        );

        // The total-size cap: entries with the largest command fill 64 KB
        // before reaching 50, and the file still gets written.
        let big: Vec<String> = (0..20).map(|index| format!("b{index}")).collect();
        let big_refs: Vec<&str> = big.iter().map(String::as_str).collect();
        let big_tree = tree(&big_refs);
        let mut big_infos = std::collections::HashMap::new();
        for id in &big {
            let mut entry = info(id, Some(&cwd_text), false, true, &["sh"]);
            entry.command = vec!["a".repeat(MAX_ARG_BYTES); MAX_ARGS];
            big_infos.insert(id.clone(), entry);
        }
        let (big_file, big_omitted) = capture(&big_tree, &big_infos, 1);
        assert!(big_omitted > 0, "{big_file:?}");
        assert!(file_len(&big_file.sessions) <= MAX_BYTES);
        write(&dir, &big_file).expect("write under the cap");
        assert_eq!(load(&dir).len(), big_file.sessions.len());
        let _ = fs::remove_dir_all(&dir);
    }

    /// AC-1: an entry at the cwd cap is valid; one byte more is not.
    #[test]
    fn cwd_cap_is_enforced_on_entry() {
        let entry = LastSession {
            id: "x".to_owned(),
            title: None,
            cwd: "c".repeat(MAX_CWD_BYTES),
            command: vec!["sh".to_owned()],
            saved_at: 1,
        };
        assert!(valid(&entry));
        let mut longer = entry;
        longer.cwd.push('c');
        assert!(!valid(&longer));
    }

    /// AC-1: a hand-edited file reaches the page with a bounded, clean title.
    #[test]
    fn load_sanitizes_a_hand_edited_title() {
        let dir = std::env::temp_dir().join(format!("harpe-last-title-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dir");
        let title = format!("{}{}", "\u{7}", "t".repeat(MAX_TITLE_CHARS + 40));
        let text = serde_json::json!({
            "schema": SCHEMA,
            "sessions": [{
                "id": "a",
                "title": title,
                "cwd": "/tmp/a",
                "command": ["sh"],
                "saved_at": 1,
            }],
        });
        fs::write(path(&dir), text.to_string()).expect("write");
        let back = load(&dir);
        assert_eq!(back.len(), 1);
        let title = back[0].title.as_deref().expect("title");
        assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
        assert!(!title.chars().any(char::is_control), "{title:?}");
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

    /// AC-4: the merge keeps a closed entry until its TTL, the live entry wins
    /// by id, an expired one is dropped and an empty live set never empties it.
    #[test]
    fn merge_keeps_closed_until_ttl_and_the_live_wins() {
        fn saved(id: &str, title: &str, saved_at: u64) -> LastSession {
            LastSession {
                id: id.to_owned(),
                title: Some(title.to_owned()),
                cwd: "/tmp/x".to_owned(),
                command: vec!["sh".to_owned()],
                saved_at,
            }
        }
        let now = 1_000_000u64;
        let previous = vec![
            saved("a", "viejo", now - 10),
            saved("c", "cerrada", now - 100),
            saved("d", "vieja", now - KEEP_SECS - 1),
        ];
        let (merged, omitted) = merge(
            &previous,
            vec![saved("a", "nuevo", now)],
            &HashSet::new(),
            now,
        );
        let ids: Vec<&str> = merged.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "c"], "{merged:?}");
        assert_eq!(merged[0].title.as_deref(), Some("nuevo"));
        assert_eq!(omitted, 0);

        let (kept, _) = merge(&previous, Vec::new(), &HashSet::new(), now);
        let ids: Vec<&str> = kept.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "c"], "sin vivas no se borra");
    }

    /// AC-4/vuelta 1: a session that was live in the previous snapshot and
    /// closes now starts its 7-day TTL at the closure, however old its last
    /// write was; an entry already closed 8 days ago is dropped.
    #[test]
    fn closed_now_starts_the_ttl_at_the_closure() {
        fn saved(id: &str, saved_at: u64) -> LastSession {
            LastSession {
                id: id.to_owned(),
                title: None,
                cwd: "/tmp/x".to_owned(),
                command: vec!["sh".to_owned()],
                saved_at,
            }
        }
        let now = 1_000_000u64;
        let eight_days = 8 * 24 * 60 * 60;
        let previous = vec![
            saved("viva", now - eight_days),
            saved("cerrada", now - eight_days),
        ];
        let previously_live: HashSet<String> = ["viva".to_owned()].into();
        let (merged, _) = merge(&previous, Vec::new(), &previously_live, now);
        let ids: Vec<&str> = merged.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, vec!["viva"], "la cerrada hace 8 días se descarta");
        assert_eq!(merged[0].saved_at, now, "TTL desde el cierre");

        // Seven days later it is still there; one second more, it is gone.
        let (week, _) = merge(&merged, Vec::new(), &HashSet::new(), now + KEEP_SECS);
        assert_eq!(week.len(), 1, "{week:?}");
        let (after, _) = merge(&merged, Vec::new(), &HashSet::new(), now + KEEP_SECS + 1);
        assert!(after.is_empty(), "{after:?}");
    }

    /// AC-4: the 50/64 KiB caps apply after merging.
    #[test]
    fn merge_caps_after_joining() {
        let now = 1_000_000u64;
        let previous: Vec<LastSession> = (0..MAX_ENTRIES)
            .map(|index| LastSession {
                id: format!("old{index}"),
                title: Some("t".to_owned()),
                cwd: "/tmp/x".to_owned(),
                command: vec!["sh".to_owned()],
                saved_at: now,
            })
            .collect();
        let live = vec![LastSession {
            id: "nueva".to_owned(),
            title: None,
            cwd: "/tmp/y".to_owned(),
            command: vec!["sh".to_owned()],
            saved_at: now,
        }];
        let (merged, omitted) = merge(&previous, live, &HashSet::new(), now);
        assert_eq!(merged.len(), MAX_ENTRIES);
        assert_eq!(omitted, 1);
        assert!(file_len(&merged) <= MAX_BYTES);
    }

    /// AC-1: the first set only seeds; the same set never writes, and a change
    /// writes once until it changes again.
    #[test]
    fn signature_seeds_and_debounces() {
        let tree = tree(&["a"]);
        let mut infos = std::collections::HashMap::new();
        infos.insert(
            "a".to_owned(),
            info("a", Some("/tmp/a"), false, true, &["sh"]),
        );
        let mut state = Signature::default();
        assert!(!state.observe(signature(&tree, &infos)), "siembra");
        assert!(!state.observe(signature(&tree, &infos)), "misma firma");
        infos.get_mut("a").expect("a").title = Some("otro".to_owned());
        assert!(state.observe(signature(&tree, &infos)), "cambio");
        assert!(
            !state.observe(signature(&tree, &infos)),
            "dos cambios seguidos no duplican"
        );
        infos.get_mut("a").expect("a").alive = false;
        assert!(state.observe(signature(&tree, &infos)), "viva cambió");
    }

    /// AC-1/vuelta 1: the loose ids are sorted and the values sanitized, so a
    /// rehash or a control character does not look like a change.
    #[test]
    fn signature_is_stable_across_order() {
        let tree = tree(&["z"]);
        let mut first = std::collections::HashMap::new();
        first.insert(
            "b".to_owned(),
            info("b", Some("/tmp/b"), false, true, &["sh"]),
        );
        first.insert(
            "a".to_owned(),
            info("a", Some("/tmp/a"), false, true, &["sh"]),
        );
        let mut second = std::collections::HashMap::new();
        second.insert(
            "a".to_owned(),
            info("a", Some("/tmp/a"), false, true, &["sh"]),
        );
        second.insert(
            "b".to_owned(),
            info("b", Some("/tmp/b"), false, true, &["sh"]),
        );
        let sig = signature(&tree, &first);
        assert_eq!(sig, signature(&tree, &second));
        let a = sig.find("a\u{1f}").expect("a");
        let b = sig.find("b\u{1f}").expect("b");
        assert!(a < b, "ids sueltos ordenados: {sig:?}");
    }

    /// AC-1: delegated and dead sessions stay out of the signature.
    #[test]
    fn signature_ignores_non_humans() {
        let tree = tree(&["a"]);
        let mut infos = std::collections::HashMap::new();
        infos.insert(
            "a".to_owned(),
            info("a", Some("/tmp/a"), true, true, &["sh"]),
        );
        let base = signature(&tree, &infos);
        infos.insert(
            "b".to_owned(),
            info("b", Some("/tmp/b"), false, false, &["sh"]),
        );
        assert_eq!(signature(&tree, &infos), base);
    }
}

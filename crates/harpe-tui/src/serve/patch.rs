//! `GET /api/diff`: the session's uncommitted change, bounded for the home.
//!
//! The parse is `crate::diff::collect` (the one the mux uses): status v1,
//! `git diff HEAD`, previews of untracked files, operational paths filtered and
//! the 6.000 lines / 512 KB caps. This module only trims that view to what the
//! page can draw (200 files, 2.500 rows, 192 KB, 400 chars per row, 300 per
//! path), sanitizes it, caches it for 5 s and wraps it in `harpe-diff/v1`.
//!
//! Only git-relative paths leave: the directory comes from the session and is
//! never part of the response.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use harpe_server::session::SessionInfo;
use serde::Serialize;

use crate::diff::{self, DiffLine, Status};
use crate::serve::state::Attribution;

pub const SCHEMA: &str = "harpe-diff/v1";
/// No directory to read: the session is not inside any project of this run.
pub const SIN_DIRECTORIO: &str = "sin directorio";
pub const MAX_FILES: usize = 200;
pub const MAX_ROWS: usize = 2_500;
pub const MAX_ROW_CHARS: usize = 400;
pub const MAX_PATH_CHARS: usize = 300;
pub const MAX_TEXT_BYTES: usize = 192 * 1024;
pub const MAX_NOTES: usize = 5;
pub const MAX_NOTE_CHARS: usize = 120;
pub const REFRESH: Duration = Duration::from_secs(5);
pub const CACHE_ENTRIES: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    /// `add`, `del`, `context`, `hunk` or `meta`.
    pub kind: &'static str,
    pub text: String,
    /// Real file line (new for add/context, old for del); `null` in meta/hunk.
    pub line: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileView {
    pub path: String,
    /// `modified`, `added`, `deleted`, `renamed` or `binary`.
    pub status: &'static str,
    pub added: usize,
    pub removed: usize,
    pub lines: Vec<Row>,
}

/// What is cached: the expensive, already-trimmed part. The envelope (session,
/// project, time) is built per request so two sessions in one directory do not
/// read each other's id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patch {
    pub files: Vec<FileView>,
    pub notes: Vec<String>,
    pub truncated: bool,
    /// `Some` when the directory cannot be read (`no es un repositorio git`).
    pub reason: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Report {
    pub schema: &'static str,
    pub session: String,
    pub project: Option<String>,
    pub available: bool,
    pub reason: Option<String>,
    pub files: Vec<FileView>,
    pub notes: Vec<String>,
    pub truncated: bool,
    pub generated_at: u64,
}

impl Report {
    fn envelope(session: &str, project: Option<String>, patch: Patch, at: u64) -> Self {
        Self {
            schema: SCHEMA,
            session: session.to_owned(),
            project,
            available: true,
            reason: None,
            files: patch.files,
            notes: patch.notes,
            truncated: patch.truncated,
            generated_at: at,
        }
    }

    /// 200 with `available:false`: there is no directory to read, or git cannot
    /// read it. Only an unknown session is 404.
    pub fn unavailable(session: &str, project: Option<String>, reason: &str, at: u64) -> Self {
        Self {
            schema: SCHEMA,
            session: session.to_owned(),
            project,
            available: false,
            reason: Some(reason.to_owned()),
            files: Vec::new(),
            notes: Vec::new(),
            truncated: false,
            generated_at: at,
        }
    }

    pub fn from_patch(session: &str, project: Option<String>, patch: &Patch, at: u64) -> Self {
        match patch.reason {
            Some(reason) => Self::unavailable(session, project, reason, at),
            None => Self::envelope(session, project, patch.clone(), at),
        }
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

/// `\r` out, C0 controls (but tab) to a space; UTF-8 is untouched.
pub fn clean(text: &str) -> String {
    text.chars()
        .filter(|ch| *ch != '\r')
        .map(|ch| {
            if ch.is_control() && ch != '\t' {
                ' '
            } else {
                ch
            }
        })
        .collect()
}

/// At most `max` chars, with `…` in the last one when something was cut.
fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(max.saturating_sub(1)).collect();
    short.push('…');
    short
}

fn status_name(status: Status) -> &'static str {
    match status {
        Status::Modified => "modified",
        Status::Added => "added",
        Status::Deleted => "deleted",
        Status::Renamed => "renamed",
        Status::Binary => "binary",
    }
}

fn kind_name(kind: DiffLine) -> &'static str {
    match kind {
        DiffLine::Meta => "meta",
        DiffLine::Hunk => "hunk",
        DiffLine::Add => "add",
        DiffLine::Del => "del",
        DiffLine::Context => "context",
    }
}

fn push_note(notes: &mut Vec<String>, note: &str) {
    if notes.len() >= MAX_NOTES {
        return;
    }
    let text = shorten(&clean(note), MAX_NOTE_CHARS);
    if !text.is_empty() && !notes.iter().any(|kept| kept == &text) {
        notes.push(text);
    }
}

/// `+A/-R` per file from `numstat HEAD`: the exact measure of what was cut,
/// including the files `collect` already truncated.
fn numstat(dir: &Path) -> HashMap<String, (usize, usize)> {
    let mut counts = HashMap::new();
    let output = std::process::Command::new("git")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["--no-optional-locks", "-C"])
        .arg(dir)
        .args([
            "-c",
            "core.quotepath=false",
            "diff",
            "--numstat",
            "HEAD",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--",
        ])
        .output();
    let Ok(output) = output else {
        return counts;
    };
    if !output.status.success() {
        return counts;
    }
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let mut parts = line.split('\t');
        let added = parts.next().unwrap_or("");
        let removed = parts.next().unwrap_or("");
        let path = parts.next().unwrap_or("");
        if path.is_empty() {
            continue;
        }
        let added = added.parse::<usize>().unwrap_or(0);
        let removed = removed.parse::<usize>().unwrap_or(0);
        counts.insert(path.to_owned(), (added, removed));
    }
    counts
}

/// Trim a collected view to the web caps. A file that loses rows ends with one
/// `… recortado` row, and a note always says how many lines were cut (by
/// `collect` and by these caps together) and where the rest can be read.
pub fn trim(view: &diff::DiffView) -> Patch {
    trim_with(view, None, None)
}

pub fn trim_with(
    view: &diff::DiffView,
    counts: Option<&HashMap<String, (usize, usize)>>,
    dir: Option<&Path>,
) -> Patch {
    if let Some(reason) = reason(view) {
        return Patch {
            files: Vec::new(),
            notes: Vec::new(),
            truncated: false,
            reason: Some(reason),
        };
    }
    let mut files: Vec<FileView> = Vec::new();
    let mut rows = 0usize;
    let mut bytes = 0usize;
    let mut cut = 0usize;
    let mut cut_files = 0usize;
    let mut truncated = view.truncated;
    let mut preview_cut: Option<String> = None;
    let mut seen: Vec<String> = Vec::new();
    for file in &view.files {
        seen.push(file.path.clone());
        let mut out = FileView {
            path: shorten(&clean(&file.path), MAX_PATH_CHARS),
            status: status_name(file.status),
            added: file.added,
            removed: file.removed,
            lines: Vec::new(),
        };
        if files.len() >= MAX_FILES {
            let expected = counts
                .and_then(|counts| counts.get(&file.path).copied())
                .unwrap_or((file.added, file.removed));
            let file_cut = expected.0 + expected.1;
            if file_cut > 0 {
                cut += file_cut;
                cut_files += 1;
            }
            truncated = true;
            continue;
        }
        let mut kept_add = 0usize;
        let mut kept_del = 0usize;
        let mut file_cut = false;
        for row in &file.lines {
            let text = shorten(&clean(&row.text), MAX_ROW_CHARS);
            if rows >= MAX_ROWS || bytes.saturating_add(text.len()) > MAX_TEXT_BYTES {
                file_cut = true;
                continue;
            }
            rows += 1;
            bytes += text.len();
            if row.kind == DiffLine::Add {
                kept_add += 1;
            } else if row.kind == DiffLine::Del {
                kept_del += 1;
            }
            out.lines.push(Row {
                kind: kind_name(row.kind),
                text,
                line: row.line,
            });
        }
        let expected = counts
            .and_then(|counts| counts.get(&file.path).copied())
            .unwrap_or((file.added, file.removed));
        let missing = expected.0.saturating_sub(kept_add) + expected.1.saturating_sub(kept_del);
        if missing > 0 || file_cut {
            cut += missing;
            cut_files += 1;
            out.lines.push(Row {
                kind: "meta",
                text: "… recortado".to_owned(),
                line: None,
            });
            truncated = true;
        }
        // An untracked file is a preview of at most 120 lines: if it was cut,
        // the viewer is missing content and the note has to say so.
        if preview_cut.is_none()
            && file.status == Status::Added
            && file
                .lines
                .iter()
                .any(|row| row.kind == DiffLine::Meta && row.text.contains("preview recortado"))
        {
            if let Some(total) = dir.and_then(|dir| count_lines(&dir.join(&file.path))) {
                let missing = total.saturating_sub(file.added);
                if missing > 0 {
                    truncated = true;
                    preview_cut = Some(format!(
                        "preview recortado: {missing} líneas en {}",
                        out.path
                    ));
                }
            }
        }
        files.push(out);
    }
    if let Some(counts) = counts {
        for (path, (added, removed)) in counts {
            if seen.iter().any(|kept| kept == path) || is_operational(path) {
                continue;
            }
            if added + removed > 0 {
                cut += added + removed;
                cut_files += 1;
                truncated = true;
            }
        }
    }
    let mut notes: Vec<String> = Vec::new();
    if cut > 0 {
        let where_to = "el resto en Prefijo+G o en la terminal";
        let note = if cut_files == 1 {
            match files
                .iter()
                .find(|file| file.lines.iter().any(|row| row.text == "… recortado"))
            {
                Some(file) => format!("recortado: {cut} líneas en {}; {where_to}", file.path),
                None => format!("recortado: {cut} líneas en 1 archivo; {where_to}"),
            }
        } else {
            format!("recortado: {cut} líneas en {cut_files} archivos; {where_to}")
        };
        push_note(&mut notes, &note);
    }
    if let Some(note) = preview_cut {
        push_note(&mut notes, &note);
    }
    for note in &view.notes {
        // Our total already covers what `collect` cut; its own count is a
        // subset and would read as a second, smaller cut.
        if cut > 0 && note.starts_with("recortado:") {
            continue;
        }
        push_note(&mut notes, note);
    }
    Patch {
        files,
        notes,
        truncated,
        reason: None,
    }
}

/// The same filter `collect` uses: an operational file is not in the diff, so
/// it neither adds to nor subtracts from the cut total.
fn is_operational(path: &str) -> bool {
    diff::is_operational_path(path)
}

/// Lines in a file, bounded: only an untracked preview needs it.
fn count_lines(path: &Path) -> Option<usize> {
    const MAX_LINES: usize = 1_000_000;
    let file = std::fs::File::open(path).ok()?;
    let mut reader = std::io::BufReader::new(file);
    let mut buffer = String::new();
    let mut lines = 0usize;
    loop {
        buffer.clear();
        let read = std::io::BufRead::read_line(&mut reader, &mut buffer).ok()?;
        if read == 0 {
            return Some(lines);
        }
        lines += 1;
        if lines >= MAX_LINES {
            return Some(lines);
        }
    }
}

/// Why a collected view cannot be shown, if it cannot.
pub fn reason(view: &diff::DiffView) -> Option<&'static str> {
    if !view
        .notes
        .iter()
        .any(|note| note.contains("no es un repositorio git"))
    {
        return None;
    }
    if git_available() {
        Some("no es un repositorio git")
    } else {
        Some("git no disponible")
    }
}

fn git_available() -> bool {
    std::process::Command::new("git")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// The directory to read: the session's worktree, its repo, its cwd, and last
/// the root of the project this run attributed to it. A relative path is not
/// trusted (the daemon resolved it against its own directory).
pub fn directory(info: &SessionInfo, attribution: &Attribution) -> Option<PathBuf> {
    for path in [
        info.worktree.as_ref(),
        info.repo.as_ref(),
        info.cwd.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        if path.is_absolute() {
            return Some(path.clone());
        }
    }
    attribution
        .project_for(info)
        .and_then(|project| attribution.root_of(&project))
}

/// Per-directory patch cache: 5 s TTL and 8 entries, oldest insertion evicted.
#[derive(Default)]
pub struct Cache {
    entries: HashMap<PathBuf, (Instant, Patch)>,
    order: VecDeque<PathBuf>,
    #[cfg(test)]
    pub runs: usize,
}

impl Cache {
    pub fn current(&mut self, dir: &Path, now: Instant) -> Patch {
        if let Some((at, patch)) = self.entries.get(dir) {
            if now.saturating_duration_since(*at) < REFRESH {
                return patch.clone();
            }
        }
        #[cfg(test)]
        {
            self.runs += 1;
        }
        let view = diff::collect(dir);
        let counts = numstat(dir);
        let patch = trim_with(&view, Some(&counts), Some(dir));
        if self
            .entries
            .insert(dir.to_path_buf(), (now, patch.clone()))
            .is_none()
        {
            self.order.push_back(dir.to_path_buf());
            while self.order.len() > CACHE_ENTRIES {
                if let Some(old) = self.order.pop_front() {
                    self.entries.remove(&old);
                }
            }
        }
        patch
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    fn row(kind: DiffLine, text: &str, line: Option<u32>) -> diff::DiffRow {
        diff::DiffRow {
            kind,
            text: text.to_owned(),
            line,
        }
    }

    fn view(files: Vec<diff::DiffFile>, notes: &[&str]) -> diff::DiffView {
        diff::DiffView {
            dir: PathBuf::from("."),
            files,
            notes: notes.iter().map(|note| (*note).to_owned()).collect(),
            truncated: false,
        }
    }

    fn file(path: &str, rows: Vec<diff::DiffRow>) -> diff::DiffFile {
        diff::DiffFile {
            path: path.to_owned(),
            status: Status::Modified,
            added: rows.iter().filter(|row| row.kind == DiffLine::Add).count(),
            removed: rows.iter().filter(|row| row.kind == DiffLine::Del).count(),
            lines: rows,
        }
    }

    #[test]
    fn trimming_stops_at_the_caps_and_leaves_a_cut_row() {
        let rows: Vec<diff::DiffRow> = (0..3_000)
            .map(|index| row(DiffLine::Add, &format!("línea {index}"), Some(index + 1)))
            .collect();
        let long_path = format!("dir/{}", "x".repeat(400));
        let mut long = "y".repeat(500);
        long.push_str(" fin");
        let trimmed = trim(&view(
            vec![
                file(&long_path, vec![row(DiffLine::Add, &long, Some(1))]),
                file("b.rs", rows),
            ],
            &[],
        ));
        assert!(trimmed.truncated);
        assert_eq!(trimmed.files.len(), 2);
        assert_eq!(trimmed.files[0].path.chars().count(), MAX_PATH_CHARS);
        assert!(trimmed.files[0].path.ends_with('…'));
        let first = &trimmed.files[0].lines[0];
        assert_eq!(first.text.chars().count(), MAX_ROW_CHARS);
        assert!(first.text.ends_with('…'));
        let kept: usize = trimmed.files.iter().map(|file| file.lines.len()).sum();
        // 2.500 rows plus the `… recortado` marker of the one cut file.
        assert_eq!(kept, MAX_ROWS + 1);
        assert_eq!(trimmed.files[1].lines.last().unwrap().kind, "meta");
        assert_eq!(trimmed.files[1].lines.last().unwrap().text, "… recortado");
        assert!(trimmed
            .notes
            .iter()
            .any(|note| note.starts_with("recortado: 501 líneas")));
        assert!(trimmed.notes.iter().any(|note| note.contains("Prefijo+G")));
    }

    #[test]
    fn controls_are_sanitized_and_notes_are_bounded() {
        assert_eq!(clean("a\r\nb\tc\u{1}d"), "a b\tc d");
        let notes: Vec<String> = (0..9).map(|index| format!("nota {index}")).collect();
        let refs: Vec<&str> = notes.iter().map(String::as_str).collect();
        let trimmed = trim(&view(Vec::new(), &refs));
        assert_eq!(trimmed.notes.len(), MAX_NOTES);
        let long = "z".repeat(400);
        let one = trim(&view(Vec::new(), &[&long]));
        assert_eq!(one.notes[0].chars().count(), MAX_NOTE_CHARS);
        assert!(one.notes[0].ends_with('…'));
    }

    #[test]
    fn collect_reads_a_dirty_repository_with_lowercase_states() {
        let dir = repo("dirty");
        fs::write(dir.join("a.txt"), "uno\ndos\n").expect("a");
        fs::write(dir.join("nuevo.txt"), "x\n").expect("nuevo");
        let trimmed = trim(&diff::collect(&dir));
        let modified = trimmed
            .files
            .iter()
            .find(|file| file.path == "a.txt")
            .expect("modified");
        assert_eq!(modified.status, "modified");
        assert!(modified.added >= 1);
        assert!(modified
            .lines
            .iter()
            .any(|row| row.kind == "add" && row.line == Some(2)));
        let added = trimmed
            .files
            .iter()
            .find(|file| file.path == "nuevo.txt")
            .expect("untracked");
        assert_eq!(added.status, "added");
        assert!(added.lines.iter().any(|row| row.text == "x"));
        let binary = trimmed
            .files
            .iter()
            .find(|file| file.path == "bin.dat")
            .expect("binary");
        assert_eq!(binary.status, "binary");
        assert!(binary.lines.iter().all(|row| row.kind == "meta"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_cache_keeps_the_patch_inside_the_ttl() {
        let dir = repo("cache");
        let mut cache = Cache::default();
        let now = Instant::now();
        let first = cache.current(&dir, now);
        fs::write(dir.join("a.txt"), "cambio\n").expect("edit");
        let second = cache.current(&dir, now + Duration::from_secs(1));
        assert_eq!(first, second);
        assert_eq!(cache.runs, 1);
        let _ = cache.current(&dir, now + REFRESH + Duration::from_secs(1));
        assert_eq!(cache.runs, 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_directory_prefers_worktree_then_repo_then_cwd_then_the_project() {
        let root = std::env::temp_dir().join(format!("harpe-patch-dir-{}", std::process::id()));
        fs::create_dir_all(&root).expect("root");
        let project = crate::serve::projects::Project {
            id: "p1".to_owned(),
            name: "p1".to_owned(),
            root: root.clone(),
            sources: vec!["project".to_owned()],
        };
        let attribution = Attribution::new(HashMap::new(), &[project]);
        // Absolute on every platform: `C:/repo` is not absolute on Unix, and
        // the resolution is right to drop it there.
        #[cfg(windows)]
        let (repo, worktree) = (PathBuf::from("C:/repo"), PathBuf::from("C:/wt"));
        #[cfg(not(windows))]
        let (repo, worktree) = (PathBuf::from("/repo"), PathBuf::from("/wt"));
        let mut info = info_with(None, None, None);
        assert_eq!(directory(&info, &attribution), None);
        assert!(directory(&info, &attribution).is_none());
        info.cwd = Some(root.clone());
        assert_eq!(directory(&info, &attribution), Some(root.clone()));
        info.repo = Some(repo.clone());
        assert_eq!(directory(&info, &attribution), Some(repo.clone()));
        info.worktree = Some(worktree.clone());
        assert_eq!(directory(&info, &attribution), Some(worktree));
        // Without a path of its own, the attributed project root answers.
        let mut created = HashMap::new();
        created.insert("s1".to_owned(), "p1".to_owned());
        let attributed = Attribution::new(
            created,
            &[crate::serve::projects::Project {
                id: "p1".to_owned(),
                name: "p1".to_owned(),
                root: root.clone(),
                sources: vec!["project".to_owned()],
            }],
        );
        let mut orphan = info_with(None, None, None);
        orphan.id = "s1".to_owned();
        assert!(directory(&orphan, &attributed).is_some());
        orphan.id = "otra".to_owned();
        assert_eq!(directory(&orphan, &attributed), None);
        let _ = fs::remove_dir_all(&root);
    }

    fn rows_of(count: usize, text: &str) -> Vec<diff::DiffRow> {
        (0..count)
            .map(|index| {
                row(
                    DiffLine::Add,
                    &format!("{text} {index}"),
                    Some(index as u32 + 1),
                )
            })
            .collect()
    }

    #[test]
    fn a_file_cut_by_the_collector_still_gets_the_note() {
        // `collect` kept 1.500 of 1.600 lines; the web cap adds nothing here.
        let mut only = file("a.txt", rows_of(1_500, "x"));
        only.added = 1_600;
        let trimmed = trim(&view(vec![only], &[]));
        assert!(trimmed.truncated);
        assert_eq!(trimmed.notes.len(), 1);
        assert_eq!(
            trimmed.notes[0],
            "recortado: 100 líneas en a.txt; el resto en Prefijo+G o en la terminal"
        );
    }

    #[test]
    fn the_note_sums_the_collector_and_the_web_cut() {
        // A cut by the collector (1.600 → 1.500), B and C whole, and the web
        // row cap taking the last 200 from C: 100 + 200.
        let mut a = file("a.txt", rows_of(1_500, "a"));
        a.added = 1_600;
        let b = file("b.txt", rows_of(900, "b"));
        let c = file("c.txt", rows_of(900, "c"));
        let mut counts = HashMap::new();
        counts.insert("a.txt".to_owned(), (1_600, 0));
        counts.insert("b.txt".to_owned(), (900, 0));
        counts.insert("c.txt".to_owned(), (900, 0));
        let trimmed = trim_with(&view(vec![a, b, c], &[]), Some(&counts), None);
        assert!(trimmed.truncated);
        let total: usize = trimmed.files.iter().map(|file| file.lines.len()).sum();
        assert_eq!(total, MAX_ROWS + 2);
        // 100 cut by the collector (1.600 -> 1.500) and 800 by the row cap.
        assert_eq!(
            trimmed.notes[0],
            "recortado: 900 líneas en 2 archivos; el resto en Prefijo+G o en la terminal"
        );
    }

    #[test]
    fn the_byte_cap_cuts_and_says_so() {
        let long = "y".repeat(MAX_ROW_CHARS);
        let a = file("a.txt", rows_of(800, &long));
        let b = file("b.txt", rows_of(800, &long));
        let trimmed = trim(&view(vec![a, b], &[]));
        assert!(trimmed.truncated);
        let note = &trimmed.notes[0];
        assert!(note.starts_with("recortado: "), "{note}");
        assert!(note.contains(" en 2 archivos;"), "{note}");
        assert!(
            note.contains("Prefijo+G") && note.contains("terminal"),
            "{note}"
        );
    }

    #[test]
    fn files_dropped_by_the_file_cap_count_with_numstat() {
        let mut files = Vec::new();
        let mut counts = HashMap::new();
        for index in 0..(MAX_FILES + 2) {
            let path = format!("f{index}.txt");
            files.push(file(&path, rows_of(1, "z")));
            counts.insert(path, (1, 0));
        }
        let trimmed = trim_with(&view(files, &[]), Some(&counts), None);
        assert_eq!(trimmed.files.len(), MAX_FILES);
        assert!(
            trimmed.notes[0].starts_with("recortado: 2 líneas en 2 archivos"),
            "{:?}",
            trimmed.notes
        );
    }

    #[test]
    fn operational_files_are_not_counted_as_cut() {
        let dir = repo("operational");
        for path in [".harpe-delegation.md", ".harpe-annotations.md"] {
            fs::write(dir.join(path), "uno\n").expect("op");
        }
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(&dir)
                .output()
                .expect("git");
            assert!(output.status.success(), "{args:?}");
        };
        git(&["add", "-A"]);
        git(&[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@e",
            "commit",
            "-q",
            "-m",
            "op",
        ]);
        for path in [".harpe-delegation.md", ".harpe-annotations.md"] {
            fs::write(dir.join(path), "uno\ndos\ntres\n").expect("edit");
        }
        let view = diff::collect(&dir);
        assert!(view.files.is_empty(), "{:?}", view.files);
        let counts = numstat(&dir);
        let trimmed = trim_with(&view, Some(&counts), Some(&dir));
        assert!(trimmed.files.is_empty());
        assert!(!trimmed.truncated);
        assert!(trimmed.notes.is_empty(), "{:?}", trimmed.notes);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cut_untracked_preview_says_how_much_is_missing() {
        let dir = repo("preview");
        let mut text = String::new();
        for index in 0..500 {
            text.push_str(&format!("línea {index}\n"));
        }
        fs::write(dir.join("grande.txt"), text).expect("big");
        let view = diff::collect(&dir);
        let trimmed = trim_with(&view, Some(&numstat(&dir)), Some(&dir));
        assert!(trimmed.truncated);
        assert!(trimmed.files.iter().any(|file| file.path == "grande.txt"));
        assert!(
            trimmed
                .notes
                .iter()
                .any(|note| note == "preview recortado: 380 líneas en grande.txt"),
            "{:?}",
            trimmed.notes
        );
        let _ = fs::remove_dir_all(&dir);
    }
    fn info_with(worktree: Option<&str>, repo: Option<&str>, cwd: Option<&str>) -> SessionInfo {
        serde_json::from_value(serde_json::json!({
            "id": "s0",
            "command": [],
            "alive": true,
            "cols": 80,
            "rows": 24,
            "state": "Unknown",
            "needs_decision": false,
            "lines": 0,
            "bytes": 0,
            "limit_lines": 1000,
            "worktree": worktree,
            "repo": repo,
            "cwd": cwd,
        }))
        .expect("session info")
    }

    /// A temp repo with one modified file, one untracked file and one binary.
    fn repo(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harpe-patch-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("repo");
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(&path)
                .output()
                .expect("git");
            assert!(output.status.success(), "{args:?}");
        };
        git(&["init", "-q"]);
        fs::write(path.join("a.txt"), "uno\n").expect("a");
        fs::write(path.join("bin.dat"), [0u8, 1, 2, 3]).expect("bin");
        git(&["add", "a.txt", "bin.dat"]);
        git(&[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@e",
            "commit",
            "-q",
            "-m",
            "seed",
        ]);
        fs::write(path.join("a.txt"), "uno\ndos\n").expect("edit");
        fs::write(path.join("nuevo.txt"), "x\n").expect("nuevo");
        fs::write(path.join("bin.dat"), [0u8, 9, 9, 9]).expect("bin edit");
        path
    }
}

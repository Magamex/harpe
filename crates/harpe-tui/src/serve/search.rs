//! `GET /api/search`: find a file by name or a line by content, read-only.
//!
//! A plain `std::fs` walk from the project's canonical root — no ripgrep, no
//! dependency. The guard of the project listing is reused: `.git` (and its
//! Windows aliases), `.harpe`, `target` and `node_modules` are skipped, and so
//! is anything that is a symlink/junction, binary, not UTF-8 or larger than
//! `MAX_FILE`. The client sends a project id and a query, never a path.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::serve::projects::{self, Project};

pub const SCHEMA: &str = "harpe-search/v1";
pub const MAX_SCANNED_FILES: usize = 2_000;
pub const MAX_SCANNED_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_RESULTS: usize = 200;
pub const MAX_RESULT_FILES: usize = 50;
pub const MAX_LINE_CHARS: usize = 200;
pub const MAX_PATH_CHARS: usize = 300;
pub const MAX_BODY_BYTES: usize = 128 * 1024;
pub const SEARCH_DEADLINE_MS: u64 = 1_500;
pub const MIN_QUERY_CHARS: usize = 2;
pub const MAX_QUERY_CHARS: usize = 120;
pub const REFRESH: Duration = Duration::from_secs(5);
pub const CACHE_ENTRIES: usize = 16;

/// Directories skipped at any level, by name.
const SKIPPED: [&str; 3] = [".harpe", "target", "node_modules"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    pub line: u32,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileHit {
    /// Relative to the project root, `/` separated.
    pub path: String,
    /// True when the query matched the path itself.
    pub name: bool,
    pub lines: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Scanned {
    pub files: usize,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Report {
    pub schema: &'static str,
    pub project: String,
    pub q: String,
    pub files: Vec<FileHit>,
    pub scanned: Scanned,
    pub truncated: bool,
    pub deadline: bool,
    pub error: Option<String>,
}

/// Why a query cannot be served: the caller maps it to 400.
pub fn invalid_query(q: &str) -> Option<&'static str> {
    let chars = q.chars().count();
    if chars < MIN_QUERY_CHARS {
        return Some("la búsqueda necesita al menos 2 caracteres");
    }
    if chars > MAX_QUERY_CHARS {
        return Some("la búsqueda es demasiado larga");
    }
    if q.chars().any(|ch| ch.is_control()) {
        return Some("la búsqueda tiene caracteres de control");
    }
    None
}

fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(max.saturating_sub(1)).collect();
    short.push('…');
    short
}

/// ASCII-insensitive: `to_ascii_lowercase` leaves non-ASCII untouched, so those
/// code points compare exactly.
fn contains(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_ascii() {
        haystack.to_ascii_lowercase().contains(needle_lower)
    } else {
        haystack.contains(needle_lower)
    }
}

fn skipped_dir(name: &str) -> bool {
    projects::is_git_component(name) || SKIPPED.iter().any(|skip| name.eq_ignore_ascii_case(skip))
}

fn rel_path(parts: &[String]) -> String {
    parts.join("/")
}

/// Walk the project and collect name/content hits. Budgets, the deadline and
/// the body size are all checked as it goes; nothing here writes.
pub fn query(project: &Project, q: &str, started: Instant) -> Report {
    let needle = q.trim().to_ascii_lowercase();
    let root = std::fs::canonicalize(&project.root).unwrap_or_else(|_| project.root.clone());
    let git = projects::git_root(project);
    let mut report = Report {
        schema: SCHEMA,
        project: project.id.clone(),
        q: q.to_owned(),
        files: Vec::new(),
        scanned: Scanned { files: 0, bytes: 0 },
        truncated: false,
        deadline: false,
        error: None,
    };
    let mut stack: Vec<(PathBuf, Vec<String>)> = vec![(root, Vec::new())];
    let mut body = 0usize;
    let mut rows = 0usize;
    while let Some((dir, parts)) = stack.pop() {
        if started.elapsed() >= Duration::from_millis(SEARCH_DEADLINE_MS) {
            report.deadline = true;
            report.truncated = true;
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut items: Vec<(PathBuf, String)> = Vec::new();
        for item in entries.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            if skipped_dir(&name) {
                continue;
            }
            items.push((item.path(), name));
        }
        items.sort_by(|left, right| left.1.cmp(&right.1));
        // Depth-first with directories pushed after files would reorder; push
        // children in reverse so the pop order stays lexicographic.
        let mut children: Vec<(PathBuf, Vec<String>)> = Vec::new();
        for (path, name) in items {
            if started.elapsed() >= Duration::from_millis(SEARCH_DEADLINE_MS) {
                report.deadline = true;
                report.truncated = true;
                break;
            }
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let mut next = parts.clone();
            next.push(name);
            if meta.is_dir() {
                if let Some(git) = &git {
                    let Ok(canonical) = std::fs::canonicalize(&path) else {
                        continue;
                    };
                    if canon(canonical).starts_with(git) {
                        continue;
                    }
                }
                children.push((path, next));
                continue;
            }
            if !meta.is_file() || meta.len() > projects::MAX_FILE {
                continue;
            }
            if report.scanned.files >= MAX_SCANNED_FILES
                || report.scanned.bytes >= MAX_SCANNED_BYTES
            {
                report.truncated = true;
                break;
            }
            let relative = rel_path(&next);
            let named = contains(&relative, &needle);
            let bytes = std::fs::read(&path).ok();
            report.scanned.files += 1;
            let Some(bytes) = bytes else {
                continue;
            };
            report.scanned.bytes += bytes.len() as u64;
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            if text.contains('\0') {
                continue;
            }
            let mut lines = Vec::new();
            if !named || !text.is_empty() {
                for (index, line) in text.lines().enumerate() {
                    if !contains(line, &needle) {
                        continue;
                    }
                    if rows >= MAX_RESULTS {
                        report.truncated = true;
                        break;
                    }
                    let text = shorten(line.trim_end(), MAX_LINE_CHARS);
                    body += text.len() + 24;
                    if body > MAX_BODY_BYTES {
                        report.truncated = true;
                        break;
                    }
                    rows += 1;
                    lines.push(Row {
                        line: index as u32 + 1,
                        text,
                    });
                }
            }
            if named || !lines.is_empty() {
                if report.files.len() >= MAX_RESULT_FILES {
                    report.truncated = true;
                    break;
                }
                report.files.push(FileHit {
                    path: shorten(&relative, MAX_PATH_CHARS),
                    name: named,
                    lines,
                });
            }
            if report.truncated {
                break;
            }
        }
        for child in children.into_iter().rev() {
            stack.push(child);
        }
    }
    report
        .files
        .sort_by(|left, right| left.path.cmp(&right.path));
    report
}

/// The same form `git_root` uses, so the comparison is exact on Windows too.
fn canon(path: PathBuf) -> PathBuf {
    projects::share_path(path)
}

/// The most recent answer per (project, query): 5 s, 16 entries.
#[derive(Default)]
pub struct Cache {
    entries: HashMap<(String, String), (Instant, Report)>,
    order: VecDeque<(String, String)>,
    #[cfg(test)]
    pub runs: usize,
}

impl Cache {
    pub fn current(&mut self, project: &Project, q: &str, now: Instant) -> Report {
        let key = (project.id.clone(), q.to_owned());
        if let Some((at, report)) = self.entries.get(&key) {
            if now.saturating_duration_since(*at) < REFRESH {
                return report.clone();
            }
        }
        #[cfg(test)]
        {
            self.runs += 1;
        }
        let report = query(project, q, now);
        if self
            .entries
            .insert(key.clone(), (now, report.clone()))
            .is_none()
        {
            self.order.push_back(key);
            while self.order.len() > CACHE_ENTRIES {
                if let Some(old) = self.order.pop_front() {
                    self.entries.remove(&old);
                }
            }
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_project(label: &str) -> (PathBuf, Project) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "harpe-search-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("root");
        let project = Project {
            id: "p1".to_owned(),
            name: "p1".to_owned(),
            root: root.clone(),
            sources: vec!["project".to_owned()],
        };
        (root, project)
    }

    fn start() -> Instant {
        Instant::now()
    }

    #[test]
    fn name_and_content_hits_group_by_file_with_real_lines() {
        let (root, project) = temp_project("hits");
        fs::write(root.join("receipts.rs"), "fn uno() {}\n").expect("a");
        fs::write(
            root.join("other.rs"),
            "primera\npub fn receipts() {}\ntercera\n",
        )
        .expect("b");
        fs::write(root.join("notes.txt"), "RECEIPTS en mayúsculas\n").expect("c");
        let report = query(&project, "receipts", start());
        let paths: Vec<&str> = report.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["notes.txt", "other.rs", "receipts.rs"]);
        let other = report
            .files
            .iter()
            .find(|file| file.path == "other.rs")
            .expect("other");
        assert!(!other.name);
        assert_eq!(other.lines.len(), 1);
        assert_eq!(other.lines[0].line, 2);
        assert!(other.lines[0].text.contains("receipts"));
        let name = report
            .files
            .iter()
            .find(|file| file.path == "receipts.rs")
            .expect("name hit");
        assert!(name.name);
        let notes = report
            .files
            .iter()
            .find(|file| file.path == "notes.txt")
            .expect("case");
        assert_eq!(notes.lines.len(), 1, "ASCII-insensitive content match");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_guard_skips_git_harpe_target_node_modules_and_links() {
        let (root, project) = temp_project("guard");
        for dir in [".git", ".GIT", ".harpe", "target", "node_modules"] {
            let path = root.join(dir);
            fs::create_dir_all(&path).expect("dir");
            fs::write(path.join("hit.txt"), "secret needle\n").expect("inside");
        }
        fs::create_dir_all(root.join("src")).expect("src");
        fs::write(root.join("src/hit.txt"), "secret needle aquí\n").expect("file");
        fs::write(root.join("bin.dat"), [0u8, 1, 2, 3]).expect("bin");
        fs::write(root.join("latin.dat"), [0xff, 0xfe, 0x6e]).expect("latin");
        let big = "x".repeat(projects::MAX_FILE as usize + 1);
        fs::write(root.join("big.txt"), big).expect("big");
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/passwd", root.join("link.txt")).expect("symlink");
        let report = query(&project, "needle", start());
        let paths: Vec<&str> = report.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["src/hit.txt"], "{paths:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_caps_truncate_lines_paths_and_results() {
        let (root, project) = temp_project("caps");
        let long = format!("needle {}\n", "z".repeat(400));
        fs::write(root.join("aaa-long.txt"), long).expect("long");
        for index in 0..60 {
            fs::write(root.join(format!("f{index:02}.txt")), "needle\n").expect("many");
        }
        let report = query(&project, "needle", start());
        assert!(report.truncated);
        assert_eq!(report.files.len(), MAX_RESULT_FILES);
        let long = report
            .files
            .iter()
            .find(|file| file.path == "aaa-long.txt")
            .expect("long");
        assert_eq!(long.lines[0].text.chars().count(), MAX_LINE_CHARS);
        assert!(long.lines[0].text.ends_with('…'));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_past_deadline_returns_what_it_has_without_panicking() {
        let (root, project) = temp_project("deadline");
        for index in 0..20 {
            fs::write(root.join(format!("f{index}.txt")), "needle\n").expect("file");
        }
        let past = Instant::now() - Duration::from_secs(5);
        let report = query(&project, "needle", past);
        assert!(report.deadline);
        assert!(report.truncated);
        assert!(report.files.is_empty());
        assert_eq!(report.scanned.files, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_cache_keeps_the_answer_for_five_seconds() {
        let (root, project) = temp_project("cache");
        fs::write(root.join("a.txt"), "needle\n").expect("file");
        let mut cache = Cache::default();
        let now = Instant::now();
        let first = cache.current(&project, "needle", now);
        fs::write(root.join("b.txt"), "needle\n").expect("new");
        let second = cache.current(&project, "needle", now + Duration::from_secs(1));
        assert_eq!(first, second);
        assert_eq!(cache.runs, 1);
        let third = cache.current(&project, "needle", now + REFRESH + Duration::from_secs(1));
        assert_eq!(third.files.len(), 2);
        assert_eq!(cache.runs, 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_query_is_validated_and_non_ascii_compares_exactly() {
        for bad in ["", "a", &"x".repeat(MAX_QUERY_CHARS + 1), "a\nb", "a\tb"] {
            assert!(invalid_query(bad).is_some(), "{bad:?}");
        }
        // The handler trims first, so these reach the validator as "" and "a".
        assert!(invalid_query("  ".trim()).is_some());
        assert!(invalid_query(" a ".trim()).is_some());
        assert!(invalid_query("ab").is_none());
        assert!(invalid_query("ñandú").is_none());
        let (root, project) = temp_project("unicode");
        fs::write(root.join("a.txt"), "ñandú\nNANDU\n").expect("a");
        let report = query(&project, "ÑANDÚ", start());
        assert!(report.files.is_empty(), "no-ASCII is exact, not folded");
        let report = query(&project, "ñandú", start());
        assert_eq!(report.files.len(), 1);
        assert_eq!(report.files[0].lines.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }
}

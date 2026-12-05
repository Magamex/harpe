//! Bounded, read-only git summary for one panel.
//!
//! Git runs with `--no-optional-locks` (and `GIT_OPTIONAL_LOCKS=0`) so `status`
//! and `diff` do not refresh the index as a side effect, plus `--no-color`,
//! `--no-ext-diff` and `--no-textconv` like the interactive diff. Only counts
//! cross the wire: paths, patches and previews never do.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use serde::Serialize;

pub const MAX_FILES: usize = 200;
pub const MAX_UNTRACKED: usize = 5_000;
pub const REFRESH: Duration = Duration::from_secs(5);
pub const CACHE_ENTRIES: usize = 16;
const MAX_ERROR_CHARS: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub available: bool,
    pub files: usize,
    pub added: usize,
    pub removed: usize,
    pub untracked: usize,
    pub binary: usize,
    pub truncated: bool,
    pub error: Option<String>,
}

impl Summary {
    fn unavailable(error: &str) -> Self {
        Self {
            available: false,
            files: 0,
            added: 0,
            removed: 0,
            untracked: 0,
            binary: 0,
            truncated: false,
            error: Some(error.to_owned()),
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> std::io::Result<Output> {
    Command::new("git")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["--no-optional-locks", "-C"])
        .arg(dir)
        .args(["-c", "core.quotepath=false"])
        .args(args)
        .output()
}

fn numstat(dir: &Path, extra: &[&str]) -> Option<String> {
    let mut args = vec!["diff", "--numstat"];
    args.extend_from_slice(extra);
    args.extend_from_slice(&["--no-color", "--no-ext-diff", "--no-textconv", "--"]);
    let output = git(dir, &args).ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[derive(Default)]
struct Totals {
    files: usize,
    added: usize,
    removed: usize,
    binary: usize,
    truncated: bool,
}

fn add_numstat(text: &str, totals: &mut Totals) {
    for line in text.lines() {
        let mut parts = line.split('\t');
        let added = parts.next().unwrap_or("");
        let removed = parts.next().unwrap_or("");
        let path = parts.next().unwrap_or("");
        if path.is_empty() {
            continue;
        }
        if totals.files == MAX_FILES {
            totals.truncated = true;
            continue;
        }
        totals.files += 1;
        if added == "-" || removed == "-" {
            totals.binary += 1;
        } else {
            totals.added = totals.added.saturating_add(added.parse().unwrap_or(0));
            totals.removed = totals.removed.saturating_add(removed.parse().unwrap_or(0));
        }
    }
}

fn untracked_count(text: &str) -> (usize, bool) {
    let mut count = 0usize;
    let mut truncated = false;
    for line in text.lines() {
        if !line.starts_with("??") {
            continue;
        }
        if count == MAX_UNTRACKED {
            truncated = true;
        } else {
            count += 1;
        }
    }
    (count, truncated)
}

/// Collect the bounded summary. A clean or unborn repository is available with
/// zero counts; only a missing git, a non-repository or a real failure is not.
pub fn collect(dir: &Path) -> Summary {
    let status = match git(dir, &["status", "--porcelain=v1", "--untracked-files=all"]) {
        Ok(output) if output.status.success() => output,
        Ok(_) => return Summary::unavailable("no es un repositorio git"),
        Err(_) => return Summary::unavailable("git no disponible"),
    };
    let status_text = String::from_utf8_lossy(&status.stdout);
    let (untracked, untracked_truncated) = untracked_count(&status_text);

    let mut totals = Totals::default();
    match numstat(dir, &["HEAD"]) {
        Some(text) => add_numstat(&text, &mut totals),
        None => {
            // Unborn HEAD: sum the working tree and the index when each answers.
            let mut any = false;
            if let Some(text) = numstat(dir, &[]) {
                add_numstat(&text, &mut totals);
                any = true;
            }
            if let Some(text) = numstat(dir, &["--cached"]) {
                add_numstat(&text, &mut totals);
                any = true;
            }
            if !any {
                // A repository without HEAD and without staged/unstaged changes.
            }
        }
    }

    Summary {
        available: true,
        files: totals.files,
        added: totals.added,
        removed: totals.removed,
        untracked,
        binary: totals.binary,
        truncated: totals.truncated || untracked_truncated,
        error: None,
    }
}

/// Per-repo summary cache: 5 s TTL and 16 entries, oldest insertion evicted.
#[derive(Default)]
pub struct PanelDiff {
    entries: HashMap<PathBuf, (Instant, Summary)>,
    order: VecDeque<PathBuf>,
    #[cfg(test)]
    pub runs: usize,
}

impl PanelDiff {
    pub fn current(&mut self, repo: &Path, now: Instant) -> Summary {
        if let Some((at, summary)) = self.entries.get(repo) {
            if now.saturating_duration_since(*at) < REFRESH {
                return summary.clone();
            }
        }
        #[cfg(test)]
        {
            self.runs += 1;
        }
        let summary = collect(repo);
        if self
            .entries
            .insert(repo.to_path_buf(), (now, summary.clone()))
            .is_none()
        {
            self.order.push_back(repo.to_path_buf());
            while self.order.len() > CACHE_ENTRIES {
                if let Some(old) = self.order.pop_front() {
                    self.entries.remove(&old);
                }
            }
        }
        summary
    }
}

#[allow(dead_code)]
fn bounded(text: &str) -> String {
    if text.chars().count() <= MAX_ERROR_CHARS {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(MAX_ERROR_CHARS - 1).collect();
    short.push('…');
    short
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn repo(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harpe-serve-diff-{label}-{}-{nanos}",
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
        git(&[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@e",
            "commit",
            "--allow-empty",
            "-q",
            "-m",
            "seed",
        ]);
        path
    }

    #[test]
    fn a_clean_repo_is_available_with_zero_counts() {
        let dir = repo("clean");
        let summary = collect(&dir);
        assert!(summary.available, "{summary:?}");
        assert_eq!((summary.files, summary.added, summary.removed), (0, 0, 0));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn counts_numbers_and_marks_untracked_without_exposing_paths() {
        let dir = repo("counts");
        fs::write(dir.join("a.txt"), "uno\n").expect("a");
        let run = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(&dir)
                .output()
                .expect("git");
            assert!(output.status.success(), "{args:?}");
        };
        run(&["add", "a.txt"]);
        run(&[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@e",
            "commit",
            "-q",
            "-m",
            "a",
        ]);
        fs::write(dir.join("a.txt"), "uno\ndos\n").expect("edit");
        fs::write(dir.join("nuevo.txt"), "x\n").expect("nuevo");
        let summary = collect(&dir);
        assert!(summary.available, "{summary:?}");
        assert_eq!(summary.untracked, 1);
        assert_eq!(summary.added, 1);
        assert_eq!(summary.files, 1);
        let text = serde_json::to_string(&summary).expect("json");
        assert!(!text.contains("a.txt"), "{text}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_cache_keeps_the_old_value_inside_the_ttl() {
        let dir = repo("cache");
        let mut cache = PanelDiff::default();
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
    fn a_missing_directory_is_not_a_repository() {
        let summary = collect(Path::new("no-existe-harpe-diff"));
        assert!(!summary.available);
        assert!(summary.error.is_some());
    }

    #[test]
    fn untracked_count_stops_at_five_thousand() {
        let text = "?? x\n".repeat(MAX_UNTRACKED + 1);
        assert_eq!(untracked_count(&text), (MAX_UNTRACKED, true));
        let exact = "?? x\n".repeat(MAX_UNTRACKED);
        assert_eq!(untracked_count(&exact), (MAX_UNTRACKED, false));
    }
}

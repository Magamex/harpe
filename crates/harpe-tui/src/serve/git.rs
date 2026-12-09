//! Read-only git state per project for the home tree.
//!
//! One `git status --porcelain=v2 --branch --untracked-files=normal` per root,
//! with `--no-optional-locks` and `GIT_OPTIONAL_LOCKS=0`, gives the branch,
//! `ahead`/`behind` and a bounded change count. Nothing is fetched, pulled or
//! checked out, and only counts and the branch name cross the wire: no paths,
//! no remote, no `stderr`.
//!
//! It is its own endpoint with its own cache and mutex: measured at 94–140 ms
//! per root, it does not fit the 700/900 ms budget of `/api/state`, and a slow
//! repository must not mark the rest of the page partial.

use std::collections::{HashMap, VecDeque};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use super::projects::Project;

pub const SCHEMA: &str = "harpe-git/v1";
pub const REFRESH: Duration = Duration::from_secs(5);
pub const CACHE_ENTRIES: usize = 16;
/// Eight roots fit the measured budget; the rest stay in the tree without git.
pub const MAX_PROJECTS: usize = 8;
/// The whole response starts no git after this point.
pub const BUDGET_MS: u64 = 1_200;
/// One repository never gets more than this.
pub const GIT_TIMEOUT_MS: u64 = 800;
pub const MAX_CHANGED: usize = 999;
const MAX_BRANCH_CHARS: usize = 80;

/// One row per project of the run; `error` is one of the fixed phrases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectGit {
    pub id: String,
    pub branch: Option<String>,
    pub dirty: bool,
    pub changed: usize,
    pub ahead: Option<i64>,
    pub behind: Option<i64>,
    pub truncated: bool,
    pub error: Option<String>,
}

impl ProjectGit {
    fn failed(id: &str, error: &str) -> Self {
        Self {
            id: id.to_owned(),
            branch: None,
            dirty: false,
            changed: 0,
            ahead: None,
            behind: None,
            truncated: false,
            error: Some(error.to_owned()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub schema: String,
    pub generated_at: u64,
    pub truncated: bool,
    pub partial: bool,
    pub projects: Vec<ProjectGit>,
}

/// Parsed `status --porcelain=v2 --branch` output. Only `branch.head` and
/// `branch.ab` are read; the upstream line is ignored on purpose.
pub fn parse_v2(id: &str, stdout: &str) -> ProjectGit {
    let mut branch: Option<String> = None;
    let mut ahead = None;
    let mut behind = None;
    let mut changed = 0usize;
    let mut truncated = false;
    for line in stdout.lines() {
        if let Some(value) = line.strip_prefix("# branch.head ") {
            branch = clean_branch(value);
            continue;
        }
        if let Some(value) = line.strip_prefix("# branch.ab ") {
            let mut parts = value.split_whitespace();
            let plus = parts.next().and_then(|token| token.strip_prefix('+'));
            let minus = parts.next().and_then(|token| token.strip_prefix('-'));
            ahead = plus.and_then(|token| token.parse::<i64>().ok());
            behind = minus.and_then(|token| token.parse::<i64>().ok());
            continue;
        }
        // `1`, `2` and `u` are tracked changes; `?` is untracked (with
        // `-u normal` a whole directory counts once); `!` is ignored.
        let counts = line.starts_with("1 ")
            || line.starts_with("2 ")
            || line.starts_with("u ")
            || line.starts_with("? ");
        if counts {
            if changed == MAX_CHANGED {
                truncated = true;
            } else {
                changed += 1;
            }
        }
    }
    ProjectGit {
        id: id.to_owned(),
        branch,
        dirty: changed > 0,
        changed,
        ahead,
        behind,
        truncated,
        error: None,
    }
}

fn clean_branch(raw: &str) -> Option<String> {
    let text = raw.trim();
    if text == "(detached)" || text.eq_ignore_ascii_case("detached") {
        return Some("detached".to_owned());
    }
    let without_controls: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let collapsed = without_controls
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let bounded: String = collapsed.chars().take(MAX_BRANCH_CHARS).collect();
    Some(bounded.trim_end().to_owned()).filter(|value| !value.is_empty())
}

/// A failure is one of these four words; `stderr` is never returned.
pub fn classify(error: &std::io::Error, stderr: &str) -> &'static str {
    if error.kind() == std::io::ErrorKind::NotFound {
        return "sin git";
    }
    if stderr.contains("not a git repository") || stderr.contains("not a repository") {
        return "no repo";
    }
    "git"
}

/// Runs one `git status` with a wall-clock cap. The child is killed on timeout:
/// a pathological repository cannot hang the endpoint.
fn run_status(root: &Path, timeout: Duration) -> Result<String, &'static str> {
    let mut child = Command::new("git")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["--no-optional-locks", "-C"])
        .arg(root)
        .args([
            "-c",
            "core.quotepath=false",
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=normal",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| classify(&error, ""))?;
    let stdout = child.stdout.take().ok_or("git")?;
    let stderr = child.stderr.take().ok_or("git")?;
    let (tx, rx) = mpsc::channel();
    let out_tx = tx.clone();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = BufReader::new(stdout).read_to_string(&mut text);
        let _ = out_tx.send((true, text));
    });
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = BufReader::new(stderr).read_to_string(&mut text);
        let _ = tx.send((false, text));
    });

    let deadline = Instant::now() + timeout;
    let mut out = String::new();
    let mut err = String::new();
    let mut have_out = false;
    let mut have_err = false;
    while !(have_out && have_err) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("deadline");
        }
        match rx.recv_timeout(left) {
            Ok((true, text)) => {
                out = text;
                have_out = true;
            }
            Ok((false, text)) => {
                err = text;
                have_err = true;
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("deadline");
            }
        }
    }
    match child.wait() {
        Ok(status) if status.success() => Ok(out),
        Ok(_) if err.contains("not a git repository") => Err("no repo"),
        Ok(_) => Err("git"),
        Err(_) => Err("git"),
    }
}

fn project_row(root: &Path, id: &str, timeout: Duration) -> ProjectGit {
    match run_status(root, timeout) {
        Ok(text) => parse_v2(id, &text),
        Err(error) => ProjectGit::failed(id, error),
    }
}

/// Per-root rows kept for `REFRESH`, so several tabs and reloads do not pay the
/// git cost again. It lives in its own mutex: a slow `/api/git` must not block
/// the `/api/state` poll.
#[derive(Debug, Default)]
pub struct Cache {
    entries: HashMap<PathBuf, (Instant, ProjectGit)>,
    order: VecDeque<PathBuf>,
}

impl Cache {
    fn get(&self, root: &Path, now: Instant) -> Option<ProjectGit> {
        self.entries
            .get(root)
            .filter(|(at, _)| now.saturating_duration_since(*at) < REFRESH)
            .map(|(_, row)| row.clone())
    }

    fn put(&mut self, root: PathBuf, row: ProjectGit, now: Instant) {
        if self.entries.insert(root.clone(), (now, row)).is_none() {
            self.order.push_back(root);
            while self.order.len() > CACHE_ENTRIES {
                if let Some(old) = self.order.pop_front() {
                    self.entries.remove(&old);
                }
            }
        }
    }
}

fn generated_at() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs()
}

/// The response for this run: at most eight rows, each with its own cap, and a
/// total budget that marks what did not fit as `deadline` without cutting the
/// JSON.
pub fn report(projects: &[Project], cache: &mut Cache, now: Instant) -> Report {
    let deadline = Instant::now() + Duration::from_millis(BUDGET_MS);
    report_from(projects, cache, now, Some(deadline), &project_row)
}

/// `deadline: None` means the total budget was already spent (tests inject it);
/// `Some` is the wall-clock instant after which no git starts.
fn report_from(
    projects: &[Project],
    cache: &mut Cache,
    now: Instant,
    deadline: Option<Instant>,
    run: &dyn Fn(&Path, &str, Duration) -> ProjectGit,
) -> Report {
    let mut rows = Vec::new();
    let mut partial = false;
    let truncated = projects.len() > MAX_PROJECTS;
    for project in projects.iter().take(MAX_PROJECTS) {
        let root = std::fs::canonicalize(&project.root).unwrap_or_else(|_| project.root.clone());
        if let Some(cached) = cache.get(&root, now) {
            rows.push(cached);
            continue;
        }
        let left = deadline.map_or(Duration::ZERO, |deadline| {
            deadline.saturating_duration_since(Instant::now())
        });
        if left.is_zero() {
            rows.push(ProjectGit::failed(&project.id, "deadline"));
            partial = true;
            continue;
        }
        let timeout = left.min(Duration::from_millis(GIT_TIMEOUT_MS));
        let row = run(&root, &project.id, timeout);
        if row.error.as_deref() == Some("deadline") {
            partial = true;
        }
        cache.put(root, row.clone(), now);
        rows.push(row);
    }
    Report {
        schema: SCHEMA.to_owned(),
        generated_at: generated_at(),
        truncated,
        partial,
        projects: rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn project(id: &str, root: &Path) -> Project {
        Project {
            id: id.to_owned(),
            name: id.to_owned(),
            root: root.to_path_buf(),
            sources: vec!["project".to_owned()],
        }
    }

    fn empty_project(id: &str) -> ProjectGit {
        ProjectGit {
            id: id.to_owned(),
            branch: None,
            dirty: false,
            changed: 0,
            ahead: None,
            behind: None,
            truncated: false,
            error: None,
        }
    }

    #[test]
    fn a_clean_repo_carries_the_branch_and_the_distance() {
        let row = parse_v2(
            "p1",
            "# branch.oid abc\n# branch.head master\n# branch.upstream origin/master\n# branch.ab +2 -1\n",
        );
        assert_eq!(row.branch.as_deref(), Some("master"));
        assert_eq!((row.ahead, row.behind), (Some(2), Some(1)));
        assert!(!row.dirty);
        assert_eq!(row.changed, 0);
        assert!(row.error.is_none());
    }

    #[test]
    fn changes_count_tracked_untracked_and_ignore_ignored() {
        let row = parse_v2(
            "p1",
            "# branch.head trunk\n\
             1 .M N... 100644 100644 100644 a b f.txt\n\
             2 R. N... 100644 100644 100644 a b g.txt\n\
             u UU N... 100644 100644 100644 a b h.txt\n\
             ? uno.txt\n\
             ? carpeta/\n\
             ! node_modules/\n",
        );
        assert_eq!(row.changed, 5);
        assert!(row.dirty);
        assert!(!row.truncated);
    }

    #[test]
    fn detached_and_unborn_repos_are_read_without_inventing() {
        let detached = parse_v2("p1", "# branch.oid abc\n# branch.head (detached)\n");
        assert_eq!(detached.branch.as_deref(), Some("detached"));
        assert_eq!((detached.ahead, detached.behind), (None, None));

        let unborn = parse_v2(
            "p1",
            "# branch.oid (initial)\n# branch.head trunk\n? uno.txt\n",
        );
        assert_eq!(unborn.branch.as_deref(), Some("trunk"));
        assert_eq!((unborn.ahead, unborn.behind), (None, None));
        assert_eq!(unborn.changed, 1);
    }

    #[test]
    fn counts_and_names_are_capped() {
        let mut text = String::from("# branch.head master\n");
        for index in 0..1_000 {
            text.push_str(&format!("? f{index}\n"));
        }
        let row = parse_v2("p1", &text);
        assert_eq!(row.changed, MAX_CHANGED);
        assert!(row.truncated);

        let long = "x".repeat(200);
        let row = parse_v2("p1", &format!("# branch.head {long}\n"));
        assert_eq!(row.branch.map(|branch| branch.chars().count()), Some(80));

        let controls = parse_v2("p1", "# branch.head ma\u{1b}ster\n");
        assert_eq!(controls.branch.as_deref(), Some("ma ster"));

        let empty = parse_v2("p1", "# branch.head    \n");
        assert!(empty.branch.is_none(), "{empty:?}");
    }

    #[test]
    fn a_missing_repo_is_told_apart_from_a_missing_git() {
        let not_repo = classify(
            &std::io::Error::other("exit"),
            "fatal: not a git repository (or any of the parent directories): .git",
        );
        assert_eq!(not_repo, "no repo");
        let missing = classify(
            &std::io::Error::new(std::io::ErrorKind::NotFound, "spawn"),
            "",
        );
        assert_eq!(missing, "sin git");
        let other = classify(&std::io::Error::other("x"), "");
        assert_eq!(other, "git");

        let dir = std::env::temp_dir().join(format!(
            "harpe-git-norepo-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let row = project_row(&dir, "p1", Duration::from_millis(GIT_TIMEOUT_MS));
        assert_eq!(row.error.as_deref(), Some("no repo"), "{row:?}");
        assert!(row.branch.is_none());
        assert_eq!(row.changed, 0);
        let _ = std::fs::remove_dir_all(&dir);

        let gone = dir.join("no-existe");
        let row = project_row(&gone, "p1", Duration::from_millis(GIT_TIMEOUT_MS));
        assert!(row.error.is_some(), "{row:?}");
        assert!(!row.error.as_deref().unwrap_or("").contains('/'), "{row:?}");
    }

    #[test]
    fn the_cache_keeps_a_row_for_five_seconds() {
        let mut cache = Cache::default();
        let now = Instant::now();
        let root = PathBuf::from("C:/repo");
        cache.put(root.clone(), empty_project("p1"), now);
        assert!(cache.get(&root, now + Duration::from_secs(1)).is_some());
        assert!(cache
            .get(&root, now + REFRESH + Duration::from_secs(1))
            .is_none());

        for index in 0..(CACHE_ENTRIES + 2) {
            let path = PathBuf::from(format!("C:/repo{index}"));
            cache.put(path, empty_project("px"), now);
        }
        assert_eq!(cache.entries.len(), CACHE_ENTRIES);
    }

    #[test]
    fn the_budget_marks_deadlines_and_the_cap_truncates() {
        let runs = Cell::new(0usize);
        let mut cache = Cache::default();
        let projects: Vec<Project> = (0..(MAX_PROJECTS + 1))
            .map(|index| project(&format!("p{index}"), Path::new(&format!("C:/repo{index}"))))
            .collect();
        // Clock already past the budget: nothing runs, every row is a deadline.
        let now = Instant::now();
        let report = report_from(&projects, &mut cache, now, None, &|_, _, _| {
            runs.set(runs.get() + 1);
            empty_project("x")
        });
        assert!(report.truncated, "9 proyectos");
        assert_eq!(report.projects.len(), MAX_PROJECTS);
        assert!(report.partial);
        assert!(report
            .projects
            .iter()
            .all(|row| row.error.as_deref() == Some("deadline")));
        assert_eq!(runs.get(), 0);

        // On time: one run per project, then the cache serves the second call.
        let mut cache = Cache::default();
        let deadline = Some(now + Duration::from_millis(BUDGET_MS));
        let report = report_from(&projects, &mut cache, now, deadline, &|_, id, _| {
            runs.set(runs.get() + 1);
            empty_project(id)
        });
        assert!(!report.partial);
        assert_eq!(runs.get(), MAX_PROJECTS);
        let again = report_from(&projects, &mut cache, now, deadline, &|_, id, _| {
            runs.set(runs.get() + 1);
            empty_project(id)
        });
        assert_eq!(runs.get(), MAX_PROJECTS, "la caché evita correr git");
        assert_eq!(again.projects.len(), MAX_PROJECTS);
    }
}

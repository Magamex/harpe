//! Read-only review status for the agent sidebar.
//!
//! `harpe-review` decides the risk level; this module only turns that decision
//! into a small status the dashboard can render. It never writes files, runs
//! checks, calls a model or changes the daemon protocol.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use harpe_receipts::{candidate_paths, ChecksConfig};
use harpe_review::{assess, plan, ReviewConfig};
use harpe_server::session::SessionInfo;
use serde::Serialize;

/// How often a live dashboard recomputes the candidate and its rules. The
/// sidebar is a status view, not a git watcher, so a few seconds of lag is
/// preferable to running `git diff` on every poll.
pub const REVIEW_REFRESH: Duration = Duration::from_secs(5);
const MAX_ERROR_CHARS: usize = 160;
const HASH_CHARS: usize = 8;

/// Bounded summary of one deterministic review assessment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewView {
    pub level: harpe_review::Level,
    pub candidate: String,
    pub signals: usize,
    pub lenses: usize,
    pub independent: bool,
    pub files: usize,
}

/// What the dashboard knows about review. Errors are data: a broken rules file
/// must not hide the PTY state or crash the sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReviewStatus {
    /// The effective profile turned this piece off.
    Off,
    /// No frozen candidate files: a clean tree or an empty repo.
    NoCandidates,
    Ready(ReviewView),
    Error {
        message: String,
    },
}

/// Per-panel review cache. The mux polls RDD at its own tick, never in the
/// one-second session poll; the cache keeps sibling worktrees independent.
#[derive(Debug, Default)]
pub struct PanelReview {
    cache: HashMap<PathBuf, (Instant, ReviewStatus)>,
}

impl PanelReview {
    /// A fresh status for `repo`, or a cached one younger than `REVIEW_REFRESH`.
    /// Disabled review returns `Off` without touching git.
    pub fn current(
        &mut self,
        repo: &Path,
        dir: &Path,
        now: Instant,
        enabled: bool,
    ) -> ReviewStatus {
        if !enabled {
            return ReviewStatus::Off;
        }
        if let Some((at, status)) = self.cache.get(repo) {
            if now.saturating_duration_since(*at) < REVIEW_REFRESH {
                return status.clone();
            }
        }
        let status = observe(repo, dir);
        self.cache.insert(repo.to_path_buf(), (now, status.clone()));
        status
    }
}

/// The repository whose diff belongs to this panel: its worktree, then its
/// declared repo, then the mux working directory. A panel without a session
/// has no repo.
pub fn panel_repo(info: Option<&SessionInfo>, mux_cwd: &Path) -> Option<PathBuf> {
    let info = info?;
    Some(
        info.worktree
            .clone()
            .or_else(|| info.repo.clone())
            .unwrap_or_else(|| mux_cwd.to_path_buf()),
    )
}

fn bound_message(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect();
    if clean.chars().count() <= MAX_ERROR_CHARS {
        return clean;
    }
    let keep = MAX_ERROR_CHARS.saturating_sub(1);
    let mut short: String = clean.chars().take(keep).collect();
    short.push('…');
    short
}

/// Derive a status from explicit candidate paths. Kept separate from git
/// discovery so the contract can be tested without a repository.
pub fn observe_paths(repo: &Path, dir: &Path, paths: &[String]) -> ReviewStatus {
    if paths.is_empty() {
        return ReviewStatus::NoCandidates;
    }
    let result = (|| -> anyhow::Result<ReviewView> {
        let config = ReviewConfig::load(dir)?;
        let checks = ChecksConfig {
            checks: Vec::new(),
            findings: Vec::new(),
        };
        let assessment = assess(repo, paths, &config)?;
        let review = plan(&assessment, &checks);
        Ok(ReviewView {
            level: review.level,
            candidate: review.candidate,
            signals: review.signals.len(),
            lenses: review.lenses.len(),
            independent: review.independent,
            files: review.files.len(),
        })
    })();
    match result {
        Ok(view) => ReviewStatus::Ready(view),
        Err(error) => ReviewStatus::Error {
            message: bound_message(&format!("{error:#}")),
        },
    }
}

/// Freeze the same candidate as `harpe receipts` and derive the review status.
/// A git failure is reported as an error; no candidates is a quiet status.
pub fn observe(repo: &Path, dir: &Path) -> ReviewStatus {
    match candidate_paths(repo, &[]) {
        Ok(paths) => observe_paths(repo, dir, &paths),
        Err(error) => ReviewStatus::Error {
            message: bound_message(&format!("{error:#}")),
        },
    }
}

/// Compact `rev:<level>` marker for rows with a ready review. Quiet, off or
/// broken candidates stay invisible; the detail pane explains those states.
pub fn marker(status: &ReviewStatus) -> String {
    match status {
        ReviewStatus::Ready(view) => format!("rev:{}", view.level.label()),
        _ => String::new(),
    }
}

/// One-line description for the detail pane. The full hash is never shown:
/// eight characters are enough to identify a candidate in a narrow panel.
pub fn format_review(status: &ReviewStatus) -> String {
    match status {
        ReviewStatus::Off => "off".to_owned(),
        ReviewStatus::NoCandidates => "sin candidatos".to_owned(),
        ReviewStatus::Error { message } => {
            let mut text = String::new();
            let _ = write!(text, "error: {message}");
            text
        }
        ReviewStatus::Ready(view) => {
            let short: String = view.candidate.chars().take(HASH_CHARS).collect();
            let signals = if view.signals == 1 {
                "1 señal".to_owned()
            } else {
                format!("{} señales", view.signals)
            };
            let independent = if view.independent {
                " · independiente"
            } else {
                ""
            };
            format!(
                "{} · {} lentes · {}{} · {}",
                view.level.label(),
                view.lenses,
                signals,
                independent,
                short
            )
        }
    }
}

/// Cached observation for the interactive loop. The first read happens on the
/// first frame; later reads are bounded by `interval`.
pub struct ReviewWatcher {
    repo: PathBuf,
    dir: PathBuf,
    interval: Duration,
    last: Option<Instant>,
    status: ReviewStatus,
}

impl ReviewWatcher {
    pub fn new(repo: PathBuf, dir: PathBuf, interval: Duration) -> Self {
        Self {
            repo,
            dir,
            interval,
            last: None,
            status: ReviewStatus::NoCandidates,
        }
    }

    /// A disabled plan returns `Off` without touching the repository.
    pub fn current(&mut self, now: Instant, enabled: bool) -> ReviewStatus {
        if !enabled {
            return ReviewStatus::Off;
        }
        let due = match self.last {
            None => true,
            Some(previous) => now.duration_since(previous) >= self.interval,
        };
        if due {
            self.status = observe(&self.repo, &self.dir);
            self.last = Some(now);
        }
        self.status.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_messages_are_single_line_and_bounded() {
        let long = "x".repeat(MAX_ERROR_CHARS * 2);
        let message = bound_message(&format!("primero\nsegundo {long}"));
        assert!(message.chars().count() <= MAX_ERROR_CHARS);
        assert!(!message.contains('\n'));
        assert!(message.ends_with('…'));
    }

    #[test]
    fn a_disabled_watcher_does_not_touch_the_repo() {
        let mut watcher = ReviewWatcher::new(
            PathBuf::from("no-existe-harpe-review"),
            PathBuf::from("no-existe-harpe-review"),
            REVIEW_REFRESH,
        );
        assert_eq!(watcher.current(Instant::now(), false), ReviewStatus::Off);
        assert!(watcher.last.is_none());
    }

    fn info(worktree: Option<&str>, repo: Option<&str>) -> SessionInfo {
        SessionInfo {
            id: "panel".to_owned(),
            command: vec!["opencode".to_owned()],
            alive: true,
            cols: 80,
            rows: 24,
            state: "Working".to_owned(),
            needs_decision: false,
            lines: 0,
            bytes: 0,
            limit_lines: 10_000,
            pid: None,
            usage: Default::default(),
            delegated: worktree.is_some(),
            worktree: worktree.map(PathBuf::from),
            repo: repo.map(PathBuf::from),
            cwd: None,
            title: None,
            declared: None,
        }
    }

    #[test]
    fn panel_repo_prefers_worktree_then_repo_then_mux_cwd() {
        let cwd = Path::new("C:/mux");
        assert_eq!(
            panel_repo(Some(&info(Some("C:/worktree"), Some("C:/repo"))), cwd),
            Some(PathBuf::from("C:/worktree"))
        );
        assert_eq!(
            panel_repo(Some(&info(None, Some("C:/repo"))), cwd),
            Some(PathBuf::from("C:/repo"))
        );
        assert_eq!(
            panel_repo(Some(&info(None, None)), cwd),
            Some(cwd.to_path_buf())
        );
        assert_eq!(panel_repo(None, cwd), None);
    }

    #[test]
    fn the_panel_review_cache_respects_its_interval_and_skips_disabled() {
        let dir = std::env::temp_dir();
        let repo = PathBuf::from("harpe-review-cache-does-not-exist");
        let mut panel = PanelReview::default();
        let start = Instant::now();

        assert_eq!(panel.current(&repo, &dir, start, false), ReviewStatus::Off);
        assert!(panel.cache.is_empty());

        let first = panel.current(&repo, &dir, start, true);
        assert!(matches!(
            first,
            ReviewStatus::NoCandidates | ReviewStatus::Error { .. }
        ));
        assert_eq!(panel.cache.get(&repo).map(|(at, _)| *at), Some(start));

        let _ = panel.current(&repo, &dir, start + Duration::from_secs(1), true);
        assert_eq!(panel.cache.get(&repo).map(|(at, _)| *at), Some(start));

        let later = start + REVIEW_REFRESH + Duration::from_secs(1);
        let _ = panel.current(&repo, &dir, later, true);
        assert_eq!(panel.cache.get(&repo).map(|(at, _)| *at), Some(later));
    }
}

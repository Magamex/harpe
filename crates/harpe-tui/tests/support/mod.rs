//! Shared test support: a `gh` stub compiled with `rustc` and put first in
//! `PATH` for one `serve` child, so `/api/github` runs a real process without
//! touching the machine's GitHub session.
//!
//! The stub reads `HARPE_GH_FIXTURE` (JSON to print), appends one line per run
//! to `HARPE_GH_LOG`, exits with `HARPE_GH_EXIT` (default 0) and sleeps
//! `HARPE_GH_SLEEP_MS` before answering.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

const STUB: &str = r#"
use std::io::{Read, Write};

fn var(prefix: &str, name: &str) -> Option<String> {
    std::env::var(format!("{prefix}_{name}")).ok()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let line = args.join(" ");
    if let Ok(log) = std::env::var("HARPE_GH_LOG") {
        if !log.is_empty() {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)
                .expect("log");
            // One write for the whole line: two parallel stub processes (view and
            // comments) share the log, and separate writes could interleave.
            let record = format!("{line}\n");
            file.write_all(record.as_bytes()).expect("write");
        }
    }
    // `gh pr view` and `gh issue view` each have their own fixture, exit, stderr
    // and sleep; the batch keeps the HARPE_GH_* ones.
    let command = args.get(1).map(String::as_str).unwrap_or("");
    let view = args.get(2).map(String::as_str) == Some("view");
    let comments_role = command == "api"
        && args.get(2).map(String::as_str) == Some("graphql")
        && line.contains("comments(last:");
    let prefix = if comments_role {
        "HARPE_GH_COMMENTS"
    } else {
        match (command, view) {
            ("pr", true) => "HARPE_GH_PULL",
            ("issue", true) => "HARPE_GH_ISSUE",
            _ => "HARPE_GH",
        }
    };
    // Optional handshake for the parallel view/comments tests: each role
    // writes its marker and waits for the other one. A sequential run makes the
    // first process time out with a non-zero code instead of passing by luck.
    let role = if comments_role {
        Some("comments")
    } else if view && (command == "pr" || command == "issue") {
        Some("view")
    } else {
        None
    };
    if let Some(role) = role {
        if let Ok(base) = std::env::var("HARPE_GH_BARRIER") {
            if !base.is_empty() {
                let other = if role == "view" { "comments" } else { "view" };
                let own_path = format!("{base}.{role}");
                let other_path = format!("{base}.{other}");
                let _ = std::fs::write(&own_path, b"ready");
                let deadline = std::time::Instant::now() + std::time::Duration::from_millis(2500);
                let mut seen = false;
                while std::time::Instant::now() < deadline {
                    if std::path::Path::new(&other_path).exists() {
                        seen = true;
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                if !seen {
                    std::process::exit(97);
                }
            }
        }
    }
    let sleep = var(prefix, "SLEEP_MS")
        .and_then(|text| text.parse::<u64>().ok())
        .unwrap_or(0);
    if sleep > 0 {
        std::thread::sleep(std::time::Duration::from_millis(sleep));
    }
    // A marker written after the sleep: a run that was killed at its deadline
    // never leaves it, so a test can tell "reaped" from "leaked". The comments
    // query runs in parallel with the view, so it gets its own marker.
    if let Ok(log) = std::env::var("HARPE_GH_LOG") {
        if !log.is_empty() {
            let suffix = if prefix == "HARPE_GH_COMMENTS" {
                ".comments.after"
            } else {
                ".after"
            };
            let _ = std::fs::write(format!("{log}{suffix}"), b"late");
        }
    }
    let raw = var(prefix, "FIXTURE").unwrap_or_default();
    let body = std::fs::read_to_string(&raw).unwrap_or(raw);
    if std::env::var("HARPE_GH_STDIN").is_ok() {
        let mut sink = String::new();
        let _ = std::io::stdin().read_to_string(&mut sink);
    }
    if let Some(text) = var(prefix, "STDERR") {
        eprint!("{}", text);
    }
    print!("{}", body);
    let code = var(prefix, "EXIT")
        .and_then(|text| text.parse::<i32>().ok())
        .unwrap_or(0);
    std::process::exit(code);
}
"#;

/// A `git` that forwards to the real one. It is compiled with `rustc` and put
/// first in `PATH` by `path_without_gh`, so hiding `gh` never hides `git`
/// (on Ubuntu both live in `/usr/bin` and a folder filter would drop it).
const GIT_SHIM: &str = r#"
fn main() {
    let status = std::process::Command::new(REAL)
        .args(std::env::args_os().skip(1))
        .status()
        .expect("git real");
    std::process::exit(status.code().unwrap_or(1));
}
"#;

fn base() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!("harpe-gh-stub-{}-{nanos}", std::process::id()))
}

/// Compiles the stub once per test binary and returns the folder to prepend to
/// `PATH` plus its log file.
pub fn stub() -> &'static (PathBuf, PathBuf) {
    static STUB_DIR: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    STUB_DIR.get_or_init(|| {
        let root = base();
        fs::create_dir_all(&root).expect("stub dir");
        let source = root.join("gh_stub.rs");
        fs::write(&source, STUB).expect("stub source");
        let exe = root.join(if cfg!(windows) { "gh.exe" } else { "gh" });
        let output = Command::new("rustc")
            .arg("--edition=2021")
            .arg("-O")
            .arg(&source)
            .arg("-o")
            .arg(&exe)
            .output()
            .expect("rustc");
        assert!(
            output.status.success(),
            "no se pudo compilar el stub de gh: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let log = root.join("gh.log");
        (root, log)
    })
}

/// `PATH` with the stub folder first, keeping the machine's entries.
pub fn path_with_stub() -> String {
    let (dir, _) = stub();
    let current = std::env::var("PATH").unwrap_or_default();
    let separator = if cfg!(windows) { ";" } else { ":" };
    format!("{}{separator}{current}", dir.display())
}

/// `PATH` with `git` and without any `gh`: the machine's entries minus every
/// folder that carries a `gh`. On Windows, when a kept entry still has the real
/// Git-for-Windows binary, that one is used (it is fast); on Unix the compiled
/// forwarding shim always goes first, because the `git` a filtered PATH may
/// keep (`/usr/bin/git` on macOS) is the slow Xcode stub. Works on Windows and
/// Unix: the shim is a native executable compiled for the host, and the only
/// platform detail is the `;` / `:` separator.
pub fn path_without_gh() -> String {
    let separator = if cfg!(windows) { ';' } else { ':' };
    let gh = if cfg!(windows) { "gh.exe" } else { "gh" };
    let git = if cfg!(windows) { "git.exe" } else { "git" };
    let current = std::env::var("PATH").unwrap_or_default();
    let kept: Vec<&str> = current
        .split(separator)
        .filter(|entry| !entry.is_empty() && !Path::new(entry).join(gh).exists())
        .collect();
    if cfg!(windows)
        && kept
            .iter()
            .any(|entry| Path::new(entry).join(git).is_file())
    {
        // Warm the binary the child will run, so the first `git config` does not
        // pay the scanner's cold start.
        let _ = Command::new(git)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        return kept.join(&separator.to_string());
    }
    let shim = git_shim().display().to_string();
    // The shim is already warmed (its own build runs `--version` through it,
    // which also warms the absolute git it forwards to). First in PATH: the
    // child resolves the shim, never the Xcode stub.
    let mut parts = vec![shim.as_str()];
    parts.extend(kept);
    parts.join(&separator.to_string())
}

/// The real `git`, resolved once from the machine's `PATH`.
fn real_git() -> PathBuf {
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return candidate;
        }
    }
    panic!("git no está en PATH");
}

/// Folder with the compiled `git` shim, built once per test binary.
fn git_shim() -> &'static PathBuf {
    static SHIM: OnceLock<PathBuf> = OnceLock::new();
    SHIM.get_or_init(|| {
        let root = base().join("git-shim");
        fs::create_dir_all(&root).expect("shim dir");
        let real = real_git();
        let source = root.join("git_shim.rs");
        fs::write(&source, format!("const REAL: &str = {real:?};\n{GIT_SHIM}"))
            .expect("shim source");
        let exe = root.join(if cfg!(windows) { "git.exe" } else { "git" });
        let output = Command::new("rustc")
            .arg("--edition=2021")
            .arg("-O")
            .arg(&source)
            .arg("-o")
            .arg(&exe)
            .output()
            .expect("rustc");
        assert!(
            output.status.success(),
            "no se pudo compilar el shim de git: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        // Warm the binary once: the first run under a scanner can take longer
        // than the 300 ms the detector gives to `git config`.
        let warm = Command::new(&exe)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        assert!(warm.map(|status| status.success()).unwrap_or(false));
        root
    })
}

/// Writes a fixture file and returns its path.
pub fn fixture(name: &str, body: &str) -> PathBuf {
    let (dir, _) = stub();
    let path = dir.join(name);
    fs::write(&path, body).expect("fixture");
    path
}

/// A log file for one test: cleared when created, so tests never mix.
pub fn log_for(label: &str) -> PathBuf {
    let (dir, _) = stub();
    let path = dir.join(format!("{label}.log"));
    let _ = fs::write(&path, "");
    let _ = fs::remove_file(format!("{}.after", path.display()));
    let _ = fs::remove_file(format!("{}.comments.after", path.display()));
    path
}

/// How many batch `gh api graphql` runs the stub logged: the comments query
/// also goes through `gh api graphql`, so it is excluded here.
pub fn calls(path: &Path) -> usize {
    invocations_at(path)
        .iter()
        .filter(|line| line.starts_with("gh api") && !line.contains("comments(last:"))
        .count()
}

/// How many comments GraphQL runs the stub logged.
pub fn comment_calls(path: &Path) -> usize {
    invocations_at(path)
        .iter()
        .filter(|line| line.starts_with("gh api graphql") && line.contains("comments(last:"))
        .count()
}

/// Lines the stub logged to one test log.
pub fn invocations_at(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

pub fn clear_log() {
    let (_, log) = stub();
    let _ = fs::write(log, "");
}

/// How many `gh pr view` runs the stub logged.
pub fn pull_calls(path: &Path) -> usize {
    invocations_at(path)
        .iter()
        .filter(|line| line.starts_with("gh pr view"))
        .count()
}

/// How many `gh issue view` runs the stub logged.
pub fn issue_calls(path: &Path) -> usize {
    invocations_at(path)
        .iter()
        .filter(|line| line.starts_with("gh issue view"))
        .count()
}

/// A GitHub GraphQL answer for the given aliases: one PR, its checks, one
/// issue, and a full list of five-or-fewer per alias (the batch shape the page
/// reads).
pub fn batch(entries: &[(&str, u64, &str, bool, &str, &str)]) -> String {
    let mut data = serde_json::Map::new();
    for (alias, number, title, draft, review, conclusion) in entries {
        data.insert(
            (*alias).to_owned(),
            serde_json::json!({
                "list": {
                    "totalCount": 1,
                    "nodes": [{
                        "number": number,
                        "title": title,
                        "url": format!("https://github.com/o/r/pull/{number}"),
                        "isDraft": draft
                    }]
                },
                "detail": {
                    "nodes": [{
                        "number": number,
                        "title": title,
                        "url": format!("https://github.com/o/r/pull/{number}"),
                        "isDraft": draft,
                        "reviewDecision": review,
                        "commits": {"nodes": [{"commit": {"statusCheckRollup": {
                            "state": if *conclusion == "SUCCESS" { "SUCCESS" } else { "FAILURE" },
                            "contexts": {"pageInfo": {"hasNextPage": false}, "nodes": [
                                {"__typename": "CheckRun", "status": "COMPLETED", "conclusion": conclusion}
                            ]}
                        }}}]}
                    }]
                },
                "issues": {
                    "totalCount": 1,
                    "nodes": [{
                        "number": number + 100,
                        "title": format!("issue de {title}"),
                        "url": format!("https://github.com/o/r/issues/{}", number + 100)
                    }]
                }
            }),
        );
    }
    serde_json::json!({"data": data}).to_string()
}

/// A batch for one alias with explicit PR and issue lists, so a test can show
/// more than one row and a truncated total.
pub fn lists(
    alias: &str,
    pulls: &[(u64, &str, bool)],
    pulls_total: u64,
    issues: &[(u64, &str)],
    issues_total: u64,
) -> String {
    let pulls: Vec<serde_json::Value> = pulls
        .iter()
        .map(|(number, title, draft)| {
            serde_json::json!({
                "number": number,
                "title": title,
                "url": format!("https://github.com/o/r/pull/{number}"),
                "isDraft": draft,
                "reviewDecision": null,
                "commits": {"nodes": [{"commit": {"statusCheckRollup": null}}]}
            })
        })
        .collect();
    let issues: Vec<serde_json::Value> = issues
        .iter()
        .map(|(number, title)| {
            serde_json::json!({
                "number": number,
                "title": title,
                "url": format!("https://github.com/o/r/issues/{number}")
            })
        })
        .collect();
    let detail: Vec<serde_json::Value> = pulls
        .first()
        .map(|first| vec![first.clone()])
        .unwrap_or_default();
    let mut data = serde_json::Map::new();
    data.insert(
        alias.to_owned(),
        serde_json::json!({
            "list": {"totalCount": pulls_total, "nodes": pulls},
            "detail": {"nodes": detail},
            "issues": {"totalCount": issues_total, "nodes": issues}
        }),
    );
    serde_json::json!({"data": data}).to_string()
}

/// A `gh pr view --json …` answer: one pull and its flat check rollup.
#[allow(clippy::too_many_arguments)]
pub fn pull(
    number: u64,
    title: &str,
    state: &str,
    draft: bool,
    mergeable: &str,
    review: &str,
    head: &str,
    checks: &[(&str, &str)],
) -> String {
    let rollup: Vec<serde_json::Value> = checks
        .iter()
        .map(|(name, conclusion)| serde_json::json!({"name": name, "conclusion": conclusion}))
        .collect();
    serde_json::json!({
        "number": number,
        "title": title,
        "state": state,
        "isDraft": draft,
        "mergeable": mergeable,
        "reviewDecision": review,
        "headRefName": head,
        "url": format!("https://github.com/o/r/pull/{number}"),
        "statusCheckRollup": rollup
    })
    .to_string()
}

/// A `gh pr view --json …` answer whose `statusCheckRollup` is built from raw
/// check nodes (CheckRun/StatusContext JSON), so tests can give each one a
/// `detailsUrl`/`targetUrl`.
#[allow(clippy::too_many_arguments)]
pub fn pull_with_checks(
    number: u64,
    title: &str,
    state: &str,
    draft: bool,
    mergeable: &str,
    review: &str,
    head: &str,
    checks: &[serde_json::Value],
) -> String {
    serde_json::json!({
        "number": number,
        "title": title,
        "state": state,
        "isDraft": draft,
        "mergeable": mergeable,
        "reviewDecision": review,
        "headRefName": head,
        "url": format!("https://github.com/o/r/pull/{number}"),
        "statusCheckRollup": checks
    })
    .to_string()
}

/// A `gh issue view --json …` answer: one issue with author, labels and body.
#[allow(clippy::too_many_arguments)]
pub fn issue(
    number: u64,
    title: &str,
    state: &str,
    state_reason: &str,
    url: &str,
    author: &str,
    labels: &[&str],
    body: &str,
) -> String {
    let labels: Vec<serde_json::Value> = labels
        .iter()
        .map(|name| serde_json::json!({"name": name}))
        .collect();
    serde_json::json!({
        "number": number,
        "title": title,
        "state": state,
        "stateReason": state_reason,
        "url": url,
        "author": {"login": author},
        "labels": labels,
        "body": body
    })
    .to_string()
}

/// A `gh issue view --json …` answer whose raw URL is whatever `url` says: a
/// PR URL is how the disguised-PR case is built.
pub fn issue_with_url(number: u64, url: &str, state: &str) -> String {
    serde_json::json!({
        "number": number,
        "title": "disfrazado",
        "state": state,
        "stateReason": "",
        "url": url,
        "author": {"login": "o"},
        "labels": [],
        "body": ""
    })
    .to_string()
}

/// A `comments(last: 5)` GraphQL answer for one issue (`"issue"`) or pull
/// request (`"pr"`/`"pullRequest"`): `totalCount` plus nodes in order. Each
/// item is `(author, body, minimized, url)`; `None` emits `null`.
pub fn comments(
    kind: &str,
    total: u64,
    items: &[(Option<&str>, &str, bool, Option<&str>)],
) -> String {
    let nodes: Vec<serde_json::Value> = items
        .iter()
        .map(|(author, body, minimized, url)| {
            serde_json::json!({
                "author": author.map(|login| serde_json::json!({"login": login})),
                "body": body,
                "url": url,
                "isMinimized": minimized
            })
        })
        .collect();
    let field = if kind == "pr" || kind == "pullRequest" {
        "pullRequest"
    } else {
        "issue"
    };
    serde_json::json!({
        "data": {
            "repository": {
                field: {
                    "comments": {
                        "totalCount": total,
                        "nodes": nodes
                    }
                }
            }
        }
    })
    .to_string()
}

/// A batch answer with one PR per alias and no status check rollup.
pub fn pr_without_checks(entries: &[(&str, u64)]) -> String {
    let mut data = serde_json::Map::new();
    for (alias, number) in entries {
        data.insert(
            (*alias).to_owned(),
            serde_json::json!({
                "detail": {"nodes": [{
                    "number": number, "title": "t", "isDraft": false,
                    "reviewDecision": null,
                    "commits": {"nodes": [{"commit": {"statusCheckRollup": null}}]}
                }]}
            }),
        );
    }
    serde_json::json!({"data": data}).to_string()
}

/// A batch answer with an empty PR list for each alias.
pub fn no_pr(aliases: &[&str]) -> String {
    let mut data = serde_json::Map::new();
    for alias in aliases {
        data.insert(
            (*alias).to_owned(),
            serde_json::json!({
                "list": {"totalCount": 0, "nodes": []},
                "detail": {"nodes": []}
            }),
        );
    }
    serde_json::json!({"data": data}).to_string()
}

/// A batch where some aliases fail with GraphQL errors.
pub fn partial(entries: &[(&str, u64)], errors: &[(&str, &str)]) -> String {
    let mut data = serde_json::Map::new();
    for (alias, number) in entries {
        data.insert(
            (*alias).to_owned(),
            serde_json::json!({
                "detail": {"nodes": [{
                    "number": number, "title": "t", "isDraft": false, "reviewDecision": null,
                    "commits": {"nodes": [{"commit": {"statusCheckRollup": null}}]}
                }]}
            }),
        );
    }
    let errors: Vec<serde_json::Value> = errors
        .iter()
        .map(|(alias, kind)| serde_json::json!({"type": kind, "path": [alias], "message": "no"}))
        .collect();
    serde_json::json!({"data": data, "errors": errors}).to_string()
}

/// Makes a project root that looks like a git repo with a GitHub remote.
pub fn repo_with_remote(root: &Path, remote: &str) {
    fs::create_dir_all(root.join(".git")).expect("git dir");
    let output = Command::new("git")
        .args(["init", "-q"])
        .current_dir(root)
        .output();
    let _ = output;
    let output = Command::new("git")
        .args(["remote", "add", "origin", remote])
        .current_dir(root)
        .output()
        .expect("git remote");
    assert!(output.status.success(), "remote add");
}

//! `GET /api/github`: the open pull request and its checks, one batched call.
//!
//! Read-only and opt-in (`--allow-github`): one `gh api graphql` per request for
//! up to eight projects (aliases `p0..p7`), cached for 60 s, with a hard
//! budget. The response never carries a remote URL, a path, a token or stderr;
//! every failure travels in the JSON with its own state, always HTTP 200.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::serve::projects::{self, Project};

pub const SCHEMA: &str = "harpe-github/v1";
pub const REFRESH: Duration = Duration::from_secs(60);
pub const MAX_PROJECTS: usize = 8;
pub const BUDGET_MS: u64 = 3_200;
pub const PROCESS_MS: u64 = 3_000;
pub const REMOTE_TIMEOUT_MS: u64 = 300;
/// The eligibility phase (`git config` per project) has its own slice, so
/// eight slow repositories can never eat the whole budget.
pub const ELIGIBILITY_MS: u64 = 500;
/// Kept back for the closing work of the report, never given to `gh`.
pub const RESERVE_MS: u64 = 50;
pub const OUTPUT_LIMIT: usize = 1024 * 1024;
pub const MAX_CONTEXTS: usize = 20;
pub const MAX_TITLE_CHARS: usize = 120;
/// The whole request, eligibility included: the remote of every project is
/// resolved under it and `gh` only gets what is left.
const BUDGET: Duration = Duration::from_millis(BUDGET_MS);
const ELIGIBILITY: Duration = Duration::from_millis(ELIGIBILITY_MS);
const RESERVE: Duration = Duration::from_millis(RESERVE_MS);
const PROCESS: Duration = Duration::from_millis(PROCESS_MS);
const REMOTE_TIMEOUT: Duration = Duration::from_millis(REMOTE_TIMEOUT_MS);
const POLL: Duration = Duration::from_millis(10);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Checks {
    /// `ok`, `fail`, `pending`, `skip` or `none`.
    pub state: &'static str,
    pub ok: usize,
    pub fail: usize,
    pub pending: usize,
    pub skip: usize,
    pub total: usize,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Pull {
    pub number: u64,
    pub title: Option<String>,
    pub draft: bool,
    /// `sin revisión`, `aprobado`, `cambios pedidos` or `revisión requerida`.
    pub review: &'static str,
    pub checks: Checks,
}

/// One open pull request of the list, with the URL as GitHub returned it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PullRef {
    pub number: u64,
    pub title: Option<String>,
    pub url: Option<String>,
    pub draft: bool,
}

/// One open issue of the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct IssueRef {
    pub number: u64,
    pub title: Option<String>,
    pub url: Option<String>,
}

/// The short lists of one project plus their totals and nested error.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lists {
    pub pulls: Vec<PullRef>,
    pub pulls_total: u64,
    pub pulls_truncated: bool,
    pub issues: Vec<IssueRef>,
    pub issues_total: u64,
    pub issues_truncated: bool,
    /// A GraphQL error under `<alias>.issues` degrades only that list.
    pub issues_error: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    pub id: String,
    /// `ok`, `sin repo`, `sin remoto`, `sin gh`, `sin sesión`, `sin permiso`,
    /// `rate`, `deadline` or `error`.
    pub state: &'static str,
    pub pull: Option<Pull>,
    pub pulls: Vec<PullRef>,
    pub pulls_total: u64,
    pub pulls_truncated: bool,
    pub issues: Vec<IssueRef>,
    pub issues_total: u64,
    pub issues_truncated: bool,
    pub issues_error: Option<&'static str>,
}

/// A row that carries no lists, for every state but `ok`.
fn row(id: &str, state: &'static str) -> Row {
    Row {
        id: id.to_owned(),
        state,
        pull: None,
        pulls: Vec::new(),
        pulls_total: 0,
        pulls_truncated: false,
        issues: Vec::new(),
        issues_total: 0,
        issues_truncated: false,
        issues_error: None,
    }
}

fn ok_row(id: &str, pull: Option<Pull>, lists: Lists) -> Row {
    Row {
        id: id.to_owned(),
        state: "ok",
        pull,
        pulls: lists.pulls,
        pulls_total: lists.pulls_total,
        pulls_truncated: lists.pulls_truncated,
        issues: lists.issues,
        issues_total: lists.issues_total,
        issues_truncated: lists.issues_truncated,
        issues_error: lists.issues_error,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Report {
    pub schema: &'static str,
    pub generated_at: u64,
    pub gated: bool,
    pub truncated: bool,
    pub partial: bool,
    pub projects: Vec<Row>,
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

/// An empty report, gated or not.
pub fn empty(gated: bool) -> Report {
    Report {
        schema: SCHEMA,
        generated_at: now_secs(),
        gated,
        truncated: false,
        partial: false,
        projects: Vec::new(),
    }
}

fn valid_part(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 100
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
        && text != "."
        && text != ".."
}

/// `owner/repo` from a GitHub remote, or `None` for anything else.
pub fn owner_repo(remote: &str) -> Option<(String, String)> {
    let text = remote.trim();
    if text.is_empty() || text.chars().any(|ch| ch.is_control()) {
        return None;
    }
    // `git@github.com:owner/repo.git`
    let after_host = if let Some(rest) = text.strip_prefix("git@github.com:") {
        rest
    } else {
        // `https://github.com/owner/repo(.git)(/)`, `ssh://git@github.com/owner/repo`
        let (scheme, without_scheme) = text.split_once("://")?;
        if !matches!(scheme, "https" | "http" | "ssh") {
            return None;
        }
        let (authority, path) = without_scheme.split_once('/')?;
        let host = match authority.split_once('@') {
            None => authority,
            // Only the `git` user of ssh is a remote; `user@host` on https is
            // userinfo, not a host, and is not accepted.
            Some((user, host)) if scheme == "ssh" && user == "git" => host,
            Some(_) => return None,
        };
        if host != "github.com" && host != "www.github.com" {
            return None;
        }
        path
    };
    let path = after_host.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some() || !valid_part(owner) || !valid_part(repo) {
        return None;
    }
    Some((owner.to_owned(), repo.to_owned()))
}

/// The batched GraphQL query: one alias per eligible project, nothing else.
pub fn query_for(entries: &[(String, String)]) -> String {
    let mut fields = String::new();
    for (index, (owner, repo)) in entries.iter().enumerate().take(MAX_PROJECTS) {
        // The owner and repo were validated by `owner_repo`; they are never
        // interpolated raw.
        //
        // `pN` carries the detail (one PR with its checks and the issue list);
        // `lN` carries the short list, whose five PRs never ask for commits or
        // contexts. Both aliases ride in the same `gh api graphql` call.
        fields.push_str(&format!(
            "  p{index}: repository(owner: \"{owner}\", name: \"{repo}\") {{\n\
             \x20   pullRequests(states: OPEN, first: 1, orderBy: {{field: UPDATED_AT, direction: DESC}}) {{\n\
             \x20     nodes {{\n\
             \x20       number title url isDraft reviewDecision\n\
             \x20       commits(last: 1) {{ nodes {{ commit {{ statusCheckRollup {{\n\
             \x20         state\n\
             \x20         contexts(first: 10) {{ pageInfo {{ hasNextPage }} nodes {{\n\
             \x20           __typename\n\
             \x20           ... on CheckRun {{ status conclusion }}\n\
             \x20           ... on StatusContext {{ state }}\n\
             \x20         }} }}\n\
             \x20       }} }} }} }}\n\
             \x20     }}\n\
             \x20   }}\n\
             \x20   issues(states: OPEN, first: 5, orderBy: {{field: UPDATED_AT, direction: DESC}}) {{\n\
             \x20     totalCount\n\
             \x20     nodes {{ number title url }}\n\
             \x20   }}\n\
             \x20 }}\n\
             \x20 l{index}: repository(owner: \"{owner}\", name: \"{repo}\") {{\n\
             \x20   pullRequests(states: OPEN, first: 5, orderBy: {{field: UPDATED_AT, direction: DESC}}) {{\n\
             \x20     totalCount\n\
             \x20     nodes {{ number title url isDraft }}\n\
             \x20   }}\n\
             \x20 }}\n"
        ));
    }
    format!("query {{\n{fields}}}")
}

fn title_of(value: &serde_json::Value) -> Option<String> {
    let raw = value.as_str()?;
    let clean: String = raw
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let text = clean.trim();
    if text.is_empty() {
        return None;
    }
    let mut short: String = text.chars().take(MAX_TITLE_CHARS).collect();
    if text.chars().count() > MAX_TITLE_CHARS {
        short.pop();
        short.push('…');
    }
    Some(short)
}

/// `reviewDecision` normalized; `null` and anything unknown is `sin revisión`.
pub fn review(decision: Option<&str>) -> &'static str {
    match decision.unwrap_or("") {
        "APPROVED" => "aprobado",
        "CHANGES_REQUESTED" => "cambios pedidos",
        "REVIEW_REQUIRED" => "revisión requerida",
        _ => "sin revisión",
    }
}

/// Only a GitHub web URL is kept, so neither the page nor the API ever shows a
/// foreign link. `null`, another host and control characters are `None`.
fn github_url(value: Option<&serde_json::Value>) -> Option<String> {
    let raw = value?.as_str()?;
    if raw.len() > 512 || raw.chars().any(char::is_control) {
        return None;
    }
    raw.starts_with("https://github.com/")
        .then(|| raw.to_owned())
}

fn total_of(list: &serde_json::Value, len: usize) -> u64 {
    list.get("totalCount")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(len as u64)
}

/// The short PR list from the `lN` alias. Missing pieces are empty, never an
/// error.
fn pulls_of(list: Option<&serde_json::Value>) -> (Vec<PullRef>, u64, bool) {
    let Some(list) = list else {
        return (Vec::new(), 0, false);
    };
    let pulls: Vec<PullRef> = list
        .get("nodes")
        .and_then(|nodes| nodes.as_array())
        .map(|nodes| {
            nodes
                .iter()
                .filter_map(|pull| {
                    let number = pull.get("number").and_then(serde_json::Value::as_u64)?;
                    Some(PullRef {
                        number,
                        title: pull.get("title").and_then(title_of),
                        url: github_url(pull.get("url")),
                        draft: pull
                            .get("isDraft")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let total = total_of(list, pulls.len());
    let truncated = total > pulls.len() as u64;
    (pulls, total, truncated)
}

/// The short issue list from the `pN` alias.
fn issues_of(node: Option<&serde_json::Value>) -> (Vec<IssueRef>, u64, bool) {
    let Some(list) = node.and_then(|node| node.get("issues")) else {
        return (Vec::new(), 0, false);
    };
    let issues: Vec<IssueRef> = list
        .get("nodes")
        .and_then(|nodes| nodes.as_array())
        .map(|nodes| {
            nodes
                .iter()
                .filter_map(|issue| {
                    let number = issue.get("number").and_then(serde_json::Value::as_u64)?;
                    Some(IssueRef {
                        number,
                        title: issue.get("title").and_then(title_of),
                        url: github_url(issue.get("url")),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let total = total_of(list, issues.len());
    let truncated = total > issues.len() as u64;
    (issues, total, truncated)
}

/// Counts the contexts of one rollup, capped at `MAX_CONTEXTS`.
pub fn checks(rollup: Option<&serde_json::Value>) -> Checks {
    let mut counts = [0usize; 4]; // ok, fail, pending, skip
    let mut total = 0usize;
    let mut truncated = false;
    if let Some(rollup) = rollup {
        if let Some(contexts) = rollup.get("contexts") {
            if contexts
                .get("pageInfo")
                .and_then(|info| info.get("hasNextPage"))
                .and_then(serde_json::Value::as_bool)
                == Some(true)
            {
                truncated = true;
            }
            if let Some(nodes) = contexts.get("nodes").and_then(|nodes| nodes.as_array()) {
                for node in nodes.iter().take(MAX_CONTEXTS) {
                    total += 1;
                    let bucket = match node.get("__typename").and_then(|kind| kind.as_str()) {
                        Some("CheckRun") => {
                            match node.get("conclusion").and_then(serde_json::Value::as_str) {
                                Some("SUCCESS") => 0,
                                Some("SKIPPED" | "NEUTRAL") => 3,
                                Some("FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED")
                                | Some("STARTUP_FAILURE") => 1,
                                _ => 2,
                            }
                        }
                        Some("StatusContext") => {
                            match node.get("state").and_then(serde_json::Value::as_str) {
                                Some("SUCCESS") => 0,
                                Some("FAILURE" | "ERROR") => 1,
                                _ => 2,
                            }
                        }
                        _ => 2,
                    };
                    counts[bucket] += 1;
                }
                if nodes.len() > MAX_CONTEXTS {
                    truncated = true;
                }
            }
        }
    }
    let state = if total == 0 {
        "none"
    } else if counts[1] > 0 {
        "fail"
    } else if counts[2] > 0 {
        "pending"
    } else if counts[0] > 0 {
        "ok"
    } else {
        "skip"
    };
    Checks {
        state,
        ok: counts[0],
        fail: counts[1],
        pending: counts[2],
        skip: counts[3],
        total,
        truncated,
    }
}

/// One project's pull request, from the node GraphQL returned for its alias.
pub fn pull_of(node: &serde_json::Value) -> Option<Pull> {
    let pull = node
        .get("pullRequests")
        .and_then(|list| list.get("nodes"))
        .and_then(|nodes| nodes.as_array())
        .and_then(|nodes| nodes.first())?;
    let number = pull.get("number").and_then(serde_json::Value::as_u64)?;
    let rollup = pull
        .get("commits")
        .and_then(|commits| commits.get("nodes"))
        .and_then(|nodes| nodes.as_array())
        .and_then(|nodes| nodes.first())
        .and_then(|node| node.get("commit"))
        .and_then(|commit| commit.get("statusCheckRollup"));
    Some(Pull {
        number,
        title: pull.get("title").and_then(title_of),
        draft: pull
            .get("isDraft")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        review: review(pull.get("reviewDecision").and_then(|value| value.as_str())),
        checks: checks(rollup),
    })
}

/// What the batch says about one alias: its row data or a failure state.
pub enum Slot {
    Row { pull: Option<Pull>, lists: Lists },
    Failed(&'static str),
}

/// Per-alias outcome of one `gh` run, from its exit code and stdout.
///
/// `aliases` pairs the detail alias with its short-list alias. A `data` payload
/// is used even when the exit code is 1 (a repository that does not exist comes
/// back as data plus a per-alias error).
pub fn parse_batch(text: &str, aliases: &[(String, String)]) -> Option<HashMap<String, Slot>> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let errors = value.get("errors").and_then(|list| list.as_array());
    // A top-level error has no `path`: GitHub answers `data: null` when it
    // refuses the whole query by rate or by permission. It speaks for every
    // alias; an unknown type stays generic and the body is unusable.
    if let Some(global) =
        errors.and_then(|list| list.iter().find(|error| error.get("path").is_none()))
    {
        let state = classify_error(
            global
                .get("type")
                .and_then(|kind| kind.as_str())
                .unwrap_or(""),
        );
        if state != "error" {
            return Some(
                aliases
                    .iter()
                    .map(|(alias, _)| (alias.clone(), Slot::Failed(state)))
                    .collect(),
            );
        }
    }
    let data = value.get("data")?.as_object()?;
    let path_first = |error: &&serde_json::Value| {
        error
            .get("path")
            .and_then(|path| path.as_array())
            .and_then(|path| path.first())
            .and_then(|first| first.as_str())
            .map(str::to_owned)
    };
    let mut slots = HashMap::new();
    for (alias, list_alias) in aliases {
        // The errors that belong to this project, by the first path segment.
        let mut row_error: Option<&'static str> = None;
        let mut issues_error: Option<&'static str> = None;
        for error in errors
            .into_iter()
            .flatten()
            .filter(|error| path_first(error).as_deref() == Some(alias.as_str()))
        {
            let kind = error
                .get("type")
                .and_then(|kind| kind.as_str())
                .unwrap_or("");
            let state = classify_error(kind);
            let under_issues = error
                .get("path")
                .and_then(|path| path.as_array())
                .and_then(|path| path.get(1))
                .and_then(|second| second.as_str())
                == Some("issues");
            if under_issues {
                // Only the issue list is degraded; `pull`/`pulls` stay.
                issues_error = Some(state);
            } else if row_error.is_none() {
                row_error = Some(state);
            }
        }
        // An error fetching the short list leaves it empty: the row cannot
        // promise its lists, so it is a failure too.
        if row_error.is_none() {
            if let Some(error) = errors
                .into_iter()
                .flatten()
                .find(|error| path_first(error).as_deref() == Some(list_alias.as_str()))
            {
                let kind = error
                    .get("type")
                    .and_then(|kind| kind.as_str())
                    .unwrap_or("");
                row_error = Some(classify_error(kind));
            }
        }
        if let Some(reason) = row_error {
            slots.insert(alias.clone(), Slot::Failed(reason));
            continue;
        }
        match data.get(alias) {
            Some(node) if !node.is_null() => {
                let pulls_node = data
                    .get(list_alias)
                    .and_then(|node| node.get("pullRequests"))
                    .filter(|list| !list.is_null());
                let (pulls, pulls_total, pulls_truncated) = pulls_of(pulls_node);
                let (issues, issues_total, issues_truncated) = issues_of(Some(node));
                let lists = Lists {
                    pulls,
                    pulls_total,
                    pulls_truncated,
                    issues,
                    issues_total,
                    issues_truncated,
                    issues_error,
                };
                slots.insert(
                    alias.clone(),
                    Slot::Row {
                        pull: pull_of(node),
                        lists,
                    },
                );
            }
            _ => {
                slots.insert(alias.clone(), Slot::Failed("error"));
            }
        }
    }
    Some(slots)
}

/// The failure state for one GraphQL error type.
pub fn classify_error(kind: &str) -> &'static str {
    match kind {
        "RATE_LIMITED" | "RATE_LIMIT" => "rate",
        "NOT_FOUND" | "FORBIDDEN" | "INSUFFICIENT_SCOPES" | "UNAUTHORIZED" => "sin permiso",
        _ => "error",
    }
}

/// The generic failure of a run: missing binary, unreadable output, a timeout
/// or an exit without usable `data`.
pub fn classify(code: Option<i32>, out_of_time: bool, readable: bool) -> &'static str {
    if out_of_time {
        return "deadline";
    }
    match code {
        None => "sin gh",
        Some(4) => "sin sesión",
        Some(0) | Some(1) if readable => "ok",
        _ => "error",
    }
}

/// One `git config` answer: a URL, nothing, or the budget ran out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Remote {
    Url(String),
    None,
    Timeout,
}

/// `git -C <root> config --get remote.origin.url`, bounded by `budget`.
pub fn remote_of(root: &Path, budget: Duration) -> Remote {
    let mut child = match Command::new("git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["-C"])
        .arg(root)
        .args(["config", "--get", "remote.origin.url"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return Remote::None,
    };
    let deadline = Instant::now() + budget;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return Remote::None;
                }
                let mut output = String::new();
                let Some(mut pipe) = child.stdout.take() else {
                    return Remote::None;
                };
                pipe.read_to_string(&mut output).ok();
                let text = output.trim();
                return if text.is_empty() {
                    Remote::None
                } else {
                    Remote::Url(text.to_owned())
                };
            }
            Ok(None) => {}
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Remote::None;
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Remote::Timeout;
        }
        std::thread::sleep(POLL);
    }
}

/// One `gh api graphql` run. `code` is `None` when the binary is missing.
pub struct GhRun {
    pub code: Option<i32>,
    pub stdout: String,
    pub deadline: bool,
}

/// Runs `gh api graphql -f query=...` with no prompt, no pager and a hard
/// timeout that kills and reaps the child.
pub fn run_gh(query: &str, budget: Duration) -> GhRun {
    let mut child = match Command::new("gh")
        .args(["api", "graphql", "-f"])
        .arg(format!("query={query}"))
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_PAGER", "")
        .env("NO_COLOR", "1")
        // One host only: an Enterprise environment must not divert the query,
        // and GH_REPO would override the owner/name of the aliases.
        .env("GH_HOST", "github.com")
        .env_remove("GH_REPO")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => {
            return GhRun {
                code: None,
                stdout: String::new(),
                deadline: false,
            }
        }
    };
    let stdout = child.stdout.take().map(capped);
    let deadline = Instant::now() + budget;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let text = stdout
                    .and_then(|handle| handle.join().ok())
                    .unwrap_or_default();
                return GhRun {
                    code: status.code(),
                    stdout: text,
                    deadline: false,
                };
            }
            Ok(None) => {}
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return GhRun {
                    code: None,
                    stdout: String::new(),
                    deadline: false,
                };
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return GhRun {
                code: None,
                stdout: String::new(),
                deadline: true,
            };
        }
        std::thread::sleep(POLL);
    }
}

fn capped<R: Read + Send + 'static>(mut reader: R) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut chunk = [0u8; 16 * 1024];
        while let Ok(read) = reader.read(&mut chunk) {
            if read == 0 {
                break;
            }
            if kept.len() < OUTPUT_LIMIT {
                let room = OUTPUT_LIMIT - kept.len();
                kept.extend_from_slice(&chunk[..read.min(room)]);
            }
        }
        // A body over the cap is unreadable on purpose: never trust a partial
        // JSON. The reader keeps draining so the child never blocks.
        String::from_utf8(kept).unwrap_or_default()
    })
}

/// One eligible project: its id, owner and repo.
pub struct Target {
    pub id: String,
    pub owner: String,
    pub repo: String,
}

/// Resolves the eligibility of every project: `sin repo`, `sin remoto` or a
/// target for the batch. Nothing here touches the network, and the shared
/// `deadline` bounds the `git` runs: a project that cannot be resolved in time
/// is `deadline`, never a longer request.
pub fn targets(
    projects: &[Project],
    resolver: &dyn Fn(&Path, Duration) -> Remote,
    deadline: Instant,
    clock: &dyn Fn() -> Instant,
) -> (Vec<Row>, Vec<Target>, bool) {
    let mut rows = Vec::new();
    let mut targets = Vec::new();
    let mut stalled = false;
    for project in projects.iter().take(MAX_PROJECTS) {
        if projects::git_root(project).is_none() {
            rows.push(row(&project.id, "sin repo"));
            continue;
        }
        let left = deadline.saturating_duration_since(clock());
        if left.is_zero() {
            stalled = true;
            rows.push(row(&project.id, "deadline"));
            continue;
        }
        match resolver(&project.root, left.min(REMOTE_TIMEOUT)) {
            Remote::Url(remote) => match owner_repo(&remote) {
                Some((owner, repo)) => targets.push(Target {
                    id: project.id.clone(),
                    owner,
                    repo,
                }),
                None => rows.push(row(&project.id, "sin remoto")),
            },
            Remote::None => rows.push(row(&project.id, "sin remoto")),
            Remote::Timeout => {
                stalled = true;
                rows.push(row(&project.id, "deadline"));
            }
        }
    }
    (rows, targets, stalled)
}

/// The whole report against one shared budget. `runner` gets the query and the
/// time left; the cache and the HTTP layer live outside.
pub fn report(
    projects: &[Project],
    gated: bool,
    resolver: &dyn Fn(&Path, Duration) -> Remote,
    runner: &dyn Fn(&str, Duration) -> GhRun,
) -> Report {
    let started = Instant::now();
    report_at(
        projects,
        gated,
        resolver,
        runner,
        started + BUDGET,
        &Instant::now,
    )
}

/// `report` with an injected deadline and clock: how the tests see the budget.
pub fn report_at(
    projects: &[Project],
    gated: bool,
    resolver: &dyn Fn(&Path, Duration) -> Remote,
    runner: &dyn Fn(&str, Duration) -> GhRun,
    deadline: Instant,
    clock: &dyn Fn() -> Instant,
) -> Report {
    if gated {
        return empty(true);
    }
    let truncated = projects.len() > MAX_PROJECTS;
    // Eligibility gets its own slice, and never the reserve that closes the
    // report: eight slow `git config` runs stop before the whole budget.
    let eligibility = deadline
        .checked_sub(BUDGET.saturating_sub(ELIGIBILITY))
        .unwrap_or(deadline)
        .min(deadline.checked_sub(RESERVE).unwrap_or(deadline));
    let (mut rows, targets, stalled) = targets(projects, resolver, eligibility, clock);
    // `gh` gets what is left after eligibility, minus the reserve.
    let left = deadline
        .saturating_duration_since(clock())
        .saturating_sub(RESERVE);
    if targets.is_empty() || left.is_zero() {
        for target in &targets {
            rows.push(row(&target.id, "deadline"));
        }
        return Report {
            schema: SCHEMA,
            generated_at: now_secs(),
            gated: false,
            truncated,
            // A project the budget could not resolve is presumed eligible.
            partial: stalled || !targets.is_empty(),
            projects: rows,
        };
    }
    let entries: Vec<(String, String)> = targets
        .iter()
        .map(|target| (target.owner.clone(), target.repo.clone()))
        .collect();
    let aliases: Vec<(String, String)> = (0..targets.len())
        .map(|index| (format!("p{index}"), format!("l{index}")))
        .collect();
    let run = runner(&query_for(&entries), left.min(PROCESS));
    let out_of_time = run.deadline;
    let code = run.code;
    let state = classify(code, out_of_time, !run.stdout.is_empty());
    if state != "ok" {
        let fallback = if out_of_time {
            "deadline"
        } else if state == "sin gh" || state == "sin sesión" {
            state
        } else {
            "error"
        };
        for target in &targets {
            rows.push(row(&target.id, fallback));
        }
    } else {
        match parse_batch(&run.stdout, &aliases) {
            Some(slots) => {
                for (index, target) in targets.iter().enumerate() {
                    let alias = format!("p{index}");
                    match slots.get(&alias) {
                        Some(Slot::Row { pull, lists }) => {
                            rows.push(ok_row(&target.id, pull.clone(), lists.clone()))
                        }
                        Some(Slot::Failed(reason)) => rows.push(row(&target.id, reason)),
                        None => rows.push(row(&target.id, "error")),
                    }
                }
            }
            None => {
                // Exit 0/1 without a readable body is one generic failure.
                for target in &targets {
                    rows.push(row(&target.id, "error"));
                }
            }
        }
    }
    let partial = stalled
        || rows.iter().any(|row| row.issues_error.is_some())
        || rows
            .iter()
            .any(|row| targets.iter().any(|target| target.id == row.id) && row.state != "ok");
    Report {
        schema: SCHEMA,
        generated_at: now_secs(),
        gated: false,
        truncated,
        partial,
        projects: rows,
    }
}

/// One report cached for `REFRESH`, replaced by `?refresh=1`.
#[derive(Default)]
pub struct Cache {
    entry: Option<(Instant, Report)>,
    #[cfg(test)]
    pub runs: usize,
}

impl Cache {
    pub fn current(
        &mut self,
        refresh: bool,
        now: Instant,
        build: impl FnOnce() -> Report,
    ) -> Report {
        if !refresh {
            if let Some((at, report)) = &self.entry {
                if now.saturating_duration_since(*at) < REFRESH {
                    return report.clone();
                }
            }
        }
        #[cfg(test)]
        {
            self.runs += 1;
        }
        let report = build();
        self.entry = Some((now, report.clone()));
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn project(id: &str, root: &str) -> Project {
        Project {
            id: id.to_owned(),
            name: id.to_owned(),
            root: PathBuf::from(root),
            sources: vec!["project".to_owned()],
        }
    }

    #[test]
    fn remote_forms_and_rejects_injection() {
        for (remote, expected) in [
            ("git@github.com:o/r.git", Some(("o", "r"))),
            ("https://github.com/o/r.git", Some(("o", "r"))),
            ("ssh://git@github.com/o/r", Some(("o", "r"))),
            ("https://github.com/o/r/", Some(("o", "r"))),
            ("http://github.com/o/r", Some(("o", "r"))),
            ("https://www.github.com/o/r", Some(("o", "r"))),
            ("https://gitlab.com/o/r.git", None),
            ("https://user@bitbucket.org/o/r", None),
            // Userinfo on https is not a host: only the ssh `git` user passes.
            ("https://user@github.com/o/r", None),
            ("ssh://user@github.com/o/r", None),
            ("https://github.com/o/\"r\"", None),
            ("https://github.com/o/r/extra", None),
            ("git@github.com:o/r s.git", None),
            ("", None),
        ] {
            let got = owner_repo(remote);
            assert_eq!(
                got,
                expected.map(|(owner, repo)| (owner.to_owned(), repo.to_owned())),
                "{remote:?}"
            );
        }
        // A quote never reaches the query: `owner_repo` rejects it first.
        assert!(query_for(&[]).contains("query"));
    }

    #[test]
    fn query_has_only_eligible_aliases() {
        let entries = vec![
            ("uno".to_owned(), "repo1".to_owned()),
            ("dos".to_owned(), "repo2".to_owned()),
        ];
        let query = query_for(&entries);
        assert!(
            query.contains("p0: repository(owner: \"uno\", name: \"repo1\")"),
            "{query}"
        );
        assert!(
            query.contains("p1: repository(owner: \"dos\", name: \"repo2\")"),
            "{query}"
        );
        assert!(!query.contains("p2:"), "{query}");
        assert!(!query.contains("gitlab"), "{query}");
    }

    #[test]
    fn parse_partial_batch() {
        let text = r#"{
            "data": {"p0": {"pullRequests": {"nodes": [
                {"number": 12, "title": "algo", "isDraft": false, "reviewDecision": "APPROVED",
                 "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "SUCCESS",
                   "contexts": {"pageInfo": {"hasNextPage": false}, "nodes": [
                     {"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SUCCESS"}]}}}}]}}]}}},
            "errors": [
                {"type": "NOT_FOUND", "path": ["p1"], "message": "no"},
                {"type": "RATE_LIMITED", "path": ["p2"], "message": "tarde"}
            ]
        }"#;
        let aliases: Vec<(String, String)> = (0..3)
            .map(|index| (format!("p{index}"), format!("l{index}")))
            .collect();
        let slots = parse_batch(text, &aliases).expect("batch");
        match slots.get("p0") {
            Some(Slot::Row {
                pull: Some(pull), ..
            }) => {
                assert_eq!(pull.number, 12);
                assert_eq!(pull.review, "aprobado");
                assert_eq!(pull.checks.ok, 1);
            }
            _ => panic!("p0 debía traer el PR"),
        }
        assert!(matches!(slots.get("p1"), Some(Slot::Failed("sin permiso"))));
        assert!(matches!(slots.get("p2"), Some(Slot::Failed("rate"))));
    }

    #[test]
    fn query_splits_the_list_from_the_first_pr_detail() {
        let query = query_for(&[("o".to_owned(), "r".to_owned())]);
        let (detail, list) = query.split_once("l0: repository").expect("list alias");
        // Detail: one PR with its checks, plus the issue list.
        assert!(detail.contains("p0: repository"), "{query}");
        assert!(
            detail.contains(
                "pullRequests(states: OPEN, first: 1, orderBy: {field: UPDATED_AT, direction: DESC})"
            ),
            "{query}"
        );
        assert!(detail.contains("commits(last: 1)"), "{query}");
        assert!(detail.contains("statusCheckRollup"), "{query}");
        assert!(detail.contains("contexts(first: 10)"), "{query}");
        assert!(
            detail.contains(
                "issues(states: OPEN, first: 5, orderBy: {field: UPDATED_AT, direction: DESC})"
            ),
            "{query}"
        );
        // List: five PRs and no commits, rollup or contexts at all.
        assert!(
            list.contains(
                "pullRequests(states: OPEN, first: 5, orderBy: {field: UPDATED_AT, direction: DESC})"
            ),
            "{query}"
        );
        assert!(list.contains("totalCount"), "{query}");
        assert!(
            list.contains("nodes { number title url isDraft }"),
            "{query}"
        );
        assert!(!list.contains("commits"), "{query}");
        assert!(!list.contains("statusCheckRollup"), "{query}");
        assert!(!list.contains("contexts"), "{query}");
        // One detail alias and one list alias per project, in one call.
        assert_eq!(query.matches("p0: repository").count(), 1, "{query}");
        assert_eq!(query.matches("l0: repository").count(), 1, "{query}");
        assert_eq!(query.matches("totalCount").count(), 2, "{query}");
    }

    #[test]
    fn parse_keeps_the_lists_totals_and_a_nested_error() {
        let text = r#"{
            "data": {
                "p0": {
                    "pullRequests": {"nodes": [
                        {"number": 9, "title": "nueve", "url": "https://github.com/o/r/pull/9", "isDraft": true, "reviewDecision": null}
                    ]},
                    "issues": {"totalCount": 3, "nodes": [
                        {"number": 40, "title": "issue cuarenta", "url": "https://github.com/o/r/issues/40"}
                    ]}
                },
                "l0": {"pullRequests": {"totalCount": 12, "nodes": [
                    {"number": 9, "title": "nueve", "url": "https://github.com/o/r/pull/9", "isDraft": true},
                    {"number": 8, "title": "ocho", "url": "https://evil.example/pr/8", "isDraft": false}
                ]}},
                "p1": {
                    "pullRequests": {"nodes": [{"number": 3, "title": "tres"}]},
                    "issues": null
                },
                "l1": {"pullRequests": {"totalCount": 1, "nodes": [{"number": 3, "title": "tres"}]}}
            },
            "errors": [
                {"type": "RATE_LIMITED", "path": ["p1", "issues", "nodes"], "message": "tarde"}
            ]
        }"#;
        let aliases: Vec<(String, String)> = (0..2)
            .map(|index| (format!("p{index}"), format!("l{index}")))
            .collect();
        let slots = parse_batch(text, &aliases).expect("batch");
        match slots.get("p0") {
            Some(Slot::Row { pull, lists }) => {
                assert_eq!(pull.as_ref().map(|pull| pull.number), Some(9));
                assert_eq!(lists.pulls.len(), 2);
                assert_eq!(lists.pulls_total, 12);
                assert!(lists.pulls_truncated);
                assert_eq!(
                    lists.pulls[0].url.as_deref(),
                    Some("https://github.com/o/r/pull/9")
                );
                assert!(lists.pulls[0].draft);
                // A foreign URL is dropped, never shown.
                assert_eq!(lists.pulls[1].url, None);
                assert_eq!(lists.issues.len(), 1);
                assert_eq!(lists.issues_total, 3);
                assert!(lists.issues_truncated);
                assert_eq!(
                    lists.issues[0].url.as_deref(),
                    Some("https://github.com/o/r/issues/40")
                );
                assert_eq!(lists.issues_error, None);
            }
            _ => panic!("p0 debía traer sus listas"),
        }
        match slots.get("p1") {
            Some(Slot::Row { pull, lists }) => {
                assert_eq!(pull.as_ref().map(|pull| pull.number), Some(3));
                assert!(lists.issues.is_empty());
                assert_eq!(lists.issues_error, Some("rate"));
            }
            _ => panic!("p1 conserva pull aunque falle issues"),
        }

        // An error under `pullRequests` still fails the row.
        let text = r#"{
            "data": {"p0": {"pullRequests": null, "issues": {"totalCount": 0, "nodes": []}}},
            "errors": [{"type": "FORBIDDEN", "path": ["p0", "pullRequests"], "message": "no"}]
        }"#;
        let slots = parse_batch(text, &aliases[..1]).expect("batch");
        assert!(matches!(slots.get("p0"), Some(Slot::Failed("sin permiso"))));
        assert_eq!(
            github_url(Some(&serde_json::json!("http://github.com/o/r/pull/1"))),
            None
        );
    }

    #[test]
    fn classify_generic_failure() {
        assert_eq!(classify(None, false, false), "sin gh");
        assert_eq!(classify(Some(4), false, true), "sin sesión");
        assert_eq!(classify(Some(2), false, false), "error");
        assert_eq!(classify(Some(0), false, true), "ok");
        assert_eq!(classify(Some(1), false, true), "ok");
        assert_eq!(classify(Some(0), true, true), "deadline");
    }

    #[test]
    fn pr_selection_and_review_labels() {
        let node = serde_json::json!({"pullRequests": {"nodes": [
            {"number": 7, "title": "hola", "isDraft": true, "reviewDecision": null}
        ]}});
        let pull = pull_of(&node).expect("pull");
        assert_eq!((pull.number, pull.draft), (7, true));
        assert_eq!(pull.review, "sin revisión");
        assert_eq!(pull.checks.state, "none");
        assert!(pull_of(&serde_json::json!({"pullRequests": {"nodes": []}})).is_none());
        assert_eq!(review(Some("CHANGES_REQUESTED")), "cambios pedidos");
        assert_eq!(review(Some("REVIEW_REQUIRED")), "revisión requerida");
        assert_eq!(review(Some("RARO")), "sin revisión");
    }

    #[test]
    fn checks_are_counted_and_capped() {
        let contexts: Vec<serde_json::Value> = (0..25)
            .map(|index| {
                if index < 10 {
                    serde_json::json!({"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SUCCESS"})
                } else if index < 15 {
                    serde_json::json!({"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "FAILURE"})
                } else if index < 18 {
                    serde_json::json!({"__typename": "StatusContext", "state": "PENDING"})
                } else {
                    serde_json::json!({"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SKIPPED"})
                }
            })
            .collect();
        let rollup = serde_json::json!({
            "state": "FAILURE",
            "contexts": {"pageInfo": {"hasNextPage": true}, "nodes": contexts}
        });
        let counted = checks(Some(&rollup));
        assert_eq!(
            (counted.ok, counted.fail, counted.pending, counted.skip),
            (10, 5, 3, 2)
        );
        assert_eq!(counted.total, 20);
        assert_eq!(counted.state, "fail");
        assert!(counted.truncated);
        assert_eq!(checks(None).state, "none");
    }

    #[test]
    fn titles_are_bounded() {
        let long = format!("{}\u{1}", "t".repeat(500));
        let title = title_of(&serde_json::Value::String(long)).expect("title");
        assert!(
            title.chars().count() <= MAX_TITLE_CHARS,
            "{}",
            title.chars().count()
        );
        assert!(!title.chars().any(|ch| ch.is_control()));
        assert!(title.ends_with('…'));
    }

    #[test]
    fn eligibility_skips_local_projects_without_consuming_aliases() {
        let projects = vec![
            project("a", "C:/no-existe-a"),
            project("b", "C:/no-existe-b"),
        ];
        let resolver =
            |_root: &Path, _budget: Duration| Remote::Url("https://github.com/o/r".to_owned());
        let (rows, targets, stalled) =
            targets(&projects, &resolver, Instant::now() + BUDGET, &Instant::now);
        // Neither root has a `.git`, so both are `sin repo` and no alias is used.
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.state == "sin repo"));
        assert!(targets.is_empty());
        assert!(!stalled);
    }

    #[test]
    fn report_times_out_with_every_eligible_row_on_deadline() {
        let root = std::env::temp_dir().join(format!("harpe-gh-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".git")).expect("git dir");
        let projects = vec![project("a", root.to_str().expect("path"))];
        let resolver =
            |_root: &Path, _budget: Duration| Remote::Url("https://github.com/o/r".to_owned());
        let runner = |_query: &str, _budget: Duration| GhRun {
            code: None,
            stdout: String::new(),
            deadline: true,
        };
        let report = report(&projects, false, &resolver, &runner);
        assert!(report.partial);
        assert_eq!(report.projects[0].state, "deadline");
        assert!(report.projects[0].pull.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn eligibility_respects_the_shared_deadline() {
        let root = std::env::temp_dir().join(format!("harpe-gh-budget-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".git")).expect("git dir");
        let projects = vec![
            project("a", root.to_str().expect("path")),
            project("b", root.to_str().expect("path")),
        ];
        let resolver =
            |_root: &Path, _budget: Duration| Remote::Url("https://github.com/o/r".to_owned());
        let started = Instant::now();
        // The clock is already past the budget: no remote is resolved and `gh`
        // never runs, so the rows are `deadline` and the answer is partial.
        let clock = move || started + BUDGET + Duration::from_millis(1);
        let runner = |_query: &str, _budget: Duration| panic!("no debe correr gh");
        let report = report_at(
            &projects,
            false,
            &resolver,
            &runner,
            started + BUDGET,
            &clock,
        );
        assert!(report.partial);
        assert!(report.projects.iter().all(|row| row.state == "deadline"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn runner_gets_only_the_remaining_budget() {
        let root = std::env::temp_dir().join(format!("harpe-gh-left-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".git")).expect("git dir");
        let projects = vec![project("a", root.to_str().expect("path"))];
        let resolver =
            |_root: &Path, _budget: Duration| Remote::Url("https://github.com/o/r".to_owned());
        let started = Instant::now();
        // Inside the eligibility slice first, then close to the end: `gh` only
        // sees what is left after the reserve.
        let almost = BUDGET.saturating_sub(Duration::from_millis(300));
        let calls = std::cell::Cell::new(0u32);
        let clock = move || {
            let n = calls.get();
            calls.set(n + 1);
            started
                + if n == 0 {
                    Duration::from_millis(100)
                } else {
                    almost
                }
        };
        let seen = std::cell::Cell::new(Duration::ZERO);
        let runner = |_query: &str, budget: Duration| {
            seen.set(budget);
            GhRun {
                code: Some(0),
                stdout: r#"{"data":{"p0":{"pullRequests":{"nodes":[{"number":1}]}}}}"#.to_owned(),
                deadline: false,
            }
        };
        let report = report_at(
            &projects,
            false,
            &resolver,
            &runner,
            started + BUDGET,
            &clock,
        );
        assert!(seen.get() <= Duration::from_millis(250), "{:?}", seen.get());
        assert!(!seen.get().is_zero(), "{:?}", seen.get());
        assert_eq!(report.projects[0].state, "ok");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn eight_slow_projects_stop_at_eligibility_and_keep_the_reserve() {
        let root = std::env::temp_dir().join(format!("harpe-gh-eight-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".git")).expect("git dir");
        let projects: Vec<Project> = (0..8)
            .map(|index| project(&format!("p{index}"), root.to_str().expect("path")))
            .collect();
        let resolver =
            |_root: &Path, _budget: Duration| Remote::Url("https://github.com/o/r".to_owned());
        let started = Instant::now();
        // Each clock read costs 120 ms of fake time: the sixth project is past
        // the 500 ms of eligibility and only five reach the batch.
        let calls = std::cell::Cell::new(0u64);
        let clock = move || {
            let n = calls.get();
            calls.set(n + 1);
            started + Duration::from_millis(n * 120)
        };
        let seen = std::cell::Cell::new(Duration::ZERO);
        let runner = |_query: &str, budget: Duration| {
            seen.set(budget);
            let mut data = serde_json::Map::new();
            for index in 0..5 {
                data.insert(
                    format!("p{index}"),
                    serde_json::json!({"pullRequests": {"nodes": []}}),
                );
            }
            GhRun {
                code: Some(0),
                stdout: serde_json::json!({ "data": data }).to_string(),
                deadline: false,
            }
        };
        let report = report_at(
            &projects,
            false,
            &resolver,
            &runner,
            started + BUDGET,
            &clock,
        );
        let deadline_rows = report
            .projects
            .iter()
            .filter(|row| row.state == "deadline")
            .count();
        assert_eq!(deadline_rows, 3, "{:?}", report.projects);
        assert!(report.partial, "{:?}", report.projects);
        assert!(
            !seen.get().is_zero() && seen.get() <= PROCESS,
            "{:?}",
            seen.get()
        );
        // Simulated: the 960 ms spent on eligibility plus what `gh` got stays
        // inside the budget minus the reserve.
        assert!(
            Duration::from_millis(960) + seen.get() <= BUDGET.saturating_sub(RESERVE),
            "{:?}",
            seen.get()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn top_level_errors_are_rate_and_permission() {
        let aliases: Vec<(String, String)> = (0..2)
            .map(|index| (format!("p{index}"), format!("l{index}")))
            .collect();
        for (kind, state) in [
            ("RATE_LIMITED", "rate"),
            ("RATE_LIMIT", "rate"),
            ("UNAUTHORIZED", "sin permiso"),
            ("INSUFFICIENT_SCOPES", "sin permiso"),
        ] {
            let text = format!(r#"{{"data":null,"errors":[{{"type":"{kind}","message":"no"}}]}}"#);
            let slots = parse_batch(&text, &aliases).expect("batch");
            assert!(
                matches!(slots.get("p0"), Some(Slot::Failed(got)) if *got == state),
                "{kind}: {text}"
            );
            assert!(
                matches!(slots.get("p1"), Some(Slot::Failed(got)) if *got == state),
                "{kind}: {text}"
            );
        }
        // An unknown top-level error with no data stays generic.
        assert!(parse_batch(r#"{"data":null,"errors":[{"type":"RARO"}]}"#, &aliases).is_none());
    }

    #[test]
    fn a_global_rate_error_leaves_every_row_partial() {
        let root = std::env::temp_dir().join(format!("harpe-gh-rate-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".git")).expect("git dir");
        let projects = vec![project("a", root.to_str().expect("path"))];
        let resolver =
            |_root: &Path, _budget: Duration| Remote::Url("https://github.com/o/r".to_owned());
        let runner = |_query: &str, _budget: Duration| GhRun {
            code: Some(1),
            stdout: r#"{"data":null,"errors":[{"type":"RATE_LIMITED"}]}"#.to_owned(),
            deadline: false,
        };
        let report = report(&projects, false, &resolver, &runner);
        assert!(report.partial);
        assert_eq!(report.projects[0].state, "rate");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_cache_keeps_the_report_for_a_minute() {
        let mut cache = Cache::default();
        let now = Instant::now();
        let first = cache.current(false, now, || empty(false));
        let second = cache.current(false, now + Duration::from_secs(59), || empty(false));
        assert_eq!(first, second);
        assert_eq!(cache.runs, 1);
        let _ = cache.current(true, now + Duration::from_secs(1), || empty(false));
        assert_eq!(cache.runs, 2);
        let _ = cache.current(false, now + REFRESH + Duration::from_secs(1), || {
            empty(false)
        });
        assert_eq!(cache.runs, 3);
    }
}

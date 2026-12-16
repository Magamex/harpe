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
pub const BUDGET_MS: u64 = 4_200;
pub const PROCESS_MS: u64 = 4_000;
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

/// One recent issue (open or closed) for the desktop notices: no title, only
/// its number, state and the three timestamps (sanitized, nullable).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueRecent {
    pub number: u64,
    pub state: &'static str,
    pub created_at: Option<String>,
    pub closed_at: Option<String>,
    pub updated_at: Option<String>,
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
    /// A GraphQL error under `<alias>.issues` or `<alias>.issuesRecent`
    /// degrades only the issue lists.
    pub issues_error: Option<&'static str>,
    pub issues_recent: Vec<IssueRecent>,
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
    pub issues_recent: Vec<IssueRecent>,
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
        issues_recent: Vec::new(),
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
        issues_recent: lists.issues_recent,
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
        // One `repository` per project, with two field aliases: `list` is the
        // short list (five PRs, no checks) and `detail` the first PR with its
        // checks. Both ride in the same `gh api graphql` call.
        fields.push_str(&format!(
            "  p{index}: repository(owner: \"{owner}\", name: \"{repo}\") {{\n\
             \x20   list: pullRequests(states: OPEN, first: 5, orderBy: {{field: UPDATED_AT, direction: DESC}}) {{\n\
             \x20     totalCount\n\
             \x20     nodes {{ number title url isDraft }}\n\
             \x20   }}\n\
             \x20   detail: pullRequests(states: OPEN, first: 1, orderBy: {{field: UPDATED_AT, direction: DESC}}) {{\n\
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
             \x20   issuesRecent: issues(first: 5, orderBy: {{field: UPDATED_AT, direction: DESC}}) {{\n\
             \x20     nodes {{ number state createdAt closedAt updatedAt }}\n\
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

/// The short PR list from the `list` field. Missing pieces are empty, never an
/// error.
fn pulls_of(node: Option<&serde_json::Value>) -> (Vec<PullRef>, u64, bool) {
    let Some(list) = node.and_then(|node| node.get("list")) else {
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

/// A timestamp string kept only when it is short (1..=32 chars) and made of
/// ASCII alphanumerics or `- : + .`; anything else is `None`.
fn timestamp_of(value: Option<&serde_json::Value>) -> Option<String> {
    let raw = value?.as_str()?;
    if raw.is_empty() || raw.len() > 32 {
        return None;
    }
    raw.chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | ':' | '+' | '.'))
        .then(|| raw.to_owned())
}

fn issue_recent_of(node: &serde_json::Value) -> Option<IssueRecent> {
    let number = node.get("number").and_then(serde_json::Value::as_u64)?;
    let state = match node.get("state").and_then(serde_json::Value::as_str) {
        Some("OPEN") => "OPEN",
        Some("CLOSED") => "CLOSED",
        _ => return None,
    };
    Some(IssueRecent {
        number,
        state,
        created_at: timestamp_of(node.get("createdAt")),
        closed_at: timestamp_of(node.get("closedAt")),
        updated_at: timestamp_of(node.get("updatedAt")),
    })
}

/// The recent issues window: the GraphQL alias `issuesRecent` (or an already
/// normalized `issues_recent` array in an old fixture), at most five nodes.
fn recent_issues_of(node: Option<&serde_json::Value>) -> Vec<IssueRecent> {
    let Some(node) = node else {
        return Vec::new();
    };
    let nodes: Vec<serde_json::Value> = if let Some(recent) = node.get("issuesRecent") {
        recent
            .get("nodes")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default()
    } else if let Some(recent) = node
        .get("issues_recent")
        .and_then(serde_json::Value::as_array)
    {
        recent.clone()
    } else {
        return Vec::new();
    };
    nodes.iter().filter_map(issue_recent_of).take(5).collect()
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
        .get("detail")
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
    Row {
        pull: Option<Pull>,
        lists: Box<Lists>,
    },
    Failed(&'static str),
}

/// Per-alias outcome of one `gh` run, from its exit code and stdout.
///
/// Each alias is one project: its `list`, `detail` and `issues` fields share it.
/// A `data` payload is used even when the exit code is 1 (a repository that does
/// not exist comes back as data plus a per-alias error).
pub fn parse_batch(text: &str, aliases: &[String]) -> Option<HashMap<String, Slot>> {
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
                    .map(|alias| (alias.clone(), Slot::Failed(state)))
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
    for alias in aliases {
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
            let under_issues = matches!(
                error
                    .get("path")
                    .and_then(|path| path.as_array())
                    .and_then(|path| path.get(1))
                    .and_then(|second| second.as_str()),
                Some("issues" | "issuesRecent")
            );
            if under_issues {
                // Only the issue lists are degraded; `pull`/`pulls` stay.
                issues_error = Some(state);
            } else if row_error.is_none() {
                row_error = Some(state);
            }
        }
        if let Some(reason) = row_error {
            slots.insert(alias.clone(), Slot::Failed(reason));
            continue;
        }
        match data.get(alias) {
            Some(node) if !node.is_null() => {
                let (pulls, pulls_total, pulls_truncated) = pulls_of(Some(node));
                let (issues, issues_total, issues_truncated, issues_recent) =
                    if issues_error.is_some() {
                        (Vec::new(), 0, false, Vec::new())
                    } else {
                        let (issues, issues_total, issues_truncated) = issues_of(Some(node));
                        (
                            issues,
                            issues_total,
                            issues_truncated,
                            recent_issues_of(Some(node)),
                        )
                    };
                let lists = Lists {
                    pulls,
                    pulls_total,
                    pulls_truncated,
                    issues,
                    issues_total,
                    issues_truncated,
                    issues_error,
                    issues_recent,
                };
                slots.insert(
                    alias.clone(),
                    Slot::Row {
                        pull: pull_of(node),
                        lists: Box::new(lists),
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
    let aliases: Vec<String> = (0..targets.len())
        .map(|index| format!("p{index}"))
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
                            rows.push(ok_row(&target.id, pull.clone(), lists.as_ref().clone()))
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

pub const PULL_SCHEMA: &str = "harpe-github-pull/v1";
pub const PULL_BUDGET_MS: u64 = 3_000;
pub const PULL_REFRESH: Duration = Duration::from_secs(30);
pub const MAX_CHECK_ITEMS: usize = 20;
pub const MAX_HEAD_CHARS: usize = 80;
/// What `gh pr view` is asked for: one flat JSON; `statusCheckRollup` carries
/// `detailsUrl`/`targetUrl` per check, read into each item's `url`.
const PULL_FIELDS: &str =
    "number,title,state,isDraft,mergeable,reviewDecision,headRefName,url,statusCheckRollup";
const PULL_BUDGET: Duration = Duration::from_millis(PULL_BUDGET_MS);
/// Comments travel with the issue and PR details: the last 5, one GraphQL
/// query run in parallel with `gh <kind> view` under the same budget.
pub const MAX_COMMENTS: usize = 5;
pub const MAX_COMMENT_CHARS: usize = 1000;
const MAX_AUTHOR_CHARS: usize = 40;

/// The first PR of a project, as the modal shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PullDetail {
    pub number: u64,
    pub title: Option<String>,
    /// `OPEN`, `CLOSED`, `MERGED` or `UNKNOWN`.
    pub state: &'static str,
    #[serde(rename = "isDraft")]
    pub draft: bool,
    pub mergeable: Option<String>,
    pub review: &'static str,
    pub url: Option<String>,
    pub head: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CheckItem {
    pub name: String,
    /// `ok`, `fail`, `pending` or `skip`.
    pub state: &'static str,
    /// The check's GitHub URL (`detailsUrl`/`targetUrl`), or null when absent
    /// or not a `https://github.com/` URL within 512 chars without controls.
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PullChecks {
    pub state: &'static str,
    pub ok: usize,
    pub fail: usize,
    pub pending: usize,
    pub skip: usize,
    pub total: usize,
    pub truncated: bool,
    pub items: Vec<CheckItem>,
}

/// One comment of the last [`MAX_COMMENTS`] of an issue or PR.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CommentItem {
    pub author: Option<String>,
    pub body: Option<String>,
    #[serde(rename = "bodyTruncated")]
    pub body_truncated: bool,
    pub minimized: bool,
    pub url: Option<String>,
}

/// The comments connection: `state` is `ok` or the failure word, and `items`
/// stays empty on any failure. Present only on an `ok` detail; every other
/// report carries `comments: null`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Comments {
    /// `ok`, `sin gh`, `sin sesión`, `sin permiso`, `rate`, `deadline` or
    /// `error`.
    pub state: &'static str,
    pub total: u64,
    pub truncated: bool,
    pub items: Vec<CommentItem>,
}

impl Comments {
    fn failed(state: &'static str) -> Self {
        Self {
            state,
            total: 0,
            truncated: false,
            items: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PullReport {
    pub schema: &'static str,
    pub project: String,
    pub number: u64,
    /// `ok`, `sin gh`, `sin sesión`, `sin repo`, `sin remoto`, `sin permiso`,
    /// `rate`, `deadline`, `error`, `sin PR` or `gated`.
    pub state: &'static str,
    pub gated: bool,
    pub pull: Option<PullDetail>,
    pub checks: Option<PullChecks>,
    pub comments: Option<Comments>,
}

/// A report with no pull: the gate, an unknown project or any failure.
pub fn pull_empty(project: &str, number: u64, gated: bool, state: &'static str) -> PullReport {
    PullReport {
        schema: PULL_SCHEMA,
        project: project.to_owned(),
        number,
        state,
        gated,
        pull: None,
        checks: None,
        comments: None,
    }
}

/// Text from GitHub, bounded and without control characters.
fn pull_text(value: Option<&serde_json::Value>, max: usize) -> Option<String> {
    let raw = value?.as_str()?;
    let clean: String = raw
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let text = clean.trim();
    if text.is_empty() {
        return None;
    }
    Some(text.chars().take(max).collect())
}

fn pull_state(value: Option<&serde_json::Value>) -> &'static str {
    match value.and_then(serde_json::Value::as_str) {
        Some("OPEN") => "OPEN",
        Some("CLOSED") => "CLOSED",
        Some("MERGED") => "MERGED",
        _ => "UNKNOWN",
    }
}

/// One check item's state, from a check run's conclusion or a status context.
fn check_state(item: &serde_json::Value) -> &'static str {
    if let Some(conclusion) = item.get("conclusion").and_then(serde_json::Value::as_str) {
        return match conclusion {
            "SUCCESS" => "ok",
            "SKIPPED" | "NEUTRAL" => "skip",
            "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE" => "fail",
            _ => "pending",
        };
    }
    match item.get("state").and_then(serde_json::Value::as_str) {
        Some("SUCCESS") => "ok",
        Some("FAILURE" | "ERROR") => "fail",
        Some("PENDING" | "EXPECTED") => "pending",
        Some(_) => "skip",
        None => "pending",
    }
}

/// Counts and shows the rollup: at most [`MAX_CHECK_ITEMS`] rows.
pub fn pull_checks(rollup: Option<&serde_json::Value>) -> PullChecks {
    let all = rollup
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut counts = [0usize; 4]; // ok, fail, pending, skip
    let mut items = Vec::new();
    for item in all {
        let state = check_state(item);
        let bucket = match state {
            "ok" => 0,
            "fail" => 1,
            "pending" => 2,
            _ => 3,
        };
        counts[bucket] += 1;
        if items.len() >= MAX_CHECK_ITEMS {
            continue;
        }
        let name = item
            .get("name")
            .or_else(|| item.get("context"))
            .and_then(serde_json::Value::as_str)
            .map(|raw| {
                raw.chars()
                    .map(|ch| if ch.is_control() { ' ' } else { ch })
                    .collect::<String>()
                    .trim()
                    .to_owned()
            })
            .filter(|name| !name.is_empty())
            .map(|name| name.chars().take(MAX_HEAD_CHARS).collect())
            .unwrap_or_else(|| "check".to_owned());
        let url = github_url(item.get("detailsUrl").or_else(|| item.get("targetUrl")));
        items.push(CheckItem { name, state, url });
    }
    let total = all.len();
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
    PullChecks {
        state,
        ok: counts[0],
        fail: counts[1],
        pending: counts[2],
        skip: counts[3],
        total,
        truncated: total > MAX_CHECK_ITEMS,
        items,
    }
}

/// The pull and its checks from `gh pr view --json` output.
pub fn pull_detail(value: &serde_json::Value) -> Option<(PullDetail, PullChecks)> {
    let number = value.get("number").and_then(serde_json::Value::as_u64)?;
    let mergeable = pull_text(value.get("mergeable"), 32);
    Some((
        PullDetail {
            number,
            title: value.get("title").and_then(title_of),
            state: pull_state(value.get("state")),
            draft: value
                .get("isDraft")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            mergeable,
            review: review(
                value
                    .get("reviewDecision")
                    .and_then(serde_json::Value::as_str),
            ),
            url: github_url(value.get("url")),
            head: pull_text(value.get("headRefName"), MAX_HEAD_CHARS),
        },
        pull_checks(value.get("statusCheckRollup")),
    ))
}

/// One `gh pr view`: its stdout, its stderr (never shown) and the timeout flag.
pub struct GhPullRun {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub deadline: bool,
}

/// The `gh pr view` runner: kept signature for the pull detail.
pub fn run_pr_view(owner: &str, repo: &str, number: u64, budget: Duration) -> GhPullRun {
    run_view("pr", PULL_FIELDS, owner, repo, number, budget)
}

/// The `gh issue view` twin of [`run_pr_view`].
pub fn run_issue_view(owner: &str, repo: &str, number: u64, budget: Duration) -> GhPullRun {
    run_view("issue", ISSUE_FIELDS, owner, repo, number, budget)
}

/// Runs `gh <kind> view <n> -R <owner>/<repo> --json <fields>` with no prompt,
/// no pager and a hard timeout that kills and reaps the child.
pub fn run_view(
    kind: &str,
    fields: &str,
    owner: &str,
    repo: &str,
    number: u64,
    budget: Duration,
) -> GhPullRun {
    let mut child = match Command::new("gh")
        .args([
            kind,
            "view",
            &number.to_string(),
            "-R",
            &format!("{owner}/{repo}"),
            "--json",
            fields,
        ])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_PAGER", "")
        .env("NO_COLOR", "1")
        .env("GH_HOST", "github.com")
        .env_remove("GH_REPO")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => {
            return GhPullRun {
                code: None,
                stdout: String::new(),
                stderr: String::new(),
                deadline: false,
            }
        }
    };
    let stdout = child.stdout.take().map(capped);
    let stderr = child.stderr.take().map(capped);
    let deadline = Instant::now() + budget;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = stdout
                    .and_then(|handle| handle.join().ok())
                    .unwrap_or_default();
                let stderr = stderr
                    .and_then(|handle| handle.join().ok())
                    .unwrap_or_default();
                return GhPullRun {
                    code: status.code(),
                    stdout,
                    stderr,
                    deadline: false,
                };
            }
            Ok(None) => {}
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return GhPullRun {
                    code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    deadline: false,
                };
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return GhPullRun {
                code: None,
                stdout: String::new(),
                stderr: String::new(),
                deadline: true,
            };
        }
        std::thread::sleep(POLL);
    }
}

/// The failure word for a failed `gh <kind> view`, from its exit code and
/// stderr. `missing` is the (stderr marker, word) of the "does not exist" case.
fn view_failure(code: Option<i32>, stderr: &str, missing: (&str, &'static str)) -> &'static str {
    match code {
        None => "sin gh",
        Some(4) => "sin sesión",
        _ if stderr.contains(missing.0) => missing.1,
        _ if stderr.contains("HTTP 403")
            || stderr.contains("insufficient")
            || stderr.contains("forbidden")
            || stderr.contains("Forbidden") =>
        {
            "sin permiso"
        }
        _ if stderr.contains("rate limit") || stderr.contains("API rate") => "rate",
        _ => "error",
    }
}

const PR_MISSING: (&str, &str) = ("Could not resolve to a PullRequest", "sin PR");
const ISSUE_MISSING: (&str, &str) = ("Could not resolve to an issue or pull request", "sin issue");

/// One pull detail for the modal. `runner` gets owner, repo, number and the
/// time left; a missing remote, a gated run or a failure returns its word.
pub fn pull_report(
    project: &Project,
    number: u64,
    gated: bool,
    resolver: &dyn Fn(&Path, Duration) -> Remote,
    runner: &(dyn Fn(&str, &str, u64, Duration) -> GhPullRun + Sync),
    comments_runner: &(dyn Fn(&str, Duration) -> GhRun + Sync),
) -> PullReport {
    if gated {
        return pull_empty(&project.id, number, true, "gated");
    }
    if projects::git_root(project).is_none() {
        return pull_empty(&project.id, number, false, "sin repo");
    }
    let started = Instant::now();
    let left = PULL_BUDGET.saturating_sub(started.elapsed());
    match resolver(&project.root, left.min(REMOTE_TIMEOUT)) {
        Remote::Url(remote) => match owner_repo(&remote) {
            Some((owner, repo)) => {
                let left = PULL_BUDGET.saturating_sub(started.elapsed());
                let query = comments_query("pr", &owner, &repo, number);
                let (run, comments_run) = std::thread::scope(|scope| {
                    let comments = scope.spawn(|| comments_runner(&query, left));
                    let run = runner(&owner, &repo, number, left);
                    let comments_run = comments.join().unwrap_or(GhRun {
                        code: Some(1),
                        stdout: String::new(),
                        deadline: false,
                    });
                    (run, comments_run)
                });
                if run.deadline {
                    return pull_empty(&project.id, number, false, "deadline");
                }
                match run.code {
                    Some(0) => match serde_json::from_str::<serde_json::Value>(&run.stdout)
                        .ok()
                        .as_ref()
                        .and_then(pull_detail)
                    {
                        Some((pull, checks)) => PullReport {
                            schema: PULL_SCHEMA,
                            project: project.id.clone(),
                            number,
                            state: "ok",
                            gated: false,
                            pull: Some(pull),
                            checks: Some(checks),
                            comments: Some(comments_from_run("pr", &comments_run)),
                        },
                        None => pull_empty(&project.id, number, false, "error"),
                    },
                    code => pull_empty(
                        &project.id,
                        number,
                        false,
                        view_failure(code, &run.stderr, PR_MISSING),
                    ),
                }
            }
            None => pull_empty(&project.id, number, false, "sin remoto"),
        },
        Remote::None => pull_empty(&project.id, number, false, "sin remoto"),
        Remote::Timeout => pull_empty(&project.id, number, false, "deadline"),
    }
}

/// One detail cached for [`PULL_REFRESH`] per `(project, number)`, failures
/// included.
pub struct DetailCache<T> {
    entries: HashMap<(String, u64), (Instant, T)>,
    #[cfg(test)]
    pub runs: usize,
}

impl<T> Default for DetailCache<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            #[cfg(test)]
            runs: 0,
        }
    }
}

pub type PullCache = DetailCache<PullReport>;
pub type IssueCache = DetailCache<IssueReport>;

impl<T: Clone> DetailCache<T> {
    pub fn current(
        &mut self,
        project: &str,
        number: u64,
        now: Instant,
        build: impl FnOnce() -> T,
    ) -> T {
        let key = (project.to_owned(), number);
        if let Some((at, report)) = self.entries.get(&key) {
            if now.saturating_duration_since(*at) < PULL_REFRESH {
                return report.clone();
            }
        }
        #[cfg(test)]
        {
            self.runs += 1;
        }
        let report = build();
        if self.entries.len() > 32 {
            self.entries
                .retain(|_, (at, _)| now.saturating_duration_since(*at) < PULL_REFRESH);
        }
        self.entries.insert(key, (now, report.clone()));
        report
    }
}

pub const ISSUE_SCHEMA: &str = "harpe-github-issue/v1";
/// The issue detail shares the pull's 3 s budget.
pub const ISSUE_BUDGET_MS: u64 = PULL_BUDGET_MS;
const ISSUE_FIELDS: &str = "number,title,state,stateReason,url,author,labels,body";
const MAX_LABELS: usize = 10;
const MAX_LABEL_CHARS: usize = 50;
const MAX_BODY_CHARS: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueDetail {
    pub number: u64,
    pub title: Option<String>,
    /// `OPEN`, `CLOSED` or `UNKNOWN`.
    pub state: &'static str,
    /// `completado`, `no planificado`, `reabierto` or null.
    pub state_reason: Option<&'static str>,
    pub url: Option<String>,
    pub author: Option<String>,
    pub labels: Vec<String>,
    pub labels_truncated: bool,
    pub body: Option<String>,
    pub body_truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct IssueReport {
    pub schema: &'static str,
    pub project: String,
    pub number: u64,
    /// `ok`, `sin issue`, `sin gh`, `sin sesión`, `sin repo`, `sin remoto`,
    /// `sin permiso`, `rate`, `deadline`, `error` or `gated`.
    pub state: &'static str,
    pub gated: bool,
    pub issue: Option<IssueDetail>,
    pub comments: Option<Comments>,
}

pub fn issue_empty(project: &str, number: u64, gated: bool, state: &'static str) -> IssueReport {
    IssueReport {
        schema: ISSUE_SCHEMA,
        project: project.to_owned(),
        number,
        state,
        gated,
        issue: None,
        comments: None,
    }
}

fn issue_state(value: Option<&serde_json::Value>) -> &'static str {
    match value.and_then(serde_json::Value::as_str) {
        Some("OPEN") => "OPEN",
        Some("CLOSED") => "CLOSED",
        _ => "UNKNOWN",
    }
}

fn state_reason(value: Option<&serde_json::Value>) -> Option<&'static str> {
    match value.and_then(serde_json::Value::as_str) {
        Some("COMPLETED") => Some("completado"),
        Some("NOT_PLANNED") => Some("no planificado"),
        Some("REOPENED") => Some("reabierto"),
        _ => None,
    }
}

fn clean_text(raw: &str) -> String {
    raw.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Plain-text body: `\r\n`/`\r` become `\n`, controls other than `\n` and `\t`
/// become spaces, trim, and cap at `max` characters (`truncated` if cut). An
/// empty result is `None` and never truncated. HTML and Markdown stay literal.
fn clean_body(raw: &str, max: usize) -> (Option<String>, bool) {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let clean: String = normalized
        .chars()
        .map(|ch| {
            if ch == '\n' || ch == '\t' || !ch.is_control() {
                ch
            } else {
                ' '
            }
        })
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        return (None, false);
    }
    let count = trimmed.chars().count();
    (Some(trimmed.chars().take(max).collect()), count > max)
}

/// The GraphQL query for the last [`MAX_COMMENTS`] comments of one issue or
/// pull request (`kind` is `"issue"` or `"pr"`). Owner and repo were already
/// validated by `owner_repo`; `number` is a `u64`.
pub fn comments_query(kind: &str, owner: &str, repo: &str, number: u64) -> String {
    let field = if kind == "pr" { "pullRequest" } else { "issue" };
    format!(
        "query {{ repository(owner: \"{owner}\", name: \"{repo}\") {{ {field}(number: {number}) {{ comments(last: {MAX_COMMENTS}) {{ totalCount nodes {{ author {{ login }} body url isMinimized }} }} }} }} }}"
    )
}

fn comment_item(node: &serde_json::Value) -> CommentItem {
    let author = node
        .get("author")
        .and_then(|author| author.get("login"))
        .and_then(serde_json::Value::as_str)
        .map(clean_text)
        .filter(|login| !login.is_empty())
        .map(|login| login.chars().take(MAX_AUTHOR_CHARS).collect::<String>());
    let raw_body = node
        .get("body")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let (body, body_truncated) = clean_body(raw_body, MAX_COMMENT_CHARS);
    let minimized = node
        .get("isMinimized")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    CommentItem {
        author,
        body,
        body_truncated,
        minimized,
        url: github_url(node.get("url")),
    }
}

/// Parses the `comments` connection for `kind` from one GraphQL answer.
/// Returns the last [`MAX_COMMENTS`] items in chronological order and the
/// total count (`totalCount`, or the node count when it is missing).
pub fn parse_comments(kind: &str, value: &serde_json::Value) -> Option<(Vec<CommentItem>, u64)> {
    let field = if kind == "pr" { "pullRequest" } else { "issue" };
    let comments = value
        .get("data")?
        .get("repository")?
        .get(field)?
        .get("comments")?;
    let raw = comments
        .get("nodes")
        .and_then(serde_json::Value::as_array)?;
    let skip = raw.len().saturating_sub(MAX_COMMENTS);
    let items: Vec<CommentItem> = raw[skip..].iter().map(comment_item).collect();
    let total = total_of(comments, raw.len());
    Some((items, total))
}

/// The comment block of one report, from its `gh api graphql` run: any failure
/// keeps its word with no items; `ok` keeps the parsed last comments.
pub fn comments_from_run(kind: &str, run: &GhRun) -> Comments {
    if run.deadline {
        return Comments::failed("deadline");
    }
    match run.code {
        None => return Comments::failed("sin gh"),
        Some(4) => return Comments::failed("sin sesión"),
        _ => {}
    }
    let Some(value) = serde_json::from_str::<serde_json::Value>(&run.stdout).ok() else {
        return Comments::failed("error");
    };
    if let Some(errors) = value.get("errors").and_then(serde_json::Value::as_array) {
        if let Some(first) = errors.first() {
            let kind = first
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            return Comments::failed(classify_error(kind));
        }
    }
    match parse_comments(kind, &value) {
        Some((items, total)) => {
            let truncated = total > items.len() as u64;
            Comments {
                state: "ok",
                total,
                truncated,
                items,
            }
        }
        None => Comments::failed("error"),
    }
}

/// A GitHub **pull request** URL, by its path segment: `/<owner>/<repo>/pull/<n>`.
/// A repository named `pull` (`/<owner>/pull/issues/<n>`) is not a PR.
fn is_pull_url(raw: &str) -> bool {
    let Some(rest) = raw.strip_prefix("https://github.com/") else {
        return false;
    };
    let segments: Vec<&str> = rest.trim_end_matches('/').split('/').collect();
    segments.len() == 4 && segments[2] == "pull" && segments[3].parse::<u64>().is_ok()
}

/// The issue from `gh issue view --json` output. A PR URL (gh resolves pull
/// requests with exit 0) is `sin issue`, before any field is read.
pub fn issue_detail(value: &serde_json::Value) -> Result<IssueDetail, &'static str> {
    if value
        .get("url")
        .and_then(serde_json::Value::as_str)
        .is_some_and(is_pull_url)
    {
        return Err("sin issue");
    }
    let number = value
        .get("number")
        .and_then(serde_json::Value::as_u64)
        .ok_or("error")?;
    let author = value
        .get("author")
        .and_then(|author| author.get("login"))
        .and_then(serde_json::Value::as_str)
        .map(clean_text)
        .filter(|login| !login.is_empty())
        .map(|login| login.chars().take(MAX_AUTHOR_CHARS).collect());
    let raw_labels = value
        .get("labels")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut labels = Vec::new();
    let mut label_total = 0usize;
    for label in raw_labels {
        let name = label
            .get("name")
            .and_then(serde_json::Value::as_str)
            .map(clean_text)
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        label_total += 1;
        if labels.len() < MAX_LABELS {
            labels.push(name.chars().take(MAX_LABEL_CHARS).collect());
        }
    }
    let labels_truncated = label_total > MAX_LABELS;
    let body_raw = value
        .get("body")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let (body, body_truncated) = clean_body(body_raw, MAX_BODY_CHARS);
    Ok(IssueDetail {
        number,
        title: value.get("title").and_then(title_of),
        state: issue_state(value.get("state")),
        state_reason: state_reason(value.get("stateReason")),
        url: github_url(value.get("url")),
        author,
        labels,
        labels_truncated,
        body,
        body_truncated,
    })
}

/// One issue detail for the modal, mirroring [`pull_report`].
pub fn issue_report(
    project: &Project,
    number: u64,
    gated: bool,
    resolver: &dyn Fn(&Path, Duration) -> Remote,
    runner: &(dyn Fn(&str, &str, u64, Duration) -> GhPullRun + Sync),
    comments_runner: &(dyn Fn(&str, Duration) -> GhRun + Sync),
) -> IssueReport {
    if gated {
        return issue_empty(&project.id, number, true, "gated");
    }
    if projects::git_root(project).is_none() {
        return issue_empty(&project.id, number, false, "sin repo");
    }
    let started = Instant::now();
    let left = PULL_BUDGET.saturating_sub(started.elapsed());
    match resolver(&project.root, left.min(REMOTE_TIMEOUT)) {
        Remote::Url(remote) => match owner_repo(&remote) {
            Some((owner, repo)) => {
                let left = PULL_BUDGET.saturating_sub(started.elapsed());
                let query = comments_query("issue", &owner, &repo, number);
                let (run, comments_run) = std::thread::scope(|scope| {
                    let comments = scope.spawn(|| comments_runner(&query, left));
                    let run = runner(&owner, &repo, number, left);
                    let comments_run = comments.join().unwrap_or(GhRun {
                        code: Some(1),
                        stdout: String::new(),
                        deadline: false,
                    });
                    (run, comments_run)
                });
                if run.deadline {
                    return issue_empty(&project.id, number, false, "deadline");
                }
                match run.code {
                    Some(0) => match serde_json::from_str::<serde_json::Value>(&run.stdout)
                        .ok()
                        .as_ref()
                        .map(issue_detail)
                    {
                        Some(Ok(issue)) => IssueReport {
                            schema: ISSUE_SCHEMA,
                            project: project.id.clone(),
                            number,
                            state: "ok",
                            gated: false,
                            issue: Some(issue),
                            comments: Some(comments_from_run("issue", &comments_run)),
                        },
                        Some(Err(word)) => issue_empty(&project.id, number, false, word),
                        None => issue_empty(&project.id, number, false, "error"),
                    },
                    code => issue_empty(
                        &project.id,
                        number,
                        false,
                        view_failure(code, &run.stderr, ISSUE_MISSING),
                    ),
                }
            }
            None => issue_empty(&project.id, number, false, "sin remoto"),
        },
        Remote::None => issue_empty(&project.id, number, false, "sin remoto"),
        Remote::Timeout => issue_empty(&project.id, number, false, "deadline"),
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

    fn empty_comments_json(kind: &str) -> String {
        let field = if kind == "pr" { "pullRequest" } else { "issue" };
        serde_json::json!({
            "data": {"repository": {field: {"comments": {"totalCount": 0, "nodes": []}}}}
        })
        .to_string()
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
            "data": {"p0": {"detail": {"nodes": [
                {"number": 12, "title": "algo", "isDraft": false, "reviewDecision": "APPROVED",
                 "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "SUCCESS",
                   "contexts": {"pageInfo": {"hasNextPage": false}, "nodes": [
                     {"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SUCCESS"}]}}}}]}}]}}},
            "errors": [
                {"type": "NOT_FOUND", "path": ["p1"], "message": "no"},
                {"type": "RATE_LIMITED", "path": ["p2"], "message": "tarde"}
            ]
        }"#;
        let aliases: Vec<String> = (0..3).map(|index| format!("p{index}")).collect();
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
    fn query_has_one_alias_with_list_detail_and_issues() {
        let query = query_for(&[("o".to_owned(), "r".to_owned())]);
        // One alias per project: no second `repository` lookup.
        assert_eq!(query.matches("p0: repository").count(), 1, "{query}");
        assert!(!query.contains("l0:"), "{query}");
        assert!(
            query.contains(
                "list: pullRequests(states: OPEN, first: 5, orderBy: {field: UPDATED_AT, direction: DESC})"
            ),
            "{query}"
        );
        assert!(
            query.contains(
                "detail: pullRequests(states: OPEN, first: 1, orderBy: {field: UPDATED_AT, direction: DESC})"
            ),
            "{query}"
        );
        // The list asks for five PRs and no commits, rollup or contexts.
        let (list, detail) = query.split_once("detail: pullRequests").expect("detail");
        assert!(list.contains("totalCount"), "{query}");
        assert!(
            list.contains("nodes { number title url isDraft }"),
            "{query}"
        );
        assert!(!list.contains("commits"), "{query}");
        assert!(!list.contains("statusCheckRollup"), "{query}");
        assert!(!list.contains("contexts"), "{query}");
        // The detail asks for the first PR with its checks and the issues.
        assert!(detail.contains("commits(last: 1)"), "{query}");
        assert!(detail.contains("statusCheckRollup"), "{query}");
        assert!(detail.contains("contexts(first: 10)"), "{query}");
        assert!(
            detail.contains(
                "issues(states: OPEN, first: 5, orderBy: {field: UPDATED_AT, direction: DESC})"
            ),
            "{query}"
        );
        assert_eq!(query.matches("totalCount").count(), 2, "{query}");
    }

    /// AC-1/AC-2: one `issuesRecent` alias per project (up to eight) with the
    /// exact window query; existing `list`/`detail`/`issues` stay.
    #[test]
    fn query_asks_for_recent_issues_per_project() {
        let entries: Vec<(String, String)> = (0..8)
            .map(|index| ("o".to_owned(), format!("r{index}")))
            .collect();
        let query = query_for(&entries);
        let alias = "issuesRecent: issues(first: 5, orderBy: {field: UPDATED_AT, direction: DESC})";
        let nodes = "nodes { number state createdAt closedAt updatedAt }";
        assert_eq!(query.matches(alias).count(), 8, "{query}");
        assert_eq!(query.matches(nodes).count(), 8, "{query}");
        for index in 0..8 {
            assert!(query.contains(&format!("p{index}: repository")), "{query}");
        }
        assert!(query.contains("issues(states: OPEN, first: 5"), "{query}");
        assert!(query.contains("totalCount"), "{query}");
        // A ninth project is still outside the eight aliases.
        let mut nine = entries;
        nine.push(("o".to_owned(), "r8".to_owned()));
        assert_eq!(query_for(&nine).matches(alias).count(), 8);
        assert!(!query_for(&nine).contains("p8: repository"));
    }

    /// AC-2: recent issues keep OPEN/CLOSED only, sanitize timestamps, keep at
    /// most five nodes and accept the normalized array fallback; missing alias
    /// is an empty list.
    #[test]
    fn issue_recent_parses_states_and_timestamps() {
        let nodes: Vec<serde_json::Value> = (0..6)
            .map(|index| {
                serde_json::json!({
                    "number": 40 + index,
                    "state": if index % 2 == 0 { "OPEN" } else { "CLOSED" },
                    "createdAt": "2026-12-15T10:00:00Z",
                    "closedAt": null,
                    "updatedAt": format!("2026-12-15T10:00:0{index}+03:00")
                })
            })
            .collect();
        let node = serde_json::json!({"issuesRecent": {"nodes": nodes}});
        let recent = recent_issues_of(Some(&node));
        assert_eq!(recent.len(), 5, "máximo cinco nodos");
        assert_eq!(recent[0].number, 40);
        assert_eq!(recent[0].state, "OPEN");
        assert_eq!(
            recent[0].created_at.as_deref(),
            Some("2026-12-15T10:00:00Z")
        );
        assert_eq!(recent[0].closed_at, None);
        assert_eq!(
            recent[4].updated_at.as_deref(),
            Some("2026-12-15T10:00:04+03:00")
        );

        let node = serde_json::json!({"issuesRecent": {"nodes": [
            {"number": 1, "state": "MERGED"},
            {"number": 2, "state": "OPEN", "createdAt": "2026-12-15T10:00:00Z\n"},
            {"number": 3, "state": "CLOSED", "closedAt": "2026-12-15T10:00:00Z_extra"},
            {"number": 4, "state": "OPEN", "createdAt": "2026-12-15T10:00:00Z", "closedAt": 7, "updatedAt": "x".repeat(33)},
            {"state": "CLOSED"},
            {"number": 5, "state": "CLOSED", "closedAt": "2026-12-15T10:00:00Z"}
        ]}});
        let recent = recent_issues_of(Some(&node));
        assert_eq!(recent.len(), 4, "{recent:?}");
        assert_eq!(recent[0].number, 2);
        assert_eq!(recent[0].created_at, None, "control en el timestamp");
        assert_eq!(recent[1].number, 3);
        assert_eq!(recent[1].closed_at, None, "carácter no permitido");
        assert_eq!(recent[2].number, 4);
        assert_eq!(
            recent[2].created_at.as_deref(),
            Some("2026-12-15T10:00:00Z")
        );
        assert_eq!(recent[2].closed_at, None, "no es string");
        assert_eq!(recent[2].updated_at, None, "más de 32 chars");
        assert_eq!(recent[3].number, 5);
        assert_eq!(recent[3].closed_at.as_deref(), Some("2026-12-15T10:00:00Z"));

        // Missing alias: empty. Normalized `issues_recent` array: parsed too.
        assert!(recent_issues_of(Some(&serde_json::json!({"issues": null}))).is_empty());
        assert!(recent_issues_of(None).is_empty());
        let fallback = serde_json::json!({"issues_recent": [
            {"number": 9, "state": "CLOSED", "createdAt": null, "closedAt": "2026-12-15T09:00:00Z", "updatedAt": null}
        ]});
        let recent = recent_issues_of(Some(&fallback));
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].number, 9);
        assert_eq!(recent[0].state, "CLOSED");
    }

    /// AC-2: an error under `issuesRecent` degrades only the issue aliases like
    /// one under `issues`; pull, pulls and their totals stay intact.
    #[test]
    fn parse_batch_degrades_only_the_issue_aliases() {
        let base = serde_json::json!({
            "data": {"p0": {
                "list": {"totalCount": 12, "nodes": [
                    {"number": 9, "title": "nueve", "url": "https://github.com/o/r/pull/9", "isDraft": true}
                ]},
                "detail": {"nodes": [
                    {"number": 9, "title": "nueve", "url": "https://github.com/o/r/pull/9", "isDraft": true, "reviewDecision": null}
                ]},
                "issues": {"totalCount": 3, "nodes": [
                    {"number": 40, "title": "cuarenta", "url": "https://github.com/o/r/issues/40"}
                ]},
                "issuesRecent": {"nodes": [
                    {"number": 40, "state": "OPEN", "createdAt": "2026-12-15T10:00:00Z", "closedAt": null, "updatedAt": "2026-12-15T10:00:00Z"}
                ]}
            }},
            "errors": [
                {"type": "RATE_LIMITED", "path": ["p0", "issuesRecent"], "message": "tarde"}
            ]
        });
        let aliases = vec!["p0".to_owned()];
        let slots = parse_batch(&base.to_string(), &aliases).expect("batch");
        match slots.get("p0") {
            Some(Slot::Row { pull, lists }) => {
                assert_eq!(pull.as_ref().map(|pull| pull.number), Some(9));
                assert_eq!(lists.pulls.len(), 1);
                assert_eq!(lists.pulls_total, 12);
                assert!(lists.pulls_truncated);
                assert_eq!(lists.issues_error, Some("rate"));
                assert!(lists.issues.is_empty());
                assert_eq!(lists.issues_total, 0);
                assert!(!lists.issues_truncated);
                assert!(lists.issues_recent.is_empty());
            }
            _ => panic!("p0 conserva pull/pulls aunque falle issuesRecent"),
        }
        // `issuesRecent: null` with the error also yields an empty window.
        let mut nulled = base.clone();
        nulled["data"]["p0"]["issuesRecent"] = serde_json::Value::Null;
        let slots = parse_batch(&nulled.to_string(), &aliases).expect("batch");
        match slots.get("p0") {
            Some(Slot::Row { lists, .. }) => {
                assert_eq!(lists.issues_error, Some("rate"));
                assert!(lists.issues_recent.is_empty());
                assert!(lists.issues.is_empty());
            }
            _ => panic!("p0 conserva la fila"),
        }
        // An error under `issues` behaves the same way as before.
        let mut old = base;
        old["data"]["p0"]["issues"] = serde_json::Value::Null;
        old["errors"] = serde_json::json!([
            {"type": "FORBIDDEN", "path": ["p0", "issues", "nodes"], "message": "no"}
        ]);
        let slots = parse_batch(&old.to_string(), &aliases).expect("batch");
        match slots.get("p0") {
            Some(Slot::Row { pull, lists }) => {
                assert_eq!(pull.as_ref().map(|pull| pull.number), Some(9));
                assert_eq!(lists.issues_error, Some("sin permiso"));
                assert!(lists.issues.is_empty());
                assert!(lists.issues_recent.is_empty());
            }
            _ => panic!("p0 conserva la fila con error en issues"),
        }
    }

    #[test]
    fn parse_keeps_the_lists_totals_and_a_nested_error() {
        let text = r#"{
            "data": {
                "p0": {
                    "list": {"totalCount": 12, "nodes": [
                        {"number": 9, "title": "nueve", "url": "https://github.com/o/r/pull/9", "isDraft": true},
                        {"number": 8, "title": "ocho", "url": "https://evil.example/pr/8", "isDraft": false}
                    ]},
                    "detail": {"nodes": [
                        {"number": 9, "title": "nueve", "url": "https://github.com/o/r/pull/9", "isDraft": true, "reviewDecision": null}
                    ]},
                    "issues": {"totalCount": 3, "nodes": [
                        {"number": 40, "title": "issue cuarenta", "url": "https://github.com/o/r/issues/40"}
                    ]}
                },
                "p1": {
                    "detail": {"nodes": [{"number": 3, "title": "tres"}]},
                    "issues": null
                }
            },
            "errors": [
                {"type": "RATE_LIMITED", "path": ["p1", "issues", "nodes"], "message": "tarde"}
            ]
        }"#;
        let aliases: Vec<String> = (0..2).map(|index| format!("p{index}")).collect();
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
            "data": {"p0": {"detail": null, "issues": {"totalCount": 0, "nodes": []}}},
            "errors": [{"type": "FORBIDDEN", "path": ["p0", "detail"], "message": "no"}]
        }"#;
        let slots = parse_batch(text, &aliases[..1]).expect("batch");
        assert!(matches!(slots.get("p0"), Some(Slot::Failed("sin permiso"))));
        assert_eq!(
            github_url(Some(&serde_json::json!("http://github.com/o/r/pull/1"))),
            None
        );
    }

    #[test]
    fn pull_detail_parses_and_caps_the_checks() {
        let long_url = format!("https://github.com/{}", "a".repeat(520));
        let mut items: Vec<serde_json::Value> = vec![
            serde_json::json!({
                "name": "ok uno",
                "conclusion": "SUCCESS",
                "detailsUrl": "https://github.com/o/r/actions/runs/1/job/2"
            }),
            serde_json::json!({
                "name": "falla",
                "conclusion": "FAILURE",
                "detailsUrl": "https://circleci.com/pipeline/1"
            }),
            serde_json::json!({
                "context": "espera",
                "state": "PENDING",
                "targetUrl": "https://github.com/o/r/status/3"
            }),
            serde_json::json!({"name": "salteado", "conclusion": "SKIPPED"}),
            serde_json::json!({
                "name": "ambos",
                "conclusion": "SUCCESS",
                "detailsUrl": "https://github.com/o/r/details/4",
                "targetUrl": "https://github.com/o/r/target/4"
            }),
            serde_json::json!({
                "name": "http",
                "conclusion": "SUCCESS",
                "detailsUrl": "http://github.com/o/r/actions/runs/5"
            }),
            serde_json::json!({
                "name": "largo",
                "conclusion": "SUCCESS",
                "detailsUrl": long_url
            }),
            serde_json::json!({
                "name": "control",
                "conclusion": "SUCCESS",
                "detailsUrl": "https://github.com/o/r/actions/\u{1}"
            }),
        ];
        for index in 0..20 {
            items.push(serde_json::json!({
                "name": format!("extra {index}\u{1}"),
                "state": "SUCCESS"
            }));
        }
        let value = serde_json::json!({
            "number": 12,
            "title": "t".repeat(300),
            "state": "OPEN",
            "isDraft": true,
            "mergeable": "MERGEABLE",
            "reviewDecision": "",
            "headRefName": format!("{}\u{1}", "b".repeat(100)),
            "url": "https://github.com/o/r/pull/12",
            "statusCheckRollup": items
        });
        let (pull, checks) = pull_detail(&value).expect("pull");
        assert_eq!(pull.title.as_deref().unwrap().chars().count(), 120);
        assert_eq!((pull.state, pull.draft), ("OPEN", true));
        assert_eq!(pull.review, "sin revisión");
        assert_eq!(pull.mergeable.as_deref(), Some("MERGEABLE"));
        assert_eq!(
            pull.head.as_deref().unwrap().chars().count(),
            MAX_HEAD_CHARS
        );
        assert!(!pull.head.as_deref().unwrap().chars().any(char::is_control));
        assert_eq!(pull.url.as_deref(), Some("https://github.com/o/r/pull/12"));
        assert_eq!(checks.items.len(), MAX_CHECK_ITEMS);
        assert_eq!(checks.total, 28);
        assert!(checks.truncated);
        assert_eq!(checks.items[0].state, "ok");
        assert_eq!(checks.items[1].state, "fail");
        assert_eq!(checks.items[2].state, "pending");
        assert_eq!(checks.items[2].name, "espera");
        assert_eq!(checks.items[3].state, "skip");
        assert_eq!(
            checks.items[0].url.as_deref(),
            Some("https://github.com/o/r/actions/runs/1/job/2")
        );
        assert_eq!(checks.items[1].url, None, "host ajeno");
        assert_eq!(
            checks.items[2].url.as_deref(),
            Some("https://github.com/o/r/status/3"),
            "targetUrl de StatusContext"
        );
        assert_eq!(checks.items[3].url, None, "sin URL");
        assert_eq!(
            checks.items[4].url.as_deref(),
            Some("https://github.com/o/r/details/4"),
            "detailsUrl gana sobre targetUrl"
        );
        assert_eq!(checks.items[5].url, None, "http no se acepta");
        assert_eq!(checks.items[6].url, None, "más de 512 chars");
        assert_eq!(checks.items[7].url, None, "control en la URL");
        assert!(checks.items[8..].iter().all(|item| item.url.is_none()));
        assert_eq!(checks.state, "fail");
        assert!(!checks
            .items
            .iter()
            .any(|item| item.name.chars().any(char::is_control)));

        let value = serde_json::json!({"number": 1, "statusCheckRollup": null});
        let (pull, checks) = pull_detail(&value).expect("pull");
        assert_eq!(pull.review, "sin revisión");
        assert_eq!(checks.state, "none");
        assert!(checks.items.is_empty());

        // A foreign URL is dropped, never rendered as a link.
        let value = serde_json::json!({
            "number": 2,
            "url": "https://evil.example/pull/2",
            "statusCheckRollup": []
        });
        let (pull, checks) = pull_detail(&value).expect("pull");
        assert_eq!(pull.url, None);
        assert_eq!(checks.state, "none");
    }

    #[test]
    fn pull_report_gate_words_and_no_extra_work() {
        let root = std::env::temp_dir().join(format!("harpe-gh-pull-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".git")).expect("git dir");
        let project = project("a", root.to_str().expect("path"));
        let resolver =
            |_root: &Path, _budget: Duration| Remote::Url("https://github.com/o/r".to_owned());
        let calls = std::sync::atomic::AtomicU32::new(0);
        let comment_calls = std::sync::atomic::AtomicU32::new(0);
        let runner = |_o: &str, _r: &str, _n: u64, _b: Duration| {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            GhPullRun {
                code: Some(0),
                stdout: String::new(),
                stderr: String::new(),
                deadline: false,
            }
        };
        let comments_runner = |_q: &str, _b: Duration| {
            comment_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            GhRun {
                code: Some(0),
                stdout: empty_comments_json("pr"),
                deadline: false,
            }
        };
        let gated = pull_report(&project, 12, true, &resolver, &runner, &comments_runner);
        assert!(gated.gated);
        assert_eq!(gated.state, "gated");
        assert!(gated.pull.is_none());
        assert!(gated.comments.is_none());
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "el gate no invoca gh"
        );
        assert_eq!(
            comment_calls.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "el gate no consulta comentarios"
        );

        let not_found = pull_report(
            &project,
            12,
            false,
            &resolver,
            &|_o, _r, _n, _b| GhPullRun {
                code: Some(1),
                stdout: String::new(),
                stderr: "GraphQL: Could not resolve to a PullRequest with the number of 12."
                    .to_owned(),
                deadline: false,
            },
            &comments_runner,
        );
        assert_eq!(not_found.state, "sin PR");
        assert!(not_found.comments.is_none());
        let missing = pull_report(
            &project,
            12,
            false,
            &resolver,
            &|_o, _r, _n, _b| GhPullRun {
                code: None,
                stdout: String::new(),
                stderr: String::new(),
                deadline: false,
            },
            &comments_runner,
        );
        assert_eq!(missing.state, "sin gh");
        assert!(missing.comments.is_none());
        let late = pull_report(
            &project,
            12,
            false,
            &resolver,
            &|_o, _r, _n, _b| GhPullRun {
                code: None,
                stdout: String::new(),
                stderr: String::new(),
                deadline: true,
            },
            &comments_runner,
        );
        assert_eq!(late.state, "deadline");
        assert!(late.comments.is_none());
        let ok = pull_report(
            &project,
            12,
            false,
            &resolver,
            &|_o, _r, _n, _b| GhPullRun {
                code: Some(0),
                stdout: serde_json::json!({"number": 12, "title": "hola", "state": "MERGED"})
                    .to_string(),
                stderr: "[tar] basura".to_owned(),
                deadline: false,
            },
            &comments_runner,
        );
        assert_eq!(ok.state, "ok");
        assert_eq!(ok.pull.as_ref().map(|pull| pull.state), Some("MERGED"));
        assert_eq!(ok.comments.as_ref().map(|block| block.state), Some("ok"));
        assert!(!serde_json::to_string(&ok).unwrap().contains("basura"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn issue_detail_sanitizes_and_caps_body_labels_and_author() {
        let mut labels: Vec<serde_json::Value> =
            vec![serde_json::json!({"name": format!("{}\u{1}", "L".repeat(60))})];
        for index in 0..9 {
            labels.push(serde_json::json!({"name": format!("etiqueta {index}")}));
        }
        labels.push(serde_json::json!({"name": " ".to_owned()}));
        labels.push(serde_json::json!({"name": "extra"}));
        let body = format!(
            "  <script>alert(1)</script>\r\n{}\u{7}\r  ",
            "x".repeat(2100)
        );
        let value = serde_json::json!({
            "number": 7,
            "title": "t".repeat(300),
            "state": "CLOSED",
            "stateReason": "NOT_PLANNED",
            "url": "https://github.com/o/r/issues/7",
            "author": {"login": format!("{}\u{1}", "a".repeat(60))},
            "labels": labels,
            "body": body
        });
        let issue = issue_detail(&value).expect("issue");
        assert_eq!(issue.title.as_deref().unwrap().chars().count(), 120);
        assert_eq!(issue.state, "CLOSED");
        assert_eq!(issue.state_reason, Some("no planificado"));
        assert_eq!(
            issue.url.as_deref(),
            Some("https://github.com/o/r/issues/7")
        );
        let author = issue.author.as_deref().expect("author");
        assert_eq!(author.chars().count(), 40);
        assert!(!author.chars().any(char::is_control));
        assert_eq!(issue.labels.len(), 10);
        assert!(issue.labels_truncated);
        let first = issue.labels.first().expect("first");
        assert_eq!(first.chars().count(), 50);
        assert!(!first.chars().any(char::is_control));
        let body = issue.body.as_deref().expect("body");
        assert_eq!(body.chars().count(), 2000);
        assert!(issue.body_truncated);
        assert!(!body.contains('\r'));
        assert!(body.contains('\n'));
        assert!(body.contains("<script>alert(1)</script>"));
        assert!(!body
            .chars()
            .any(|ch| ch.is_control() && ch != '\n' && ch != '\t'));

        // Empty body, odd states and a foreign URL.
        let value = serde_json::json!({
            "number": 8,
            "state": "MERGED",
            "stateReason": "RARO",
            "url": "https://evil.example/issues/8",
            "labels": [],
            "body": "   \r\n "
        });
        let issue = issue_detail(&value).expect("issue");
        assert_eq!(issue.state, "UNKNOWN");
        assert_eq!(issue.state_reason, None);
        assert_eq!(issue.url, None);
        assert_eq!(issue.body, None);
        assert!(!issue.body_truncated);
        assert_eq!(issue.author, None);

        assert_eq!(
            issue_detail(&serde_json::json!({"title": "sin número"})),
            Err("error")
        );
    }

    /// AC-4: a pull request resolved by `gh issue view` is `sin issue`, decided
    /// by the URL's `pull` segment; a repo named `pull` is a normal issue.
    #[test]
    fn issue_detail_rejects_a_pull_url() {
        let value = serde_json::json!({
            "number": 12,
            "title": "es un PR",
            "state": "MERGED",
            "stateReason": "",
            "url": "https://github.com/o/r/pull/12",
            "author": {"login": "o"},
            "labels": [],
            "body": ""
        });
        assert_eq!(issue_detail(&value), Err("sin issue"));
        let value = issue_with_url_value("https://github.com/o/r/pull/12");
        assert_eq!(issue_detail(&value), Err("sin issue"));

        // A repository called `pull` is not a PR: it has an issue path.
        let value = serde_json::json!({
            "number": 5,
            "title": "issue en un repo pull",
            "state": "OPEN",
            "stateReason": "",
            "url": "https://github.com/o/pull/issues/5",
            "author": {"login": "o"},
            "labels": [],
            "body": ""
        });
        let issue = issue_detail(&value).expect("issue normal");
        assert_eq!(issue.number, 5);
        assert_eq!(issue.state, "OPEN");
        // A PR inside a repo called `pull` still has the `/pull/<n>` tail.
        let value = issue_with_url_value("https://github.com/o/pull/pull/12");
        assert_eq!(issue_detail(&value), Err("sin issue"));
    }

    fn issue_with_url_value(url: &str) -> serde_json::Value {
        serde_json::json!({
            "number": 2,
            "title": "x",
            "state": "MERGED",
            "stateReason": "",
            "url": url,
            "author": {"login": "o"},
            "labels": [],
            "body": ""
        })
    }

    /// AC-2: the issue cache keeps a failure for 30 s and prunes stale entries
    /// when it grows past 32.
    #[test]
    fn issue_cache_keeps_failures_for_30s_and_prunes_stale_entries() {
        let mut cache: IssueCache = IssueCache::default();
        let now = Instant::now();
        let calls = std::cell::Cell::new(0u32);
        let build = || {
            calls.set(calls.get() + 1);
            issue_empty("p", 1, false, "rate")
        };
        let first = cache.current("p", 1, now, build);
        assert_eq!(first.state, "rate");
        let cached = cache.current("p", 1, now + Duration::from_secs(29), build);
        assert_eq!(cached.state, "rate");
        assert_eq!(calls.get(), 1, "un fallo también se cachea");
        let again = cache.current("p", 1, now + Duration::from_secs(31), build);
        assert_eq!(again.state, "rate");
        assert_eq!(calls.get(), 2, "pasados 30 s se repite");

        let mut cache: IssueCache = IssueCache::default();
        for number in 0..33u64 {
            cache.current("p", number, now, || issue_empty("p", number, false, "ok"));
        }
        assert_eq!(cache.entries.len(), 33);
        cache.current("otro", 1, now + Duration::from_secs(31), || {
            issue_empty("otro", 1, false, "ok")
        });
        // The 33 old entries were stale: prune left only the fresh one.
        assert_eq!(cache.entries.len(), 1);
    }

    /// AC-1: every report that is not `ok` carries `comments: null`.
    #[test]
    fn empty_reports_have_no_comments() {
        let pull = pull_empty("p", 12, false, "sin PR");
        assert!(pull.comments.is_none());
        assert!(serde_json::to_string(&pull)
            .unwrap()
            .contains("\"comments\":null"));
        let gated = pull_empty("p", 12, true, "gated");
        assert!(gated.comments.is_none());
        let issue = issue_empty("p", 7, false, "sin issue");
        assert!(issue.comments.is_none());
        assert!(serde_json::to_string(&issue)
            .unwrap()
            .contains("\"comments\":null"));
        let gated_issue = issue_empty("p", 7, true, "gated");
        assert!(gated_issue.comments.is_none());
    }

    /// AC-2: the GraphQL query asks for the last 5 comments and the full node
    /// shape on `issue` or `pullRequest`.
    #[test]
    fn comments_query_asks_for_the_last_five_by_kind() {
        let issue = comments_query("issue", "o", "r", 7);
        assert!(
            issue.contains("repository(owner: \"o\", name: \"r\")"),
            "{issue}"
        );
        assert!(issue.contains("issue(number: 7)"), "{issue}");
        assert!(!issue.contains("pullRequest"), "{issue}");
        assert!(issue.contains("comments(last: 5)"), "{issue}");
        assert!(issue.contains("totalCount"), "{issue}");
        assert!(
            issue.contains("nodes { author { login } body url isMinimized }"),
            "{issue}"
        );
        let pull = comments_query("pr", "o", "r", 12);
        assert!(pull.contains("pullRequest(number: 12)"), "{pull}");
        assert!(!pull.contains("issue(number:"), "{pull}");
    }

    /// AC-2: only the last 5 nodes are kept, in order, with totalCount (or the
    /// node count when missing) and truncated by count.
    #[test]
    fn comments_parse_last_five_total_and_truncated() {
        let nodes: Vec<serde_json::Value> = (0..7)
            .map(|index| {
                serde_json::json!({
                    "author": {"login": format!("u{index}")},
                    "body": format!("c{index}"),
                    "url": null,
                    "isMinimized": false
                })
            })
            .collect();
        let value = serde_json::json!({
            "data": {"repository": {"issue": {"comments": {"totalCount": 12, "nodes": nodes}}}}
        });
        let (items, total) = parse_comments("issue", &value).expect("comments");
        assert_eq!(items.len(), 5);
        assert_eq!(items[0].body.as_deref(), Some("c2"));
        assert_eq!(items[4].body.as_deref(), Some("c6"));
        assert_eq!(total, 12);
        let block = comments_from_run(
            "issue",
            &GhRun {
                code: Some(0),
                stdout: value.to_string(),
                deadline: false,
            },
        );
        assert_eq!(block.state, "ok");
        assert!(block.truncated);
        assert_eq!(block.total, 12);
        assert_eq!(block.items.len(), 5);

        // Missing totalCount: total is the node count; two items, no cut.
        let value = serde_json::json!({
            "data": {"repository": {"pullRequest": {"comments": {"nodes": [
                {"author": {"login": "a"}, "body": "uno", "url": null, "isMinimized": false},
                {"author": {"login": "b"}, "body": "dos", "url": null, "isMinimized": false}
            ]}}}}
        });
        let (items, total) = parse_comments("pr", &value).expect("comments");
        assert_eq!((items.len(), total), (2, 2));
        let block = comments_from_run(
            "pr",
            &GhRun {
                code: Some(0),
                stdout: value.to_string(),
                deadline: false,
            },
        );
        assert!(!block.truncated);
        assert_eq!(block.total, 2);
        assert!(parse_comments("issue", &value).is_none());
    }

    /// AC-3: author, body, url and minimized per comment; HTML stays literal.
    #[test]
    fn comment_items_sanitize_cap_and_mark_minimized() {
        let long_body = format!(
            "  <script>alert(1)</script>\r\n{}\u{7}\r  ",
            "x".repeat(1200)
        );
        let node = serde_json::json!({
            "author": {"login": format!("{}\u{1}", "a".repeat(60))},
            "body": long_body,
            "url": "https://github.com/o/r/issues/7#issuecomment-1",
            "isMinimized": true
        });
        let item = comment_item(&node);
        let author = item.author.as_deref().expect("author");
        assert_eq!(author.chars().count(), 40);
        assert!(!author.chars().any(char::is_control));
        let body = item.body.as_deref().expect("body");
        assert_eq!(body.chars().count(), 1000);
        assert!(item.body_truncated);
        assert!(!body.contains('\r'));
        assert!(body.contains('\n'));
        assert!(body.contains("<script>alert(1)</script>"));
        assert!(!body
            .chars()
            .any(|ch| ch.is_control() && ch != '\n' && ch != '\t'));
        assert!(item.minimized);
        assert_eq!(
            item.url.as_deref(),
            Some("https://github.com/o/r/issues/7#issuecomment-1")
        );

        // Missing author/login, null minimized, empty body and foreign URL.
        let node = serde_json::json!({
            "author": null,
            "body": "   \r\n  ",
            "url": "https://evil.example/x",
            "isMinimized": null
        });
        let item = comment_item(&node);
        assert_eq!(item.author, None);
        assert_eq!(item.body, None);
        assert!(!item.body_truncated);
        assert!(!item.minimized);
        assert_eq!(item.url, None);

        let node = serde_json::json!({
            "author": {"login": " \u{1} "},
            "body": "hola",
            "url": format!("https://github.com/{}", "u".repeat(600))
        });
        let item = comment_item(&node);
        assert_eq!(item.author, None);
        assert_eq!(item.body.as_deref(), Some("hola"));
        assert!(!item.body_truncated);
        assert!(!item.minimized);
        assert_eq!(item.url, None);
    }

    /// AC-5: GraphQL errors, exit codes and unreadable answers map to the
    /// comments state word, always with no items.
    #[test]
    fn comments_words_from_graphql_errors_and_exit_codes() {
        let run = |code: Option<i32>, stdout: &str, deadline: bool| GhRun {
            code,
            stdout: stdout.to_owned(),
            deadline,
        };
        assert_eq!(
            comments_from_run("issue", &run(None, "", false)),
            Comments::failed("sin gh")
        );
        assert_eq!(
            comments_from_run("issue", &run(Some(4), "", false)),
            Comments::failed("sin sesión")
        );
        assert_eq!(
            comments_from_run("issue", &run(None, "", true)),
            Comments::failed("deadline")
        );
        assert_eq!(
            comments_from_run("issue", &run(Some(0), "", false)),
            Comments::failed("error")
        );
        assert_eq!(
            comments_from_run("issue", &run(Some(0), "no json", false)),
            Comments::failed("error")
        );
        assert_eq!(
            comments_from_run("issue", &run(Some(0), "{}", false)),
            Comments::failed("error")
        );
        for (kind, word) in [
            ("RATE_LIMITED", "rate"),
            ("RATE_LIMIT", "rate"),
            ("FORBIDDEN", "sin permiso"),
            ("INSUFFICIENT_SCOPES", "sin permiso"),
            ("UNAUTHORIZED", "sin permiso"),
            ("NOT_FOUND", "sin permiso"),
            ("SOMETHING_ELSE", "error"),
        ] {
            let stdout =
                serde_json::json!({"errors": [{"type": kind, "message": "no"}]}).to_string();
            let block = comments_from_run("issue", &run(Some(1), &stdout, false));
            assert_eq!(block, Comments::failed(word), "{kind}");
        }
        let ok = comments_from_run("issue", &run(Some(0), &empty_comments_json("issue"), false));
        assert_eq!(
            ok,
            Comments {
                state: "ok",
                total: 0,
                truncated: false,
                items: vec![],
            }
        );
    }

    /// AC-4: view and comments run on different threads with budgets bounded
    /// by what is left of the 3 s budget, for both details.
    #[test]
    fn report_runs_view_and_comments_in_parallel_with_the_same_budget() {
        let root =
            std::env::temp_dir().join(format!("harpe-report-parallel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".git")).expect("dir");
        let project = project("p", root.to_str().expect("path"));
        let resolver = |_: &Path, _: Duration| Remote::Url("https://github.com/o/r".to_owned());
        let view_budget = std::sync::Mutex::new(None::<Duration>);
        let comments_budget = std::sync::Mutex::new(None::<Duration>);
        let view_thread = std::sync::Mutex::new(None::<std::thread::ThreadId>);
        let comments_thread = std::sync::Mutex::new(None::<std::thread::ThreadId>);
        let view = |_o: &str, _r: &str, _n: u64, budget: Duration| {
            *view_budget.lock().unwrap() = Some(budget);
            *view_thread.lock().unwrap() = Some(std::thread::current().id());
            GhPullRun {
                code: Some(0),
                stdout: serde_json::json!({"number": 12, "title": "hola", "state": "OPEN"})
                    .to_string(),
                stderr: String::new(),
                deadline: false,
            }
        };
        let comments = |_q: &str, budget: Duration| {
            *comments_budget.lock().unwrap() = Some(budget);
            *comments_thread.lock().unwrap() = Some(std::thread::current().id());
            GhRun {
                code: Some(0),
                stdout: empty_comments_json("pr"),
                deadline: false,
            }
        };
        let pull = pull_report(&project, 12, false, &resolver, &view, &comments);
        assert_eq!(pull.state, "ok");
        assert_eq!(pull.comments.as_ref().map(|block| block.state), Some("ok"));
        let view_left = view_budget.lock().unwrap().expect("view budget");
        let comments_left = comments_budget.lock().unwrap().expect("comments budget");
        assert!(
            view_left <= PULL_BUDGET && view_left > Duration::ZERO,
            "{view_left:?}"
        );
        assert!(
            comments_left <= PULL_BUDGET && comments_left > Duration::ZERO,
            "{comments_left:?}"
        );
        assert_eq!(view_left, comments_left, "mismo presupuesto restante");
        let pull_view_thread = view_thread.lock().unwrap().expect("view thread");
        let pull_comments_thread = comments_thread.lock().unwrap().expect("comments thread");
        assert_ne!(
            pull_view_thread, pull_comments_thread,
            "view y comentarios corren en hilos distintos"
        );

        *view_budget.lock().unwrap() = None;
        *comments_budget.lock().unwrap() = None;
        *view_thread.lock().unwrap() = None;
        *comments_thread.lock().unwrap() = None;
        let issue_view = |_o: &str, _r: &str, _n: u64, budget: Duration| {
            *view_budget.lock().unwrap() = Some(budget);
            *view_thread.lock().unwrap() = Some(std::thread::current().id());
            GhPullRun {
                code: Some(0),
                stdout: serde_json::json!({"number": 7, "title": "hola", "state": "OPEN"})
                    .to_string(),
                stderr: String::new(),
                deadline: false,
            }
        };
        let issue_comments = |_q: &str, budget: Duration| {
            *comments_budget.lock().unwrap() = Some(budget);
            *comments_thread.lock().unwrap() = Some(std::thread::current().id());
            GhRun {
                code: Some(0),
                stdout: empty_comments_json("issue"),
                deadline: false,
            }
        };
        let issue = issue_report(&project, 7, false, &resolver, &issue_view, &issue_comments);
        assert_eq!(issue.state, "ok");
        assert_eq!(issue.comments.as_ref().map(|block| block.state), Some("ok"));
        let view_left = view_budget.lock().unwrap().expect("view budget");
        let comments_left = comments_budget.lock().unwrap().expect("comments budget");
        assert!(
            view_left <= PULL_BUDGET && view_left > Duration::ZERO,
            "{view_left:?}"
        );
        assert!(
            comments_left <= PULL_BUDGET && comments_left > Duration::ZERO,
            "{comments_left:?}"
        );
        assert_eq!(view_left, comments_left, "mismo presupuesto restante");
        let issue_view_thread = view_thread.lock().unwrap().expect("view thread");
        let issue_comments_thread = comments_thread.lock().unwrap().expect("comments thread");
        assert_ne!(
            issue_view_thread, issue_comments_thread,
            "view y comentarios del issue corren en hilos distintos"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// AC-4: `sin repo` (no `.git`, remote not consulted) and `sin remoto`
    /// (resolver None or a non-GitHub remote) for both details, with no `gh`.
    #[test]
    fn detail_reports_say_sin_repo_and_sin_remoto_without_running_gh() {
        let runner = |_: &str, _: &str, _: u64, _: Duration| -> GhPullRun {
            panic!("no debe invocar gh");
        };
        let comments_runner = |_: &str, _: Duration| -> GhRun {
            panic!("no debe consultar comentarios");
        };
        let no_repo = project("p", "C:/ruta-que-no-existe-harpe-038");
        let resolver_called = std::cell::Cell::new(false);
        let resolver = |_: &Path, _: Duration| {
            resolver_called.set(true);
            Remote::None
        };
        let pull = pull_report(&no_repo, 12, false, &resolver, &runner, &comments_runner);
        assert_eq!(pull.state, "sin repo");
        assert!(pull.pull.is_none());
        assert!(pull.comments.is_none());
        let issue = issue_report(&no_repo, 7, false, &resolver, &runner, &comments_runner);
        assert_eq!(issue.state, "sin repo");
        assert!(issue.issue.is_none());
        assert!(issue.comments.is_none());
        assert!(!resolver_called.get(), "sin repo no consulta el remoto");

        let root =
            std::env::temp_dir().join(format!("harpe-detalle-sin-remoto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".git")).expect("dir");
        let with_repo = Project {
            id: "p".to_owned(),
            name: "p".to_owned(),
            root: root.clone(),
            sources: vec![],
        };
        for remote in [
            Remote::None,
            Remote::Url("https://example.com/o/r.git".to_owned()),
        ] {
            let resolver = |_: &Path, _: Duration| remote.clone();
            let pull = pull_report(&with_repo, 12, false, &resolver, &runner, &comments_runner);
            assert_eq!(pull.state, "sin remoto");
            assert!(pull.pull.is_none());
            assert!(pull.comments.is_none());
            let issue = issue_report(&with_repo, 7, false, &resolver, &runner, &comments_runner);
            assert_eq!(issue.state, "sin remoto");
            assert!(issue.issue.is_none());
            assert!(issue.comments.is_none());
        }
        let _ = std::fs::remove_dir_all(&root);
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
        let node = serde_json::json!({"detail": {"nodes": [
            {"number": 7, "title": "hola", "isDraft": true, "reviewDecision": null}
        ]}});
        let pull = pull_of(&node).expect("pull");
        assert_eq!((pull.number, pull.draft), (7, true));
        assert_eq!(pull.review, "sin revisión");
        assert_eq!(pull.checks.state, "none");
        assert!(pull_of(&serde_json::json!({"detail": {"nodes": []}})).is_none());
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
                stdout: r#"{"data":{"p0":{"detail":{"nodes":[{"number":1}]}}}}"#.to_owned(),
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
                    serde_json::json!({"detail": {"nodes": []}}),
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
        let aliases: Vec<String> = (0..2).map(|index| format!("p{index}")).collect();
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

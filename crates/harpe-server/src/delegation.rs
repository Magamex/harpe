//! Bounded contract for a delegated panel.
//!
//! The daemon, not the caller, decides depth and panel counts. A panel it
//! creates gets a token that is never written to `session.list`; attaching,
//! resizing, sending keys or closing that panel requires the token, and the
//! last two also require explicit approval. Human sessions keep the old
//! local-pipe behaviour, so existing clients do not break.

use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, ensure, Context, Result};
use harpe_guard::check_target;
use serde_json::{json, Value};

pub const MAX_DEPTH: usize = 2;
/// One source of truth with the delegation motor: a fan-out of 3 must pass
/// both the read-only planner and the daemon.
pub use harpe_delegate::MAX_PANELS;
pub const MAX_PROMPT_CHARS: usize = 4_000;
pub const MAX_AUDIT_LINES: usize = 200;

/// What the daemon needs to create one delegated panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub parent: String,
    pub token: Option<String>,
    pub worktree: PathBuf,
    pub repo: PathBuf,
    pub allow_inside: bool,
    pub command: Vec<String>,
    pub prompt: String,
    pub reason: String,
    pub task: Option<String>,
    pub candidate: Option<String>,
    pub approve: bool,
    pub cols: u16,
    pub rows: u16,
}

/// Immutable description kept by the daemon for one delegated panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delegation {
    pub token: String,
    pub parent: String,
    pub task_key: String,
    pub reason: String,
    pub depth: usize,
    pub panels: usize,
    pub worktree: PathBuf,
    /// Repository that owns the worktree; the daemon uses it to remove the
    /// same path the CLI would remove.
    pub repo: PathBuf,
}

/// Parse a wire request without trusting any field.
pub fn parse(params: &Value) -> Result<Request> {
    let parent = params
        .get("id")
        .and_then(Value::as_str)
        .context("missing parent id")?
        .to_owned();
    let worktree = path_field(params, "worktree")?;
    let repo = path_field(params, "repo")?;
    let command: Vec<String> =
        serde_json::from_value(params.get("command").cloned().context("missing command")?)
            .context("command must be an array of strings")?;
    let prompt = params
        .get("prompt")
        .and_then(Value::as_str)
        .context("missing prompt")?
        .to_owned();
    let reason = params
        .get("reason")
        .and_then(Value::as_str)
        .context("missing reason")?
        .to_owned();
    let (cols, rows) = crate::daemon::size_fields(params)?;
    Ok(Request {
        parent,
        token: optional_string(params, "token"),
        worktree,
        repo,
        allow_inside: params["allow_inside"].as_bool().unwrap_or(false),
        command,
        prompt,
        reason,
        task: optional_string(params, "task"),
        candidate: optional_string(params, "candidate"),
        approve: params["approve"].as_bool().unwrap_or(false),
        cols,
        rows,
    })
}

fn optional_string(params: &Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn path_field(params: &Value, key: &str) -> Result<PathBuf> {
    let text = params
        .get(key)
        .and_then(Value::as_str)
        .with_context(|| format!("missing {key}"))?;
    ensure!(!text.trim().is_empty(), "{key} is empty");
    Ok(PathBuf::from(text))
}

fn lexical(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !result.pop() {
                    result.push("..");
                }
            }
            other => result.push(other.as_os_str()),
        }
    }
    result
}

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        lexical(path)
    } else {
        lexical(
            &std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(path),
        )
    }
}

fn contained(repo: &Path, target: &Path) -> bool {
    let repo = absolute(repo);
    let target = absolute(target);
    target == repo || target.starts_with(repo)
}

/// Validate the target independently of the CLI. Outside the repo is the
/// default; inside needs an explicit flag, and sensitive paths never pass.
pub fn validate_target(repo: &Path, worktree: &Path, allow_inside: bool) -> Result<()> {
    ensure!(
        worktree.is_dir() && worktree.join(".git").exists(),
        "el destino {} no es un worktree existente",
        worktree.display()
    );
    let check = check_target(repo, worktree, true)?;
    ensure!(
        check.allowed,
        "destino rechazado ({}): {}",
        check.path.display(),
        check.reason.as_deref().unwrap_or("ruta sensible")
    );
    ensure!(
        !contained(repo, worktree) || allow_inside,
        "el worktree {} queda dentro del repo; usa --allow-inside si es deliberado",
        worktree.display()
    );
    Ok(())
}

/// The handoff must be bounded and must actually reach the command; otherwise
/// the daemon would spawn a panel whose motive never arrived.
pub fn validate_prompt(prompt: &str, command: &[String]) -> Result<()> {
    ensure!(
        prompt.chars().count() <= MAX_PROMPT_CHARS,
        "el handoff supera los {MAX_PROMPT_CHARS} caracteres; acótalo"
    );
    ensure!(
        command.iter().any(|arg| arg.contains(prompt)),
        "el prompt no fue inyectado en el comando del panel"
    );
    Ok(())
}

pub fn validate_reason(reason: &str) -> Result<()> {
    match reason {
        "explorar" | "paralelo" | "verificar" => Ok(()),
        other => bail!("motivo desconocido: {other:?}"),
    }
}

pub fn validate_candidate(candidate: Option<&str>) -> Result<()> {
    if let Some(value) = candidate {
        ensure!(
            value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "el candidato debe ser un SHA-256 de 64 caracteres hexadecimales"
        );
    }
    Ok(())
}

/// Random token for one panel. It is returned once and never stored in a
/// client-visible session field.
pub fn new_token() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// One bounded audit line. The token is deliberately absent.
pub fn audit_line(request: &Request, depth: usize, panels: usize) -> Value {
    json!({
        "schema": "harpe-delegate/v1",
        "action": "launch",
        "date_unix": SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        "parent": request.parent,
        "reason": request.reason,
        "task": request.task,
        "candidate": request.candidate,
        "worktree": request.worktree,
        "depth": depth,
        "panels": panels,
        "approved": true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> Value {
        json!({
            "id": "padre",
            "worktree": "C:/repo-harpe-tarea",
            "repo": "C:/repo",
            "command": ["cmd.exe", "/c", "echo HANDOFF"],
            "prompt": "HANDOFF",
            "reason": "explorar",
            "approve": true,
        })
    }

    #[test]
    fn a_request_is_parsed_with_bounded_sizes() {
        let request = parse(&params()).unwrap();
        assert_eq!(request.parent, "padre");
        assert_eq!(request.cols, 80);
        assert_eq!(request.rows, 24);
        assert!(request.approve);
        assert_eq!(request.token, None);
    }

    #[test]
    fn a_long_prompt_and_an_absent_prompt_are_refused() {
        let long = "x".repeat(MAX_PROMPT_CHARS + 1);
        assert!(validate_prompt(&long, &["eco".to_owned()]).is_err());
        assert!(validate_prompt("HANDOFF", &["eco".to_owned()]).is_err());
        assert!(validate_prompt("HANDOFF", &["echo HANDOFF".to_owned()]).is_ok());
    }

    #[test]
    fn reasons_and_candidates_are_checked() {
        assert!(validate_reason("verificar").is_ok());
        assert!(validate_reason("oculto").is_err());
        assert!(validate_candidate(Some(&"a".repeat(64))).is_ok());
        assert!(validate_candidate(Some("corto")).is_err());
    }

    #[test]
    fn the_audit_line_never_contains_the_token() {
        let request = parse(&params()).unwrap();
        let line = audit_line(&request, 1, 1).to_string();
        assert!(line.contains("\"action\":\"launch\""));
        assert!(!line.contains("token"));
    }
}

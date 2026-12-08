//! `POST /api/review/ack`: the one write the web shell makes outside `/config`.
//!
//! It is a door to the existing motor: `harpe_review::rdd::ack` validates that
//! the candidate is still the current one, requires the freeze, filters the
//! note and writes with guard, backup and atomic rename. Nothing here
//! reimplements that. The body is closed (`session` and, optionally, the
//! candidate to confirm); the server resolves the repo, the `.harpe` directory,
//! the paths and the config, and never accepts them from the page.

use std::path::{Path, PathBuf};

use harpe_receipts::candidate_paths;
use harpe_review::rdd::{self, Ack, AckRequest, FindingsCount};
use harpe_review::{assess, ReviewConfig};
use harpe_server::session::SessionInfo;

use crate::review::panel_repo;

/// The request body never needs more than a session and a hash.
pub const MAX_BODY: usize = 4 * 1024;
const MAX_SESSION_CHARS: usize = 200;
const HASH_CHARS: usize = 64;
const MAX_DETAIL_CHARS: usize = 160;

/// Closed body: `session` is required, `candidate` is optional and, when
/// present, must be the current SHA-256. Anything else is a 400.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AckBody {
    pub session: String,
    pub candidate: Option<String>,
}

impl AckBody {
    pub fn parse(value: &serde_json::Value) -> Result<Self, String> {
        let Some(object) = value.as_object() else {
            return Err("el cuerpo tiene que ser un objeto".to_owned());
        };
        for key in object.keys() {
            if key != "session" && key != "candidate" {
                return Err(format!("clave desconocida: {}", bound(key)));
            }
        }
        let session = match object.get("session") {
            Some(serde_json::Value::String(text)) => text.trim(),
            Some(_) => return Err("session tiene que ser texto".to_owned()),
            None => "",
        };
        if session.is_empty() {
            return Err("falta session".to_owned());
        }
        if session.chars().count() > MAX_SESSION_CHARS {
            return Err("session es demasiado larga".to_owned());
        }
        let candidate = match object.get("candidate") {
            None => None,
            Some(serde_json::Value::String(text)) => {
                let text = text.trim();
                if !is_hash(text) {
                    return Err("candidate no es un sha-256 de 64 hex".to_owned());
                }
                Some(text.to_owned())
            }
            Some(_) => return Err("candidate tiene que ser texto".to_owned()),
        };
        Ok(Self {
            session: session.to_owned(),
            candidate,
        })
    }
}

fn is_hash(text: &str) -> bool {
    text.len() == HASH_CHARS && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn bound(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if flat.chars().count() <= MAX_DETAIL_CHARS {
        return flat;
    }
    let mut short: String = flat.chars().take(MAX_DETAIL_CHARS - 1).collect();
    short.push('…');
    short
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AckError {
    /// 400: the body is not the closed shape.
    BadBody(String),
    /// 403: the server runs without `--allow-write`.
    Forbidden,
    /// 404: unknown session, repo without a candidate, clean HEAD.
    NotFound(String),
    /// 409: a stale candidate, a missing freeze, or a git/config failure.
    Conflict(String),
}

impl AckError {
    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::BadBody(detail) | Self::NotFound(detail) | Self::Conflict(detail) => Some(detail),
            Self::Forbidden => None,
        }
    }
}

/// What the endpoint returns: the stored ack and whether it already existed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AckOutcome {
    pub ack: Ack,
    pub already: bool,
}

impl AckOutcome {
    pub fn value(&self) -> serde_json::Value {
        serde_json::json!({
            "candidate": self.ack.candidate,
            "level": self.ack.level,
            "date": self.ack.date,
            "already": self.already,
        })
    }
}

/// The session named by the page: its id, a unique id prefix or its safe label.
fn resolve<'a>(sessions: &'a [SessionInfo], needle: &str) -> Result<&'a SessionInfo, String> {
    if let Some(exact) = sessions.iter().find(|session| session.id == needle) {
        return Ok(exact);
    }
    let prefixed: Vec<&SessionInfo> = sessions
        .iter()
        .filter(|session| session.id.starts_with(needle))
        .collect();
    if prefixed.len() == 1 {
        return Ok(prefixed[0]);
    }
    if prefixed.len() > 1 {
        return Err("sesión ambigua".to_owned());
    }
    let labelled: Vec<&SessionInfo> = sessions
        .iter()
        .filter(|session| crate::serve::state::safe_label(session) == needle)
        .collect();
    match labelled.len() {
        1 => Ok(labelled[0]),
        0 => Err("sesión desconocida".to_owned()),
        _ => Err("sesión ambigua".to_owned()),
    }
}

/// Acknowledge the current candidate of one session.
///
/// `dir` is the project's `.harpe`: the artifact is always written there, even
/// for a delegated panel whose repo is a worktree. `cwd` is the mux working
/// directory, the last resort when the session declares no repo.
pub fn ack_session(
    sessions: &[SessionInfo],
    cwd: &Path,
    dir: &Path,
    allow_write: bool,
    body: &AckBody,
) -> Result<AckOutcome, AckError> {
    if !allow_write {
        return Err(AckError::Forbidden);
    }
    let info = resolve(sessions, &body.session).map_err(AckError::NotFound)?;
    let repo: PathBuf = panel_repo(Some(info), cwd)
        .ok_or_else(|| AckError::NotFound("la sesión no tiene repositorio".to_owned()))?;
    let paths = candidate_paths(&repo, &[])
        .map_err(|error| AckError::NotFound(bound(&format!("sin candidato: {error:#}"))))?;
    if paths.is_empty() {
        return Err(AckError::NotFound(
            "HEAD limpio: no hay candidato que acusar".to_owned(),
        ));
    }
    let config = ReviewConfig::load(dir)
        .map_err(|error| AckError::Conflict(bound(&format!("configuración: {error:#}"))))?;
    // The page's hash is never trusted: the endpoint recomputes the current
    // candidate and refuses a different one before calling the motor.
    let current = assess(&repo, &paths, &config)
        .map_err(|error| AckError::Conflict(bound(&format!("{error:#}"))))?
        .candidate;
    if let Some(claimed) = &body.candidate {
        if claimed != &current {
            return Err(AckError::Conflict(
                "el candidato cambió: congelá y revisá de nuevo".to_owned(),
            ));
        }
    }
    if let Some(existing) = rdd::read_ack(dir, &current) {
        return Ok(AckOutcome {
            ack: existing,
            already: true,
        });
    }
    let request = AckRequest {
        repo,
        paths,
        config,
        candidate: current,
        // The web asks for no counts; this is exactly what the CLI writes when
        // `--findings` is omitted.
        findings: FindingsCount::default(),
        note: None,
    };
    let ack = rdd::ack(dir, &request, true).map_err(|error| {
        let text = format!("{error:#}");
        if text.contains("HEAD limpio") {
            AckError::NotFound(bound(&text))
        } else {
            AckError::Conflict(bound(&text))
        }
    })?;
    Ok(AckOutcome {
        ack,
        already: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use harpe_receipts::ChecksConfig;
    use serde_json::json;
    use std::fs;
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "harpe-serve-review-{label}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("temp");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn git(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// A repo with one commit and one uncommitted change: a stable candidate.
    fn repo_with_change(label: &str) -> TempDir {
        let dir = TempDir::new(label);
        fs::write(dir.path.join(".gitignore"), ".harpe/\n").expect("gitignore");
        fs::write(dir.path.join("README.md"), "semilla\n").expect("seed");
        git(&dir.path, &["init", "-q"]);
        git(&dir.path, &["add", "-A"]);
        git(
            &dir.path,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@e",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "seed",
            ],
        );
        fs::write(dir.path.join("README.md"), "semilla\ncambio\n").expect("change");
        dir
    }

    fn session(id: &str, repo: Option<&Path>, worktree: Option<&Path>) -> SessionInfo {
        SessionInfo {
            id: id.to_owned(),
            command: vec!["cmd.exe".to_owned()],
            alive: true,
            cols: 120,
            rows: 40,
            state: "Working".to_owned(),
            needs_decision: false,
            lines: 0,
            bytes: 0,
            limit_lines: 10_000,
            pid: None,
            usage: Default::default(),
            delegated: worktree.is_some(),
            worktree: worktree.map(Path::to_path_buf),
            repo: repo.map(Path::to_path_buf),
        }
    }

    fn hash() -> String {
        "a".repeat(64)
    }

    fn freeze(dir: &Path, repo: &Path) -> String {
        let paths = candidate_paths(repo, &[]).expect("paths");
        let config = ReviewConfig::load(dir).expect("config");
        let request = rdd::FreezeRequest {
            repo: repo.to_path_buf(),
            paths,
            config,
            checks: ChecksConfig {
                checks: Vec::new(),
                findings: Vec::new(),
            },
        };
        rdd::freeze(dir, &request, true).expect("freeze").candidate
    }

    #[test]
    fn the_body_is_closed_and_the_candidate_must_be_a_hash() {
        assert_eq!(
            AckBody::parse(&json!({ "session": "s" })),
            Ok(AckBody {
                session: "s".to_owned(),
                candidate: None
            })
        );
        assert_eq!(
            AckBody::parse(&json!({ "session": " s ", "candidate": hash() })),
            Ok(AckBody {
                session: "s".to_owned(),
                candidate: Some(hash())
            })
        );
        for body in [
            json!({ "candidate": hash() }),
            json!({ "session": "" }),
            json!({ "session": 7 }),
            json!({ "session": "s", "candidate": "a".repeat(63) }),
            json!({ "session": "s", "candidate": "z".repeat(64) }),
            json!({ "session": "s", "candidate": 1 }),
        ] {
            assert!(AckBody::parse(&body).is_err(), "{body}");
        }
        for key in ["repo", "paths", "findings", "note", "kind"] {
            let body = json!({ "session": "s", key: "x" });
            let error = AckBody::parse(&body).expect_err("clave desconocida");
            assert!(error.contains(key), "{error}");
        }
    }

    #[test]
    fn an_unknown_session_or_repo_without_a_candidate_is_not_found() {
        let dir = TempDir::new("empty");
        let clean = TempDir::new("clean");
        git(&clean.path, &["init", "-q"]);
        fs::write(clean.path.join("README.md"), "semilla\n").expect("seed");
        git(&clean.path, &["add", "-A"]);
        git(
            &clean.path,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@e",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "seed",
            ],
        );
        let body = AckBody {
            session: "nadie".to_owned(),
            candidate: None,
        };
        assert!(matches!(
            ack_session(&[], &dir.path, &dir.path, true, &body),
            Err(AckError::NotFound(_))
        ));
        // A session whose repo is not a repository has no candidate either.
        let broken = session("b", Some(&dir.path), None);
        assert!(matches!(
            ack_session(&[broken], &dir.path, &dir.path, true, &body.clone()),
            Err(AckError::NotFound(_))
        ));
        // A clean tree is a 404 with the CLI's wording.
        let clean_session = session("c", Some(&clean.path), None);
        let error = ack_session(
            &[clean_session],
            &dir.path,
            &dir.path,
            true,
            &AckBody {
                session: "c".to_owned(),
                candidate: None,
            },
        )
        .expect_err("clean");
        assert_eq!(
            error.detail(),
            Some("HEAD limpio: no hay candidato que acusar")
        );
    }

    #[test]
    fn a_stale_or_unfrozen_candidate_is_a_conflict_without_writing() {
        let dir = repo_with_change("stale");
        let harpe = dir.path.join(".harpe");
        let info = session("s", Some(&dir.path), None);
        let stale = AckBody {
            session: "s".to_owned(),
            candidate: Some(hash()),
        };
        let error = ack_session(std::slice::from_ref(&info), &dir.path, &harpe, true, &stale)
            .expect_err("stale candidate");
        assert_eq!(
            error.detail(),
            Some("el candidato cambió: congelá y revisá de nuevo")
        );
        assert!(!harpe.join("reviews").exists(), "no se escribió nada");

        // The right candidate still needs the freeze: 409 with the CLI's text.
        let current = assess(
            &dir.path,
            &candidate_paths(&dir.path, &[]).expect("paths"),
            &ReviewConfig::load(&harpe).expect("config"),
        )
        .expect("assess")
        .candidate;
        let body = AckBody {
            session: "s".to_owned(),
            candidate: Some(current),
        };
        let error = ack_session(&[info], &dir.path, &harpe, true, &body).expect_err("no freeze");
        assert_eq!(error.detail(), Some("no hay congelado para ese candidato"));
        assert!(!harpe.join("reviews").exists(), "no se escribió nada");
    }

    #[test]
    fn without_allow_write_the_disk_stays_untouched() {
        let dir = repo_with_change("readonly");
        let harpe = dir.path.join(".harpe");
        let info = session("s", Some(&dir.path), None);
        let body = AckBody {
            session: "s".to_owned(),
            candidate: None,
        };
        assert_eq!(
            ack_session(&[info], &dir.path, &harpe, false, &body),
            Err(AckError::Forbidden)
        );
        assert!(!harpe.exists(), "sin --allow-write no se crea .harpe");
    }

    #[test]
    fn a_delegated_panel_uses_its_worktree_and_the_project_harpe() {
        let project = repo_with_change("delegated");
        let harpe = project.path.join(".harpe");
        let worktree = TempDir::new("delegated-wt");
        fs::remove_dir_all(&worktree.path).expect("temp");
        git(
            &project.path,
            &[
                "worktree",
                "add",
                "-q",
                worktree.path.to_str().expect("utf8"),
                "-b",
                "wt",
            ],
        );
        fs::write(worktree.path.join("README.md"), "semilla\nworktree\n").expect("change");
        let candidate = freeze(&harpe, &worktree.path);
        let info = session("d", Some(&project.path), Some(&worktree.path));
        let body = AckBody {
            session: "d".to_owned(),
            candidate: Some(candidate.clone()),
        };
        let outcome = ack_session(&[info], &project.path, &harpe, true, &body).expect("ack");
        assert!(!outcome.already);
        let artifact = harpe.join("reviews").join(format!("{candidate}.ack.json"));
        assert!(artifact.is_file(), "{}", artifact.display());
        assert!(
            !worktree
                .path
                .join(".harpe")
                .join("reviews")
                .join(format!("{candidate}.ack.json"))
                .exists(),
            "el artefacto no va al worktree"
        );
        assert_eq!(outcome.ack.findings, FindingsCount::default());
    }
}

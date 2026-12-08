//! Freeze and acknowledge one review candidate.
//!
//! Both writes are explicit (`--approve`), guarded by the repository boundary,
//! backed up before replacement and published atomically. The JSON only holds
//! hashes, levels, lens names and counts: never file contents or findings text.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{bail, Context, Result};
use harpe_receipts::ChecksConfig;
use serde::{Deserialize, Serialize};

use crate::{assess, plan, Lens, Level, ReviewConfig};

pub const FREEZE_SCHEMA: &str = "harpe-review-freeze/v1";
pub const ACK_SCHEMA: &str = "harpe-review-ack/v1";
pub const REVIEWS_DIR: &str = "reviews";
pub const MAX_NOTE_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Freeze {
    pub schema: String,
    pub candidate: String,
    pub level: Level,
    pub lenses: Vec<Lens>,
    pub checks: Vec<String>,
    pub files: usize,
    pub paths: Vec<String>,
    pub date: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindingsCount {
    pub count: usize,
    pub high: usize,
    pub medium: usize,
    pub low: usize,
}

impl FindingsCount {
    /// `count,high,medium,low` (or fewer fields, padded with zero). `None`
    /// means the reviewer did not record counts.
    pub fn parse(text: Option<&str>) -> Result<Self> {
        let Some(text) = text else {
            return Ok(Self::default());
        };
        let parts: Vec<&str> = text
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect();
        if parts.is_empty() || parts.len() > 4 {
            bail!("--findings usa count,high,medium,low");
        }
        let mut values = [0usize; 4];
        for (index, part) in parts.iter().enumerate() {
            values[index] = part
                .parse()
                .with_context(|| format!("conteo inválido en --findings: {part:?}"))?;
        }
        Ok(Self {
            count: values[0],
            high: values[1],
            medium: values[2],
            low: values[3],
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ack {
    pub schema: String,
    pub candidate: String,
    pub level: Level,
    pub findings: FindingsCount,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub date: String,
    pub human: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreezeRequest {
    pub repo: PathBuf,
    pub paths: Vec<String>,
    pub config: ReviewConfig,
    pub checks: ChecksConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AckRequest {
    pub repo: PathBuf,
    pub paths: Vec<String>,
    pub config: ReviewConfig,
    pub candidate: String,
    pub findings: FindingsCount,
    pub note: Option<String>,
}

fn reviews_dir(dir: &Path) -> PathBuf {
    dir.join(REVIEWS_DIR)
}

fn freeze_path(dir: &Path, candidate: &str) -> PathBuf {
    reviews_dir(dir).join(format!("{candidate}.json"))
}

fn ack_path(dir: &Path, candidate: &str) -> PathBuf {
    reviews_dir(dir).join(format!("{candidate}.ack.json"))
}

fn candidate_hash(text: &str) -> Result<String> {
    let candidate = text.trim().to_ascii_lowercase();
    if candidate.len() != 64 || !candidate.chars().all(|ch| ch.is_ascii_hexdigit()) {
        bail!("candidato inválido");
    }
    Ok(candidate)
}

fn date() -> String {
    harpe_tasks::date_utc(SystemTime::now())
}

/// The same artifact path whatever the caller's working directory. A relative
/// `--dir` resolves against the process cwd, which is also where the writes
/// already landed; keeping it absolute makes the guard check that exact path.
fn absolute_dir(dir: &Path) -> Result<PathBuf> {
    std::path::absolute(dir).with_context(|| format!("resolver {}", dir.display()))
}

/// Artifacts are guarded against the project that owns `dir`, not against the
/// worktree being hashed.
fn artifact_root(dir: &Path) -> &Path {
    dir.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(dir)
}

fn write_json<T: Serialize>(root: &Path, target: &Path, value: &T) -> Result<()> {
    harpe_guard::require_safe(root, target, false)?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let _ = harpe_guard::backup(target)?;
    let name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("review.json");
    let temporary = target.with_file_name(format!(".{name}.harpe-tmp"));
    let text = format!("{}\n", serde_json::to_string_pretty(value)?);
    if let Err(error) = fs::write(&temporary, text) {
        let _ = fs::remove_file(&temporary);
        return Err(error).with_context(|| format!("write {}", temporary.display()));
    }
    if let Err(error) = fs::rename(&temporary, target) {
        let _ = fs::remove_file(&temporary);
        return Err(error).with_context(|| format!("publish {}", target.display()));
    }
    Ok(())
}

/// Freeze the current assessment and plan. Without `--approve` nothing is
/// written; a clean tree has nothing to freeze. Artifacts belong to `dir` (the
/// project `.harpe`), while `repo` only supplies the bytes to hash: a delegated
/// worktree freezes into the project that reads it.
pub fn freeze(dir: &Path, request: &FreezeRequest, approve: bool) -> Result<Freeze> {
    if !approve {
        bail!("se requiere --approve para congelar; no se escribió nada");
    }
    let dir = absolute_dir(dir)?;
    let review = plan_freeze(request)?;
    store_freeze(&dir, &review)
}

/// Freeze only if the candidate is still the one the caller showed to a person.
/// The diff can change between that check and the write, so the comparison
/// happens here, on the fresh assessment, before anything touches the disk.
pub fn freeze_at(
    dir: &Path,
    request: &FreezeRequest,
    expected: &str,
    approve: bool,
) -> Result<Freeze> {
    if !approve {
        bail!("se requiere --approve para congelar; no se escribió nada");
    }
    let expected = candidate_hash(expected)?;
    let dir = absolute_dir(dir)?;
    let review = plan_freeze(request)?;
    if review.candidate != expected {
        bail!("el candidato cambió: recargá y congelá de nuevo");
    }
    store_freeze(&dir, &review)
}

fn plan_freeze(request: &FreezeRequest) -> Result<crate::ReviewPlan> {
    if request.paths.is_empty() {
        bail!("HEAD limpio: no hay candidato que congelar");
    }
    let assessment = assess(&request.repo, &request.paths, &request.config)?;
    let review = plan(&assessment, &request.checks);
    if review.candidate.trim().is_empty() {
        bail!("HEAD limpio: no hay candidato que congelar");
    }
    Ok(review)
}

fn store_freeze(dir: &Path, review: &crate::ReviewPlan) -> Result<Freeze> {
    let freeze = Freeze {
        schema: FREEZE_SCHEMA.to_owned(),
        candidate: review.candidate.clone(),
        level: review.level,
        lenses: review.lenses.clone(),
        checks: review.checks.clone(),
        files: review.files.len(),
        paths: review.files.clone(),
        date: date(),
    };
    write_json(
        artifact_root(dir),
        &freeze_path(dir, &freeze.candidate),
        &freeze,
    )?;
    Ok(freeze)
}

/// Read and validate the freeze for exactly this hash. A file copied to another
/// hash has a different `candidate` and is rejected.
pub fn read_freeze(dir: &Path, candidate: &str) -> Result<Freeze> {
    let candidate = candidate_hash(candidate)?;
    let path = freeze_path(dir, &candidate);
    let raw = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            bail!("no hay congelado para ese candidato")
        }
        Err(error) => return Err(error).with_context(|| format!("read {}", path.display())),
    };
    let freeze: Freeze =
        serde_json::from_str(&raw).with_context(|| format!("parse {}", path.display()))?;
    if freeze.schema != FREEZE_SCHEMA {
        bail!("congelado inválido: schema");
    }
    if freeze.candidate != candidate {
        bail!("congelado inválido: candidato");
    }
    Ok(freeze)
}

/// Read the ack for exactly this hash. Missing, malformed or copied files are
/// simply not an ack: the panel must not inherit someone else's review.
pub fn read_ack(dir: &Path, candidate: &str) -> Option<Ack> {
    let candidate = candidate_hash(candidate).ok()?;
    let raw = fs::read_to_string(ack_path(dir, &candidate)).ok()?;
    let ack: Ack = serde_json::from_str(&raw).ok()?;
    (ack.schema == ACK_SCHEMA && ack.candidate == candidate && ack.human).then_some(ack)
}

/// Acknowledge the current candidate after an explicit approval. The freeze
/// must exist and the candidate on disk must still match.
pub fn ack(dir: &Path, request: &AckRequest, approve: bool) -> Result<Ack> {
    if !approve {
        bail!("se requiere --approve para acusar; no se escribió nada");
    }
    let dir = absolute_dir(dir)?;
    let candidate = candidate_hash(&request.candidate)?;
    if request.paths.is_empty() {
        bail!("HEAD limpio: no hay candidato que acusar");
    }
    let assessment = assess(&request.repo, &request.paths, &request.config)?;
    if assessment.candidate != candidate {
        bail!("el candidato cambió: congelá y revisá de nuevo");
    }
    let freeze = read_freeze(&dir, &candidate)?;
    let note = request
        .note
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    if let Some(note) = note {
        if note.chars().count() > MAX_NOTE_CHARS {
            bail!("la nota supera {MAX_NOTE_CHARS} caracteres");
        }
        if harpe_memory::contains_secret(note) {
            bail!("la nota parece un secreto; redactala");
        }
    }
    let ack = Ack {
        schema: ACK_SCHEMA.to_owned(),
        candidate,
        level: freeze.level,
        findings: request.findings.clone(),
        note: note.map(str::to_owned),
        date: date(),
        human: true,
    };
    write_json(artifact_root(&dir), &ack_path(&dir, &ack.candidate), &ack)?;
    Ok(ack)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::default_config;
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Repo {
        root: PathBuf,
        repo: PathBuf,
    }

    impl Repo {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let root = std::env::temp_dir().join(format!("harpe-rdd-{label}-{nanos}"));
            let repo = root.join("repo");
            fs::create_dir_all(&repo).expect("repo");
            let sandbox = Self { root, repo };
            sandbox.git(&["init", "-q"]);
            sandbox.git(&["config", "user.email", "harpe@example.test"]);
            sandbox.git(&["config", "user.name", "Harpe Test"]);
            fs::write(sandbox.repo.join("a.txt"), "uno\n").expect("seed");
            sandbox.commit();
            sandbox
        }

        fn git(&self, args: &[&str]) {
            let output = Command::new("git")
                .args(args)
                .current_dir(&self.repo)
                .output()
                .expect("git");
            assert!(
                output.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        fn commit(&self) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", "seed"]);
        }

        fn dir(&self) -> PathBuf {
            self.repo.join(".harpe")
        }

        fn freeze(&self) -> Freeze {
            let request = FreezeRequest {
                repo: self.repo.clone(),
                paths: vec!["a.txt".to_owned()],
                config: default_config(),
                checks: ChecksConfig {
                    checks: Vec::new(),
                    findings: Vec::new(),
                },
            };
            freeze(&self.dir(), &request, true).expect("freeze")
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn request(repo: &Repo, candidate: &str) -> AckRequest {
        AckRequest {
            repo: repo.repo.clone(),
            paths: vec!["a.txt".to_owned()],
            config: default_config(),
            candidate: candidate.to_owned(),
            findings: FindingsCount::default(),
            note: None,
        }
    }

    #[test]
    fn freeze_and_ack_write_the_declared_files() {
        let repo = Repo::new("write");
        fs::write(repo.repo.join("a.txt"), "uno\ndos\n").expect("edit");
        let frozen = repo.freeze();
        assert_eq!(frozen.schema, FREEZE_SCHEMA);
        assert_eq!(frozen.files, 1);
        assert_eq!(frozen.paths, vec!["a.txt".to_owned()]);
        assert!(repo
            .dir()
            .join("reviews")
            .join(format!("{}.json", frozen.candidate))
            .is_file());

        let mut ack_request = request(&repo, &frozen.candidate);
        ack_request.note = Some("revisado a mano".to_owned());
        ack_request.findings = FindingsCount {
            count: 2,
            high: 1,
            medium: 1,
            low: 0,
        };
        let ack = ack(&repo.dir(), &ack_request, true).expect("ack");
        assert_eq!(ack.schema, ACK_SCHEMA);
        assert_eq!(ack.level, frozen.level);
        assert!(ack.human);
        assert_eq!(ack.findings.high, 1);
        assert_eq!(read_ack(&repo.dir(), &frozen.candidate), Some(ack));
    }

    #[test]
    fn clean_head_and_missing_approval_do_not_write() {
        let repo = Repo::new("clean");
        let request = FreezeRequest {
            repo: repo.repo.clone(),
            paths: Vec::new(),
            config: default_config(),
            checks: ChecksConfig {
                checks: Vec::new(),
                findings: Vec::new(),
            },
        };
        let error = freeze(&repo.dir(), &request, true).unwrap_err().to_string();
        assert!(error.contains("HEAD limpio"), "{error}");
        assert!(!repo.dir().join("reviews").exists());

        fs::write(repo.repo.join("a.txt"), "uno\ndos\n").expect("edit");
        let request = FreezeRequest {
            repo: repo.repo.clone(),
            paths: vec!["a.txt".to_owned()],
            config: default_config(),
            checks: ChecksConfig {
                checks: Vec::new(),
                findings: Vec::new(),
            },
        };
        assert!(freeze(&repo.dir(), &request, false).is_err());
        assert!(!repo.dir().join("reviews").exists());
    }

    #[test]
    fn ack_requires_a_freeze_and_the_same_candidate() {
        let repo = Repo::new("ack");
        fs::write(repo.repo.join("a.txt"), "uno\ndos\n").expect("edit");
        let frozen = repo.freeze();

        fs::write(repo.repo.join("a.txt"), "uno\ntres\n").expect("second edit");
        let error = ack(&repo.dir(), &request(&repo, &frozen.candidate), true)
            .unwrap_err()
            .to_string();
        assert!(error.contains("el candidato cambió"), "{error}");

        // Restore the frozen content but remove the freeze: the ack must refuse.
        fs::write(repo.repo.join("a.txt"), "uno\ndos\n").expect("restore");
        let freeze_file = repo
            .dir()
            .join("reviews")
            .join(format!("{}.json", frozen.candidate));
        fs::remove_file(&freeze_file).expect("remove freeze");
        let error = ack(&repo.dir(), &request(&repo, &frozen.candidate), true)
            .unwrap_err()
            .to_string();
        assert!(error.contains("no hay congelado"), "{error}");

        assert!(ack(&repo.dir(), &request(&repo, "0".repeat(64).as_str()), true).is_err());
    }

    #[test]
    fn a_secret_note_is_refused_without_writing() {
        let repo = Repo::new("secret");
        fs::write(repo.repo.join("a.txt"), "uno\ndos\n").expect("edit");
        let frozen = repo.freeze();
        let mut ack_request = request(&repo, &frozen.candidate);
        ack_request.note = Some("token=sk-super-secret".to_owned());
        let error = ack(&repo.dir(), &ack_request, true)
            .unwrap_err()
            .to_string();
        assert!(error.contains("secreto"), "{error}");
        assert!(read_ack(&repo.dir(), &frozen.candidate).is_none());
    }

    #[test]
    fn a_copied_ack_is_ignored_for_another_hash() {
        let repo = Repo::new("copy");
        fs::write(repo.repo.join("a.txt"), "uno\ndos\n").expect("edit");
        let frozen = repo.freeze();
        ack(&repo.dir(), &request(&repo, &frozen.candidate), true).expect("ack");
        let source = repo
            .dir()
            .join("reviews")
            .join(format!("{}.ack.json", frozen.candidate));
        let other = "f".repeat(64);
        let target = repo.dir().join("reviews").join(format!("{other}.ack.json"));
        fs::copy(source, &target).expect("copy");
        assert!(read_ack(&repo.dir(), &other).is_none());
    }

    #[test]
    fn read_freeze_rejects_a_copied_file() {
        let repo = Repo::new("copied");
        fs::write(repo.repo.join("a.txt"), "uno\ndos\n").expect("edit");
        let frozen = repo.freeze();
        let other = "e".repeat(64);
        let target = repo.dir().join("reviews").join(format!("{other}.json"));
        fs::copy(
            repo.dir()
                .join("reviews")
                .join(format!("{}.json", frozen.candidate)),
            &target,
        )
        .expect("copy");
        let error = read_freeze(&repo.dir(), &other).unwrap_err().to_string();
        assert!(error.contains("congelado inválido"), "{error}");
    }

    #[test]
    fn freeze_at_refuses_a_different_candidate_without_writing() {
        let repo = Repo::new("at");
        fs::write(repo.repo.join("a.txt"), "uno\ndos\n").expect("edit");
        let request = FreezeRequest {
            repo: repo.repo.clone(),
            paths: vec!["a.txt".to_owned()],
            config: default_config(),
            checks: ChecksConfig {
                checks: Vec::new(),
                findings: Vec::new(),
            },
        };
        let current = assess(&request.repo, &request.paths, &request.config)
            .expect("assess")
            .candidate;
        let error = freeze_at(&repo.dir(), &request, &"f".repeat(64), true)
            .unwrap_err()
            .to_string();
        assert!(error.contains("el candidato cambió"), "{error}");
        assert!(
            !repo.dir().join("reviews").exists(),
            "un candidato distinto no escribe nada"
        );

        let frozen = freeze_at(&repo.dir(), &request, &current, true).expect("freeze");
        assert_eq!(frozen.candidate, current);
        assert_eq!(
            read_freeze(&repo.dir(), &current).expect("read freeze"),
            frozen
        );
    }

    #[test]
    fn freeze_at_still_needs_approval_and_a_candidate() {
        let repo = Repo::new("at-approve");
        fs::write(repo.repo.join("a.txt"), "uno\ndos\n").expect("edit");
        let request = FreezeRequest {
            repo: repo.repo.clone(),
            paths: vec!["a.txt".to_owned()],
            config: default_config(),
            checks: ChecksConfig {
                checks: Vec::new(),
                findings: Vec::new(),
            },
        };
        let current = assess(&request.repo, &request.paths, &request.config)
            .expect("assess")
            .candidate;
        assert!(freeze_at(&repo.dir(), &request, &current, false).is_err());
        assert!(freeze_at(&repo.dir(), &request, "no-es-un-hash", true).is_err());
        assert!(!repo.dir().join("reviews").exists());
    }

    #[test]
    fn findings_parse_accepts_partial_lists_and_rejects_noise() {
        assert_eq!(
            FindingsCount::parse(Some("3,1,1,1")).unwrap(),
            FindingsCount {
                count: 3,
                high: 1,
                medium: 1,
                low: 1
            }
        );
        assert_eq!(
            FindingsCount::parse(Some("2")).unwrap(),
            FindingsCount {
                count: 2,
                ..Default::default()
            }
        );
        assert!(FindingsCount::parse(Some("x")).is_err());
        assert!(FindingsCount::parse(Some("1,2,3,4,5")).is_err());
    }
}

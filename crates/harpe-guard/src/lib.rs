//! Guardrails for destinations Harpe may write.
//!
//! The guard is deliberately narrow: it declares a deny-list of sensitive
//! paths, keeps one backup before an existing file is replaced, and offers a
//! read-only diagnosis. It never commits, pushes or decides what to write.

use std::fmt::Write as _;
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// A declared denial rule. The table is data so it can be printed by the CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Rule {
    pub kind: &'static str,
    pub pattern: &'static str,
    pub reason: &'static str,
}

/// Directory components that hold credentials or tool-owned metadata.
pub const DENIED_DIRS: &[Rule] = &[
    Rule {
        kind: "dir",
        pattern: ".git",
        reason: "metadatos del repositorio (.git)",
    },
    Rule {
        kind: "dir",
        pattern: ".ssh",
        reason: "claves SSH (.ssh)",
    },
    Rule {
        kind: "dir",
        pattern: ".aws",
        reason: "credenciales de AWS (.aws)",
    },
    Rule {
        kind: "dir",
        pattern: ".kube",
        reason: "credenciales de Kubernetes (.kube)",
    },
    Rule {
        kind: "dir",
        pattern: ".docker",
        reason: "credenciales de Docker (.docker)",
    },
    Rule {
        kind: "dir",
        pattern: ".gnupg",
        reason: "llaves GPG (.gnupg)",
    },
    Rule {
        kind: "dir",
        pattern: ".config",
        reason: "configuración global (.config)",
    },
];

/// File names, prefixes and suffixes that usually hold secrets.
pub const DENIED_FILES: &[Rule] = &[
    Rule {
        kind: "file",
        pattern: ".env",
        reason: "variables de entorno (.env)",
    },
    Rule {
        kind: "prefix",
        pattern: ".env.",
        reason: "variables de entorno (.env.*)",
    },
    Rule {
        kind: "file",
        pattern: ".netrc",
        reason: "credenciales de red (.netrc)",
    },
    Rule {
        kind: "file",
        pattern: "_netrc",
        reason: "credenciales de red (_netrc)",
    },
    Rule {
        kind: "file",
        pattern: ".npmrc",
        reason: "token de npm (.npmrc)",
    },
    Rule {
        kind: "file",
        pattern: ".pypirc",
        reason: "token de PyPI (.pypirc)",
    },
    Rule {
        kind: "file",
        pattern: ".htpasswd",
        reason: "contraseñas (.htpasswd)",
    },
    Rule {
        kind: "file",
        pattern: "credentials",
        reason: "credenciales (credentials)",
    },
    Rule {
        kind: "file",
        pattern: ".git-credentials",
        reason: "credenciales de git",
    },
    Rule {
        kind: "file",
        pattern: "known_hosts",
        reason: "confianza SSH (known_hosts)",
    },
    Rule {
        kind: "file",
        pattern: "authorized_keys",
        reason: "acceso SSH (authorized_keys)",
    },
    Rule {
        kind: "file",
        pattern: "id_rsa",
        reason: "clave privada SSH (id_rsa)",
    },
    Rule {
        kind: "file",
        pattern: "id_dsa",
        reason: "clave privada SSH (id_dsa)",
    },
    Rule {
        kind: "file",
        pattern: "id_ecdsa",
        reason: "clave privada SSH (id_ecdsa)",
    },
    Rule {
        kind: "file",
        pattern: "id_ed25519",
        reason: "clave privada SSH (id_ed25519)",
    },
    Rule {
        kind: "suffix",
        pattern: ".pem",
        reason: "certificado o clave (*.pem)",
    },
    Rule {
        kind: "suffix",
        pattern: ".key",
        reason: "clave privada (*.key)",
    },
    Rule {
        kind: "suffix",
        pattern: ".pfx",
        reason: "certificado (*.pfx)",
    },
    Rule {
        kind: "suffix",
        pattern: ".p12",
        reason: "certificado (*.p12)",
    },
];

/// Every rule, in the order it is evaluated.
pub fn rules() -> Vec<Rule> {
    DENIED_DIRS
        .iter()
        .chain(DENIED_FILES.iter())
        .copied()
        .collect()
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase().replace('\\', "/")
}

/// The reason a path is denied, if any. Both separators are accepted so the
/// same rule works in Windows and Unix paths.
///
/// Windows opens `".env "` and `"credentials."` as `".env"` and
/// `"credentials"`, so every component is compared after trimming trailing
/// spaces and dots. On Unix this deliberately over-denies names that really
/// end that way: a guardrail should fail closed.
pub fn sensitive_reason(path: &Path) -> Option<&'static str> {
    for component in key(path).split('/') {
        let component = component.trim_end_matches([' ', '.']);
        for rule in DENIED_DIRS {
            if component == rule.pattern {
                return Some(rule.reason);
            }
        }
        for rule in DENIED_FILES {
            let matches = match rule.kind {
                "file" => component == rule.pattern,
                "prefix" => component.starts_with(rule.pattern),
                "suffix" => component.ends_with(rule.pattern),
                _ => false,
            };
            if matches {
                return Some(rule.reason);
            }
        }
    }
    None
}

/// Resolve `.` and `..` without touching the filesystem.
fn lexical(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !result.pop() {
                    // A leading `..` is meaningful: the path escapes the repo.
                    result.push("..");
                }
            }
            other => result.push(other.as_os_str()),
        }
    }
    result
}

fn absolute(repo: &Path, target: &Path) -> PathBuf {
    if target.is_absolute() {
        lexical(target)
    } else {
        lexical(&repo.join(target))
    }
}

/// Windows canonical paths start with `\\?\` (or `\\?\UNC\`). Strip that
/// presentation prefix so containment compares the path a person sees.
#[cfg(windows)]
fn normalize_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    let stripped = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        return path;
    };
    PathBuf::from(stripped)
}

#[cfg(not(windows))]
fn normalize_verbatim(path: PathBuf) -> PathBuf {
    path
}

/// Resolve the closest existing ancestor with `canonicalize` and re-attach the
/// missing tail lexically. Canonicalizing the ancestor is what makes a junction
/// or directory symlink point at where the bytes will really be written.
fn resolve_target(repo_real: &Path, target: &Path) -> Result<PathBuf> {
    let base = if target.is_absolute() {
        lexical(target)
    } else {
        lexical(&repo_real.join(target))
    };
    let mut existing = base.clone();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    loop {
        // `symlink_metadata` sees a broken symlink as an entry that exists, so
        // a link whose target is missing fails here instead of being recreated
        // lexically inside the repo.
        match fs::symlink_metadata(&existing) {
            Ok(_) => {
                let real = fs::canonicalize(&existing)
                    .with_context(|| format!("resolve {}", existing.display()))?;
                let mut result = normalize_verbatim(real);
                for part in rest.iter().rev() {
                    result.push(part);
                }
                return Ok(result);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("inspect {}", existing.display()));
            }
        }
        let Some(name) = existing.file_name().map(|name| name.to_os_string()) else {
            break;
        };
        rest.push(name);
        if !existing.pop() {
            break;
        }
    }
    bail!(
        "no se pudo resolver un ancestro existente de {}",
        base.display()
    )
}

fn contained(repo: &Path, target: &Path) -> bool {
    let repo = key(&lexical(repo)).trim_end_matches('/').to_owned();
    let target = key(&lexical(target));
    if repo.is_empty() || repo == "." {
        return !target.starts_with("../") && target != "..";
    }
    target == repo || target.starts_with(&format!("{repo}/"))
}

/// Result of looking at a destination. Produced without writing anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TargetCheck {
    pub path: PathBuf,
    pub allowed: bool,
    pub reason: Option<String>,
    pub exists: bool,
    pub backup: Option<PathBuf>,
}

/// Check one destination against the deny-list and the repository boundary.
/// `allow_outside` is the explicit confirmation required to write global
/// config; it never overrides a sensitive path.
pub fn check_target(repo: &Path, target: &Path, allow_outside: bool) -> Result<TargetCheck> {
    let path = absolute(repo, target);
    // Resolution is mandatory: a repository that cannot be canonicalized is a
    // configuration error, not a reason to fall back to lexical comparison.
    let repo_real = normalize_verbatim(
        fs::canonicalize(repo).with_context(|| format!("resolve repo {}", repo.display()))?,
    );
    let resolved = resolve_target(&repo_real, target)?;
    let mut reason = sensitive_reason(target)
        .or_else(|| sensitive_reason(&path))
        // A symlink with an innocent name can still point at `.ssh` or `.env`.
        .or_else(|| sensitive_reason(&resolved))
        .map(str::to_owned);
    if reason.is_none() && !allow_outside && !contained(&repo_real, &resolved) {
        reason = Some(
            "la ruta queda fuera del repositorio; usa --allow-outside si es deliberado".to_owned(),
        );
    }
    let backup = backup_path(&path);
    Ok(TargetCheck {
        allowed: reason.is_none(),
        reason,
        exists: path.exists(),
        backup: backup.exists().then_some(backup),
        path,
    })
}

/// Read-only diagnosis of several destinations, suitable for JSON output.
pub fn diagnose(repo: &Path, targets: &[PathBuf], allow_outside: bool) -> Result<Vec<TargetCheck>> {
    targets
        .iter()
        .map(|target| check_target(repo, target, allow_outside))
        .collect()
}

/// Where the single backup of a target lives: beside it, never overwriting an
/// earlier backup.
pub fn backup_path(target: &Path) -> PathBuf {
    match target.file_name().and_then(|name| name.to_str()) {
        Some(name) => target.with_file_name(format!("{name}.harpe-backup")),
        None => target.join(".harpe-backup"),
    }
}

/// Copy an existing target before the first overwrite. A second call leaves
/// the original backup alone, so the earliest version is always recoverable.
pub fn backup(target: &Path) -> Result<Option<PathBuf>> {
    if !target.exists() {
        return Ok(None);
    }
    let destination = backup_path(target);
    if destination.exists() {
        return Ok(Some(destination));
    }
    let bytes = fs::read(target).with_context(|| format!("read {}", target.display()))?;
    let temporary = destination.with_file_name(format!(
        ".{}.harpe-tmp",
        destination
            .file_name()
            .and_then(|name| name.to_str())
            .context("invalid backup name")?
    ));
    fs::write(&temporary, &bytes).with_context(|| format!("write {}", temporary.display()))?;
    if let Err(error) = fs::rename(&temporary, &destination) {
        let _ = fs::remove_file(&temporary);
        return Err(error).with_context(|| format!("publish {}", destination.display()));
    }
    Ok(Some(destination))
}

/// Reject an unsafe target with an actionable message.
pub fn require_safe(repo: &Path, target: &Path, allow_outside: bool) -> Result<TargetCheck> {
    let check = check_target(repo, target, allow_outside)?;
    if !check.allowed {
        bail!(
            "destino rechazado ({}): {}",
            check.path.display(),
            check.reason.as_deref().unwrap_or("ruta sensible")
        );
    }
    Ok(check)
}

/// Schema of the read-only undo diagnosis and its approved result.
pub const UNDO_SCHEMA: &str = "harpe-guard-undo/v1";

/// What an undo would do, or did. Never carries file contents, only a hash and
/// a size so a person can check which version was restored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UndoReport {
    pub schema: String,
    pub path: PathBuf,
    pub backup: PathBuf,
    pub allowed: bool,
    pub reason: Option<String>,
    pub target_exists: bool,
    pub backup_exists: bool,
    pub bytes: u64,
    pub sha256: String,
    /// True only when the caller passed the explicit approval flag.
    pub approved: bool,
    /// True only when bytes were actually written.
    pub restored: bool,
}

fn hex(bytes: impl AsRef<[u8]>) -> String {
    let mut text = String::with_capacity(bytes.as_ref().len() * 2);
    for byte in bytes.as_ref() {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// Diagnose an undo without writing anything. The target must pass the same
/// guardrail as a write and must already have a backup: none is invented here,
/// because creating one from the current bytes would destroy the original.
pub fn inspect_undo(repo: &Path, target: &Path, allow_outside: bool) -> Result<UndoReport> {
    let check = require_safe(repo, target, allow_outside)?;
    let backup = backup_path(&check.path);
    if !backup.is_file() {
        bail!(
            "no hay backup para {}; harpe guard undo sólo restora copias creadas por los guardarraíles",
            check.path.display()
        );
    }
    let bytes = fs::read(&backup).with_context(|| format!("read {}", backup.display()))?;
    Ok(UndoReport {
        schema: UNDO_SCHEMA.to_owned(),
        path: check.path,
        backup,
        allowed: check.allowed,
        reason: check.reason,
        target_exists: check.exists,
        backup_exists: true,
        bytes: bytes.len() as u64,
        sha256: hex(Sha256::digest(&bytes)),
        approved: false,
        restored: false,
    })
}

/// Restore a target from its backup after explicit approval. The write is
/// atomic and the backup is never removed: the earliest version stays
/// recoverable across any number of undos.
pub fn undo(repo: &Path, target: &Path, allow_outside: bool, approve: bool) -> Result<UndoReport> {
    let mut report = inspect_undo(repo, target, allow_outside)?;
    report.approved = approve;
    if !approve {
        return Ok(report);
    }

    let bytes =
        fs::read(&report.backup).with_context(|| format!("read {}", report.backup.display()))?;
    let name = report
        .path
        .file_name()
        .and_then(|name| name.to_str())
        .context("invalid undo target name")?;
    let temporary = report.path.with_file_name(format!(".{name}.harpe-tmp"));
    fs::write(&temporary, &bytes).with_context(|| format!("write {}", temporary.display()))?;
    if let Err(error) = fs::rename(&temporary, &report.path) {
        let _ = fs::remove_file(&temporary);
        return Err(error).with_context(|| format!("publish {}", report.path.display()));
    }
    report.restored = true;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backup_is_not_itself_a_sensitive_target() {
        assert!(sensitive_reason(Path::new("AGENTS.md.harpe-backup")).is_none());
    }

    #[test]
    fn a_root_repo_contains_all_its_children() {
        assert!(contained(
            Path::new("."),
            Path::new("./docs/decisions/0020.md")
        ));
        assert!(!contained(Path::new("."), Path::new("../secreto.md")));
    }
}

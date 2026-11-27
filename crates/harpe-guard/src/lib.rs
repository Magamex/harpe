//! Guardrails for destinations Harpe may write.
//!
//! The guard is deliberately narrow: it declares a deny-list of sensitive
//! paths, keeps one backup before an existing file is replaced, and offers a
//! read-only diagnosis. It never commits, pushes or decides what to write.

use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;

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
pub fn sensitive_reason(path: &Path) -> Option<&'static str> {
    for component in key(path).split('/') {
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
    let mut reason = sensitive_reason(target)
        .or_else(|| sensitive_reason(&path))
        .map(str::to_owned);
    if reason.is_none() && !allow_outside && !contained(repo, &path) {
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

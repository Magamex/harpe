//! Verifiable receipts for automatic checks.
//!
//! A receipt freezes the candidate (SHA-256 of the changed files' names and
//! bytes), runs the checks configured in the repo, and records what happened
//! with bounded output. It never commits, pushes or decides for the person:
//! the verdict is informative and the human keeps the final word.
//!
//! Nothing global is configured and no agent is involved. The store is a
//! directory of plain JSON files that can be versioned and inspected by hand.

use std::fmt::Write as _;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Maximum characters kept from a check's combined output.
pub const MAX_OUTPUT: usize = 4_000;
/// Maximum number of extracted finding lines.
pub const MAX_FINDINGS: usize = 20;
/// Maximum characters per finding line.
pub const MAX_FINDING_CHARS: usize = 200;

/// One check as declared in `.harpe/checks.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckSpec {
    pub name: String,
    /// Program followed by its arguments; no shell is involved.
    pub command: Vec<String>,
}

/// Checks and the substrings that count as findings in their output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecksConfig {
    pub checks: Vec<CheckSpec>,
    #[serde(default)]
    pub findings: Vec<String>,
}

impl ChecksConfig {
    /// Parse and validate a checks document without running anything. Shared
    /// with the `/config` editor and with `harpe review freeze`.
    pub fn parse_text(raw: &str) -> Result<Self, String> {
        let config: Self = serde_json::from_str(raw).map_err(|error| error.to_string())?;
        for check in &config.checks {
            if check.name.trim().is_empty() {
                return Err("cada check necesita un nombre".to_owned());
            }
            if check.command.is_empty() || check.command[0].trim().is_empty() {
                return Err(format!("el check '{}' necesita un programa", check.name));
            }
        }
        if config.findings.len() > MAX_FINDINGS {
            return Err(format!("más de {MAX_FINDINGS} hallazgos declarados"));
        }
        for finding in &config.findings {
            if finding.trim().is_empty() {
                return Err("un hallazgo declarado está vacío".to_owned());
            }
        }
        Ok(config)
    }
}

/// What a single check did. Output and findings are bounded on purpose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResult {
    pub name: String,
    pub command: Vec<String>,
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub duration_ms: u128,
    pub output: String,
    pub findings: Vec<String>,
}

/// A frozen, verifiable record. `verdict` is `ok`, `fallo` or `sin checks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub id: String,
    pub date: String,
    pub candidate: String,
    pub verdict: String,
    pub passed: usize,
    pub failed: usize,
    pub checks: Vec<CheckResult>,
}

/// SHA-256 of the candidate's changed files, independent of git's diff format.
///
/// Paths are sorted before hashing, so the hash does not depend on the order
/// returned by git. Each path must stay inside `root`.
pub fn hash_paths(root: &Path, paths: &[String]) -> Result<String> {
    let mut sorted = paths.to_vec();
    sorted.sort();
    let mut hasher = Sha256::new();
    for path in sorted {
        let relative = Path::new(&path);
        ensure_relative(relative)?;
        let full = root.join(relative);
        let bytes = fs::read(&full).with_context(|| format!("read {}", full.display()))?;
        hasher.update(path.len().to_le_bytes());
        hasher.update(path.as_bytes());
        hasher.update(bytes.len().to_le_bytes());
        hasher.update(&bytes);
    }
    Ok(hex(hasher.finalize()))
}

/// Candidate files: git's tracked changes plus untracked files, best effort.
///
/// Shared with the review motor so both pieces freeze the same candidate.
/// Paths that no longer exist (deletions) are skipped and explicit paths must
/// stay inside `repo`. Callers decide what an empty set means.
pub fn candidate_paths(repo: &Path, extra: &[String]) -> Result<Vec<String>> {
    let mut paths = extra.to_vec();
    for args in [
        &["diff", "--name-only", "HEAD", "--"][..],
        &["ls-files", "--others", "--exclude-standard"][..],
    ] {
        if let Ok(output) = Command::new("git").args(args).current_dir(repo).output() {
            if output.status.success() {
                for line in String::from_utf8_lossy(&output.stdout).lines() {
                    paths.push(line.trim().to_owned());
                }
            }
        }
    }
    paths.retain(|path| {
        !path.is_empty()
            && ensure_relative(Path::new(path)).is_ok()
            && repo.join(path).is_file()
            && !operational_path(path)
    });
    paths.sort();
    paths.dedup();
    Ok(paths)
}

/// Harpe's own files are never candidates, even when the repository forgot to
/// ignore them. `--path` cannot opt them back in.
fn operational_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    let mut clean = normalized.as_str();
    while let Some(rest) = clean.strip_prefix("./") {
        clean = rest;
    }
    let first = clean.split('/').next().unwrap_or("");
    first == ".harpe" || clean == ".harpe-delegation.md" || clean == ".harpe-annotations.md"
}

fn ensure_relative(path: &Path) -> Result<()> {
    for component in path.components() {
        match component {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("path must stay inside the repository: {}", path.display());
            }
        }
    }
    Ok(())
}

fn hex(bytes: impl AsRef<[u8]>) -> String {
    let mut text = String::with_capacity(bytes.as_ref().len() * 2);
    for byte in bytes.as_ref() {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// Keep at most `max` characters, marking a truncation explicitly.
pub fn bound_output(output: &str, max: usize) -> String {
    let marker = "\n...(truncado)";
    if output.chars().count() <= max {
        return output.to_owned();
    }
    let keep = max.saturating_sub(marker.chars().count());
    let mut bounded: String = output.chars().take(keep).collect();
    bounded.push_str(marker);
    bounded
}

/// Extract bounded, de-duplicated output lines matching any `patterns`.
pub fn findings(output: &str, patterns: &[String], max: usize) -> Vec<String> {
    if patterns.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() || line.chars().count() > MAX_FINDING_CHARS {
            continue;
        }
        if !patterns.iter().any(|pattern| line.contains(pattern)) {
            continue;
        }
        let owned = line.to_owned();
        if !found.contains(&owned) {
            found.push(owned);
        }
        if found.len() >= max {
            break;
        }
    }
    found
}

/// Run one configured check. A program that cannot start is a configuration
/// error, so it fails before any receipt is written.
fn run_check(repo: &Path, spec: &CheckSpec, patterns: &[String]) -> Result<CheckResult> {
    let started = Instant::now();
    let output = Command::new(&spec.command[0])
        .args(&spec.command[1..])
        .current_dir(repo)
        .output()
        .with_context(|| format!("check '{}' could not start", spec.name))?;
    let duration_ms = started.elapsed().as_millis();
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.stderr.is_empty() {
        combined.push('\n');
        combined.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    Ok(CheckResult {
        name: spec.name.clone(),
        command: spec.command.clone(),
        ok: output.status.success(),
        exit_code: output.status.code(),
        duration_ms,
        output: bound_output(&combined, MAX_OUTPUT),
        findings: findings(&combined, patterns, MAX_FINDINGS),
    })
}

/// A directory of plain JSON receipts with no index to rebuild.
#[derive(Debug, Clone)]
pub struct ReceiptStore {
    root: PathBuf,
}

impl ReceiptStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn init(&self) -> Result<PathBuf> {
        fs::create_dir_all(&self.root)
            .with_context(|| format!("create {}", self.root.display()))?;
        Ok(self.root.clone())
    }

    /// Freeze the candidate, run every check and write one receipt.
    pub fn create(
        &self,
        repo: &Path,
        paths: &[String],
        config: &ChecksConfig,
        now: SystemTime,
    ) -> Result<Receipt> {
        for spec in &config.checks {
            if spec.name.trim().is_empty() {
                bail!("a check needs a name");
            }
            if spec.command.is_empty() || spec.command[0].trim().is_empty() {
                bail!("check '{}' needs a program", spec.name);
            }
        }

        let candidate = hash_paths(repo, paths)?;
        let mut checks = Vec::new();
        for spec in &config.checks {
            checks.push(run_check(repo, spec, &config.findings)?);
        }

        let passed = checks.iter().filter(|check| check.ok).count();
        let failed = checks.len() - passed;
        let verdict = if checks.is_empty() {
            "sin checks"
        } else if failed > 0 {
            "fallo"
        } else {
            "ok"
        };
        let date = date_utc(now);
        let id = format!(
            "{}-{}-{}",
            date,
            candidate.chars().take(12).collect::<String>(),
            short_uuid()
        );
        let receipt = Receipt {
            id,
            date,
            candidate,
            verdict: verdict.to_owned(),
            passed,
            failed,
            checks,
        };
        self.write(&receipt)?;
        Ok(receipt)
    }

    /// All receipts, newest file first. Ids start with a date but end with a
    /// random suffix, so sorting by id alone would pick an arbitrary receipt
    /// when several were written the same day.
    pub fn list(&self) -> Result<Vec<Receipt>> {
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        let mut paths = Vec::new();
        for item in
            fs::read_dir(&self.root).with_context(|| format!("read {}", self.root.display()))?
        {
            let path = item?.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("json") && path.is_file() {
                paths.push(path);
            }
        }
        paths.sort_by(|a, b| {
            let a_time = fs::metadata(a).and_then(|meta| meta.modified()).ok();
            let b_time = fs::metadata(b).and_then(|meta| meta.modified()).ok();
            b_time.cmp(&a_time).then_with(|| b.cmp(a))
        });
        let mut receipts = Vec::new();
        for path in paths {
            let raw =
                fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
            receipts.push(
                serde_json::from_str(&raw).with_context(|| format!("parse {}", path.display()))?,
            );
        }
        Ok(receipts)
    }

    pub fn get(&self, id: &str) -> Result<Receipt> {
        if !valid_id(id) {
            bail!("invalid receipt id");
        }
        let path = self.root.join(format!("{id}.json"));
        let raw = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        serde_json::from_str(&raw).with_context(|| format!("parse {}", path.display()))
    }

    fn write(&self, receipt: &Receipt) -> Result<()> {
        self.init()?;
        let path = self.root.join(format!("{}.json", receipt.id));
        let temporary = self.root.join(format!(".{}.tmp", receipt.id));
        let body = serde_json::to_string_pretty(receipt)?;
        fs::write(&temporary, &body).with_context(|| format!("write {}", temporary.display()))?;
        if let Err(error) = fs::rename(&temporary, &path) {
            let _ = fs::remove_file(&temporary);
            return Err(error).with_context(|| format!("publish {}", path.display()));
        }
        Ok(())
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn short_uuid() -> String {
    Uuid::new_v4()
        .simple()
        .to_string()
        .chars()
        .take(8)
        .collect()
}

/// UTC calendar date, without a calendar dependency; the clock is injected.
fn date_utc(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs() as i64;
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    format!("{year:04}-{month:02}-{day:02}")
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = if month <= 2 { year + 1 } else { year };
    (year as i32, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_bounds_are_exact() {
        assert_eq!(hex([0_u8, 15, 255]), "000fff");
        assert_eq!(bound_output("corto", 10), "corto");
        let bounded = bound_output("abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGH", 30);
        assert_eq!(bounded.chars().count(), 30);
        assert!(bounded.starts_with("abcdefghijklmnop"), "{bounded}");
        assert!(bounded.ends_with("...(truncado)"), "{bounded}");
    }

    #[test]
    fn dates_are_utc() {
        assert_eq!(date_utc(UNIX_EPOCH), "1970-01-01");
        assert_eq!(
            date_utc(UNIX_EPOCH + Duration::from_secs(1_795_651_200)),
            "2026-11-26"
        );
    }

    #[test]
    fn nested_relative_paths_are_allowed() {
        assert!(ensure_relative(Path::new("crates/harpe-tui/src/main.rs")).is_ok());
        assert!(ensure_relative(Path::new("../secreto")).is_err());
    }
}

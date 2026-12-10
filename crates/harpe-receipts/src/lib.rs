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
/// Prefix collisions are pathological; never parse more than this per lookup.
pub const MAX_CANDIDATE_FILES: usize = 20;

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

    /// The newest receipt: the newest date in the id first, then the highest
    /// mtime inside that day (the same rule the home viewer uses).
    ///
    /// A broken file is skipped instead of failing the whole read: one bad
    /// receipt used to hide the verdict of every older one.
    pub fn newest(&self) -> Result<Option<Receipt>> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Ok(None);
        };
        let mut days: std::collections::BTreeMap<String, Vec<PathBuf>> =
            std::collections::BTreeMap::new();
        for item in entries.flatten() {
            let path = item.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") || !path.is_file() {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|name| name.to_str()) else {
                continue;
            };
            let day = id
                .get(..10)
                .filter(|day| is_day(day))
                .unwrap_or("0000-00-00");
            // Only a name that follows the store contract
            // (`<date>-<candidate12>-<rest>`) can give a verdict: a renamed
            // file is not part of the flow, though `list()` still shows it.
            if !is_contract_id(id) {
                continue;
            }
            days.entry(day.to_owned()).or_default().push(path);
        }
        let mut day_names: Vec<String> = days.keys().cloned().collect();
        day_names.sort();
        day_names.reverse();
        for day in day_names {
            let mut paths = days.remove(&day).unwrap_or_default();
            paths.sort_by(|left, right| {
                let left_at = fs::metadata(left).and_then(|meta| meta.modified()).ok();
                let right_at = fs::metadata(right).and_then(|meta| meta.modified()).ok();
                right_at.cmp(&left_at).then_with(|| right.cmp(left))
            });
            for path in paths {
                if let Some(receipt) = read_receipt(&path) {
                    return Ok(Some(receipt));
                }
            }
        }
        Ok(None)
    }

    /// The receipt of exactly this candidate, found by the 12 hex of the id.
    ///
    /// The id already carries the first 12 hex of the candidate
    /// (`<date>-<candidate12>-<uuid>`), so this never reads the whole store.
    /// A candidate that is not 64 hex touches no disk.
    pub fn for_candidate(&self, candidate: &str) -> Result<Option<Receipt>> {
        if !valid_candidate(candidate) {
            return Ok(None);
        }
        let prefix = format!("-{}-", &candidate[..12]);
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Ok(None);
        };
        let mut paths = Vec::new();
        for item in entries.flatten() {
            let path = item.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") || !path.is_file() {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|name| name.to_str()) else {
                continue;
            };
            if is_contract_id(id) && id.contains(&prefix) {
                paths.push(path);
            }
        }
        paths.sort_by(|left, right| {
            let left_at = fs::metadata(left).and_then(|meta| meta.modified()).ok();
            let right_at = fs::metadata(right).and_then(|meta| meta.modified()).ok();
            right_at.cmp(&left_at).then_with(|| right.cmp(left))
        });
        for path in paths.into_iter().take(MAX_CANDIDATE_FILES) {
            match read_receipt(&path) {
                Some(receipt) if receipt.candidate == candidate => return Ok(Some(receipt)),
                _ => continue,
            }
        }
        Ok(None)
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

/// `YYYY-MM-DD`: the date an id starts with.
fn is_day(day: &str) -> bool {
    let bytes = day.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// The store names a receipt `<date>-<candidate12>-<rest>`: an id outside that
/// shape cannot be tied to a candidate, so the poll ignores it (`list()` still
/// shows it).
fn is_contract_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() < 10 + 1 + 12 + 1 {
        return false;
    }
    if !is_day(&id[..10]) || bytes[10] != b'-' {
        return false;
    }
    let prefix = &bytes[11..23];
    if !prefix
        .iter()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return false;
    }
    bytes.get(23) == Some(&b'-')
}

/// The full candidate is a SHA-256: only then is the 12-hex prefix of an id
/// meaningful.
fn valid_candidate(candidate: &str) -> bool {
    candidate.len() == 64 && candidate.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// One receipt file, or `None` when it cannot be read or parsed.
fn read_receipt(path: &Path) -> Option<Receipt> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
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

    fn temp_store(label: &str) -> (std::path::PathBuf, ReceiptStore) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "harpe-receipts-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("root");
        (root.clone(), ReceiptStore::new(root))
    }

    fn seed(candidate: &str, day: &str, suffix: &str) -> Receipt {
        Receipt {
            id: format!("{day}-{}-{suffix}", &candidate[..12]),
            date: day.to_owned(),
            candidate: candidate.to_owned(),
            verdict: "ok".to_owned(),
            passed: 1,
            failed: 0,
            checks: Vec::new(),
        }
    }

    fn put(store: &ReceiptStore, receipt: &Receipt, seconds_old: u64) {
        store.init().expect("init");
        store.write(receipt).expect("write");
        let path = store.root().join(format!("{}.json", receipt.id));
        let file = fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("open");
        file.set_modified(SystemTime::now() - Duration::from_secs(seconds_old))
            .expect("mtime");
    }

    fn cand(byte: u8) -> String {
        std::iter::repeat_n(char::from(byte), 64).collect()
    }

    #[test]
    fn newest_orders_by_the_day_then_by_mtime() {
        let (root, store) = temp_store("newest");
        let today = seed(&cand(b'a'), "2026-12-09", "11111111");
        let older = seed(&cand(b'b'), "2026-12-08", "22222222");
        let same_day_old = seed(&cand(b'c'), "2026-12-09", "33333333");
        // The older day has the newest mtime: the day in the id still wins.
        // Inside the newest day, the highest mtime wins (the least old).
        put(&store, &older, 1);
        put(&store, &today, 900);
        put(&store, &same_day_old, 600);
        let newest = store.newest().expect("newest").expect("some");
        assert_eq!(newest.id, same_day_old.id);
        let _ = fs::remove_dir_all(&root);
        let (root, store) = temp_store("newest-mtime");
        let first = seed(&cand(b'd'), "2026-12-09", "44444444");
        let second = seed(&cand(b'e'), "2026-12-09", "55555555");
        put(&store, &first, 900);
        put(&store, &second, 5);
        assert_eq!(store.newest().expect("newest").expect("some").id, second.id);
        let _ = fs::remove_dir_all(&root);
        let (root, store) = temp_store("newest-empty");
        assert!(store.newest().expect("newest").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn newest_skips_a_broken_file_instead_of_hiding_the_verdict() {
        let (root, store) = temp_store("newest-broken");
        let good = seed(&cand(b'f'), "2026-12-09", "66666666");
        put(&store, &good, 600);
        store.init().expect("init");
        fs::write(
            store.root().join("2026-12-09-ffffffffffff-77777777.json"),
            "{roto",
        )
        .expect("broken");
        let broken = store.root().join("2026-12-09-ffffffffffff-77777777.json");
        fs::OpenOptions::new()
            .write(true)
            .open(&broken)
            .expect("open")
            .set_modified(SystemTime::now() - Duration::from_secs(5))
            .expect("mtime");
        assert_eq!(store.newest().expect("newest").expect("some").id, good.id);
        fs::remove_file(good_store_path(&store, &good.id)).expect("remove good");
        assert!(store.newest().expect("newest").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    fn good_store_path(store: &ReceiptStore, id: &str) -> std::path::PathBuf {
        store.root().join(format!("{id}.json"))
    }

    #[test]
    fn for_candidate_matches_the_full_hash_among_a_hundred() {
        let (root, store) = temp_store("candidate");
        let wanted = seed(&cand(b'1'), "2026-12-01", "88888888");
        for index in 0..100u32 {
            let mut receipt = seed(&cand(b'2'), "2026-12-05", &format!("{index:08}"));
            receipt.candidate = format!("{index:064x}");
            put(&store, &receipt, 1000 - u64::from(index));
        }
        put(&store, &wanted, 5);
        let found = store
            .for_candidate(&wanted.candidate)
            .expect("read")
            .expect("found");
        assert_eq!(found.id, wanted.id);
        // Two candidates sharing the 12 hex prefix: the full hash decides.
        let mut twin = seed(&cand(b'1'), "2026-12-02", "99999999");
        twin.candidate = format!("{}{}", "1".repeat(12), "2".repeat(52));
        put(&store, &twin, 2);
        assert_eq!(
            store
                .for_candidate(&wanted.candidate)
                .expect("read")
                .expect("found")
                .id,
            wanted.id
        );
        assert!(store
            .for_candidate(&"b".repeat(64))
            .expect("read")
            .is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn for_candidate_finds_a_receipt_buried_under_newer_ones() {
        let (root, store) = temp_store("buried");
        let wanted = seed(&cand(b'3'), "2026-11-01", "aaaaaaaa");
        put(&store, &wanted, 500_000);
        for index in 0..30u32 {
            let mut receipt = seed(&cand(b'4'), "2026-12-09", &format!("{index:08x}"));
            receipt.candidate = format!("{:064x}", index + 1);
            put(&store, &receipt, 100 - u64::from(index));
        }
        assert_eq!(
            store
                .for_candidate(&wanted.candidate)
                .expect("read")
                .expect("found")
                .id,
            wanted.id
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn for_candidate_rejects_bad_hashes_and_skips_broken_files() {
        let (root, store) = temp_store("candidate-bad");
        for bad in ["", "abc", &"z".repeat(64), &"a".repeat(63), &"a".repeat(65)] {
            assert!(store.for_candidate(bad).expect("read").is_none(), "{bad:?}");
        }
        let wanted = seed(&cand(b'5'), "2026-12-09", "bbbbbbbb");
        put(&store, &wanted, 900);
        let broken = store.root().join(format!(
            "2026-12-09-{}-cccccccc.json",
            &wanted.candidate[..12]
        ));
        fs::write(&broken, "{roto").expect("broken");
        fs::OpenOptions::new()
            .write(true)
            .open(&broken)
            .expect("open")
            .set_modified(SystemTime::now())
            .expect("mtime");
        assert_eq!(
            store
                .for_candidate(&wanted.candidate)
                .expect("read")
                .expect("found")
                .id,
            wanted.id
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_name_outside_the_contract_gives_no_verdict_but_list_keeps_it() {
        let (root, store) = temp_store("renamed");
        let valid = seed(&cand(b'6'), "2026-12-08", "dddddddd");
        put(&store, &valid, 900);
        store.init().expect("init");
        let renamed = store.root().join("2026-12-09-renamed.json");
        let mut odd = seed(&cand(b'7'), "2026-12-09", "eeeeeeee");
        odd.id = "2026-12-09-renamed".to_owned();
        fs::write(&renamed, serde_json::to_string(&odd).expect("json")).expect("write");
        assert_eq!(store.newest().expect("newest").expect("some").id, valid.id);
        assert!(store.for_candidate(&odd.candidate).expect("read").is_none());
        // The CLI reads the directory as it is: the renamed file is listed.
        assert!(store
            .list()
            .expect("list")
            .iter()
            .any(|receipt| receipt.id == "2026-12-09-renamed"));
        // Alone, a renamed file leaves the poll with nothing.
        fs::remove_file(good_store_path(&store, &valid.id)).expect("remove");
        assert!(store.newest().expect("newest").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn for_candidate_parses_at_most_the_cap_of_colliding_prefixes() {
        let (root, store) = temp_store("cap");
        let prefix = "e".repeat(12);
        let wanted = format!("{prefix}{}", "1".repeat(52));
        let wanted_receipt = seed(&wanted, "2026-11-01", "ffffffff");
        put(&store, &wanted_receipt, 900_000);
        for index in 0..MAX_CANDIDATE_FILES {
            let mut decoy = seed(
                &format!("{prefix}{}", "2".repeat(52)),
                "2026-12-09",
                &format!("{index:08x}"),
            );
            decoy.candidate = format!("{prefix}{:052x}", index + 1);
            put(&store, &decoy, 100 - u64::from(index as u32));
        }
        // 21 names share the prefix: the cap reads 20 and the wanted one is the
        // oldest, so it stays out. That is the documented limit, not a bug.
        assert!(store.for_candidate(&wanted).expect("read").is_none());
        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn nested_relative_paths_are_allowed() {
        assert!(ensure_relative(Path::new("crates/harpe-tui/src/main.rs")).is_ok());
        assert!(ensure_relative(Path::new("../secreto")).is_err());
    }
}

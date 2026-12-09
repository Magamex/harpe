//! `GET /api/receipts` and `GET /api/receipts/<id>`: the project's checks
//! receipts, read on demand.
//!
//! The list is bounded: receipts are grouped by the date in their name, only the
//! newest days are scanned (200 files top, the newest day always complete) and
//! the five newest by mtime are parsed. A broken file is skipped and counted,
//! never a failure. The detail is one file, bounded by the same caps the receipt
//! already uses. Nothing here runs a check or writes a file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use harpe_receipts::{CheckResult, Receipt, ReceiptStore};
use serde::Serialize;

pub const LIST_SCHEMA: &str = "harpe-receipts/v1";
pub const DETAIL_SCHEMA: &str = "harpe-receipt/v1";
pub const MAX_ROWS: usize = 5;
/// Windows `stat` costs ~0.35 ms per file: 200 is the measured budget.
pub const MAX_SCAN: usize = 200;
pub const MAX_CHECKS: usize = 20;
pub const MAX_OUTPUT_CHARS: usize = 4_000;
pub const MAX_FINDINGS: usize = 20;
pub const MAX_FINDING_CHARS: usize = 200;
pub const MAX_COMMAND_ARGS: usize = 8;
pub const MAX_COMMAND_CHARS: usize = 120;
pub const MAX_DETAIL_BYTES: usize = 96 * 1024;
pub const MAX_VERDICT_CHARS: usize = 20;
pub const REFRESH: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    pub id: String,
    pub date: String,
    /// Complete SHA-256: the page compares it with the active session candidate.
    pub candidate: String,
    pub verdict: String,
    pub passed: usize,
    pub failed: usize,
    pub checks: usize,
    pub age_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct List {
    pub schema: &'static str,
    pub receipts: Vec<Row>,
    pub truncated: bool,
    pub skipped: usize,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CheckView {
    pub name: String,
    pub command: Vec<String>,
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub findings: Vec<String>,
    pub output: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DetailView {
    pub id: String,
    pub date: String,
    pub candidate: String,
    pub verdict: String,
    pub passed: usize,
    pub failed: usize,
    pub checks: Vec<CheckView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Detail {
    pub schema: &'static str,
    pub receipt: DetailView,
    pub truncated: bool,
}

/// A receipt that cannot be served: only a bad or missing id (404).
#[derive(Debug, PartialEq, Eq)]
pub struct Missing(pub String);

/// `\r` out, C0 controls (but tab and newline) to a space; UTF-8 untouched.
pub fn clean(text: &str) -> String {
    text.chars()
        .filter(|ch| *ch != '\r')
        .map(|ch| {
            if ch.is_control() && ch != '\t' && ch != '\n' {
                ' '
            } else {
                ch
            }
        })
        .collect()
}

fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(max.saturating_sub(1)).collect();
    short.push('…');
    short
}

/// The date a receipt id starts with (`YYYY-MM-DD-`), when it has one.
fn day_of(id: &str) -> Option<&str> {
    let bytes = id.as_bytes();
    if bytes.len() < 11 || bytes[10] != b'-' {
        return None;
    }
    let candidate = &id[..10];
    let shape = candidate.char_indices().all(|(index, ch)| match index {
        4 | 7 => ch == '-',
        _ => ch.is_ascii_digit(),
    });
    shape.then_some(candidate)
}

fn age_ms(modified: Option<SystemTime>, now: SystemTime) -> Option<u64> {
    let modified = modified?;
    let elapsed = now.duration_since(modified).ok()?;
    Some(elapsed.as_millis().min(u128::from(u64::MAX)) as u64)
}

fn summary(id: &str, receipt: &Receipt, age: Option<u64>) -> Row {
    Row {
        id: id.to_owned(),
        date: shorten(&clean(&receipt.date), MAX_VERDICT_CHARS),
        candidate: receipt.candidate.clone(),
        verdict: shorten(&clean(&receipt.verdict), MAX_VERDICT_CHARS),
        passed: receipt.passed,
        failed: receipt.failed,
        checks: receipt.checks.len(),
        age_ms: age,
    }
}

/// Files to consider: the newest days by the name, at most `MAX_SCAN`, with the
/// newest day always complete.
fn newest_files(root: &Path) -> (Vec<(PathBuf, String)>, usize) {
    let mut days: HashMap<String, Vec<(PathBuf, String)>> = HashMap::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return (Vec::new(), 0);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Some(id) = path
            .file_stem()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
        else {
            continue;
        };
        let day = day_of(&id).unwrap_or("0000-00-00").to_owned();
        days.entry(day).or_default().push((path, id));
    }
    let mut names: Vec<String> = days.keys().cloned().collect();
    names.sort();
    names.reverse();
    let mut files = Vec::new();
    for (index, day) in names.iter().enumerate() {
        let mut group = days.remove(day).unwrap_or_default();
        if index > 0 && files.len() + group.len() > MAX_SCAN {
            break;
        }
        files.append(&mut group);
    }
    let total = files.len();
    (files, total)
}

/// The five newest receipts, bounded and cached for 5 s by `Cache`.
pub fn list(dir: &Path, now: SystemTime) -> List {
    let root = dir.join("receipts");
    let (mut files, _) = newest_files(&root);
    if files.is_empty() {
        return List {
            schema: LIST_SCHEMA,
            receipts: Vec::new(),
            truncated: false,
            skipped: 0,
            error: None,
        };
    }
    files.sort_by(|left, right| {
        let left_at = std::fs::metadata(&left.0)
            .and_then(|meta| meta.modified())
            .ok();
        let right_at = std::fs::metadata(&right.0)
            .and_then(|meta| meta.modified())
            .ok();
        right_at.cmp(&left_at).then_with(|| right.1.cmp(&left.1))
    });
    let more = files.len() > MAX_ROWS;
    let mut receipts = Vec::new();
    let mut skipped = 0usize;
    for (path, id) in files {
        if receipts.len() >= MAX_ROWS {
            break;
        }
        let raw = match std::fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        match serde_json::from_str::<Receipt>(&raw) {
            Ok(receipt) => {
                let modified = std::fs::metadata(&path)
                    .and_then(|meta| meta.modified())
                    .ok();
                receipts.push(summary(&id, &receipt, age_ms(modified, now)));
            }
            Err(_) => skipped += 1,
        }
    }
    List {
        schema: LIST_SCHEMA,
        receipts,
        truncated: more,
        skipped,
        error: None,
    }
}

const MAX_ID_CHARS: usize = 128;

/// `[A-Za-z0-9_-]{1,128}`: no paths, no dots, no separators.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().count() <= MAX_ID_CHARS
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

/// One receipt, bounded. An invalid or missing id is `Missing`.
pub fn detail(dir: &Path, id: &str) -> Result<Detail, Missing> {
    if !valid_id(id) {
        return Err(Missing("id de recibo inválido".to_owned()));
    }
    let store = ReceiptStore::new(dir.join("receipts"));
    let receipt = store
        .get(id)
        .map_err(|_| Missing(format!("no hay recibo {id}")))?;
    let mut truncated = false;
    let mut bytes = 0usize;
    let mut checks = Vec::new();
    for check in receipt.checks.iter().take(MAX_CHECKS) {
        let view = check_view(check, &mut truncated);
        bytes += view.output.len()
            + view.name.len()
            + view.findings.iter().map(String::len).sum::<usize>()
            + view.command.iter().map(String::len).sum::<usize>();
        if bytes > MAX_DETAIL_BYTES {
            truncated = true;
            break;
        }
        checks.push(view);
    }
    if receipt.checks.len() > MAX_CHECKS {
        truncated = true;
    }
    let mut detail = Detail {
        schema: DETAIL_SCHEMA,
        receipt: DetailView {
            id: id.to_owned(),
            date: shorten(&clean(&receipt.date), MAX_VERDICT_CHARS),
            candidate: receipt.candidate,
            verdict: shorten(&clean(&receipt.verdict), MAX_VERDICT_CHARS),
            passed: receipt.passed,
            failed: receipt.failed,
            checks,
        },
        truncated,
    };
    // The cap is on the response body, not on the raw fields: keys, quotes and
    // escapes count too. A receipt that does not fit with the per-check caps
    // drops its last checks and says so.
    while !detail.receipt.checks.is_empty()
        && serde_json::to_vec(&detail)
            .map(|body| body.len())
            .unwrap_or(0)
            > MAX_DETAIL_BYTES
    {
        detail.receipt.checks.pop();
        detail.truncated = true;
    }
    Ok(detail)
}

fn check_view(check: &CheckResult, truncated: &mut bool) -> CheckView {
    let output = shorten(&clean(&check.output), MAX_OUTPUT_CHARS);
    if output.chars().count() < clean(&check.output).chars().count() {
        *truncated = true;
    }
    let mut findings = Vec::new();
    for finding in check.findings.iter().take(MAX_FINDINGS) {
        findings.push(shorten(&clean(finding), MAX_FINDING_CHARS));
    }
    if check.findings.len() > MAX_FINDINGS {
        *truncated = true;
    }
    let mut command = Vec::new();
    for arg in check.command.iter().take(MAX_COMMAND_ARGS) {
        command.push(shorten(&clean(arg), MAX_COMMAND_CHARS));
    }
    if check.command.len() > MAX_COMMAND_ARGS {
        *truncated = true;
    }
    CheckView {
        name: shorten(&clean(&check.name), MAX_VERDICT_CHARS),
        command,
        ok: check.ok,
        exit_code: check.exit_code,
        duration_ms: check.duration_ms.min(u128::from(u64::MAX)) as u64,
        findings,
        output,
    }
}

/// The list cache: 5 s, `App.receipts`, own mutex.
#[derive(Default)]
pub struct Cache {
    entry: Option<(Instant, List)>,
    #[cfg(test)]
    pub runs: usize,
}

impl Cache {
    pub fn current(&mut self, dir: &Path, now: Instant, wall: SystemTime) -> List {
        if let Some((at, list)) = &self.entry {
            if now.saturating_duration_since(*at) < REFRESH {
                return list.clone();
            }
        }
        #[cfg(test)]
        {
            self.runs += 1;
        }
        let list = list(dir, wall);
        self.entry = Some((now, list.clone()));
        list
    }
}

pub fn now_wall() -> SystemTime {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|_| SystemTime::now())
        .unwrap_or_else(|_| SystemTime::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harpe-receipts-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(path.join("receipts")).expect("dir");
        path
    }

    fn receipt(id: &str, verdict: &str, passed: usize, failed: usize) -> Receipt {
        Receipt {
            id: id.to_owned(),
            date: id[..10].to_owned(),
            candidate: "a".repeat(64),
            verdict: verdict.to_owned(),
            passed,
            failed,
            checks: vec![CheckResult {
                name: "tests".to_owned(),
                command: vec!["cargo".to_owned(), "test".to_owned()],
                ok: failed == 0,
                exit_code: Some(i32::from(failed > 0)),
                duration_ms: 1_200,
                output: "salida".to_owned(),
                findings: vec!["fallo".to_owned()],
            }],
        }
    }

    fn write(root: &Path, receipt: &Receipt, seconds_old: u64) {
        let path = root.join("receipts").join(format!("{}.json", receipt.id));
        fs::write(&path, serde_json::to_string(receipt).expect("json")).expect("write");
        let when = SystemTime::now() - Duration::from_secs(seconds_old);
        set_mtime(&path, when);
    }

    fn set_mtime(path: &Path, when: SystemTime) {
        let file = fs::OpenOptions::new().write(true).open(path).expect("open");
        file.set_modified(when).expect("mtime");
    }

    #[test]
    fn the_list_takes_the_five_newest_and_says_truncated() {
        let root = dir("list");
        for index in 0..7 {
            let id = format!("2026-12-0{}-abcdef123456-{index}", index + 1);
            write(&root, &receipt(&id, "ok", 1, 0), 700 - index * 60);
        }
        let listing = list(&root, SystemTime::now());
        assert_eq!(listing.receipts.len(), MAX_ROWS);
        assert!(listing.truncated);
        assert_eq!(listing.skipped, 0);
        // Newest first: the smallest age is the last written.
        let ages: Vec<u64> = listing
            .receipts
            .iter()
            .filter_map(|row| row.age_ms)
            .collect();
        let mut sorted = ages.clone();
        sorted.sort();
        assert_eq!(ages, sorted);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_broken_file_is_skipped_and_counted() {
        let root = dir("broken");
        write(&root, &receipt("2026-12-09-aaaaaaaaaaaa-1", "ok", 1, 0), 60);
        write(
            &root,
            &receipt("2026-12-09-bbbbbbbbbbbb-2", "fallo", 0, 1),
            120,
        );
        fs::write(
            root.join("receipts/2026-12-09-cccccccccccc-3.json"),
            "{roto",
        )
        .expect("broken");
        fs::write(root.join("receipts/no-es-un-recibo.txt"), "x").expect("other");
        let listing = list(&root, SystemTime::now());
        assert_eq!(listing.receipts.len(), 2);
        assert_eq!(listing.skipped, 1);
        assert!(listing.receipts.iter().any(|row| row.verdict == "fallo"));
        let missing = list(&root.join("no-existe"), SystemTime::now());
        assert!(missing.receipts.is_empty());
        assert!(missing.error.is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_summary_bounds_the_verdict_and_counts_the_checks() {
        let root = dir("summary");
        let mut odd = receipt("2026-12-09-dddddddddddd-1", &"x".repeat(40), 2, 1);
        odd.verdict = format!("fallo\u{7}{}", "y".repeat(30));
        write(&root, &odd, 30);
        let listing = list(&root, SystemTime::now());
        let row = &listing.receipts[0];
        assert_eq!(row.verdict.chars().count(), MAX_VERDICT_CHARS);
        assert!(!row.verdict.contains('\u{7}'));
        assert_eq!(row.checks, 1);
        assert!(row.age_ms.is_some());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_detail_bounds_the_checks_output_and_findings() {
        let root = dir("detail");
        let mut many = receipt("2026-12-09-eeeeeeeeeeee-1", "fallo", 0, 1);
        many.checks = (0..25)
            .map(|index| CheckResult {
                name: "t".repeat(40),
                command: (0..12).map(|arg| format!("arg{arg}")).collect(),
                ok: index == 0,
                exit_code: Some(1),
                duration_ms: 5,
                output: "z".repeat(10_000),
                findings: (0..30).map(|_| "f".repeat(300)).collect(),
            })
            .collect();
        write(&root, &many, 10);
        let detail = detail(&root, "2026-12-09-eeeeeeeeeeee-1").expect("detail");
        assert!(detail.truncated);
        assert!(detail.receipt.checks.len() <= MAX_CHECKS);
        let check = &detail.receipt.checks[0];
        assert_eq!(check.output.chars().count(), MAX_OUTPUT_CHARS);
        assert_eq!(check.findings.len(), MAX_FINDINGS);
        assert_eq!(check.findings[0].chars().count(), MAX_FINDING_CHARS);
        assert_eq!(check.command.len(), MAX_COMMAND_ARGS);
        assert_eq!(check.name.chars().count(), MAX_VERDICT_CHARS);
        let body = serde_json::to_string(&detail).expect("json");
        // The contract is the response body, not the raw fields.
        assert!(body.len() <= MAX_DETAIL_BYTES, "{}", body.len());
        assert!(detail.truncated);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ids_are_validated_before_touching_the_disk() {
        for bad in ["", "../x", "a/b", "a.b", "x".repeat(129).as_str(), "a b"] {
            assert!(!valid_id(bad), "{bad:?}");
        }
        for good in ["2026-12-09-abcdef123456-1a2b3c4d", "a", &"x".repeat(128)] {
            assert!(valid_id(good), "{good:?}");
        }
        let root = dir("ids");
        assert_eq!(
            detail(&root, "../x"),
            Err(Missing("id de recibo inválido".to_owned()))
        );
        assert!(detail(&root, "2026-12-09-aaaaaaaaaaaa-1").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_cache_keeps_the_list_inside_the_ttl() {
        let root = dir("cache");
        write(&root, &receipt("2026-12-09-ffffffffffff-1", "ok", 1, 0), 5);
        let mut cache = Cache::default();
        let now = Instant::now();
        let wall = SystemTime::now();
        let first = cache.current(&root, now, wall);
        write(
            &root,
            &receipt("2026-12-09-ffffffffffff-2", "fallo", 0, 1),
            1,
        );
        let second = cache.current(&root, now + Duration::from_secs(1), wall);
        assert_eq!(first, second);
        assert_eq!(cache.runs, 1);
        let _ = cache.current(&root, now + REFRESH + Duration::from_secs(1), wall);
        assert_eq!(cache.runs, 2);
        let _ = fs::remove_dir_all(&root);
    }
}

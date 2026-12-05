//! Browser evidence: one bounded JSON per check, an optional PNG beside it.
//!
//! The JSON never stores cookies, headers, bodies, query strings or fragments.
//! A check writes its own file under `.harpe/evidence/browser/`; there is no
//! backup because the timestamp plus an id8 already makes the name unique.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const SCHEMA: &str = "harpe-evidence-browser/v1";
pub const MAX_JSON: usize = 64 * 1024;
pub const MAX_CONSOLE: usize = 50;
pub const MAX_NETWORK: usize = 50;
pub const MAX_TEXT: usize = 200;
pub const MAX_PNG: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Viewport {
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserInfo {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRow {
    pub kind: String,
    pub value: String,
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleRow {
    #[serde(rename = "type")]
    pub kind: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkRow {
    pub method: String,
    pub status: u16,
    pub host: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub schema: String,
    pub at: String,
    pub url: String,
    pub final_url: String,
    pub title: String,
    pub viewport: Viewport,
    pub browser: BrowserInfo,
    #[serde(default)]
    pub candidate: Option<String>,
    #[serde(default)]
    pub stale: bool,
    pub ok: bool,
    pub duration_ms: u64,
    #[serde(default)]
    pub checks: Vec<CheckRow>,
    #[serde(default)]
    pub console: Vec<ConsoleRow>,
    #[serde(default)]
    pub network: Vec<NetworkRow>,
    #[serde(default)]
    pub screenshot: Option<String>,
    #[serde(default)]
    pub ignored_console: bool,
    #[serde(default)]
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub json: PathBuf,
    pub png: Option<PathBuf>,
    pub evidence: Evidence,
}

/// A file read by `browser list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub path: PathBuf,
    pub evidence: Evidence,
}

/// Read-only row for `/api/browser` and `/browser`: no console/network bodies
/// and no PNG bytes, only what a person needs to find the check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub file: String,
    pub at: String,
    pub host: String,
    pub title: String,
    pub viewport: Viewport,
    pub ok: bool,
    pub candidate: Option<String>,
    pub stale: bool,
    pub screenshot: Option<String>,
    pub problems: Vec<String>,
}

pub fn now_parts() -> (String, String) {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    let (hour, minute, second) = (rest / 3_600, (rest % 3_600) / 60, rest % 60);
    (
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"),
        format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}"),
    )
}

/// Howard Hinnant's days-to-civil algorithm, valid for the whole epoch range
/// this CLI produces.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (year + i64::from(month <= 2), month, day)
}

impl Evidence {
    /// Serialize with the caps applied. Console/network are already capped by
    /// the collector; this is the final byte guard.
    pub fn bounded_json(&mut self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec(self).unwrap_or_default();
        if bytes.len() > MAX_JSON {
            self.console.clear();
            self.network.clear();
            self.problems.push("evidencia truncada a 64 KB".to_owned());
            bytes = serde_json::to_vec(self).unwrap_or_default();
        }
        bytes
    }

    /// Write the JSON and, when present and small enough, the PNG beside it.
    /// Both writes use `tmp` + `rename`; no backup is kept.
    pub fn write(mut self, dir: &Path, repo: &Path, png: Option<&[u8]>) -> Result<Written, String> {
        let root = dir.join("evidence").join("browser");
        let (_, stamp) = now_parts();
        let id8: String = uuid::Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .take(8)
            .collect();
        let stem = format!("{stamp}-{id8}");
        if let Some(bytes) = png {
            if bytes.len() > MAX_PNG {
                self.problems
                    .push("screenshot omitido: supera 2 MB".to_owned());
            } else {
                self.screenshot = Some(format!("{stem}.png"));
            }
        }
        let json_path = root.join(format!("{stem}.json"));
        harpe_guard::require_safe(repo, &json_path, false)
            .map_err(|error| format!("evidencia fuera del proyecto: {error:#}"))?;
        fs::create_dir_all(&root).map_err(|error| format!("crear evidencia: {error}"))?;

        let mut png_path = None;
        if let Some(bytes) = png {
            if self.screenshot.is_some() {
                let path = root.join(format!("{stem}.png"));
                write_atomic(&path, bytes)?;
                png_path = Some(path);
            }
        }
        let bytes = self.bounded_json();
        write_atomic(&json_path, &bytes)?;
        Ok(Written {
            json: json_path,
            png: png_path,
            evidence: self,
        })
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("evidencia");
    let temporary = path.with_file_name(format!(".{name}.tmp"));
    fs::write(&temporary, bytes).map_err(|error| format!("escribir evidencia: {error}"))?;
    if fs::rename(&temporary, path).is_err() {
        let _ = fs::remove_file(&temporary);
        return Err("publicar evidencia".to_owned());
    }
    Ok(())
}

/// Seconds since the Unix epoch for the evidence timestamp
/// (`YYYY-MM-DDTHH:MM:SSZ`). `None` for anything else.
pub fn at_epoch_secs(at: &str) -> Option<u64> {
    if at.len() != 20 || !at.ends_with('Z') {
        return None;
    }
    let year: i64 = at.get(0..4)?.parse().ok()?;
    let month: u32 = at.get(5..7)?.parse().ok()?;
    let day: u32 = at.get(8..10)?.parse().ok()?;
    let hour: u64 = at.get(11..13)?.parse().ok()?;
    let minute: u64 = at.get(14..16)?.parse().ok()?;
    let second: u64 = at.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some((days * 86_400 + (hour * 3_600 + minute * 60 + second) as i64) as u64)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = i64::from(if month > 2 { month - 3 } else { month + 9 });
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn age_label(seconds: u64) -> String {
    if seconds < 60 {
        "ahora".to_owned()
    } else if seconds < 3_600 {
        format!("hace {}m", seconds / 60)
    } else if seconds < 86_400 {
        format!("hace {}h", seconds / 3_600)
    } else {
        format!("hace {}d", seconds / 86_400)
    }
}

/// Read every valid evidence file, newest first. Invalid files are skipped and
/// reported by path only, so one broken file cannot hide the rest.
pub fn list(dir: &Path) -> (Vec<Listed>, Vec<String>) {
    let root = dir.join("evidence").join("browser");
    let mut listed = Vec::new();
    let mut warnings = Vec::new();
    let Ok(entries) = fs::read_dir(&root) else {
        return (listed, warnings);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("?")
            .to_owned();
        let Ok(text) = fs::read_to_string(&path) else {
            warnings.push(format!("{name}: no se pudo leer"));
            continue;
        };
        match serde_json::from_str::<Evidence>(&text) {
            Ok(evidence) if evidence.schema == SCHEMA => listed.push(Listed { path, evidence }),
            Ok(_) => warnings.push(format!("{name}: schema distinto")),
            Err(_) => warnings.push(format!("{name}: JSON inválido")),
        }
    }
    listed.sort_by(|left, right| {
        right
            .evidence
            .at
            .cmp(&left.evidence.at)
            .then_with(|| right.path.cmp(&left.path))
    });
    (listed, warnings)
}

/// Compact rows for the cockpit and `/browser`. The PNG is never read.
pub fn summaries(dir: &Path) -> (Vec<Summary>, Vec<String>) {
    let (listed, warnings) = list(dir);
    let rows = listed
        .into_iter()
        .map(|item| {
            let host = super::sanitize_network(&item.evidence.url).0;
            Summary {
                file: item
                    .path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("?")
                    .to_owned(),
                at: item.evidence.at,
                host,
                title: item.evidence.title,
                viewport: item.evidence.viewport,
                ok: item.evidence.ok,
                candidate: item.evidence.candidate,
                stale: item.evidence.stale,
                screenshot: item.evidence.screenshot,
                problems: item.evidence.problems,
            }
        })
        .collect();
    (rows, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_are_utc_and_compact() {
        let (iso, compact) = now_parts();
        assert!(iso.ends_with('Z'), "{iso}");
        assert_eq!(iso.len(), 20);
        assert_eq!(compact.len(), 15);
        assert_eq!(&iso[0..4], &compact[0..4]);
    }

    #[test]
    fn a_civil_date_is_stable() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
    }

    #[test]
    fn evidence_timestamps_and_ages_are_parsed() {
        assert_eq!(at_epoch_secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(at_epoch_secs("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        assert_eq!(at_epoch_secs("2026-12-05"), None);
        assert_eq!(age_label(59), "ahora");
        assert_eq!(age_label(180), "hace 3m");
        assert_eq!(age_label(7_200), "hace 2h");
        assert_eq!(age_label(172_800), "hace 2d");
    }

    #[test]
    fn an_oversized_document_is_bounded() {
        let row = ConsoleRow {
            kind: "error".to_owned(),
            text: "x".repeat(MAX_TEXT),
        };
        let net = NetworkRow {
            method: "GET".to_owned(),
            status: 200,
            host: "h".repeat(120),
            path: "/".to_owned() + &"p".repeat(150),
        };
        let mut evidence = Evidence {
            schema: SCHEMA.to_owned(),
            at: "2026-12-05T10:00:00Z".to_owned(),
            url: "http://127.0.0.1/".to_owned(),
            final_url: "http://127.0.0.1/".to_owned(),
            title: String::new(),
            viewport: Viewport { w: 1280, h: 800 },
            browser: BrowserInfo {
                name: "msedge".to_owned(),
                version: "1".to_owned(),
            },
            candidate: None,
            stale: false,
            ok: true,
            duration_ms: 1,
            checks: Vec::new(),
            console: vec![row; 300],
            network: vec![net; 300],
            screenshot: None,
            ignored_console: false,
            problems: Vec::new(),
        };
        let bytes = evidence.bounded_json();
        assert!(bytes.len() <= MAX_JSON, "{}", bytes.len());
        assert!(evidence.console.is_empty());
        assert!(evidence.network.is_empty());
        assert!(evidence
            .problems
            .iter()
            .any(|problem| problem.contains("64 KB")));
    }
}

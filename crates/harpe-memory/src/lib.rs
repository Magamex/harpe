//! Project memory stored as plain, hand-editable Markdown files.
//!
//! This is the first slice of Harpe's own workflow (base document, section 5):
//! decisions, conventions and learnings live in the repo as small files with a
//! motive and a date. There is no index, no database and no global config. A
//! person can edit any entry with a text editor and the CLI sees the change.
//!
//! The secret check is a conservative heuristic, not a guarantee: it rejects
//! common assignment shapes and token prefixes before writing anything.

pub mod inject;
mod store;

pub use store::{MemoryStore, SearchHit};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Maximum characters in a title; entries stay small enough to scan by hand.
pub const MAX_TITLE: usize = 120;
/// Maximum characters in the one-line motive.
pub const MAX_WHY: usize = 400;
/// Maximum bytes in the Markdown body.
pub const MAX_BODY: usize = 8_000;
/// Maximum number of tags.
pub const MAX_TAGS: usize = 8;
/// Maximum characters in one tag.
pub const MAX_TAG: usize = 32;
/// Entry kinds accepted by the CLI and the parser.
pub const KINDS: [&str; 4] = ["decision", "convention", "learning", "note"];

/// One memory entry. `id` is the file name without `.md` and never changes,
/// even when a person edits the title by hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub date: String,
    pub why: String,
    pub tags: Vec<String>,
    pub body: String,
}

impl MemoryEntry {
    /// Render the exact on-disk format: heading, four metadata lines, body.
    pub fn to_markdown(&self) -> String {
        let tags = if self.tags.is_empty() {
            String::new()
        } else {
            self.tags.join(", ")
        };
        format!(
            "# {}\n\n- fecha: {}\n- tipo: {}\n- motivo: {}\n- etiquetas: {}\n\n{}",
            self.title, self.date, self.kind, self.why, tags, self.body
        )
    }

    fn parse(id: &str, raw: &str) -> Result<Self> {
        // PowerShell 5.1 writes a UTF-8 BOM with `Set-Content -Encoding UTF8`.
        // Accept it so a hand edit with the default Windows editor keeps working.
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let mut lines = raw.lines();
        let title = lines
            .next()
            .context("empty memory entry")?
            .strip_prefix("# ")
            .context("memory entry must start with '# <title>'")?
            .trim()
            .to_owned();

        let mut kind = "note".to_owned();
        let mut date = String::new();
        let mut why = String::new();
        let mut tags = Vec::new();
        let mut body_lines: Vec<String> = Vec::new();
        let mut in_body = false;

        for line in lines {
            if !in_body {
                if line.trim().is_empty() {
                    continue;
                }
                if let Some(value) = line.strip_prefix("- fecha:") {
                    date = value.trim().to_owned();
                    continue;
                }
                if let Some(value) = line.strip_prefix("- tipo:") {
                    kind = value.trim().to_owned();
                    continue;
                }
                if let Some(value) = line.strip_prefix("- motivo:") {
                    why = value.trim().to_owned();
                    continue;
                }
                if let Some(value) = line.strip_prefix("- etiquetas:") {
                    tags = value
                        .split(',')
                        .map(str::trim)
                        .filter(|tag| !tag.is_empty())
                        .map(str::to_owned)
                        .collect();
                    continue;
                }
                in_body = true;
            }
            body_lines.push(line.to_owned());
        }

        while body_lines
            .first()
            .is_some_and(|line| line.trim().is_empty())
        {
            body_lines.remove(0);
        }
        while body_lines.last().is_some_and(|line| line.trim().is_empty()) {
            body_lines.pop();
        }

        Ok(Self {
            id: id.to_owned(),
            title,
            kind,
            date,
            why,
            tags,
            body: body_lines.join("\n"),
        })
    }

    fn excerpt(&self) -> String {
        let collapsed = self.body.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut short: String = collapsed.chars().take(160).collect();
        if collapsed.chars().count() > 160 {
            short.push_str("...");
        }
        short
    }
}

/// Input for a new entry. The clock is injected so the date logic is testable.
#[derive(Debug, Clone)]
pub struct AddRequest {
    pub title: String,
    pub kind: String,
    pub why: String,
    pub tags: Vec<String>,
    pub body: String,
    pub now: SystemTime,
}

impl AddRequest {
    fn validate(&self) -> Result<()> {
        if self.title.trim().is_empty() {
            bail!("title is empty");
        }
        if self.title.chars().count() > MAX_TITLE {
            bail!("title exceeds {MAX_TITLE} characters");
        }
        if self.why.trim().is_empty() {
            bail!("a motive is required");
        }
        if self.why.chars().count() > MAX_WHY {
            bail!("motive exceeds {MAX_WHY} characters");
        }
        if self.body.len() > MAX_BODY {
            bail!("body exceeds {MAX_BODY} bytes");
        }
        if self.tags.len() > MAX_TAGS {
            bail!("at most {MAX_TAGS} tags are allowed");
        }
        if self
            .tags
            .iter()
            .any(|tag| tag.chars().count() > MAX_TAG || tag.trim().is_empty())
        {
            bail!("invalid tag");
        }
        if !KINDS.contains(&self.kind.as_str()) {
            bail!("kind must be one of {}", KINDS.join(", "));
        }
        let combined = format!(
            "{}\n{}\n{}\n{}",
            self.title,
            self.why,
            self.tags.join("\n"),
            self.body
        );
        if contains_secret(&combined) {
            bail!("refusing to store a likely secret; redact the entry");
        }
        Ok(())
    }
}

/// UTC calendar date without pulling a date crate into the workspace.
pub fn date_utc(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs() as i64;
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    format!("{year:04}-{month:02}-{day:02}")
}

/// Howard Hinnant's civil-from-days conversion, valid for the whole i64 range.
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

/// Conservative check applied before writing. It catches common key/value
/// assignments, private-key blocks and well-known token prefixes. A false
/// positive is preferred over storing a credential; a false negative is why
/// entries remain versionable and easy to audit by hand.
/// Stronger heuristic used by saved commands: besides the line-start check,
/// every `key=value`/`key: value` pair is examined anywhere in the text. The key
/// is the identifier immediately before the separator; `Bearer` is unwrapped.
/// References (`$VAR`, `${VAR}`, `%VAR%`, `{VAR}`, `$(...)`) are not values.
pub fn contains_secret_anywhere(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("-----begin ") && lower.contains("private key-----") {
        return true;
    }
    if ["sk-", "ghp_", "github_pat_", "xoxb-", "akia"]
        .iter()
        .any(|prefix| lower.contains(prefix))
    {
        return true;
    }
    for (index, separator) in text.char_indices() {
        if separator != '=' && separator != ':' {
            continue;
        }
        let before = text[..index].trim_end();
        let mut start = before.len();
        for (offset, character) in before.char_indices().rev() {
            if character.is_ascii_alphanumeric() || character == '_' || character == '-' {
                start = offset;
                if before.len() - start >= 40 {
                    break;
                }
            } else {
                break;
            }
        }
        let key = &before[start..];
        if key.is_empty() || !is_secret_key(key) {
            continue;
        }
        let mut after = text[index + 1..].trim_start();
        if after.to_ascii_lowercase().starts_with("bearer ") {
            after = after[7..].trim_start();
        }
        if after.is_empty() {
            continue;
        }
        let candidate = take_value(after);
        if candidate.is_empty() || is_reference(candidate) {
            continue;
        }
        if is_secret_value(candidate) {
            return true;
        }
    }
    false
}

fn take_value(text: &str) -> &str {
    let end = text
        .find(|c: char| {
            c.is_whitespace() || matches!(c, '"' | '\'' | ';' | ',' | '&' | '|' | ')' | '}')
        })
        .unwrap_or(text.len());
    // `end` is a byte index from `find`, so it is a boundary; the 200-byte cap
    // may not be, especially with multibyte characters.
    let mut cut = end.min(200);
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    &text[..cut]
}

fn is_reference(value: &str) -> bool {
    let value = value.trim();
    value.starts_with('$')
        || (value.starts_with('%') && value.ends_with('%'))
        || (value.starts_with('{') && value.ends_with('}'))
}

/// Existing line-start heuristic, unchanged for current callers.
pub fn contains_secret(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("-----begin ") && lower.contains("private key-----") {
        return true;
    }
    if ["sk-", "ghp_", "github_pat_", "xoxb-", "akia"]
        .iter()
        .any(|p| lower.contains(p))
    {
        return true;
    }
    for line in lower.lines() {
        let Some((key, value)) = line.split_once('=').or_else(|| line.split_once(':')) else {
            continue;
        };
        if is_secret_key(key) && is_secret_value(value) {
            return true;
        }
    }
    false
}

fn is_secret_key(raw: &str) -> bool {
    let key = raw.trim().to_ascii_lowercase();
    let key = key
        .strip_prefix("export ")
        .or_else(|| key.strip_prefix("set "))
        .unwrap_or(&key);
    let normalized: String = key
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    const KEYS: [&str; 9] = [
        "api_key",
        "apikey",
        "secret",
        "password",
        "passwd",
        "token",
        "authorization",
        "access_key",
        "private_key",
    ];
    KEYS.iter()
        .any(|known| normalized == *known || normalized.ends_with(&format!("_{known}")))
}

fn is_secret_value(raw: &str) -> bool {
    let value = raw.trim().trim_matches(|c| c == '"' || c == '\'').trim();
    if value.chars().count() < 4 {
        return false;
    }
    let placeholders = [
        "...", "<...>", "example", "redacted", "none", "todo", "xxxx",
    ];
    !placeholders
        .iter()
        .any(|placeholder| value.eq_ignore_ascii_case(placeholder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_roundtrip_preserves_hand_edited_fields() {
        let entry = MemoryEntry {
            id: "20261126-ejemplo-1234".to_owned(),
            title: "Título con acento".to_owned(),
            kind: "learning".to_owned(),
            date: "2026-11-26".to_owned(),
            why: "no re-explicar decisiones".to_owned(),
            tags: vec!["flujo".to_owned()],
            body: "Primera línea.\n\nSegunda línea.".to_owned(),
        };
        let parsed = MemoryEntry::parse(&entry.id, &entry.to_markdown()).unwrap();
        assert_eq!(parsed, entry);
    }

    #[test]
    fn markdown_roundtrip_accepts_a_utf8_bom() {
        let entry = MemoryEntry {
            id: "20261126-ejemplo-1234".to_owned(),
            title: "Sysinfo elegido".to_owned(),
            kind: "decision".to_owned(),
            date: "2026-11-26".to_owned(),
            why: "medir el árbol".to_owned(),
            tags: vec!["rust".to_owned()],
            body: "Cuerpo.".to_owned(),
        };
        let mut raw = String::from("\u{feff}");
        raw.push_str(&entry.to_markdown());
        let parsed = MemoryEntry::parse(&entry.id, &raw).unwrap();
        assert_eq!(parsed, entry);
    }

    #[test]
    fn secret_heuristic_allows_prose_but_rejects_assignments() {
        assert!(!contains_secret("No guardar secretos: usa un gestor."));
        assert!(contains_secret("API_KEY=abc123"));
        assert!(contains_secret("export OPENAI_API_KEY = abc123"));
        assert!(contains_secret("token: REDACTED_VALUE"));
        assert!(!contains_secret("token: redacted"));
    }

    #[test]
    fn contains_secret_anywhere_scans_every_assignment_and_reference() {
        assert!(contains_secret_anywhere("echo API_KEY=abc123"));
        assert!(contains_secret_anywhere("v=sk-abc123"));
        assert!(contains_secret_anywhere("Authorization: Bearer abc123"));
        assert!(!contains_secret_anywhere("Authorization: Bearer $TOKEN"));
        assert!(!contains_secret_anywhere("v=${SECRET}"));
        assert!(!contains_secret_anywhere("v=%SECRET%"));
        assert!(!contains_secret_anywhere("v={SECRET}"));
        assert!(!contains_secret_anywhere("v=$(cat secreto)"));
        assert!(!contains_secret_anywhere("echo hola"));
        assert!(contains_secret_anywhere("API_KEY=abc123"));
        assert!(contains_secret_anywhere(&format!(
            "password={}",
            "€".repeat(120)
        )));
        assert!(!contains_secret_anywhere(&"ñ".repeat(500)));
    }
}

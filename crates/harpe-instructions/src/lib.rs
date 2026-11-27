//! Hand-editable project instructions and a delimited block for the agent's
//! instruction file.
//!
//! The library never writes an agent's file: it produces text, checks ownership
//! marks and computes a hash so a human edit inside Harpe's block is never
//! overwritten silently. OpenCode V2 is the only agent with a verified default
//! target (`AGENTS.md`); everything else needs an explicit `--file`.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{bail, Context, Result};
use harpe_memory::{contains_secret, date_utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Maximum characters kept from the whole digest.
pub const MAX_DIGEST_CHARS: usize = 2_000;
/// Maximum characters accepted in one hand-editable entry.
pub const MAX_ENTRY_CHARS: usize = 2_000;
/// Explicit truncation marker, counted inside the limit.
const TRUNCATED: &str = "...(truncado)";

const START_PREFIX: &str = "<!-- harpe:instructions:start ";
const START_SUFFIX: &str = " -->";
const END_MARK: &str = "<!-- harpe:instructions:end -->";

/// One instruction entry, stored as a single Markdown file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instruction {
    pub id: String,
    pub title: String,
    pub date: String,
    pub why: String,
    pub contexts: Vec<String>,
    pub body: String,
}

impl Instruction {
    /// Plain Markdown, readable and editable without any tool.
    pub fn to_markdown(&self) -> String {
        format!(
            "# {}\n\n- fecha: {}\n- motivo: {}\n- contextos: {}\n\n{}\n",
            self.title,
            self.date,
            self.why,
            self.contexts.join(", "),
            self.body.trim()
        )
    }

    fn parse(id: &str, raw: &str) -> Result<Self> {
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let mut lines = raw.lines();
        let title = lines
            .next()
            .context("empty instruction document")?
            .strip_prefix("# ")
            .context("instruction must start with '# <title>'")?
            .trim()
            .to_owned();
        let mut date = String::new();
        let mut why = String::new();
        let mut contexts = Vec::new();
        let mut body = Vec::new();
        let mut in_body = false;
        for line in lines {
            let trimmed = line.trim();
            if !in_body {
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(value) = trimmed.strip_prefix("- fecha:") {
                    date = value.trim().to_owned();
                } else if let Some(value) = trimmed.strip_prefix("- motivo:") {
                    why = value.trim().to_owned();
                } else if let Some(value) = trimmed.strip_prefix("- contextos:") {
                    contexts = value
                        .split(',')
                        .map(|item| item.trim().to_owned())
                        .filter(|item| !item.is_empty())
                        .collect();
                } else {
                    in_body = true;
                    body.push(trimmed.to_owned());
                }
            } else {
                body.push(trimmed.to_owned());
            }
        }
        while body.first().is_some_and(|line| line.is_empty()) {
            body.remove(0);
        }
        while body.last().is_some_and(|line| line.is_empty()) {
            body.pop();
        }
        Ok(Self {
            id: id.to_owned(),
            title,
            date,
            why,
            contexts,
            body: body.join("\n"),
        })
    }
}

/// Input for a new entry. `contexts` decides where the entry is loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddRequest {
    pub title: String,
    pub why: String,
    pub contexts: Vec<String>,
    pub body: String,
}

/// A directory of plain Markdown entries. No index and no global state.
#[derive(Debug, Clone)]
pub struct InstructionStore {
    root: PathBuf,
}

impl InstructionStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn init(&self) -> Result<PathBuf> {
        fs::create_dir_all(&self.root)
            .with_context(|| format!("create {}", self.root.display()))?;
        let keep = self.root.join(".gitkeep");
        if !keep.exists() {
            fs::write(&keep, "").with_context(|| format!("write {}", keep.display()))?;
        }
        Ok(self.root.clone())
    }

    pub fn add(&self, request: &AddRequest) -> Result<Instruction> {
        let title = request.title.trim();
        if title.is_empty() || title.chars().count() > 120 {
            bail!("a title needs 1 to 120 characters");
        }
        if request.why.trim().is_empty() {
            bail!("an instruction needs a motive (why it exists)");
        }
        if request.contexts.is_empty() {
            bail!("an instruction needs at least one context");
        }
        if request.body.trim().is_empty() || request.body.chars().count() > MAX_ENTRY_CHARS {
            bail!("an instruction body needs 1 to {MAX_ENTRY_CHARS} characters");
        }
        if contains_secret(&format!("{title}\n{}\n{}", request.why, request.body)) {
            bail!("secret-like text is not stored; edit the file by hand if it is not a secret");
        }
        self.init()?;
        let now = SystemTime::now();
        let id = format!(
            "{}-{}-{}",
            date_utc(now).replace('-', ""),
            slug(title),
            Uuid::new_v4()
                .to_string()
                .chars()
                .take(8)
                .collect::<String>()
        );
        let entry = Instruction {
            id: id.clone(),
            title: title.to_owned(),
            date: date_utc(now),
            why: request.why.trim().to_owned(),
            contexts: request
                .contexts
                .iter()
                .map(|item| item.trim().to_owned())
                .filter(|item| !item.is_empty())
                .collect(),
            body: request.body.trim().to_owned(),
        };
        let path = self.path(&id)?;
        let temporary = self.root.join(format!(".{id}.tmp"));
        fs::write(&temporary, entry.to_markdown())
            .with_context(|| format!("write {}", temporary.display()))?;
        if let Err(error) = fs::rename(&temporary, &path) {
            let _ = fs::remove_file(&temporary);
            return Err(error).with_context(|| format!("publish {}", path.display()));
        }
        Ok(entry)
    }

    pub fn list(&self) -> Result<Vec<Instruction>> {
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        let mut paths = Vec::new();
        for item in
            fs::read_dir(&self.root).with_context(|| format!("read {}", self.root.display()))?
        {
            let path = item?.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("md") && path.is_file() {
                paths.push(path);
            }
        }
        paths.sort_by(|a, b| b.cmp(a));
        let mut entries = Vec::new();
        for path in paths {
            let id = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .context("invalid instruction file name")?;
            validate_id(id)?;
            let raw =
                fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
            entries.push(Instruction::parse(id, &raw)?);
        }
        Ok(entries)
    }

    pub fn get(&self, id: &str) -> Result<Instruction> {
        let path = self.path(id)?;
        let raw = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        Instruction::parse(id, &raw)
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        validate_id(id)?;
        Ok(self.root.join(format!("{id}.md")))
    }
}

fn validate_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .chars()
            .all(|char| char.is_ascii_alphanumeric() || char == '-' || char == '_')
    {
        bail!("invalid instruction id");
    }
    Ok(())
}

fn slug(title: &str) -> String {
    let mut slug = String::new();
    let mut dashed = false;
    for char in title.to_lowercase().chars() {
        if char.is_ascii_alphanumeric() {
            let _ = write!(slug, "{char}");
            dashed = false;
        } else if !dashed {
            slug.push('-');
            dashed = true;
        }
    }
    let slug = slug.trim_matches('-').chars().take(40).collect::<String>();
    if slug.is_empty() {
        "instruccion".to_owned()
    } else {
        slug
    }
}

/// SHA-256 shortened to twelve hex characters, used as a content seal.
pub fn hash_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hex(hasher.finalize()).chars().take(12).collect()
}

fn hex(bytes: impl AsRef<[u8]>) -> String {
    let mut text = String::with_capacity(bytes.as_ref().len() * 2);
    for byte in bytes.as_ref() {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// Select entries for `context` (plus `general`) and produce bounded Markdown.
pub fn digest(entries: &[Instruction], context: &str, max: usize) -> String {
    let mut selected: Vec<&Instruction> = entries
        .iter()
        .filter(|entry| {
            entry
                .contexts
                .iter()
                .any(|item| item == "general" || item == context)
        })
        .collect();
    selected.sort_by(|a, b| b.id.cmp(&a.id));
    let mut text = String::new();
    for entry in selected {
        let _ = writeln!(text, "- **{}** ({})", entry.title, entry.why);
        let _ = writeln!(text, "{}", entry.body.trim());
    }
    if text.chars().count() <= max {
        return text;
    }
    let keep = max.saturating_sub(TRUNCATED.chars().count());
    let mut bounded: String = text.chars().take(keep).collect();
    bounded.push_str(TRUNCATED);
    bounded
}

/// Wrap a digest in a self-checking, owned block.
pub fn render_block(digest_text: &str, context: &str) -> String {
    let body =
        format!("## Harpe — instrucciones de proyecto (contexto: {context})\n\n{digest_text}\n");
    format!("{START_PREFIX}{} -->\n{body}{END_MARK}\n", hash_text(&body))
}

/// Verify that a block's seal still matches its contents.
pub fn check_block(block: &str) -> Result<()> {
    let (declared, body) = split_block(block)?;
    if hash_text(body) == declared {
        Ok(())
    } else {
        bail!("el bloque de Harpe fue editado a mano; usa --force para reemplazarlo")
    }
}

fn split_block(block: &str) -> Result<(&str, &str)> {
    let start = block
        .find(START_PREFIX)
        .context("bloque de Harpe no encontrado")?;
    let after = &block[start + START_PREFIX.len()..];
    let end_marker = after
        .find(START_SUFFIX)
        .context("marca de inicio incompleta")?;
    let declared = &after[..end_marker];
    let after_start = &after[end_marker + START_SUFFIX.len()..];
    let after_start = after_start.strip_prefix('\n').unwrap_or(after_start);
    let end = after_start
        .find(END_MARK)
        .context("marca de fin no encontrada; el bloque está inconcluso")?;
    Ok((declared, &after_start[..end]))
}

/// A delimited start marker owned by another tool (e.g. Gentle-AI) blocks a
/// write. A stray comment such as `<!-- TODO: revisar -->` is not a block.
pub fn detect_foreign_block(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim_start();
        let Some(rest) = line.strip_prefix("<!--") else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_suffix("-->") else {
            continue;
        };
        let Some((owner, detail)) = rest.trim().split_once(':') else {
            continue;
        };
        let owner = owner.trim();
        if owner == "harpe"
            || owner.is_empty()
            || !owner
                .chars()
                .all(|char| char.is_ascii_alphanumeric() || char == '-' || char == '_')
        {
            continue;
        }
        if detail.trim().to_ascii_lowercase().contains("start") {
            return Some(owner.to_owned());
        }
    }
    None
}

/// Replace only Harpe's block. Adding a block to an unmarked file touches no
/// existing text; `force` is only needed to replace a block edited by hand.
/// Incomplete marks are rejected rather than repaired. A foreign block is
/// never touched, not even with `force`.
pub fn apply_block(existing: &str, block: &str, force: bool) -> Result<String> {
    if let Some(owner) = detect_foreign_block(existing) {
        bail!("el archivo tiene un bloque de '{owner}'; no se lo va a pisar");
    }
    let new = block.trim_end_matches('\n');
    let start = existing.find(START_PREFIX);
    let end = existing.find(END_MARK);
    match (start, end) {
        (Some(start), Some(end)) => {
            if end < start {
                bail!("marca de fin antes de la de inicio");
            }
            let block_end = end + END_MARK.len();
            let old = &existing[start..block_end];
            if !force {
                check_block(old)?;
            }
            let mut result = String::with_capacity(existing.len() - old.len() + new.len());
            result.push_str(&existing[..start]);
            result.push_str(new);
            result.push_str(&existing[block_end..]);
            Ok(result)
        }
        (Some(_), None) => bail!("bloque de Harpe inconcluso; no se va a reparar solo"),
        // Appending to a file with no Harpe marks does not overwrite anyone's
        // text, so it needs no force. Force is only for replacing a hand edit.
        (None, None) => {
            let mut result = existing.trim_end_matches('\n').to_owned();
            result.push_str("\n\n");
            result.push_str(new);
            result.push('\n');
            Ok(result)
        }
        (None, Some(_)) => bail!("marca de fin sin inicio; no se va a reparar solo"),
    }
}

/// OpenCode V2 reads `AGENTS.md` from the project root (verified). Other
/// agents have no verified convention, so the caller must name the file.
pub fn resolve_target(agent: &str, file: Option<&Path>) -> Result<PathBuf> {
    if let Some(file) = file {
        return Ok(file.to_path_buf());
    }
    match agent {
        "opencode" => Ok(PathBuf::from("AGENTS.md")),
        other => bail!(
            "la convención de instrucciones de '{other}' no está verificada; pasa --file <ruta>"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_is_lowercase_and_short() {
        assert_eq!(hash_text("abc").len(), 12);
        assert!(hash_text("abc")
            .chars()
            .all(|char| char.is_ascii_hexdigit() && !char.is_ascii_uppercase()));
    }

    #[test]
    fn general_entries_are_always_loaded() {
        let entry = Instruction {
            id: "20261126-general-x".to_owned(),
            title: "General".to_owned(),
            date: "2026-11-26".to_owned(),
            why: "Aplica siempre".to_owned(),
            contexts: vec!["general".to_owned()],
            body: "Regla general.".to_owned(),
        };
        assert!(digest(&[entry], "rust", MAX_DIGEST_CHARS).contains("Regla general."));
    }
}

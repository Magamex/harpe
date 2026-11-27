//! File-backed storage: one Markdown file per entry, no index to rebuild.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use uuid::Uuid;

use crate::{date_utc, AddRequest, MemoryEntry};

/// A search result with a short excerpt, so callers can decide what to open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SearchHit {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub date: String,
    pub why: String,
    pub tags: Vec<String>,
    pub excerpt: String,
    pub score: usize,
}

/// A directory of Markdown entries. Paths are always relative to this root.
#[derive(Debug, Clone)]
pub struct MemoryStore {
    root: PathBuf,
}

impl MemoryStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Create the directory and a `.gitkeep` so an empty store can be versioned.
    pub fn init(&self) -> Result<PathBuf> {
        fs::create_dir_all(&self.root)
            .with_context(|| format!("create {}", self.root.display()))?;
        let keep = self.root.join(".gitkeep");
        if !keep.exists() {
            fs::write(&keep, "").with_context(|| format!("write {}", keep.display()))?;
        }
        Ok(self.root.clone())
    }

    /// Validate, render and atomically write one entry. Returns the stored form.
    pub fn add(&self, request: &AddRequest) -> Result<MemoryEntry> {
        request.validate()?;
        self.init()?;

        let date = date_utc(request.now);
        let prefix = format!("{}-{}", date.replace('-', ""), slug(&request.title));
        let mut entry = MemoryEntry {
            id: String::new(),
            title: request.title.trim().to_owned(),
            kind: request.kind.clone(),
            date,
            why: request.why.trim().to_owned(),
            tags: request
                .tags
                .iter()
                .map(|tag| tag.trim().to_owned())
                .collect(),
            body: request.body.clone(),
        };

        let path = loop {
            entry.id = format!("{}-{}", prefix, short_uuid());
            let path = self.root.join(format!("{}.md", entry.id));
            if !path.exists() {
                break path;
            }
        };

        let temporary = self.root.join(format!(".{}.tmp", entry.id));
        fs::write(&temporary, entry.to_markdown())
            .with_context(|| format!("write {}", temporary.display()))?;
        if let Err(error) = fs::rename(&temporary, &path) {
            let _ = fs::remove_file(&temporary);
            return Err(error).with_context(|| format!("publish {}", path.display()));
        }
        Ok(entry)
    }

    /// Read one entry by id. Ids are file names, never paths supplied by users.
    pub fn get(&self, id: &str) -> Result<MemoryEntry> {
        if !valid_id(id) {
            bail!("invalid memory id");
        }
        let path = self.root.join(format!("{id}.md"));
        let raw = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        MemoryEntry::parse(id, &raw).with_context(|| format!("parse {}", path.display()))
    }

    /// All entries, newest date first. Ids break ties deterministically.
    pub fn list(&self) -> Result<Vec<MemoryEntry>> {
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
        paths.sort();

        let mut entries = Vec::new();
        for path in paths {
            let raw =
                fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
            let id = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("");
            entries.push(
                MemoryEntry::parse(id, &raw)
                    .with_context(|| format!("parse {}", path.display()))?,
            );
        }
        entries.sort_by(|a, b| (&b.date, &b.id).cmp(&(&a.date, &a.id)));
        Ok(entries)
    }

    /// Case-insensitive substring search with a stable relevance order.
    pub fn search(&self, query: &str, tag: Option<&str>, limit: usize) -> Result<Vec<SearchHit>> {
        let needle = query.trim().to_ascii_lowercase();
        let mut hits = Vec::new();
        for entry in self.list()? {
            if let Some(tag) = tag {
                if !entry
                    .tags
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(tag))
                {
                    continue;
                }
            }
            let title = entry.title.to_ascii_lowercase();
            let why = entry.why.to_ascii_lowercase();
            let tags = entry.tags.join(" ").to_ascii_lowercase();
            let body = entry.body.to_ascii_lowercase();
            let score = if needle.is_empty() {
                0
            } else {
                count(&title, &needle) * 4
                    + count(&why, &needle) * 2
                    + count(&tags, &needle) * 2
                    + count(&body, &needle)
            };
            if !needle.is_empty() && score == 0 {
                continue;
            }
            let excerpt = entry.excerpt();
            hits.push(SearchHit {
                id: entry.id,
                title: entry.title,
                kind: entry.kind,
                date: entry.date,
                why: entry.why,
                tags: entry.tags,
                excerpt,
                score,
            });
        }
        hits.sort_by(|a, b| (&b.score, &b.date, &b.id).cmp(&(&a.score, &a.date, &a.id)));
        hits.truncate(limit);
        Ok(hits)
    }

    /// Short Markdown digest intended for injection into an agent's context.
    /// It never includes bodies and is bounded by `max_chars` characters.
    pub fn context(&self, limit: usize, max_chars: usize) -> Result<String> {
        let mut output = "# Memoria de Harpe\n".to_owned();
        let mut omitted = false;
        for entry in self.list()?.into_iter().take(limit) {
            let line = if entry.why.is_empty() {
                format!("- {} ({})", entry.title, entry.date)
            } else {
                format!("- {} ({}): {}", entry.title, entry.date, entry.why)
            };
            if output.chars().count() + line.chars().count() + 1 > max_chars {
                omitted = true;
                break;
            }
            output.push_str(&line);
            output.push('\n');
        }
        if omitted && output.chars().count() + 4 <= max_chars {
            output.push_str("- ...\n");
        }
        if output.chars().count() > max_chars {
            output = output.chars().take(max_chars).collect();
        }
        Ok(output)
    }
}

fn count(haystack: &str, needle: &str) -> usize {
    if needle.is_empty() {
        0
    } else {
        haystack.match_indices(needle).count()
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn slug(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let trimmed = slug
        .trim_end_matches('-')
        .chars()
        .take(32)
        .collect::<String>();
    let trimmed = trimmed.trim_end_matches('-');
    if trimmed.is_empty() {
        "nota".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn short_uuid() -> String {
    Uuid::new_v4()
        .simple()
        .to_string()
        .chars()
        .take(8)
        .collect()
}

//! One Markdown file per large task, with no index to rebuild.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use uuid::Uuid;

use crate::{classify, date_utc, Risk, TaskRequest, TaskSize, Understanding};

/// What the caller gets back from creating a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskPlan {
    pub size: TaskSize,
    pub reason: &'static str,
    /// Only present for large tasks: handoffs point to the file, not to prose.
    pub id: Option<String>,
    pub path: Option<PathBuf>,
    /// Ready-to-use prompt: direct text for small tasks, file reference for large.
    pub prompt: String,
}

/// A hand-editable task document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskDoc {
    pub id: String,
    pub title: String,
    pub date: String,
    pub size: TaskSize,
    pub risk: Risk,
    pub understanding: Understanding,
    pub resumable_from_diff: bool,
    pub spec: String,
    pub advance: Vec<String>,
    pub pending: Vec<String>,
}

impl TaskDoc {
    /// Render the exact on-disk format.
    pub fn to_markdown(&self) -> String {
        let advance = bullets(&self.advance, "sin avance");
        let pending = bullets(&self.pending, "sin pendiente");
        format!(
            "# {}\n\n- fecha: {}\n- tamaño: {}\n- riesgo: {}\n- comprensión: {}\n- retomable: {}\n\n## Especificación\n\n{}\n\n## Avance\n\n{}\n\n## Pendiente\n\n{}\n",
            self.title,
            self.date,
            self.size,
            self.risk,
            self.understanding,
            if self.resumable_from_diff { "sí" } else { "no" },
            self.spec,
            advance,
            pending,
        )
    }

    /// A handoff never paraphrases the spec: it points to the single document.
    pub fn prompt(&self, path: &Path) -> String {
        format!(
            "Lee {} y sigue la especificación; es el documento de la tarea, no un resumen.",
            path.display()
        )
    }

    fn parse(id: &str, raw: &str) -> Result<Self> {
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let mut lines = raw.lines();
        let title = lines
            .next()
            .context("empty task document")?
            .strip_prefix("# ")
            .context("task document must start with '# <title>'")?
            .trim()
            .to_owned();

        let mut date = String::new();
        let mut size = TaskSize::Large;
        let mut risk = Risk::Low;
        let mut understanding = Understanding::Clear;
        let mut resumable_from_diff = true;
        let mut section = Section::Metadata;
        let mut spec = Vec::new();
        let mut advance = Vec::new();
        let mut pending = Vec::new();

        for line in lines {
            let trimmed = line.trim();
            match trimmed {
                "## Especificación" => {
                    section = Section::Spec;
                    continue;
                }
                "## Avance" => {
                    section = Section::Advance;
                    continue;
                }
                "## Pendiente" => {
                    section = Section::Pending;
                    continue;
                }
                _ if trimmed.starts_with("## ") => {
                    section = Section::Other;
                    continue;
                }
                _ => {}
            }

            if section == Section::Metadata {
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(value) = trimmed.strip_prefix("- fecha:") {
                    date = value.trim().to_owned();
                } else if let Some(value) = trimmed.strip_prefix("- tamaño:") {
                    size = match value.trim() {
                        "chica" => TaskSize::Small,
                        _ => TaskSize::Large,
                    };
                } else if let Some(value) = trimmed.strip_prefix("- riesgo:") {
                    risk = parse_enum(value, &["bajo", "medio", "alto"]).unwrap_or(risk);
                } else if let Some(value) = trimmed.strip_prefix("- comprensión:") {
                    understanding =
                        parse_enum(value, &["clara", "difusa"]).unwrap_or(understanding);
                } else if let Some(value) = trimmed.strip_prefix("- retomable:") {
                    resumable_from_diff = value.trim() == "sí";
                }
                continue;
            }

            let target = match section {
                Section::Spec => &mut spec,
                Section::Advance => &mut advance,
                Section::Pending => &mut pending,
                Section::Metadata | Section::Other => continue,
            };
            target.push(trimmed.to_owned());
        }

        Ok(Self {
            id: id.to_owned(),
            title,
            date,
            size,
            risk,
            understanding,
            resumable_from_diff,
            spec: clean(&spec, "").join("\n"),
            advance: clean(&advance, "sin avance"),
            pending: clean(&pending, "sin pendiente"),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Metadata,
    Spec,
    Advance,
    Pending,
    Other,
}

fn parse_enum<T: std::str::FromStr>(value: &str, _known: &[&str]) -> Option<T> {
    value.trim().parse().ok()
}

fn clean(lines: &[String], placeholder: &str) -> Vec<String> {
    let parenthesized = format!("({placeholder})");
    let mut values: Vec<String> = lines
        .iter()
        .filter(|line| !line.is_empty())
        .map(|line| line.strip_prefix("- ").unwrap_or(line).trim().to_owned())
        .filter(|line| {
            !line.is_empty() && line != placeholder && line.as_str() != parenthesized.as_str()
        })
        .collect();
    while values.first().is_some_and(|line| line.is_empty()) {
        values.remove(0);
    }
    while values.last().is_some_and(|line| line.is_empty()) {
        values.pop();
    }
    values
}

fn bullets(values: &[String], placeholder: &str) -> String {
    if values.is_empty() {
        format!("- ({placeholder})")
    } else {
        values
            .iter()
            .map(|value| format!("- {value}"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// A directory of task documents. Paths are always relative to this root.
#[derive(Debug, Clone)]
pub struct TaskStore {
    root: PathBuf,
}

impl TaskStore {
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

    /// Decide the size, write a document only when large, and return a prompt.
    pub fn create(&self, request: &TaskRequest) -> Result<TaskPlan> {
        request.validate()?;
        let decision = classify(request);
        let title = request.title.trim().to_owned();

        if decision.size == TaskSize::Small {
            return Ok(TaskPlan {
                size: decision.size,
                reason: decision.reason,
                id: None,
                path: None,
                prompt: format!("{title}\n\n{}", request.spec.trim()),
            });
        }

        self.init()?;
        let date = date_utc(request.now);
        let prefix = format!("{}-{}", date.replace('-', ""), slug(&title));
        let (id, path) = loop {
            let candidate = format!("{prefix}-{}", short_uuid());
            let path = self.root.join(format!("{candidate}.md"));
            if !path.exists() {
                break (candidate, path);
            }
        };

        let doc = TaskDoc {
            id: id.clone(),
            title,
            date,
            size: TaskSize::Large,
            risk: request.risk,
            understanding: request.understanding,
            resumable_from_diff: request.resumable_from_diff,
            spec: request.spec.trim().to_owned(),
            advance: Vec::new(),
            pending: Vec::new(),
        };
        let prompt = doc.prompt(&path);
        self.write(&doc)?;
        Ok(TaskPlan {
            size: decision.size,
            reason: decision.reason,
            id: Some(id),
            path: Some(path),
            prompt,
        })
    }

    pub fn get(&self, id: &str) -> Result<TaskDoc> {
        if !valid_id(id) {
            bail!("invalid task id");
        }
        let path = self.root.join(format!("{id}.md"));
        let raw = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        TaskDoc::parse(id, &raw).with_context(|| format!("parse {}", path.display()))
    }

    /// All documents, newest date first. Ids break ties deterministically.
    pub fn list(&self) -> Result<Vec<TaskDoc>> {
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
        let mut docs = Vec::new();
        for path in paths {
            let raw =
                fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
            let id = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("");
            docs.push(
                TaskDoc::parse(id, &raw).with_context(|| format!("parse {}", path.display()))?,
            );
        }
        docs.sort_by(|a, b| (&b.date, &b.id).cmp(&(&a.date, &a.id)));
        Ok(docs)
    }

    /// Append optional lines to `## Avance` and `## Pendiente`.
    pub fn update(
        &self,
        id: &str,
        advance: Option<&str>,
        pending: Option<&str>,
    ) -> Result<TaskDoc> {
        let advance = advance.map(str::trim).filter(|line| !line.is_empty());
        let pending = pending.map(str::trim).filter(|line| !line.is_empty());
        for line in advance.into_iter().chain(pending) {
            if harpe_memory::contains_secret(line) {
                bail!("refusing to store a likely secret; redact the task");
            }
        }
        let mut doc = self.get(id)?;
        if let Some(line) = advance {
            doc.advance.push(line.to_owned());
        }
        if let Some(line) = pending {
            doc.pending.push(line.to_owned());
        }
        self.write(&doc)?;
        Ok(doc)
    }

    /// Recreate the handoff prompt for a stored document.
    pub fn prompt(&self, id: &str) -> Result<String> {
        let doc = self.get(id)?;
        Ok(doc.prompt(&self.root.join(format!("{id}.md"))))
    }

    fn write(&self, doc: &TaskDoc) -> Result<()> {
        let path = self.root.join(format!("{}.md", doc.id));
        let temporary = self.root.join(format!(".{}.tmp", doc.id));
        fs::write(&temporary, doc.to_markdown())
            .with_context(|| format!("write {}", temporary.display()))?;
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
        "tarea".to_owned()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bullets_keep_the_placeholder_only_when_empty() {
        assert_eq!(bullets(&[], "sin avance"), "- (sin avance)");
        assert_eq!(bullets(&["hecho".to_owned()], "sin avance"), "- hecho");
    }
}

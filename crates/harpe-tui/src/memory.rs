//! Shared project-memory injection for `server new` and the mux form.
//!
//! This mirrors the original CLI helper: the digest is data, only applied when
//! the caller passes a memory directory and the store has entries. It never
//! writes `AGENTS.md`, installs hooks or touches global configuration.

use std::path::Path;

use anyhow::{Context, Result};
use harpe_memory::inject::{inject_prompt, prompt_with_context, CONTEXT_LABEL};
use harpe_memory::MemoryStore;

/// Read-only summary shown in the new-session form before anything is created.
/// It never carries titles, bodies, paths or the digest itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemoryPreview {
    /// No directory, or a zero entry/character budget.
    Disabled,
    /// The directory exists but has no entries to inject.
    Empty,
    /// The next session would receive this bounded digest.
    Ready {
        entries: usize,
        chars: usize,
        max_chars: usize,
    },
    /// The store could not be read; the error detail is deliberately dropped.
    Error,
}

impl MemoryPreview {
    /// One bounded line for the form. It states whether injection will happen
    /// and how large it is, never what it says.
    pub fn label(&self) -> String {
        match self {
            Self::Disabled => "memoria: sin inyección".to_owned(),
            Self::Empty => "memoria: 0 entradas · sin inyección".to_owned(),
            Self::Ready {
                entries,
                chars,
                max_chars,
            } => format!(
                "memoria: {entries} {} · {chars}/{max_chars} caracteres · se inyectará",
                if *entries == 1 { "entrada" } else { "entradas" }
            ),
            Self::Error => "memoria: no se pudo leer · no se inyectará".to_owned(),
        }
    }
}

/// Bounded prompt for the next session, or `None` when the caller opted out,
/// the store is empty or the budget is zero. This is the single read used by
/// both injection and the form preview.
pub fn memory_prompt(dir: Option<&Path>, limit: usize, max_chars: usize) -> Result<Option<String>> {
    let Some(dir) = dir else {
        return Ok(None);
    };
    if limit == 0 || max_chars == 0 {
        return Ok(None);
    }
    let store = MemoryStore::new(dir.to_path_buf());
    if store.list()?.is_empty() {
        return Ok(None);
    }
    let budget = max_chars.saturating_sub(CONTEXT_LABEL.chars().count());
    let digest = store.context(limit, budget)?;
    Ok(Some(prompt_with_context(&digest, max_chars)))
}

/// Summarize the digest without exposing it. `Error` folds the cause into a
/// fixed label so a path or a malformed entry cannot leak into the TUI.
pub fn preview(dir: Option<&Path>, limit: usize, max_chars: usize) -> MemoryPreview {
    let Some(dir) = dir else {
        return MemoryPreview::Disabled;
    };
    if limit == 0 || max_chars == 0 {
        return MemoryPreview::Disabled;
    }
    let store = MemoryStore::new(dir.to_path_buf());
    let entries = match store.list() {
        Ok(entries) => entries,
        Err(_) => return MemoryPreview::Error,
    };
    if entries.is_empty() {
        return MemoryPreview::Empty;
    }
    match memory_prompt(Some(dir), limit, max_chars) {
        Ok(Some(prompt)) => MemoryPreview::Ready {
            entries: entries.len(),
            chars: prompt.chars().count(),
            max_chars,
        },
        Ok(None) => MemoryPreview::Empty,
        Err(_) => MemoryPreview::Error,
    }
}

/// Returns the command with the bounded digest injected, or the input command
/// unchanged when there is no directory, no entries or a zero budget.
pub fn with_memory(
    command: Vec<String>,
    dir: Option<&Path>,
    limit: usize,
    max_chars: usize,
) -> Result<Vec<String>> {
    let Some(prompt) = memory_prompt(dir, limit, max_chars)? else {
        return Ok(command);
    };
    inject_prompt(&command, &prompt).context("inyectar memoria de proyecto")
}

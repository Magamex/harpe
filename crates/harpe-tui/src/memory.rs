//! Shared project-memory injection for `server new` and the mux form.
//!
//! This mirrors the original CLI helper: the digest is data, only applied when
//! the caller passes a memory directory and the store has entries. It never
//! writes `AGENTS.md`, installs hooks or touches global configuration.

use std::path::Path;

use anyhow::{Context, Result};
use harpe_memory::inject::{inject_prompt, prompt_with_context, CONTEXT_LABEL};
use harpe_memory::MemoryStore;

/// Returns the command with the bounded digest injected, or the input command
/// unchanged when there is no directory, no entries or a zero budget.
pub fn with_memory(
    command: Vec<String>,
    dir: Option<&Path>,
    limit: usize,
    max_chars: usize,
) -> Result<Vec<String>> {
    let Some(dir) = dir else {
        return Ok(command);
    };
    if limit == 0 || max_chars == 0 {
        return Ok(command);
    }
    let store = MemoryStore::new(dir.to_path_buf());
    if store.list()?.is_empty() {
        return Ok(command);
    }
    let budget = max_chars.saturating_sub(CONTEXT_LABEL.chars().count());
    let digest = store.context(limit, budget)?;
    let prompt = prompt_with_context(&digest, max_chars);
    inject_prompt(&command, &prompt).context("inyectar memoria de proyecto")
}

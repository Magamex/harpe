//! Handoff injection for a delegated panel.
//!
//! The daemon refuses a handoff that is not present in the child command, so
//! the mux uses the same rule as memory injection: OpenCode gets `--prompt`;
//! every other command must carry `@harpe-delegation@`.

use std::path::Path;

use anyhow::{Context, Result};
use harpe_memory::inject::inject_prompt_with;

/// Explicit placeholder for commands that are not OpenCode.
pub const HANDOFF_PLACEHOLDER: &str = "@harpe-delegation@";

/// Returns the command with the bounded handoff injected.
pub fn with_handoff(command: Vec<String>, handoff: &str) -> Result<Vec<String>> {
    inject_prompt_with(&command, handoff, HANDOFF_PLACEHOLDER)
        .context("inyectar handoff de delegación")
}

/// Project files never belong to the frozen candidate: the delegation audit
/// and its own prompt are operational data, not code under review.
pub fn is_candidate_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    !normalized.starts_with(".harpe/") && normalized != ".harpe-delegation.md"
}

/// Paths from the working-tree diff plus untracked files, screened so the
/// candidate never includes Harpe's own delegation state. A clean repo yields
/// an empty list and the plan stays exploratory.
pub fn project_paths(repo: &Path) -> Vec<String> {
    let mut paths = harpe_receipts::candidate_paths(repo, &[]).unwrap_or_default();
    paths.retain(|path| is_candidate_path(path));
    paths
}

//! Handoff injection for a delegated panel.
//!
//! The daemon refuses a handoff that is not present in the child command, so
//! the mux uses the same rule as memory injection: OpenCode gets `--prompt`;
//! every other command must carry `@harpe-delegation@`.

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
/// and its own prompt are operational data, not code under review. The motor
/// owns the screen; the picker and the CLI use the same one.
pub use harpe_delegate::{candidate_paths as project_paths, is_candidate_path};

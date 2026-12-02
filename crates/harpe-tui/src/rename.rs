//! In-memory rename form for the active tab or workspace.
//!
//! The form only edits text: it never touches the tree, a file or the daemon.
//! Uniqueness is decided by `Workspaces`; the secret heuristic is shared with
//! `harpe_memory` so a name cannot smuggle a credential into the layout.

use anyhow::{bail, Result};
use harpe_memory::contains_secret;

/// Longest name the form accepts, in characters.
pub const MAX_NAME_CHARS: usize = 24;

/// What the overlay is renaming. Only the active one is ever offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameTarget {
    Tab,
    Workspace,
}

impl RenameTarget {
    /// Word used in the toast: `tab` or `workspace`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Tab => "tab",
            Self::Workspace => "workspace",
        }
    }

    /// Border title of the overlay.
    pub fn title(self) -> &'static str {
        match self {
            Self::Tab => "Renombrar tab",
            Self::Workspace => "Renombrar workspace",
        }
    }
}

/// One open overlay: the current name preloaded and appended to from the end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameForm {
    pub target: RenameTarget,
    pub input: String,
    /// Validation or uniqueness error shown inside the overlay.
    pub error: Option<String>,
}

impl RenameForm {
    pub fn new(target: RenameTarget, current: &str) -> Self {
        Self {
            target,
            input: current.chars().take(MAX_NAME_CHARS).collect(),
            error: None,
        }
    }

    /// Append one printable character. Controls and overflow are ignored.
    pub fn push(&mut self, ch: char) -> bool {
        if ch.is_control() || self.len() >= MAX_NAME_CHARS {
            return false;
        }
        self.input.push(ch);
        true
    }

    /// Remove the last character, like a Backspace at the end of the line.
    pub fn backspace(&mut self) -> bool {
        self.input.pop().is_some()
    }

    pub fn text(&self) -> &str {
        &self.input
    }

    pub fn len(&self) -> usize {
        self.input.chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.input.is_empty()
    }
}

/// Trim and validate a candidate name. Uniqueness is checked by the tree.
pub fn validate(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        bail!("el nombre no puede estar vacío");
    }
    if contains_secret(name) {
        bail!("el nombre parece un secreto");
    }
    Ok(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_preloads_and_edits_within_the_limit() {
        let mut form = RenameForm::new(RenameTarget::Tab, "tab2");
        assert_eq!(form.target, RenameTarget::Tab);
        assert_eq!(form.text(), "tab2");
        assert_eq!(form.len(), 4);

        assert!(form.push('!'));
        assert_eq!(form.text(), "tab2!");
        assert!(!form.push('\t'), "controls are ignored");
        assert!(!form.push('\n'), "controls are ignored");
        assert_eq!(form.text(), "tab2!");

        while form.push('x') {}
        assert_eq!(form.len(), MAX_NAME_CHARS);
        assert!(!form.push('y'), "the name is capped at 24");

        assert!(form.backspace());
        assert_eq!(form.len(), MAX_NAME_CHARS - 1);
        while form.len() > 5 {
            assert!(form.backspace());
        }
        assert_eq!(form.text(), "tab2!");
        while form.backspace() {}
        assert!(form.is_empty());
        assert!(!form.backspace());
    }

    #[test]
    fn validate_rejects_empty_and_secret_names_but_accepts_normal_ones() {
        assert!(validate("").is_err());
        assert!(validate("   ").is_err());
        assert!(validate("API_KEY=abc123").is_err());
        assert_eq!(validate("  api  ").unwrap(), "api");
        assert_eq!(validate("tab2").unwrap(), "tab2");
    }
}

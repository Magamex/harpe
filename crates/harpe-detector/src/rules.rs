//! Declarative heuristics over an emulated screen.
//!
//! Rules live in `config/heuristics.json`, embedded as the default with
//! `include_str!`. Each rule records where its pattern came from so the
//! evidence stays auditable.

use std::path::Path;

use anyhow::{Context, Result};
use harpe_emulator::{ScreenCell, ScreenSnapshot};
use serde::{Deserialize, Serialize};

use crate::state::AgentState;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TextMatch {
    /// At least one of these substrings must appear.
    #[serde(default)]
    pub any: Vec<String>,
    /// All of these substrings must appear.
    #[serde(default)]
    pub all: Vec<String>,
    /// None of these substrings may appear.
    #[serde(default)]
    pub none: Vec<String>,
    /// Match without regard to letter case.
    #[serde(default)]
    pub case_insensitive: bool,
    /// Require at least one visible character on the screen.
    #[serde(default)]
    pub non_empty: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ScreenMatch {
    #[serde(default)]
    pub alt_screen: Option<bool>,
    #[serde(default)]
    pub cursor_visible: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HeuristicRule {
    pub id: String,
    pub state: AgentState,
    /// Higher priority wins when several rules match.
    pub priority: u32,
    /// Documented origin of the pattern.
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub text: TextMatch,
    #[serde(default)]
    pub screen: ScreenMatch,
    /// Short description of the condition, used in reports.
    #[serde(default)]
    pub description: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HeuristicsConfig {
    pub version: u32,
    pub rules: Vec<HeuristicRule>,
}

impl HeuristicsConfig {
    /// Built-in configuration, derived from the recorded OpenCode sessions.
    pub fn embedded() -> Self {
        serde_json::from_str(include_str!("../config/heuristics.json"))
            .expect("embedded config/heuristics.json is invalid")
    }

    pub fn load(path: &Path) -> Result<Self> {
        let raw =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        serde_json::from_str(&raw).with_context(|| format!("invalid JSON in {}", path.display()))
    }

    /// Returns the highest-priority rule matching the screen.
    pub fn evaluate(&self, snapshot: &ScreenSnapshot) -> Option<(&HeuristicRule, AgentState)> {
        let text = screen_text(snapshot);
        let mut best: Option<&HeuristicRule> = None;
        for rule in &self.rules {
            if rule.matches(snapshot, &text)
                && best.is_none_or(|current| rule.priority > current.priority)
            {
                best = Some(rule);
            }
        }
        best.map(|rule| (rule, rule.state))
    }
}

impl HeuristicRule {
    pub fn matches(&self, snapshot: &ScreenSnapshot, text: &str) -> bool {
        if let Some(expected) = self.screen.alt_screen {
            if snapshot.modes.alt_screen != expected {
                return false;
            }
        }
        if let Some(expected) = self.screen.cursor_visible {
            if snapshot.cursor.visible != expected {
                return false;
            }
        }

        let haystack = if self.text.case_insensitive {
            text.to_lowercase()
        } else {
            text.to_owned()
        };
        let contains = |needle: &str| {
            if self.text.case_insensitive {
                haystack.contains(&needle.to_lowercase())
            } else {
                haystack.contains(needle)
            }
        };

        if self.text.non_empty && text.trim().is_empty() {
            return false;
        }
        if !self.text.all.iter().all(|needle| contains(needle)) {
            return false;
        }
        if !self.text.any.is_empty() && !self.text.any.iter().any(|needle| contains(needle)) {
            return false;
        }
        !self.text.none.iter().any(|needle| contains(needle))
    }
}

/// Visible screen text, reconstructed from Harpe's owned cell grid.
pub fn screen_text(snapshot: &ScreenSnapshot) -> String {
    let cols = usize::from(snapshot.cols);
    let mut out =
        String::with_capacity(cols * usize::from(snapshot.rows) + usize::from(snapshot.rows));
    for row in 0..usize::from(snapshot.rows) {
        let start = row * cols;
        for col in 0..cols {
            let cell: &ScreenCell = &snapshot.cells[start + col];
            out.push_str(&cell.text);
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use harpe_emulator::{CellFlags, Cursor, Modes, Paint, ScreenCell, Scrollback};

    use super::*;

    fn snapshot_with(text: &str, cursor_visible: bool, alt_screen: bool) -> ScreenSnapshot {
        let cols = 80u16;
        let chars: Vec<char> = text.chars().take(usize::from(cols)).collect();
        let cells = chars
            .into_iter()
            .chain(std::iter::repeat(' '))
            .take(usize::from(cols))
            .map(|ch| ScreenCell {
                text: ch.to_string(),
                fg: Paint::Reset,
                bg: Paint::Reset,
                flags: CellFlags::default(),
                width: 1,
            })
            .collect();

        ScreenSnapshot {
            cols,
            rows: 1,
            cells,
            cursor: Cursor {
                visible: cursor_visible,
                ..Cursor::default()
            },
            modes: Modes {
                alt_screen,
                ..Modes::default()
            },
            title: None,
            scrollback: Scrollback::default(),
            bytes_processed: 0,
            version: 0,
        }
    }

    #[test]
    fn config_is_valid_and_has_rules() {
        let config = HeuristicsConfig::embedded();
        assert_eq!(config.version, 1);
        assert!(config.rules.len() >= 3);
        for rule in &config.rules {
            assert!(!rule.id.is_empty());
            assert!(
                !rule.source.is_empty(),
                "rule without evidence: {}",
                rule.id
            );
        }
    }

    #[test]
    fn text_match_any_all_none() {
        let rule = HeuristicRule {
            id: "t".into(),
            state: AgentState::Working,
            priority: 1,
            source: "test".into(),
            description: String::new(),
            screen: ScreenMatch::default(),
            text: TextMatch {
                any: vec!["Build".into()],
                all: vec!["ctrl+p".into()],
                none: vec!["Allow".into()],
                case_insensitive: false,
                non_empty: false,
            },
        };
        assert!(rule.matches(&snapshot_with("Build ctrl+p", true, true), "Build ctrl+p"));
        assert!(!rule.matches(&snapshot_with("Build", true, true), "Build"));
        assert!(!rule.matches(
            &snapshot_with("Build ctrl+p Allow", true, true),
            "Build ctrl+p Allow"
        ));
    }

    #[test]
    fn screen_conditions() {
        let rule = HeuristicRule {
            id: "s".into(),
            state: AgentState::Done,
            priority: 1,
            source: "test".into(),
            description: String::new(),
            text: TextMatch::default(),
            screen: ScreenMatch {
                alt_screen: Some(true),
                cursor_visible: Some(true),
            },
        };
        assert!(rule.matches(&snapshot_with("x", true, true), "x\n"));
        assert!(!rule.matches(&snapshot_with("x", false, true), "x\n"));
        assert!(!rule.matches(&snapshot_with("x", true, false), "x\n"));
    }
}

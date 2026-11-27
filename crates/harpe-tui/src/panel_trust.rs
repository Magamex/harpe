//! Client-side trust for the multiplexor's panels.
//!
//! `session.list` exposes only a `delegated` flag, never a token. The mux keeps
//! the tokens it was given on the command line in memory, and asks a human once
//! before forwarding keys to a delegated panel it does not own. Nothing here
//! talks to the daemon, writes to disk or logs a token.

use std::collections::{HashMap, HashSet};

use anyhow::{ensure, Result};
use harpe_server::session::SessionInfo;

/// Scoped tokens, indexed by session id. They live only in this process and
/// are never serialised into a session response or a log line.
pub type Tokens = HashMap<String, String>;

/// Longer than any token this client needs; a typo must not become a memory
/// sink when many `--token` flags are passed.
const MAX_TOKEN_CHARS: usize = 256;

/// What the mux may do with the next user input event for one panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputDecision {
    /// Human session, or a delegated panel the human already unlocked.
    Allow,
    /// Delegated panel with a token: show the prompt and drop this keystroke.
    Confirm,
    /// Delegated panel without a token: it cannot be attached at all.
    NoToken,
}

/// Parse repeatable `--token ID=TOKEN` bindings. A duplicate id is an error so
/// one panel can never silently inherit another panel's capability.
pub fn parse_token_bindings(values: &[String]) -> Result<Tokens> {
    let mut tokens = Tokens::with_capacity(values.len());
    for value in values {
        // Never quote `value` in an error: it contains the secret token.
        let (id, token) = value
            .split_once('=')
            .ok_or_else(|| anyhow::anyhow!("token inválido; usa ID=TOKEN"))?;
        ensure!(
            !id.is_empty() && !id.chars().any(char::is_whitespace),
            "id de panel inválido en un --token"
        );
        ensure!(
            !token.is_empty()
                && token.chars().count() <= MAX_TOKEN_CHARS
                && !token.contains('=')
                && !token.chars().any(char::is_whitespace),
            "token vacío, mal formado o demasiado largo en el panel {id}"
        );
        ensure!(
            tokens.insert(id.to_owned(), token.to_owned()).is_none(),
            "token duplicado para el panel {id}"
        );
    }
    Ok(tokens)
}

/// Tracks which panels are delegated and which of those a human unlocked in
/// this mux session. Confirmations are never persisted.
#[derive(Debug, Default)]
pub struct PanelTrust {
    delegated: HashSet<String>,
    unlocked: HashSet<String>,
}

impl PanelTrust {
    pub fn new(infos: &HashMap<String, SessionInfo>) -> Self {
        let mut trust = Self::default();
        trust.observe(infos);
        trust
    }

    /// Refresh from `session.list`. Confirmations survive for panels that stay,
    /// and are dropped for panels that disappeared.
    pub fn observe(&mut self, infos: &HashMap<String, SessionInfo>) {
        self.delegated = infos
            .iter()
            .filter(|(_, info)| info.delegated)
            .map(|(id, _)| id.clone())
            .collect();
        self.unlocked.retain(|id| self.delegated.contains(id));
    }

    pub fn is_delegated(&self, id: &str) -> bool {
        self.delegated.contains(id)
    }

    pub fn decision(&self, id: &str, has_token: bool) -> InputDecision {
        if !self.is_delegated(id) {
            return InputDecision::Allow;
        }
        if !has_token {
            return InputDecision::NoToken;
        }
        if self.unlocked.contains(id) {
            InputDecision::Allow
        } else {
            InputDecision::Confirm
        }
    }

    /// Unlock one delegated panel. Unknown ids are ignored, so a stale prompt
    /// cannot create a capability for a panel that is no longer there.
    pub fn confirm(&mut self, id: &str) {
        if self.is_delegated(id) {
            self.unlocked.insert(id.to_owned());
        }
    }

    /// Visible distinction between a human panel, a foreign delegated panel
    /// and one the human already accepted.
    pub fn label(&self, base: &str, id: &str, has_token: bool) -> String {
        match self.decision(id, has_token) {
            InputDecision::Allow if self.is_delegated(id) => format!("{base} [delegado]"),
            InputDecision::Allow => base.to_owned(),
            InputDecision::Confirm => format!("{base} [ajeno]"),
            InputDecision::NoToken => format!("{base} [sin token]"),
        }
    }
}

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

/// What a ready queue message may do for one panel. It reuses the same trust
/// state as keyboard input, so one confirmation unlocks both paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAction {
    /// No message is ready for this transition.
    None,
    /// Send now.
    Send,
    /// Keep the message and ask once.
    Confirm,
    /// The panel has no token: discard the message instead of asking.
    Discard,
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
    declined: HashSet<String>,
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
        self.declined.retain(|id| self.delegated.contains(id));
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

    /// Queue/broadcast text uses the same trust state as keystrokes.
    pub fn text_decision(&self, id: &str, has_token: bool) -> InputDecision {
        self.decision(id, has_token)
    }

    /// Gate a ready queue message without re-prompting while another
    /// confirmation is already on screen. A blocked message stays queued.
    pub fn text_action(&self, id: &str, has_token: bool, ready: bool, pending: bool) -> TextAction {
        if !ready || self.declined.contains(id) {
            return TextAction::None;
        }
        match self.text_decision(id, has_token) {
            InputDecision::Allow => TextAction::Send,
            InputDecision::Confirm if pending => TextAction::None,
            InputDecision::Confirm => TextAction::Confirm,
            InputDecision::NoToken => TextAction::Discard,
        }
    }

    /// The human said no to the queued message; wait for a new intent (a new
    /// message, a state change or an explicit confirm) before asking again.
    pub fn decline(&mut self, id: &str) {
        if self.delegated.contains(id) {
            self.declined.insert(id.to_owned());
        }
    }

    /// A new message or a state transition makes the queue eligible again.
    pub fn allow_retry(&mut self, id: &str) {
        self.declined.remove(id);
    }

    /// Unlock one delegated panel. Unknown ids are ignored, so a stale prompt
    /// cannot create a capability for a panel that is no longer there.
    pub fn confirm(&mut self, id: &str) {
        if self.is_delegated(id) {
            self.unlocked.insert(id.to_owned());
            self.declined.remove(id);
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

#[cfg(test)]
mod tests {
    use super::*;
    use harpe_server::resources::ResourceUsage;

    fn info(id: &str, delegated: bool) -> SessionInfo {
        SessionInfo {
            id: id.to_owned(),
            command: vec!["opencode".to_owned()],
            alive: true,
            cols: 80,
            rows: 24,
            state: "Working".to_owned(),
            needs_decision: false,
            lines: 1,
            bytes: 16,
            limit_lines: 10_000,
            pid: None,
            usage: ResourceUsage::default(),
            delegated,
            worktree: delegated.then(|| std::path::PathBuf::from("C:/repo-fan1")),
            repo: delegated.then(|| std::path::PathBuf::from("C:/repo")),
        }
    }

    fn infos(ids: &[(&str, bool)]) -> HashMap<String, SessionInfo> {
        ids.iter()
            .map(|(id, delegated)| ((*id).to_owned(), info(id, *delegated)))
            .collect()
    }

    #[test]
    fn text_decision_matches_the_keyboard_gate() {
        let mut trust = PanelTrust::new(&infos(&[("del", true), ("hum", false)]));
        assert_eq!(trust.text_decision("del", true), InputDecision::Confirm);
        assert_eq!(trust.text_decision("del", false), InputDecision::NoToken);
        assert_eq!(trust.text_decision("hum", true), InputDecision::Allow);
        assert_eq!(trust.text_decision("missing", true), InputDecision::Allow);
        trust.confirm("del");
        assert_eq!(trust.text_decision("del", true), InputDecision::Allow);
    }

    #[test]
    fn text_action_keeps_a_blocked_message_and_does_not_repeat_the_prompt() {
        let trust = PanelTrust::new(&infos(&[("del", true), ("hum", false)]));
        assert_eq!(
            trust.text_action("del", true, false, false),
            TextAction::None
        );
        assert_eq!(
            trust.text_action("del", true, true, false),
            TextAction::Confirm
        );
        assert_eq!(trust.text_action("del", true, true, true), TextAction::None);
        assert_eq!(
            trust.text_action("del", false, true, false),
            TextAction::Discard
        );
        assert_eq!(
            trust.text_action("hum", true, true, false),
            TextAction::Send
        );
    }

    #[test]
    fn observe_keeps_unlocks_for_panels_that_stay_and_drops_removed_ones() {
        let mut trust = PanelTrust::new(&infos(&[("del", true), ("hum", false)]));
        trust.confirm("del");
        assert_eq!(trust.text_decision("del", true), InputDecision::Allow);

        // A new delegated panel appears: the previous unlock survives.
        trust.observe(&infos(&[("del", true), ("new", true), ("hum", false)]));
        assert_eq!(trust.text_decision("del", true), InputDecision::Allow);
        assert_eq!(trust.text_decision("new", true), InputDecision::Confirm);

        // Removing the panel drops its unlock; re-adding it asks again.
        trust.observe(&infos(&[("new", true), ("hum", false)]));
        assert!(!trust.is_delegated("del"));
        trust.observe(&infos(&[("del", true), ("new", true), ("hum", false)]));
        assert_eq!(trust.text_decision("del", true), InputDecision::Confirm);
    }

    #[test]
    fn a_declined_queue_waits_for_a_new_intent() {
        let mut trust = PanelTrust::new(&infos(&[("del", true)]));
        assert_eq!(
            trust.text_action("del", true, true, false),
            TextAction::Confirm
        );
        trust.decline("del");
        assert_eq!(
            trust.text_action("del", true, true, false),
            TextAction::None
        );
        trust.allow_retry("del");
        assert_eq!(
            trust.text_action("del", true, true, false),
            TextAction::Confirm
        );
        trust.confirm("del");
        assert_eq!(
            trust.text_action("del", true, true, false),
            TextAction::Send
        );
    }
}

//! Client-side trust for the multiplexor's panels.
//!
//! `session.list` exposes only a `delegated` flag, never a token. The mux keeps
//! the tokens it was given on the command line in memory, and asks a human once
//! before forwarding keys to a delegated panel it does not own. Nothing here
//! talks to the daemon, writes to disk or logs a token.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use anyhow::{ensure, Result};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, ModifierKeyCode};
use harpe_server::session::SessionInfo;

/// Scoped tokens, indexed by session id. They live only in this process and
/// are never serialised into a session response or a log line.
pub type Tokens = HashMap<String, String>;

/// Longer than any token this client needs; a typo must not become a memory
/// sink when many `--token` flags are passed.
const MAX_TOKEN_CHARS: usize = 256;

/// How much input a delegated panel accepts. It governs only what Harpe
/// forwards, never the agent's own permission system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Every control key asks, even after unlocking; text keeps the Assisted
    /// rules.
    Manual,
    /// Default: the first input asks, then the panel stays unlocked.
    Assisted,
    /// A temporary pass until the given instant; keys and text are allowed.
    Autonomous { until: Instant },
}

/// What kind of input is being gated. Manual only makes control keys ask.
#[derive(Clone, Copy, Debug)]
pub enum Payload<'a> {
    Keys(&'a KeyEvent),
    Text,
}

/// Result of pressing `Prefijo+Y` for one panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cycle {
    Human,
    NoToken,
    ConfirmPass,
    Set(Level),
}

pub const HUMAN_NOTICE: &str = "la confianza es para paneles delegados";
pub const NO_TOKEN_NOTICE: &str = "sin token no se puede habilitar";
pub const PASS_SECONDS: u64 = 15 * 60;

pub fn pass_question(label: &str) -> String {
    format!("¿pase de 15 min para {label}? y/N")
}

pub fn autonomous_notice(label: &str) -> String {
    format!("confianza: {label} autónomo 15 min")
}

pub fn manual_notice(label: &str) -> String {
    format!("confianza: {label} manual")
}

pub fn assisted_notice(label: &str) -> String {
    format!("confianza: {label} asistido")
}

pub fn expired_notice(label: &str) -> String {
    format!("confianza: {label} volvió a asistido")
}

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
    levels: HashMap<String, Level>,
}

impl PanelTrust {
    pub fn new(infos: &HashMap<String, SessionInfo>) -> Self {
        let mut trust = Self::default();
        trust.observe(infos);
        trust
    }

    /// Refresh from `session.list`. Confirmations, declines and levels survive
    /// for panels that stay, and are dropped for panels that disappeared.
    pub fn observe(&mut self, infos: &HashMap<String, SessionInfo>) {
        self.delegated = infos
            .iter()
            .filter(|(_, info)| info.delegated && info.alive)
            .map(|(id, _)| id.clone())
            .collect();
        self.unlocked.retain(|id| self.delegated.contains(id));
        self.declined.retain(|id| self.delegated.contains(id));
        self.levels.retain(|id, _| self.delegated.contains(id));
    }

    pub fn is_delegated(&self, id: &str) -> bool {
        self.delegated.contains(id)
    }

    /// Stored level, defaulting to Assisted for delegated panels.
    pub fn level(&self, id: &str) -> Level {
        self.levels.get(id).copied().unwrap_or(Level::Assisted)
    }

    /// Set a level only for a delegated panel. Humans never inherit one.
    pub fn set_level(&mut self, id: &str, level: Level) {
        if self.delegated.contains(id) {
            self.levels.insert(id.to_owned(), level);
            self.declined.remove(id);
        }
    }

    fn effective_level(&self, id: &str, now: Instant) -> Level {
        match self.level(id) {
            Level::Autonomous { until } if now >= until => Level::Assisted,
            other => other,
        }
    }

    /// Expire one pass, returning true only the first time it happens.
    pub fn expire(&mut self, id: &str, now: Instant) -> bool {
        if matches!(self.level(id), Level::Autonomous { until } if now >= until) {
            self.levels.insert(id.to_owned(), Level::Assisted);
            true
        } else {
            false
        }
    }

    /// Expire every due pass once and return the affected ids. The mux turns
    /// them into notices, including panels on hidden tabs.
    pub fn expire_due(&mut self, now: Instant) -> Vec<String> {
        let ids: Vec<String> = self
            .levels
            .iter()
            .filter(|(_, level)| matches!(level, Level::Autonomous { until } if now >= *until))
            .map(|(id, _)| id.clone())
            .collect();
        for id in &ids {
            self.levels.insert(id.clone(), Level::Assisted);
        }
        ids
    }

    /// Gate one payload. A pass allows keys and text until it expires; Manual
    /// always asks for control keys even after the panel was unlocked.
    pub fn decision(
        &mut self,
        id: &str,
        has_token: bool,
        now: Instant,
        payload: Payload<'_>,
    ) -> InputDecision {
        if !self.is_delegated(id) {
            return InputDecision::Allow;
        }
        if !has_token {
            return InputDecision::NoToken;
        }
        self.expire(id, now);
        match self.level(id) {
            Level::Autonomous { .. } => InputDecision::Allow,
            Level::Manual if is_control(payload) => InputDecision::Confirm,
            _ if self.unlocked.contains(id) => InputDecision::Allow,
            _ => InputDecision::Confirm,
        }
    }

    /// Queue/broadcast text uses the same trust state as keystrokes.
    pub fn text_decision(&mut self, id: &str, has_token: bool, now: Instant) -> InputDecision {
        self.decision(id, has_token, now, Payload::Text)
    }

    /// Gate a ready queue message without re-prompting while another
    /// confirmation is already on screen. A blocked message stays queued.
    pub fn text_action(
        &mut self,
        id: &str,
        has_token: bool,
        ready: bool,
        pending: bool,
        now: Instant,
    ) -> TextAction {
        if !ready || self.declined.contains(id) {
            return TextAction::None;
        }
        match self.text_decision(id, has_token, now) {
            InputDecision::Allow => TextAction::Send,
            InputDecision::Confirm if pending => TextAction::None,
            InputDecision::Confirm => TextAction::Confirm,
            InputDecision::NoToken => TextAction::Discard,
        }
    }

    /// Cycle requested by `Prefijo+Y`: human and token errors are reported
    /// before any level changes.
    pub fn cycle(&self, id: &str, has_token: bool, now: Instant) -> Cycle {
        if !self.is_delegated(id) {
            return Cycle::Human;
        }
        if !has_token {
            return Cycle::NoToken;
        }
        match self.effective_level(id, now) {
            Level::Assisted => Cycle::ConfirmPass,
            Level::Autonomous { .. } => Cycle::Set(Level::Manual),
            Level::Manual => Cycle::Set(Level::Assisted),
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

    /// Visible badge: `[manual]` or `[pase 14m]`; assisted has no badge.
    pub fn label(&self, base: &str, id: &str, has_token: bool, now: Instant) -> String {
        if !self.is_delegated(id) {
            return base.to_owned();
        }
        if !has_token {
            return format!("{base} [sin token]");
        }
        match self.effective_level(id, now) {
            Level::Manual => format!("{base} [manual]"),
            Level::Autonomous { until } => {
                let seconds = until.saturating_duration_since(now).as_secs();
                let minutes = seconds.div_ceil(60).max(1);
                format!("{base} [pase {minutes}m]")
            }
            Level::Assisted => base.to_owned(),
        }
    }
}

fn is_control(payload: Payload<'_>) -> bool {
    match payload {
        Payload::Text => false,
        Payload::Keys(key) => {
            key.modifiers.contains(KeyModifiers::CONTROL)
                || matches!(
                    key.code,
                    KeyCode::Esc
                        | KeyCode::Modifier(
                            ModifierKeyCode::LeftControl | ModifierKeyCode::RightControl
                        )
                )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use harpe_server::resources::ResourceUsage;
    use std::time::Duration;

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
            cwd: None,
            title: None,
            declared: None,
        }
    }

    fn infos(ids: &[(&str, bool)]) -> HashMap<String, SessionInfo> {
        ids.iter()
            .map(|(id, delegated)| ((*id).to_owned(), info(id, *delegated)))
            .collect()
    }

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    fn keys(trust: &mut PanelTrust, id: &str, event: &KeyEvent, now: Instant) -> InputDecision {
        trust.decision(id, true, now, Payload::Keys(event))
    }

    fn text(trust: &mut PanelTrust, id: &str, now: Instant) -> InputDecision {
        trust.decision(id, true, now, Payload::Text)
    }

    #[test]
    fn assisted_asks_for_keys_and_text_until_confirmed() {
        let now = Instant::now();
        let mut trust = PanelTrust::new(&infos(&[("del", true)]));
        let plain = key(KeyCode::Char('a'), KeyModifiers::NONE);
        assert_eq!(keys(&mut trust, "del", &plain, now), InputDecision::Confirm);
        assert_eq!(text(&mut trust, "del", now), InputDecision::Confirm);
        trust.confirm("del");
        assert_eq!(keys(&mut trust, "del", &plain, now), InputDecision::Allow);
        assert_eq!(text(&mut trust, "del", now), InputDecision::Allow);
    }

    #[test]
    fn manual_control_keys_always_ask_after_unlock() {
        let now = Instant::now();
        let mut trust = PanelTrust::new(&infos(&[("del", true)]));
        trust.confirm("del");
        trust.set_level("del", Level::Manual);
        for event in [
            key(KeyCode::Char('c'), KeyModifiers::CONTROL),
            key(KeyCode::Char('d'), KeyModifiers::CONTROL),
            key(KeyCode::Char('z'), KeyModifiers::CONTROL),
            key(KeyCode::Esc, KeyModifiers::NONE),
            key(
                KeyCode::Modifier(ModifierKeyCode::LeftControl),
                KeyModifiers::NONE,
            ),
        ] {
            assert_eq!(
                keys(&mut trust, "del", &event, now),
                InputDecision::Confirm,
                "{event:?}"
            );
        }
    }

    #[test]
    fn manual_text_and_plain_keys_are_allowed_after_unlock() {
        let now = Instant::now();
        let mut trust = PanelTrust::new(&infos(&[("del", true)]));
        trust.confirm("del");
        trust.set_level("del", Level::Manual);
        assert_eq!(text(&mut trust, "del", now), InputDecision::Allow);
        assert_eq!(
            keys(
                &mut trust,
                "del",
                &key(KeyCode::Char('a'), KeyModifiers::NONE),
                now
            ),
            InputDecision::Allow
        );
    }

    #[test]
    fn autonomous_allows_before_until_and_falls_to_assisted_at_until() {
        let start = Instant::now();
        let until = start + Duration::from_secs(PASS_SECONDS);
        let mut trust = PanelTrust::new(&infos(&[("del", true)]));
        trust.set_level("del", Level::Autonomous { until });
        let before = until - Duration::from_secs(1);
        assert_eq!(text(&mut trust, "del", before), InputDecision::Allow);
        assert_eq!(
            keys(
                &mut trust,
                "del",
                &key(KeyCode::Char('c'), KeyModifiers::CONTROL),
                before
            ),
            InputDecision::Allow
        );
        assert_eq!(text(&mut trust, "del", until), InputDecision::Confirm);
        assert_eq!(trust.level("del"), Level::Assisted);
    }

    #[test]
    fn human_is_allowed_and_a_missing_token_is_not() {
        let now = Instant::now();
        let mut trust = PanelTrust::new(&infos(&[("del", true), ("hum", false)]));
        assert_eq!(text(&mut trust, "hum", now), InputDecision::Allow);
        assert_eq!(
            keys(
                &mut trust,
                "hum",
                &key(KeyCode::Char('c'), KeyModifiers::CONTROL),
                now
            ),
            InputDecision::Allow
        );
        assert_eq!(
            trust.decision("del", false, now, Payload::Text),
            InputDecision::NoToken
        );
    }

    #[test]
    fn observe_keeps_levels_for_panels_that_stay_and_clears_removed() {
        let now = Instant::now();
        let mut trust = PanelTrust::new(&infos(&[("del", true), ("hum", false)]));
        trust.confirm("del");
        trust.set_level(
            "del",
            Level::Autonomous {
                until: now + Duration::from_secs(PASS_SECONDS),
            },
        );
        trust.observe(&infos(&[("del", true), ("new", true), ("hum", false)]));
        assert_eq!(text(&mut trust, "del", now), InputDecision::Allow);
        assert!(matches!(trust.level("del"), Level::Autonomous { .. }));
        assert_eq!(trust.level("new"), Level::Assisted);

        trust.observe(&infos(&[("new", true), ("hum", false)]));
        assert!(!trust.is_delegated("del"));
        trust.observe(&infos(&[("del", true), ("new", true), ("hum", false)]));
        assert_eq!(text(&mut trust, "del", now), InputDecision::Confirm);
        assert_eq!(trust.level("del"), Level::Assisted);

        // A delegated panel that dies loses its level even if still listed.
        trust.confirm("del");
        trust.set_level("del", Level::Manual);
        let mut dead = info("del", true);
        dead.alive = false;
        let mut listed = infos(&[("new", true), ("hum", false)]);
        listed.insert("del".to_owned(), dead);
        trust.observe(&listed);
        assert!(!trust.is_delegated("del"));
        assert_eq!(trust.level("del"), Level::Assisted);
    }

    #[test]
    fn two_panels_do_not_share_unlock_or_level() {
        let now = Instant::now();
        let mut trust = PanelTrust::new(&infos(&[("a", true), ("b", true)]));
        trust.confirm("a");
        trust.set_level("b", Level::Manual);
        assert_eq!(text(&mut trust, "a", now), InputDecision::Allow);
        assert_eq!(text(&mut trust, "b", now), InputDecision::Confirm);
        assert_eq!(trust.level("a"), Level::Assisted);
        assert_eq!(trust.level("b"), Level::Manual);
    }

    #[test]
    fn cycle_reports_human_token_and_level_steps() {
        let now = Instant::now();
        let mut trust = PanelTrust::new(&infos(&[("del", true), ("hum", false)]));
        assert_eq!(trust.cycle("hum", true, now), Cycle::Human);
        assert_eq!(trust.cycle("del", false, now), Cycle::NoToken);
        assert_eq!(trust.cycle("del", true, now), Cycle::ConfirmPass);
        trust.set_level(
            "del",
            Level::Autonomous {
                until: now + Duration::from_secs(PASS_SECONDS),
            },
        );
        assert_eq!(trust.cycle("del", true, now), Cycle::Set(Level::Manual));
        trust.set_level("del", Level::Manual);
        assert_eq!(trust.cycle("del", true, now), Cycle::Set(Level::Assisted));
    }

    #[test]
    fn label_shows_manual_or_pass_badge_and_assisted_has_none() {
        let now = Instant::now();
        let mut trust = PanelTrust::new(&infos(&[("del", true), ("hum", false)]));
        assert_eq!(trust.label("base", "del", true, now), "base");
        trust.set_level("del", Level::Manual);
        assert_eq!(trust.label("base", "del", true, now), "base [manual]");
        trust.set_level(
            "del",
            Level::Autonomous {
                until: now + Duration::from_secs(PASS_SECONDS),
            },
        );
        assert_eq!(trust.label("base", "del", true, now), "base [pase 15m]");
        assert_eq!(
            trust.label("base", "del", true, now + Duration::from_secs(60)),
            "base [pase 14m]"
        );
        assert_eq!(trust.label("base", "del", false, now), "base [sin token]");
        assert_eq!(trust.label("base", "hum", false, now), "base");
    }

    #[test]
    fn text_action_keeps_a_blocked_message_and_declined_stops_repeats() {
        let now = Instant::now();
        let mut trust = PanelTrust::new(&infos(&[("del", true), ("hum", false)]));
        assert_eq!(
            trust.text_action("del", true, false, false, now),
            TextAction::None
        );
        assert_eq!(
            trust.text_action("del", true, true, false, now),
            TextAction::Confirm
        );
        assert_eq!(
            trust.text_action("del", true, true, true, now),
            TextAction::None
        );
        assert_eq!(
            trust.text_action("del", false, true, false, now),
            TextAction::Discard
        );
        assert_eq!(
            trust.text_action("hum", true, true, false, now),
            TextAction::Send
        );

        trust.decline("del");
        assert_eq!(
            trust.text_action("del", true, true, false, now),
            TextAction::None
        );
        trust.allow_retry("del");
        assert_eq!(
            trust.text_action("del", true, true, false, now),
            TextAction::Confirm
        );
        trust.confirm("del");
        assert_eq!(
            trust.text_action("del", true, true, false, now),
            TextAction::Send
        );
    }

    #[test]
    fn one_line_and_multiline_queues_use_the_same_text_gate() {
        use crate::queue::Queue;

        let now = Instant::now();
        let mut trust = PanelTrust::new(&infos(&[("del", true)]));
        let mut one = Queue::default();
        one.enqueue("uno").unwrap();
        let mut multi = Queue::default();
        multi.enqueue("uno\ndos").unwrap();
        assert_eq!(
            trust.text_action("del", true, one.ready("Done"), false, now),
            TextAction::Confirm
        );
        assert_eq!(
            trust.text_action("del", true, multi.ready("Done"), false, now),
            TextAction::Confirm
        );
        trust.confirm("del");
        assert_eq!(
            trust.text_action("del", true, one.ready("Done"), false, now),
            TextAction::Send
        );
        assert_eq!(
            trust.text_action("del", true, multi.ready("Done"), false, now),
            TextAction::Send
        );
    }

    #[test]
    fn expiring_a_pass_only_reports_once_and_keeps_the_unlock() {
        let start = Instant::now();
        let until = start + Duration::from_secs(PASS_SECONDS);
        let mut trust = PanelTrust::new(&infos(&[("del", true)]));
        trust.confirm("del");
        trust.set_level("del", Level::Autonomous { until });
        assert!(trust.expire("del", until));
        assert_eq!(trust.level("del"), Level::Assisted);
        assert!(!trust.expire("del", until));
        assert_eq!(text(&mut trust, "del", until), InputDecision::Allow);
    }

    #[test]
    fn a_level_change_releases_a_declined_queue() {
        let mut trust = PanelTrust::new(&infos(&[("del", true)]));
        let now = Instant::now();
        trust.decline("del");
        assert_eq!(
            trust.text_action("del", true, true, false, now),
            TextAction::None
        );
        trust.set_level(
            "del",
            Level::Autonomous {
                until: now + Duration::from_secs(PASS_SECONDS),
            },
        );
        assert_eq!(
            trust.text_action("del", true, true, false, now),
            TextAction::Send
        );
    }

    #[test]
    fn the_expiry_notice_names_the_panel() {
        assert_eq!(expired_notice("fan2"), "confianza: fan2 volvió a asistido");
    }
}

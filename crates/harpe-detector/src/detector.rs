//! Detector facade. State is recomputed on every input: plugin events win, and
//! screen heuristics are used only while no plugin state is in effect.

use harpe_emulator::{Emulator, ScreenSnapshot};

use crate::plugin_events;
use crate::rules::HeuristicsConfig;
use crate::state::{AgentState, SignalSource, Transition};

pub struct Detector {
    emulator: Emulator,
    config: HeuristicsConfig,
    state: AgentState,
    now_ms: u64,
    transitions: Vec<Transition>,
    plugin_state: Option<(AgentState, String)>,
    session_filter: Option<String>,
}

impl Detector {
    pub fn new(cols: u16, rows: u16, config: HeuristicsConfig) -> Self {
        Self {
            emulator: Emulator::new(cols, rows, 10_000),
            config,
            state: AgentState::Unknown,
            now_ms: 0,
            transitions: Vec::new(),
            plugin_state: None,
            session_filter: None,
        }
    }

    pub fn with_default_config(cols: u16, rows: u16) -> Self {
        Self::new(cols, rows, HeuristicsConfig::embedded())
    }

    /// Ignore events from other sessions; the V2 plugin subscribes to all of them.
    pub fn with_session_filter(mut self, session_id: impl Into<String>) -> Self {
        self.session_filter = Some(session_id.into());
        self
    }

    pub fn set_time_ms(&mut self, t_ms: u64) {
        self.now_ms = t_ms;
    }

    /// Propagate a resize to the emulator and recompute the heuristic state.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.emulator.resize(cols, rows);
        self.recompute_heuristic();
    }

    /// Feed PTY output to the emulator and recompute the heuristic state.
    pub fn feed_bytes(&mut self, bytes: &[u8]) {
        if !bytes.is_empty() {
            let _ = self.emulator.process(bytes);
        }
        self.recompute_heuristic();
    }

    /// Feed a plugin event (raw JSON or a `{kind, payload}` recorder line).
    pub fn feed_event(&mut self, event_json: &str) {
        let Ok(signal) = plugin_events::parse_event(event_json) else {
            return;
        };
        if let (Some(expected), Some(actual)) = (&self.session_filter, &signal.session_id) {
            if expected != actual {
                return;
            }
        }
        if let Some(state) = signal.state {
            self.plugin_state = Some((state, signal.rule.clone()));
            self.recompute_plugin(&signal.rule);
        }
    }

    /// Process death does not produce a plugin event (base document, 13.4).
    pub fn mark_closed(&mut self) {
        self.plugin_state = Some((AgentState::Closed, "process_exit".into()));
        self.recompute_plugin("process_exit");
    }

    pub fn state(&self) -> AgentState {
        self.state
    }

    pub fn transitions(&self) -> &[Transition] {
        &self.transitions
    }

    pub fn snapshot(&self) -> ScreenSnapshot {
        self.emulator.snapshot()
    }

    pub fn config(&self) -> &HeuristicsConfig {
        &self.config
    }

    /// Replace the rules at runtime, for tuning without a rebuild.
    pub fn set_config(&mut self, config: HeuristicsConfig) {
        self.config = config;
        self.recompute_heuristic();
    }

    fn recompute_heuristic(&mut self) {
        if self.plugin_state.is_some() {
            return;
        }
        let matched = {
            let snapshot = self.emulator.snapshot();
            self.config
                .evaluate(&snapshot)
                .map(|(rule, state)| (state, rule.id.clone()))
        };
        let Some((state, rule)) = matched else {
            return;
        };
        self.transition_to(state, SignalSource::Heuristic, rule);
    }

    fn recompute_plugin(&mut self, rule: &str) {
        let Some((state, _)) = self.plugin_state else {
            return;
        };
        self.transition_to(state, SignalSource::Plugin, rule.to_owned());
    }

    fn transition_to(&mut self, to: AgentState, source: SignalSource, rule: String) {
        if to == self.state {
            return;
        }
        let from = self.state;
        self.state = to;
        self.transitions.push(Transition {
            at_ms: self.now_ms,
            from,
            to,
            source,
            rule,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{HeuristicRule, ScreenMatch, TextMatch};

    fn config(state: AgentState, text: &str) -> HeuristicsConfig {
        HeuristicsConfig {
            version: 1,
            rules: vec![HeuristicRule {
                id: "r".into(),
                state,
                priority: 1,
                source: "test".into(),
                description: String::new(),
                screen: ScreenMatch::default(),
                text: TextMatch {
                    any: vec![text.into()],
                    ..Default::default()
                },
            }],
        }
    }

    #[test]
    fn plugin_overrides_heuristic() {
        let mut detector = Detector::new(80, 24, config(AgentState::Done, "DONE"));
        detector.feed_bytes(b"DONE");
        assert_eq!(detector.state(), AgentState::Done);
        detector.feed_event(r#"{"type":"session.execution.started","data":{"sessionID":"s"}}"#);
        detector.feed_bytes(b"DONE");
        assert_eq!(detector.state(), AgentState::Working);
        assert_eq!(detector.transitions().len(), 2);
        assert_eq!(detector.transitions()[1].source, SignalSource::Plugin);
    }

    #[test]
    fn session_filter_ignores_other_sessions() {
        let mut detector =
            Detector::new(80, 24, HeuristicsConfig::embedded()).with_session_filter("s1");
        detector.feed_event(r#"{"type":"session.execution.failed","data":{"sessionID":"s2"}}"#);
        assert_eq!(detector.state(), AgentState::Unknown);
    }

    #[test]
    fn closed_on_process_exit() {
        let mut detector = Detector::new(80, 24, HeuristicsConfig::embedded());
        detector.mark_closed();
        assert_eq!(detector.state(), AgentState::Closed);
    }

    #[test]
    fn config_can_be_replaced_at_runtime() {
        let mut detector = Detector::new(80, 24, HeuristicsConfig::embedded());
        detector.set_config(config(AgentState::WaitingPermission, "PLEASE"));
        detector.feed_bytes(b"PLEASE");
        assert_eq!(detector.state(), AgentState::WaitingPermission);
    }
}

//! Detector facade. State is recomputed on every input: plugin events win over
//! a status declared through OSC 7501, and screen heuristics are used only
//! while neither of them is in effect.

use harpe_emulator::{Emulator, ScreenSnapshot};

use crate::plugin_events;
use crate::rules::HeuristicsConfig;
use crate::state::{AgentState, Declared, DeclaredKind, DeclaredState, SignalSource, Transition};

/// A declaration older than this is dropped and the last heuristic returns.
pub const DECLARED_TTL_MS: u64 = 600_000;
/// The longest OSC 7501 body (the whole sequence, terminator aside).
const MAX_DECLARED_BODY: usize = 4096;
/// A message shown to a person is bounded like every other text.
const MAX_DECLARED_TEXT: usize = 120;
/// The body of `OSC 7501;` after `ESC ]`.
const OSC_PREFIX: &[u8] = b"7501;";
/// Fixed answer to `OSC 7501;?`, exactly as the spec writes it.
const DETECTION_REPLY: &[u8] =
    b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\";

/// What one complete OSC 7501 body means.
enum ScanReport {
    /// `?`: the program asks what this terminal supports.
    Query,
    /// `state=clear`: drop the record.
    Clear,
    /// A full report for the root record.
    Declared {
        state: DeclaredState,
        kind: Option<DeclaredKind>,
        msg: Option<String>,
    },
}

/// Incremental scanner for `ESC ] 7501 ; … ST`, tolerant of chunk splits.
///
/// Both OSC terminators are accepted: `ESC \` and `BEL` (the common one, also
/// what `vte` accepts). Bytes that are not part of a completed OSC 7501 go to
/// the emulator; the accepted sequence (or a malformed one) does not: an
/// aborted report must not reach the screen.
struct Scanner {
    mode: Mode,
    /// Body bytes after `ESC ]` while the `7501;` prefix is being matched.
    prefix: Vec<u8>,
    body: Vec<u8>,
    /// Bytes left before a discard of a malformed sequence gives up.
    discard_left: usize,
    discard_esc: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Ground,
    /// ESC seen, waiting for `]`.
    Esc,
    /// After `ESC ]`, matching `7501;`.
    Prefix,
    /// Inside the body, until `ESC` or until the sequence aborts.
    Body,
    /// ESC seen inside the body: only `\` closes the sequence.
    BodyEsc,
    /// A malformed sequence: drop until its `ST`, bounded.
    Discard,
}

impl Scanner {
    fn new() -> Self {
        Self {
            mode: Mode::Ground,
            prefix: Vec::new(),
            body: Vec::new(),
            discard_left: 0,
            discard_esc: false,
        }
    }

    fn abort(&mut self) {
        self.body.clear();
        self.mode = Mode::Discard;
        self.discard_left = MAX_DECLARED_BODY;
        self.discard_esc = false;
    }

    /// Split a chunk into emulator bytes and complete report bodies. A split
    /// between `ESC` and `]`, inside the body or between `ESC` and `\` keeps
    /// the state for the next call.
    fn feed(&mut self, chunk: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
        let mut out = Vec::with_capacity(chunk.len());
        let mut reports = Vec::new();
        for &byte in chunk {
            match self.mode {
                Mode::Ground => {
                    if byte == b'\x1b' {
                        self.mode = Mode::Esc;
                    } else {
                        out.push(byte);
                    }
                }
                Mode::Esc => {
                    if byte == b']' {
                        self.prefix.clear();
                        self.mode = Mode::Prefix;
                    } else if byte == b'\x1b' {
                        // A new escape starts here; the previous one is text.
                        out.push(b'\x1b');
                    } else {
                        out.extend_from_slice(&[b'\x1b', byte]);
                        self.mode = Mode::Ground;
                    }
                }
                Mode::Prefix => {
                    if self.prefix.len() < OSC_PREFIX.len() && OSC_PREFIX[self.prefix.len()] == byte
                    {
                        self.prefix.push(byte);
                        if self.prefix.len() == OSC_PREFIX.len() {
                            self.body.clear();
                            self.mode = Mode::Body;
                        }
                    } else {
                        // Another OSC: replay what we held and get out of the way.
                        out.extend_from_slice(b"\x1b]");
                        out.extend_from_slice(&self.prefix);
                        out.push(byte);
                        self.mode = Mode::Ground;
                    }
                }
                Mode::Body => {
                    if byte == b'\x1b' {
                        self.mode = Mode::BodyEsc;
                    } else if byte == 0x07 {
                        // BEL is a valid OSC terminator, the same path as ST.
                        reports.push(std::mem::take(&mut self.body));
                        self.mode = Mode::Ground;
                    } else if byte.is_ascii_control() || self.body.len() >= MAX_DECLARED_BODY {
                        // A control inside the body (BEL aside) or a body too
                        // long: abort.
                        self.abort();
                    } else {
                        self.body.push(byte);
                    }
                }
                Mode::BodyEsc => {
                    if byte == b'\\' {
                        reports.push(std::mem::take(&mut self.body));
                        self.mode = Mode::Ground;
                    } else if byte == 0x07 {
                        // `ESC BEL` is not a terminator, but BEL still ends the
                        // sequence: the body is dropped and output resumes.
                        self.body.clear();
                        self.mode = Mode::Ground;
                    } else {
                        // `ESC` not followed by `\`: abort without declaring.
                        self.abort();
                    }
                }
                Mode::Discard => {
                    self.discard_left = self.discard_left.saturating_sub(1);
                    if byte == 0x07 {
                        // A malformed sequence closed with BEL ends here too:
                        // the next output must reach the program.
                        self.discard_esc = false;
                        self.mode = Mode::Ground;
                    } else if byte == b'\x1b' {
                        self.discard_esc = true;
                    } else if self.discard_esc && byte == b'\\' {
                        self.discard_esc = false;
                        self.mode = Mode::Ground;
                    } else {
                        self.discard_esc = false;
                    }
                    if self.discard_left == 0 {
                        self.mode = Mode::Ground;
                    }
                }
            }
        }
        (out, reports)
    }
}

/// Parse one OSC 7501 body. `None` means the report is discarded.
fn scan_report(body: &[u8]) -> Option<ScanReport> {
    if body == b"?" {
        return Some(ScanReport::Query);
    }
    let text = std::str::from_utf8(body).ok()?;
    let mut seen = std::collections::HashSet::new();
    let mut state = None;
    let mut clear = false;
    let mut kind = None;
    let mut msg = None;
    // Pairs are separated by `:` as the spec says; a `;` is accepted too, so a
    // shell that spells the separators like the prose in the spec still works.
    for pair in text.split([':', ';']) {
        // A pair without `=` is malformed: the whole report is discarded.
        let (key, value) = pair.split_once('=')?;
        // A repeated key, `state` included, is malformed as well.
        if !seen.insert(key) {
            return None;
        }
        match key {
            "state" if value == "clear" => clear = true,
            "state" => state = DeclaredState::parse(value),
            "kind" => kind = Some(DeclaredKind::parse(value)),
            "msg" => msg = decode_text(value)?,
            "title" => {
                // Validated like `msg`, but this slice shows only the message.
                let _ = decode_text(value)?;
            }
            // A sub-record must never overwrite the root.
            "id" => return None,
            // `app` and `progress` are ignored in this slice.
            _ => {}
        }
    }
    if clear {
        return Some(ScanReport::Clear);
    }
    // `state` is required; an unknown value discards the whole report.
    let state = state?;
    Some(ScanReport::Declared {
        state,
        kind: kind.filter(|_| state == DeclaredState::Blocked),
        msg,
    })
}

/// Decode strict base64 (padding optional) into clean, bounded text.
fn decode_text(value: &str) -> Option<Option<String>> {
    if value.is_empty() {
        return Some(None);
    }
    use base64::Engine as _;
    let trimmed = value.trim_end_matches('=');
    let bytes = base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(trimmed)
        .ok()?;
    let text = String::from_utf8(bytes).ok()?;
    if text.chars().any(char::is_control) {
        return None;
    }
    if text.is_empty() {
        return Some(None);
    }
    Some(Some(bound_text(&text)))
}

/// Controls out, at most `MAX_DECLARED_TEXT` characters with an ellipsis.
fn bound_text(text: &str) -> String {
    let count = text.chars().count();
    if count <= MAX_DECLARED_TEXT {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(MAX_DECLARED_TEXT - 1).collect();
    short.push('…');
    short
}

pub struct Detector {
    emulator: Emulator,
    config: HeuristicsConfig,
    state: AgentState,
    /// The last heuristic answer, kept while a plugin or declared state wins so
    /// expiry can return to it without re-reading the screen.
    heuristic: (AgentState, String),
    now_ms: u64,
    transitions: Vec<Transition>,
    plugin_state: Option<(AgentState, String)>,
    declared: Option<Declared>,
    scanner: Scanner,
    detection_reply: Option<Vec<u8>>,
    session_filter: Option<String>,
}

impl Detector {
    pub fn new(cols: u16, rows: u16, config: HeuristicsConfig) -> Self {
        Self {
            emulator: Emulator::new(cols, rows, 10_000),
            config,
            state: AgentState::Unknown,
            heuristic: (AgentState::Unknown, "unknown".to_owned()),
            now_ms: 0,
            transitions: Vec::new(),
            plugin_state: None,
            declared: None,
            scanner: Scanner::new(),
            detection_reply: None,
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

    /// Feed PTY output: scan for OSC 7501, give the rest to the emulator and
    /// recompute the effective state.
    pub fn feed_bytes(&mut self, bytes: &[u8]) {
        if !bytes.is_empty() {
            let (out, bodies) = self.scanner.feed(bytes);
            if !out.is_empty() {
                let _ = self.emulator.process(&out);
            }
            for body in bodies {
                match scan_report(&body) {
                    Some(ScanReport::Query) => {
                        self.detection_reply = Some(DETECTION_REPLY.to_vec());
                    }
                    Some(ScanReport::Clear) => self.declared = None,
                    Some(ScanReport::Declared { state, kind, msg }) => {
                        self.declared = Some(Declared {
                            state,
                            kind,
                            msg,
                            at: self.now_ms,
                        });
                    }
                    None => {}
                }
            }
        }
        self.expire_declared();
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
            self.refresh();
        }
    }

    /// Process death does not produce a plugin event (base document, 13.4).
    /// A `working` or `blocked` declaration disappears with the process;
    /// `done` and `error` stay.
    pub fn mark_closed(&mut self) {
        if self
            .declared
            .as_ref()
            .is_some_and(|d| matches!(d.state, DeclaredState::Working | DeclaredState::Blocked))
        {
            self.declared = None;
        }
        self.plugin_state = Some((AgentState::Closed, "process_exit".into()));
        self.refresh();
    }

    pub fn state(&self) -> AgentState {
        self.state
    }

    /// The current declaration, if any, after dropping an expired one. The
    /// state follows the same rule as everything else, so the last heuristic
    /// comes back when it expires.
    pub fn declared(&mut self) -> Option<Declared> {
        self.expire_declared();
        self.refresh();
        self.declared.clone()
    }

    /// The answer to the last `OSC 7501;?`, taken once so the server can write
    /// it to the PTY exactly once.
    pub fn take_detection_reply(&mut self) -> Option<Vec<u8>> {
        self.detection_reply.take()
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

    fn expire_declared(&mut self) {
        if self
            .declared
            .as_ref()
            .is_some_and(|d| self.now_ms.saturating_sub(d.at) >= DECLARED_TTL_MS)
        {
            self.declared = None;
        }
    }

    fn recompute_heuristic(&mut self) {
        let matched = {
            let snapshot = self.emulator.snapshot();
            self.config
                .evaluate(&snapshot)
                .map(|(rule, state)| (state, rule.id.clone()))
        };
        if let Some((state, rule)) = matched {
            self.heuristic = (state, rule);
        }
        self.refresh();
    }

    fn refresh(&mut self) {
        if let Some((state, rule)) = self.plugin_state.clone() {
            self.transition_to(state, SignalSource::Plugin, rule);
        } else if let Some(declared) = self.declared.as_ref() {
            self.transition_to(
                declared.state.agent_state(),
                SignalSource::Declared,
                "declared".to_owned(),
            );
        } else {
            let (state, rule) = self.heuristic.clone();
            self.transition_to(state, SignalSource::Heuristic, rule);
        }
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

    fn report(body: &str) -> Vec<u8> {
        format!("\x1b]7501;{body}\x1b\\").into_bytes()
    }

    fn harpe() -> Detector {
        Detector::new(80, 24, HeuristicsConfig::embedded())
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

    /// AC-1: the scanner accepts a whole report and the same report split at
    /// the three awkward places, ignores foreign OSCs and aborts on garbage
    /// without declaring or writing it to the emulator.
    #[test]
    fn declared_survives_split_chunks_and_aborts_on_garbage() {
        let body = report("state=working");
        let whole = {
            let mut detector = harpe();
            detector.feed_bytes(&body);
            detector.declared()
        };
        assert_eq!(
            whole.as_ref().map(|d| d.state),
            Some(DeclaredState::Working),
            "{whole:?}"
        );
        // Split after ESC, inside the body, and between ESC and `\`.
        for cut in [1, 8, body.len() - 1] {
            let mut detector = harpe();
            detector.feed_bytes(&body[..cut]);
            detector.feed_bytes(&body[cut..]);
            assert_eq!(
                detector.declared().map(|d| d.state),
                Some(DeclaredState::Working),
                "corte en {cut}"
            );
        }
        // A foreign OSC (window title) neither declares nor clears.
        let mut detector = harpe();
        detector.feed_bytes(&report("state=working"));
        detector.feed_bytes(b"\x1b]0;un titulo\x07");
        detector.feed_bytes(&report("state=error"));
        assert_eq!(
            detector.declared().map(|d| d.state),
            Some(DeclaredState::Error)
        );

        // Garbage: a control in the body, an ESC not followed by `\`, and a
        // body over the cap. None declares and none reaches the emulator.
        for garbage in [
            b"\x1b]7501;state=working\x01".to_vec(),
            b"\x1b]7501;state=working\x1bX".to_vec(),
            {
                let mut long = b"\x1b]7501;state=working:".to_vec();
                long.extend(std::iter::repeat_n(b'a', MAX_DECLARED_BODY + 8));
                long.extend_from_slice(b"\x1b\\");
                long
            },
        ] {
            let mut detector = harpe();
            detector.feed_bytes(&report("state=done"));
            let before = detector.snapshot().bytes_processed;
            detector.feed_bytes(&garbage);
            assert_eq!(
                detector.declared().map(|d| d.state),
                Some(DeclaredState::Done),
                "{}",
                String::from_utf8_lossy(&garbage[..garbage.len().min(40)])
            );
            assert_eq!(
                detector.snapshot().bytes_processed,
                before,
                "la basura no llega al emulador"
            );
        }
    }

    /// AC-2: every state maps to its agent state, an unknown or missing
    /// `state` discards the report and keeps the previous declaration.
    #[test]
    fn declared_state_mapping_is_total_or_ignored() {
        for (declared, agent) in [
            ("idle", AgentState::Done),
            ("working", AgentState::Working),
            ("done", AgentState::Done),
            ("blocked", AgentState::Blocked),
            ("error", AgentState::Error),
        ] {
            let mut detector = harpe();
            detector.feed_bytes(&report("state=working"));
            detector.feed_bytes(&report(&format!("state={declared}")));
            assert_eq!(detector.state(), agent, "state={declared}");
            assert_eq!(
                detector.declared().map(|d| d.state.as_str()),
                Some(declared)
            );
        }
        let mut detector = harpe();
        detector.feed_bytes(&report("state=done"));
        for ignored in ["kind=permission", "state=raro", "msg="] {
            detector.feed_bytes(&report(ignored));
            assert_eq!(
                detector.declared().map(|d| d.state),
                Some(DeclaredState::Done),
                "{ignored}"
            );
        }
        let mut detector = harpe();
        detector.feed_bytes(&report("state=blocked"));
        assert_eq!(detector.state(), AgentState::Blocked);
        detector.feed_bytes(&report("state=clear"));
        assert!(detector.declared().is_none());
        // With no plugin, the heuristic (unknown here) comes back.
        assert_eq!(detector.state(), AgentState::Unknown);
    }

    /// AC-3: pairs and base64 are strict; `msg` is bounded, `kind` only counts
    /// with `blocked`, and a report with `id` never overwrites the root.
    #[test]
    fn pairs_base64_and_limits_are_strict() {
        let mut detector = harpe();
        // Padding optional; controls or invalid base64 discard the report.
        detector.feed_bytes(&report("state=blocked:kind=permission:msg=SG9sYQ"));
        let declared = detector.declared().expect("declarado");
        assert_eq!(declared.state, DeclaredState::Blocked);
        assert_eq!(declared.kind, Some(DeclaredKind::Permission));
        assert_eq!(declared.msg.as_deref(), Some("Hola"));

        detector.feed_bytes(&report("state=blocked:kind=question:msg=SG9sYQ=="));
        assert_eq!(
            detector.declared().and_then(|d| d.msg),
            Some("Hola".to_owned())
        );

        for bad in [
            "state=working:msg=@@no-es-base64@@",
            "state=working:msg=SG9sYQ==:title=@@no-es-base64@@",
        ] {
            let mut detector = harpe();
            detector.feed_bytes(&report("state=done"));
            detector.feed_bytes(&report(bad));
            assert_eq!(
                detector.declared().map(|d| d.state),
                Some(DeclaredState::Done),
                "{bad}"
            );
        }
        // `kind` outside `blocked` is ignored, not an error.
        let mut detector = harpe();
        detector.feed_bytes(&report("state=done"));
        detector.feed_bytes(&report("state=working:kind=permission"));
        let declared = detector.declared().expect("declarado");
        assert_eq!(declared.state, DeclaredState::Working);
        assert_eq!(declared.kind, None);

        // Control characters are refused by base64 text.
        let mut detector = harpe();
        detector.feed_bytes(&report("state=done"));
        detector.feed_bytes(&report("state=working:msg=SGVsbG8BCg=="));
        assert_eq!(
            detector.declared().map(|d| d.state),
            Some(DeclaredState::Done)
        );

        // Long messages are cut, not rejected.
        use base64::Engine as _;
        let long = "a".repeat(200);
        let encoded = base64::engine::general_purpose::STANDARD_NO_PAD.encode(long.as_bytes());
        let mut detector = harpe();
        detector.feed_bytes(&report(&format!("state=done:msg={encoded}")));
        let msg = detector.declared().and_then(|d| d.msg).expect("msg");
        assert_eq!(msg.chars().count(), MAX_DECLARED_TEXT);
        assert!(msg.ends_with('…'));

        // A sub-record does not touch the root.
        let mut detector = harpe();
        detector.feed_bytes(&report("state=done"));
        detector.feed_bytes(&report("state=error:id=deploy/eu"));
        assert_eq!(
            detector.declared().map(|d| d.state),
            Some(DeclaredState::Done)
        );

        // A malformed pair, a repeated key or `clear` with another state
        // discard the whole report and keep the previous declaration.
        for bad in [
            "state=working:state=done",
            "state=clear:state=done",
            "state=working:pares",
            "state=working:msg=SG9sYQ==:msg=SG9sYQ==",
            "state=clear:kind=permission",
        ] {
            let mut detector = harpe();
            detector.feed_bytes(&report("state=error"));
            detector.feed_bytes(&report(bad));
            let expected = if bad == "state=clear:kind=permission" {
                None
            } else {
                Some(DeclaredState::Error)
            };
            assert_eq!(detector.declared().map(|d| d.state), expected, "{bad}");
        }
    }

    /// BEL closes an OSC 7501 report exactly like `ESC \`, and the output that
    /// follows still reaches the emulator.
    #[test]
    fn bel_is_a_valid_terminator_and_keeps_the_next_output() {
        let mut detector = harpe();
        let before = detector.snapshot().bytes_processed;
        detector.feed_bytes(b"\x1b]7501;state=working\x07");
        assert_eq!(
            detector.declared().map(|d| d.state),
            Some(DeclaredState::Working)
        );
        assert_eq!(
            detector.snapshot().bytes_processed,
            before,
            "el reporte no llega al emulador"
        );
        detector.feed_bytes(b"hola");
        assert_eq!(
            detector.snapshot().bytes_processed,
            before + 4,
            "la salida siguiente sigue"
        );
    }

    /// A malformed report closed with BEL must not keep the scanner discarding
    /// the next output: only the report is dropped.
    #[test]
    fn a_malformed_report_closed_with_bel_leaves_the_next_output() {
        let mut detector = harpe();
        detector.feed_bytes(&report("state=done"));
        let before = detector.snapshot().bytes_processed;
        let mut garbage = b"\x1b]7501;state=working:".to_vec();
        garbage.extend(std::iter::repeat_n(b'a', MAX_DECLARED_BODY + 5));
        garbage.push(0x07);
        detector.feed_bytes(&garbage);
        assert_eq!(
            detector.declared().map(|d| d.state),
            Some(DeclaredState::Done)
        );
        detector.feed_bytes(b"hola");
        assert_eq!(
            detector.snapshot().bytes_processed,
            before + 4,
            "la salida posterior llega al emulador"
        );
    }

    /// AC-4: the declaration expires after ten minutes, a new report refreshes
    /// it, and `clear` removes it before the TTL.
    #[test]
    fn declared_expires_after_ten_minutes_and_falls_back() {
        let mut detector = Detector::new(80, 24, config(AgentState::Working, "WORK"));
        detector.feed_bytes(b"WORK");
        assert_eq!(detector.state(), AgentState::Working);
        detector.set_time_ms(1_000);
        detector.feed_bytes(&report("state=done"));
        assert_eq!(detector.state(), AgentState::Done);

        detector.set_time_ms(1_000 + DECLARED_TTL_MS - 1);
        assert_eq!(
            detector.declared().map(|d| d.state),
            Some(DeclaredState::Done)
        );
        // The last heuristic comes back at the boundary.
        detector.set_time_ms(1_000 + DECLARED_TTL_MS);
        assert!(detector.declared().is_none());
        assert_eq!(detector.state(), AgentState::Working);
        assert_eq!(
            detector.transitions().last().map(|t| t.source.clone()),
            Some(SignalSource::Heuristic)
        );

        // A fresh report restarts the clock.
        detector.feed_bytes(&report("state=done"));
        detector.set_time_ms(1_000 + DECLARED_TTL_MS + 500_000);
        assert!(detector.declared().is_some());
        detector.feed_bytes(&report("state=clear"));
        assert!(detector.declared().is_none());
    }

    /// AC-5: the order is plugin > declared > heuristic. A permission prompt
    /// from the plugin wins over a declared `working` (which is still
    /// exposed), and a declared state wins over the heuristic.
    #[test]
    fn plugin_beats_declared_beats_heuristic() {
        let mut detector = Detector::new(80, 24, config(AgentState::Done, "DONE"));
        detector.feed_bytes(b"DONE");
        assert_eq!(detector.state(), AgentState::Done);
        detector.feed_bytes(&report("state=working"));
        assert_eq!(detector.state(), AgentState::Working);

        detector.feed_event(r#"{"type":"permission.asked","data":{"sessionID":"s"}}"#);
        assert_eq!(detector.state(), AgentState::WaitingPermission);
        assert_eq!(
            detector.declared().map(|d| d.state),
            Some(DeclaredState::Working)
        );
        assert_eq!(
            detector.transitions().last().map(|t| t.source.clone()),
            Some(SignalSource::Plugin)
        );
        // Clearing the declaration does not drop a plugin state.
        detector.feed_bytes(&report("state=clear"));
        assert_eq!(detector.state(), AgentState::WaitingPermission);

        // With no plugin, the declared state wins and its clear returns to the
        // last heuristic.
        let mut detector = Detector::new(80, 24, config(AgentState::Done, "DONE"));
        detector.feed_bytes(b"DONE");
        detector.feed_bytes(&report("state=blocked"));
        assert_eq!(detector.state(), AgentState::Blocked);
        detector.feed_bytes(&report("state=clear"));
        assert_eq!(detector.state(), AgentState::Done);
        assert_eq!(
            detector.transitions().last().map(|t| t.source.clone()),
            Some(SignalSource::Heuristic)
        );
    }

    /// Process death drops `working` and `blocked` declarations and keeps
    /// `done`/`error`, as the spec says.
    #[test]
    fn mark_closed_drops_working_and_blocked_but_keeps_done_and_error() {
        for (declared, kept) in [
            ("working", false),
            ("blocked", false),
            ("done", true),
            ("error", true),
        ] {
            let mut detector = harpe();
            detector.feed_bytes(&report(&format!("state={declared}")));
            detector.mark_closed();
            assert_eq!(detector.state(), AgentState::Closed);
            assert_eq!(detector.declared().is_some(), kept, "declarado {declared}");
        }
    }

    /// AC-13: the query answer is fixed and survives a split `?`.
    #[test]
    fn detection_reply_is_fixed_and_split_safe() {
        let mut detector = harpe();
        assert!(detector.take_detection_reply().is_none());
        detector.feed_bytes(b"\x1b]7501;?");
        assert!(detector.take_detection_reply().is_none());
        detector.feed_bytes(b"\x1b\\");
        let reply = detector.take_detection_reply().expect("respuesta");
        assert_eq!(
            reply,
            b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\".to_vec()
        );
        // The query is not a state and does not reach the emulator.
        assert!(detector.declared().is_none());
        assert!(detector.take_detection_reply().is_none());
    }
}

//! Read-only annotation status for the agent sidebar and the mux title.
//!
//! Reviewer findings live in a hand-editable JSON file next to the other flow
//! artifacts. This module counts severities and pairs them with the current
//! review hash; it never copies notes or file paths into a title, writes files,
//! runs checks, calls a model or changes the daemon protocol.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use harpe_review::{FindingLevel, Findings};
use serde::Serialize;

/// Conventional, hand-editable findings file under the flow directory.
pub const FINDINGS_FILE: &str = "review-findings.json";
const MAX_ERROR_CHARS: usize = 160;
const HASH_CHARS: usize = 8;

/// Which severities a pane title counts. `High` is the focused view: only
/// `alto` and `medio` findings matter there, while `low` stays in the stored
/// observation. It never changes the file or the sidebar detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationSeverity {
    #[default]
    All,
    High,
}

impl AnnotationSeverity {
    /// The count shown by a compact marker for this view.
    pub fn count(self, view: &AnnotationView) -> usize {
        match self {
            Self::All => view.findings,
            Self::High => view.high + view.medium,
        }
    }
}

/// Bounded summary of one reviewer-authored findings file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AnnotationView {
    pub findings: usize,
    pub high: usize,
    pub medium: usize,
    pub low: usize,
    /// Short hash of the candidate currently reviewed, not from the findings.
    pub candidate: String,
}

/// What the dashboard knows about annotations. Errors are data: a broken
/// findings file must not hide the PTY state or crash the sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnnotationStatus {
    /// The effective profile turned this piece off.
    Off,
    /// No reviewer findings file yet.
    NoFindings,
    Ready(AnnotationView),
    Error {
        message: String,
    },
}

fn bound_message(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect();
    if clean.chars().count() <= MAX_ERROR_CHARS {
        return clean;
    }
    let keep = MAX_ERROR_CHARS.saturating_sub(1);
    let mut short: String = clean.chars().take(keep).collect();
    short.push('…');
    short
}

fn short_candidate(candidate: Option<&str>) -> String {
    let Some(text) = candidate else {
        return "sin candidato".to_owned();
    };
    if text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        text[..HASH_CHARS].to_ascii_lowercase()
    } else {
        "sin candidato".to_owned()
    }
}

/// Read and validate the findings file. It is the same file `harpe review
/// annotate --findings` accepts; the sidebar only reads it.
pub fn observe(dir: &Path, candidate: Option<&str>) -> AnnotationStatus {
    let path = dir.join(FINDINGS_FILE);
    if !path.exists() {
        return AnnotationStatus::NoFindings;
    }
    let result = (|| -> anyhow::Result<AnnotationView> {
        let findings = Findings::read_file(&path)?;
        let mut high = 0;
        let mut medium = 0;
        let mut low = 0;
        for finding in &findings.findings {
            match finding.severity {
                FindingLevel::Alto => high += 1,
                FindingLevel::Medio => medium += 1,
                FindingLevel::Bajo => low += 1,
            }
        }
        Ok(AnnotationView {
            findings: findings.findings.len(),
            high,
            medium,
            low,
            candidate: short_candidate(candidate),
        })
    })();
    match result {
        Ok(view) => AnnotationStatus::Ready(view),
        Err(error) => AnnotationStatus::Error {
            message: bound_message(&format!("{error:#}")),
        },
    }
}

/// Compact pane-title marker for a chosen severity view. It is a count, never
/// a note or a file name.
pub fn marker_with(status: &AnnotationStatus, severity: AnnotationSeverity) -> String {
    match status {
        AnnotationStatus::Ready(view) => format!(" a:{}", severity.count(view)),
        _ => String::new(),
    }
}

/// Default marker for the agent sidebar: every finding counts.
pub fn marker(status: &AnnotationStatus) -> String {
    marker_with(status, AnnotationSeverity::All)
}

/// One-line description for the detail pane.
pub fn format_annotations(status: &AnnotationStatus) -> String {
    match status {
        AnnotationStatus::Off => "off".to_owned(),
        AnnotationStatus::NoFindings => "sin anotaciones".to_owned(),
        AnnotationStatus::Error { message } => format!("error: {message}"),
        AnnotationStatus::Ready(view) => format!(
            "{} hallazgos · {} alto · {} medio · {} bajo · {}",
            view.findings, view.high, view.medium, view.low, view.candidate
        ),
    }
}

/// Cached observation for the interactive loops. The first read happens on the
/// first frame; later reads are bounded by `interval`. A disabled plan returns
/// `Off` without touching the file.
pub struct AnnotationWatcher {
    dir: PathBuf,
    interval: Duration,
    last: Option<Instant>,
    status: AnnotationStatus,
}

impl AnnotationWatcher {
    pub fn new(dir: PathBuf, interval: Duration) -> Self {
        Self {
            dir,
            interval,
            last: None,
            status: AnnotationStatus::NoFindings,
        }
    }

    pub fn current(
        &mut self,
        now: Instant,
        enabled: bool,
        candidate: Option<&str>,
    ) -> AnnotationStatus {
        if !enabled {
            return AnnotationStatus::Off;
        }
        let due = match self.last {
            None => true,
            Some(previous) => now.duration_since(previous) >= self.interval,
        };
        if due {
            self.status = observe(&self.dir, candidate);
            self.last = Some(now);
        }
        self.status.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_high_view_counts_only_alto_and_medio() {
        let view = AnnotationView {
            findings: 5,
            high: 1,
            medium: 2,
            low: 2,
            candidate: "01234567".to_owned(),
        };
        assert_eq!(AnnotationSeverity::All.count(&view), 5);
        assert_eq!(AnnotationSeverity::High.count(&view), 3);
    }

    #[test]
    fn the_hash_is_abbreviated_only_when_it_is_a_real_candidate() {
        assert_eq!(short_candidate(Some(&"ab".repeat(32))), "abababab");
        assert_eq!(short_candidate(Some("not-a-hash")), "sin candidato");
        assert_eq!(short_candidate(None), "sin candidato");
    }

    #[test]
    fn error_messages_are_single_line_and_bounded() {
        let long = "x".repeat(MAX_ERROR_CHARS * 2);
        let message = bound_message(&format!("primero\nsegundo {long}"));
        assert!(message.chars().count() <= MAX_ERROR_CHARS);
        assert!(!message.contains('\n'));
        assert!(message.ends_with('…'));
    }
}

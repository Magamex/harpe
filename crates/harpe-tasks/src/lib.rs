//! Proportional tasks stored as one hand-editable Markdown file each.
//!
//! The size of a task is decided by three explicit inputs — how well it is
//! understood, its risk and whether it can be resumed from the diff — never by
//! counting files. A small task stays in the conversation with no document. A
//! large task gets exactly one document; handoffs point to that file instead
//! of paraphrasing it.

mod store;

pub use store::{TaskDoc, TaskPlan, TaskStore};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Maximum characters in a task title.
pub const MAX_TITLE: usize = 120;
/// Maximum bytes in the specification body.
pub const MAX_SPEC: usize = 8_000;

/// Whether a task runs directly or gets a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskSize {
    Small,
    Large,
}

impl fmt::Display for TaskSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Small => write!(f, "chica"),
            Self::Large => write!(f, "grande"),
        }
    }
}

/// How well the task is understood before starting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Understanding {
    Clear,
    Unclear,
}

impl fmt::Display for Understanding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Clear => write!(f, "clara"),
            Self::Unclear => write!(f, "difusa"),
        }
    }
}

impl FromStr for Understanding {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        match value.to_ascii_lowercase().as_str() {
            "clear" | "clara" => Ok(Self::Clear),
            "unclear" | "difusa" => Ok(Self::Unclear),
            other => bail!("understanding must be clear or unclear, got {other}"),
        }
    }
}

/// Explicit risk level. Medium and high force a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    Low,
    Medium,
    High,
}

impl fmt::Display for Risk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Low => write!(f, "bajo"),
            Self::Medium => write!(f, "medio"),
            Self::High => write!(f, "alto"),
        }
    }
}

impl FromStr for Risk {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        match value.to_ascii_lowercase().as_str() {
            "low" | "bajo" => Ok(Self::Low),
            "medium" | "medio" => Ok(Self::Medium),
            "high" | "alto" => Ok(Self::High),
            other => bail!("risk must be low, medium or high, got {other}"),
        }
    }
}

/// Input for a task decision. The clock is injected so dates are testable.
#[derive(Debug, Clone)]
pub struct TaskRequest {
    pub title: String,
    pub understanding: Understanding,
    pub risk: Risk,
    pub resumable_from_diff: bool,
    pub spec: String,
    pub now: SystemTime,
}

impl TaskRequest {
    pub fn validate(&self) -> Result<()> {
        if self.title.trim().is_empty() {
            bail!("title is empty");
        }
        if self.title.chars().count() > MAX_TITLE {
            bail!("title exceeds {MAX_TITLE} characters");
        }
        if self.spec.trim().is_empty() {
            bail!("a specification is required");
        }
        if self.spec.len() > MAX_SPEC {
            bail!("specification exceeds {MAX_SPEC} bytes");
        }
        let combined = format!("{}\n{}", self.title, self.spec);
        if harpe_memory::contains_secret(&combined) {
            bail!("refusing to store a likely secret; redact the task");
        }
        Ok(())
    }
}

/// Result of the deterministic size rule, with the reason shown to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Classification {
    pub size: TaskSize,
    pub reason: &'static str,
}

/// Decide whether a task runs directly or needs a document.
///
/// The rule is intentionally short and does not inspect file counts or diffs.
pub fn classify(request: &TaskRequest) -> Classification {
    if request.understanding == Understanding::Unclear {
        Classification {
            size: TaskSize::Large,
            reason: "comprensión difusa",
        }
    } else if request.risk != Risk::Low {
        Classification {
            size: TaskSize::Large,
            reason: "riesgo medio o alto",
        }
    } else if !request.resumable_from_diff {
        Classification {
            size: TaskSize::Large,
            reason: "no se puede retomar desde el diff",
        }
    } else {
        Classification {
            size: TaskSize::Small,
            reason: "comprensión clara, riesgo bajo y retomable desde el diff",
        }
    }
}

/// UTC calendar date, duplicated here to keep this crate independent of a
/// date dependency (and of the memory store's public helpers).
pub fn date_utc(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs() as i64;
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    format!("{year:04}-{month:02}-{day:02}")
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = if month <= 2 { year + 1 } else { year };
    (year as i32, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> TaskRequest {
        TaskRequest {
            title: "Tarea".to_owned(),
            understanding: Understanding::Clear,
            risk: Risk::Low,
            resumable_from_diff: true,
            spec: "Detalle.".to_owned(),
            now: UNIX_EPOCH,
        }
    }

    #[test]
    fn risk_and_understanding_accept_english_and_spanish() {
        assert_eq!(
            "clear".parse::<Understanding>().unwrap(),
            Understanding::Clear
        );
        assert_eq!(
            "difusa".parse::<Understanding>().unwrap(),
            Understanding::Unclear
        );
        assert_eq!("alto".parse::<Risk>().unwrap(), Risk::High);
        assert!("quizas".parse::<Risk>().is_err());
    }

    #[test]
    fn dates_are_utc_without_a_calendar_dependency() {
        assert_eq!(date_utc(UNIX_EPOCH), "1970-01-01");
        assert_eq!(
            date_utc(UNIX_EPOCH + Duration::from_secs(1_795_651_200)),
            "2026-11-26"
        );
    }

    #[test]
    fn a_small_task_reason_names_all_three_inputs() {
        let decision = classify(&request());
        assert_eq!(decision.size, TaskSize::Small);
        for word in ["comprensión", "riesgo", "diff"] {
            assert!(decision.reason.contains(word), "{}", decision.reason);
        }
    }
}

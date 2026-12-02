//! Pure helpers for a fan-out: the same candidate sent to 2 or 3 agents.
//!
//! Planning, applying and the daemon stay in the mux and `harpe-delegate`;
//! this module only bounds the form slots, names the sibling tab, summarizes
//! the confirmation, verifies every plan before any write and formats the
//! partial-failure message.

use anyhow::{bail, ensure, Result};

use harpe_delegate::Plan;

use crate::agents::format_bytes;
use crate::notify::clean;

/// Maximum commands accepted by one fan-out.
pub const FAN_MAX: usize = 3;
/// Longest tab name; the same bound as other client-side tabs.
pub const MAX_TAB_CHARS: usize = 24;
/// Longest summary line.
pub const MAX_SUMMARY_CHARS: usize = 160;

/// Non-empty command slots, in order. Slot 1 is mandatory and a fourth slot
/// is rejected: the operator can leave holes, but not start with nothing.
pub fn slots(raw: &[&str]) -> Result<Vec<String>> {
    ensure!(raw.len() <= FAN_MAX, "fan-out: máximo {FAN_MAX} comandos");
    let first = raw.first().map(|slot| slot.trim()).unwrap_or("");
    if first.is_empty() {
        bail!("fan-out: el comando 1 no puede estar vacío");
    }
    let commands: Vec<String> = raw
        .iter()
        .map(|slot| slot.trim().to_owned())
        .filter(|slot| !slot.is_empty())
        .collect();
    ensure!(!commands.is_empty(), "fan-out: no hay comandos");
    Ok(commands)
}

/// Tab name for the fan: `fan-<hash8>`, then `-2`, `-3`... if taken.
pub fn fan_tab_name(hash: &str, existing: &[String]) -> String {
    let base = format!("fan-{}", hash.chars().take(8).collect::<String>());
    if !existing.iter().any(|name| name == &base) {
        return base;
    }
    for suffix in 2.. {
        let candidate = format!("{base}-{suffix}");
        if !existing.iter().any(|name| name == &candidate) {
            return candidate;
        }
    }
    unreachable!("an unbounded suffix always finds a free name")
}

/// Confirmation summary: fan size, frozen hash, totals and one line per
/// command. Paths, prompts and tokens never appear here.
pub fn fan_summary(plans: &[Plan], commands: &[String]) -> String {
    let Some(first) = plans.first() else {
        return "fan: sin worktrees".to_owned();
    };
    let files: usize = plans.iter().map(|plan| plan.files).sum();
    let bytes: u64 = plans.iter().map(|plan| plan.bytes).sum();
    let mut text = format!(
        "fan: {} worktrees · {} · {} archivos · {}\n",
        plans.len(),
        first.candidate.chars().take(8).collect::<String>(),
        files,
        format_bytes(bytes)
    );
    for (index, command) in commands.iter().enumerate() {
        text.push_str(&format!(
            "comando {}: {}\n",
            index + 1,
            bound(&clean(command), 24)
        ));
    }
    bound(text.trim_end(), MAX_SUMMARY_CHARS)
}

/// Only a human panel may start a fan-out.
pub fn fan_allowed(delegated: bool) -> Result<()> {
    if delegated {
        bail!("el fan-out sale de un panel humano");
    }
    Ok(())
}

/// Partial failure after `done` worktrees: the last one failed for `reason`.
pub fn fan_partial(done: usize, total: usize, reason: &str) -> String {
    bound(
        &format!(
            "fan: {done} de {total} worktrees; fan{} falló: {}",
            done + 1,
            clean(reason)
        ),
        MAX_SUMMARY_CHARS,
    )
}

/// All plans must be safe and share the frozen candidate before any apply.
/// Returns the candidate so the caller can compare each `Applied`.
pub fn fan_preflight(plans: &[Plan]) -> Result<String> {
    let Some(first) = plans.first() else {
        bail!("fan: no hay worktrees que crear");
    };
    for plan in plans {
        if !plan.safe {
            bail!(
                "fan: el worktree {} ya existe; no se creó ninguno",
                plan.worktree.display()
            );
        }
        if plan.candidate != first.candidate {
            bail!("fan: el candidato cambió entre worktrees; no se creó ninguno");
        }
    }
    Ok(first.candidate.clone())
}

fn bound(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(max.saturating_sub(1)).collect();
    clipped.push('…');
    clipped
}

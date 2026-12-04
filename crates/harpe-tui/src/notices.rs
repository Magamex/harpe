//! Edge-triggered decision notices for the multiplexor.
//!
//! The daemon only publishes `needs_decision` in `session.list`. File-derived
//! decisions arrive as an already profile-filtered `NextKind::Decide`. This
//! module owns the edge memory, so polling a blocked panel twice cannot page
//! twice. No note, path or full id leaves this module.

use std::collections::{HashMap, HashSet, VecDeque};

use harpe_server::session::SessionInfo;
use harpe_workflow::{NextKind, NextStep};

use crate::agents::label;
use crate::notify::clean;

/// Room on the top bar for the workspace label and one transient notice.
pub const MAX_NOTICE_CHARS: usize = 30;
/// Notices are a reminder, not a history: keep the queue short and bounded.
pub const MAX_DECISION_NOTICES: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecisionNotice {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Default)]
pub struct DecisionNotices {
    blocked: HashSet<String>,
    pending: VecDeque<DecisionNotice>,
}

impl DecisionNotices {
    /// Recompute edges from all polled sessions. Each blocked panel is
    /// announced once, in a stable id order; leaving and returning is a new
    /// edge.
    pub fn observe(
        &mut self,
        infos: &HashMap<String, SessionInfo>,
        steps: &HashMap<String, NextStep>,
    ) -> Vec<DecisionNotice> {
        let visible: HashSet<String> = infos.keys().cloned().collect();
        self.observe_visible(infos, steps, &visible)
    }

    /// Same observation, limited to sessions that actually own a panel. A
    /// blocked session outside the mux must not page or leave a stale notice.
    pub fn observe_visible(
        &mut self,
        infos: &HashMap<String, SessionInfo>,
        steps: &HashMap<String, NextStep>,
        visible: &HashSet<String>,
    ) -> Vec<DecisionNotice> {
        let mut ids: Vec<&String> = infos
            .iter()
            .filter(|(id, info)| {
                info.alive
                    && visible.contains(*id)
                    && (info.needs_decision
                        || steps
                            .get(*id)
                            .is_some_and(|step| step.kind == NextKind::Decide))
            })
            .map(|(id, _)| id)
            .collect();
        ids.sort();

        let blocked: HashSet<String> = ids.iter().map(|id| (*id).clone()).collect();
        let mut fresh = Vec::new();
        for id in ids {
            if self.blocked.contains(id) {
                continue;
            }
            let Some(info) = infos.get(id) else {
                continue;
            };
            let notice = DecisionNotice {
                id: (*id).clone(),
                label: clean(&label(&info.command, id)),
            };
            // Keep the oldest prompts: a newer edge must not hide one that
            // has been waiting longer.
            if self.pending.len() < MAX_DECISION_NOTICES {
                self.pending.push_back(notice.clone());
            }
            fresh.push(notice);
        }
        self.pending.retain(|notice| {
            visible.contains(&notice.id) && infos.get(&notice.id).is_some_and(|info| info.alive)
        });
        self.blocked = blocked;
        fresh
    }

    pub fn pending(&self) -> &VecDeque<DecisionNotice> {
        &self.pending
    }

    /// Take the oldest notice. The caller decides how to reach its panel.
    pub fn take_next(&mut self) -> Option<DecisionNotice> {
        self.pending.pop_front()
    }
}

/// One-line top-bar summary with a short id and a count of remaining notices.
pub fn notice_text<'a>(notices: impl IntoIterator<Item = &'a DecisionNotice>) -> String {
    let mut notices = notices.into_iter();
    let Some(first) = notices.next() else {
        return String::new();
    };
    let remaining = notices.count();
    let short_id: String = first.id.chars().take(8).collect();
    let extra = if remaining > 0 {
        format!(" +{remaining}")
    } else {
        String::new()
    };
    let suffix = format!(" {short_id}{extra}");
    let budget = MAX_NOTICE_CHARS.saturating_sub("! ".chars().count() + suffix.chars().count());
    let label = clean(&first.label);
    format!("! {}{suffix}", bound(&label, budget))
}

fn bound(text: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(max - 1).collect();
    short.push('…');
    short
}

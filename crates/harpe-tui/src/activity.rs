//! Recent activity by panel: when its condition changed and when it last
//! produced output. No timer, no persistence, no notifications.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use harpe_server::session::SessionInfo;

#[derive(Clone, Debug, Default)]
pub struct Activity {
    condition: HashMap<String, Instant>,
    output: HashMap<String, Instant>,
    last_line: HashMap<String, String>,
    prev: HashMap<String, (String, bool, usize, usize)>,
}

impl Activity {
    /// Compare one `session.list` snapshot. A state or decision-flag change
    /// resets the condition age; a bytes/lines change resets the output age.
    /// Panels that disappeared are pruned.
    pub fn observe(&mut self, infos: &HashMap<String, SessionInfo>, now: Instant) {
        let current: HashSet<&String> = infos.keys().collect();
        for (id, info) in infos {
            let next = (
                info.state.clone(),
                info.needs_decision,
                info.bytes,
                info.lines,
            );
            match self.prev.get(id) {
                None => {
                    self.condition.insert(id.clone(), now);
                    self.output.insert(id.clone(), now);
                }
                Some(previous) => {
                    if previous.0 != next.0 || previous.1 != next.1 {
                        self.condition.insert(id.clone(), now);
                    }
                    if previous.2 != next.2 || previous.3 != next.3 {
                        self.output.insert(id.clone(), now);
                    }
                }
            }
            self.prev.insert(id.clone(), next);
        }
        self.prev.retain(|id, _| current.contains(id));
        self.condition.retain(|id, _| current.contains(id));
        self.output.retain(|id, _| current.contains(id));
        self.last_line.retain(|id, _| current.contains(id));
    }

    /// Only the active tab feeds `note_line`; the mux clears this before each
    /// pass so a tab that became hidden cannot keep showing stale text.
    pub fn clear_lines(&mut self) {
        self.last_line.clear();
    }

    /// Only the active tab feeds this method, so hidden tabs keep no text.
    pub fn note_line(&mut self, id: &str, line: String) {
        if !line.trim().is_empty() {
            self.last_line.insert(id.to_owned(), line);
        }
    }

    pub fn condition_age(&self, id: &str, now: Instant) -> Option<Duration> {
        self.condition
            .get(id)
            .map(|start| now.saturating_duration_since(*start))
    }

    pub fn output_age(&self, id: &str, now: Instant) -> Option<Duration> {
        self.output
            .get(id)
            .map(|start| now.saturating_duration_since(*start))
    }

    pub fn last_line(&self, id: &str) -> Option<&str> {
        self.last_line.get(id).map(String::as_str)
    }
}

/// Five-column UI age: 4 characters returned here plus one separator column.
/// Seconds, minutes, hours and days never switch before their boundary.
pub fn format_age(age: Duration) -> String {
    let seconds = age.as_secs();
    if seconds < 60 {
        format!("{seconds:>3}s")
    } else if seconds < 60 * 60 {
        format!("{:>3}m", seconds / 60)
    } else if seconds < 24 * 60 * 60 {
        format!("{:>3}h", seconds / 3600)
    } else {
        format!("{:>3}d", (seconds / 86_400).min(99))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use harpe_server::resources::ResourceUsage;

    fn info(id: &str, state: &str, decision: bool, bytes: usize, lines: usize) -> SessionInfo {
        SessionInfo {
            id: id.to_owned(),
            command: vec!["opencode".to_owned()],
            alive: true,
            cols: 80,
            rows: 24,
            state: state.to_owned(),
            needs_decision: decision,
            lines,
            bytes,
            limit_lines: 10_000,
            pid: None,
            usage: ResourceUsage::default(),
            delegated: false,
            worktree: None,
            repo: None,
            cwd: None,
            title: None,
            declared: None,
        }
    }

    fn map(items: &[(&str, SessionInfo)]) -> HashMap<String, SessionInfo> {
        items
            .iter()
            .map(|(id, info)| ((*id).to_owned(), info.clone()))
            .collect()
    }

    #[test]
    fn formats_seconds_minutes_and_hours() {
        assert_eq!(format_age(Duration::from_secs(9)), "  9s");
        assert_eq!(format_age(Duration::from_secs(3 * 60)), "  3m");
        assert_eq!(format_age(Duration::from_secs(2 * 3600)), "  2h");
    }

    #[test]
    fn unit_boundaries_and_the_day_cap_are_exact() {
        assert_eq!(format_age(Duration::from_secs(59)), " 59s");
        assert_eq!(format_age(Duration::from_secs(60 * 60)), "  1h");
        assert_eq!(format_age(Duration::from_secs(24 * 3600)), "  1d");
        assert_eq!(format_age(Duration::from_secs(200 * 86_400)), " 99d");
    }

    #[test]
    fn a_state_change_resets_condition_but_not_output() {
        let start = Instant::now();
        let mut activity = Activity::default();
        activity.observe(&map(&[("a", info("a", "Working", false, 10, 1))]), start);
        let later = start + Duration::from_secs(5);
        activity.observe(&map(&[("a", info("a", "Done", false, 10, 1))]), later);
        assert_eq!(activity.condition_age("a", later), Some(Duration::ZERO));
        assert_eq!(
            activity.output_age("a", later),
            Some(Duration::from_secs(5))
        );
    }

    #[test]
    fn a_blocked_declaration_resets_the_condition_age() {
        let start = Instant::now();
        let mut activity = Activity::default();
        activity.observe(&map(&[("a", info("a", "Working", false, 10, 1))]), start);
        let later = start + Duration::from_secs(5);
        activity.observe(&map(&[("a", info("a", "Blocked", true, 10, 1))]), later);
        assert_eq!(activity.condition_age("a", later), Some(Duration::ZERO));
        assert_eq!(
            activity.output_age("a", later),
            Some(Duration::from_secs(5))
        );
    }

    #[test]
    fn bytes_or_lines_reset_output_but_not_condition() {
        let start = Instant::now();
        let mut activity = Activity::default();
        activity.observe(&map(&[("a", info("a", "Working", false, 10, 1))]), start);
        let later = start + Duration::from_secs(5);
        activity.observe(&map(&[("a", info("a", "Working", false, 20, 2))]), later);
        assert_eq!(activity.output_age("a", later), Some(Duration::ZERO));
        assert_eq!(
            activity.condition_age("a", later),
            Some(Duration::from_secs(5))
        );
    }

    #[test]
    fn disappearing_panels_are_pruned_from_every_map() {
        let start = Instant::now();
        let mut activity = Activity::default();
        activity.observe(
            &map(&[
                ("a", info("a", "Working", false, 10, 1)),
                ("b", info("b", "Error", false, 2, 2)),
            ]),
            start,
        );
        activity.note_line("a", "hola".to_owned());
        activity.observe(&map(&[("a", info("a", "Working", false, 10, 1))]), start);
        assert!(activity.condition_age("b", start).is_none());
        assert!(activity.output_age("b", start).is_none());
        assert!(activity.last_line("b").is_none());
        assert!(activity.last_line("a").is_some());
    }

    #[test]
    fn clear_lines_drops_text_from_tabs_that_became_hidden() {
        let mut activity = Activity::default();
        activity.note_line("a", "visible".to_owned());
        activity.note_line("b", "hidden".to_owned());
        activity.clear_lines();
        assert!(activity.last_line("a").is_none());
        assert!(activity.last_line("b").is_none());
        activity.note_line("a", "ahora sí".to_owned());
        assert_eq!(activity.last_line("a"), Some("ahora sí"));
        assert!(activity.last_line("b").is_none());
    }

    #[test]
    fn note_line_only_touches_the_named_panel() {
        let start = Instant::now();
        let mut activity = Activity::default();
        activity.observe(
            &map(&[
                ("a", info("a", "Working", false, 1, 1)),
                ("b", info("b", "Working", false, 1, 1)),
            ]),
            start,
        );
        activity.note_line("a", "última de a".to_owned());
        assert_eq!(activity.last_line("a"), Some("última de a"));
        assert_eq!(activity.last_line("b"), None);
    }
}

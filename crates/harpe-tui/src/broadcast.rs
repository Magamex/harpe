//! Pure fan broadcast planning: validate once, then queue the same text on
//! every target or reject the whole batch. No mutation happens here.

use std::collections::HashMap;

use crate::fan::FanTarget;
use crate::queue::{validate, Queue};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Broadcast {
    Queued { text: String, ids: Vec<String> },
    Rejected(String),
}

pub fn plan(targets: &[FanTarget], queues: &HashMap<String, Queue>, text: &str) -> Broadcast {
    if targets.len() < 2 {
        return Broadcast::Rejected("difundir: el fan necesita 2 o más paneles".to_owned());
    }
    let text = match validate(text) {
        Ok(text) => text,
        Err(error) => return Broadcast::Rejected(format!("difundir: {error}")),
    };
    for target in targets {
        if let Some(problem) = &target.problem {
            return Broadcast::Rejected(format!(
                "difundir: {} no está disponible ({problem})",
                target.label
            ));
        }
    }
    for target in targets {
        if queues.get(&target.id).is_some_and(|queue| queue.len() >= 5) {
            return Broadcast::Rejected(format!(
                "difundir: {} tiene la cola llena (5/5)",
                target.label
            ));
        }
    }
    if text.contains('\n') {
        for target in targets {
            if !target.supports_paste {
                return Broadcast::Rejected(format!("difundir: {} no acepta pegado", target.label));
            }
        }
    }
    Broadcast::Queued {
        text,
        ids: targets.iter().map(|target| target.id.clone()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fan;
    use crate::workspaces::{parse_tab_spec, Workspaces};
    use harpe_server::resources::ResourceUsage;
    use harpe_server::session::SessionInfo;

    fn target(id: &str, label: &str) -> FanTarget {
        FanTarget {
            id: id.to_owned(),
            label: label.to_owned(),
            problem: None,
            supports_paste: true,
        }
    }

    fn info(
        id: &str,
        command: &str,
        delegated: bool,
        worktree: Option<&str>,
        alive: bool,
    ) -> SessionInfo {
        SessionInfo {
            id: id.to_owned(),
            command: vec![command.to_owned()],
            alive,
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
            worktree: worktree.map(std::path::PathBuf::from),
            repo: delegated.then(|| std::path::PathBuf::from("C:/repo")),
            cwd: None,
            title: None,
            declared: None,
        }
    }

    fn tree(ids: &str) -> Workspaces {
        Workspaces::from_specs(vec![parse_tab_spec(ids, 1).unwrap()]).unwrap()
    }

    #[test]
    fn three_available_targets_queue_in_tab_order() {
        let targets = [
            target("a", "fan1"),
            target("b", "fan2"),
            target("c", "fan3"),
        ];
        let queues = HashMap::new();
        assert_eq!(
            plan(&targets, &queues, "hola"),
            Broadcast::Queued {
                text: "hola".to_owned(),
                ids: vec!["a".into(), "b".into(), "c".into()],
            }
        );
    }

    #[test]
    fn a_problem_rejects_without_touching_the_other_queues() {
        let targets = [
            target("a", "fan1"),
            FanTarget {
                id: "b".to_owned(),
                label: "fan2".to_owned(),
                problem: Some("sin token".to_owned()),
                supports_paste: true,
            },
        ];
        let queues = HashMap::new();
        assert_eq!(
            plan(&targets, &queues, "hola"),
            Broadcast::Rejected("difundir: fan2 no está disponible (sin token)".to_owned())
        );
        assert!(queues.is_empty());
    }

    #[test]
    fn a_full_queue_rejects_and_leaves_the_other_untouched() {
        let targets = [target("a", "fan1"), target("b", "fan2")];
        let mut full = Queue::default();
        for index in 0..5 {
            full.enqueue(&format!("m{index}")).unwrap();
        }
        let queues = HashMap::from([("b".to_owned(), full)]);
        assert_eq!(
            plan(&targets, &queues, "hola"),
            Broadcast::Rejected("difundir: fan2 tiene la cola llena (5/5)".to_owned())
        );
        assert_eq!(queues["b"].len(), 5);
    }

    #[test]
    fn text_limits_reject_empty_controls_and_over_two_thousand() {
        let targets = [target("a", "fan1"), target("b", "fan2")];
        let queues = HashMap::new();
        assert!(matches!(
            plan(&targets, &queues, ""),
            Broadcast::Rejected(_)
        ));
        assert!(matches!(
            plan(&targets, &queues, "a\rb"),
            Broadcast::Rejected(_)
        ));
        assert!(matches!(
            plan(&targets, &queues, "\u{1b}"),
            Broadcast::Rejected(_)
        ));
        assert!(matches!(
            plan(&targets, &queues, &"x".repeat(2_001)),
            Broadcast::Rejected(_)
        ));
        assert!(matches!(
            plan(&targets, &queues, &"x".repeat(2_000)),
            Broadcast::Queued { .. }
        ));
        assert!(matches!(
            plan(&targets, &queues, "una\ndos"),
            Broadcast::Queued { .. }
        ));
    }

    #[test]
    fn a_multiline_batch_needs_paste_on_every_target() {
        let targets = [
            target("a", "fan1"),
            FanTarget {
                id: "b".to_owned(),
                label: "fan2".to_owned(),
                problem: None,
                supports_paste: false,
            },
        ];
        let queues = HashMap::new();
        assert_eq!(
            plan(&targets, &queues, "una\ndos"),
            Broadcast::Rejected("difundir: fan2 no acepta pegado".to_owned())
        );
        assert!(matches!(
            plan(&targets, &queues, "una"),
            Broadcast::Queued { .. }
        ));
    }

    #[test]
    fn fan_targets_use_the_suffix_or_the_command_and_id() {
        let tree = tree("aaa,bbb");
        let infos = HashMap::from([
            (
                "aaa".to_owned(),
                info("aaa", "opencode", true, Some("repo-harpe-t1-fan1"), true),
            ),
            ("bbb".to_owned(), info("bbb", "claude", false, None, true)),
        ]);
        let tokens = HashMap::from([("aaa".to_owned(), "t".to_owned())]);
        let targets = fan::targets(&tree, &infos, &tokens, &HashMap::new());
        assert_eq!(targets[0].label, "fan1");
        assert_eq!(targets[1].label, format!("claude {}", "bbb"));
        assert!(targets.iter().all(|target| target.problem.is_none()));
    }

    #[test]
    fn fan_targets_report_missing_panels_tokens_and_dead_sessions() {
        let tree = tree("aaa,bbb,ccc");
        let infos = HashMap::from([
            (
                "aaa".to_owned(),
                info("aaa", "opencode", true, Some("repo-fan1"), true),
            ),
            (
                "bbb".to_owned(),
                info("bbb", "opencode", true, Some("repo-fan2"), true),
            ),
            ("ccc".to_owned(), info("ccc", "claude", false, None, false)),
        ]);
        let tokens = HashMap::new();
        let targets = fan::targets(&tree, &infos, &tokens, &HashMap::new());
        assert_eq!(targets[0].problem.as_deref(), Some("sin token"));
        assert_eq!(targets[1].problem.as_deref(), Some("sin token"));
        assert_eq!(targets[2].problem.as_deref(), Some("sin panel"));
        let labels: Vec<&str> = targets.iter().map(|target| target.label.as_str()).collect();
        assert_eq!(labels[0], "fan1");
        assert_eq!(labels[1], "fan2");
        assert_eq!(labels[2], format!("claude {}", "ccc"));
    }
}

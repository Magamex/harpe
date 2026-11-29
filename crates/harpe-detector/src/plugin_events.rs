//! Translation of OpenCode plugin events into agent states.
//!
//! Sources: the V1 to V2 event catalog observed on 2026-11-25 and section 13.3
//! of the base document (V1 events from the Big Pickle run on 2026-11-23).

use anyhow::{Context, Result};
use serde_json::Value;

use crate::state::AgentState;

/// Signal extracted from an event. `state == None` means "no state change".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginSignal {
    pub event_type: String,
    pub state: Option<AgentState>,
    pub rule: String,
    pub session_id: Option<String>,
}

/// V1 to V2 to state table. `observed` separates measured events from
/// documentation-only entries.
pub const EVENT_MAP: &[(&str, &str, AgentState, bool)] = &[
    // V1                     V2                              state             observed
    (
        "session.created",
        "session.created",
        AgentState::Done,
        false,
    ),
    (
        "session.status busy",
        "session.status[busy]",
        AgentState::Working,
        false,
    ),
    (
        "session.status idle",
        "session.status[idle]",
        AgentState::Done,
        false,
    ),
    (
        "session.status retry",
        "session.status[retry]",
        AgentState::Retrying,
        false,
    ),
    (
        "session.error",
        "session.execution.failed",
        AgentState::Error,
        false,
    ),
    (
        "session.error",
        "session.step.failed",
        AgentState::Error,
        false,
    ),
    ("session.idle", "session.idle", AgentState::Done, false),
    (
        "permission.asked",
        "permission.asked",
        AgentState::WaitingPermission,
        false,
    ),
    (
        "permission.replied",
        "permission.replied",
        AgentState::Working,
        false,
    ),
    // Run-boundary signals observed in V2.4.1.
    (
        "session.status busy",
        "session.execution.started",
        AgentState::Working,
        true,
    ),
    (
        "session.idle",
        "session.execution.succeeded",
        AgentState::Done,
        true,
    ),
    (
        "session.status busy",
        "session.step.started",
        AgentState::Working,
        true,
    ),
    (
        "session.status busy",
        "session.step.first-token",
        AgentState::Working,
        true,
    ),
    (
        "message.part.delta",
        "session.text.delta",
        AgentState::Working,
        true,
    ),
    (
        "message.part.delta",
        "session.reasoning.delta",
        AgentState::Working,
        true,
    ),
    (
        "session.updated",
        "session.usage.updated",
        AgentState::Working,
        true,
    ),
    // Listed for map coverage; they do not change state by themselves.
    // `session.renamed` deliberately stays out: it can arrive between turns.
    (
        "tool.execute.before",
        "session.tool.input.started",
        AgentState::Working,
        true,
    ),
    (
        "tool.execute.before",
        "session.tool.called",
        AgentState::Working,
        true,
    ),
    (
        "tool.execute.after",
        "session.tool.success",
        AgentState::Working,
        true,
    ),
];

fn as_str<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(text) = value.get(*key).and_then(Value::as_str) {
            return Some(text);
        }
    }
    None
}

/// Accepts both a recorder line (`{kind, payload}`) and a raw event
/// (`{type, data}`). Events without state impact become `state: None`.
pub fn parse_event(json: &str) -> Result<PluginSignal> {
    let root: Value = serde_json::from_str(json).context("event is not JSON")?;
    parse_value(&root)
}

pub fn parse_value(root: &Value) -> Result<PluginSignal> {
    let kind = as_str(root, &["kind"]);
    let payload = root.get("payload").unwrap_or(root);
    let is_hook = kind == Some("hook");
    let event = if is_hook {
        payload.get("event").unwrap_or(payload)
    } else {
        payload
    };

    let mut event_type = as_str(event, &["type", "name"]).unwrap_or("").to_owned();
    if event_type.is_empty() && is_hook {
        event_type = as_str(payload, &["name", "type"]).unwrap_or("").to_owned();
    }
    let data = event.get("data").unwrap_or(event);
    let session_id = as_str(data, &["sessionID", "session_id", "sessionId"])
        .map(str::to_owned)
        .or_else(|| {
            event
                .get("durable")
                .and_then(|durable| durable.get("aggregateID"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        });

    // In `session.status`, the status is a string in V1 and may be an object
    // in other versions.
    if event_type == "session.status" {
        let status = data.get("status").and_then(|value| {
            value
                .as_str()
                .or_else(|| value.get("type").and_then(Value::as_str))
        });
        if let Some(status) = status {
            event_type = format!("session.status[{status}]");
        }
    }

    // A `permission.evaluate` hook with an effect other than "allow" implies
    // that the agent is waiting for a decision.
    if event_type == "permission.evaluate" {
        let effect = as_str(data, &["effect"]).unwrap_or("");
        let state = if effect == "allow" {
            None
        } else {
            Some(AgentState::WaitingPermission)
        };
        return Ok(PluginSignal {
            event_type: "permission.evaluate".into(),
            state,
            rule: "permission.evaluate".into(),
            session_id,
        });
    }

    // The V2 retry hook is a real, timestamped signal from the agent. It is
    // not a public event, so the capture plugin logs it as a hook.
    if event_type == "session.retry" {
        let retry = data
            .get("decision")
            .and_then(|decision| decision.get("retry"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let state = retry.then_some(AgentState::Retrying);
        return Ok(PluginSignal {
            event_type: "session.retry".into(),
            state,
            rule: if retry {
                "session.retry"
            } else {
                "session.retry.no_change"
            }
            .into(),
            session_id,
        });
    }

    // Tool calls only matter here when the result carries a non-zero exit.
    if event_type == "tool.execute.after" || event_type == "tool.execute.before" {
        let result = data.get("result").or_else(|| event.get("result"));
        let metadata = result.and_then(|result| result.get("metadata"));
        let exit = metadata
            .and_then(|metadata| metadata.get("exit").or_else(|| metadata.get("exit_code")))
            .and_then(Value::as_i64);
        let state = if event_type == "tool.execute.after" && exit.unwrap_or(0) != 0 {
            Some(AgentState::Error)
        } else {
            None
        };
        return Ok(PluginSignal {
            event_type: event_type.clone(),
            state,
            rule: if state.is_some() {
                "tool.execute.after.exit!=0"
            } else {
                "tool.execute.no_change"
            }
            .into(),
            session_id,
        });
    }

    let matched = EVENT_MAP
        .iter()
        .find(|(v1, v2, _, _)| *v1 == event_type || *v2 == event_type);
    let state = matched.map(|(_, _, state, _)| *state);
    let rule = if state.is_some() {
        event_type.clone()
    } else {
        "ignored".to_owned()
    };
    Ok(PluginSignal {
        event_type,
        state,
        rule,
        session_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(event_type: &str) -> String {
        format!(
            r#"{{"kind":"event","payload":{{"type":"{event_type}","data":{{"sessionID":"s1"}}}}}}"#
        )
    }

    #[test]
    fn v2_started_is_working() {
        let signal = parse_event(&ev("session.execution.started")).unwrap();
        assert_eq!(signal.state, Some(AgentState::Working));
        assert_eq!(signal.session_id.as_deref(), Some("s1"));
    }

    #[test]
    fn v2_succeeded_is_done() {
        assert_eq!(
            parse_event(&ev("session.execution.succeeded"))
                .unwrap()
                .state,
            Some(AgentState::Done)
        );
    }

    #[test]
    fn v2_failed_is_error() {
        assert_eq!(
            parse_event(&ev("session.execution.failed")).unwrap().state,
            Some(AgentState::Error)
        );
        assert_eq!(
            parse_event(&ev("session.step.failed")).unwrap().state,
            Some(AgentState::Error)
        );
    }

    #[test]
    fn v2_permission_asked_waits() {
        assert_eq!(
            parse_event(&ev("permission.asked")).unwrap().state,
            Some(AgentState::WaitingPermission)
        );
        assert_eq!(
            parse_event(&ev("permission.replied")).unwrap().state,
            Some(AgentState::Working)
        );
    }

    #[test]
    fn v1_status_busy_idle_retry() {
        for (status, expected) in [
            ("busy", AgentState::Working),
            ("idle", AgentState::Done),
            ("retry", AgentState::Retrying),
        ] {
            let json =
                format!(r#"{{"type":"session.status","data":{{"status":{{"type":"{status}"}}}}}}"#);
            assert_eq!(parse_event(&json).unwrap().state, Some(expected));
        }
    }

    #[test]
    fn v1_session_error_and_idle() {
        assert_eq!(
            parse_event(&ev("session.error")).unwrap().state,
            Some(AgentState::Error)
        );
        assert_eq!(
            parse_event(&ev("session.idle")).unwrap().state,
            Some(AgentState::Done)
        );
    }

    #[test]
    fn v1_delta_is_working() {
        assert_eq!(
            parse_event(&ev("message.part.delta")).unwrap().state,
            Some(AgentState::Working)
        );
    }

    #[test]
    fn tool_exit_nonzero_is_error() {
        let json = r#"{"kind":"hook","payload":{"name":"tool.execute.after","event":{"sessionID":"s1","result":{"metadata":{"exit":42}}}}}"#;
        let signal = parse_event(json).unwrap();
        assert_eq!(signal.state, Some(AgentState::Error));
        assert_eq!(signal.rule, "tool.execute.after.exit!=0");
    }

    #[test]
    fn tool_exit_zero_is_not_error() {
        let json = r#"{"kind":"hook","payload":{"name":"tool.execute.after","event":{"sessionID":"s1","result":{"metadata":{"exit":0}}}}}"#;
        assert_eq!(parse_event(json).unwrap().state, None);
    }

    #[test]
    fn retry_hook_maps_only_when_retrying() {
        let retrying = r#"{"kind":"hook","payload":{"name":"session.retry","event":{"sessionID":"s1","decision":{"retry":true,"delay":0}}}}"#;
        let signal = parse_event(retrying).unwrap();
        assert_eq!(signal.state, Some(AgentState::Retrying));
        assert_eq!(signal.rule, "session.retry");

        let terminal = r#"{"kind":"hook","payload":{"name":"session.retry","event":{"sessionID":"s1","decision":{"retry":false}}}}"#;
        assert_eq!(parse_event(terminal).unwrap().state, None);
    }

    #[test]
    fn irrelevant_event_is_ignored() {
        assert_eq!(parse_event(&ev("integration.updated")).unwrap().state, None);
    }

    #[test]
    fn event_map_has_expected_sources() {
        assert!(EVENT_MAP
            .iter()
            .any(|(v1, v2, _, observed)| *v1 == "tool.execute.after"
                && *v2 == "session.tool.success"
                && *observed));
        assert!(EVENT_MAP
            .iter()
            .any(|(v1, v2, _, observed)| *v1 == "message.part.delta"
                && *v2 == "session.text.delta"
                && *observed));
    }
}

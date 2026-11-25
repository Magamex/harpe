//! Agent execution states and their transitions.

use serde::{Deserialize, Serialize};

/// State of an agent process, distinct from the workflow states.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AgentState {
    /// No signal observed yet: the initial state.
    Unknown,
    Working,
    Retrying,
    Done,
    WaitingPermission,
    Error,
    Closed,
}

impl AgentState {
    pub fn as_str(self) -> &'static str {
        match self {
            AgentState::Unknown => "Unknown",
            AgentState::Working => "Working",
            AgentState::Retrying => "Retrying",
            AgentState::Done => "Done",
            AgentState::WaitingPermission => "WaitingPermission",
            AgentState::Error => "Error",
            AgentState::Closed => "Closed",
        }
    }
}

impl std::fmt::Display for AgentState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for AgentState {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "Unknown" => Ok(Self::Unknown),
            "Working" => Ok(Self::Working),
            "Retrying" => Ok(Self::Retrying),
            "Done" => Ok(Self::Done),
            "WaitingPermission" => Ok(Self::WaitingPermission),
            "Error" => Ok(Self::Error),
            "Closed" => Ok(Self::Closed),
            other => Err(format!("unknown state: {other}")),
        }
    }
}

/// Origin of a transition: plugin event (priority 1) or heuristic (priority 2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SignalSource {
    Plugin,
    Heuristic,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transition {
    /// Milliseconds relative to the recording start, or to the first event
    /// when only plugin events are fed.
    pub at_ms: u64,
    pub from: AgentState,
    pub to: AgentState,
    pub source: SignalSource,
    /// Rule id or event type that produced the change.
    pub rule: String,
}

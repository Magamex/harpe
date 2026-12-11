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
    /// The program declared it cannot continue until the user acts, through
    /// OSC 7501. It is never a permission prompt: those come from the plugin.
    Blocked,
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
            AgentState::Blocked => "Blocked",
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
            "Blocked" => Ok(Self::Blocked),
            "Error" => Ok(Self::Error),
            "Closed" => Ok(Self::Closed),
            other => Err(format!("unknown state: {other}")),
        }
    }
}

/// Origin of a transition: plugin event (priority 1), declared report
/// (priority 2) or heuristic (priority 3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SignalSource {
    Plugin,
    Declared,
    Heuristic,
}

/// The state a program declared through OSC 7501. `clear` is an action, not a
/// stored state, so it is not part of this enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeclaredState {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
}

impl DeclaredState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Working => "working",
            Self::Done => "done",
            Self::Blocked => "blocked",
            Self::Error => "error",
        }
    }

    /// The declared wire name, or `None` for an unknown or missing state.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "idle" => Some(Self::Idle),
            "working" => Some(Self::Working),
            "done" => Some(Self::Done),
            "blocked" => Some(Self::Blocked),
            "error" => Some(Self::Error),
            _ => None,
        }
    }

    /// How the declaration shows as an agent state. `blocked` is its own
    /// state, never `WaitingPermission`.
    pub fn agent_state(self) -> AgentState {
        match self {
            Self::Idle | Self::Done => AgentState::Done,
            Self::Working => AgentState::Working,
            Self::Blocked => AgentState::Blocked,
            Self::Error => AgentState::Error,
        }
    }
}

/// Why a `blocked` program waits for the user. Anything unknown is `Other`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeclaredKind {
    Permission,
    Question,
    Auth,
    Other,
}

impl DeclaredKind {
    pub fn parse(text: &str) -> Self {
        match text {
            "permission" => Self::Permission,
            "question" => Self::Question,
            "auth" => Self::Auth,
            _ => Self::Other,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::Question => "question",
            Self::Auth => "auth",
            Self::Other => "other",
        }
    }
}

/// The last status a program declared for the root record. Text is already
/// free of controls and bounded for display; `at` is the detector clock in
/// milliseconds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Declared {
    pub state: DeclaredState,
    #[serde(default)]
    pub kind: Option<DeclaredKind>,
    #[serde(default)]
    pub msg: Option<String>,
    pub at: u64,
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

//! Profiles for Harpe's own flow: a project file, per-panel overrides and a
//! read-only cost counter derived from files.
//!
//! This crate is deliberately narrow. It does not start sessions, call a model,
//! write the agent's configuration or change the daemon protocol. It only says
//! which pieces are on for a project or a panel, and counts the bytes already
//! written by those pieces so the operator can see what the flow is costing.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize, Serializer};

/// Version of the hand-editable project file.
pub const SCHEMA: &str = "harpe-profile/v1";
/// File name inside the workflow root (`.harpe` by default).
pub const FILE_NAME: &str = "profile.json";

/// The three declared profiles. `minimo` is the fast path; `riguroso` keeps the
/// largest bounded digest. All profiles keep the guardrail on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Minimal,
    Balanced,
    Rigorous,
}

impl Profile {
    /// Accepts the plain names used by the file and the CLI, with or without an
    /// accent on `mínimo`.
    pub fn parse(text: &str) -> Result<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "minimo" | "mínimo" => Ok(Self::Minimal),
            "equilibrado" => Ok(Self::Balanced),
            "riguroso" => Ok(Self::Rigorous),
            _ => bail!("perfil desconocido: {text:?}"),
        }
    }

    /// Stable, ASCII name for the JSON file.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Minimal => "minimo",
            Self::Balanced => "equilibrado",
            Self::Rigorous => "riguroso",
        }
    }

    /// Human-facing name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Minimal => "mínimo",
            Self::Balanced => "equilibrado",
            Self::Rigorous => "riguroso",
        }
    }

    /// Bounded memory entries injected at startup. Zero means no injection.
    pub fn memory_entries(self) -> usize {
        match self {
            Self::Minimal => 0,
            Self::Balanced => 5,
            Self::Rigorous => 10,
        }
    }

    /// Character budget for the memory digest.
    pub fn memory_chars(self) -> usize {
        match self {
            Self::Minimal => 0,
            Self::Balanced => 1_200,
            Self::Rigorous => 2_000,
        }
    }

    /// Whether a proportional task document is required for risky work.
    pub fn task_documents(self) -> bool {
        !matches!(self, Self::Minimal)
    }

    /// Whether a receipt is required before calling a task verified.
    pub fn receipt_required(self) -> bool {
        !matches!(self, Self::Minimal)
    }

    /// Whether deterministic review depth is shown in the sidebar.
    pub fn review_required(self) -> bool {
        !matches!(self, Self::Minimal)
    }

    /// Whether file-derived decisions appear in the notice strip.
    pub fn notices(self) -> bool {
        !matches!(self, Self::Minimal)
    }

    /// Build a plan with no per-panel override.
    pub fn plan_for(self, panel: PanelMode) -> FlowPlan {
        FlowPlan {
            project: self,
            panel,
            resolved: match panel {
                PanelMode::Off => None,
                _ => Some(self),
            },
            enabled: panel != PanelMode::Off,
            memory_entries: if panel == PanelMode::Off {
                0
            } else {
                self.memory_entries()
            },
            memory_chars: if panel == PanelMode::Off {
                0
            } else {
                self.memory_chars()
            },
            task_documents: panel != PanelMode::Off && self.task_documents(),
            receipt_required: panel != PanelMode::Off && self.receipt_required(),
            review_required: panel != PanelMode::Off && self.review_required(),
            notices: panel != PanelMode::Off && self.notices(),
            guard: true,
        }
    }
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl Serialize for Profile {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Profile {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).map_err(de::Error::custom)
    }
}

/// How one panel relates to the project profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelMode {
    /// Use the project profile.
    Inherit,
    /// Skip the flow for this panel; the guardrail stays on.
    Off,
    /// Use a named profile for this panel.
    Profile(Profile),
}

impl PanelMode {
    pub fn parse(text: &str) -> Result<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "inherit" | "heredado" | "proyecto" => Ok(Self::Inherit),
            "off" | "none" | "ninguno" => Ok(Self::Off),
            other => Ok(Self::Profile(Profile::parse(other)?)),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Off => "off",
            Self::Profile(profile) => profile.as_str(),
        }
    }
}

impl fmt::Display for PanelMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Inherit => f.write_str("heredado"),
            Self::Off => f.write_str("off"),
            Self::Profile(profile) => f.write_str(profile.label()),
        }
    }
}

impl Serialize for PanelMode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for PanelMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).map_err(de::Error::custom)
    }
}

/// Hand-editable project file. Missing file means the balanced profile with no
/// overrides; a present file must declare the current schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileConfig {
    pub schema: String,
    pub project: Profile,
    #[serde(default)]
    pub panels: BTreeMap<String, PanelMode>,
}

impl Default for ProfileConfig {
    fn default() -> Self {
        Self {
            schema: SCHEMA.to_owned(),
            project: Profile::Balanced,
            panels: BTreeMap::new(),
        }
    }
}

/// Path of the profile file under a workflow root.
pub fn panel_path(root: &Path) -> PathBuf {
    root.join(FILE_NAME)
}

impl ProfileConfig {
    /// Read the file. A missing file is normal and yields the declared default.
    pub fn load(root: &Path) -> Result<Self> {
        let path = panel_path(root);
        let raw = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default())
            }
            Err(error) => return Err(error).with_context(|| format!("read {}", path.display())),
        };
        Self::parse_text(&raw).map_err(anyhow::Error::msg)
    }

    /// Parse and validate a JSON document without touching the filesystem. The
    /// web `/config` editor uses the same rules as `load`.
    pub fn parse_text(raw: &str) -> Result<Self, String> {
        let config: Self = serde_json::from_str(raw).map_err(|error| error.to_string())?;
        if config.schema != SCHEMA {
            return Err(format!("unsupported profile schema; expected {SCHEMA}"));
        }
        Ok(config)
    }

    /// Write the file atomically. The caller applies the path guardrail and
    /// keeps a backup before calling this.
    pub fn write(&self, root: &Path) -> Result<PathBuf> {
        let path = panel_path(root);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        }
        let temporary = root.join(format!(".{FILE_NAME}.harpe-tmp"));
        let text = format!("{}\n", serde_json::to_string_pretty(self)?);
        fs::write(&temporary, &text).with_context(|| format!("write {}", temporary.display()))?;
        if let Err(error) = fs::rename(&temporary, &path) {
            let _ = fs::remove_file(&temporary);
            return Err(error).with_context(|| format!("publish {}", path.display()));
        }
        Ok(path)
    }

    pub fn set_project(&mut self, profile: Profile) {
        self.project = profile;
    }

    /// Set or clear a per-panel override. Returns whether anything changed.
    pub fn set_panel(&mut self, id: &str, mode: PanelMode) -> bool {
        if mode == PanelMode::Inherit {
            return self.panels.remove(id).is_some();
        }
        let changed = self.panels.get(id) != Some(&mode);
        self.panels.insert(id.to_owned(), mode);
        changed
    }

    /// Resolve the plan for a panel id; `None` is the project-level view.
    pub fn plan(&self, panel_id: Option<&str>) -> FlowPlan {
        match panel_id.and_then(|id| self.panels.get(id)).copied() {
            Some(PanelMode::Profile(profile)) => profile.plan_for(PanelMode::Profile(profile)),
            Some(mode) => self.project.plan_for(mode),
            None => self.project.plan_for(PanelMode::Inherit),
        }
    }
}

/// One declared piece of the flow and its effective setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PieceSetting {
    pub piece: &'static str,
    pub enabled: bool,
    /// Entries for memory, a boolean limit for the other declared pieces.
    pub limit: usize,
}

/// Effective flow plan for a project or panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowPlan {
    pub project: Profile,
    pub panel: PanelMode,
    pub resolved: Option<Profile>,
    pub enabled: bool,
    pub memory_entries: usize,
    pub memory_chars: usize,
    pub task_documents: bool,
    pub receipt_required: bool,
    pub review_required: bool,
    pub notices: bool,
    pub guard: bool,
}

impl FlowPlan {
    /// Short label for a title bar or a detail line.
    pub fn label(&self) -> String {
        match self.resolved {
            Some(profile) => profile.label().to_owned(),
            None => "off".to_owned(),
        }
    }

    /// The same plan as a stable table, used by `harpe profile show`.
    pub fn pieces(&self) -> Vec<PieceSetting> {
        vec![
            PieceSetting {
                piece: "memory",
                enabled: self.memory_entries > 0,
                limit: self.memory_entries,
            },
            PieceSetting {
                piece: "tasks",
                enabled: self.task_documents,
                limit: usize::from(self.task_documents),
            },
            PieceSetting {
                piece: "receipts",
                enabled: self.receipt_required,
                limit: usize::from(self.receipt_required),
            },
            PieceSetting {
                piece: "review",
                enabled: self.review_required,
                limit: usize::from(self.review_required),
            },
            PieceSetting {
                piece: "notices",
                enabled: self.notices,
                limit: usize::from(self.notices),
            },
            PieceSetting {
                piece: "guard",
                enabled: self.guard,
                limit: 1,
            },
        ]
    }

    /// Memory injection budget. Explicit CLI flags win over the profile; a
    /// fast or bypassed plan returns zero, which means no injection at all.
    pub fn memory_budget(
        &self,
        explicit_entries: Option<usize>,
        explicit_chars: Option<usize>,
    ) -> (usize, usize) {
        if !self.enabled || self.memory_entries == 0 {
            return (0, 0);
        }
        (
            explicit_entries.unwrap_or(self.memory_entries),
            explicit_chars.unwrap_or(self.memory_chars),
        )
    }

    /// Bytes of file-derived cost that this plan would actually read.
    pub fn enabled_bytes(&self, cost: &CostReport) -> u64 {
        cost.lines
            .iter()
            .filter(|line| match line.piece {
                "memory" => self.memory_entries > 0,
                "tasks" => self.task_documents,
                "receipts" => self.receipt_required,
                _ => false,
            })
            .map(|line| line.bytes)
            .sum()
    }
}

/// One file-derived cost line. No timings or token counts are guessed here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CostLine {
    pub piece: &'static str,
    pub files: usize,
    pub bytes: u64,
}

/// Read-only cost counter over the plain files the flow already writes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CostReport {
    pub lines: Vec<CostLine>,
    pub files: usize,
    pub bytes: u64,
}

impl CostReport {
    /// Count Markdown memory/task documents and JSON receipts under `root`.
    /// Missing directories are normal: they mean no evidence yet.
    pub fn read(root: &Path) -> Result<Self> {
        let mut lines = Vec::new();
        for (piece, dir, extension) in [
            ("memory", "memory", "md"),
            ("tasks", "tasks", "md"),
            ("receipts", "receipts", "json"),
        ] {
            let (files, bytes) = count_files(&root.join(dir), extension)?;
            lines.push(CostLine {
                piece,
                files,
                bytes,
            });
        }
        let files = lines.iter().map(|line| line.files).sum();
        let bytes = lines.iter().map(|line| line.bytes).sum();
        Ok(Self {
            lines,
            files,
            bytes,
        })
    }

    /// Compact label for a title bar or detail line.
    pub fn label(&self) -> String {
        format!("{} archivos · {}", self.files, format_bytes(self.bytes))
    }
}

/// Human-readable byte count, shared by the CLI and the TUI.
pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let value = bytes as f64;
    if value < KIB {
        format!("{bytes} B")
    } else if value < KIB * KIB {
        format!("{:.1} KiB", value / KIB)
    } else {
        format!("{:.1} MiB", value / (KIB * KIB))
    }
}

fn count_files(dir: &Path, extension: &str) -> Result<(usize, u64)> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
        Err(error) => return Err(error).with_context(|| format!("read {}", dir.display())),
    };
    let mut files = 0;
    let mut bytes = 0;
    for entry in entries {
        let entry = entry.with_context(|| format!("read {}", dir.display()))?;
        let path = entry.path();
        if !entry.file_type()?.is_file()
            || path.extension().and_then(|ext| ext.to_str()) != Some(extension)
        {
            continue;
        }
        files += 1;
        bytes += entry.metadata()?.len();
    }
    Ok((files, bytes))
}

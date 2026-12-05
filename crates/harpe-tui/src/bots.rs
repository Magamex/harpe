//! `bots.json`: declared sessions a person starts by hand from `/config`.
//!
//! The file never launches anything by itself. A bot is a name, a role, an
//! argv and an optional working directory; the web starts it only when
//! `--allow-start` is present. There is no shell here: `command` is split with
//! the mux's quoting rules and handed to the daemon as the child's argv, so a
//! typo can start a useless process but cannot become a shell pipeline. There
//! is no worktree either: that belongs to `delegate`, which has its own
//! approval and handoff path.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::command::split_command_line;

pub const SCHEMA: &str = "harpe-bots/v1";
pub const FILE_NAME: &str = "bots.json";
/// A hand-edited declaration never needs more than this.
pub const MAX_BYTES: usize = 16 * 1024;
pub const MAX_BOTS: usize = 20;
pub const MAX_ID_CHARS: usize = 32;
pub const MAX_NAME_CHARS: usize = 40;
pub const MAX_COMMAND_CHARS: usize = 300;
pub const MAX_ARGS: usize = 16;
pub const MAX_ARG_CHARS: usize = 200;
pub const MAX_CWD_CHARS: usize = 200;

/// The four roles this build knows. The role is metadata for people and for
/// routing; it does not change the command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Planner,
    Implementer,
    Reviewer,
    Tester,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planner => "planner",
            Self::Implementer => "implementer",
            Self::Reviewer => "reviewer",
            Self::Tester => "tester",
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bot {
    pub id: String,
    pub name: String,
    pub role: Role,
    pub command: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub memory: bool,
}

/// The whole file. Keys are exact; an absent `bots` is an empty list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotsConfig {
    pub schema: String,
    #[serde(default)]
    pub bots: Vec<Bot>,
}

impl Default for BotsConfig {
    fn default() -> Self {
        Self {
            schema: SCHEMA.to_owned(),
            bots: Vec::new(),
        }
    }
}

fn plain_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy().into_owned();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            PathBuf::from(format!(r"\\{rest}"))
        } else if let Some(rest) = text.strip_prefix(r"\\?\") {
            PathBuf::from(rest.to_owned())
        } else {
            path
        }
    }
    #[cfg(not(windows))]
    {
        path
    }
}

fn valid_id(text: &str) -> bool {
    let count = text.chars().count();
    (1..=MAX_ID_CHARS).contains(&count)
        && text
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
}

fn valid_provider(text: &str) -> bool {
    let count = text.chars().count();
    (1..=MAX_ID_CHARS).contains(&count)
        && text
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
}

/// `cwd` is a plain relative path: no drive, no root and no empty string. The
/// canonical check against the project happens later, with the real repo.
fn valid_cwd(text: &str) -> bool {
    let count = text.chars().count();
    if count == 0 || count > MAX_CWD_CHARS || text.chars().any(char::is_control) {
        return false;
    }
    let path = Path::new(text);
    path.components().all(|part| {
        matches!(
            part,
            Component::Normal(_) | Component::CurDir | Component::ParentDir
        )
    })
}

impl Bot {
    /// The argv the daemon receives. No shell, no expansion; `split_command_line`
    /// only groups quoted whitespace.
    pub fn argv(&self) -> Result<Vec<String>, String> {
        let count = self.command.chars().count();
        if count == 0 || count > MAX_COMMAND_CHARS {
            return Err("command fuera de 1..=300".to_owned());
        }
        if self.command.chars().any(char::is_control) {
            return Err("command con caracteres de control".to_owned());
        }
        let tokens = split_command_line(&self.command)?;
        if tokens.len() > MAX_ARGS {
            return Err(format!("más de {MAX_ARGS} argumentos"));
        }
        for token in &tokens {
            if token.chars().count() > MAX_ARG_CHARS {
                return Err(format!("argumento de más de {MAX_ARG_CHARS} caracteres"));
            }
        }
        Ok(tokens)
    }
}

impl BotsConfig {
    /// Read `<dir>/bots.json`. A missing file is an empty declaration set; a
    /// broken or oversized file is a bounded reason and no bots.
    pub fn load(dir: &Path) -> Result<BotsConfig, String> {
        let path = dir.join(FILE_NAME);
        let raw = match fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(BotsConfig::default())
            }
            Err(_) => return Err("no se pudo leer bots.json".to_owned()),
        };
        BotsConfig::parse_text(&raw)
    }

    /// Parse and validate the structure without touching the project. The
    /// provider/cwd checks that need `providers.json` and the repo are applied
    /// by `context_error` and `cwd_for` before a start.
    pub fn parse_text(raw: &str) -> Result<BotsConfig, String> {
        if raw.len() > MAX_BYTES {
            return Err("bots.json supera 16 KB".to_owned());
        }
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let file: BotsConfig = serde_json::from_str(raw).map_err(|error| error.to_string())?;
        if file.schema != SCHEMA {
            return Err(format!("schema distinto de {SCHEMA}"));
        }
        if file.bots.len() > MAX_BOTS {
            return Err(format!("más de {MAX_BOTS} bots"));
        }
        let mut ids = HashSet::new();
        for bot in &file.bots {
            if !valid_id(&bot.id) {
                return Err("id inválido: usa [a-z0-9-] de 1 a 32".to_owned());
            }
            if !ids.insert(bot.id.as_str()) {
                return Err(format!("id duplicado: {}", bot.id));
            }
            let name = bot.name.chars().count();
            if name == 0 || name > MAX_NAME_CHARS || bot.name.chars().any(char::is_control) {
                return Err(format!("nombre inválido: {}", bot.id));
            }
            bot.argv()?;
            if let Some(cwd) = &bot.cwd {
                if !valid_cwd(cwd) {
                    return Err(format!("cwd inválido: {}", bot.id));
                }
            }
            if let Some(provider) = &bot.provider {
                if !valid_provider(provider) {
                    return Err(format!("provider inválido: {}", bot.id));
                }
            }
        }
        Ok(file)
    }

    pub fn find(&self, id: &str) -> Option<&Bot> {
        self.bots.iter().find(|bot| bot.id == id)
    }

    /// First reason this bot cannot start, checked against the project and the
    /// optional provider declarations. The id is not echoed by the web; the
    /// caller adds it only where the value is safe (the bot id).
    pub fn context_error(&self, dir: &Path, repo: &Path, bot: &Bot) -> Option<&'static str> {
        if let Some(provider) = &bot.provider {
            match crate::providers::load(dir) {
                Ok(providers) => {
                    if !providers.has_role(provider) {
                        return Some("provider desconocido");
                    }
                }
                Err(_) => return Some("providers.json inválido"),
            }
        }
        if let Some(cwd) = &bot.cwd {
            let target = repo.join(cwd);
            if !target.exists() {
                return Some("cwd no existe");
            }
            if !target.is_dir() {
                return Some("cwd no es directorio");
            }
            if harpe_guard::require_safe(repo, &target, false).is_err() {
                return Some("cwd fuera del proyecto");
            }
        }
        None
    }

    /// Canonical working directory handed to the daemon, always inside `repo`.
    /// Windows canonicalization returns a `\\?\` verbatim path; `cmd.exe`
    /// rejects that as a working directory, so the presentation prefix is
    /// stripped (the path still points at the same place).
    pub fn cwd_for(&self, bot: &Bot, repo: &Path) -> Result<PathBuf, String> {
        let target = match &bot.cwd {
            Some(cwd) => repo.join(cwd),
            None => repo.to_path_buf(),
        };
        let canonical = fs::canonicalize(&target).map_err(|_| "cwd no existe".to_owned())?;
        Ok(plain_path(canonical))
    }

    /// First context error across the list, for the `/api/bots` banner.
    pub fn first_error(&self, dir: &Path, repo: &Path) -> Option<String> {
        self.bots.iter().find_map(|bot| {
            self.context_error(dir, repo, bot)
                .map(|reason| format!("{}: {reason}", bot.id))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minimal_file_parses_and_unknown_fields_do_not() {
        let raw = r#"{"schema":"harpe-bots/v1","bots":[{"id":"reviewer","name":"Reviewer","role":"reviewer","command":"opencode","cwd":".","memory":true}]}"#;
        let config = BotsConfig::parse_text(raw).expect("valid");
        assert_eq!(config.bots.len(), 1);
        assert_eq!(config.bots[0].role, Role::Reviewer);
        assert!(config.bots[0].memory);
        assert!(
            BotsConfig::parse_text(r#"{"schema":"harpe-bots/v1","bots":[],"extra":true}"#).is_err()
        );
        assert!(BotsConfig::parse_text(r#"{"schema":"harpe-bots/v2","bots":[]}"#).is_err());
    }

    #[test]
    fn ids_roles_and_commands_are_bounded() {
        let base = |id: &str, role: &str, command: &str| {
            format!(
                r#"{{"schema":"harpe-bots/v1","bots":[{{"id":"{id}","name":"N","role":"{role}","command":"{command}"}}]}}"#
            )
        };
        assert!(BotsConfig::parse_text(&base("a", "planner", "echo ok")).is_ok());
        assert!(BotsConfig::parse_text(&base("A", "planner", "echo ok")).is_err());
        assert!(BotsConfig::parse_text(&base("a", "wizard", "echo ok")).is_err());
        assert!(BotsConfig::parse_text(&base("a", "planner", "echo\u{7}")).is_err());
        let twice = r#"{"schema":"harpe-bots/v1","bots":[{"id":"a","name":"N","role":"tester","command":"echo"},{"id":"a","name":"M","role":"tester","command":"echo"}]}"#;
        assert!(BotsConfig::parse_text(twice).is_err());
    }
}

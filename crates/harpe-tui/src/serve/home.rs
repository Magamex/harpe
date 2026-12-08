//! Unified cockpit at `/home`: projects, sessions, bots, one terminal and the
//! read-only evidence column, composed from the endpoints the other pages
//! already expose. Nothing here writes: the page only reads APIs and, with
//! `--allow-input`/`--allow-start`, drives the terminal and the bot start.

use std::path::{Path, PathBuf};

use harpe_server::session::SessionInfo;
use serde::Serialize;
use serde_json::Value;

use crate::serve::ServeOptions;

pub const PAGE: &str = include_str!("assets/home.html");
pub const CSS: &str = include_str!("assets/home.css");
pub const JS: &str = include_str!("assets/home.js");

/// The four flags the page needs to disable controls. `/api/state` carries the
/// same object (additive) and the server stays the authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Capabilities {
    pub input: bool,
    pub resize: bool,
    pub start: bool,
    pub write: bool,
}

impl Capabilities {
    pub fn new(input: bool, resize: bool, start: bool, write: bool) -> Self {
        Self {
            input,
            resize,
            start,
            write,
        }
    }
}

pub fn capabilities(options: &ServeOptions) -> Capabilities {
    Capabilities::new(
        options.allow_input,
        options.allow_resize,
        options.allow_start,
        options.allow_write,
    )
}

/// Boot payload injected as `<script type="application/json">`: only the chosen
/// session and the four flags, never a token, a pipe or a path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Startup {
    pub session: Option<String>,
    pub capabilities: Capabilities,
}

/// Server-side choice of the initial session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Initial {
    pub session: Option<String>,
    /// A `?session=` was asked for and is not live: the page shows the notice.
    pub requested_missing: bool,
}

/// `?session=` wins when it is alive; otherwise the first live session and
/// `requested_missing` (only when one was asked for). No live sessions → `None`.
pub fn initial_session(requested: Option<&str>, sessions: &[SessionInfo]) -> Initial {
    let first_live = || {
        sessions
            .iter()
            .find(|info| info.alive)
            .map(|info| info.id.clone())
    };
    match requested {
        Some(requested) if !requested.is_empty() => match sessions
            .iter()
            .find(|info| info.alive && info.id == requested)
        {
            Some(found) => Initial {
                session: Some(found.id.clone()),
                requested_missing: false,
            },
            None => Initial {
                session: first_live(),
                requested_missing: true,
            },
        },
        _ => Initial {
            session: first_live(),
            requested_missing: false,
        },
    }
}

/// `/home` HTML with the boot JSON replaced. The JSON is escaped for HTML so a
/// session id can never close the script tag.
pub fn page(caps: Capabilities, sessions: &[SessionInfo], requested: Option<&str>) -> String {
    let initial = initial_session(requested, sessions);
    let startup = Startup {
        session: initial.session,
        capabilities: caps,
    };
    let boot = serde_json::to_string(&startup)
        .unwrap_or_else(|_| "{\"session\":null}".to_owned())
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    PAGE.replace("__HOME_BOOT__", &boot)
}

/// What the page may ask to create. The body is closed: no command, no cwd, no
/// argv ever comes from the web.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionKind {
    Shell,
    Bot(String),
}

impl SessionKind {
    pub fn parse(value: &Value) -> Result<Self, String> {
        let Some(object) = value.as_object() else {
            return Err("el cuerpo no es un objeto".to_owned());
        };
        for key in object.keys() {
            if key != "kind" && key != "id" {
                return Err(format!("campo no permitido: {key}"));
            }
        }
        match object.get("kind").and_then(Value::as_str) {
            Some("shell") => {
                if object.contains_key("id") {
                    return Err("shell no lleva id".to_owned());
                }
                Ok(Self::Shell)
            }
            Some("bot") => match object.get("id").and_then(Value::as_str) {
                Some(id) if !id.trim().is_empty() => Ok(Self::Bot(id.to_owned())),
                _ => Err("bot sin id".to_owned()),
            },
            Some(other) => Err(format!("kind inválido: {other}")),
            None => Err("falta kind".to_owned()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    NotFound,
    Rejected(String),
}

/// Host shell: `cmd.exe /K` on Windows, `$SHELL` or `/bin/sh` elsewhere.
pub fn shell_command() -> Vec<String> {
    #[cfg(windows)]
    {
        vec!["cmd.exe".to_owned(), "/K".to_owned()]
    }
    #[cfg(not(windows))]
    {
        let shell = std::env::var("SHELL")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "/bin/sh".to_owned());
        vec![shell]
    }
}

/// Resolves the argv (and optional cwd) for a declared kind. `shell` uses the
/// host default; `bot` uses the declaration in `bots.json`, with the same
/// checks as `POST /api/bots/<id>/start`.
pub fn command_for(
    kind: &SessionKind,
    dir: &Path,
    repo: &Path,
) -> Result<(Vec<String>, Option<PathBuf>), CommandError> {
    match kind {
        SessionKind::Shell => Ok((shell_command(), None)),
        SessionKind::Bot(id) => {
            let config = crate::bots::BotsConfig::load(dir).map_err(CommandError::Rejected)?;
            let bot = config.find(id).ok_or(CommandError::NotFound)?;
            if let Some(reason) = config.context_error(dir, repo, bot) {
                return Err(CommandError::Rejected(reason.to_owned()));
            }
            let cwd = config.cwd_for(bot, repo).map_err(CommandError::Rejected)?;
            let mut command = bot.argv().map_err(CommandError::Rejected)?;
            if bot.memory {
                command = crate::memory::with_memory(command, Some(&dir.join("memory")), 10, 4_000)
                    .map_err(|_| {
                        CommandError::Rejected("no se pudo inyectar la memoria".to_owned())
                    })?;
            }
            Ok((command, Some(cwd)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn options(input: bool, resize: bool, start: bool, write: bool) -> ServeOptions {
        ServeOptions {
            pipe: String::new(),
            dir: std::path::PathBuf::from(".harpe"),
            port: 0,
            token: None,
            open: false,
            allow_input: input,
            allow_resize: resize,
            allow_write: write,
            allow_start: start,
            panel_tokens: Vec::new(),
            projects: Vec::new(),
        }
    }

    fn session(id: &str, alive: bool) -> SessionInfo {
        serde_json::from_value(json!({
            "id": id,
            "command": ["cmd.exe"],
            "alive": alive,
            "cols": 80,
            "rows": 24,
            "state": "Unknown",
            "needs_decision": false,
            "lines": 0,
            "bytes": 0,
            "limit_lines": 1000,
        }))
        .expect("session")
    }

    #[test]
    fn session_kind_is_a_closed_body() {
        assert_eq!(
            SessionKind::parse(&json!({"kind": "shell"})),
            Ok(SessionKind::Shell)
        );
        assert_eq!(
            SessionKind::parse(&json!({"kind": "bot", "id": "reviewer"})),
            Ok(SessionKind::Bot("reviewer".to_owned()))
        );
        for body in [
            json!({"kind": "bot"}),
            json!({"kind": "bot", "id": ""}),
            json!({"kind": "shell", "command": "calc"}),
            json!({"kind": "bot", "id": "a", "cwd": "x"}),
            json!({"kind": "bot", "id": "a", "argv": []}),
            json!({"kind": "shell", "id": "x"}),
            json!({"kind": "nope"}),
            json!({}),
            json!([]),
        ] {
            assert!(SessionKind::parse(&body).is_err(), "{body}");
        }
    }

    #[test]
    fn command_for_resolves_shell_and_bot() {
        let bucket = std::env::temp_dir().join(format!(
            "harpe-home-command-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let harpe = bucket.join(".harpe");
        std::fs::create_dir_all(&harpe).expect("temp");
        std::fs::write(
            harpe.join("bots.json"),
            r#"{"schema":"harpe-bots/v1","bots":[
                {"id":"b","name":"B","role":"tester","command":"opencode"}]}"#,
        )
        .expect("bots.json");

        let (command, cwd) = command_for(&SessionKind::Shell, &harpe, &bucket).expect("shell");
        assert_eq!(command, shell_command());
        assert!(cwd.is_none());
        #[cfg(windows)]
        assert_eq!(command, vec!["cmd.exe".to_owned(), "/K".to_owned()]);
        #[cfg(not(windows))]
        assert_eq!(command.len(), 1);

        let (command, cwd) =
            command_for(&SessionKind::Bot("b".to_owned()), &harpe, &bucket).expect("bot");
        assert_eq!(command, vec!["opencode".to_owned()]);
        let cwd = cwd.expect("bot cwd");
        assert!(cwd.is_dir());
        assert_eq!(cwd.file_name(), bucket.file_name());

        assert_eq!(
            command_for(&SessionKind::Bot("missing".to_owned()), &harpe, &bucket),
            Err(CommandError::NotFound)
        );
        // A broken declaration rejects every bot instead of guessing.
        std::fs::write(harpe.join("bots.json"), "{ no soy json").expect("broken");
        assert!(matches!(
            command_for(&SessionKind::Bot("b".to_owned()), &harpe, &bucket),
            Err(CommandError::Rejected(_))
        ));
        let _ = std::fs::remove_dir_all(&bucket);
    }

    #[test]
    fn capabilities_are_only_the_four_flags() {
        let caps = capabilities(&options(true, false, true, false));
        assert_eq!(
            caps,
            Capabilities {
                input: true,
                resize: false,
                start: true,
                write: false
            }
        );
        let value = serde_json::to_value(caps).expect("json");
        assert_eq!(
            value,
            json!({"input": true, "resize": false, "start": true, "write": false})
        );
    }

    #[test]
    fn initial_session_prefers_the_requested_live_one() {
        let sessions = vec![session("a", true), session("b", true)];
        let initial = initial_session(Some("b"), &sessions);
        assert_eq!(initial.session.as_deref(), Some("b"));
        assert!(!initial.requested_missing);

        let initial = initial_session(Some("gone"), &sessions);
        assert_eq!(initial.session.as_deref(), Some("a"));
        assert!(initial.requested_missing);

        let dead = vec![session("a", false), session("b", true)];
        let initial = initial_session(Some("a"), &dead);
        assert_eq!(initial.session.as_deref(), Some("b"), "una muerta no gana");
        assert!(initial.requested_missing);

        let none = initial_session(None, &sessions);
        assert_eq!(none.session.as_deref(), Some("a"));
        assert!(!none.requested_missing);

        assert_eq!(initial_session(None, &[]).session, None);
        assert_eq!(
            initial_session(Some("x"), &[session("a", false)]).session,
            None
        );
    }

    #[test]
    fn boot_json_has_only_session_and_capabilities() {
        let sessions = vec![session("s1", true)];
        let html = page(
            capabilities(&options(true, false, true, false)),
            &sessions,
            None,
        );
        let start = html.find("__HOME_BOOT__").is_none();
        assert!(start, "el placeholder se reemplaza");
        let marker = r#"<script type="application/json" id="home-boot">"#;
        let at = html.find(marker).expect("boot script") + marker.len();
        let rest = &html[at..];
        let end = rest.find("</script>").expect("close");
        let value: serde_json::Value = serde_json::from_str(&rest[..end]).expect("JSON");
        let object = value.as_object().expect("object");
        let keys: Vec<&str> = object.keys().map(String::as_str).collect();
        assert_eq!(keys.len(), 2, "{value}");
        assert_eq!(value["session"], "s1");
        assert_eq!(
            value["capabilities"],
            json!({"input": true, "resize": false, "start": true, "write": false})
        );
        assert!(!html.contains("token"), "el HTML no lleva token");
    }
}

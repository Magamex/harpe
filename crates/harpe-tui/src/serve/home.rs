//! Unified cockpit at `/home`: projects, sessions, bots, one terminal and the
//! read-only evidence column, composed from the endpoints the other pages
//! already expose. Nothing here writes: the page only reads APIs and, with
//! `--allow-input`/`--allow-start`, drives the terminal and the bot start.

use harpe_server::session::SessionInfo;
use serde::Serialize;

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

//! Unified cockpit at `/home`: projects, sessions, bots, one terminal and the
//! read-only evidence column, composed from the endpoints the other pages
//! already expose. Nothing here writes: the page only reads APIs and, with
//! `--allow-input`/`--allow-start`, drives the terminal and the bot start.

use std::path::{Path, PathBuf};

use harpe_server::session::SessionInfo;
use serde::Serialize;
use serde_json::Value;

use crate::serve::projects::Project;
use crate::serve::ServeOptions;

pub const PAGE: &str = include_str!("assets/home.html");
pub const CSS: &str = include_str!("assets/home.css");
pub const JS: &str = include_str!("assets/home.js");
pub const AVISOS: &str = include_str!("assets/avisos.js");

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

/// One keyboard shortcut of `/home`. The help overlay is painted from this same
/// table, so it cannot drift from what the page dispatches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Shortcut {
    pub key: &'static str,
    pub label: &'static str,
    pub action: &'static str,
}

/// Every action the page knows how to run; a shortcut must point at one.
pub const ACTIONS: &[&str] = &[
    "section:left",
    "section:center",
    "section:right",
    "section:inbox",
    "section:tasks",
    "new",
    "close",
    "right",
    "refresh",
    "help",
    "search",
];

/// Mirrors the TUI where it can: `c` creates, `x` closes, `r` refreshes, `?`
/// opens help, digits pick a section. `n` and `R` stay free (next panel and
/// rename in the TUI).
pub const SHORTCUTS: &[Shortcut] = &[
    Shortcut {
        key: "1",
        label: "proyectos",
        action: "section:left",
    },
    Shortcut {
        key: "2",
        label: "terminal",
        action: "section:center",
    },
    Shortcut {
        key: "3",
        label: "evidencia",
        action: "section:right",
    },
    Shortcut {
        key: "4",
        label: "bandeja",
        action: "section:inbox",
    },
    Shortcut {
        key: "5",
        label: "tareas",
        action: "section:tasks",
    },
    Shortcut {
        key: "c",
        label: "nueva sesión",
        action: "new",
    },
    Shortcut {
        key: "x",
        label: "cerrar la pestaña activa",
        action: "close",
    },
    Shortcut {
        key: "b",
        label: "mostrar u ocultar la columna derecha",
        action: "right",
    },
    Shortcut {
        key: "r",
        label: "refrescar estado, evidencia y git",
        action: "refresh",
    },
    Shortcut {
        key: "?",
        label: "esta ayuda",
        action: "help",
    },
    Shortcut {
        key: "/",
        label: "buscar en el proyecto activo",
        action: "search",
    },
];

/// Boot payload injected as `<script type="application/json">`: only the chosen
/// session and the four flags, never a token, a pipe or a path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Startup {
    pub session: Option<String>,
    pub capabilities: Capabilities,
    /// The same table the page dispatches and paints the help from.
    pub shortcuts: &'static [Shortcut],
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
        shortcuts: SHORTCUTS,
    };
    let boot = serde_json::to_string(&startup)
        .unwrap_or_else(|_| "{\"session\":null}".to_owned())
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    PAGE.replace("__HOME_BOOT__", &boot)
}

/// What the page may ask to create. The body is closed: no command, no cwd, no
/// argv ever comes from the web. A shell may name a declared project by its
/// stable id; a bot never does, because its cwd is its own declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionKind {
    Shell {
        project: Option<String>,
    },
    Bot(String),
    /// A saved session from the mux sidecar, reopened with its own command.
    Reopen(String),
}

impl SessionKind {
    pub fn parse(value: &Value) -> Result<Self, String> {
        let Some(object) = value.as_object() else {
            return Err("el cuerpo no es un objeto".to_owned());
        };
        for key in object.keys() {
            // `entry` only belongs to a reopen; the other kinds stay closed.
            let reopen = object.get("kind").and_then(Value::as_str) == Some("reopen");
            let allowed = key == "kind"
                || (reopen && key == "entry")
                || (!reopen && (key == "id" || key == "project"));
            if !allowed {
                return Err(format!("campo no permitido: {key}"));
            }
        }
        match object.get("kind").and_then(Value::as_str) {
            Some("shell") => {
                if object.contains_key("id") {
                    return Err("shell no lleva id".to_owned());
                }
                let project = match object.get("project") {
                    None => None,
                    Some(Value::String(text)) if !text.trim().is_empty() => {
                        Some(text.trim().to_owned())
                    }
                    Some(Value::String(_)) => return Err("project vacío".to_owned()),
                    Some(_) => return Err("project tiene que ser texto".to_owned()),
                };
                Ok(Self::Shell { project })
            }
            Some("bot") => {
                if object.contains_key("project") {
                    return Err("project no se combina con bot".to_owned());
                }
                match object.get("id").and_then(Value::as_str) {
                    Some(id) if !id.trim().is_empty() => Ok(Self::Bot(id.to_owned())),
                    _ => Err("bot sin id".to_owned()),
                }
            }
            Some("reopen") => match object.get("entry").and_then(Value::as_str) {
                Some(entry) if !entry.trim().is_empty() => {
                    Ok(Self::Reopen(entry.trim().to_owned()))
                }
                _ => Err("reopen sin entry".to_owned()),
            },
            Some(other) => Err(format!("kind inválido: {other}")),
            None => Err("falta kind".to_owned()),
        }
    }

    /// The project the caller asked for, if any: only a shell carries one.
    pub fn project(&self) -> Option<&str> {
        match self {
            Self::Shell { project } => project.as_deref(),
            Self::Bot(_) | Self::Reopen(_) => None,
        }
    }
}

/// What a `project` id means against the projects of this run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectChoice {
    /// No `project` in the body: the session keeps the server's cwd.
    None,
    /// A declared project (`--project` or the root of `--dir`).
    Root(PathBuf),
    /// Only known through a delegated session: not a place to open a shell.
    NoCreable(String),
    /// Not among the projects of this run.
    Unknown(String),
}

/// Validates the id against the projects the server was declared with. A id
/// that only exists because a delegated session uses it is not a creation
/// target: two agents in one worktree is the case the design rules out.
pub fn resolve_project(id: Option<&str>, projects: &[Project]) -> ProjectChoice {
    let Some(id) = id else {
        return ProjectChoice::None;
    };
    let Some(project) = projects.iter().find(|project| project.id == id) else {
        return ProjectChoice::Unknown(id.to_owned());
    };
    let creable = project
        .sources
        .iter()
        .any(|source| source == "project" || source == "dir");
    if creable {
        ProjectChoice::Root(project.root.clone())
    } else {
        ProjectChoice::NoCreable(id.to_owned())
    }
}

/// Longest session name the server accepts, in characters.
pub const MAX_TITLE_CHARS: usize = 48;

/// Server-derived name: `shell · <project>`, `shell · <folder>` or `bot <id>`.
/// The browser never sends a title; a name is text for a person, so control
/// characters are dropped, spaces collapsed and the result bounded.
pub fn title_for(kind: &SessionKind, projects: &[Project], cwd: &Path) -> Option<String> {
    let folder = || {
        cwd.file_name()
            .and_then(|name| name.to_str())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
    };
    let raw = match kind {
        SessionKind::Shell { project: Some(id) } => {
            let name = projects
                .iter()
                .find(|project| &project.id == id)
                .map(|project| project.name.clone())
                .or_else(folder);
            match name {
                Some(name) => format!("shell · {name}"),
                None => "shell".to_owned(),
            }
        }
        SessionKind::Shell { project: None } => match folder() {
            Some(name) => format!("shell · {name}"),
            None => "shell".to_owned(),
        },
        SessionKind::Bot(id) => format!("bot {id}"),
        // Reopen never reaches this title rule: the sidecar carries the title.
        SessionKind::Reopen(_) => "shell".to_owned(),
    };
    normalize_title(&raw)
}

/// One pass of the name rules: no control characters, single spaces, trimmed
/// and bounded. An empty result is no name at all.
pub fn normalize_title(raw: &str) -> Option<String> {
    let without_controls: String = raw
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let collapsed = without_controls
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let bounded: String = collapsed.chars().take(MAX_TITLE_CHARS).collect();
    let trimmed = bounded.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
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
/// host default and runs in the project root when the body named one, or in the
/// server's own cwd otherwise; `bot` uses the declaration in `bots.json`, with
/// the same checks as `POST /api/bots/<id>/start`.
pub fn command_for(
    kind: &SessionKind,
    dir: &Path,
    repo: &Path,
    cwd: &Path,
    projects: &[Project],
) -> Result<(Vec<String>, Option<PathBuf>), CommandError> {
    match kind {
        SessionKind::Shell { project } => match resolve_project(project.as_deref(), projects) {
            // The daemon would fall back to the user's home when `cwd` is
            // absent, which is not "the server's working directory".
            ProjectChoice::None => Ok((shell_command(), Some(cwd.to_path_buf()))),
            ProjectChoice::Root(root) => Ok((shell_command(), Some(root))),
            ProjectChoice::NoCreable(_) => Err(CommandError::Rejected(
                "proyecto no creable: sólo existe por una sesión".to_owned(),
            )),
            ProjectChoice::Unknown(_) => {
                Err(CommandError::Rejected("proyecto desconocido".to_owned()))
            }
        },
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
        // The caller resolves a reopen before asking for a command: the saved
        // command and cwd come from the sidecar, never from this table.
        SessionKind::Reopen(_) => Err(CommandError::Rejected(
            "reabrir no usa el comando del servidor".to_owned(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// AC-5: the modal box must scroll its own content; the PR detail with 20
    /// checks does not fit in 90vh.
    #[test]
    fn modal_box_scrolls_its_content() {
        let css = include_str!("assets/home.css");
        let block = css
            .split(".modal-box {")
            .nth(1)
            .and_then(|rest| rest.split('}').next())
            .expect("regla .modal-box");
        assert!(block.contains("max-height: 90vh;"), "{block}");
        assert!(block.contains("overflow: auto;"), "{block}");
        assert!(block.contains("overflow-wrap: anywhere;"), "{block}");
    }

    /// AC-9: the issue body keeps its line breaks and wraps a long word inside
    /// the modal.
    #[test]
    fn issue_body_wraps_long_text() {
        let css = include_str!("assets/home.css");
        let block = css
            .split(".issue-body {")
            .nth(1)
            .and_then(|rest| rest.split('}').next())
            .expect("regla .issue-body");
        assert!(block.contains("white-space: pre-wrap;"), "{block}");
        assert!(block.contains("overflow-wrap: anywhere;"), "{block}");
    }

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
            allow_github: false,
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
            Ok(SessionKind::Shell { project: None })
        );
        assert_eq!(
            SessionKind::parse(&json!({"kind": "shell", "project": " abc "})),
            Ok(SessionKind::Shell {
                project: Some("abc".to_owned())
            })
        );
        assert_eq!(
            SessionKind::parse(&json!({"kind": "bot", "id": "reviewer"})),
            Ok(SessionKind::Bot("reviewer".to_owned()))
        );
        for body in [
            json!({"kind": "bot"}),
            json!({"kind": "bot", "id": ""}),
            json!({"kind": "bot", "id": "a", "project": "abc"}),
            json!({"kind": "shell", "project": ""}),
            json!({"kind": "shell", "project": 7}),
            json!({"kind": "shell", "title": "nombre libre"}),
            json!({"kind": "shell", "command": "calc"}),
            json!({"kind": "bot", "id": "a", "cwd": "x"}),
            json!({"kind": "bot", "id": "a", "argv": []}),
            json!({"kind": "shell", "id": "x"}),
            json!({"kind": "nope"}),
            json!({}),
            json!([]),
        ] {
            let error = SessionKind::parse(&body).expect_err("cuerpo cerrado");
            assert!(!error.is_empty(), "{body}");
        }
    }

    fn project(id: &str, root: &str, sources: &[&str]) -> Project {
        Project {
            id: id.to_owned(),
            name: id.to_owned(),
            root: PathBuf::from(root),
            sources: sources.iter().map(|source| (*source).to_owned()).collect(),
        }
    }

    #[test]
    fn resolve_project_accepts_declared_roots_only() {
        let projects = vec![
            project("aaaa", "C:/repoA", &["project"]),
            project("bbbb", "C:/repoB", &["dir"]),
            project("cccc", "C:/worktree", &["session"]),
        ];
        assert_eq!(resolve_project(None, &projects), ProjectChoice::None);
        assert_eq!(
            resolve_project(Some("aaaa"), &projects),
            ProjectChoice::Root(PathBuf::from("C:/repoA"))
        );
        assert_eq!(
            resolve_project(Some("bbbb"), &projects),
            ProjectChoice::Root(PathBuf::from("C:/repoB"))
        );
        assert_eq!(
            resolve_project(Some("cccc"), &projects),
            ProjectChoice::NoCreable("cccc".to_owned())
        );
        assert_eq!(
            resolve_project(Some("C:/repoA"), &projects),
            ProjectChoice::Unknown("C:/repoA".to_owned())
        );
        assert_eq!(
            resolve_project(Some(".."), &projects),
            ProjectChoice::Unknown("..".to_owned())
        );
    }

    #[test]
    fn titles_come_from_the_kind_and_the_project() {
        let mut projects = vec![
            project("aaaa", "C:/repoA", &["project"]),
            project("bbbb", "C:/repoB", &["dir"]),
        ];
        projects[0].name = "repoA".to_owned();
        projects[1].name = "repoB".to_owned();
        let cwd = std::path::Path::new("C:/repoB");
        assert_eq!(
            title_for(
                &SessionKind::Shell {
                    project: Some("bbbb".to_owned())
                },
                &projects,
                cwd
            ),
            Some("shell · repoB".to_owned())
        );
        assert_eq!(
            title_for(&SessionKind::Shell { project: None }, &projects, cwd),
            Some("shell · repoB".to_owned())
        );
        assert_eq!(
            title_for(
                &SessionKind::Shell { project: None },
                &projects,
                std::path::Path::new("")
            ),
            Some("shell".to_owned()),
            "sin carpeta queda el nombre base"
        );
        assert_eq!(
            title_for(&SessionKind::Bot("reviewer".to_owned()), &projects, cwd),
            Some("bot reviewer".to_owned())
        );
        // The name is the project's name, never its id or its path.
        let title = title_for(
            &SessionKind::Shell {
                project: Some("aaaa".to_owned()),
            },
            &projects,
            cwd,
        )
        .expect("title");
        assert!(title.contains("repoA"), "{title}");
        assert!(!title.contains("aaaa"), "{title}");
        assert!(!title.contains("C:/"), "{title}");
    }

    #[test]
    fn titles_are_normalized_once() {
        assert_eq!(
            normalize_title("  shell   ·\t repoB \n"),
            Some("shell · repoB".to_owned())
        );
        assert_eq!(
            normalize_title("shell\u{1b}[31m"),
            Some("shell [31m".to_owned())
        );
        let long = format!("shell · {}", "x".repeat(80));
        let title = normalize_title(&long).expect("title");
        assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
        assert_eq!(normalize_title("   "), None);
        assert_eq!(normalize_title("\u{7}\u{1b}"), None);
    }

    #[test]
    fn command_for_shells_into_the_declared_project() {
        let bucket = std::env::temp_dir().join(format!(
            "harpe-home-project-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let harpe = bucket.join(".harpe");
        std::fs::create_dir_all(&harpe).expect("temp");
        let projects = vec![
            project("a1", bucket.to_str().expect("utf8"), &["project", "dir"]),
            project("b2", "otro-root-que-no-se-usa", &["session"]),
        ];

        let kind = SessionKind::Shell {
            project: Some("a1".to_owned()),
        };
        let (command, cwd) =
            command_for(&kind, &harpe, &bucket, &bucket, &projects).expect("shell");
        assert_eq!(command, shell_command());
        assert_eq!(cwd.as_deref(), Some(bucket.as_path()));

        let kind = SessionKind::Shell { project: None };
        let (_, cwd) = command_for(&kind, &harpe, &bucket, &bucket, &projects).expect("shell");
        assert_eq!(
            cwd.as_deref(),
            Some(bucket.as_path()),
            "sin project sigue el cwd del servidor"
        );

        let kind = SessionKind::Shell {
            project: Some("b2".to_owned()),
        };
        assert!(matches!(
            command_for(&kind, &harpe, &bucket, &bucket, &projects),
            Err(CommandError::Rejected(reason)) if reason.contains("no creable")
        ));
        let kind = SessionKind::Shell {
            project: Some("nope".to_owned()),
        };
        assert!(matches!(
            command_for(&kind, &harpe, &bucket, &bucket, &projects),
            Err(CommandError::Rejected(reason)) if reason.contains("desconocido")
        ));
        let _ = std::fs::remove_dir_all(&bucket);
    }

    #[test]
    fn the_run_projects_are_the_declared_ones() {
        let root = std::env::temp_dir().join(format!(
            "harpe-home-roots-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).expect("temp");
        let harpe = root.join(".harpe");
        std::fs::create_dir_all(&harpe).expect("dir");
        let declared = vec![root.clone()];
        let (projects, warnings) = crate::serve::projects::roots(&harpe, &declared, &[]);
        assert!(warnings.is_empty() || warnings.iter().all(|w| w.contains("ignorado")));
        assert_eq!(projects.len(), 1, "{projects:?}");
        assert!(projects[0].sources.contains(&"project".to_owned()));
        assert!(projects[0].sources.contains(&"dir".to_owned()));
        assert_eq!(
            resolve_project(Some(&projects[0].id), &projects),
            ProjectChoice::Root(projects[0].root.clone())
        );
        // A project that only a session knows is listed but not creable.
        let worktree = root.join("wt");
        std::fs::create_dir_all(&worktree).expect("wt");
        let (projects, _) = crate::serve::projects::roots(&harpe, &[], &[worktree]);
        assert_eq!(projects.len(), 2, "{projects:?}");
        let only_session = projects
            .iter()
            .find(|project| project.sources == vec!["session".to_owned()])
            .expect("session project");
        assert_eq!(
            resolve_project(Some(&only_session.id), &projects),
            ProjectChoice::NoCreable(only_session.id.clone())
        );
        let _ = std::fs::remove_dir_all(&root);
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

        let (command, cwd) = command_for(
            &SessionKind::Shell { project: None },
            &harpe,
            &bucket,
            &bucket,
            &[],
        )
        .expect("shell");
        assert_eq!(command, shell_command());
        assert_eq!(cwd.as_deref(), Some(bucket.as_path()));
        #[cfg(windows)]
        assert_eq!(command, vec!["cmd.exe".to_owned(), "/K".to_owned()]);
        #[cfg(not(windows))]
        assert_eq!(command.len(), 1);

        let (command, cwd) = command_for(
            &SessionKind::Bot("b".to_owned()),
            &harpe,
            &bucket,
            &bucket,
            &[],
        )
        .expect("bot");
        assert_eq!(command, vec!["opencode".to_owned()]);
        let cwd = cwd.expect("bot cwd");
        assert!(cwd.is_dir());
        assert_eq!(cwd.file_name(), bucket.file_name());

        assert_eq!(
            command_for(
                &SessionKind::Bot("missing".to_owned()),
                &harpe,
                &bucket,
                &bucket,
                &[]
            ),
            Err(CommandError::NotFound)
        );
        // A broken declaration rejects every bot instead of guessing.
        std::fs::write(harpe.join("bots.json"), "{ no soy json").expect("broken");
        assert!(matches!(
            command_for(
                &SessionKind::Bot("b".to_owned()),
                &harpe,
                &bucket,
                &bucket,
                &[]
            ),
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
        assert_eq!(keys.len(), 3, "{value}");
        assert!(keys.contains(&"shortcuts"), "{keys:?}");
        assert_eq!(value["session"], "s1");
        assert_eq!(
            value["capabilities"],
            json!({"input": true, "resize": false, "start": true, "write": false})
        );
        let shortcuts = value["shortcuts"].as_array().expect("shortcuts");
        assert_eq!(shortcuts.len(), SHORTCUTS.len());
        assert_eq!(shortcuts[0]["key"], "1");
        assert_eq!(shortcuts[0]["action"], "section:left");
        assert!(
            shortcuts.iter().any(|row| row["key"] == "?"),
            "{shortcuts:?}"
        );
        assert!(!html.contains("token"), "el HTML no lleva token");
    }

    #[test]
    fn shortcuts_are_one_declared_table() {
        assert_eq!(SHORTCUTS.len(), 11);
        let keys: Vec<&str> = SHORTCUTS.iter().map(|row| row.key).collect();
        let expected = ["1", "2", "3", "4", "5", "c", "x", "b", "r", "?", "/"];
        assert_eq!(keys, expected);
        for row in SHORTCUTS {
            assert!(ACTIONS.contains(&row.action), "{row:?}");
            assert!(!row.label.trim().is_empty(), "{row:?}");
            assert!(row.label.chars().count() <= 40, "{row:?}");
        }
        // No action is reachable from two keys.
        let mut actions: Vec<&str> = SHORTCUTS.iter().map(|row| row.action).collect();
        actions.sort_unstable();
        let unique = actions.len();
        actions.dedup();
        assert_eq!(actions.len(), unique);
    }

    #[test]
    fn shortcuts_are_exact_and_leave_the_tui_ones_free() {
        assert!(SHORTCUTS.iter().any(|row| row.key == "?"));
        assert!(SHORTCUTS.iter().any(|row| row.key == "r"));
        assert!(
            !SHORTCUTS.iter().any(|row| row.key == "R"),
            "R es de la TUI"
        );
        assert!(
            !SHORTCUTS.iter().any(|row| row.key == "n"),
            "n es de la TUI"
        );
        assert!(!SHORTCUTS.iter().any(|row| row.label.contains("Prefijo")));
    }
}

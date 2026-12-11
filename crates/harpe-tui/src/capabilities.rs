//! Per-panel capability report: what the attached agent declares, what the
//! runtime reports and what still needs a manual path. Pure except for reading
//! the modes carried by the attached pane; it never writes or launches.

use std::path::Path;

use harpe_emulator::Modes;
use harpe_server::session::SessionInfo;

use crate::diff_overlay::fit_diff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Runtime,
    Verified,
    Unverified,
    Manual,
    Command,
    Detector,
    Mux,
}

impl Source {
    pub fn text(self) -> &'static str {
        match self {
            Source::Runtime => "runtime",
            Source::Verified => "verificado",
            Source::Unverified => "sin verificar",
            Source::Manual => "manual",
            Source::Command => "comando",
            Source::Detector => "detector",
            Source::Mux => "mux",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub capability: String,
    pub value: String,
    pub source: Source,
}

/// First known agent basename in the command. Wrappers, flags and paths are
/// skipped; an option value such as `sonnet` never wins.
pub fn detect_agent(command: &[String]) -> Option<String> {
    const KNOWN: [&str; 3] = ["opencode", "claude", "codex"];
    for argument in command {
        for word in argument.split_whitespace() {
            let word = word.trim_matches(|ch| ch == '"' || ch == '\'');
            if word.is_empty() || word.starts_with('-') {
                continue;
            }
            let basename = word.rsplit(['/', '\\']).next().unwrap_or(word);
            let stem = basename
                .rsplit_once('.')
                .map(|(stem, _)| stem)
                .unwrap_or(basename);
            let candidate = stem.to_ascii_lowercase();
            if KNOWN.contains(&candidate.as_str()) {
                return Some(candidate);
            }
        }
    }
    None
}

fn agent_row(agent: Option<&str>) -> Row {
    Row {
        capability: "agente".to_owned(),
        value: agent.unwrap_or("?").to_owned(),
        source: Source::Detector,
    }
}

fn yes_no(value: Option<bool>) -> String {
    match value {
        Some(true) => "sí".to_owned(),
        Some(false) => "no".to_owned(),
        None => "?".to_owned(),
    }
}

fn runtime_rows(modes: Option<&Modes>) -> Vec<Row> {
    let row = |capability: &str, value: bool| Row {
        capability: capability.to_owned(),
        value: yes_no(modes.map(|_| value)),
        source: Source::Runtime,
    };
    let mouse = modes.map(|modes| modes.mouse());
    let mouse_value = match mouse {
        Some(true) => "sí".to_owned(),
        Some(false) => "no".to_owned(),
        None => "?".to_owned(),
    };
    vec![
        row("pegado", modes.is_some_and(|modes| modes.bracketed_paste)),
        Row {
            capability: "mouse".to_owned(),
            value: mouse_value,
            source: Source::Runtime,
        },
        row("foco", modes.is_some_and(|modes| modes.focus)),
        row(
            "pantalla alterna",
            modes.is_some_and(|modes| modes.alt_screen),
        ),
        row(
            "cursor de aplicación",
            modes.is_some_and(|modes| modes.app_cursor),
        ),
    ]
}

fn static_rows(agent: Option<&str>) -> Vec<Row> {
    let (instructions, instructions_source) = match agent {
        Some(agent) => match harpe_instructions::resolve_target(agent, None) {
            Ok(path) => (path.display().to_string(), Source::Verified),
            Err(_) => ("manual".to_owned(), Source::Manual),
        },
        None => ("?".to_owned(), Source::Manual),
    };
    let (skills, skills_source) = match agent {
        Some(agent) => match harpe_skills::resolve_root(agent, None) {
            Ok(path) => (path.display().to_string(), Source::Verified),
            Err(_) => ("manual".to_owned(), Source::Manual),
        },
        None => ("?".to_owned(), Source::Manual),
    };
    let opencode = agent == Some("opencode");
    let (prompt, prompt_source) = if opencode {
        ("--prompt".to_owned(), Source::Verified)
    } else if agent.is_some() {
        ("placeholder".to_owned(), Source::Unverified)
    } else {
        ("?".to_owned(), Source::Unverified)
    };
    vec![
        Row {
            capability: "instrucciones".to_owned(),
            value: instructions,
            source: instructions_source,
        },
        Row {
            capability: "skills".to_owned(),
            value: skills,
            source: skills_source,
        },
        Row {
            capability: "prompt inicial".to_owned(),
            value: prompt,
            source: prompt_source,
        },
    ]
}

/// Capabilities that only need the detected agent and, when attached, the
/// terminal modes. Rows are never empty; unknown agents never get `verificado`.
pub fn profile(agent: Option<&str>, modes: Option<&Modes>) -> Vec<Row> {
    let mut rows = vec![agent_row(agent)];
    rows.extend(runtime_rows(modes));
    rows.extend(static_rows(agent));
    rows
}

/// Declaration note for `K`, drawn under the header instead of the capability
/// table. The model is shortened before the class and `declarado`; the endpoint
/// is shortened last. At 60/62 cells the class and the status stay visible.
pub fn declaration_lines(status: &crate::providers::Status, width: usize) -> Vec<String> {
    use crate::providers::{kind_label, Status};

    let clip = |text: &str, room: usize| -> String {
        if room == 0 {
            return String::new();
        }
        let mut clipped: String = text.chars().take(room).collect();
        if text.chars().count() > room {
            clipped.pop();
            clipped.push('…');
        }
        clipped
    };
    match status {
        Status::Undeclared => vec!["proveedor: sin declarar".to_owned()],
        Status::Invalid { reason } => {
            let prefix = "proveedor inválido: ";
            let room = width.saturating_sub(prefix.chars().count());
            vec![format!("{prefix}{}", clip(reason, room))]
        }
        Status::Declared { declaration, class } => {
            let kind = kind_label(&declaration.kind);
            let prefix = format!("proveedor: {kind}/");
            let suffix = format!(" · {} · declarado", class.label());
            let room = width.saturating_sub(prefix.chars().count() + suffix.chars().count());
            let mut lines = vec![format!(
                "{prefix}{}{suffix}",
                clip(&declaration.model, room)
            )];
            if let Some(endpoint) = &declaration.endpoint {
                let note = if endpoint.contains("://") {
                    endpoint.clone()
                } else {
                    format!("{endpoint} (sin scheme)")
                };
                let prefix = "endpoint: ";
                let room = width.saturating_sub(prefix.chars().count());
                lines.push(format!("{prefix}{}", clip(&note, room)));
            }
            lines
        }
    }
}

/// `estado`, `permisos`, delegation and token, in the same order as the panel
/// header wants them.
fn session_rows(info: &SessionInfo, has_token: bool) -> Vec<Row> {
    let worktree = if info.delegated {
        info.worktree
            .as_deref()
            .map(worktree_name)
            .unwrap_or_else(|| "sin worktree".to_owned())
    } else {
        "—".to_owned()
    };
    let token = if info.delegated {
        if has_token {
            "presente".to_owned()
        } else {
            "ausente".to_owned()
        }
    } else {
        "no aplica".to_owned()
    };
    vec![
        Row {
            capability: "estado".to_owned(),
            value: info.state.clone(),
            source: Source::Runtime,
        },
        Row {
            capability: "permisos".to_owned(),
            value: yes_no(Some(info.state == "WaitingPermission")),
            source: Source::Runtime,
        },
        Row {
            capability: "bloqueo".to_owned(),
            value: yes_no(Some(info.state == "Blocked")),
            source: Source::Runtime,
        },
        Row {
            capability: "delegado".to_owned(),
            value: yes_no(Some(info.delegated)),
            source: Source::Mux,
        },
        Row {
            capability: "worktree".to_owned(),
            value: worktree,
            source: Source::Mux,
        },
        Row {
            capability: "token".to_owned(),
            value: token,
            source: Source::Mux,
        },
    ]
}

/// Full overlay body in display order: agent, state, runtime, static
/// conventions, permissions and delegation. A missing or dead session is
/// `sin panel` instead of a partial report.
pub fn rows(
    info: Option<&SessionInfo>,
    agent: Option<&str>,
    modes: Option<&Modes>,
    has_token: bool,
) -> Result<Vec<Row>, &'static str> {
    let info = info.ok_or("sin panel")?;
    if !info.alive {
        return Err("sin panel");
    }
    let session = session_rows(info, has_token);
    let mut rows = vec![agent_row(agent)];
    rows.push(session[0].clone());
    rows.extend(runtime_rows(modes));
    rows.extend(static_rows(agent));
    rows.extend(session.into_iter().skip(1));
    Ok(rows)
}

pub fn header(info: &SessionInfo) -> String {
    let worktree = if info.delegated {
        info.worktree
            .as_deref()
            .map(worktree_name)
            .unwrap_or_else(|| "sin worktree".to_owned())
    } else {
        "—".to_owned()
    };
    format!(
        "estado: {} · delegado: {} · worktree: {worktree}",
        info.state,
        yes_no(Some(info.delegated))
    )
}

fn worktree_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("worktree")
        .to_owned()
}

/// Lines ready for the 64-column overlay: header, then aligned
/// `capacidad · valor · fuente` rows clipped with `…`.
pub fn render(header: &str, rows: &[Row], width: u16) -> Vec<String> {
    let capability_width = rows
        .iter()
        .map(|row| row.capability.chars().count())
        .max()
        .unwrap_or(0)
        .max(1);
    let mut lines = vec![fit_diff(header, width)];
    for row in rows {
        let text = format!(
            "{:<capability_width$} · {} · {}",
            row.capability,
            row.value,
            row.source.text()
        );
        lines.push(fit_diff(&text, width));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modes() -> Modes {
        Modes {
            app_cursor: true,
            bracketed_paste: true,
            focus: true,
            alt_screen: true,
            mouse_click: true,
            mouse_drag: false,
            mouse_motion: true,
            sgr_mouse: true,
        }
    }

    fn value(rows: &[Row], capability: &str) -> String {
        rows.iter()
            .find(|row| row.capability == capability)
            .map(|row| row.value.clone())
            .unwrap_or_default()
    }

    fn source(rows: &[Row], capability: &str) -> Source {
        rows.iter()
            .find(|row| row.capability == capability)
            .map(|row| row.source)
            .unwrap_or(Source::Manual)
    }

    #[test]
    fn opencode_verifies_instructions_skills_and_prompt() {
        let rows = profile(Some("opencode"), None);
        assert_eq!(source(&rows, "instrucciones"), Source::Verified);
        assert_eq!(value(&rows, "instrucciones"), "AGENTS.md");
        assert_eq!(source(&rows, "skills"), Source::Verified);
        assert_eq!(value(&rows, "skills"), ".opencode/skills");
        assert_eq!(source(&rows, "prompt inicial"), Source::Verified);
        assert_eq!(value(&rows, "prompt inicial"), "--prompt");
    }

    #[test]
    fn claude_and_codex_are_manual_and_never_name_agents_md() {
        for agent in ["claude", "codex"] {
            let rows = profile(Some(agent), None);
            assert_eq!(value(&rows, "instrucciones"), "manual");
            assert_eq!(source(&rows, "instrucciones"), Source::Manual);
            assert_eq!(value(&rows, "skills"), "manual");
            assert_eq!(source(&rows, "prompt inicial"), Source::Unverified);
            assert!(rows
                .iter()
                .all(|row| row.value != "AGENTS.md" && row.source != Source::Verified));
        }
    }

    #[test]
    fn an_unknown_agent_is_unknown_and_manual() {
        let rows = profile(None, None);
        assert_eq!(value(&rows, "agente"), "?");
        assert_eq!(value(&rows, "instrucciones"), "?");
        assert_eq!(source(&rows, "instrucciones"), Source::Manual);
        assert_eq!(source(&rows, "prompt inicial"), Source::Unverified);
    }

    #[test]
    fn no_modes_is_unknown_and_mouse_aggregates() {
        let rows = profile(Some("opencode"), None);
        for capability in [
            "pegado",
            "mouse",
            "foco",
            "pantalla alterna",
            "cursor de aplicación",
        ] {
            assert_eq!(value(&rows, capability), "?", "{capability}");
        }
        let rows = profile(Some("opencode"), Some(&modes()));
        assert_eq!(value(&rows, "pegado"), "sí");
        assert_eq!(value(&rows, "mouse"), "sí");
        assert_eq!(value(&rows, "foco"), "sí");
        assert_eq!(value(&rows, "pantalla alterna"), "sí");
        assert_eq!(value(&rows, "cursor de aplicación"), "sí");
    }

    #[test]
    fn detect_agent_skips_wrappers_flags_paths_and_option_values() {
        let command = |parts: &[&str]| {
            parts
                .iter()
                .map(|part| (*part).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            detect_agent(&command(&["cmd", "/c", "opencode"])),
            Some("opencode".to_owned())
        );
        assert_eq!(
            detect_agent(&command(&["npx", "opencode"])),
            Some("opencode".to_owned())
        );
        assert_eq!(
            detect_agent(&command(&["bash", "-lc", "claude"])),
            Some("claude".to_owned())
        );
        assert_eq!(
            detect_agent(&command(&["opencode", "--model", "sonnet"])),
            Some("opencode".to_owned())
        );
        assert_eq!(
            detect_agent(&command(&["C:\\bin\\opencode.exe"])),
            Some("opencode".to_owned())
        );
        assert_eq!(detect_agent(&command(&["cmd.exe", "/k"])), None);
        assert_eq!(detect_agent(&[]), None);
    }

    #[test]
    fn declaration_lines_fit_both_widths() {
        use crate::providers::{Class, Declaration, Status};

        let declared = Status::Declared {
            declaration: Declaration {
                kind: "ollama".to_owned(),
                model: "qwen2.5-coder".to_owned(),
                endpoint: Some("127.0.0.1:11434".to_owned()),
            },
            class: Class::Loopback,
        };
        let lines = declaration_lines(&declared, 62);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("loopback"), "{}", lines[0]);
        assert!(lines[0].ends_with("declarado"), "{}", lines[0]);
        assert!(lines[1].starts_with("endpoint: "), "{}", lines[1]);
        assert!(lines[1].contains("(sin scheme)"), "{}", lines[1]);
        for line in &lines {
            assert!(line.chars().count() <= 62, "{line}");
        }

        let narrow = declaration_lines(&declared, 60);
        for line in &narrow {
            assert!(line.chars().count() <= 60, "{line}");
        }

        let hostname = Status::Declared {
            declaration: Declaration {
                kind: "ollama".to_owned(),
                model: "qwen".to_owned(),
                endpoint: Some("example.com:443".to_owned()),
            },
            class: Class::Hostname,
        };
        let lines = declaration_lines(&hostname, 60);
        assert!(lines[0].contains("hostname sin resolver"), "{}", lines[0]);
        assert!(lines[0].ends_with("declarado"), "{}", lines[0]);

        let lan = Status::Declared {
            declaration: Declaration {
                kind: "vllm".to_owned(),
                model: "Coder".to_owned(),
                endpoint: Some("192.168.1.5:8000".to_owned()),
            },
            class: Class::Lan,
        };
        let lines = declaration_lines(&lan, 60);
        assert!(lines[0].contains(" · lan · declarado"), "{}", lines[0]);
        assert!(lines[1].contains("192.168.1.5:8000"), "{}", lines[1]);

        let no_endpoint = Status::Declared {
            declaration: Declaration {
                kind: "ollama".to_owned(),
                model: "qwen".to_owned(),
                endpoint: None,
            },
            class: Class::NoEndpoint,
        };
        let lines = declaration_lines(&no_endpoint, 60);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("sin endpoint"), "{}", lines[0]);
        assert!(lines[0].ends_with("declarado"), "{}", lines[0]);

        let undeclared = Status::Undeclared;
        assert_eq!(
            declaration_lines(&undeclared, 60),
            vec!["proveedor: sin declarar".to_owned()]
        );

        let invalid = Status::Invalid {
            reason: "campo no permitido".to_owned(),
        };
        assert_eq!(
            declaration_lines(&invalid, 60),
            vec!["proveedor inválido: campo no permitido".to_owned()]
        );
    }

    #[test]
    fn every_profile_row_has_a_value_and_unknown_agents_are_never_verified() {
        let rows = profile(Some("desconocido"), None);
        assert!(rows
            .iter()
            .all(|row| !row.capability.is_empty() && !row.value.is_empty()));
        assert!(rows.iter().all(|row| row.source != Source::Verified));
    }
}

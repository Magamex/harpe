//! Web endpoints for `bots.json`: a read-only list and a manual start.
//!
//! Starting is the only place where the web creates a process. It needs the
//! separate `--allow-start` flag, a token and the same Origin check as config
//! writes. The bot is validated here, before the daemon sees a command; the
//! command is an argv (no shell) and the cwd is canonicalized inside the
//! project. No worktree, no delegation token, no network probe.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use harpe_server::client::{request, Client};
use harpe_server::session::SessionInfo;

use crate::bots::BotsConfig;

use super::config::project_root;
use super::{json, App};
use axum::http::StatusCode;
use axum::response::Response;

const START_DEADLINE: Duration = Duration::from_secs(5);
const DETAIL_CHARS: usize = 120;
const COLS: u16 = 120;
const ROWS: u16 = 50;

/// Public shape of one bot. The command and cwd are deliberately absent: the
/// list is display metadata, not a way to read the declaration.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct View {
    pub id: String,
    pub name: String,
    pub role: String,
    pub provider: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Listing {
    pub bots: Vec<View>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn bounded(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if flat.chars().count() <= DETAIL_CHARS {
        return flat;
    }
    let mut short: String = flat.chars().take(DETAIL_CHARS - 1).collect();
    short.push('…');
    short
}

fn failure(status: StatusCode, error: &str, detail: Option<String>) -> Response {
    let mut body = serde_json::json!({ "error": error });
    if let Some(detail) = detail {
        body["detail"] = serde_json::Value::String(bounded(&detail));
    }
    json(status, &body)
}

pub fn listing(dir: &Path, repo: &Path) -> Listing {
    match BotsConfig::load(dir) {
        Ok(config) => Listing {
            bots: config
                .bots
                .iter()
                .map(|bot| View {
                    id: bot.id.clone(),
                    name: bot.name.clone(),
                    role: bot.role.as_str().to_owned(),
                    provider: bot.provider.clone(),
                })
                .collect(),
            error: config.first_error(dir, repo).map(|reason| bounded(&reason)),
        },
        Err(error) => Listing {
            bots: Vec::new(),
            error: Some(bounded(&error)),
        },
    }
}

/// `POST /api/bots/<id>/start`: create a real session, once, by hand.
pub(crate) async fn start(app: &App, id: &str) -> Response {
    if !app.allow_start {
        return failure(
            StatusCode::FORBIDDEN,
            "start disabled",
            Some("reiniciá con --allow-start".to_owned()),
        );
    }
    let config = match BotsConfig::load(&app.dir) {
        Ok(config) => config,
        Err(error) => {
            return failure(StatusCode::CONFLICT, "bots", Some(bounded(&error)));
        }
    };
    let Some(bot) = config.find(id) else {
        return failure(StatusCode::NOT_FOUND, "not found", None);
    };
    let repo = project_root(&app.dir);
    if let Some(reason) = config.context_error(&app.dir, &repo, bot) {
        return failure(
            StatusCode::BAD_REQUEST,
            "bot",
            Some(format!("{id}: {reason}")),
        );
    }
    let cwd = match config.cwd_for(bot, &repo) {
        Ok(cwd) => cwd,
        Err(reason) => {
            return failure(
                StatusCode::BAD_REQUEST,
                "bot",
                Some(format!("{id}: {reason}")),
            );
        }
    };
    let mut command = match bot.argv() {
        Ok(command) => command,
        Err(reason) => {
            return failure(
                StatusCode::BAD_REQUEST,
                "bot",
                Some(format!("{id}: {reason}")),
            );
        }
    };
    if bot.memory {
        // The project store lives beside the config (`<dir>/memory`), where
        // `harpe memory` writes by default. The same 10/4000 budget the CLI
        // uses; an unreadable store leaves the command unchanged.
        let memory_dir = app.dir.join("memory");
        command = match crate::memory::with_memory(command, Some(&memory_dir), 10, 4_000) {
            Ok(command) => command,
            Err(_) => {
                return failure(
                    StatusCode::BAD_REQUEST,
                    "memory",
                    Some("no se pudo inyectar la memoria".to_owned()),
                );
            }
        };
    }
    let params = serde_json::json!({
        "command": command,
        "cols": COLS,
        "rows": ROWS,
        "cwd": cwd.to_string_lossy(),
    });
    let attempt = async {
        let mut client = Client::open_retry(&app.pipe, 3).await?;
        let response = client.request(request("session.create", params)).await?;
        let info: SessionInfo = serde_json::from_value(response)?;
        anyhow::Ok(info.id)
    };
    match tokio::time::timeout(START_DEADLINE, attempt).await {
        Ok(Ok(session)) => json(StatusCode::OK, &serde_json::json!({ "id": session })),
        Ok(Err(error)) => failure(
            StatusCode::CONFLICT,
            "daemon",
            Some(format!("{error:#}").replace(&app.pipe, "daemon")),
        ),
        Err(_) => failure(
            StatusCode::CONFLICT,
            "daemon",
            Some("el daemon no respondió".to_owned()),
        ),
    }
}

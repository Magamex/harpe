//! Local web shell: dashboard, diff/routing and an optional PTY terminal.
//!
//! Bind is fixed to loopback, every route needs the per-run token and all
//! assets are embedded. The dashboard never writes; `/terminal` writes to the
//! PTY only with `--allow-input`, and only resizes it with `--allow-resize`.

pub mod bots;
pub mod browser;
pub mod config;
pub mod diff;
pub mod git;
pub mod github;
pub mod home;
pub mod patch;
pub mod projects;
pub mod receipts;
pub mod review;
pub mod routing;
pub mod search;
pub mod state;
pub mod tasks;
pub mod terminal;
pub mod vendor;
pub mod workspace;
pub mod ws;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::mux_last;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use harpe_client::protocol::PROTOCOL;
use harpe_server::client::{request, Client};
use harpe_server::session::SessionInfo;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::providers_detect;

pub use state::State as WebState;

/// Options of `harpe serve`.
pub struct ServeOptions {
    pub pipe: String,
    pub dir: PathBuf,
    pub port: u16,
    pub token: Option<String>,
    pub open: bool,
    pub allow_input: bool,
    pub allow_resize: bool,
    pub allow_write: bool,
    pub allow_start: bool,
    pub allow_github: bool,
    pub panel_tokens: Vec<String>,
    pub projects: Vec<PathBuf>,
}

pub const SCHEMA: &str = "harpe-web/v1";
pub const HEALTH_VERSION: &str = env!("CARGO_PKG_VERSION");
const COOKIE: &str = "harpe_session";
const CSP: &str = "default-src 'self'; style-src 'self'; script-src 'self'; \
img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'";
/// Only the `/workspace` HTML needs inline style attributes: the layer geometry
/// is written by CSSOM in some engines and would otherwise be blocked. Scripts
/// stay `'self'`; every other route keeps the strict policy.
const CSP_WORKSPACE: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; \
script-src 'self'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; \
form-action 'none'";
const INDEX: &str = include_str!("assets/index.html");
const CSS: &str = include_str!("assets/app.css");
const JS: &str = include_str!("assets/app.js");

pub(crate) struct App {
    pub(crate) token: String,
    pub(crate) dir: PathBuf,
    pub(crate) pipe: String,
    pub(crate) port: u16,
    pub(crate) allow_input: bool,
    pub(crate) allow_resize: bool,
    pub(crate) allow_write: bool,
    pub(crate) allow_start: bool,
    pub(crate) allow_github: bool,
    pub(crate) panel_tokens: Vec<(String, String)>,
    pub(crate) ws: Mutex<ws::WsCounters>,
    pub(crate) caches: Mutex<crate::serve::state::Caches>,
    pub(crate) detect: Arc<DetectCache>,
    pub(crate) projects: Vec<projects::Project>,
    /// `session id -> project id` for what this run created from the page. The
    /// daemon does not publish a human session's cwd, so this is the only
    /// attribution for them; it dies with the process.
    pub(crate) created: Mutex<HashMap<String, String>>,
    /// Git state has its own cache and lock: a slow `/api/git` must not block
    /// the `/api/state` poll.
    pub(crate) git: Mutex<git::Cache>,
    /// The full patch has its own cache and lock: /api/diff costs ~110-250 ms
    /// and must never block the /api/state poll.
    pub(crate) patches: Mutex<patch::Cache>,
    /// Receipts have their own cache and lock too: a slow listing must not
    /// block the /api/state poll.
    pub(crate) receipts: Mutex<receipts::Cache>,
    /// Search has its own cache and lock too: a monorepo walk must not block
    /// the poll or the viewer.
    pub(crate) search: Mutex<search::Cache>,
    /// GitHub has its own cache and lock: one gh run must never block the
    /// poll, and its 60 s answer is reused across tabs.
    pub(crate) github: Mutex<github::Cache>,
    /// The on-demand PR detail: its own 30 s cache, apart from the batch.
    pub(crate) github_pull: Mutex<github::PullCache>,
    /// The on-demand issue detail: its own cache and mutex, apart from the pull's.
    pub(crate) github_issue: Mutex<github::IssueCache>,
    pub(crate) warnings: Vec<String>,
}

/// How long a detection result is served before probing again.
const DETECT_TTL: Duration = Duration::from_secs(30);

/// Read-only loopback detection cache for `/api/providers/detect`. The probe
/// takes up to ~1 s per endpoint, so the result is kept for `DETECT_TTL` and
/// the HTTP poll does not open sockets.
pub(crate) struct DetectCache {
    entry: tokio::sync::Mutex<Option<(Instant, providers_detect::Report)>>,
}

impl DetectCache {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            entry: tokio::sync::Mutex::new(None),
        })
    }

    async fn get(&self) -> Option<providers_detect::Report> {
        let guard = self.entry.lock().await;
        guard
            .as_ref()
            .and_then(|(at, report)| (at.elapsed() < DETECT_TTL).then(|| report.clone()))
    }

    async fn store(&self, report: &providers_detect::Report) {
        *self.entry.lock().await = Some((Instant::now(), report.clone()));
    }
}

/// Constant-time byte comparison used for every token check.
pub fn token_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right) {
        diff |= a ^ b;
    }
    diff == 0
}

fn header_text(headers: &HeaderMap, name: header::HeaderName) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

/// `Authorization: Bearer <token>`, exactly one space after the scheme.
pub fn bearer(headers: &HeaderMap) -> Option<String> {
    let value = header_text(headers, header::AUTHORIZATION)?;
    let rest = value.strip_prefix("Bearer ")?;
    (!rest.is_empty()).then(|| rest.to_owned())
}

/// The session cookie value, if present.
pub fn cookie(headers: &HeaderMap) -> Option<String> {
    for cookie in headers.get_all(header::COOKIE).iter() {
        let Ok(text) = cookie.to_str() else { continue };
        for pair in text.split(';') {
            let pair = pair.trim();
            if let Some(value) = pair.strip_prefix(&format!("{COOKIE}=")) {
                if !value.is_empty() {
                    return Some(value.to_owned());
                }
            }
        }
    }
    None
}

/// `?t=<token>` from a raw query string.
pub fn query_token(raw: &str) -> Option<String> {
    for pair in raw.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if key == "t" && !value.is_empty() {
            return Some(value.to_owned());
        }
    }
    None
}

/// An `Origin` header is accepted only for the loopback host/port we bound.
/// `localhost` may resolve to `::1`; the listener is on 127.0.0.1, so browsers
/// normally fall back to IPv4, but the origin string is still legitimate.
pub fn origin_allowed(origin: Option<&str>, port: u16) -> bool {
    match origin {
        None => true,
        Some(origin) => {
            origin == format!("http://127.0.0.1:{port}")
                || origin == format!("http://localhost:{port}")
        }
    }
}

fn json(status: StatusCode, value: &impl Serialize) -> Response {
    let body = serde_json::to_string(value).unwrap_or_else(|_| "{\"error\":\"json\"}".to_owned());
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    (status, headers, body).into_response()
}

fn error(status: StatusCode, code: &str) -> Response {
    let mut response = json(status, &serde_json::json!({ "error": code }));
    if status == StatusCode::UNAUTHORIZED {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    }
    response
}

fn security(response: &mut Response, path: &str) {
    let headers = response.headers_mut();
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(if path == "/workspace" {
            CSP_WORKSPACE
        } else {
            CSP
        }),
    );
    if path.starts_with("/api/") {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
}

fn redirect_with_cookie(token: &str, location: &str) -> Response {
    let mut response = (StatusCode::FOUND, "").into_response();
    if let Ok(value) = HeaderValue::from_str(location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    if let Ok(cookie) = HeaderValue::from_str(&format!(
        "{COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/"
    )) {
        response.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    response
}

async fn guard(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    // The WS authenticates during the upgrade (`?token=` without Origin); the
    // generic guard must not turn that into a 401 first.
    if path == "/ws/terminal" {
        return next.run(request).await;
    }
    let method = request.method().clone();
    let is_config_put = method == Method::PUT && path.starts_with("/api/config/");
    let is_config_validate =
        method == Method::POST && path.starts_with("/api/config/") && path.ends_with("/validate");
    let is_session_post = method == Method::POST
        && (path == "/api/sessions"
            || (path.starts_with("/api/sessions/") && path.ends_with("/close")));
    let is_bot_start =
        method == Method::POST && path.starts_with("/api/bots/") && path.ends_with("/start");
    let is_review_write =
        method == Method::POST && (path == "/api/review/ack" || path == "/api/review/freeze");
    if method == Method::PUT || method == Method::POST {
        if !is_config_put
            && !is_bot_start
            && !is_config_validate
            && !is_session_post
            && !is_review_write
        {
            let mut response = error(StatusCode::METHOD_NOT_ALLOWED, "method");
            security(&mut response, &path);
            return response;
        }
        let origin = header_text(request.headers(), header::ORIGIN);
        if origin.is_none() || !origin_allowed(origin.as_deref(), app.port) {
            let mut response = error(StatusCode::FORBIDDEN, "origin");
            security(&mut response, &path);
            return response;
        }
        let provided = bearer(request.headers()).or_else(|| cookie(request.headers()));
        let allowed = provided
            .as_deref()
            .is_some_and(|token| token_eq(token.as_bytes(), app.token.as_bytes()));
        if !allowed {
            let mut response = error(StatusCode::UNAUTHORIZED, "token");
            security(&mut response, &path);
            return response;
        }
        let mut response = next.run(request).await;
        security(&mut response, &path);
        return response;
    }
    if !matches!(method, Method::GET | Method::HEAD) {
        let mut response = error(StatusCode::METHOD_NOT_ALLOWED, "method");
        security(&mut response, &path);
        return response;
    }
    if !origin_allowed(
        header_text(request.headers(), header::ORIGIN).as_deref(),
        app.port,
    ) {
        let mut response = error(StatusCode::FORBIDDEN, "origin");
        security(&mut response, &path);
        return response;
    }
    let query = request.uri().query().unwrap_or("").to_owned();
    // `/` and `/home` accept `?t=`; both set the cookie and come back without
    // the token in the URL.
    let from_query = matches!(path.as_str(), "/" | "/home")
        .then(|| query_token(&query))
        .flatten();
    let cookie_token = cookie(request.headers());
    let header_token = bearer(request.headers());
    // A fresh `?t=` always wins: a cookie from an earlier run is scoped by
    // host, not by port, and must not lock the user out after a restart.
    if from_query
        .as_deref()
        .is_some_and(|token| token_eq(token.as_bytes(), app.token.as_bytes()))
    {
        // `/` comes back without the token; `/home` keeps a safe `session`
        // (ids are `[A-Za-z0-9_-]`) and drops every other parameter, `t`
        // included.
        let target = if path == "/home" {
            let mut target = String::from("/home");
            if let Some(session) = query_value(&query, "session") {
                if safe_session_id(&session) {
                    target.push_str("?session=");
                    target.push_str(&session);
                }
            }
            target
        } else {
            "/".to_owned()
        };
        let mut response = redirect_with_cookie(&app.token, &target);
        security(&mut response, &path);
        return response;
    }
    let provided = header_token.or(cookie_token).or(from_query);
    let allowed = provided
        .as_deref()
        .is_some_and(|token| token_eq(token.as_bytes(), app.token.as_bytes()));
    if !allowed {
        let mut response = error(StatusCode::UNAUTHORIZED, "token");
        security(&mut response, &path);
        return response;
    }
    let mut response = next.run(request).await;
    security(&mut response, &path);
    response
}

async fn index() -> Response {
    let mut response = (StatusCode::OK, INDEX).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response
}

async fn css() -> Response {
    let mut response = (StatusCode::OK, CSS).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/css; charset=utf-8"),
    );
    response
}

async fn js() -> Response {
    let mut response = (StatusCode::OK, JS).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/javascript; charset=utf-8"),
    );
    response
}

async fn favicon() -> StatusCode {
    StatusCode::NO_CONTENT
}

async fn health() -> Response {
    json(
        StatusCode::OK,
        &serde_json::json!({
            "ok": true,
            "version": HEALTH_VERSION,
            "protocol": PROTOCOL
        }),
    )
}

async fn fetch_sessions(pipe: &str) -> (Vec<SessionInfo>, Option<String>) {
    let attempt = async {
        let mut client = Client::open_retry(pipe, 3).await?;
        let response = client
            .request(request("session.list", serde_json::json!({})))
            .await?;
        let sessions: Vec<SessionInfo> = serde_json::from_value(response)?;
        anyhow::Ok(sessions)
    };
    match tokio::time::timeout(Duration::from_secs(3), attempt).await {
        Ok(Ok(sessions)) => (sessions, None),
        Ok(Err(error)) => (
            Vec::new(),
            Some(format!("{error:#}").replace(pipe, "daemon")),
        ),
        Err(_) => (
            Vec::new(),
            Some("el daemon no respondió a tiempo".to_owned()),
        ),
    }
}

/// `GET /api/git`: branch and change count per project, read-only. It has its
/// own cache and mutex: a slow repository must not block `/api/state`.
async fn api_git(State(app): State<Arc<App>>) -> Response {
    let now = Instant::now();
    let mut cache = app
        .git
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let report = git::report(&app.projects, &mut cache, now);
    json(StatusCode::OK, &report)
}

/// `GET /api/diff?session=<id>`: the session's uncommitted change, trimmed and
/// cached for 5 s. Read-only and under its own lock: a slow repository must not
/// block `/api/state`. The request carries an id, never a path.
async fn api_diff(State(app): State<Arc<App>>, request: Request) -> Response {
    let query = request.uri().query().unwrap_or("");
    let session = query_value(query, "session").unwrap_or_default();
    if session.is_empty() {
        return error(StatusCode::BAD_REQUEST, "falta session");
    }
    let (sessions, _) = fetch_sessions(&app.pipe).await;
    let Some(info) = sessions.iter().find(|info| info.id == session) else {
        return error(StatusCode::NOT_FOUND, "sesión desconocida");
    };
    let created = app
        .created
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let attribution = state::Attribution::new(created, &app.projects);
    let project = attribution.project_for(info);
    let at = patch::now_secs();
    let report = match patch::directory(info, &attribution) {
        None => patch::Report::unavailable(&session, project, patch::SIN_DIRECTORIO, at),
        Some(dir) => {
            let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
            let mut cache = app
                .patches
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let built = cache.current(&dir, Instant::now());
            patch::Report::from_patch(&session, project, &built, at)
        }
    };
    json(StatusCode::OK, &report)
}

/// `GET /api/receipts`: the project's latest check receipts, on demand. The
/// listing scans at most 200 files by the date in their name and is cached for
/// 5 s; it adds nothing to the `/api/state` poll.
async fn api_receipts(State(app): State<Arc<App>>) -> Response {
    let mut cache = app
        .receipts
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let list = cache.current(&app.dir, Instant::now(), receipts::now_wall());
    json(StatusCode::OK, &list)
}

/// `GET /api/receipts/<id>`: one receipt with its checks, bounded. A bad or
/// missing id is 404; the id is validated before touching the disk.
async fn api_receipt(
    State(app): State<Arc<App>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    match receipts::detail(&app.dir, &id) {
        Ok(detail) => json(StatusCode::OK, &detail),
        Err(missing) => json(
            StatusCode::NOT_FOUND,
            &serde_json::json!({ "error": missing.0 }),
        ),
    }
}

/// `GET /api/search?project=<id>&q=<texto>`: name and content search over the
/// files of the project, read-only and on demand. The client sends an id and a
/// query, never a path; the walk runs on the blocking pool with its own lock.
async fn api_search(State(app): State<Arc<App>>, request: Request) -> Response {
    let query = request.uri().query().unwrap_or("");
    let project_id = query_value(query, "project").unwrap_or_default();
    // Trim first: the validator, the cache and the answer all use this value,
    // so `"  "` or `" a "` cannot slip through with a shorter needle.
    let q = query_value(query, "q").unwrap_or_default();
    let q = q.trim().to_owned();
    if project_id.is_empty() {
        return error(StatusCode::BAD_REQUEST, "falta project");
    }
    if let Some(reason) = search::invalid_query(&q) {
        return error(StatusCode::BAD_REQUEST, reason);
    }
    let Some(project) = app
        .projects
        .iter()
        .find(|project| project.id == project_id)
        .cloned()
    else {
        return error(StatusCode::NOT_FOUND, "proyecto desconocido");
    };
    let started = Instant::now();
    let app = app.clone();
    let report = tokio::task::spawn_blocking(move || {
        let mut cache = app
            .search
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.current(&project, &q, started)
    })
    .await;
    match report {
        Ok(report) => json(StatusCode::OK, &report),
        Err(failure) => error(StatusCode::INTERNAL_SERVER_ERROR, &failure.to_string()),
    }
}

/// Whether a saved cwd can be reopened here: it must exist and sit inside a
/// project this run declared with `--project`/`--dir`. Returns the canonical
/// directory that was validated, so the session is created there and not in
/// whatever a relative path happens to mean for the daemon. A project known
/// only through a delegated session is not a creation target.
fn reopen_ready(
    session: &mux_last::LastSession,
    projects: &[projects::Project],
) -> Result<std::path::PathBuf, String> {
    let cwd = std::fs::canonicalize(&session.cwd).map_err(|_| "cwd no existe".to_owned())?;
    if !cwd.is_dir() {
        return Err("cwd no existe".to_owned());
    }
    let inside = projects.iter().any(|project| {
        let creable = project
            .sources
            .iter()
            .any(|source| source == "project" || source == "dir");
        creable
            && std::fs::canonicalize(&project.root)
                .map(|root| cwd.starts_with(root))
                .unwrap_or(false)
    });
    if inside {
        // A verbatim `\\?\` path is refused by cmd.exe as a working directory:
        // hand the daemon the normal form of the directory just validated.
        Ok(projects::share_path(cwd))
    } else {
        Err("cwd fuera de un proyecto".to_owned())
    }
}

/// `GET /api/reopen`: the sessions saved in the mux sidecar. A missing or
/// broken sidecar is an empty list, never an error.
async fn api_reopen(State(app): State<Arc<App>>) -> Response {
    let entries: Vec<serde_json::Value> = mux_last::load(&app.dir)
        .into_iter()
        .map(|session| {
            let ready = reopen_ready(&session, &app.projects);
            serde_json::json!({
                "id": session.id,
                "title": session.title,
                "cwd": session.cwd,
                "command": session.command,
                "saved_at": session.saved_at,
                "reopenable": ready.is_ok(),
                "reason": ready.err(),
            })
        })
        .collect();
    json(StatusCode::OK, &serde_json::json!({ "entries": entries }))
}

/// `GET /api/github`: the open pull request and its checks, one batched call
/// for up to eight projects. Gated by `--allow-github`; always 200, with the
/// gate and every failure travelling in the JSON.
async fn api_github(State(app): State<Arc<App>>, request: Request) -> Response {
    if !app.allow_github {
        return json(StatusCode::OK, &github::empty(true));
    }
    let refresh = request
        .uri()
        .query()
        .is_some_and(|query| query_value(query, "refresh").as_deref() == Some("1"));
    let app = app.clone();
    let report = tokio::task::spawn_blocking(move || {
        let mut cache = app
            .github
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let projects = app.projects.clone();
        cache.current(refresh, Instant::now(), || {
            github::report(&projects, false, &github::remote_of, &github::run_gh)
        })
    })
    .await;
    match report {
        Ok(report) => json(StatusCode::OK, &report),
        // A panicking worker answers with an empty, non-partial report: never a
        // 500, and never a `partial` flag for a batch that didn't run.
        Err(_) => json(StatusCode::OK, &github::empty(false)),
    }
}

/// `GET /api/github/pull?project=<id>&number=<n>`: one PR detail for the modal.
/// Always 200 for the GitHub outcomes; an unknown project or an out-of-range
/// number is `error` without invoking `gh`. The gate answers `gated:true` with
/// no pull and never runs `gh` either.
async fn api_github_pull(State(app): State<Arc<App>>, request: Request) -> Response {
    let query = request.uri().query().unwrap_or("");
    let project_id = query_value(query, "project").unwrap_or_default();
    let number = query_value(query, "number").and_then(|text| text.trim().parse::<u64>().ok());
    if !app.allow_github {
        return json(
            StatusCode::OK,
            &github::pull_empty(&project_id, number.unwrap_or(0), true, "gated"),
        );
    }
    let Some(number) = number.filter(|value| (1..=1_000_000).contains(value)) else {
        return json(
            StatusCode::OK,
            &github::pull_empty(&project_id, number.unwrap_or(0), false, "error"),
        );
    };
    let Some(project) = app
        .projects
        .iter()
        .find(|project| project.id == project_id)
        .cloned()
    else {
        return json(
            StatusCode::OK,
            &github::pull_empty(&project_id, number, false, "error"),
        );
    };
    let app = app.clone();
    let project_id = project.id.clone();
    let report = tokio::task::spawn_blocking(move || {
        let mut cache = app
            .github_pull
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.current(&project.id, number, Instant::now(), || {
            github::pull_report(
                &project,
                number,
                false,
                &github::remote_of,
                &github::run_pr_view,
                &github::run_gh,
            )
        })
    })
    .await;
    match report {
        Ok(report) => json(StatusCode::OK, &report),
        // A panicking worker is one generic failure, never a 500.
        Err(_) => json(
            StatusCode::OK,
            &github::pull_empty(&project_id, number, false, "error"),
        ),
    }
}

/// `GET /api/github/issue?project=<id>&number=<n>`: one issue detail for the
/// modal, the twin of [`api_github_pull`]. Gate first, then `number`
/// (1..=1_000_000), then the project by id; invalid input is `error` with no
/// `gh` run. With a valid token every GitHub outcome is 200 with the state in
/// the JSON.
async fn api_github_issue(State(app): State<Arc<App>>, request: Request) -> Response {
    let query = request.uri().query().unwrap_or("");
    let project_id = query_value(query, "project").unwrap_or_default();
    let number = query_value(query, "number").and_then(|text| text.trim().parse::<u64>().ok());
    if !app.allow_github {
        return json(
            StatusCode::OK,
            &github::issue_empty(&project_id, number.unwrap_or(0), true, "gated"),
        );
    }
    let Some(number) = number.filter(|value| (1..=1_000_000).contains(value)) else {
        return json(
            StatusCode::OK,
            &github::issue_empty(&project_id, number.unwrap_or(0), false, "error"),
        );
    };
    let Some(project) = app
        .projects
        .iter()
        .find(|project| project.id == project_id)
        .cloned()
    else {
        return json(
            StatusCode::OK,
            &github::issue_empty(&project_id, number, false, "error"),
        );
    };
    let app = app.clone();
    let project_id = project.id.clone();
    let report = tokio::task::spawn_blocking(move || {
        let mut cache = app
            .github_issue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.current(&project.id, number, Instant::now(), || {
            github::issue_report(
                &project,
                number,
                false,
                &github::remote_of,
                &github::run_issue_view,
                &github::run_gh,
            )
        })
    })
    .await;
    match report {
        Ok(report) => json(StatusCode::OK, &report),
        // A panicking worker is one generic failure, never a 500.
        Err(_) => json(
            StatusCode::OK,
            &github::issue_empty(&project_id, number, false, "error"),
        ),
    }
}

async fn api_state(State(app): State<Arc<App>>) -> Response {
    let (sessions, error) = fetch_sessions(&app.pipe).await;
    let mut caches = app
        .caches
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let cwd = std::env::current_dir().unwrap_or_else(|_| app.dir.clone());
    let created = app
        .created
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let attribution = state::Attribution::new(created, &app.projects);
    let built = state::build_with_attribution(
        &app.dir,
        &cwd,
        &sessions,
        error,
        &attribution,
        &mut caches,
        Instant::now(),
        state::Deadline::now(),
    );
    // Additive: the four flags so a page can disable controls. The server keeps
    // being the authority; nothing else in the state changes.
    let mut value = serde_json::to_value(&built).unwrap_or_else(|_| serde_json::json!({}));
    value["capabilities"] = serde_json::to_value(home::Capabilities::new(
        app.allow_input,
        app.allow_resize,
        app.allow_start,
        app.allow_write,
    ))
    .unwrap_or_else(|_| serde_json::json!({}));
    json(StatusCode::OK, &value)
}

async fn not_found() -> Response {
    error(StatusCode::NOT_FOUND, "not found")
}

fn asset(body: String, content_type: &'static str) -> Response {
    let mut response = (StatusCode::OK, body).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

async fn terminal_page(State(app): State<Arc<App>>) -> Response {
    asset(
        terminal::page(app.allow_input, app.allow_resize),
        "text/html; charset=utf-8",
    )
}

async fn terminal_css() -> Response {
    asset(terminal::CSS.to_owned(), "text/css; charset=utf-8")
}

async fn terminal_js() -> Response {
    asset(terminal::JS.to_owned(), "text/javascript; charset=utf-8")
}

async fn terminal_core() -> Response {
    asset(workspace::CORE.to_owned(), "text/javascript; charset=utf-8")
}

async fn workspace_page(State(app): State<Arc<App>>) -> Response {
    asset(
        workspace::page(app.allow_input, app.allow_resize),
        "text/html; charset=utf-8",
    )
}

async fn workspace_css() -> Response {
    asset(workspace::CSS.to_owned(), "text/css; charset=utf-8")
}

async fn workspace_js() -> Response {
    asset(workspace::JS.to_owned(), "text/javascript; charset=utf-8")
}

/// `/home` HTML with the boot JSON. The same cookie/`?token=` scheme as `/`.
async fn home_page(State(app): State<Arc<App>>, request: Request) -> Response {
    let (sessions, _) = fetch_sessions(&app.pipe).await;
    let requested = query_value(request.uri().query().unwrap_or(""), "session");
    let caps = home::Capabilities::new(
        app.allow_input,
        app.allow_resize,
        app.allow_start,
        app.allow_write,
    );
    asset(
        home::page(caps, &sessions, requested.as_deref()),
        "text/html; charset=utf-8",
    )
}

async fn home_css() -> Response {
    asset(home::CSS.to_owned(), "text/css; charset=utf-8")
}

async fn home_js() -> Response {
    asset(home::JS.to_owned(), "text/javascript; charset=utf-8")
}

async fn home_avisos() -> Response {
    asset(home::AVISOS.to_owned(), "text/javascript; charset=utf-8")
}

async fn config_page(State(app): State<Arc<App>>) -> Response {
    asset(
        config::page(app.allow_write, app.allow_start),
        "text/html; charset=utf-8",
    )
}

async fn config_css() -> Response {
    asset(config::CSS.to_owned(), "text/css; charset=utf-8")
}

async fn config_js() -> Response {
    asset(config::JS.to_owned(), "text/javascript; charset=utf-8")
}

fn config_failure(error: config::ConfigError) -> Response {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut body = serde_json::json!({ "error": error.error });
    if let Some(detail) = error.detail {
        body["detail"] = serde_json::Value::String(detail);
    }
    json(status, &body)
}

async fn config_get(
    State(app): State<Arc<App>>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Response {
    match config::read(&app.dir, &name) {
        Ok(read) => json(StatusCode::OK, &read),
        Err(error) => config_failure(error),
    }
}

/// `POST /api/config/<name>/validate`: runs the same validator as the save,
/// read-only, and answers `{ok:true}` or `{ok:false, error}`. The message is
/// bounded and strips the value after a colon, so nothing typed is echoed.
async fn config_validate(
    axum::extract::Path(name): axum::extract::Path<String>,
    request: Request,
) -> Response {
    if config::allowed(&name).is_none() {
        return json(
            StatusCode::NOT_FOUND,
            &serde_json::json!({ "error": "archivo desconocido" }),
        );
    }
    let bytes = match axum::body::to_bytes(request.into_body(), config::MAX_BODY + 1).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return json(
                StatusCode::PAYLOAD_TOO_LARGE,
                &serde_json::json!({ "error": "body" }),
            )
        }
    };
    if bytes.len() > config::MAX_BODY {
        return json(
            StatusCode::PAYLOAD_TOO_LARGE,
            &serde_json::json!({ "error": "body", "detail": "el cuerpo supera 64 KB" }),
        );
    }
    let text = match String::from_utf8(bytes.to_vec()) {
        Ok(text) => text,
        Err(_) => {
            return json(
                StatusCode::OK,
                &serde_json::json!({ "ok": false, "error": "el cuerpo no es UTF-8" }),
            )
        }
    };
    match config::validate_text(&name, &text) {
        Ok(_) => json(StatusCode::OK, &serde_json::json!({ "ok": true })),
        Err(problem) => json(
            StatusCode::OK,
            &serde_json::json!({ "ok": false, "error": validate_message(problem) }),
        ),
    }
}

/// Short reason for the form: fixed text for JSON/secrets, and the reason part
/// of a domain message (`id inválido: x` becomes `id inválido`).
fn validate_message(problem: config::Problem) -> String {
    use config::Problem;
    let reason = match problem {
        Problem::Json(_) => "JSON inválido".to_owned(),
        Problem::Secret => "el documento contiene un secreto".to_owned(),
        Problem::Domain(message) => message
            .split(':')
            .next()
            .unwrap_or("documento inválido")
            .trim()
            .to_owned(),
    };
    if reason.chars().count() > 120 {
        let mut short: String = reason.chars().take(119).collect();
        short.push('…');
        short
    } else {
        reason
    }
}

#[derive(Deserialize)]
struct FilesQuery {
    project: String,
    #[serde(default)]
    path: String,
}

/// Minimal `application/x-www-form-urlencoded` decoder: the shell's axum build
/// has no `query` feature, and the shell only needs two short values.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' => {
                let hex = text.get(index + 1..index + 3)?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                index += 3;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn query_value(query: &str, name: &str) -> Option<String> {
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if percent_decode(key).as_deref() == Some(name) {
            return Some(percent_decode(value).unwrap_or_default());
        }
    }
    None
}

/// Session ids are `[A-Za-z0-9_-]` (UUIDs from the daemon); only a bounded,
/// plain id may travel back in the `Location` of `/home`.
fn safe_session_id(value: &str) -> bool {
    (1..=64).contains(&value.chars().count())
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

fn files_query(raw: &str) -> Result<FilesQuery, Response> {
    let query = raw.to_owned();
    let project = match query_value(&query, "project") {
        Some(project) if !project.is_empty() => project,
        _ => {
            return Err(json(
                StatusCode::BAD_REQUEST,
                &serde_json::json!({ "error": "falta project" }),
            ))
        }
    };
    Ok(FilesQuery {
        project,
        path: query_value(&query, "path").unwrap_or_default(),
    })
}

/// `GET /api/projects`: the projects of this run, plus invalid `--project`
/// paths (they never stop the server).
async fn api_projects(State(app): State<Arc<App>>) -> Response {
    json(
        StatusCode::OK,
        &serde_json::json!({ "projects": app.projects, "warnings": app.warnings }),
    )
}

fn project_of<'a>(app: &'a App, id: &str) -> Option<&'a projects::Project> {
    app.projects.iter().find(|project| project.id == id)
}

/// Maps a refused path to its status (403/404/413) with a short body.
fn project_problem(problem: projects::Problem) -> Response {
    let status = StatusCode::from_u16(problem.status).unwrap_or(StatusCode::BAD_REQUEST);
    json(
        status,
        &serde_json::json!({ "error": problem.error, "detail": problem.detail }),
    )
}

/// `GET /api/files?project=<id>&path=<rel>`: one directory, directories first.
async fn api_files(State(app): State<Arc<App>>, request: Request) -> Response {
    let query = match files_query(request.uri().query().unwrap_or("")) {
        Ok(query) => query,
        Err(response) => return response,
    };
    let Some(project) = project_of(&app, &query.project) else {
        return json(
            StatusCode::NOT_FOUND,
            &serde_json::json!({ "error": "proyecto desconocido" }),
        );
    };
    match projects::listing(project, &query.path) {
        Ok(listing) => json(StatusCode::OK, &listing),
        Err(problem) => project_problem(problem),
    }
}

/// `GET /api/file?project=<id>&path=<rel>`: read-only text or a binary notice.
async fn api_file(State(app): State<Arc<App>>, request: Request) -> Response {
    let query = match files_query(request.uri().query().unwrap_or("")) {
        Ok(query) => query,
        Err(response) => return response,
    };
    let Some(project) = project_of(&app, &query.project) else {
        return json(
            StatusCode::NOT_FOUND,
            &serde_json::json!({ "error": "proyecto desconocido" }),
        );
    };
    match projects::file(project, &query.path) {
        Ok(view) => json(StatusCode::OK, &view),
        Err(problem) => project_problem(problem),
    }
}

async fn projects_page() -> Response {
    asset(projects::PAGE.to_owned(), "text/html; charset=utf-8")
}

async fn projects_css() -> Response {
    asset(projects::CSS.to_owned(), "text/css; charset=utf-8")
}

async fn projects_js() -> Response {
    asset(projects::JS.to_owned(), "text/javascript; charset=utf-8")
}

/// Short, control-free detail for HTTP errors.
fn short_detail(reason: &str) -> String {
    let flat: String = reason
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if flat.chars().count() <= 120 {
        return flat;
    }
    let mut short: String = flat.chars().take(119).collect();
    short.push('…');
    short
}

/// `POST /api/sessions` with `{kind:"shell"}` or `{kind:"bot", id}`: the body
/// is closed and the server resolves the command. Needs `--allow-start`.
async fn api_session_create(State(app): State<Arc<App>>, http: Request) -> Response {
    if !app.allow_start {
        return json(
            StatusCode::FORBIDDEN,
            &serde_json::json!({
                "error": "start disabled",
                "detail": "reiniciá con --allow-start",
            }),
        );
    }
    let bytes = match axum::body::to_bytes(http.into_body(), config::MAX_BODY + 1).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return json(
                StatusCode::PAYLOAD_TOO_LARGE,
                &serde_json::json!({ "error": "body" }),
            )
        }
    };
    if bytes.len() > config::MAX_BODY {
        return json(
            StatusCode::PAYLOAD_TOO_LARGE,
            &serde_json::json!({ "error": "body", "detail": "el cuerpo supera 64 KB" }),
        );
    }
    let value: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) => {
            return json(
                StatusCode::BAD_REQUEST,
                &serde_json::json!({ "error": "body" }),
            )
        }
    };
    let kind = match home::SessionKind::parse(&value) {
        Ok(kind) => kind,
        Err(reason) => {
            return json(
                StatusCode::BAD_REQUEST,
                &serde_json::json!({ "error": "body", "detail": short_detail(&reason) }),
            )
        }
    };
    let repo = config::project_root(&app.dir);
    let project = kind.project().map(str::to_owned);
    let server_cwd = std::env::current_dir().unwrap_or_else(|_| repo.clone());
    // A reopened session takes its command, cwd and title from the sidecar; the
    // body only carries the entry id.
    let mut forced_title: Option<String> = None;
    let (command, cwd) = if let home::SessionKind::Reopen(entry) = &kind {
        let Some(saved) = mux_last::load(&app.dir)
            .into_iter()
            .find(|session| &session.id == entry)
        else {
            return json(
                StatusCode::NOT_FOUND,
                &serde_json::json!({ "error": "not found" }),
            );
        };
        let cwd = match reopen_ready(&saved, &app.projects) {
            Ok(cwd) => cwd,
            Err(reason) => {
                return json(
                    StatusCode::BAD_REQUEST,
                    &serde_json::json!({ "error": "session", "detail": reason }),
                );
            }
        };
        forced_title = saved.title.clone();
        (saved.command, Some(cwd))
    } else {
        match home::command_for(&kind, &app.dir, &repo, &server_cwd, &app.projects) {
            Ok(pair) => pair,
            Err(home::CommandError::NotFound) => {
                return json(
                    StatusCode::NOT_FOUND,
                    &serde_json::json!({ "error": "not found" }),
                )
            }
            Err(home::CommandError::Rejected(reason)) => {
                return json(
                    StatusCode::BAD_REQUEST,
                    &serde_json::json!({ "error": "session", "detail": short_detail(&reason) }),
                )
            }
        }
    };
    // The name is derived here, from the kind and the resolved directory; the
    // body never carries text. The response echoes the daemon's copy so an
    // older daemon (which drops it) keeps the page consistent.
    let title = forced_title
        .or_else(|| home::title_for(&kind, &app.projects, cwd.as_deref().unwrap_or(&server_cwd)));
    let mut params = serde_json::json!({
        "command": command,
        "cols": 120,
        "rows": 50,
    });
    if let Some(cwd) = cwd {
        params["cwd"] = serde_json::json!(cwd.to_string_lossy());
    }
    if let Some(title) = &title {
        params["title"] = serde_json::json!(title);
    }
    let attempt = async {
        let mut client = Client::open_retry(&app.pipe, 3).await?;
        let response = client.request(request("session.create", params)).await?;
        let info: SessionInfo = serde_json::from_value(response)?;
        anyhow::Ok(info)
    };
    match tokio::time::timeout(std::time::Duration::from_secs(5), attempt).await {
        Ok(Ok(info)) => {
            if let Some(project) = &project {
                app.created
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .insert(info.id.clone(), project.clone());
            }
            // `title` is the daemon's copy: with an older daemon it is `null`,
            // exactly like the next `/api/state`.
            json(
                StatusCode::OK,
                &serde_json::json!({
                    "id": info.id,
                    "project": project,
                    "title": info.title,
                }),
            )
        }
        Ok(Err(error)) => json(
            StatusCode::CONFLICT,
            &serde_json::json!({ "error": "daemon", "detail": short_detail(&format!("{error:#}")) }),
        ),
        Err(_) => json(
            StatusCode::CONFLICT,
            &serde_json::json!({ "error": "daemon", "detail": "el daemon no respondió" }),
        ),
    }
}

/// `POST /api/sessions/<id>/close`: `session.close`. A delegated panel needs
/// its `--panel-token`; the click is the explicit approval. Needs
/// `--allow-start`, now "start and close sessions and bots".
async fn api_session_close(
    State(app): State<Arc<App>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    if !app.allow_start {
        return json(
            StatusCode::FORBIDDEN,
            &serde_json::json!({
                "error": "start disabled",
                "detail": "reiniciá con --allow-start",
            }),
        );
    }
    let (sessions, _) = fetch_sessions(&app.pipe).await;
    let Some(info) = sessions.iter().find(|session| session.id == id) else {
        return json(
            StatusCode::NOT_FOUND,
            &serde_json::json!({ "error": "not found" }),
        );
    };
    let (token, approve) = if info.delegated {
        match ws::resolve_panel_token(&app.panel_tokens, &sessions, &id) {
            Ok(Some(token)) => (Some(token), true),
            Ok(None) => {
                return json(
                    StatusCode::FORBIDDEN,
                    &serde_json::json!({
                        "error": "token",
                        "detail": "requiere token del panel",
                    }),
                )
            }
            Err(reason) => {
                // With the session already found, the only errors left are the
                // missing panel token or an ambiguous label.
                return json(
                    StatusCode::FORBIDDEN,
                    &serde_json::json!({ "error": "token", "detail": short_detail(&reason) }),
                );
            }
        }
    } else {
        (None, false)
    };
    let params = serde_json::json!({
        "id": id,
        "token": token,
        "approve": approve,
    });
    let attempt = async {
        let mut client = Client::open_retry(&app.pipe, 3).await?;
        let response = client.request(request("session.close", params)).await?;
        anyhow::Ok(response)
    };
    match tokio::time::timeout(std::time::Duration::from_secs(5), attempt).await {
        Ok(Ok(response)) => {
            if response.get("ok") == Some(&serde_json::Value::Bool(true)) {
                json(StatusCode::OK, &serde_json::json!({ "ok": true }))
            } else {
                json(
                    StatusCode::CONFLICT,
                    &serde_json::json!({ "error": "daemon", "detail": short_detail(&response.to_string()) }),
                )
            }
        }
        Ok(Err(error)) => json(
            StatusCode::CONFLICT,
            &serde_json::json!({ "error": "daemon", "detail": short_detail(&format!("{error:#}")) }),
        ),
        Err(_) => json(
            StatusCode::CONFLICT,
            &serde_json::json!({ "error": "daemon", "detail": "el daemon no respondió" }),
        ),
    }
}

/// `POST /api/review/ack`: acknowledges the current review candidate of one
/// session through `harpe_review::rdd::ack`. The body is closed and the server
/// resolves repo, `.harpe` directory and paths, so the page can only confirm a
/// candidate it was shown. Needs `--allow-write`.
async fn api_review_ack(State(app): State<Arc<App>>, http: Request) -> Response {
    review_write(app, http, review::Door::Ack).await
}

/// `POST /api/review/freeze`: freezes the current candidate of one session
/// through `harpe_review::rdd::freeze_at`. The click is the approval; needs
/// `--allow-write` and the same closed body as the ack.
async fn api_review_freeze(State(app): State<Arc<App>>, http: Request) -> Response {
    review_write(app, http, review::Door::Freeze).await
}

/// The shared door of both review writes: media type, closed body, daemon
/// sessions, and the blocking motor call off the async worker.
async fn review_write(app: Arc<App>, http: Request, door: review::Door) -> Response {
    let content_type = http
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .to_owned();
    if !is_json_media_type(content_type) {
        return json(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            &serde_json::json!({ "error": "content-type" }),
        );
    }
    let bytes = match axum::body::to_bytes(http.into_body(), review::MAX_BODY + 1).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return json(
                StatusCode::PAYLOAD_TOO_LARGE,
                &serde_json::json!({ "error": "body" }),
            )
        }
    };
    if bytes.len() > review::MAX_BODY {
        return json(
            StatusCode::PAYLOAD_TOO_LARGE,
            &serde_json::json!({ "error": "body", "detail": "el cuerpo supera 4 KB" }),
        );
    }
    let value: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) => {
            return json(
                StatusCode::BAD_REQUEST,
                &serde_json::json!({ "error": "body" }),
            )
        }
    };
    let parsed = match door {
        review::Door::Ack => review::AckBody::parse(&value).map(review::Parsed::Ack),
        review::Door::Freeze => review::FreezeBody::parse(&value).map(review::Parsed::Freeze),
    };
    let parsed = match parsed {
        Ok(parsed) => parsed,
        Err(reason) => {
            return json(
                StatusCode::BAD_REQUEST,
                &serde_json::json!({ "error": "body", "detail": short_detail(&reason) }),
            )
        }
    };
    let (sessions, error) = fetch_sessions(&app.pipe).await;
    if sessions.is_empty() {
        if let Some(error) = error {
            return json(
                StatusCode::CONFLICT,
                &serde_json::json!({ "error": "daemon", "detail": short_detail(&error) }),
            );
        }
    }
    // Git, the review motor and the guarded write are blocking: they run off
    // the async worker and the response waits for the result.
    let dir = app.dir.clone();
    let allow_write = app.allow_write;
    let cwd = std::env::current_dir().unwrap_or_else(|_| dir.clone());
    let outcome = tokio::task::spawn_blocking(move || match parsed {
        review::Parsed::Ack(body) => review::ack_session(&sessions, &cwd, &dir, allow_write, &body)
            .map(|outcome| outcome.value()),
        review::Parsed::Freeze(body) => {
            review::freeze_session(&sessions, &cwd, &dir, allow_write, &body)
                .map(|outcome| outcome.value())
        }
    })
    .await;
    match outcome {
        Ok(Ok(value)) => json(StatusCode::OK, &value),
        Ok(Err(review::ReviewError::Forbidden)) => json(
            StatusCode::FORBIDDEN,
            &serde_json::json!({
                "error": "write disabled",
                "detail": "reiniciá con --allow-write",
            }),
        ),
        Ok(Err(review::ReviewError::NotFound(detail))) => json(
            StatusCode::NOT_FOUND,
            &serde_json::json!({ "error": "not found", "detail": short_detail(&detail) }),
        ),
        Ok(Err(review::ReviewError::Conflict(detail))) => json(
            StatusCode::CONFLICT,
            &serde_json::json!({ "error": "conflict", "detail": short_detail(&detail) }),
        ),
        Ok(Err(review::ReviewError::BadBody(detail))) => json(
            StatusCode::BAD_REQUEST,
            &serde_json::json!({ "error": "body", "detail": short_detail(&detail) }),
        ),
        Err(_) => json(
            StatusCode::CONFLICT,
            &serde_json::json!({ "error": "conflict", "detail": "la escritura no se pudo ejecutar" }),
        ),
    }
}

/// Only `application/json`, with optional parameters. `application/jsonx` and
/// `application/json-patch+json` are not the closed bodies these routes accept.
fn is_json_media_type(value: Option<&str>) -> bool {
    let Some(text) = value else {
        return false;
    };
    let media = text.split(';').next().unwrap_or("").trim();
    media.eq_ignore_ascii_case("application/json")
}

async fn bots_list(State(app): State<Arc<App>>) -> Response {
    let repo = config::project_root(&app.dir);
    json(StatusCode::OK, &bots::listing(&app.dir, &repo))
}

/// `GET /api/providers/detect`: cached loopback detection, read-only. Only
/// GET is routed; a POST or PUT is refused by the guard with 405.
async fn api_providers_detect(State(app): State<Arc<App>>) -> Response {
    if let Some(report) = app.detect.get().await {
        return json(StatusCode::OK, &report);
    }
    let dir = app.dir.clone();
    // The probe opens sockets and waits up to 1 s per endpoint: it runs off the
    // async worker and the finished report is cached for `DETECT_TTL`.
    let probed = tokio::task::spawn_blocking(move || providers_detect::detect(&dir)).await;
    match probed {
        Ok(Ok(report)) => {
            app.detect.store(&report).await;
            json(StatusCode::OK, &report)
        }
        Ok(Err(reason)) => json(StatusCode::OK, &detect_error(&reason)),
        Err(_) => json(
            StatusCode::OK,
            &detect_error("la detección no se pudo ejecutar"),
        ),
    }
}

/// Body for a failed probe: same schema, empty list and a bounded error, so the
/// panel can show it instead of a 500.
fn detect_error(reason: &str) -> serde_json::Value {
    let mut text: String = reason
        .chars()
        .take(providers_detect::MAX_ERROR_CHARS)
        .collect();
    if reason.chars().count() > providers_detect::MAX_ERROR_CHARS {
        text.pop();
        text.push('…');
    }
    serde_json::json!({
        "schema": providers_detect::SCHEMA,
        "runtimes": [],
        "error": text,
    })
}

async fn bot_start(
    State(app): State<Arc<App>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    bots::start(&app, &id).await
}

async fn config_put(
    State(app): State<Arc<App>>,
    axum::extract::Path(name): axum::extract::Path<String>,
    request: Request,
) -> Response {
    if !app.allow_write {
        return json(
            StatusCode::FORBIDDEN,
            &serde_json::json!({
                "error": "write disabled",
                "detail": "reiniciá con --allow-write"
            }),
        );
    }
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !content_type.starts_with("application/json") {
        return json(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            &serde_json::json!({ "error": "content-type" }),
        );
    }
    let bytes = match axum::body::to_bytes(request.into_body(), config::MAX_BODY + 1).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return json(
                StatusCode::PAYLOAD_TOO_LARGE,
                &serde_json::json!({ "error": "body" }),
            )
        }
    };
    if bytes.len() > config::MAX_BODY {
        return json(
            StatusCode::PAYLOAD_TOO_LARGE,
            &serde_json::json!({ "error": "body", "detail": "el cuerpo supera 64 KB" }),
        );
    }
    let text = match String::from_utf8(bytes.to_vec()) {
        Ok(text) => text,
        Err(_) => {
            return json(
                StatusCode::BAD_REQUEST,
                &serde_json::json!({ "error": "schema", "detail": "el cuerpo no es UTF-8" }),
            )
        }
    };
    match config::write(&app.dir, &name, &text) {
        Ok(bytes) => json(
            StatusCode::OK,
            &serde_json::json!({ "name": name, "bytes": bytes, "valid": true }),
        ),
        Err(error) => config_failure(error),
    }
}

async fn vendor_xterm_js() -> Response {
    asset(
        vendor::XTERM_JS.to_owned(),
        "text/javascript; charset=utf-8",
    )
}

async fn vendor_xterm_css() -> Response {
    asset(vendor::XTERM_CSS.to_owned(), "text/css; charset=utf-8")
}

async fn vendor_addon_fit() -> Response {
    asset(
        vendor::ADDON_FIT_JS.to_owned(),
        "text/javascript; charset=utf-8",
    )
}

async fn license_xterm() -> Response {
    asset(
        vendor::LICENSE_XTERM.to_owned(),
        "text/plain; charset=utf-8",
    )
}

async fn license_addon_fit() -> Response {
    asset(
        vendor::LICENSE_ADDON_FIT.to_owned(),
        "text/plain; charset=utf-8",
    )
}

fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/app.css", get(css))
        .route("/app.js", get(js))
        .route("/terminal", get(terminal_page))
        .route("/terminal.css", get(terminal_css))
        .route("/terminal.js", get(terminal_js))
        .route("/terminal-core.js", get(terminal_core))
        .route("/workspace", get(workspace_page))
        .route("/workspace.css", get(workspace_css))
        .route("/workspace.js", get(workspace_js))
        .route("/config", get(config_page))
        .route("/config.css", get(config_css))
        .route("/config.js", get(config_js))
        .route("/home", get(home_page))
        .route("/home.css", get(home_css))
        .route("/home.js", get(home_js))
        .route("/avisos.js", get(home_avisos))
        .route("/projects", get(projects_page))
        .route("/projects.css", get(projects_css))
        .route("/projects.js", get(projects_js))
        .route("/api/projects", get(api_projects))
        .route("/api/files", get(api_files))
        .route("/api/file", get(api_file))
        .route("/api/diff", get(api_diff))
        .route("/api/receipts", get(api_receipts))
        .route("/api/receipts/{id}", get(api_receipt))
        .route("/api/search", get(api_search))
        .route("/api/github", get(api_github))
        .route("/api/github/pull", get(api_github_pull))
        .route("/api/github/issue", get(api_github_issue))
        .route("/api/reopen", get(api_reopen))
        .route("/browser", get(browser::page))
        .route("/browser.css", get(browser::css))
        .route("/browser.js", get(browser::js))
        .route("/api/browser", get(browser::api))
        .route("/evidence/browser/{name}", get(browser::evidence_file))
        .route("/api/config/{name}", get(config_get).put(config_put))
        .route("/api/config/{name}/validate", post(config_validate))
        .route("/api/providers/detect", get(api_providers_detect))
        .route("/api/sessions", post(api_session_create))
        .route("/api/sessions/{id}/close", post(api_session_close))
        .route("/api/review/ack", post(api_review_ack))
        .route("/api/review/freeze", post(api_review_freeze))
        .route("/api/bots", get(bots_list))
        .route("/api/bots/{id}/start", post(bot_start))
        .route("/vendor/xterm.js", get(vendor_xterm_js))
        .route("/vendor/xterm.css", get(vendor_xterm_css))
        .route("/vendor/addon-fit.js", get(vendor_addon_fit))
        .route("/vendor/LICENSE-xterm", get(license_xterm))
        .route("/vendor/LICENSE-addon-fit", get(license_addon_fit))
        .route("/ws/terminal", get(ws::upgrade))
        .route("/api/state", get(api_state))
        .route("/api/git", get(api_git))
        .route("/api/health", get(health))
        .route("/favicon.ico", get(favicon))
        .fallback(not_found)
        .with_state(app.clone())
        .layer(middleware::from_fn_with_state(app, guard))
}

/// Which process command opens a URL. Returns `None` on an unsupported system.
pub fn opener(url: &str) -> Option<Vec<String>> {
    #[cfg(windows)]
    {
        Some(vec![
            "cmd".to_owned(),
            "/C".to_owned(),
            "start".to_owned(),
            String::new(),
            url.to_owned(),
        ])
    }
    #[cfg(target_os = "macos")]
    {
        Some(vec!["open".to_owned(), url.to_owned()])
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Some(vec!["xdg-open".to_owned(), url.to_owned()])
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = url;
        None
    }
}

fn open_browser(url: &str) {
    if let Some(mut parts) = opener(url) {
        if let Some(program) = parts.first().cloned() {
            parts.remove(0);
            let _ = std::process::Command::new(program).args(parts).spawn();
        }
    }
}

/// Bind, print the URL with the token and serve until the process is stopped.
pub async fn run(options: ServeOptions) -> anyhow::Result<()> {
    let token = match options.token {
        Some(token) if token.is_empty() => anyhow::bail!("--token no puede estar vacío"),
        Some(token) => token,
        None => Uuid::new_v4().to_string(),
    };
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", options.port)).await?;
    let port = listener.local_addr()?.port();
    let dir_text = options.dir.display().to_string();
    // Projects of this run: `--project`, the parent of `--dir` and the repos of
    // live sessions. A daemon that is down or late only costs the session ones.
    let (sessions, _) = fetch_sessions(&options.pipe).await;
    let session_repos: Vec<PathBuf> = sessions
        .iter()
        .filter_map(|session| session.repo.clone())
        .collect();
    let (projects, warnings) = projects::roots(&options.dir, &options.projects, &session_repos);
    let app = Arc::new(App {
        token: token.clone(),
        dir: options.dir,
        pipe: options.pipe,
        port,
        allow_input: options.allow_input,
        allow_resize: options.allow_resize,
        allow_write: options.allow_write,
        allow_start: options.allow_start,
        allow_github: options.allow_github,
        panel_tokens: ws::parse_panel_tokens(&options.panel_tokens)?,
        ws: Mutex::new(ws::WsCounters::default()),
        caches: Mutex::new(crate::serve::state::Caches::default()),
        detect: DetectCache::new(),
        projects,
        created: Mutex::new(HashMap::new()),
        git: Mutex::new(git::Cache::default()),
        patches: Mutex::new(patch::Cache::default()),
        receipts: Mutex::new(receipts::Cache::default()),
        search: Mutex::new(search::Cache::default()),
        github: Mutex::new(github::Cache::default()),
        github_pull: Mutex::new(github::PullCache::default()),
        github_issue: Mutex::new(github::IssueCache::default()),
        warnings,
    });
    let url = format!("http://127.0.0.1:{port}/?t={token}");
    // Print without panicking: a harness reads the first line and may close the
    // pipe, and `println!` panics on a broken pipe. The URL line still goes out;
    // the second one is only informational.
    {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{url}");
        let _ = out.flush();
    }
    if options.allow_write {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = writeln!(
            out,
            "escritura habilitada: {dir_text}/ (configuración, congelados y acuses)"
        );
        let _ = out.flush();
    }
    if options.allow_github {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = writeln!(
            out,
            "github habilitado: /api/github lee el PR y sus checks (sólo lectura)"
        );
        let _ = out.flush();
    }
    if options.open {
        open_browser(&url);
    }
    axum::serve(listener, router(app)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    /// The tree arrows are two UTF-8 code points: a re-encoded file turns them
    /// into mojibake on every project row and nothing else fails.
    #[test]
    fn the_home_assets_keep_their_unicode() {
        let css = include_str!("assets/home.css");
        assert!(
            css.contains("content: \"\u{25b8} \""),
            "la flecha cerrada del árbol"
        );
        assert!(
            css.contains("content: \"\u{25be} \""),
            "la flecha abierta del árbol"
        );
        assert!(
            include_str!("assets/home.js").contains("bandeja \u{00b7} "),
            "el punto medio de la bandeja"
        );
        assert!(
            include_str!("assets/avisos.js").contains("\u{00b7}"),
            "el punto medio del aviso de PR"
        );
        for (name, text) in [
            ("home.css", css),
            ("home.js", include_str!("assets/home.js")),
            ("home.html", include_str!("assets/home.html")),
            ("avisos.js", include_str!("assets/avisos.js")),
        ] {
            assert!(
                !text.contains('\u{fffd}'),
                "carácter de reemplazo en {name}"
            );
            assert!(!text.contains("â"), "mojibake en {name}");
        }
    }
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn token_comparison_is_exact_and_length_safe() {
        assert!(token_eq(b"abc", b"abc"));
        assert!(!token_eq(b"abc", b"abd"));
        assert!(!token_eq(b"abc", b"ab"));
        assert!(!token_eq(b"", b"a"));
    }

    #[test]
    fn bearer_and_cookie_and_query_are_parsed() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer tok"),
        );
        assert_eq!(bearer(&headers).as_deref(), Some("tok"));
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("other=1; harpe_session=abc; x=2"),
        );
        assert_eq!(cookie(&headers).as_deref(), Some("abc"));
        assert_eq!(query_token("a=1&t=tok&b=2").as_deref(), Some("tok"));
        assert!(query_token("a=1").is_none());
    }

    #[test]
    fn origin_matches_the_bound_port_or_is_absent() {
        assert!(origin_allowed(None, 43111));
        assert!(origin_allowed(Some("http://127.0.0.1:43111"), 43111));
        assert!(origin_allowed(Some("http://localhost:43111"), 43111));
        assert!(!origin_allowed(Some("http://127.0.0.1:43112"), 43111));
        assert!(!origin_allowed(Some("http://localhost:43112"), 43111));
        assert!(!origin_allowed(Some("http://evil.test:43111"), 43111));
    }

    #[test]
    fn assets_are_embedded_without_inline_scripts_or_external_urls() {
        assert!(INDEX.contains("<noscript>"));
        assert!(INDEX.contains("app.js"));
        assert!(INDEX.contains("app.css"));
        assert!(!INDEX.contains("<script>"));
        assert!(!INDEX.contains("http://"));
        assert!(!INDEX.contains("https://"));
        assert!(JS.contains("/api/state"));
        assert!(!JS.contains("http://"));
        assert!(CSS.contains("@media"));
        assert!(CSP.contains("script-src 'self'"));
        assert!(!CSP.contains("unsafe-inline"));
    }

    #[test]
    fn the_opener_never_opens_by_default() {
        // The runner only calls it with `--open`; the plan is a declared list.
        if cfg!(windows) {
            let parts = opener("http://x").expect("windows opener");
            assert_eq!(parts.first().map(String::as_str), Some("cmd"));
        }
    }

    #[tokio::test]
    async fn detect_cache_reuses_a_fresh_report_and_expires() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let cache = DetectCache::new();
        let calls = AtomicUsize::new(0);
        let probe = || {
            calls.fetch_add(1, Ordering::SeqCst);
            providers_detect::Report {
                schema: providers_detect::SCHEMA,
                runtimes: Vec::new(),
            }
        };
        let first = match cache.get().await {
            Some(report) => report,
            None => {
                let report = probe();
                cache.store(&report).await;
                report
            }
        };
        let second = match cache.get().await {
            Some(report) => report,
            None => {
                let report = probe();
                cache.store(&report).await;
                report
            }
        };
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "la caché no sondeó dos veces"
        );
        assert_eq!(first, second);

        // Older than the TTL: the next request probes again.
        *cache.entry.lock().await =
            Some((Instant::now() - DETECT_TTL - Duration::from_secs(1), first));
        assert!(cache.get().await.is_none());
    }
}

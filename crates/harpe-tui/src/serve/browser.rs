//! Read-only browser evidence: `/browser`, `/api/browser` and the bounded
//! `/evidence/browser/<archivo>` route. Nothing here launches a check or
//! writes a file.

use std::fs;

use axum::extract::{Path as AxumPath, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

use crate::browser::evidence;

use super::config::project_root;
use super::{asset, error, json, App};

pub const PAGE: &str = include_str!("assets/browser.html");
pub const CSS: &str = include_str!("assets/browser.css");
pub const JS: &str = include_str!("assets/browser.js");

pub async fn page() -> Response {
    asset(PAGE.to_owned(), "text/html; charset=utf-8")
}

pub async fn css() -> Response {
    asset(CSS.to_owned(), "text/css; charset=utf-8")
}

pub async fn js() -> Response {
    asset(JS.to_owned(), "text/javascript; charset=utf-8")
}

pub(crate) async fn api(State(app): State<Arc<App>>) -> Response {
    let (rows, warnings) = evidence::summaries(&app.dir);
    for warning in &warnings {
        eprintln!("aviso: browser: {warning}");
    }
    json(
        StatusCode::OK,
        &serde_json::json!({ "evidence": rows, "warnings": warnings }),
    )
}

/// Exactly `<yyyymmdd-hhmmss>-<id8>.png|json`. Anything else is 404 before the
/// filesystem is touched.
fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() != 28 && bytes.len() != 29 {
        return false;
    }
    let extension = if name.ends_with(".png") {
        ".png"
    } else if name.ends_with(".json") {
        ".json"
    } else {
        return false;
    };
    let stem = &name[..name.len() - extension.len()];
    let parts: Vec<&str> = stem.split('-').collect();
    parts.len() == 3
        && parts[0].len() == 8
        && parts[0].bytes().all(|byte| byte.is_ascii_digit())
        && parts[1].len() == 6
        && parts[1].bytes().all(|byte| byte.is_ascii_digit())
        && parts[2].len() == 8
        && parts[2]
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) async fn evidence_file(
    State(app): State<Arc<App>>,
    AxumPath(name): AxumPath<String>,
) -> Response {
    if !valid_name(&name) {
        return error(StatusCode::NOT_FOUND, "not found");
    }
    let repo = project_root(&app.dir);
    let root = app.dir.join("evidence").join("browser");
    let path = root.join(&name);
    if harpe_guard::require_safe(&repo, &path, false).is_err() {
        return error(StatusCode::NOT_FOUND, "not found");
    }
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(_) => return error(StatusCode::NOT_FOUND, "not found"),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return error(StatusCode::NOT_FOUND, "not found");
    }
    let Ok(bytes) = fs::read(&path) else {
        return error(StatusCode::NOT_FOUND, "not found");
    };
    let content_type = if name.ends_with(".png") {
        "image/png"
    } else {
        "application/json; charset=utf-8"
    };
    let mut response = (StatusCode::OK, bytes).into_response();
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[cfg(test)]
mod tests {
    use super::valid_name;

    #[test]
    fn evidence_names_are_strict() {
        assert!(valid_name("20261205-184857-9d80cbe1.json"));
        assert!(valid_name("20261205-184857-9d80cbe1.png"));
        assert!(!valid_name("../20261205-184857-9d80cbe1.json"));
        assert!(!valid_name("20261205-184857-9d80cbe1.txt"));
        assert!(!valid_name("20261205-18485-9d80cbe1.json"));
        assert!(!valid_name("20261205-184857-9d80cbe.json"));
        assert!(!valid_name("20261205-184857-9D80CBE1.json"));
    }
}

//! The five hand-editable configuration files exposed by `/config`.
//!
//! Every write is domain-validated before the disk is touched, scanned for
//! secrets, guarded against symlinks and published with a backup and an atomic
//! rename. The request never contributes a path component: the allowlist maps
//! the name to `<dir>/<name>.json`.

use std::fs;
use std::path::{Path, PathBuf};

use harpe_memory::contains_secret_anywhere;
use harpe_receipts::ChecksConfig;
use harpe_review::ReviewConfig;
use serde::Serialize;
use serde_json::Value;

use crate::commands::Doc;
use crate::providers::{Providers, SCHEMA_V2};

pub const ALLOWED: [&str; 7] = [
    "profile",
    "providers",
    "review",
    "checks",
    "commands",
    "workflow",
    "bots",
];
pub const MAX_BODY: usize = 64 * 1024;
const MAX_DETAIL: usize = 120;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub name: &'static str,
    pub exists: bool,
    pub valid: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Read {
    pub name: String,
    pub exists: bool,
    pub valid: bool,
    pub schema: Option<String>,
    pub bytes: usize,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub status: u16,
    pub error: &'static str,
    pub detail: Option<String>,
}

impl ConfigError {
    pub fn new(status: u16, error: &'static str, detail: impl Into<String>) -> Self {
        let detail: String = detail.into();
        let detail = if detail.chars().count() > MAX_DETAIL {
            let mut short: String = detail.chars().take(MAX_DETAIL - 1).collect();
            short.push('…');
            short
        } else {
            detail
        };
        Self {
            status,
            error,
            detail: Some(detail),
        }
    }
}

/// Why a document was rejected. The raw message never reaches the client:
/// `write` maps it to a fixed phrase per file and logs the detail to stderr.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    Json(String),
    Secret,
    Domain(String),
}

pub fn allowed(name: &str) -> Option<&'static str> {
    ALLOWED.iter().copied().find(|item| *item == name)
}

fn path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.json"))
}

/// Fixed client detail per file. Never carries a value or a raw serde message.
fn generic_detail(name: &str) -> &'static str {
    match name {
        "profile" => "perfil inválido",
        "providers" => "proveedores inválidos",
        "review" => "revisión inválida",
        "checks" => "checks inválidos",
        "commands" => "comandos inválidos",
        "workflow" => "workflow inválido",
        "bots" => "bots inválidos",
        _ => "JSON inválido",
    }
}

/// Absolute form of `dir` without requiring it to exist yet.
fn absolute_dir(dir: &Path) -> PathBuf {
    if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(dir)
    }
}

/// The project that owns the config directory: the parent of `.harpe`, or the
/// directory itself when it has another name. The guard needs the project of
/// `--dir`, not the process working directory.
pub fn project_root(dir: &Path) -> PathBuf {
    let dir = absolute_dir(dir);
    let is_harpe = dir
        .file_name()
        .is_some_and(|name| name == std::ffi::OsStr::new(".harpe"));
    if is_harpe {
        dir.parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or(dir)
    } else {
        dir
    }
}

/// Every string in the document is screened; the rejected value is never
/// repeated in the error.
fn scan(value: &Value) -> Result<(), String> {
    match value {
        Value::String(text) => {
            if contains_secret_anywhere(text) {
                Err("el archivo parece contener un secreto".to_owned())
            } else {
                Ok(())
            }
        }
        Value::Array(items) => {
            for item in items {
                scan(item)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for (key, value) in map {
                if contains_secret_anywhere(key) {
                    return Err("el archivo parece contener un secreto".to_owned());
                }
                scan(value)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Validate one document with the crate that owns the schema. Returns the
/// declared schema when the file has one.
pub fn validate_text(name: &str, raw: &str) -> Result<Option<String>, Problem> {
    let value: Value =
        serde_json::from_str(raw).map_err(|error| Problem::Json(error.to_string()))?;
    scan(&value).map_err(|_| Problem::Secret)?;
    let schema = value
        .get("schema")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let domain = match name {
        "profile" => harpe_profile::ProfileConfig::parse_text(raw).map(|_| ()),
        "providers" => Providers::parse_text(raw).map(|_| ()),
        "review" => ReviewConfig::parse_text(raw).map(|_| ()),
        "checks" => ChecksConfig::parse_text(raw).map(|_| ()),
        "commands" => Doc::parse_text(raw).map(|_| ()),
        "workflow" => harpe_workflow::Config::parse_text(raw).map(|_| ()),
        "bots" => crate::bots::BotsConfig::parse_text(raw).map(|_| ()),
        _ => return Err(Problem::Domain("archivo desconocido".to_owned())),
    };
    domain.map_err(Problem::Domain)?;
    Ok(schema)
}

pub fn read(dir: &Path, name: &str) -> Result<Read, ConfigError> {
    if allowed(name).is_none() {
        return Err(ConfigError::new(404, "not found", "archivo desconocido"));
    }
    let target = path(dir, name);
    let raw = match fs::read_to_string(&target) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Read {
                name: name.to_owned(),
                exists: false,
                valid: true,
                schema: None,
                bytes: 0,
                content: String::new(),
            });
        }
        Err(_) => {
            return Err(ConfigError::new(500, "io", "no se pudo leer el archivo"));
        }
    };
    let (valid, schema) = match validate_text(name, &raw) {
        Ok(schema) => (true, schema),
        Err(_) => (false, schema_of(&raw)),
    };
    Ok(Read {
        name: name.to_owned(),
        exists: true,
        valid,
        schema,
        bytes: raw.len(),
        content: raw,
    })
}

fn schema_of(raw: &str) -> Option<String> {
    serde_json::from_str::<Value>(raw).ok().and_then(|value| {
        value
            .get("schema")
            .and_then(Value::as_str)
            .map(str::to_owned)
    })
}

pub fn statuses(dir: &Path) -> Vec<Summary> {
    ALLOWED
        .iter()
        .map(|name| {
            let target = path(dir, name);
            let raw = fs::read_to_string(target).ok();
            let (exists, valid) = match raw {
                Some(raw) => (true, validate_text(name, &raw).is_ok()),
                None => (false, true),
            };
            Summary {
                name,
                exists,
                valid,
            }
        })
        .collect()
}

/// Validate and write atomically. The guard root is derived from `dir`: the
/// project that contains `.harpe`, never the process working directory.
pub fn write(dir: &Path, name: &str, body: &str) -> Result<usize, ConfigError> {
    if allowed(name).is_none() {
        return Err(ConfigError::new(404, "not found", "archivo desconocido"));
    }
    if body.len() > MAX_BODY {
        return Err(ConfigError::new(413, "body", "el cuerpo supera 64 KB"));
    }
    if let Err(problem) = validate_text(name, body) {
        if let Problem::Json(detail) | Problem::Domain(detail) = &problem {
            eprintln!("config {name}: {detail}");
        }
        return Err(match problem {
            Problem::Secret => {
                ConfigError::new(400, "schema", "el archivo parece contener un secreto")
            }
            Problem::Json(_) => ConfigError::new(400, "schema", "JSON inválido"),
            Problem::Domain(_) => ConfigError::new(400, "schema", generic_detail(name)),
        });
    }
    let dir = absolute_dir(dir);
    let repo = project_root(&dir);
    let target = path(&dir, name);
    harpe_guard::require_safe(&repo, &target, false)
        .map_err(|_| ConfigError::new(403, "guard", "destino rechazado"))?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|_| ConfigError::new(500, "io", "no se pudo crear .harpe"))?;
    }
    let _ = harpe_guard::backup(&target)
        .map_err(|_| ConfigError::new(500, "io", "no se pudo respaldar"))?;
    let temporary = dir.join(format!(".{name}.json.harpe-tmp"));
    let text = if body.ends_with('\n') {
        body.to_owned()
    } else {
        format!("{body}\n")
    };
    fs::write(&temporary, &text)
        .map_err(|_| ConfigError::new(500, "io", "no se pudo escribir el temporal"))?;
    if fs::rename(&temporary, &target).is_err() {
        let _ = fs::remove_file(&temporary);
        return Err(ConfigError::new(
            500,
            "io",
            "no se pudo publicar el archivo",
        ));
    }
    Ok(text.len())
}

pub const PAGE: &str = include_str!("assets/config.html");
pub const CSS: &str = include_str!("assets/config.css");
pub const JS: &str = include_str!("assets/config.js");

/// Contract of the `/config` provider composer, mirrored by `composeProvider`
/// in `config.js`: the document is kept as-is (panels, roles, extra keys) and
/// only `default` or `roles.<role>` is set; unparsable text (or a non-object)
/// falls back to the v2 template. Pretty JSON with a trailing newline, ready
/// for the textarea.
pub fn compose_provider(raw: &str, role: &str, kind: &str, model: &str, endpoint: &str) -> String {
    let template = || {
        serde_json::json!({
            "schema": SCHEMA_V2,
            "default": null,
            "panels": {},
            "roles": {},
        })
    };
    let mut value: Value = serde_json::from_str(raw)
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(template);
    let entry = serde_json::json!({ "kind": kind, "model": model, "endpoint": endpoint });
    let object = value.as_object_mut().expect("checked object");
    if role == "default" {
        object.insert("default".to_owned(), entry);
    } else {
        let roles = object
            .entry("roles")
            .or_insert_with(|| serde_json::json!({}));
        if !roles.is_object() {
            *roles = serde_json::json!({});
        }
        roles
            .as_object_mut()
            .expect("checked object")
            .insert(role.to_owned(), entry);
    }
    format!("{}\n", serde_json::to_string_pretty(&value).expect("json"))
}

/// Page with the flags baked into data attributes (no inline script).
pub fn page(allow_write: bool, allow_start: bool) -> String {
    PAGE.replace(
        "__ALLOW_WRITE__",
        if allow_write { "true" } else { "false" },
    )
    .replace(
        "__ALLOW_START__",
        if allow_start { "true" } else { "false" },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harpe-config-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("temp");
        path
    }

    #[test]
    fn only_the_seven_declared_names_are_allowed() {
        for name in ALLOWED {
            assert!(allowed(name).is_some(), "{name}");
        }
        assert!(allowed("workflows").is_none());
        assert!(read(Path::new("."), "workflows").unwrap_err().status == 404);
    }

    #[test]
    fn every_domain_validator_accepts_and_rejects() {
        let profile = r#"{"schema":"harpe-profile/v1","project":"equilibrado","panels":{}}"#;
        assert!(validate_text("profile", profile).unwrap().as_deref() == Some("harpe-profile/v1"));
        assert!(validate_text(
            "profile",
            r#"{"schema":"harpe-profile/v9","project":"x","panels":{}}"#
        )
        .is_err());
        let providers = r#"{"schema":"harpe-providers/v2","roles":{}}"#;
        assert!(validate_text("providers", providers).is_ok());
        assert!(validate_text("providers", r#"{"schema":"harpe-providers/v9"}"#).is_err());
        let review = r#"{"schema":"harpe-review/v1","rules":[]}"#;
        assert!(validate_text("review", review).is_ok());
        assert!(validate_text("review", r#"{"schema":"harpe-review/v1"}"#).is_err());
        let checks = r#"{"checks":[{"name":"c","command":["git","status"]}],"findings":[]}"#;
        assert!(validate_text("checks", checks).is_ok());
        assert!(validate_text("checks", r#"{"checks":[{"name":"c","command":[]}]}"#).is_err());
        let commands = r#"{"schema":"harpe-commands/v1","commands":[]}"#;
        assert!(validate_text("commands", commands).is_ok());
        assert!(validate_text(
            "commands",
            r#"{"schema":"harpe-commands/v9","commands":[]}"#
        )
        .is_err());
        let workflow = r#"{"schema":"harpe-workflow-config/v1","gates":{"ack_required":false}}"#;
        assert!(validate_text("workflow", workflow).is_ok());
        assert!(validate_text(
            "workflow",
            r#"{"schema":"harpe-workflow-config/v1","labels":{"decide":"1234567890123456789012345"}}"#
        )
        .is_err());
        let bots = r#"{"schema":"harpe-bots/v1","bots":[{"id":"reviewer","name":"Reviewer","role":"reviewer","command":"opencode"}]}"#;
        assert!(validate_text("bots", bots).is_ok());
        assert!(validate_text(
            "bots",
            r#"{"schema":"harpe-bots/v1","bots":[{"id":"Reviewer","name":"X","role":"reviewer","command":"opencode"}]}"#
        )
        .is_err());
    }

    #[test]
    fn a_secret_anywhere_is_rejected_without_echoing_it() {
        let root = temp("secret");
        let dir = root.join(".harpe");
        let raw = r#"{"schema":"harpe-commands/v1","commands":[{"id":"x","name":"ANTHROPIC_KEY=sk-abc123","command":"echo x","description":"","variables":[]}]}"#;
        assert_eq!(validate_text("commands", raw).unwrap_err(), Problem::Secret);
        let error = write(&dir, "commands", raw).unwrap_err();
        assert_eq!(error.status, 400);
        assert_eq!(
            error.detail.as_deref(),
            Some("el archivo parece contener un secreto")
        );
        assert!(!format!("{error:?}").contains("sk-abc123"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn client_details_never_repeat_values_or_serde() {
        let root = temp("details");
        let dir = root.join(".harpe");
        let profile = r#"{"schema":"harpe-profile/v1","project":"NO-EXISTE","panels":{}}"#;
        let error = write(&dir, "profile", profile).unwrap_err();
        assert_eq!(error.status, 400);
        assert_eq!(error.detail.as_deref(), Some("perfil inválido"));
        let error = write(&dir, "profile", "{ not json").unwrap_err();
        assert_eq!(error.detail.as_deref(), Some("JSON inválido"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn write_makes_a_backup_and_a_second_write_keeps_the_first() {
        let root = temp("write");
        let dir = root.join(".harpe");
        let body = r#"{"schema":"harpe-commands/v1","commands":[]}"#;
        write(&dir, "commands", body).unwrap();
        let first = fs::read_to_string(dir.join("commands.json")).unwrap();
        write(&dir, "commands", body).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("commands.json")).unwrap(),
            first
        );
        assert!(dir.join("commands.json.harpe-backup").exists());
        assert!(!dir.join(".commands.json.harpe-tmp").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_invalid_body_does_not_touch_the_existing_file() {
        let root = temp("invalid");
        let dir = root.join(".harpe");
        let valid = r#"{"schema":"harpe-commands/v1","commands":[]}"#;
        write(&dir, "commands", valid).unwrap();
        let before = fs::read(dir.join("commands.json")).unwrap();
        let error = write(
            &dir,
            "commands",
            r#"{"schema":"harpe-commands/v9","commands":[]}"#,
        )
        .unwrap_err();
        assert_eq!(error.status, 400);
        assert_eq!(fs::read(dir.join("commands.json")).unwrap(), before);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_file_reads_empty_and_large_body_is_rejected() {
        let root = temp("read");
        let read = read(&root, "profile").unwrap();
        assert!(!read.exists && read.valid && read.content.is_empty());
        let body = "x".repeat(MAX_BODY + 1);
        assert_eq!(write(&root, "profile", &body).unwrap_err().status, 413);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn provider_composer_keeps_the_document_and_sets_the_role() {
        let raw = r#"{
            "schema": "harpe-providers/v2",
            "default": {"kind": "vllm", "model": "v", "endpoint": "127.0.0.1:9000"},
            "panels": {"x": {"kind": "ollama", "model": "p", "endpoint": "127.0.0.1:11434"}},
            "roles": {"reviewer": {"kind": "llama.cpp", "model": "r", "endpoint": "127.0.0.1:8080"}}
        }"#;
        let out = compose_provider(raw, "reviewer", "ollama", "m", "127.0.0.1:11434");
        let value: Value = serde_json::from_str(&out).expect("JSON");
        assert_eq!(value["schema"], "harpe-providers/v2");
        assert_eq!(value["default"]["model"], "v");
        assert_eq!(value["panels"]["x"]["model"], "p");
        assert_eq!(value["roles"]["reviewer"]["kind"], "ollama");
        assert_eq!(value["roles"]["reviewer"]["model"], "m");
        assert_eq!(value["roles"]["reviewer"]["endpoint"], "127.0.0.1:11434");
        assert!(validate_text("providers", &out).is_ok(), "{out}");

        let out = compose_provider(raw, "default", "llamacpp", "d", "127.0.0.1:8080");
        let value: Value = serde_json::from_str(&out).expect("JSON");
        assert_eq!(value["default"]["kind"], "llamacpp");
        assert_eq!(value["default"]["model"], "d");
        assert_eq!(value["roles"]["reviewer"]["model"], "r");
        assert!(validate_text("providers", &out).is_ok(), "{out}");
    }

    #[test]
    fn provider_composer_falls_back_to_the_v2_template() {
        let entry = compose_provider("no soy json", "worker", "ollama", "w", "127.0.0.1:11434");
        let value: Value = serde_json::from_str(&entry).expect("JSON");
        assert_eq!(value["schema"], "harpe-providers/v2");
        assert_eq!(value["default"], Value::Null);
        assert_eq!(value["panels"], serde_json::json!({}));
        assert_eq!(value["roles"]["worker"]["model"], "w");
        assert!(validate_text("providers", &entry).is_ok(), "{entry}");

        // An array is not a provider document either.
        let entry = compose_provider("[1,2]", "default", "ollama", "a", "127.0.0.1:11434");
        let value: Value = serde_json::from_str(&entry).expect("JSON");
        assert_eq!(value["schema"], "harpe-providers/v2");
        assert_eq!(value["default"]["model"], "a");
    }
}

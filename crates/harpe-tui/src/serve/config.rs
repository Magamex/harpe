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

use crate::bots::{Bot, BotsConfig, Role, MAX_BOTS, SCHEMA as BOTS_SCHEMA};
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

/// The `/config` bot form, mirroring the HTML inputs (`role` arrives as text).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotForm {
    pub id: String,
    pub name: String,
    pub role: String,
    pub command: String,
    pub cwd: String,
    pub provider: String,
    pub memory: bool,
}

fn parse_bots(raw: &str) -> BotsConfig {
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        return BotsConfig::default();
    };
    if value.get("schema").and_then(Value::as_str) != Some(BOTS_SCHEMA) {
        return BotsConfig::default();
    }
    serde_json::from_value(value).unwrap_or_default()
}

fn finish_bots(config: &BotsConfig) -> Result<String, String> {
    let text = format!(
        "{}\n",
        serde_json::to_string_pretty(config).map_err(|error| error.to_string())?
    );
    BotsConfig::parse_text(&text)?;
    Ok(text)
}

fn role_of(text: &str) -> Result<Role, String> {
    match text.trim().to_ascii_lowercase().as_str() {
        "planner" => Ok(Role::Planner),
        "implementer" => Ok(Role::Implementer),
        "reviewer" => Ok(Role::Reviewer),
        "tester" => Ok(Role::Tester),
        other => Err(format!(
            "rol inválido: {other}; usá planner, implementer, reviewer o tester"
        )),
    }
}

impl BotForm {
    fn to_bot(&self) -> Result<Bot, String> {
        let role = role_of(&self.role)?;
        let cwd = self.cwd.trim();
        let provider = self.provider.trim();
        Ok(Bot {
            id: self.id.trim().to_owned(),
            name: self.name.trim().to_owned(),
            role,
            command: self.command.trim().to_owned(),
            cwd: (!cwd.is_empty()).then(|| cwd.to_owned()),
            provider: (!provider.is_empty()).then(|| provider.to_owned()),
            memory: self.memory,
        })
    }
}

/// Adds one bot to `bots.json`. Invalid text or another schema starts from the
/// v1 template; the id must be new and the whole document must validate.
pub fn compose_bot(raw: &str, form: &BotForm) -> Result<String, String> {
    let mut config = parse_bots(raw);
    let bot = form.to_bot()?;
    if config.bots.iter().any(|existing| existing.id == bot.id) {
        return Err(format!("ya existe un bot con id {}", bot.id));
    }
    if config.bots.len() >= MAX_BOTS {
        return Err(format!("bots.json admite hasta {MAX_BOTS} bots"));
    }
    config.bots.push(bot);
    finish_bots(&config)
}

/// Replaces the bot with `id` (which must exist); a renamed bot must not
/// collide with another id.
pub fn edit_bot(raw: &str, id: &str, form: &BotForm) -> Result<String, String> {
    let mut config = parse_bots(raw);
    let bot = form.to_bot()?;
    let Some(index) = config.bots.iter().position(|existing| existing.id == id) else {
        return Err(format!("no existe el bot {id}"));
    };
    if bot.id != id
        && config
            .bots
            .iter()
            .enumerate()
            .any(|(at, existing)| at != index && existing.id == bot.id)
    {
        return Err(format!("ya existe un bot con id {}", bot.id));
    }
    config.bots[index] = bot;
    finish_bots(&config)
}

/// Removes only the bot with `id` from the document.
pub fn remove_bot(raw: &str, id: &str) -> Result<String, String> {
    let mut config = parse_bots(raw);
    let before = config.bots.len();
    config.bots.retain(|bot| bot.id != id);
    if config.bots.len() == before {
        return Err(format!("no existe el bot {id}"));
    }
    finish_bots(&config)
}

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

    fn bot_form(id: &str) -> BotForm {
        BotForm {
            id: id.to_owned(),
            name: format!("Bot {id}"),
            role: "reviewer".to_owned(),
            command: "opencode".to_owned(),
            ..BotForm::default()
        }
    }

    #[test]
    fn bot_composer_keeps_existing_bots_and_rejects_duplicates() {
        let raw = r#"{"schema":"harpe-bots/v1","bots":[{"id":"a","name":"A","role":"planner","command":"opencode"}]}"#;
        let mut form = bot_form("b");
        form.memory = true;
        form.cwd = "sub".to_owned();
        form.provider = "ollama".to_owned();
        let out = compose_bot(raw, &form).expect("compose");
        let config = BotsConfig::parse_text(&out).expect("valid");
        assert_eq!(config.bots.len(), 2);
        assert_eq!(config.bots[0].id, "a");
        assert_eq!(config.bots[0].name, "A");
        assert_eq!(config.bots[1].id, "b");
        assert_eq!(config.bots[1].role, Role::Reviewer);
        assert!(config.bots[1].memory);
        assert_eq!(config.bots[1].cwd.as_deref(), Some("sub"));
        assert_eq!(config.bots[1].provider.as_deref(), Some("ollama"));
        assert!(validate_text("bots", &out).is_ok(), "{out}");
        assert!(compose_bot(raw, &bot_form("a"))
            .unwrap_err()
            .contains("ya existe"));
    }

    #[test]
    fn bot_composer_validates_role_and_limits() {
        let raw = r#"{"schema":"harpe-bots/v1","bots":[]}"#;
        let mut form = bot_form("ok");
        form.role = "browser-tester".to_owned();
        assert!(compose_bot(raw, &form)
            .unwrap_err()
            .contains("rol inválido"));

        let mut form = bot_form("ok");
        form.name = "x".repeat(41);
        assert!(compose_bot(raw, &form).is_err(), "nombre de 41");

        let form = bot_form("UPPER");
        assert!(compose_bot(raw, &form).is_err(), "id con mayúsculas");

        let mut form = bot_form("ok");
        form.command = String::new();
        assert!(compose_bot(raw, &form).is_err(), "command vacío");
    }

    #[test]
    fn bot_editor_replaces_and_removes_only_that_id() {
        let raw = r#"{"schema":"harpe-bots/v1","bots":[
            {"id":"a","name":"A","role":"planner","command":"opencode"},
            {"id":"b","name":"B","role":"tester","command":"opencode"}]}"#;
        let mut form = bot_form("b");
        form.name = "B dos".to_owned();
        form.role = "reviewer".to_owned();
        let out = edit_bot(raw, "b", &form).expect("edit");
        let config = BotsConfig::parse_text(&out).expect("valid");
        assert_eq!(config.bots.len(), 2);
        assert_eq!(config.bots[0].name, "A");
        assert_eq!(config.bots[1].name, "B dos");
        assert_eq!(config.bots[1].role, Role::Reviewer);
        assert!(validate_text("bots", &out).is_ok(), "{out}");
        assert!(edit_bot(raw, "zz", &form)
            .unwrap_err()
            .contains("no existe"));

        let out = remove_bot(raw, "a").expect("remove");
        let config = BotsConfig::parse_text(&out).expect("valid");
        assert_eq!(config.bots.len(), 1);
        assert_eq!(config.bots[0].id, "b");
        assert!(validate_text("bots", &out).is_ok(), "{out}");
        assert!(remove_bot(raw, "zz").unwrap_err().contains("no existe"));
    }

    #[test]
    fn bot_composer_falls_back_to_the_v1_template() {
        let out = compose_bot("no soy json", &bot_form("x")).expect("compose");
        let value: Value = serde_json::from_str(&out).expect("JSON");
        assert_eq!(value["schema"], "harpe-bots/v1");
        assert_eq!(value["bots"].as_array().expect("bots").len(), 1);
        assert!(validate_text("bots", &out).is_ok(), "{out}");

        let out =
            compose_bot(r#"{"schema":"otro/v1","bots":[]}"#, &bot_form("y")).expect("compose");
        let value: Value = serde_json::from_str(&out).expect("JSON");
        assert_eq!(value["bots"][0]["id"], "y");
        assert!(validate_text("bots", &out).is_ok(), "{out}");
    }
}

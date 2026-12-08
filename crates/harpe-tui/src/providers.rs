//! Declared local providers: a read-only sidecar, never a network probe.
//!
//! `.harpe/providers.json` names the model and endpoint a person chose for a
//! panel. Everything here is pure except `load`, which only reads that file.
//! The classification is lexical and local; no socket is opened.

use std::collections::BTreeMap;
use std::fs;
use std::net::IpAddr;
use std::path::Path;

use serde_json::Value;

/// Declared schema of the sidecar.
pub const SCHEMA: &str = "harpe-providers/v1";
/// Adds the optional `roles` map. v1 remains valid with no roles.
pub const SCHEMA_V2: &str = "harpe-providers/v2";
pub const FILE_NAME: &str = "providers.json";
/// Row width from which the endpoint fits in the detail line.
pub const WIDE_WIDTH: usize = 76;

/// Local inference kinds this build knows by name. Anything else is shown as
/// `desconocido`; the raw token is never repeated.
const KNOWN_KINDS: &[&str] = &[
    "ollama",
    "llamacpp",
    "llama.cpp",
    "vllm",
    "lmstudio",
    "localai",
    "koboldcpp",
    "text-generation-webui",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    pub kind: String,
    pub model: String,
    pub endpoint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Loopback,
    Lan,
    Remote,
    Hostname,
    Unusable,
    NoEndpoint,
}

impl Class {
    pub fn label(self) -> &'static str {
        match self {
            Self::Loopback => "loopback",
            Self::Lan => "lan",
            Self::Remote => "remoto",
            Self::Hostname => "hostname sin resolver",
            Self::Unusable => "no utilizable",
            Self::NoEndpoint => "sin endpoint",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Declared {
        declaration: Declaration,
        class: Class,
    },
    Undeclared,
    Invalid {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum EntryState {
    Declared(Declaration),
    Invalid(&'static str),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Providers {
    default: Option<EntryState>,
    panels: BTreeMap<String, EntryState>,
    roles: Roles,
}

/// Optional role declarations. `reviewer` never falls back to the default: a
/// reviewer with the worker's voice is not an independent reviewer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Roles {
    worker: Option<EntryState>,
    reviewer: Option<EntryState>,
}

impl Providers {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Every valid declaration, in file order: default, panels, roles. Used by
    /// the loopback detection to find declared endpoints.
    pub fn declarations(&self) -> Vec<&Declaration> {
        let mut out = Vec::new();
        if let Some(EntryState::Declared(declaration)) = &self.default {
            out.push(declaration);
        }
        for state in self.panels.values() {
            if let EntryState::Declared(declaration) = state {
                out.push(declaration);
            }
        }
        for state in [&self.roles.worker, &self.roles.reviewer]
            .into_iter()
            .flatten()
        {
            if let EntryState::Declared(declaration) = state {
                out.push(declaration);
            }
        }
        out
    }

    /// Resolve one panel. A full id wins over an id8; a single id8 inherits its
    /// entry state (valid or invalid). Two id8 keys are ambiguous: a valid
    /// default wins, otherwise the panel is invalid.
    pub fn status(&self, id: &str) -> Status {
        self.panel(id).unwrap_or_else(|| {
            self.default
                .as_ref()
                .map_or(Status::Undeclared, EntryState::status)
        })
    }

    /// Worker resolution: panel → `roles.worker` → default → `sin declarar`.
    pub fn worker(&self, id: &str) -> Status {
        self.panel(id)
            .or_else(|| self.roles.worker.as_ref().map(EntryState::status))
            .or_else(|| self.default.as_ref().map(EntryState::status))
            .unwrap_or(Status::Undeclared)
    }

    /// Reviewer resolution: only `roles.reviewer`; no default fallback.
    pub fn reviewer(&self) -> Status {
        self.roles
            .reviewer
            .as_ref()
            .map_or(Status::Undeclared, EntryState::status)
    }

    /// Whether a declared role exists and is usable. Bots use this instead of
    /// resolving a panel, so an invalid entry is not accepted as a provider.
    pub fn has_role(&self, role: &str) -> bool {
        let entry = match role {
            "worker" => self.roles.worker.as_ref(),
            "reviewer" => self.roles.reviewer.as_ref(),
            _ => None,
        };
        matches!(entry.map(EntryState::status), Some(Status::Declared { .. }))
    }

    /// One role for routing. The worker keeps the panel precedence.
    pub fn role(&self, role: crate::routing::Role, id: &str) -> Status {
        match role {
            crate::routing::Role::Worker => self.worker(id),
            crate::routing::Role::Reviewer => self.reviewer(),
        }
    }

    fn panel(&self, id: &str) -> Option<Status> {
        if let Some(state) = self.panels.get(id) {
            return Some(state.status());
        }
        let id8: String = id.chars().take(8).collect::<String>().to_ascii_lowercase();
        let matches: Vec<&EntryState> = self
            .panels
            .iter()
            .filter(|(key, _)| is_id8(key) && key.to_ascii_lowercase() == id8)
            .map(|(_, state)| state)
            .collect();
        if matches.len() == 1 {
            return Some(matches[0].status());
        }
        if matches.len() > 1 {
            return Some(match self.default.as_ref() {
                Some(EntryState::Declared(declaration)) => declared(declaration),
                _ => Status::Invalid {
                    reason: "id8 ambiguo".to_owned(),
                },
            });
        }
        None
    }
}

impl EntryState {
    fn status(&self) -> Status {
        match self {
            Self::Declared(declaration) => declared(declaration),
            Self::Invalid(reason) => Status::Invalid {
                reason: (*reason).to_owned(),
            },
        }
    }
}

fn declared(declaration: &Declaration) -> Status {
    Status::Declared {
        declaration: declaration.clone(),
        class: classify(declaration.endpoint.as_deref()),
    }
}

fn is_id8(key: &str) -> bool {
    key.chars().count() == 8 && key.chars().all(|ch| ch.is_ascii_hexdigit())
}

fn parse_entry(value: &Value) -> EntryState {
    let Some(object) = value.as_object() else {
        return EntryState::Invalid("campo no permitido");
    };
    // An unknown field is rejected before looking at secrets, so `label`,
    // `api_key` and `token` all get the same non-echoing reason.
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "kind" | "model" | "endpoint"))
    {
        return EntryState::Invalid("campo no permitido");
    }
    // A secret inside an allowed field invalidates only this entry. The value
    // is never echoed in the reason.
    if harpe_memory::contains_secret(&value.to_string()) {
        return EntryState::Invalid("parece un secreto");
    }
    let Some(kind) = object.get("kind").and_then(Value::as_str) else {
        return EntryState::Invalid("kind vacío");
    };
    let kind = kind.trim().to_ascii_lowercase();
    if kind.is_empty() {
        return EntryState::Invalid("kind vacío");
    }
    let Some(model) = object.get("model").and_then(Value::as_str) else {
        return EntryState::Invalid("modelo vacío");
    };
    let model = model.trim().to_owned();
    if model.is_empty() {
        return EntryState::Invalid("modelo vacío");
    }
    let endpoint = match object.get("endpoint") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => {
            let text = text.trim();
            if text.is_empty() {
                None
            } else if !valid_endpoint(text) {
                return EntryState::Invalid("endpoint inválido");
            } else {
                Some(text.to_owned())
            }
        }
        Some(_) => return EntryState::Invalid("endpoint inválido"),
    };
    EntryState::Declared(Declaration {
        kind,
        model,
        endpoint,
    })
}

/// A compact lexical check. It rejects a foreign scheme, whitespace, an empty
/// host and an unbalanced IPv6 bracket; it never resolves a name.
fn valid_endpoint(raw: &str) -> bool {
    if raw.chars().any(char::is_whitespace) {
        return false;
    }
    let rest = match raw.split_once("://") {
        Some((scheme, rest)) => {
            let scheme = scheme.to_ascii_lowercase();
            if scheme != "http" && scheme != "https" {
                return false;
            }
            rest
        }
        None => raw,
    };
    let authority = rest.split('/').next().unwrap_or(rest);
    if authority.is_empty() {
        return false;
    }
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        let Some((host, _)) = stripped.split_once(']') else {
            return false;
        };
        host
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => {
                if host.is_empty() || port.is_empty() {
                    return false;
                }
                host
            }
            None => authority,
        }
    };
    !host.is_empty()
}

/// Read the sidecar. A missing file is an empty declaration set; a broken file
/// or another schema is `json`/`schema`. Each entry keeps its own valid or
/// invalid state.
pub fn load(root: &Path) -> Result<Providers, String> {
    let path = root.join(FILE_NAME);
    let raw = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Providers::empty()),
        Err(_) => return Err("json".to_owned()),
    };
    Providers::parse_text(&raw)
}

impl Providers {
    /// Parse and validate the sidecar text without touching the filesystem.
    pub fn parse_text(raw: &str) -> Result<Providers, String> {
        let value: Value = serde_json::from_str(raw).map_err(|_| "json".to_owned())?;
        let object = value.as_object().ok_or_else(|| "json".to_owned())?;
        let schema = object.get("schema").and_then(Value::as_str);
        let v2 = match schema {
            Some(SCHEMA) => false,
            Some(SCHEMA_V2) => true,
            _ => return Err("schema".to_owned()),
        };
        if object.keys().any(|key| match key.as_str() {
            "schema" | "default" | "panels" => false,
            "roles" => !v2,
            _ => true,
        }) {
            return Err("json".to_owned());
        }
        let default = object.get("default").map(parse_entry);
        let mut panels = BTreeMap::new();
        if let Some(value) = object.get("panels") {
            let map = value.as_object().ok_or_else(|| "json".to_owned())?;
            for (key, entry) in map {
                if key.trim().is_empty() {
                    continue;
                }
                panels.insert(key.clone(), parse_entry(entry));
            }
        }
        let mut roles = Roles::default();
        if let Some(value) = object.get("roles") {
            let map = value.as_object().ok_or_else(|| "json".to_owned())?;
            roles.worker = map.get("worker").map(parse_entry);
            roles.reviewer = map.get("reviewer").map(parse_entry);
        }
        Ok(Providers {
            default,
            panels,
            roles,
        })
    }
}

/// Status for a panel when the file itself may have failed to load.
pub fn status_of(loaded: &Result<Providers, String>, id: &str) -> Status {
    match loaded {
        Ok(providers) => providers.status(id),
        Err(reason) => Status::Invalid {
            reason: reason.clone(),
        },
    }
}

/// Purely local classification: no DNS, no socket, no proxy.
pub fn classify(endpoint: Option<&str>) -> Class {
    let Some(raw) = endpoint else {
        return Class::NoEndpoint;
    };
    let rest = raw.split_once("://").map_or(raw, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or(rest).trim();
    if authority.is_empty() {
        return Class::NoEndpoint;
    }
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        stripped.split(']').next().unwrap_or(stripped)
    } else if authority.matches(':').count() > 1 {
        // Unbracketed IPv6 literal; a host:port authority has only one colon.
        authority
    } else {
        authority
            .rsplit_once(':')
            .map_or(authority, |(host, _)| host)
    };
    let host = host.to_ascii_lowercase();
    if host == "localhost" {
        return Class::Loopback;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if ip.is_unspecified() {
            return Class::Unusable;
        }
        if ip.is_loopback() {
            return Class::Loopback;
        }
        if is_link_local(ip) || is_private(ip) {
            return Class::Lan;
        }
        return Class::Remote;
    }
    if host.ends_with(".local") || host.ends_with(".lan") {
        Class::Lan
    } else {
        Class::Hostname
    }
}

fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private(),
        IpAddr::V6(ip) => (ip.segments()[0] & 0xfe00) == 0xfc00,
    }
}

fn is_link_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_unicast_link_local(),
    }
}

fn has_scheme(endpoint: &str) -> bool {
    endpoint.contains("://")
}

pub fn kind_label(kind: &str) -> &str {
    if KNOWN_KINDS.contains(&kind) {
        kind
    } else {
        "desconocido"
    }
}

fn clip(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let mut clipped: String = text.chars().take(width).collect();
    if text.chars().count() > width {
        clipped.pop();
        clipped.push('…');
    }
    clipped
}

/// Detail line for `e`. Narrow widths omit the endpoint; the word `declarado`
/// and the class are never cut, the model is shortened first.
pub fn line(status: &Status, width: usize) -> String {
    match status {
        Status::Undeclared => "proveedor: sin declarar".to_owned(),
        Status::Invalid { reason } => {
            let prefix = "proveedor inválido: ";
            let room = width.saturating_sub(prefix.chars().count());
            format!("{prefix}{}", clip(reason, room))
        }
        Status::Declared { declaration, class } => {
            let kind = kind_label(&declaration.kind);
            let prefix = format!("proveedor: {kind}/");
            let endpoint = declaration
                .endpoint
                .as_deref()
                .filter(|_| width >= WIDE_WIDTH);
            let suffix = endpoint.map_or_else(
                || format!(" · {} · declarado", class.label()),
                |endpoint| format!(" · {} ({endpoint}) · declarado", class.label()),
            );
            let room = width.saturating_sub(prefix.chars().count() + suffix.chars().count());
            format!("{prefix}{}{suffix}", clip(&declaration.model, room))
        }
    }
}

/// Capability value for `K`: full endpoint, with an explicit `sin scheme` note
/// so the original is not silently rewritten.
pub fn value(status: &Status) -> String {
    match status {
        Status::Undeclared => "sin declarar".to_owned(),
        Status::Invalid { reason } => format!("inválido: {reason}"),
        Status::Declared { declaration, class } => {
            let kind = kind_label(&declaration.kind);
            match &declaration.endpoint {
                Some(endpoint) => {
                    let scheme = if has_scheme(endpoint) {
                        ""
                    } else {
                        " (sin scheme)"
                    };
                    format!(
                        "{kind}/{} · {endpoint}{scheme} · {}",
                        declaration.model,
                        class.label()
                    )
                }
                None => format!("{kind}/{} · {}", declaration.model, class.label()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let path = std::env::temp_dir().join(format!("harpe-providers-{label}-{nanos}"));
            fs::create_dir_all(&path).expect("temp");
            Self { path }
        }

        fn write(&self, body: &str) {
            fs::write(self.path.join(FILE_NAME), body).expect("providers");
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn declaration(kind: &str, model: &str, endpoint: Option<&str>) -> Declaration {
        Declaration {
            kind: kind.to_owned(),
            model: model.to_owned(),
            endpoint: endpoint.map(str::to_owned),
        }
    }

    fn invalid(status: &Status) -> Option<&str> {
        match status {
            Status::Invalid { reason } => Some(reason),
            _ => None,
        }
    }

    #[test]
    fn schema_defaults_and_panels_resolve_in_order() {
        let dir = TempDir::new("schema");
        dir.write(
            r#"{
                "schema": "harpe-providers/v1",
                "default": {"kind":"ollama","model":"qwen","endpoint":"127.0.0.1:11434"},
                "panels": {
                    "3f9a1c02": {"kind":"vllm","model":"coder","endpoint":"http://10.0.0.9:8000"},
                    "abcdef01-aaaa-bbbb": {"kind":"lmstudio","model":"local"}
                }
            }"#,
        );
        let providers = load(&dir.path).expect("load");
        assert!(matches!(
            providers.status("3f9a1c02-xxxx"),
            Status::Declared {
                declaration: Declaration { ref kind, .. },
                ..
            } if kind == "vllm"
        ));
        assert!(matches!(
            providers.status("abcdef01-aaaa-bbbb"),
            Status::Declared {
                declaration: Declaration { ref kind, .. },
                ..
            } if kind == "lmstudio"
        ));
        assert!(matches!(
            providers.status("ffffffff-0000"),
            Status::Declared {
                declaration: Declaration { ref kind, .. },
                ..
            } if kind == "ollama"
        ));

        // The old key is no longer part of the root.
        dir.write(r#"{"schema":"harpe-providers/v1","overrides":{}}"#);
        assert_eq!(load(&dir.path), Err("json".to_owned()));
        dir.write(r#"{"schema":"harpe-providers/v3","panels":{}}"#);
        assert_eq!(load(&dir.path), Err("schema".to_owned()));
        // v1 does not declare `roles`; only v2 accepts it.
        dir.write(r#"{"schema":"harpe-providers/v1","roles":{}}"#);
        assert_eq!(load(&dir.path), Err("json".to_owned()));
        dir.write("{");
        assert_eq!(load(&dir.path), Err("json".to_owned()));
    }

    #[test]
    fn v2_roles_resolve_worker_and_reviewer_without_a_reviewer_fallback() {
        let dir = TempDir::new("roles");
        dir.write(
            r#"{
                "schema": "harpe-providers/v2",
                "default": {"kind":"ollama","model":"base"},
                "panels": {"aaaaaaaa": {"kind":"lmstudio","model":"panel"}},
                "roles": {
                    "worker": {"kind":"llamacpp","model":"worker"},
                    "reviewer": {"kind":"vllm","model":"reviewer","endpoint":"10.0.0.4:8000"}
                }
            }"#,
        );
        let providers = load(&dir.path).expect("v2 loads");
        assert!(matches!(
            providers.worker("aaaaaaaa"),
            Status::Declared {
                declaration: Declaration { ref model, .. },
                ..
            } if model == "panel"
        ));
        assert!(matches!(
            providers.worker("bbbbbbbb"),
            Status::Declared {
                declaration: Declaration { ref model, .. },
                ..
            } if model == "worker"
        ));
        assert!(matches!(
            providers.reviewer(),
            Status::Declared {
                declaration: Declaration { ref model, .. },
                ..
            } if model == "reviewer"
        ));

        // Without roles.reviewer the default is not used as a reviewer.
        dir.write(r#"{"schema":"harpe-providers/v2","default":{"kind":"ollama","model":"base"}}"#);
        let providers = load(&dir.path).expect("v2 without roles loads");
        assert_eq!(providers.reviewer(), Status::Undeclared);
        assert!(matches!(
            providers.worker("anything"),
            Status::Declared { .. }
        ));

        // An invalid role only invalidates that entry; the file still loads.
        dir.write(
            r#"{
                "schema": "harpe-providers/v2",
                "roles": {
                    "worker": {"kind":"ollama","model":""},
                    "reviewer": {"kind":"vllm","model":"ok"}
                }
            }"#,
        );
        let providers = load(&dir.path).expect("invalid role keeps the file");
        assert_eq!(invalid(&providers.worker("anything")), Some("modelo vacío"));
        assert!(matches!(providers.reviewer(), Status::Declared { .. }));
    }

    #[test]
    fn every_entry_keeps_its_own_valid_or_invalid_state() {
        let dir = TempDir::new("entries");
        dir.write(
            r#"{
                "schema": "harpe-providers/v1",
                "default": {"kind":"ollama","model":"base"},
                "panels": {
                    "aaaaaaaa": {"kind":"ollama","model":"ok"},
                    "bbbbbbbb": {"kind":"ollama","model":"x","label":"raro"},
                    "cccccccc": {"kind":"ollama","model":"x","api_key":"plain"},
                    "dddddddd": {"kind":"ollama","model":"sk-super-secret"},
                    "eeeeeeee": {"kind":"","model":"x"},
                    "ffffffff": {"kind":"ollama","model":""},
                    "11111111": {"kind":"ollama","model":"x","endpoint":"ftp://host"},
                    "22222222": {"kind":"ollama","model":"x","endpoint":"http://bad host"}
                }
            }"#,
        );
        let providers = load(&dir.path).expect("load");
        assert!(matches!(
            providers.status("aaaaaaaa"),
            Status::Declared { .. }
        ));
        let reasons = [
            ("bbbbbbbb", "campo no permitido"),
            ("cccccccc", "campo no permitido"),
            ("dddddddd", "parece un secreto"),
            ("eeeeeeee", "kind vacío"),
            ("ffffffff", "modelo vacío"),
            ("11111111", "endpoint inválido"),
            ("22222222", "endpoint inválido"),
        ];
        for (id, reason) in reasons {
            assert_eq!(invalid(&providers.status(id)), Some(reason), "{id}");
        }
        // A valid override survives an invalid default, and vice versa.
        dir.write(
            r#"{
                "schema": "harpe-providers/v1",
                "default": {"kind":"ollama","model":"","endpoint":"ftp://bad"},
                "panels": {"aaaaaaaa": {"kind":"ollama","model":"ok"}}
            }"#,
        );
        let providers = load(&dir.path).expect("load");
        assert!(matches!(
            providers.status("aaaaaaaa"),
            Status::Declared { .. }
        ));
        assert_eq!(invalid(&providers.status("bbbbbbbb")), Some("modelo vacío"));
    }

    #[test]
    fn full_ids_win_and_ambiguous_id8_falls_back_to_the_default() {
        let dir = TempDir::new("ambiguous");
        dir.write(
            r#"{
                "schema": "harpe-providers/v1",
                "default": {"kind":"ollama","model":"base"},
                "panels": {
                    "3F9A1C02": {"kind":"vllm","model":"upper"},
                    "3f9a1c02": {"kind":"vllm","model":"lower"},
                    "3f9a1c02-aaaa": {"kind":"lmstudio","model":"exact"}
                }
            }"#,
        );
        let providers = load(&dir.path).expect("load");
        assert!(matches!(
            providers.status("3f9a1c02-aaaa"),
            Status::Declared {
                declaration: Declaration { ref model, .. },
                ..
            } if model == "exact"
        ));
        assert!(matches!(
            providers.status("3f9a1c02-rest"),
            Status::Declared {
                declaration: Declaration { ref model, .. },
                ..
            } if model == "base"
        ));

        dir.write(
            r#"{
                "schema": "harpe-providers/v1",
                "panels": {
                    "3F9A1C02": {"kind":"vllm","model":"upper"},
                    "3f9a1c02": {"kind":"vllm","model":"lower"}
                }
            }"#,
        );
        let providers = load(&dir.path).expect("load");
        assert_eq!(
            invalid(&providers.status("3f9a1c02-rest")),
            Some("id8 ambiguo")
        );
    }

    #[test]
    fn classification_covers_unusable_link_local_and_hostnames() {
        assert_eq!(classify(Some("127.0.0.1:11434")), Class::Loopback);
        assert_eq!(classify(Some("http://127.1.2.3:11434/v1")), Class::Loopback);
        assert_eq!(classify(Some("localhost:8080")), Class::Loopback);
        assert_eq!(classify(Some("[::1]:11434")), Class::Loopback);
        assert_eq!(classify(Some("10.0.0.9")), Class::Lan);
        assert_eq!(classify(Some("172.16.1.2")), Class::Lan);
        assert_eq!(classify(Some("192.168.1.5:8000")), Class::Lan);
        assert_eq!(classify(Some("169.254.1.1")), Class::Lan);
        assert_eq!(classify(Some("fe80::1")), Class::Lan);
        assert_eq!(classify(Some("studio.local:1234")), Class::Lan);
        assert_eq!(classify(Some("caja.lan")), Class::Lan);
        assert_eq!(classify(Some("0.0.0.0:11434")), Class::Unusable);
        assert_eq!(classify(Some("::")), Class::Unusable);
        assert_eq!(classify(Some("[::]:11434")), Class::Unusable);
        assert_eq!(classify(Some("8.8.8.8")), Class::Remote);
        assert_eq!(classify(Some("example.com:443")), Class::Hostname);
        assert_eq!(classify(Some("http://example.com/v1")), Class::Hostname);
        assert_eq!(classify(Some("127.0.0.1:11434/v1")), Class::Loopback);
        assert_eq!(classify(None), Class::NoEndpoint);
        assert_eq!(classify(Some("")), Class::NoEndpoint);
    }

    #[test]
    fn missing_and_invalid_files_have_the_declared_errors() {
        let dir = TempDir::new("missing");
        let providers = load(&dir.path).expect("missing is empty");
        assert_eq!(providers.status("anything"), Status::Undeclared);
        assert_eq!(line(&Status::Undeclared, 60), "proveedor: sin declarar");

        let invalid_status = status_of(&Err("json".to_owned()), "anything");
        assert_eq!(line(&invalid_status, 60), "proveedor inválido: json");
        let invalid_status = status_of(&Err("schema".to_owned()), "anything");
        assert_eq!(line(&invalid_status, 60), "proveedor inválido: schema");
    }

    #[test]
    fn lines_fit_the_two_widths_and_keep_declarado() {
        let model = declaration("ollama", "qwen2.5-coder", Some("127.0.0.1:11434"));
        let wide = Status::Declared {
            class: classify(model.endpoint.as_deref()),
            declaration: model,
        };
        let wide_text = line(&wide, 76);
        assert!(
            wide_text.contains("loopback (127.0.0.1:11434)"),
            "{wide_text}"
        );
        assert!(wide_text.ends_with("declarado"), "{wide_text}");
        assert!(wide_text.chars().count() <= 76, "{wide_text}");

        let narrow_text = line(&wide, 60);
        assert!(!narrow_text.contains("127.0.0.1"), "{narrow_text}");
        assert!(narrow_text.ends_with("declarado"), "{narrow_text}");
        assert!(narrow_text.chars().count() <= 60, "{narrow_text}");

        let unknown = Status::Declared {
            declaration: declaration("mi-motor", "qwen", None),
            class: Class::NoEndpoint,
        };
        let text = line(&unknown, 60);
        assert!(text.contains("desconocido/qwen"), "{text}");
        assert!(!text.contains("mi-motor"), "{text}");

        let long = Status::Declared {
            declaration: declaration("ollama", &"x".repeat(80), Some("example.com:443")),
            class: Class::Hostname,
        };
        let text = line(&long, 76);
        assert!(text.ends_with("declarado"), "{text}");
        assert!(text.chars().count() <= 76, "{text}");

        let invalid = Status::Invalid {
            reason: "endpoint inválido".to_owned(),
        };
        let text = line(&invalid, 30);
        assert!(text.starts_with("proveedor inválido:"), "{text}");
        assert!(text.chars().count() <= 30, "{text}");
    }

    #[test]
    fn capability_values_keep_the_full_endpoint_and_note_a_missing_scheme() {
        let status = Status::Declared {
            declaration: declaration("ollama", "qwen2.5-coder", Some("127.0.0.1:11434")),
            class: Class::Loopback,
        };
        let text = value(&status);
        assert!(text.contains("ollama/qwen2.5-coder"), "{text}");
        assert!(text.contains("127.0.0.1:11434"), "{text}");
        assert!(text.contains("(sin scheme)"), "{text}");
        assert!(text.contains("loopback"), "{text}");

        let undeclared = Status::Undeclared;
        assert_eq!(value(&undeclared), "sin declarar");
        let invalid = Status::Invalid {
            reason: "schema".to_owned(),
        };
        assert_eq!(value(&invalid), "inválido: schema");
    }
}

//! Detect local model runtimes on loopback: Ollama, LM Studio and llama.cpp.
//!
//! Read-only: only `providers.json` is read and only loopback endpoints are
//! probed. Each probe is a minimal HTTP/1.1 GET over `TcpStream` with its own
//! 1 s deadline and a 64 KiB cap; nothing is downloaded, no model is run and no
//! file is written. A LAN or remote endpoint from `providers.json` is ignored
//! outright (it is never connected to).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

use crate::providers;

/// Declared schema of the JSON report.
pub const SCHEMA: &str = "harpe-providers-detect/v1";
/// Per-endpoint deadline, used for connect, write and each read.
pub const TIMEOUT: Duration = Duration::from_secs(1);
/// Cap for one HTTP response. A bigger body is an error, not a read.
pub const MAX_BODY: usize = 64 * 1024;
/// Models kept per runtime, and characters kept per model name.
pub const MAX_MODELS: usize = 50;
pub const MAX_MODEL_CHARS: usize = 200;
/// Longest error string kept in the report.
pub const MAX_ERROR_CHARS: usize = 120;
/// Models shown on the text line before the ellipsis.
const TEXT_MODELS: usize = 3;

/// Loopback endpoints probed even with no `providers.json`.
pub const DEFAULTS: [(&str, &str); 3] = [
    ("ollama", "127.0.0.1:11434"),
    ("lmstudio", "127.0.0.1:1234"),
    ("llamacpp", "127.0.0.1:8080"),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuntimeReport {
    /// `ollama`, `lmstudio`, `llamacpp` or `desconocido`.
    pub runtime: String,
    pub endpoint: String,
    pub reachable: bool,
    pub models: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub schema: &'static str,
    pub runtimes: Vec<RuntimeReport>,
}

impl Report {
    /// Text mode: one line per reachable runtime, or the empty notice.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for runtime in self.runtimes.iter().filter(|runtime| runtime.reachable) {
            out.push_str(&text_line(runtime));
            out.push('\n');
        }
        if out.is_empty() {
            out.push_str("sin runtimes locales\n");
        }
        out
    }
}

/// Lines for `K`: up to three reachable runtimes, in report order. Truncated
/// to `width` with a final `.` (same one-line rule as `declaration_lines`).
pub fn capability_lines(report: &Report, width: usize) -> Vec<String> {
    let reachable: Vec<&RuntimeReport> = report
        .runtimes
        .iter()
        .filter(|runtime| runtime.reachable)
        .take(3)
        .collect();
    if reachable.is_empty() {
        return vec!["local: sin runtimes".to_owned()];
    }
    reachable
        .into_iter()
        .map(|runtime| {
            let plural = if runtime.models.len() == 1 {
                "modelo"
            } else {
                "modelos"
            };
            fit_line(
                &format!(
                    "local: {} {} · {} {plural}",
                    runtime.runtime,
                    runtime.endpoint,
                    runtime.models.len()
                ),
                width,
            )
        })
        .collect()
}

/// Never wider than `width`; a cut line ends with a period, never `…` here,
/// because the panel already uses `.` as its own end marker.
fn fit_line(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(width - 1).collect();
    clipped.push('.');
    clipped
}

/// Reads `providers.json` (if any) and probes every loopback target.
///
/// The only error is a declared but invalid `providers.json`; an unreachable
/// endpoint is data (`reachable: false` with `error`), not a failure.
pub fn detect(root: &Path) -> Result<Report, String> {
    let declared = providers::load(root).map_err(|reason| match reason.as_str() {
        "schema" => format!(
            "{}/{} declara un schema distinto de {} o {}",
            root.display(),
            providers::FILE_NAME,
            providers::SCHEMA,
            providers::SCHEMA_V2
        ),
        _ => format!(
            "{}/{} no es JSON válido",
            root.display(),
            providers::FILE_NAME
        ),
    })?;
    let mut runtimes: Vec<RuntimeReport> = targets(&declared)
        .into_iter()
        .map(|target| probe(&target))
        .collect();
    runtimes.sort_by(|left, right| {
        (&left.runtime, &left.endpoint).cmp(&(&right.runtime, &right.endpoint))
    });
    Ok(Report {
        schema: SCHEMA,
        runtimes,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    /// Declared runtime when the sidecar names one of the three; otherwise the
    /// response shape (and the port) decides.
    runtime: Option<String>,
    host: String,
    port: u16,
    endpoint: String,
}

/// Defaults first, then loopback endpoints from `providers.json`, deduplicated
/// by `(host, port)`. A declaration naming a known runtime overrides the
/// default guess for that same endpoint.
fn targets(declared: &providers::Providers) -> Vec<Target> {
    let mut out: Vec<Target> = Vec::new();
    let mut index: BTreeMap<(String, u16), usize> = BTreeMap::new();
    for (runtime, endpoint) in DEFAULTS {
        let Some((host, port)) = split_endpoint(endpoint) else {
            continue;
        };
        index.insert((host.clone(), port), out.len());
        out.push(Target {
            runtime: Some(runtime.to_owned()),
            host,
            port,
            endpoint: endpoint.to_owned(),
        });
    }
    for declaration in declared.declarations() {
        let Some(raw) = declaration.endpoint.as_deref() else {
            continue;
        };
        if providers::classify(Some(raw)) != providers::Class::Loopback {
            continue;
        }
        let Some((host, port)) = split_endpoint(raw) else {
            continue;
        };
        let runtime = known_runtime(&declaration.kind);
        match index.get(&(host.clone(), port)) {
            Some(&at) => {
                if runtime.is_some() {
                    out[at].runtime = runtime;
                }
            }
            None => {
                let endpoint = display_endpoint(&host, port);
                index.insert((host.clone(), port), out.len());
                out.push(Target {
                    runtime,
                    host,
                    port,
                    endpoint,
                });
            }
        }
    }
    out
}

fn known_runtime(kind: &str) -> Option<String> {
    match kind.to_ascii_lowercase().as_str() {
        "ollama" => Some("ollama".to_owned()),
        "lmstudio" => Some("lmstudio".to_owned()),
        "llamacpp" | "llama.cpp" => Some("llamacpp".to_owned()),
        _ => None,
    }
}

fn default_runtime(port: u16) -> Option<&'static str> {
    match port {
        11434 => Some("ollama"),
        1234 => Some("lmstudio"),
        8080 => Some("llamacpp"),
        _ => None,
    }
}

/// `scheme://host:port/path` to `(host, port)`; the default port is 80.
fn split_endpoint(raw: &str) -> Option<(String, u16)> {
    let rest = raw.split_once("://").map_or(raw, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or(rest).trim();
    if authority.is_empty() {
        return None;
    }
    if let Some(stripped) = authority.strip_prefix('[') {
        let (host, after) = stripped.split_once(']')?;
        let port = after
            .strip_prefix(':')
            .map_or(Some(80), |port| port.parse().ok())?;
        return Some((host.to_owned(), port));
    }
    if authority.matches(':').count() == 1 {
        let (host, port) = authority.rsplit_once(':')?;
        return port.parse().ok().map(|port| (host.to_owned(), port));
    }
    // No port, or an unbracketed IPv6 literal.
    Some((authority.to_owned(), 80))
}

fn display_endpoint(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Runtime from the response shape. The declared kind and the port are only
/// fallbacks for an OpenAI-compatible answer; an unknown shape is always
/// `desconocido`, never the declared kind or the default port.
fn runtime_for(shape: &Shape, declared: Option<&str>, port: u16) -> String {
    match shape {
        Shape::Ollama(_) => "ollama".to_owned(),
        Shape::OpenAi(_) => declared
            .map(str::to_owned)
            .or_else(|| default_runtime(port).map(str::to_owned))
            .unwrap_or_else(|| "desconocido".to_owned()),
        Shape::Unknown => "desconocido".to_owned(),
    }
}

fn probe(target: &Target) -> RuntimeReport {
    let declared = target.runtime.as_deref();
    match shape_of(target.host.as_str(), target.port) {
        Ok(shape) => {
            let runtime = runtime_for(&shape, declared, target.port);
            let models = match shape {
                Shape::Ollama(models) | Shape::OpenAi(models) => models,
                Shape::Unknown => Vec::new(),
            };
            RuntimeReport {
                runtime,
                endpoint: target.endpoint.clone(),
                reachable: true,
                models: clean_models(models),
                error: None,
            }
        }
        Err(error) => RuntimeReport {
            runtime: declared
                .map(str::to_owned)
                .or_else(|| default_runtime(target.port).map(str::to_owned))
                .unwrap_or_else(|| "desconocido".to_owned()),
            endpoint: target.endpoint.clone(),
            reachable: false,
            models: Vec::new(),
            error: Some(clip(&error.text(), MAX_ERROR_CHARS)),
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Shape {
    /// `models[].name` / `models[].model`.
    Ollama(Vec<String>),
    /// `data[].id`.
    OpenAi(Vec<String>),
    /// Valid JSON with a recognised 200 but no known shape.
    Unknown,
}

/// Ollama first (`/api/tags`), then the OpenAI shape (`/v1/models`). A
/// connection failure or a read timeout is terminal: the second request would
/// wait for the same dead socket.
fn shape_of(host: &str, port: u16) -> Result<Shape, Failure> {
    let mut first: Option<Failure> = None;
    let mut unknown = false;
    match fetch(host, port, "/api/tags") {
        Ok(body) => match parse_shape(&body) {
            Ok(Shape::Unknown) => unknown = true,
            Ok(shape) => return Ok(shape),
            Err(failure) => first = Some(failure),
        },
        Err(failure) => {
            if failure.terminal() {
                return Err(failure);
            }
            first = Some(failure);
        }
    }
    match fetch(host, port, "/v1/models") {
        Ok(body) => parse_shape(&body),
        Err(failure) => {
            if unknown {
                // It answered 200 on `/api/tags`, just in an unknown shape.
                return Ok(Shape::Unknown);
            }
            Err(match first {
                // A 404 on `/api/tags` is the normal case for OpenAI servers.
                Some(Failure::Status(404)) => failure,
                Some(previous) => previous,
                None => failure,
            })
        }
    }
}

fn parse_shape(body: &[u8]) -> Result<Shape, Failure> {
    let value: Value = serde_json::from_slice(body).map_err(|_| Failure::Json)?;
    if let Some(models) = value.get("models").and_then(Value::as_array) {
        let names: Vec<String> = models
            .iter()
            .filter_map(|model| {
                model
                    .get("name")
                    .or_else(|| model.get("model"))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .collect();
        if !names.is_empty() {
            return Ok(Shape::Ollama(names));
        }
    }
    if let Some(data) = value.get("data").and_then(Value::as_array) {
        let ids: Vec<String> = data
            .iter()
            .filter_map(|model| model.get("id").and_then(Value::as_str))
            .map(str::to_owned)
            .collect();
        if !ids.is_empty() {
            return Ok(Shape::OpenAi(ids));
        }
    }
    Ok(Shape::Unknown)
}

/// Replace control characters (`\n`, `\r`, `\t`, ESC, …) with a space, collapse
/// repeated spaces and trim, so a model name can never break the one-line-per-
/// runtime contract.
fn clean_name(raw: &str) -> String {
    let spaced: String = raw
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    let mut collapsed = String::with_capacity(spaced.len());
    let mut last_space = false;
    for character in spaced.chars() {
        if character == ' ' {
            if !last_space {
                collapsed.push(' ');
            }
            last_space = true;
        } else {
            collapsed.push(character);
            last_space = false;
        }
    }
    collapsed.trim().to_owned()
}

/// Sanitise, deduplicate, sort and bound the model list.
pub fn clean_models(models: Vec<String>) -> Vec<String> {
    let mut models: Vec<String> = models
        .iter()
        .map(|model| clip(&clean_name(model), MAX_MODEL_CHARS))
        .filter(|model| !model.is_empty())
        .collect();
    models.sort();
    models.dedup();
    models.truncate(MAX_MODELS);
    models
}

fn clip(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(width.saturating_sub(1)).collect();
    clipped.push('…');
    clipped
}

fn text_line(runtime: &RuntimeReport) -> String {
    let models = if runtime.models.is_empty() {
        "sin modelos".to_owned()
    } else {
        let shown: Vec<&str> = runtime
            .models
            .iter()
            .take(TEXT_MODELS)
            .map(String::as_str)
            .collect();
        let plural = if runtime.models.len() == 1 { "" } else { "s" };
        let tail = if runtime.models.len() > TEXT_MODELS {
            ", …"
        } else {
            ""
        };
        format!(
            "{} modelo{plural} · {}{tail}",
            runtime.models.len(),
            shown.join(", ")
        )
    };
    format!("{} {} · {models}", runtime.runtime, runtime.endpoint)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Failure {
    Resolve,
    Connect(String),
    Timeout,
    Closed,
    TooLarge,
    Malformed,
    Status(u16),
    Json,
    Io(String),
}

impl Failure {
    /// The socket itself is unusable, so the second path is not worth a try.
    fn terminal(&self) -> bool {
        matches!(
            self,
            Self::Resolve | Self::Connect(_) | Self::Timeout | Self::Closed
        )
    }

    fn text(&self) -> String {
        match self {
            Self::Resolve => "no se pudo resolver el host".to_owned(),
            Self::Connect(error) => format!("conexión: {error}"),
            Self::Timeout => format!("tiempo de espera agotado ({} s)", TIMEOUT.as_secs()),
            Self::Closed => "la conexión se cerró sin respuesta".to_owned(),
            Self::TooLarge => format!("respuesta mayor a {} KiB", MAX_BODY / 1024),
            Self::Malformed => "respuesta HTTP inválida".to_owned(),
            Self::Status(status) => format!("status HTTP {status}"),
            Self::Json => "la respuesta no es JSON válido".to_owned(),
            Self::Io(error) => format!("lectura: {error}"),
        }
    }
}

fn addresses(host: &str, port: u16) -> Result<Vec<SocketAddr>, Failure> {
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|_| Failure::Resolve)?
        .collect();
    if addrs.is_empty() {
        return Err(Failure::Resolve);
    }
    Ok(addrs)
}

fn connect(host: &str, port: u16, deadline: Instant) -> Result<TcpStream, Failure> {
    let mut last = Failure::Resolve;
    for addr in addresses(host, port)? {
        let wait = remaining(deadline)?;
        match TcpStream::connect_timeout(&addr, wait) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = Failure::Connect(error.to_string()),
        }
    }
    Err(last)
}

/// Time left until the request deadline; zero means the probe is over.
fn remaining(deadline: Instant) -> Result<Duration, Failure> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        Err(Failure::Timeout)
    } else {
        Ok(left)
    }
}

/// One `GET`, status checked, body bounded. The deadline is **total for the
/// request**: connect, write and every read share the same 1 s, so a server
/// dripping one byte at a time cannot keep the probe alive.
fn fetch(host: &str, port: u16, path: &str) -> Result<Vec<u8>, Failure> {
    let deadline = Instant::now() + TIMEOUT;
    let mut stream = connect(host, port, deadline)?;
    stream
        .set_write_timeout(Some(remaining(deadline)?))
        .map_err(|error| Failure::Io(error.to_string()))?;
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {}\r\nAccept: application/json\r\nConnection: close\r\n\r\n",
        display_endpoint(host, port)
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => Failure::Timeout,
            _ => Failure::Io(error.to_string()),
        })?;
    read_response(&mut stream, deadline)
}

fn read_response(stream: &mut TcpStream, deadline: Instant) -> Result<Vec<u8>, Failure> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        // Each read waits at most what is left; the deadline is rechecked after
        // every timeout instead of restarting the clock.
        let wait = remaining(deadline)?.max(Duration::from_millis(1));
        stream
            .set_read_timeout(Some(wait))
            .map_err(|error| Failure::Io(error.to_string()))?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                buffer.extend_from_slice(&chunk[..read]);
                if buffer.len() > MAX_BODY {
                    return Err(Failure::TooLarge);
                }
                if response_complete(&buffer) {
                    break;
                }
            }
            Err(error) => match error.kind() {
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
                    if Instant::now() >= deadline {
                        return Err(Failure::Timeout);
                    }
                }
                _ => return Err(Failure::Io(error.to_string())),
            },
        }
    }
    if buffer.is_empty() {
        return Err(Failure::Closed);
    }
    complete_response(&buffer)
}

/// True when the headers are in and the body is already complete.
fn response_complete(raw: &[u8]) -> bool {
    let Some(end) = header_end(raw) else {
        return false;
    };
    let headers = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
    let body = &raw[end..];
    if headers.contains("transfer-encoding: chunked") {
        return body.ends_with(b"0\r\n\r\n");
    }
    if let Some(length) = content_length(&headers) {
        return body.len() >= length;
    }
    false
}

fn header_end(raw: &[u8]) -> Option<usize> {
    raw.windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|at| at + 4)
}

fn content_length(headers: &str) -> Option<usize> {
    headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.trim() == "content-length" {
            value.trim().parse().ok()
        } else {
            None
        }
    })
}

/// Splits headers and body, checks the status and de-chunks if needed.
fn complete_response(raw: &[u8]) -> Result<Vec<u8>, Failure> {
    let end = header_end(raw).ok_or(Failure::Malformed)?;
    let headers = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
    let status = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or(Failure::Malformed)?;
    if status != 200 {
        return Err(Failure::Status(status));
    }
    let body = &raw[end..];
    if headers.contains("transfer-encoding: chunked") {
        return dechunk(body);
    }
    if let Some(length) = content_length(&headers) {
        if body.len() < length {
            return Err(Failure::Closed);
        }
        return Ok(body[..length].to_vec());
    }
    Ok(body.to_vec())
}

fn dechunk(body: &[u8]) -> Result<Vec<u8>, Failure> {
    let mut out = Vec::new();
    let mut rest = body;
    loop {
        let Some(line_end) = rest.windows(2).position(|window| window == b"\r\n") else {
            return Err(Failure::Malformed);
        };
        let size_text = String::from_utf8_lossy(&rest[..line_end]);
        let size = usize::from_str_radix(size_text.trim(), 16).map_err(|_| Failure::Malformed)?;
        rest = &rest[line_end + 2..];
        if size == 0 {
            return Ok(out);
        }
        if rest.len() < size {
            return Err(Failure::Closed);
        }
        out.extend_from_slice(&rest[..size]);
        if out.len() > MAX_BODY {
            return Err(Failure::TooLarge);
        }
        rest = rest.get(size..).unwrap_or_default();
        rest = rest.strip_prefix(b"\r\n").unwrap_or(rest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn providers_detect_ignores_non_loopback_declarations() {
        let raw = r#"{
            "schema": "harpe-providers/v2",
            "default": {"kind": "ollama", "model": "a", "endpoint": "192.168.1.50:11434"},
            "panels": {
                "b": {"kind": "lmstudio", "model": "b", "endpoint": "http://127.0.0.1:4321/v1"},
                "c": {"kind": "llamacpp", "model": "c", "endpoint": "127.0.0.1:4321"},
                "d": {"kind": "vllm", "model": "d", "endpoint": "localhost:5555"}
            },
            "roles": {"worker": {"kind": "ollama", "model": "w", "endpoint": "10.0.0.7:11434"}}
        }"#;
        let declared = providers::Providers::parse_text(raw).expect("sidebar");
        let endpoints: Vec<String> = targets(&declared)
            .into_iter()
            .map(|target| target.endpoint)
            .collect();
        assert!(endpoints.contains(&"127.0.0.1:11434".to_owned()));
        assert!(endpoints.contains(&"127.0.0.1:4321".to_owned()));
        assert!(endpoints.contains(&"localhost:5555".to_owned()));
        assert!(!endpoints
            .iter()
            .any(|endpoint| endpoint.contains("192.168")));
        assert!(!endpoints
            .iter()
            .any(|endpoint| endpoint.contains("10.0.0.7")));
        // Deduplicated by host and port: the declared llama.cpp wins.
        assert_eq!(
            endpoints
                .iter()
                .filter(|endpoint| endpoint.as_str() == "127.0.0.1:4321")
                .count(),
            1
        );
        let runtime = targets(&declared)
            .into_iter()
            .find(|target| target.endpoint == "127.0.0.1:4321")
            .and_then(|target| target.runtime);
        assert_eq!(runtime.as_deref(), Some("llamacpp"));
    }

    #[test]
    fn providers_detect_keeps_unknown_kinds_shape_only() {
        let raw = r#"{"schema":"harpe-providers/v1","default":{"kind":"vllm","model":"m","endpoint":"127.0.0.1:9000"}}"#;
        let declared = providers::Providers::parse_text(raw).expect("sidecar");
        let target = targets(&declared)
            .into_iter()
            .find(|target| target.endpoint == "127.0.0.1:9000")
            .expect("declared target");
        assert_eq!(target.runtime, None);
    }

    #[test]
    fn providers_detect_splits_endpoints() {
        assert_eq!(
            split_endpoint("127.0.0.1:11434"),
            Some(("127.0.0.1".to_owned(), 11434))
        );
        assert_eq!(
            split_endpoint("http://localhost:1234/v1"),
            Some(("localhost".to_owned(), 1234))
        );
        assert_eq!(
            split_endpoint("https://[::1]:8080/"),
            Some(("::1".to_owned(), 8080))
        );
        assert_eq!(split_endpoint("::1"), Some(("::1".to_owned(), 80)));
        assert_eq!(split_endpoint(""), None);
        assert_eq!(display_endpoint("::1", 80), "[::1]:80");
    }

    #[test]
    fn providers_detect_classifies_openai_ports() {
        let open = Shape::OpenAi(vec!["m".to_owned()]);
        assert_eq!(runtime_for(&open, None, 1234), "lmstudio");
        assert_eq!(runtime_for(&open, None, 8080), "llamacpp");
        assert_eq!(runtime_for(&open, None, 9999), "desconocido");
        assert_eq!(runtime_for(&open, Some("lmstudio"), 9999), "lmstudio");
        assert_eq!(
            runtime_for(&Shape::Ollama(Vec::new()), Some("llamacpp"), 1234),
            "ollama"
        );
        assert_eq!(runtime_for(&Shape::Unknown, None, 9999), "desconocido");
    }

    #[test]
    fn providers_detect_unknown_shape_is_always_desconocido() {
        // Decision 0172: an unrecognised 200 is `desconocido` even when the
        // sidecar declares a kind or the port is one of the defaults.
        assert_eq!(
            runtime_for(&Shape::Unknown, Some("ollama"), 11434),
            "desconocido"
        );
        assert_eq!(
            runtime_for(&Shape::Unknown, Some("lmstudio"), 1234),
            "desconocido"
        );
        assert_eq!(
            runtime_for(&Shape::Unknown, Some("llamacpp"), 8080),
            "desconocido"
        );
        assert_eq!(runtime_for(&Shape::Unknown, None, 11434), "desconocido");
    }

    fn runtime_report(runtime: &str, endpoint: &str, models: usize) -> RuntimeReport {
        RuntimeReport {
            runtime: runtime.to_owned(),
            endpoint: endpoint.to_owned(),
            reachable: true,
            models: (0..models).map(|index| format!("m{index}")).collect(),
            error: None,
        }
    }

    #[test]
    fn providers_detect_capability_lines_for_the_cockpit() {
        let report = Report {
            schema: SCHEMA,
            runtimes: vec![
                runtime_report("ollama", "127.0.0.1:11434", 3),
                runtime_report("lmstudio", "127.0.0.1:1234", 1),
                runtime_report("llamacpp", "127.0.0.1:8080", 0),
                runtime_report("desconocido", "127.0.0.1:9999", 0),
            ],
        };
        assert_eq!(
            capability_lines(&report, 62),
            vec![
                "local: ollama 127.0.0.1:11434 · 3 modelos".to_owned(),
                "local: lmstudio 127.0.0.1:1234 · 1 modelo".to_owned(),
                "local: llamacpp 127.0.0.1:8080 · 0 modelos".to_owned(),
            ],
            "hasta tres líneas, en orden"
        );

        let empty = Report {
            schema: SCHEMA,
            runtimes: Vec::new(),
        };
        assert_eq!(
            capability_lines(&empty, 62),
            vec!["local: sin runtimes".to_owned()]
        );

        let unreachable = Report {
            schema: SCHEMA,
            runtimes: vec![
                RuntimeReport {
                    reachable: false,
                    error: Some("status HTTP 500".to_owned()),
                    ..runtime_report("ollama", "127.0.0.1:11434", 0)
                },
                RuntimeReport {
                    reachable: false,
                    error: Some("conexión".to_owned()),
                    ..runtime_report("lmstudio", "127.0.0.1:1234", 0)
                },
            ],
        };
        assert_eq!(
            capability_lines(&unreachable, 62),
            vec!["local: sin runtimes".to_owned()]
        );
    }

    #[test]
    fn providers_detect_capability_lines_fit_the_panel() {
        let long = runtime_report(
            "desconocido",
            "127.0.0.1:65535/un/endpoint/bastante/largo/para/recortar",
            12,
        );
        for width in [60, 62] {
            let report = Report {
                schema: SCHEMA,
                runtimes: vec![long.clone(), runtime_report("ollama", "127.0.0.1:11434", 2)],
            };
            let lines = capability_lines(&report, width);
            assert_eq!(lines.len(), 2);
            for line in &lines {
                assert!(
                    line.chars().count() <= width,
                    "{width}: {line:?} ({} chars)",
                    line.chars().count()
                );
            }
            assert!(lines[0].ends_with('.'), "{:?}", lines[0]);
            assert_eq!(lines[1], "local: ollama 127.0.0.1:11434 · 2 modelos");
        }
        assert_eq!(fit_line("corto", 60), "corto");
        assert_eq!(fit_line("", 0), "");
    }

    #[test]
    fn providers_detect_cleans_control_characters_in_names() {
        let clean = clean_models(vec![
            "bad\nname".to_owned(),
            "  spaced\t\tout  ".to_owned(),
            "\u{1b}[31mred".to_owned(),
            "bad name".to_owned(),
        ]);
        assert_eq!(clean, vec!["[31mred", "bad name", "spaced out"]);
        for model in &clean {
            assert!(!model.chars().any(char::is_control), "{model:?}");
        }
        assert_eq!(clean_models(vec!["\n\t ".to_owned()]), Vec::<String>::new());
    }

    #[test]
    fn providers_detect_cleans_models() {
        let models: Vec<String> = (0..60)
            .map(|index| format!("m{index:02}"))
            .chain(std::iter::once(" m01 ".to_owned()))
            .chain(std::iter::once("   ".to_owned()))
            .collect();
        let clean = clean_models(models);
        assert_eq!(clean.len(), MAX_MODELS);
        assert_eq!(clean.first().map(String::as_str), Some("m00"));
        assert_eq!(clean[1], "m01");
        let long = clean_models(vec!["x".repeat(MAX_MODEL_CHARS + 20)]);
        assert_eq!(long[0].chars().count(), MAX_MODEL_CHARS);
    }

    #[test]
    fn providers_detect_text_lists_only_reachable() {
        let report = Report {
            schema: SCHEMA,
            runtimes: vec![
                RuntimeReport {
                    runtime: "llamacpp".to_owned(),
                    endpoint: "127.0.0.1:8080".to_owned(),
                    reachable: false,
                    models: Vec::new(),
                    error: Some("conexión: rechazada".to_owned()),
                },
                RuntimeReport {
                    runtime: "ollama".to_owned(),
                    endpoint: "127.0.0.1:11434".to_owned(),
                    reachable: true,
                    models: vec![
                        "llama3.1:8b".to_owned(),
                        "qwen2.5:7b".to_owned(),
                        "z".to_owned(),
                        "zz".to_owned(),
                    ],
                    error: None,
                },
                RuntimeReport {
                    runtime: "lmstudio".to_owned(),
                    endpoint: "127.0.0.1:1234".to_owned(),
                    reachable: true,
                    models: Vec::new(),
                    error: None,
                },
            ],
        };
        assert_eq!(
            report.text(),
            "ollama 127.0.0.1:11434 · 4 modelos · llama3.1:8b, qwen2.5:7b, z, …\n\
             lmstudio 127.0.0.1:1234 · sin modelos\n"
        );
        let empty = Report {
            schema: SCHEMA,
            runtimes: Vec::new(),
        };
        assert_eq!(empty.text(), "sin runtimes locales\n");
    }

    #[test]
    fn providers_detect_parses_shapes_and_chunks() {
        assert_eq!(
            parse_shape(br#"{"models":[{"name":"b"},{"model":"a"},{"name":7}]}"#),
            Ok(Shape::Ollama(vec!["b".to_owned(), "a".to_owned()]))
        );
        assert_eq!(
            parse_shape(br#"{"data":[{"id":"x"}]}"#),
            Ok(Shape::OpenAi(vec!["x".to_owned()]))
        );
        assert_eq!(parse_shape(br#"{"hola":1}"#), Ok(Shape::Unknown));
        assert_eq!(parse_shape(b"nope"), Err(Failure::Json));

        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n9\r\n{\"models\"\r\n2\r\n{}\r\n0\r\n\r\n";
        assert!(response_complete(chunked));
        assert_eq!(complete_response(chunked), Ok(b"{\"models\"{}".to_vec()));
    }

    #[test]
    fn providers_detect_rejects_bad_status_and_short_bodies() {
        let response = b"HTTP/1.1 500 Internal\r\nContent-Length: 0\r\n\r\n";
        assert_eq!(complete_response(response), Err(Failure::Status(500)));
        let short = b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n{\"a\":1}";
        assert_eq!(complete_response(short), Err(Failure::Closed));
        let ok = b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\n{\"a\":1}";
        assert_eq!(complete_response(ok), Ok(b"{\"a\":1}".to_vec()));
        assert_eq!(complete_response(b"nada"), Err(Failure::Malformed));
    }

    #[test]
    fn providers_detect_failures_are_terminal_only_for_the_socket() {
        assert!(Failure::Timeout.terminal());
        assert!(Failure::Closed.terminal());
        assert!(Failure::Connect("x".to_owned()).terminal());
        assert!(!Failure::Status(404).terminal());
        assert!(!Failure::Json.terminal());
        assert_eq!(
            clip(&"e".repeat(MAX_ERROR_CHARS + 5), MAX_ERROR_CHARS)
                .chars()
                .count(),
            MAX_ERROR_CHARS
        );
    }
}

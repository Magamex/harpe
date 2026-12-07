//! Read-only compatibility report for the CLI, the daemon and saved schemas.
//!
//! Nothing here writes: the daemon is queried with `server.info` and the two
//! client files are only read to classify their declared `schema`.

use std::fs;
use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use harpe_client::pipe::{handshake_from, Handshake, HANDSHAKE_TIMEOUT_MS};
use harpe_client::protocol::PROTOCOL;
use serde::Serialize;
use serde_json::Value;

/// Declared schema of the JSON report.
pub const SCHEMA: &str = "harpe-compat/v1";
/// Version compiled into this binary.
pub const BINARY: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub schema: &'static str,
    pub binary: &'static str,
    pub protocol: u32,
    pub daemon: DaemonReport,
    pub files: FileReport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DaemonReport {
    /// `none`, `legacy`, `version` or `newer`.
    pub state: &'static str,
    pub version: Option<String>,
    pub protocol: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileReport {
    pub dir: String,
    /// `missing`, `v1`, `unknown` or `invalid`.
    pub layout: &'static str,
    pub ratios: &'static str,
}

impl DaemonReport {
    fn none() -> Self {
        Self {
            state: "none",
            version: None,
            protocol: None,
        }
    }

    fn legacy() -> Self {
        Self {
            state: "legacy",
            version: None,
            protocol: None,
        }
    }
}

/// Classify one saved file without parsing the whole model. A missing file is
/// normal; a different declared schema is `unknown`; unreadable or schema-less
/// JSON is `invalid`.
pub fn file_state(path: &Path, current: &str) -> &'static str {
    let raw = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return "missing",
        Err(_) => return "invalid",
    };
    let value: Value = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(_) => return "invalid",
    };
    match value.get("schema").and_then(Value::as_str) {
        Some(schema) if schema == current => "v1",
        Some(_) => "unknown",
        None => "invalid",
    }
}

/// Classify the two client-side files under `dir`.
pub fn files(dir: &Path) -> FileReport {
    FileReport {
        dir: dir.display().to_string(),
        layout: file_state(
            &dir.join(crate::layout_store::FILE_NAME),
            crate::layout_store::SCHEMA,
        ),
        ratios: file_state(
            &dir.join(crate::ratios_store::FILE_NAME),
            crate::ratios_store::SCHEMA,
        ),
    }
}

/// Classify one `server.info` answer without touching the daemon.
pub fn classify_daemon(value: &Value) -> Result<DaemonReport> {
    let handshake = handshake_from(Some(Ok(value.clone())))?;
    let version = value
        .get("version")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let protocol = value
        .get("protocol")
        .and_then(Value::as_u64)
        .map(|value| u32::try_from(value).unwrap_or(u32::MAX));
    match handshake {
        Handshake::Compatible => Ok(DaemonReport {
            state: "version",
            version,
            protocol,
        }),
        Handshake::DaemonNewer { protocol } => Ok(DaemonReport {
            state: "newer",
            version,
            protocol: Some(protocol),
        }),
        Handshake::Legacy { .. } => Ok(DaemonReport::legacy()),
    }
}

async fn daemon(pipe: &str) -> Result<DaemonReport> {
    let mut client = match harpe_client::pipe::Client::open(pipe).await {
        Ok(client) => client,
        // No listener on the pipe: a normal report, not an error.
        Err(_) => return Ok(DaemonReport::none()),
    };
    let timed =
        tokio::time::timeout(Duration::from_millis(HANDSHAKE_TIMEOUT_MS), client.info()).await;
    match timed {
        Err(_) => Ok(DaemonReport::legacy()),
        Ok(Err(error)) => Err(error),
        Ok(Ok(value)) => classify_daemon(&value),
    }
}

/// Build the report. The daemon may be absent; that is a state, not a failure.
/// A malformed `server.info` error other than "unknown method" is propagated.
pub async fn report(pipe: &str, dir: &Path) -> Result<Report> {
    Ok(Report {
        schema: SCHEMA,
        binary: BINARY,
        protocol: PROTOCOL,
        daemon: daemon(pipe).await?,
        files: files(dir),
    })
}

fn file_label(state: &str) -> &'static str {
    match state {
        "v1" => "v1",
        "missing" => "ausente",
        "unknown" => "desconocido",
        "invalid" => "inválido",
        _ => "inválido",
    }
}

/// One line per thing, for terminals that prefer text to JSON.
pub fn text(report: &Report) -> String {
    let mut out = format!(
        "binario: {} · protocolo {}\n",
        report.binary, report.protocol
    );
    match report.daemon.state {
        "none" => out.push_str("daemon: sin daemon\n"),
        "legacy" => out.push_str("daemon: anterior (sin versión)\n"),
        _ => {
            let version = report.daemon.version.as_deref().unwrap_or("?");
            let protocol = report
                .daemon
                .protocol
                .map_or_else(|| "?".to_owned(), |value| value.to_string());
            out.push_str(&format!("daemon: {version} · protocolo {protocol}\n"));
        }
    }
    out.push_str(&format!("layout: {}\n", file_label(report.files.layout)));
    out.push_str(&format!("ratios: {}\n", file_label(report.files.ratios)));
    out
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
            let path = std::env::temp_dir().join(format!("harpe-compat-{label}-{nanos}"));
            fs::create_dir_all(&path).expect("temp");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn file_states_cover_missing_unknown_and_invalid() {
        let dir = TempDir::new("files");
        assert_eq!(files(&dir.path).layout, "missing");
        assert_eq!(files(&dir.path).ratios, "missing");

        fs::write(
            dir.path.join(crate::layout_store::FILE_NAME),
            r#"{"schema":"harpe-mux-layout/v1"}"#,
        )
        .expect("layout");
        fs::write(
            dir.path.join(crate::ratios_store::FILE_NAME),
            r#"{"schema":"harpe-mux-ratios/v2","tabs":[]}"#,
        )
        .expect("ratios");
        let report = files(&dir.path);
        assert_eq!(report.layout, "v1");
        assert_eq!(report.ratios, "unknown");

        fs::write(dir.path.join(crate::ratios_store::FILE_NAME), "{").expect("broken");
        assert_eq!(files(&dir.path).ratios, "invalid");
        fs::write(
            dir.path.join(crate::ratios_store::FILE_NAME),
            r#"{"tabs":[]}"#,
        )
        .expect("schema-less");
        assert_eq!(files(&dir.path).ratios, "invalid");
    }

    #[test]
    fn the_report_is_read_only_and_serializes_as_declared() {
        let dir = TempDir::new("readonly");
        let layout = dir.path.join(crate::layout_store::FILE_NAME);
        let ratios = dir.path.join(crate::ratios_store::FILE_NAME);
        fs::write(&layout, r#"{"schema":"harpe-mux-layout/v2"}"#).expect("layout");
        fs::write(&ratios, r#"{"schema":"harpe-mux-ratios/v1","tabs":[]}"#).expect("ratios");
        let before_layout = fs::read(&layout).unwrap();
        let before_ratios = fs::read(&ratios).unwrap();

        let report = Report {
            schema: SCHEMA,
            binary: BINARY,
            protocol: PROTOCOL,
            daemon: DaemonReport::legacy(),
            files: files(&dir.path),
        };
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["schema"], "harpe-compat/v1");
        assert_eq!(json["binary"], BINARY);
        assert_eq!(json["protocol"], 1);
        assert_eq!(json["daemon"]["state"], "legacy");
        assert!(json["daemon"]["version"].is_null());
        assert!(json["daemon"]["protocol"].is_null());
        assert_eq!(json["files"]["layout"], "unknown");
        assert_eq!(json["files"]["ratios"], "v1");
        assert_eq!(fs::read(&layout).unwrap(), before_layout);
        assert_eq!(fs::read(&ratios).unwrap(), before_ratios);
    }

    #[test]
    fn daemon_answers_are_classified() {
        let newer = classify_daemon(&serde_json::json!({
            "ok": true, "version": "0.3.0", "protocol": 2
        }))
        .unwrap();
        assert_eq!(newer.state, "newer");
        assert_eq!(newer.version.as_deref(), Some("0.3.0"));
        assert_eq!(newer.protocol, Some(2));

        let current = classify_daemon(&serde_json::json!({
            "ok": true, "version": "0.2.0", "protocol": 1
        }))
        .unwrap();
        assert_eq!(current.state, "version");
        assert_eq!(current.protocol, Some(1));

        let legacy = classify_daemon(&serde_json::json!({
            "ok": false, "error": "unknown method: server.info"
        }))
        .unwrap();
        assert_eq!(legacy.state, "legacy");
        assert!(legacy.version.is_none());
        assert!(legacy.protocol.is_none());
    }

    #[test]
    fn text_uses_the_declared_labels() {
        let report = Report {
            schema: SCHEMA,
            binary: BINARY,
            protocol: PROTOCOL,
            daemon: DaemonReport {
                state: "version",
                version: Some("0.2.0".to_owned()),
                protocol: Some(1),
            },
            files: FileReport {
                dir: ".harpe".to_owned(),
                layout: "missing",
                ratios: "invalid",
            },
        };
        let text = text(&report);
        assert!(text.contains(&format!("binario: {BINARY} · protocolo 1")));
        assert!(text.contains("daemon: 0.2.0 · protocolo 1"));
        assert!(text.contains("layout: ausente"));
        assert!(text.contains("ratios: inválido"));
    }
}

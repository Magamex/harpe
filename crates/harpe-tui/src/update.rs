//! Read-only update check against the public repository tags.
//!
//! The product already depends on `git` (diff, review, delegation, worktrees),
//! so `git ls-remote --tags --refs` reads the published tags with the transport
//! and configuration the user already has. Nothing is downloaded, written or
//! cached, and there is no auto-update: the check is repeated on demand.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;

/// Declared schema of the JSON report.
pub const SCHEMA: &str = "harpe-update-check/v1";
/// Public repository used when `HARPE_UPDATE_REMOTE` is not set.
pub const DEFAULT_REMOTE: &str = "https://github.com/Magamex/harpe.git";
/// Environment variable that replaces the remote (tests and mirrors).
pub const REMOTE_ENV: &str = "HARPE_UPDATE_REMOTE";
/// Cap for `stdout` and `stderr`: an absurd tag list is an error, not a read.
pub const OUTPUT_LIMIT: usize = 1024 * 1024;
/// Own timeout: `git ls-remote` has none and a dead network must not hang.
pub const TIMEOUT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(50);

/// Version compiled into this binary, read from `Cargo.toml`.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub schema: &'static str,
    pub current: &'static str,
    /// Largest strict `vX.Y.Z` tag without its `v`, if any.
    pub latest: Option<String>,
    /// `update`, `up_to_date`, `local_newer` or `unknown`.
    pub status: &'static str,
    /// Release page of `latest`, only for Harpe's own GitHub remote.
    pub url: Option<String>,
    pub remote: String,
}

impl Report {
    fn new(remote: String, latest: Option<Version>) -> Self {
        let current = Version::parse(CURRENT).expect("CARGO_PKG_VERSION is a strict X.Y.Z version");
        let status = match latest {
            None => "unknown",
            Some(latest) if latest > current => "update",
            Some(latest) if latest == current => "up_to_date",
            Some(_) => "local_newer",
        };
        let latest = latest.map(|version| version.to_string());
        let url = match (&latest, is_harpe_github(&remote)) {
            (Some(latest), true) => Some(format!(
                "https://github.com/Magamex/harpe/releases/tag/v{latest}"
            )),
            _ => None,
        };
        Self {
            schema: SCHEMA,
            current: CURRENT,
            latest,
            status,
            url,
            remote,
        }
    }
}

/// One-line summary; only `update` adds the release URL as a second line.
pub fn text(report: &Report) -> String {
    let mut out = match (report.status, report.latest.as_deref()) {
        ("unknown", _) => format!("harpe {} · sin tags válidos\n", report.current),
        ("update", Some(latest)) => format!(
            "harpe {} · última {latest} · actualización disponible\n",
            report.current
        ),
        ("up_to_date", Some(latest)) => {
            format!("harpe {} · última {latest} · al día\n", report.current)
        }
        (_, Some(latest)) => format!(
            "harpe {} · última {latest} · versión local más nueva\n",
            report.current
        ),
        (_, None) => format!("harpe {} · sin tags válidos\n", report.current),
    };
    // Decision 0167: only an available update points at the release page;
    // `up_to_date` and `local_newer` stay one line.
    if report.status == "update" {
        if let Some(url) = &report.url {
            out.push_str(url);
            out.push('\n');
        }
    }
    out
}

/// Queries the tags of the configured remote. Never writes anything.
pub fn check() -> Result<Report, String> {
    let remote = resolve_remote();
    validate_remote(&remote)?;
    let stdout = ls_remote(&remote)?;
    Ok(Report::new(remote, latest_tag(&stdout)))
}

/// `HARPE_UPDATE_REMOTE` when set and not empty; the public repo otherwise.
pub fn resolve_remote() -> String {
    let value = std::env::var(REMOTE_ENV).unwrap_or_default();
    remote_from(&value)
}

fn remote_from(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        DEFAULT_REMOTE.to_string()
    } else {
        value.to_string()
    }
}

/// A remote starting with `-` or carrying control characters would be taken as
/// a `git` flag or split the argument: reject it instead of spawning.
fn validate_remote(remote: &str) -> Result<(), String> {
    if remote.starts_with('-') {
        return Err(format!("{REMOTE_ENV} no puede empezar con '-': {remote}"));
    }
    if remote.chars().any(char::is_control) {
        return Err(format!("{REMOTE_ENV} contiene caracteres de control"));
    }
    Ok(())
}

/// Only the real shapes of the official remote count, compared by host and
/// path: a local directory or a look-alike host must not produce a GitHub URL.
fn is_harpe_github(remote: &str) -> bool {
    let remote = remote.trim().to_ascii_lowercase();
    let remote = remote.trim_end_matches('/');
    if let Some(rest) = remote.strip_prefix("https://") {
        return is_harpe_host_path(rest);
    }
    if let Some(rest) = remote.strip_prefix("ssh://") {
        return is_harpe_host_path(rest.strip_prefix("git@").unwrap_or(rest));
    }
    // scp-like syntax: `git@github.com:Magamex/harpe.git`.
    if let Some(rest) = remote.strip_prefix("git@") {
        let Some((host, path)) = rest.split_once(':') else {
            return false;
        };
        return host == "github.com" && is_harpe_path(path);
    }
    false
}

fn is_harpe_host_path(rest: &str) -> bool {
    let Some((host, path)) = rest.split_once('/') else {
        return false;
    };
    host == "github.com" && is_harpe_path(path)
}

fn is_harpe_path(path: &str) -> bool {
    path == "magamex/harpe" || path == "magamex/harpe.git"
}

/// `git ls-remote --tags --refs <remote>` with no prompt, piped output and an
/// own timeout. `stdout`/`stderr` are drained in threads so a chatty remote
/// cannot block the child while we poll it.
fn ls_remote(remote: &str) -> Result<String, String> {
    let mut child = Command::new("git")
        .args(["ls-remote", "--tags", "--refs", remote])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("no se pudo ejecutar git (¿está en el PATH?): {err}"))?;

    let stdout = child.stdout.take().map(read_capped);
    let stderr = child.stderr.take().map(read_capped);

    let status = wait_with_timeout(&mut child, remote)?;

    // The child is gone, so both streams can be collected without blocking. A
    // stderr read failure is never fatal: it only enriches the error message.
    let stderr = join_output(stderr, "stderr").unwrap_or_default();
    let stdout = join_output(stdout, "stdout")?;
    if !status.success() {
        let reason = String::from_utf8_lossy(&stderr);
        let reason = reason.trim();
        return Err(if reason.is_empty() {
            "git ls-remote falló sin mensaje".to_string()
        } else {
            format!("git ls-remote falló: {reason}")
        });
    }
    String::from_utf8(stdout).map_err(|_| "la salida de git no es UTF-8 válido".to_string())
}

fn read_capped<R: Read + Send + 'static>(
    mut reader: R,
) -> std::thread::JoinHandle<Result<Vec<u8>, String>> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut total = 0usize;
        let mut chunk = [0u8; 16 * 1024];
        loop {
            let read = reader
                .read(&mut chunk)
                .map_err(|err| format!("no se pudo leer la salida de git: {err}"))?;
            if read == 0 {
                break;
            }
            total = total.saturating_add(read);
            // Keep reading to EOF (so the child never blocks on a full pipe)
            // but never hold more than the limit in memory.
            if kept.len() < OUTPUT_LIMIT {
                let room = OUTPUT_LIMIT - kept.len();
                kept.extend_from_slice(&chunk[..read.min(room)]);
            }
        }
        if total > OUTPUT_LIMIT {
            return Err(format!(
                "la salida de git supera el límite de {} KiB",
                OUTPUT_LIMIT / 1024
            ));
        }
        Ok(kept)
    })
}

fn join_output(
    handle: Option<std::thread::JoinHandle<Result<Vec<u8>, String>>>,
    stream: &str,
) -> Result<Vec<u8>, String> {
    let handle = handle.ok_or_else(|| format!("git no entregó {stream}"))?;
    handle
        .join()
        .map_err(|_| format!("el hilo que leía {stream} terminó con pánico"))?
}

/// Polls the child every 50 ms; on the deadline it kills and reaps it, which
/// closes the pipes and lets the reader threads end.
fn wait_with_timeout(
    child: &mut std::process::Child,
    remote: &str,
) -> Result<std::process::ExitStatus, String> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("no se pudo esperar a git: {err}"));
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "git ls-remote no respondió en {} s; revisá la red o el remote {remote}",
                TIMEOUT.as_secs()
            ));
        }
        std::thread::sleep(POLL);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Version {
    major: u64,
    minor: u64,
    patch: u64,
}

impl Version {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let major = parse_number(parts.next()?)?;
        let minor = parse_number(parts.next()?)?;
        let patch = parse_number(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }

    /// Only `vX.Y.Z` with three plain numbers; prereleases and unsigned tags
    /// are ignored.
    fn parse_tag(reference: &str) -> Option<Self> {
        Self::parse(reference.strip_prefix("refs/tags/v")?)
    }
}

fn parse_number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

impl std::fmt::Display for Version {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Largest strict tag in `git ls-remote` output, which uses `<sha>\t<ref>`.
fn latest_tag(stdout: &str) -> Option<Version> {
    stdout
        .lines()
        .filter_map(|line| line.split('\t').nth(1))
        .filter_map(Version::parse_tag)
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_ignores_tags_that_are_not_strict_semver() {
        let output = [
            "1111111111111111111111111111111111111111\trefs/tags/v0.7.0",
            "2222222222222222222222222222222222222222\trefs/tags/v0.10.0",
            "3333333333333333333333333333333333333333\trefs/tags/v1.2",
            "4444444444444444444444444444444444444444\trefs/tags/foo",
            "5555555555555555555555555555555555555555\trefs/tags/v1.2.3-rc1",
            "6666666666666666666666666666666666666666\trefs/tags/v1.2.3.4",
        ]
        .join("\n");
        assert_eq!(
            latest_tag(&output).map(|version| version.to_string()),
            Some("0.10.0".to_string())
        );
        assert_eq!(latest_tag(""), None);
        assert_eq!(latest_tag("777\trefs/tags/v1.2.3-rc1\n"), None);
    }

    #[test]
    fn update_compares_components_as_numbers() {
        assert!(Version::parse("0.10.0") > Version::parse("0.9.9"));
        assert!(Version::parse("1.0.0") > Version::parse("0.99.99"));
        assert_eq!(Version::parse("0.7.0"), Version::parse("0.7.0"));
        assert_eq!(Version::parse("0.7"), None);
        assert_eq!(Version::parse("0.7.0-rc1"), None);
        assert_eq!(Version::parse(""), None);
    }

    fn next_version(current: Version) -> Version {
        Version {
            patch: current.patch + 1,
            ..current
        }
    }

    fn previous_version(current: Version) -> Version {
        if current.patch > 0 {
            Version {
                patch: current.patch - 1,
                ..current
            }
        } else if current.minor > 0 {
            Version {
                minor: current.minor - 1,
                patch: 0,
                ..current
            }
        } else {
            Version {
                major: current.major.saturating_sub(1),
                minor: 0,
                patch: 0,
            }
        }
    }

    #[test]
    fn update_status_covers_every_comparison() {
        let current = Version::parse(CURRENT).expect("current version");
        let remote = DEFAULT_REMOTE.to_string();
        assert_eq!(
            Report::new(remote.clone(), Some(next_version(current))).status,
            "update"
        );
        assert_eq!(
            Report::new(remote.clone(), Some(current)).status,
            "up_to_date"
        );
        assert_eq!(
            Report::new(remote.clone(), Some(previous_version(current))).status,
            "local_newer"
        );
        assert_eq!(Report::new(remote, None).status, "unknown");
    }

    #[test]
    fn update_recognizes_only_the_official_remote() {
        let current = Version::parse(CURRENT).expect("current version");
        for remote in [
            DEFAULT_REMOTE,
            "https://github.com/Magamex/harpe",
            "https://github.com/Magamex/harpe.git",
            "https://github.com/Magamex/harpe/",
            "https://github.com/Magamex/harpe.git/",
            "HTTPS://GitHub.com/Magamex/HARPE.git",
            "git@github.com:Magamex/harpe.git",
            "git@github.com:Magamex/harpe",
            "ssh://git@github.com/Magamex/harpe",
            "ssh://git@github.com/Magamex/harpe.git",
        ] {
            assert!(is_harpe_github(remote), "debería aceptar {remote}");
            let report = Report::new(remote.to_string(), Some(current));
            assert!(report.url.is_some(), "debería emitir URL para {remote}");
        }
        for remote in [
            "C:/tmp/github.com/magamex/harpe",
            r"D:\tmp\github.com\Magamex\harpe.git",
            "https://github.com/magamex/harpe-evil",
            "https://github.com/Magamex/harpe-fork",
            "https://evil.example/github.com/magamex/harpe",
            "https://github.com.evil.example/Magamex/harpe",
            "https://github.com/other/harpe",
            "https://gitlab.com/Magamex/harpe",
            "git@github.com:Magamex/harpe-evil.git",
            "mirror.git",
            "",
        ] {
            assert!(!is_harpe_github(remote), "no debería aceptar {remote}");
            let report = Report::new(remote.to_string(), Some(current));
            assert!(report.url.is_none(), "no debería emitir URL para {remote}");
        }
    }

    #[test]
    fn update_url_only_for_harpe_github() {
        let current = Version::parse(CURRENT).expect("current version");
        let expected = format!("https://github.com/Magamex/harpe/releases/tag/v{CURRENT}");
        let report = Report::new(DEFAULT_REMOTE.to_string(), Some(current));
        assert_eq!(report.url.as_deref(), Some(expected.as_str()));
        let look_alike = Report::new("C:/tmp/github.com/magamex/harpe".to_string(), Some(current));
        assert_eq!(look_alike.url, None);
        let unknown = Report::new(DEFAULT_REMOTE.to_string(), None);
        assert_eq!(unknown.url, None);
    }

    #[test]
    fn update_text_puts_the_url_only_after_an_update() {
        let current = Version::parse(CURRENT).expect("current version");
        let newer = next_version(current);
        let update = Report::new(DEFAULT_REMOTE.to_string(), Some(newer));
        let rendered = text(&update);
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains("actualización disponible"), "{lines:?}");
        assert_eq!(
            lines[1],
            format!("https://github.com/Magamex/harpe/releases/tag/v{newer}")
        );

        let cases = [
            (
                Report::new(DEFAULT_REMOTE.to_string(), Some(current)),
                "al día",
            ),
            (
                Report::new(DEFAULT_REMOTE.to_string(), Some(previous_version(current))),
                "versión local más nueva",
            ),
        ];
        for (report, suffix) in cases {
            let out = text(&report);
            assert_eq!(out.lines().count(), 1, "{out}");
            assert!(!out.contains("https://"), "{out}");
            assert!(out.contains(suffix), "{out}");
        }

        let unknown = Report::new(DEFAULT_REMOTE.to_string(), None);
        assert_eq!(
            text(&unknown),
            format!("harpe {CURRENT} · sin tags válidos\n")
        );
    }

    #[test]
    fn update_remote_falls_back_and_rejects_flags() {
        assert_eq!(remote_from(""), DEFAULT_REMOTE);
        assert_eq!(remote_from("   "), DEFAULT_REMOTE);
        assert_eq!(remote_from(" D:\\mirror.git "), "D:\\mirror.git");
        assert!(validate_remote("-oops").is_err());
        assert!(validate_remote("bad\nremote").is_err());
        assert!(validate_remote(DEFAULT_REMOTE).is_ok());
    }
}

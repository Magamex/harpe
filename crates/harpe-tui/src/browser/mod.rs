//! `harpe browser check`: a headless Edge/Chrome driven by CDP.
//!
//! One browser per check, one temporary profile under `%TEMP%`, and one
//! evidence file under `.harpe/evidence/browser/`. The engine does not know
//! about the daemon or `serve`: a person or an agent runs this CLI directly.
//! It never stores cookies, headers, bodies, query strings or fragments.

pub mod cdp;
pub mod evidence;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use cdp::{Cdp, CdpError};
use evidence::{
    BrowserInfo, CheckRow, ConsoleRow, Evidence, NetworkRow, Viewport, MAX_CONSOLE, MAX_NETWORK,
    MAX_TEXT,
};

pub const MAX_PROBLEMS: usize = 20;
const DEVTOOLS_WAIT: Duration = Duration::from_secs(10);
const PORT_POLL: Duration = Duration::from_millis(50);
const WAIT_POLL: Duration = Duration::from_millis(100);
const DRAIN: Duration = Duration::from_millis(120);
/// One `Page.navigate` call; the retry and the load wait stay inside the
/// check's own deadline.
const NAVIGATE_TIMEOUT: Duration = Duration::from_secs(10);
const NAVIGATE_ATTEMPTS: usize = 2;
const MIN_NAVIGATE: Duration = Duration::from_secs(1);
const LOAD_WINDOW: Duration = Duration::from_secs(30);
const LOAD_SLICE: Duration = Duration::from_secs(2);
const READY_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// The PID of the browser currently owned by this process. It is only used by
/// the Ctrl+C watcher, which cannot borrow the `Child` held by the check.
static BROWSER_PID: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browser {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    /// Original URL, kept only in memory for navigation.
    pub navigate: String,
    /// URL without query or fragment, the only form stored or printed.
    pub clean: String,
    pub scheme: String,
    pub host: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CheckOptions {
    pub url: ParsedUrl,
    pub waits: Vec<Wait>,
    /// Waits that run after the presses, before `clicks_after`: a result that
    /// only exists once the page reacted to the typing.
    pub waits_after: Vec<Wait>,
    pub expects: Vec<Expect>,
    /// Real pointer clicks on these selectors, in order, after the waits.
    pub clicks: Vec<String>,
    /// Real key presses, in order, after the clicks.
    pub presses: Vec<Key>,
    /// Clicks after the keys: a result that only exists once the page reacted
    /// to the typing (a search) cannot be clicked before it.
    pub clicks_after: Vec<String>,
    /// Real pointer clicks at fixed viewport coordinates `(x, y)`, after the
    /// selector clicks and before `wait_ms`.
    pub clicks_at: Vec<(f64, f64)>,
    /// Wait this long after the presses, before the expectations: it is how a
    /// test proves that a 5 s poll does not clear an open viewer.
    pub wait_ms: u64,
    pub status: Option<u16>,
    pub viewport: Viewport,
    pub screenshot: bool,
    pub candidate: Option<String>,
    pub dir: PathBuf,
    pub timeout: Duration,
    pub ignore_console: bool,
}

/// One `--press`. The CDP fields are precomputed so the check never parses
/// while the browser runs, and an invalid key is a usage error before launch.
/// One `--press`. The CDP fields are precomputed so the check never parses
/// while the browser runs, and an invalid key is a usage error before launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// What the user typed, for the evidence row.
    pub name: String,
    key: String,
    code: String,
    text: Option<String>,
    vk: u32,
    modifiers: u32,
}

impl Key {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let name = raw.trim();
        let named = match name {
            "Enter" | "enter" => Some(("Enter", "Enter", 13, Some("\r".to_owned()), 0)),
            "Escape" | "escape" | "Esc" | "esc" => Some(("Escape", "Escape", 27, None, 0)),
            "Tab" | "tab" => Some(("Tab", "Tab", 9, None, 0)),
            "Space" | "space" => Some((" ", "Space", 32, Some(" ".to_owned()), 0)),
            "Backspace" | "backspace" => Some(("Backspace", "Backspace", 8, None, 0)),
            "ArrowUp" => Some(("ArrowUp", "ArrowUp", 38, None, 0)),
            "ArrowDown" => Some(("ArrowDown", "ArrowDown", 40, None, 0)),
            "ArrowLeft" => Some(("ArrowLeft", "ArrowLeft", 37, None, 0)),
            "ArrowRight" => Some(("ArrowRight", "ArrowRight", 39, None, 0)),
            _ => None,
        };
        if let Some((key, code, vk, text, modifiers)) = named {
            return Ok(Self {
                name: name.to_owned(),
                key: key.to_owned(),
                code: code.to_owned(),
                text,
                vk,
                modifiers,
            });
        }
        let mut chars = name.chars();
        let (Some(ch), None) = (chars.next(), chars.next()) else {
            return Err(format!("tecla desconocida: {}", bounded_text(name, 40)));
        };
        let (code, vk, shifted) = printable(ch)
            .ok_or_else(|| format!("tecla desconocida: {}", bounded_text(name, 40)))?;
        Ok(Self {
            name: name.to_owned(),
            key: ch.to_string(),
            code: code.to_owned(),
            text: Some(ch.to_string()),
            vk,
            modifiers: if shifted { 8 } else { 0 },
        })
    }

    fn down_params(&self) -> Value {
        let mut params = json!({
            "type": "keyDown",
            "key": self.key,
            "code": self.code,
            "windowsVirtualKeyCode": self.vk,
            "nativeVirtualKeyCode": self.vk,
            "modifiers": self.modifiers,
        });
        if let Some(text) = &self.text {
            params["text"] = json!(text);
            params["unmodifiedText"] = json!(text);
        }
        params
    }

    fn up_params(&self) -> Value {
        json!({
            "type": "keyUp",
            "key": self.key,
            "code": self.code,
            "windowsVirtualKeyCode": self.vk,
            "nativeVirtualKeyCode": self.vk,
            "modifiers": self.modifiers,
        })
    }
}

/// `(code, virtual key, needs shift)` for a printable ASCII character.
fn printable(ch: char) -> Option<(&'static str, u32, bool)> {
    const TABLE: &[(char, &str, u32, bool)] = &[
        ('a', "KeyA", 65, false),
        ('b', "KeyB", 66, false),
        ('c', "KeyC", 67, false),
        ('d', "KeyD", 68, false),
        ('e', "KeyE", 69, false),
        ('f', "KeyF", 70, false),
        ('g', "KeyG", 71, false),
        ('h', "KeyH", 72, false),
        ('i', "KeyI", 73, false),
        ('j', "KeyJ", 74, false),
        ('k', "KeyK", 75, false),
        ('l', "KeyL", 76, false),
        ('m', "KeyM", 77, false),
        ('n', "KeyN", 78, false),
        ('o', "KeyO", 79, false),
        ('p', "KeyP", 80, false),
        ('q', "KeyQ", 81, false),
        ('r', "KeyR", 82, false),
        ('s', "KeyS", 83, false),
        ('t', "KeyT", 84, false),
        ('u', "KeyU", 85, false),
        ('v', "KeyV", 86, false),
        ('w', "KeyW", 87, false),
        ('x', "KeyX", 88, false),
        ('y', "KeyY", 89, false),
        ('z', "KeyZ", 90, false),
        ('0', "Digit0", 48, false),
        ('1', "Digit1", 49, false),
        ('2', "Digit2", 50, false),
        ('3', "Digit3", 51, false),
        ('4', "Digit4", 52, false),
        ('5', "Digit5", 53, false),
        ('6', "Digit6", 54, false),
        ('7', "Digit7", 55, false),
        ('8', "Digit8", 56, false),
        ('9', "Digit9", 57, false),
        ('-', "Minus", 189, false),
        ('=', "Equal", 187, false),
        ('[', "BracketLeft", 219, false),
        (']', "BracketRight", 221, false),
        ('\\', "Backslash", 220, false),
        (';', "Semicolon", 186, false),
        ('\'', "Quote", 222, false),
        (',', "Comma", 188, false),
        ('.', "Period", 190, false),
        ('/', "Slash", 191, false),
        ('`', "Backquote", 192, false),
        ('!', "Digit1", 49, true),
        ('@', "Digit2", 50, true),
        ('#', "Digit3", 51, true),
        ('$', "Digit4", 52, true),
        ('%', "Digit5", 53, true),
        ('^', "Digit6", 54, true),
        ('&', "Digit7", 55, true),
        ('*', "Digit8", 56, true),
        ('(', "Digit9", 57, true),
        (')', "Digit0", 48, true),
        ('_', "Minus", 189, true),
        ('+', "Equal", 187, true),
        ('{', "BracketLeft", 219, true),
        ('}', "BracketRight", 221, true),
        ('|', "Backslash", 220, true),
        (':', "Semicolon", 186, true),
        ('"', "Quote", 222, true),
        ('<', "Comma", 188, true),
        ('>', "Period", 190, true),
        ('?', "Slash", 191, true),
        ('~', "Backquote", 192, true),
    ];
    let lower = ch.to_ascii_lowercase();
    let uppercase = ch.is_ascii_uppercase();
    TABLE
        .iter()
        .find(|(entry, ..)| *entry == lower)
        .map(|(_, code, vk, shifted)| (*code, *vk, *shifted || uppercase))
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wait {
    Selector(String),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expect {
    Selector(String),
    Text(String),
    /// Rendered (a box and not `display:none`): a page that hides a block in
    /// this section must be told apart from one that has it.
    Visible(String),
    Hidden(String),
    /// Exact `document.title`: a counter in the title is a page state that no
    /// selector can see.
    Title(String),
}

fn title_expression(text: &str) -> String {
    let quoted = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned());
    format!("document.title === {quoted}")
}

fn visible_expression(selector: &str) -> String {
    let quoted = serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".to_owned());
    format!(
        "(() => {{ const el = document.querySelector({quoted}); \
         if (!el) return false; \
         return el.getClientRects().length > 0; }})()"
    )
}

/// A completed check. `evidence.ok` decides exit 0 vs 1; an `Err` from
/// `check` is exit 2 because nothing could be verified.
#[allow(clippy::large_enum_variant)]
pub enum Outcome {
    Checked(evidence::Written),
    Unverifiable(String),
}

/// PATH candidates, in discovery order. Google Chrome goes before Chromium on
/// purpose: on Ubuntu `/usr/bin/chromium` is the snap, which starts but never
/// opens CDP, while `google-chrome` is the real package. `HARPE_BROWSER` still
/// wins over all of them.
const PATH_BROWSERS: [&str; 4] = ["msedge", "chrome", "google-chrome", "chromium"];

/// Discovery order: `HARPE_BROWSER`, Edge/Chrome install dirs on Windows, then
/// `PATH_BROWSERS` in path order.
pub fn find_browser() -> Result<Browser, String> {
    if let Some(explicit) = std::env::var_os("HARPE_BROWSER") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Ok(browser_from_path(path));
        }
        return Err("navegador no encontrado: HARPE_BROWSER no existe".to_owned());
    }
    #[cfg(windows)]
    {
        let candidates = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ];
        for candidate in candidates {
            let path = PathBuf::from(candidate);
            if path.is_file() {
                return Ok(browser_from_path(path));
            }
        }
    }
    for name in PATH_BROWSERS {
        if let Some(path) = find_in_path(name) {
            return Ok(browser_from_path(path));
        }
    }
    Err("navegador no encontrado".to_owned())
}

fn browser_from_path(path: PathBuf) -> Browser {
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("navegador")
        .to_ascii_lowercase();
    Browser { name, path }
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let extensions: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".to_owned())
            .split(';')
            .map(|ext| ext.trim().trim_start_matches('.').to_owned())
            .filter(|ext| !ext.is_empty())
            .collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&path) {
        for ext in &extensions {
            let candidate = if ext.is_empty() {
                dir.join(name)
            } else {
                dir.join(format!("{name}.{ext}"))
            };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// A launched browser and its temporary profile. Dropping it always kills the
/// whole tree (Edge leaves children) and removes the profile best-effort.
pub struct BrowserProcess {
    child: Option<Child>,
    profile: PathBuf,
}

impl BrowserProcess {
    async fn launch(browser: &Browser, viewport: Viewport) -> Result<(Self, u16), String> {
        let root = profile_root();
        fs::create_dir_all(&root).map_err(|error| format!("perfil temporal: {error}"))?;
        let profile = root.join(format!("harpe-cdp-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&profile).map_err(|error| format!("perfil temporal: {error}"))?;
        let mut command = Command::new(&browser.path);
        command
            .arg("--headless=new")
            .arg("--remote-debugging-port=0")
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-gpu")
            .arg("--disable-extensions")
            .arg("--disable-background-networking")
            .arg("--disable-sync")
            .arg("--disable-default-apps")
            .arg("--mute-audio")
            .arg("--hide-scrollbars")
            .arg(format!("--window-size={},{}", viewport.w, viewport.h))
            .arg("about:blank")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // Own process group: `kill_tree` takes the zygote/crashpad children
            // down with the browser instead of leaving them writing to the
            // temporary profile while it is removed.
            command.process_group(0);
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                let _ = cleanup_profile(&profile);
                return Err(format!("no se pudo lanzar el navegador: {error}"));
            }
        };
        BROWSER_PID.store(child.id(), Ordering::Relaxed);
        let active = profile.join("DevToolsActivePort");
        let deadline = Instant::now() + DEVTOOLS_WAIT;
        loop {
            if let Ok(text) = fs::read_to_string(&active) {
                if let Some((port, _ws)) = parse_devtools_port(&text) {
                    return Ok((
                        Self {
                            child: Some(child),
                            profile,
                        },
                        port,
                    ));
                }
            }
            if child.try_wait().ok().flatten().is_some() {
                BROWSER_PID.store(0, Ordering::Relaxed);
                let _ = cleanup_profile(&profile);
                return Err("el navegador terminó antes de abrir el CDP".to_owned());
            }
            if Instant::now() >= deadline {
                kill_tree(&mut child);
                BROWSER_PID.store(0, Ordering::Relaxed);
                let _ = cleanup_profile(&profile);
                return Err("DevToolsActivePort no apareció".to_owned());
            }
            tokio::time::sleep(PORT_POLL).await;
        }
    }
}

impl BrowserProcess {
    /// Kill the whole tree now and reap it: a browser that hung on navigation
    /// must not outlive the check nor keep the temporary profile busy.
    fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            kill_tree(&mut child);
            let _ = child.wait();
            BROWSER_PID.store(0, Ordering::Relaxed);
        }
    }
}

impl Drop for BrowserProcess {
    fn drop(&mut self) {
        BROWSER_PID.store(0, Ordering::Relaxed);
        if let Some(mut child) = self.child.take() {
            kill_tree(&mut child);
        }
        // Windows can keep crashpad/utility handles for a few milliseconds
        // after the parent is waited. Retry before giving up.
        let _ = cleanup_profile(&self.profile);
    }
}

/// First line: port. Second line: the browser WebSocket path. Both are needed
/// before the CDP can be reached; a partially written file is retried.
pub fn parse_devtools_port(text: &str) -> Option<(u16, String)> {
    let mut lines = text.lines();
    let port = lines.next()?.trim().parse::<u16>().ok()?;
    let ws = lines.next()?.trim();
    if !ws.starts_with('/') {
        return None;
    }
    Some((port, ws.to_owned()))
}

fn kill_pid(pid: u32) {
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill")
            .args(["-9", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// A test (or a controlled run) can put profiles under its own root so it can
/// assert they disappear. Production uses `%TEMP%`.
fn profile_root() -> PathBuf {
    match std::env::var_os("HARPE_PROFILE_ROOT") {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => std::env::temp_dir(),
    }
}

const CLEANUP_DELAYS: [u64; 6] = [50, 100, 200, 400, 800, 1600];

/// Remove a browser profile with retries. Windows keeps handles for a few
/// milliseconds after the process tree is waited; read-only files are made
/// writable in place, without a shell.
fn cleanup_profile(path: &Path) -> Result<(), String> {
    for delay in CLEANUP_DELAYS {
        match fs::remove_dir_all(path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => {
                clear_readonly(path);
                std::thread::sleep(Duration::from_millis(delay));
            }
        }
    }
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => {
            eprintln!(
                "aviso: no se pudo borrar el perfil temporal: {}",
                path.display()
            );
            Err(error.to_string())
        }
    }
}

#[allow(clippy::permissions_set_readonly_false)]
fn clear_readonly(path: &Path) {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return;
    };
    if metadata.file_type().is_symlink() {
        return;
    }
    let mut permissions = metadata.permissions();
    if permissions.readonly() {
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
    }
    if metadata.is_dir() {
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                clear_readonly(&entry.path());
            }
        }
    }
}

fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        let pid = child.id().to_string();
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        let pid = child.id() as i32;
        // The browser runs in its own group (`process_group(0)`), so the
        // negative pid reaches the zygote and crashpad children too.
        // SAFETY: `kill(2)` only takes a pid and a signal; a group that is
        // already gone just returns ESRCH, which is ignored.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn page_ws(port: u16) -> Result<String, String> {
    // Chrome publishes DevToolsActivePort slightly before its HTTP endpoint
    // answers; retry briefly instead of failing the whole check on a half-open
    // connection. CI runners can take a few seconds under load.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match page_ws_once(port) {
            Ok(ws) => return Ok(ws),
            Err(error) => {
                if Instant::now() >= deadline {
                    return Err(error);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn page_ws_once(port: u16) -> Result<String, String> {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))
        .map_err(|error| format!("CDP HTTP: {error}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    stream
        .write_all(
            format!(
                "GET /json/list HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .map_err(|error| format!("CDP HTTP: {error}"))?;
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|index| index + 4)
        .ok_or_else(|| "CDP HTTP: respuesta incompleta".to_owned())?;
    let value: Value =
        serde_json::from_slice(&raw[split..]).map_err(|error| format!("CDP HTTP: JSON {error}"))?;
    value
        .as_array()
        .and_then(|targets| {
            targets
                .iter()
                .find(|target| target["type"] == "page")
                .and_then(|target| target["webSocketDebuggerUrl"].as_str())
        })
        .map(str::to_owned)
        .ok_or_else(|| "CDP: no hay page target".to_owned())
}

/// Only http/https; `http` outside loopback needs the explicit flag.
pub fn parse_url(raw: &str, allow_http: bool) -> Result<ParsedUrl, String> {
    if raw.is_empty() || raw.chars().any(char::is_control) || raw.chars().any(char::is_whitespace) {
        return Err("URL inválida".to_owned());
    }
    let (scheme, rest) = raw
        .split_once("://")
        .ok_or_else(|| "URL inválida: falta el esquema".to_owned())?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err("URL inválida: sólo http/https".to_owned());
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.is_empty() {
        return Err("URL inválida: host vacío".to_owned());
    }
    if authority.contains('@') {
        return Err("URL inválida: credenciales no permitidas".to_owned());
    }
    let (host, _port) = split_host_port(authority)?;
    let host = host.to_ascii_lowercase();
    if scheme == "http" {
        let loopback = matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1");
        if !loopback && !allow_http {
            return Err("http fuera de loopback: usá --allow-http".to_owned());
        }
    }
    let clean = clean_url(raw);
    Ok(ParsedUrl {
        navigate: raw.to_owned(),
        clean,
        scheme,
        host,
    })
}

fn split_host_port(authority: &str) -> Result<(String, Option<u16>), String> {
    if let Some(rest) = authority.strip_prefix('[') {
        let Some((host, tail)) = rest.split_once(']') else {
            return Err("URL inválida: IPv6 sin cerrar".to_owned());
        };
        let port = if tail.is_empty() {
            None
        } else if let Some(port) = tail.strip_prefix(':') {
            Some(parse_port(port)?)
        } else {
            return Err("URL inválida: autoridad".to_owned());
        };
        if host.is_empty() {
            return Err("URL inválida: host vacío".to_owned());
        }
        return Ok((host.to_owned(), port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) => {
            if host.contains(':') {
                return Err("URL inválida: IPv6 necesita corchetes".to_owned());
            }
            if host.is_empty() {
                return Err("URL inválida: host vacío".to_owned());
            }
            Ok((host.to_owned(), Some(parse_port(port)?)))
        }
        None => Ok((authority.to_owned(), None)),
    }
}

fn parse_port(text: &str) -> Result<u16, String> {
    let port: u16 = text
        .parse()
        .map_err(|_| "URL inválida: puerto no numérico".to_owned())?;
    if port == 0 {
        return Err("URL inválida: puerto".to_owned());
    }
    Ok(port)
}

/// Remove query, fragment and any userinfo before anything is stored or
/// printed.
pub fn clean_url(raw: &str) -> String {
    let cut = raw.find(['?', '#']).unwrap_or(raw.len());
    let clean = &raw[..cut];
    if let Some((scheme, rest)) = clean.split_once("://") {
        let end = rest.find('/').unwrap_or(rest.len());
        let authority = &rest[..end];
        if let Some((_, host)) = authority.rsplit_once('@') {
            return format!("{scheme}://{host}{}", &rest[end..]);
        }
    }
    clean.to_owned()
}

fn storable_url(url: &str) -> Option<String> {
    let (scheme, _) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme == "http" || scheme == "https" {
        Some(clean_url(url))
    } else {
        None
    }
}

/// Parses one `--click-at x,y`: two finite non-negative numbers separated by
/// a comma, with spaces around them tolerated.
pub fn parse_click_at(raw: &str) -> Result<(f64, f64), String> {
    let (x, y) = raw
        .split_once(',')
        .ok_or_else(|| "click-at inválido: usá x,y".to_owned())?;
    if y.contains(',') {
        return Err("click-at inválido: usá x,y".to_owned());
    }
    let parse = |part: &str, name: &str| -> Result<f64, String> {
        let value: f64 = part
            .trim()
            .parse()
            .map_err(|_| format!("click-at inválido: {name}"))?;
        if !value.is_finite() || value < 0.0 {
            return Err(format!("click-at inválido: {name}"));
        }
        Ok(value)
    };
    Ok((parse(x, "x")?, parse(y, "y")?))
}

pub fn parse_viewport(text: &str) -> Result<Viewport, String> {
    let index = text
        .find(['x', 'X'])
        .ok_or_else(|| "viewport inválido: usá WxH".to_owned())?;
    let width: u32 = text[..index]
        .parse()
        .map_err(|_| "viewport inválido: ancho".to_owned())?;
    let height: u32 = text[index + 1..]
        .parse()
        .map_err(|_| "viewport inválido: alto".to_owned())?;
    if !(320..=3840).contains(&width) || !(240..=2160).contains(&height) {
        return Err("viewport fuera de rango".to_owned());
    }
    Ok(Viewport {
        w: width,
        h: height,
    })
}

fn project_root(dir: &Path) -> PathBuf {
    let absolute = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(dir)
    };
    let is_harpe = absolute
        .file_name()
        .is_some_and(|name| name == std::ffi::OsStr::new(".harpe"));
    if is_harpe {
        absolute.parent().map(Path::to_path_buf).unwrap_or(absolute)
    } else {
        absolute
    }
}

fn current_candidate(repo: &Path) -> Result<Option<String>, String> {
    let paths = harpe_receipts::candidate_paths(repo, &[]).map_err(|error| format!("{error:#}"))?;
    if paths.is_empty() {
        return Ok(None);
    }
    harpe_receipts::hash_paths(repo, &paths)
        .map(Some)
        .map_err(|error| format!("{error:#}"))
}

fn bounded_text(text: &str, max: usize) -> String {
    let flat: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if flat.chars().count() <= max {
        return flat;
    }
    let mut short: String = flat.chars().take(max.saturating_sub(1)).collect();
    short.push('…');
    short
}

struct Collector {
    console: Vec<ConsoleRow>,
    network: Vec<NetworkRow>,
    problems: Vec<String>,
    methods: HashMap<String, String>,
    urls: HashMap<String, String>,
    main_status: Option<u16>,
    final_url: Option<String>,
    exceptions: bool,
    console_error: bool,
    network_failed: bool,
    console_capped: bool,
    network_capped: bool,
}

impl Collector {
    fn new() -> Self {
        Self {
            console: Vec::new(),
            network: Vec::new(),
            problems: Vec::new(),
            methods: HashMap::new(),
            urls: HashMap::new(),
            main_status: None,
            final_url: None,
            exceptions: false,
            console_error: false,
            network_failed: false,
            console_capped: false,
            network_capped: false,
        }
    }

    fn problem(&mut self, text: String) {
        if self.problems.len() < MAX_PROBLEMS {
            self.problems.push(bounded_text(&text, 160));
        }
    }

    fn handle(&mut self, event: &Value, ignore_console: bool) {
        let method = event["method"].as_str().unwrap_or("");
        let params = &event["params"];
        match method {
            "Runtime.consoleAPICalled" => {
                let kind = params["type"].as_str().unwrap_or("log").to_owned();
                let text = console_text(&params["args"]);
                if self.console.len() < MAX_CONSOLE {
                    self.console.push(ConsoleRow {
                        kind: kind.clone(),
                        text: text.clone(),
                    });
                    if kind == "error" && !ignore_console && !mentions_favicon(&text) {
                        self.console_error = true;
                        self.problem(format!("console.error: {text}"));
                    }
                } else if !self.console_capped {
                    self.console_capped = true;
                    self.problem("consola truncada a 50 entradas".to_owned());
                }
            }
            "Runtime.exceptionThrown" => {
                let details = &params["exceptionDetails"];
                let text = details["exception"]["description"]
                    .as_str()
                    .or_else(|| details["text"].as_str())
                    .unwrap_or("excepción");
                self.exceptions = true;
                self.problem(format!("excepción: {}", bounded_text(text, MAX_TEXT)));
                if self.console.len() < MAX_CONSOLE {
                    self.console.push(ConsoleRow {
                        kind: "exception".to_owned(),
                        text: bounded_text(text, MAX_TEXT),
                    });
                }
            }
            "Log.entryAdded" => {
                let entry = &params["entry"];
                let level = entry["level"].as_str().unwrap_or("info");
                let text = entry["text"].as_str().unwrap_or("");
                if self.console.len() < MAX_CONSOLE {
                    self.console.push(ConsoleRow {
                        kind: format!("log:{level}"),
                        text: bounded_text(text, MAX_TEXT),
                    });
                }
            }
            "Network.requestWillBeSent" => {
                let id = params["requestId"].as_str().unwrap_or("");
                let verb = params["request"]["method"].as_str().unwrap_or("GET");
                let url = params["request"]["url"].as_str().unwrap_or("");
                self.methods.insert(id.to_owned(), verb.to_owned());
                self.urls.insert(id.to_owned(), url.to_owned());
            }
            "Network.responseReceived" => {
                let response = &params["response"];
                let url = response["url"].as_str().unwrap_or("");
                let status = response["status"].as_u64().unwrap_or(0) as u16;
                let id = params["requestId"].as_str().unwrap_or("");
                let verb = self.methods.remove(id).unwrap_or_else(|| "GET".to_owned());
                self.urls.remove(id);
                let (host, path) = sanitize_network(url);
                push_network(
                    self,
                    NetworkRow {
                        method: verb,
                        status,
                        host,
                        path,
                    },
                );
                if status >= 400 && !is_favicon(url) {
                    self.network_failed = true;
                    self.problem(format!(
                        "red {status} {}",
                        bounded_text(&clean_url(url), MAX_TEXT)
                    ));
                }
                if params["type"].as_str() == Some("Document") {
                    self.main_status = Some(status);
                    self.final_url = Some(url.to_owned());
                }
            }
            "Network.loadingFailed" => {
                let id = params["requestId"].as_str().unwrap_or("");
                let url = self.urls.remove(id).unwrap_or_default();
                let error = params["errorText"].as_str().unwrap_or("");
                if error != "net::ERR_ABORTED" && !is_favicon(&url) {
                    self.network_failed = true;
                    self.problem(format!("red: {}", bounded_text(error, MAX_TEXT)));
                }
                let verb = self.methods.remove(id).unwrap_or_else(|| "GET".to_owned());
                let (host, path) = sanitize_network(&url);
                push_network(
                    self,
                    NetworkRow {
                        method: verb,
                        status: 0,
                        host,
                        path,
                    },
                );
            }
            "Page.frameNavigated" => {
                let frame = &params["frame"];
                if frame["parentId"].is_null() {
                    if let Some(url) = frame["url"].as_str() {
                        self.final_url = Some(url.to_owned());
                    }
                }
            }
            _ => {}
        }
    }
}

fn push_network(collector: &mut Collector, row: NetworkRow) {
    if collector.network.len() < MAX_NETWORK {
        collector.network.push(row);
    } else if !collector.network_capped {
        collector.network_capped = true;
        collector.problem("red truncada a 50 entradas".to_owned());
    }
}

fn console_text(args: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(items) = args.as_array() {
        for item in items {
            if let Some(text) = item["value"].as_str() {
                parts.push(text.to_owned());
            } else if let Some(text) = item["description"].as_str() {
                parts.push(text.to_owned());
            } else if let Some(value) = item["value"].as_f64() {
                parts.push(value.to_string());
            }
        }
    }
    bounded_text(&parts.join(" "), MAX_TEXT)
}

fn url_path(url: &str) -> &str {
    let clean = url.split(['?', '#']).next().unwrap_or("");
    let rest = clean
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(clean);
    match rest.find('/') {
        Some(index) => &rest[index..],
        None => "/",
    }
}

/// The browser asks for `/favicon.ico` on almost every page and most pages do
/// not declare one. Its 404 is noise, not a failure of the page under test.
pub fn is_favicon(url: &str) -> bool {
    url_path(url).eq_ignore_ascii_case("/favicon.ico")
}

fn mentions_favicon(text: &str) -> bool {
    text.to_ascii_lowercase().contains("favicon.ico")
}

/// Keep only method, status, host and path. Query, fragment, headers, cookies
/// and bodies never leave this function.
pub fn sanitize_network(url: &str) -> (String, String) {
    let without_fragment = url.split('#').next().unwrap_or("");
    let without_query = without_fragment.split('?').next().unwrap_or("");
    let Some((scheme, rest)) = without_query.split_once("://") else {
        // `data:` is a body in the URL; keep only the scheme.
        let scheme = without_query.split(':').next().unwrap_or("");
        return (bounded_text(scheme, 120), "/".to_owned());
    };
    if scheme != "http" && scheme != "https" {
        return (bounded_text(scheme, 120), "/".to_owned());
    }
    let end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..end];
    let path = if end < rest.len() { &rest[end..] } else { "/" };
    let host = authority
        .split('@')
        .next_back()
        .unwrap_or(authority)
        .to_owned();
    let host = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or(rest).to_owned()
    } else {
        host.split(':').next().unwrap_or(&host).to_owned()
    };
    (bounded_text(&host, 120), bounded_text(path, 160))
}

/// The CDP operations the check needs; `Cdp` delegates to the real client and
/// tests drive the navigation and load logic through a scripted fake.
trait CdpDriver {
    async fn call(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CdpError>;

    async fn wait_event(&mut self, method: &str, timeout: Duration) -> Result<Value, CdpError>;

    fn take_events(&mut self) -> Vec<Value>;
}

impl CdpDriver for Cdp {
    async fn call(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CdpError> {
        Cdp::call(self, method, params, timeout).await
    }

    async fn wait_event(&mut self, method: &str, timeout: Duration) -> Result<Value, CdpError> {
        Cdp::wait_event(self, method, timeout).await
    }

    fn take_events(&mut self) -> Vec<Value> {
        Cdp::take_events(self)
    }
}

async fn evaluate<D: CdpDriver>(
    cdp: &mut D,
    expression: String,
    timeout: Duration,
) -> Result<Value, String> {
    let result = cdp
        .call(
            "Runtime.evaluate",
            json!({ "expression": expression, "returnByValue": true, "awaitPromise": false }),
            timeout,
        )
        .await?;
    Ok(result["result"]["value"].clone())
}

/// What the navigation and load phase decided: `loaded` is the page-ready
/// signal and `failed` means the browser is hung and must be killed.
struct Navigation {
    loaded: bool,
    failed: bool,
}

/// Navigates with at most one retry when `Page.navigate` itself times out, then
/// waits for `Page.loadEventFired` in slices, falling back to
/// `document.readyState === "complete"` when the event is late. Every call and
/// wait is bounded by the check deadline.
async fn navigate_and_load<D: CdpDriver>(
    cdp: &mut D,
    url: &str,
    deadline: Instant,
    ignore_console: bool,
    collector: &mut Collector,
) -> Navigation {
    let mut attempt = 1usize;
    let navigated = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let timeout = remaining.min(NAVIGATE_TIMEOUT);
        match cdp
            .call("Page.navigate", json!({ "url": url }), timeout)
            .await
        {
            Ok(result) => break Some(result),
            Err(CdpError::Timeout(error)) => {
                let has_room = deadline.saturating_duration_since(Instant::now()) >= MIN_NAVIGATE;
                if attempt < NAVIGATE_ATTEMPTS && has_room {
                    collector.problem(format!(
                        "CDP: {error} (intento {attempt} de {NAVIGATE_ATTEMPTS}; se reintenta)"
                    ));
                    // Events from the timed-out attempt go to the collector;
                    // the retry must not take a load event from the old page.
                    for event in cdp.take_events() {
                        collector.handle(&event, ignore_console);
                    }
                    attempt += 1;
                    continue;
                }
                collector.problem(format!("CDP: {error}"));
                break None;
            }
            Err(error) => {
                collector.problem(format!("CDP: {error}"));
                break None;
            }
        }
    };
    let Some(result) = navigated else {
        return Navigation {
            loaded: false,
            failed: true,
        };
    };
    if let Some(error) = result["errorText"].as_str().filter(|text| !text.is_empty()) {
        collector.problem(format!("carga: {error}"));
        return Navigation {
            loaded: false,
            failed: true,
        };
    }
    let now = Instant::now();
    let window = now + deadline.saturating_duration_since(now).min(LOAD_WINDOW);
    loop {
        let window_remaining = window.saturating_duration_since(Instant::now());
        if window_remaining.is_zero() {
            collector.problem("carga: timeout esperando Page.loadEventFired".to_owned());
            return Navigation {
                loaded: false,
                failed: false,
            };
        }
        let slice = window_remaining.min(LOAD_SLICE);
        match cdp.wait_event("Page.loadEventFired", slice).await {
            Ok(_) => {
                return Navigation {
                    loaded: true,
                    failed: false,
                }
            }
            Err(CdpError::Timeout(_)) => {
                let probe_remaining = window.saturating_duration_since(Instant::now());
                if probe_remaining.is_zero() {
                    continue;
                }
                let probe_timeout = probe_remaining.min(READY_PROBE_TIMEOUT);
                if let Ok(value) =
                    evaluate(cdp, "document.readyState".to_owned(), probe_timeout).await
                {
                    if value.as_str() == Some("complete") {
                        collector.problem(
                            "carga: loadEventFired no llegó; document.readyState=complete"
                                .to_owned(),
                        );
                        return Navigation {
                            loaded: true,
                            failed: false,
                        };
                    }
                }
                // `loading`, `interactive` or a failed probe: keep waiting for
                // the event until the window expires; the probe adds no problem.
            }
            Err(error) => {
                collector.problem(format!("carga: {error}"));
                return Navigation {
                    loaded: false,
                    failed: false,
                };
            }
        }
    }
}

fn selector_expression(selector: &str) -> String {
    let quoted = serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".to_owned());
    format!("document.querySelector({quoted}) !== null")
}

fn text_expression(text: &str) -> String {
    let quoted = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned());
    format!("document.body && document.body.innerText.includes({quoted})")
}

/// Centre of the element, after bringing it into view. `null` when the selector
/// matches nothing or the element has no box; the caller fails the check.
fn click_point_expression(selector: &str) -> String {
    let quoted = serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".to_owned());
    format!(
        "(() => {{ const el = document.querySelector({quoted}); \
         if (!el) return null; \
         el.scrollIntoView({{ block: 'center', inline: 'center' }}); \
         const r = el.getBoundingClientRect(); \
         if (r.width === 0 && r.height === 0) return null; \
         return {{ x: r.left + r.width / 2, y: r.top + r.height / 2 }}; }})()"
    )
}

/// Centre of a selector, polling until it has a box or the deadline expires.
async fn click_point(cdp: &mut Cdp, selector: &str, deadline: Instant) -> Option<(f64, f64)> {
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        if let Ok(value) = evaluate(
            cdp,
            click_point_expression(selector),
            remaining.min(Duration::from_secs(3)),
        )
        .await
        {
            let x = value.get("x").and_then(serde_json::Value::as_f64);
            let y = value.get("y").and_then(serde_json::Value::as_f64);
            if let (Some(x), Some(y)) = (x, y) {
                return Some((x, y));
            }
        }
        tokio::time::sleep(WAIT_POLL).await;
    }
}

async fn dispatch_click(cdp: &mut Cdp, x: f64, y: f64) -> Result<(), String> {
    let timeout = Duration::from_secs(3);
    cdp.call(
        "Input.dispatchMouseEvent",
        json!({ "type": "mouseMoved", "x": x, "y": y, "button": "none", "buttons": 0 }),
        timeout,
    )
    .await?;
    let pressed = json!({
        "type": "mousePressed",
        "x": x,
        "y": y,
        "button": "left",
        "buttons": 1,
        "clickCount": 1,
    });
    cdp.call("Input.dispatchMouseEvent", pressed, timeout)
        .await?;
    let released = json!({
        "type": "mouseReleased",
        "x": x,
        "y": y,
        "button": "left",
        "buttons": 0,
        "clickCount": 1,
    });
    cdp.call("Input.dispatchMouseEvent", released, timeout)
        .await?;
    Ok(())
}

async fn dispatch_key(cdp: &mut Cdp, key: &Key) -> Result<(), String> {
    let timeout = Duration::from_secs(3);
    cdp.call("Input.dispatchKeyEvent", key.down_params(), timeout)
        .await?;
    cdp.call("Input.dispatchKeyEvent", key.up_params(), timeout)
        .await?;
    Ok(())
}

async fn wait_for(cdp: &mut Cdp, expression: String, deadline: Instant) -> Result<bool, String> {
    let mut last_error: Option<String> = None;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            // The page never answered within the check deadline: report that,
            // not a plain "not found".
            return match last_error {
                Some(error) => Err(error),
                None => Ok(false),
            };
        }
        match evaluate(
            cdp,
            expression.clone(),
            remaining.min(Duration::from_secs(3)),
        )
        .await
        {
            Ok(value) => {
                last_error = None;
                if value.as_bool() == Some(true) {
                    return Ok(true);
                }
            }
            // A busy main thread can time out one evaluation (an ack plus the
            // poll repaints the page); the condition may still hold before the
            // deadline, so keep polling instead of failing the whole wait.
            Err(error) => last_error = Some(error),
        }
        tokio::time::sleep(WAIT_POLL).await;
    }
}

fn parse_version(product: &str) -> String {
    product
        .split_once('/')
        .map(|(_, version)| version.to_owned())
        .unwrap_or_else(|| product.to_owned())
}

fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(text.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => u32::from(byte - b'A'),
            b'a'..=b'z' => u32::from(byte - b'a') + 26,
            b'0'..=b'9' => u32::from(byte - b'0') + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        };
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(output)
}

/// Run one check. Infrastructure failures return `Unverifiable` (exit 2);
/// page/console/network/expectation failures produce evidence with `ok:false`
/// (exit 1).
pub async fn check(options: CheckOptions) -> Outcome {
    let started = Instant::now();
    let deadline = started + options.timeout;
    // Ctrl+C must not leave a headless browser behind. The watcher only knows
    // the PID, because the check owns the `Child`.
    tokio::spawn(async {
        if tokio::signal::ctrl_c().await.is_ok() {
            let pid = BROWSER_PID.load(Ordering::Relaxed);
            if pid != 0 {
                kill_pid(pid);
            }
            std::process::exit(130);
        }
    });
    let browser = match find_browser() {
        Ok(browser) => browser,
        Err(reason) => return Outcome::Unverifiable(reason),
    };
    let repo = project_root(&options.dir);
    let stale = match &options.candidate {
        Some(given) => match current_candidate(&repo) {
            Ok(Some(actual)) if actual == *given => false,
            Ok(Some(_)) => true,
            Ok(None) => true,
            Err(_) => true,
        },
        None => false,
    };
    let (mut process, port) = match BrowserProcess::launch(&browser, options.viewport).await {
        Ok(launched) => launched,
        Err(reason) => return Outcome::Unverifiable(reason),
    };
    let ws = match page_ws(port) {
        Ok(ws) => ws,
        Err(reason) => {
            drop(process);
            return Outcome::Unverifiable(reason);
        }
    };
    let mut cdp = match Cdp::connect(&ws).await {
        Ok(cdp) => cdp,
        Err(reason) => {
            drop(process);
            return Outcome::Unverifiable(reason);
        }
    };
    let mut collector = Collector::new();
    // The navigation itself failed (timeout or `ERR_*`): the browser is hung and
    // is killed before anything else; a missing load event alone is not that.
    let loaded;
    let navigation_failed;
    let mut checks: Vec<CheckRow> = Vec::new();
    let mut screenshot: Option<Vec<u8>> = None;

    let setup = async {
        for domain in [
            "Page.enable",
            "Runtime.enable",
            "Log.enable",
            "Network.enable",
        ] {
            cdp.call(domain, json!({}), Duration::from_secs(5)).await?;
        }
        cdp.call(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": options.viewport.w,
                "height": options.viewport.h,
                "deviceScaleFactor": 1,
                "mobile": false,
            }),
            Duration::from_secs(5),
        )
        .await?;
        Ok::<(), CdpError>(())
    }
    .await;
    match setup {
        Ok(()) => {
            let navigation = navigate_and_load(
                &mut cdp,
                &options.url.navigate,
                deadline,
                options.ignore_console,
                &mut collector,
            )
            .await;
            loaded = navigation.loaded;
            navigation_failed = navigation.failed;
        }
        Err(error) => {
            loaded = false;
            navigation_failed = true;
            collector.problem(format!("CDP: {error}"));
        }
    }
    for event in cdp.take_events() {
        collector.handle(&event, options.ignore_console);
    }

    // A navigation that never loaded leaves a hung browser: kill the tree now
    // (the harness would otherwise time out and orphan it) and fail fast. The
    // expectations still run, against a dead page, so the evidence says why.
    if navigation_failed {
        process.kill();
    }

    // Optional waits: polling an expression, never injecting a script.
    for wait in &options.waits {
        let (kind, value, expression) = match wait {
            Wait::Selector(selector) => (
                "wait-selector",
                selector.clone(),
                selector_expression(selector),
            ),
            Wait::Text(text) => ("wait-text", text.clone(), text_expression(text)),
        };
        // A page that never loaded cannot satisfy a wait: the row still says
        // so, so the evidence keeps the same shape as a slow page.
        let ok = if navigation_failed {
            false
        } else {
            match wait_for(&mut cdp, expression, deadline).await {
                Ok(ok) => ok,
                Err(error) => {
                    collector.problem(format!("{kind}: {error}"));
                    false
                }
            }
        };
        checks.push(CheckRow {
            kind: kind.to_owned(),
            value: bounded_text(&value, MAX_TEXT),
            ok,
        });
        if !ok {
            collector.problem(format!(
                "{kind}: no apareció '{}'",
                bounded_text(&value, 80)
            ));
        }
    }
    cdp.drain(DRAIN).await;
    for event in cdp.take_events() {
        collector.handle(&event, options.ignore_console);
    }

    // Real pointer input and keys, in the order given, before the expectations.
    for selector in options.clicks.iter().filter(|_| !navigation_failed) {
        let point = evaluate(
            &mut cdp,
            click_point_expression(selector),
            Duration::from_secs(3),
        )
        .await
        .ok()
        .and_then(|value| Some((value.get("x")?.as_f64()?, value.get("y")?.as_f64()?)));
        let ok = match point {
            Some((x, y)) => dispatch_click(&mut cdp, x, y).await.is_ok(),
            None => false,
        };
        checks.push(CheckRow {
            kind: "click".to_owned(),
            value: bounded_text(selector, MAX_TEXT),
            ok,
        });
        if !ok {
            collector.problem(format!(
                "clic: no se pudo pulsar {}",
                bounded_text(selector, 80)
            ));
        }
    }

    for key in options.presses.iter().filter(|_| !navigation_failed) {
        let ok = dispatch_key(&mut cdp, key).await.is_ok();
        checks.push(CheckRow {
            kind: "press".to_owned(),
            value: bounded_text(&key.name, MAX_TEXT),
            ok,
        });
        if !ok {
            collector.problem(format!(
                "tecla: no se pudo pulsar {}",
                bounded_text(&key.name, 40)
            ));
        }
    }
    // Waits that belong after the keys (a search result painted by Enter) and
    // before a click that would otherwise race the layout change.
    for wait in &options.waits_after {
        let (kind, value, expression) = match wait {
            Wait::Selector(selector) => (
                "wait-after-selector",
                selector.clone(),
                selector_expression(selector),
            ),
            Wait::Text(text) => ("wait-after-text", text.clone(), text_expression(text)),
        };
        let ok = if navigation_failed {
            false
        } else {
            match wait_for(&mut cdp, expression, deadline).await {
                Ok(ok) => ok,
                Err(error) => {
                    collector.problem(format!("{kind}: {error}"));
                    false
                }
            }
        };
        checks.push(CheckRow {
            kind: kind.to_owned(),
            value: bounded_text(&value, MAX_TEXT),
            ok,
        });
        if !ok {
            collector.problem(format!(
                "{kind}: no apareció '{}'",
                bounded_text(&value, 80)
            ));
        }
    }
    // A click waits for its element: a row can appear after the request.
    for selector in options.clicks_after.iter().filter(|_| !navigation_failed) {
        let point = click_point(&mut cdp, selector, deadline).await;
        let ok = match point {
            Some((x, y)) => dispatch_click(&mut cdp, x, y).await.is_ok(),
            None => false,
        };
        checks.push(CheckRow {
            kind: "click".to_owned(),
            value: bounded_text(selector, MAX_TEXT),
            ok,
        });
        if !ok {
            collector.problem(format!(
                "clic: no se pudo pulsar {}",
                bounded_text(selector, 80)
            ));
        }
    }
    for (x, y) in options.clicks_at.iter().filter(|_| !navigation_failed) {
        let ok = dispatch_click(&mut cdp, *x, *y).await.is_ok();
        checks.push(CheckRow {
            kind: "click-at".to_owned(),
            value: format!("{x},{y}"),
            ok,
        });
        if !ok {
            collector.problem(format!("click-at: no se pudo pulsar {x},{y}"));
        }
    }
    if options.wait_ms > 0 {
        tokio::time::sleep(Duration::from_millis(options.wait_ms)).await;
    }
    cdp.drain(DRAIN).await;
    for event in cdp.take_events() {
        collector.handle(&event, options.ignore_console);
    }

    // Expectations evaluated at the end, once the document is stable.
    for expect in &options.expects {
        match expect {
            Expect::Selector(selector) => {
                let ok = evaluate(
                    &mut cdp,
                    selector_expression(selector),
                    Duration::from_secs(3),
                )
                .await
                .ok()
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
                checks.push(CheckRow {
                    kind: "selector".to_owned(),
                    value: bounded_text(selector, MAX_TEXT),
                    ok,
                });
                if !ok {
                    collector.problem(format!("selector ausente: {}", bounded_text(selector, 80)));
                }
            }
            Expect::Visible(selector) | Expect::Hidden(selector) => {
                let visible = evaluate(
                    &mut cdp,
                    visible_expression(selector),
                    Duration::from_secs(3),
                )
                .await
                .ok()
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
                let want = matches!(expect, Expect::Visible(_));
                let ok = visible == want;
                checks.push(CheckRow {
                    kind: if want { "visible" } else { "hidden" }.to_owned(),
                    value: bounded_text(selector, MAX_TEXT),
                    ok,
                });
                if !ok {
                    collector.problem(format!(
                        "{}: {}",
                        if want { "no visible" } else { "visible" },
                        bounded_text(selector, 80)
                    ));
                }
            }
            Expect::Title(text) => {
                let ok = evaluate(&mut cdp, title_expression(text), Duration::from_secs(3))
                    .await
                    .ok()
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false);
                checks.push(CheckRow {
                    kind: "title".to_owned(),
                    value: bounded_text(text, MAX_TEXT),
                    ok,
                });
                if !ok {
                    collector.problem(format!("título: se esperaba {}", bounded_text(text, 80)));
                }
            }
            Expect::Text(text) => {
                let ok = evaluate(&mut cdp, text_expression(text), Duration::from_secs(3))
                    .await
                    .ok()
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false);
                checks.push(CheckRow {
                    kind: "text".to_owned(),
                    value: bounded_text(text, MAX_TEXT),
                    ok,
                });
                if !ok {
                    collector.problem(format!("texto ausente: {}", bounded_text(text, 80)));
                }
            }
        }
    }
    if let Some(status) = options.status {
        let ok = collector.main_status == Some(status);
        checks.push(CheckRow {
            kind: "status".to_owned(),
            value: status.to_string(),
            ok,
        });
    }

    if options.screenshot {
        match cdp
            .call(
                "Page.captureScreenshot",
                json!({ "format": "png", "fromSurface": true }),
                Duration::from_secs(10),
            )
            .await
        {
            Ok(result) => {
                if let Some(data) = result["data"].as_str() {
                    screenshot = decode_base64(data);
                }
                if screenshot.is_none() {
                    collector.problem("screenshot no disponible".to_owned());
                }
            }
            Err(error) => collector.problem(format!("screenshot: {error}")),
        }
    }

    let title = evaluate(
        &mut cdp,
        "document.title".to_owned(),
        Duration::from_secs(3),
    )
    .await
    .ok()
    .and_then(|value| value.as_str().map(str::to_owned))
    .unwrap_or_default();
    let final_href = evaluate(&mut cdp, "location.href".to_owned(), Duration::from_secs(3))
        .await
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned));
    let final_url = final_href
        .as_deref()
        .and_then(storable_url)
        .or_else(|| collector.final_url.as_deref().and_then(storable_url))
        .unwrap_or_else(|| options.url.clean.clone());

    cdp.drain(DRAIN).await;
    for event in cdp.take_events() {
        collector.handle(&event, options.ignore_console);
    }

    let version = cdp
        .call("Browser.getVersion", json!({}), Duration::from_secs(3))
        .await
        .ok()
        .and_then(|value| value["product"].as_str().map(parse_version))
        .unwrap_or_else(|| "desconocida".to_owned());
    let _ = cdp
        .call(
            "Browser.setDownloadBehavior",
            json!({ "behavior": "deny", "eventsEnabled": false }),
            Duration::from_secs(2),
        )
        .await;
    // Kill the tree while the browser that spawned it is still alive: after a
    // graceful `Browser.close` the parent is gone and `taskkill /T` no longer
    // reaches the renderers, which then pile up in the runner. Every check
    // ends here, successful or not.
    process.kill();
    cdp.close().await;
    drop(process);

    let expectations_ok = checks.iter().all(|check| check.ok);
    let status_ok = options
        .status
        .is_none_or(|status| collector.main_status == Some(status));
    if !status_ok {
        collector.problem(format!(
            "status: se esperaba {}, llegó {}",
            options.status.unwrap_or(0),
            collector
                .main_status
                .map_or_else(|| "ninguno".to_owned(), |value| value.to_string())
        ));
    }
    let console_ok = options.ignore_console || !collector.console_error;
    let network_ok = !collector.network_failed;
    let ok =
        loaded && !collector.exceptions && console_ok && network_ok && expectations_ok && status_ok;
    if !loaded {
        collector.problem("carga: no se recibió loadEventFired".to_owned());
    }
    let evidence = Evidence {
        schema: evidence::SCHEMA.to_owned(),
        at: evidence::now_parts().0,
        url: options.url.clean.clone(),
        final_url,
        title: bounded_text(&title, MAX_TEXT),
        viewport: options.viewport,
        browser: BrowserInfo {
            name: browser.name.clone(),
            version,
        },
        candidate: options.candidate.clone(),
        stale,
        ok,
        duration_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        checks,
        console: collector.console,
        network: collector.network,
        screenshot: None,
        ignored_console: options.ignore_console,
        problems: collector.problems,
    };
    match evidence.write(&options.dir, &repo, screenshot.as_deref()) {
        Ok(written) => Outcome::Checked(written),
        Err(reason) => Outcome::Unverifiable(format!("no se pudo guardar la evidencia: {reason}")),
    }
}

/// The stale warning shown in text mode and on stderr in JSON mode.
pub fn stale_warning(candidate: Option<&str>, stale: bool) -> Option<String> {
    if !stale {
        return None;
    }
    let id8 = candidate
        .map(|candidate| candidate.chars().take(8).collect::<String>())
        .unwrap_or_default();
    Some(if id8.is_empty() {
        "el repo no tiene candidato; la evidencia queda stale".to_owned()
    } else {
        format!("el candidato {id8} no coincide; la evidencia queda stale")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_tries_google_chrome_before_the_chromium_snap() {
        let position = |name: &str| PATH_BROWSERS.iter().position(|entry| *entry == name);
        let chrome = position("google-chrome").expect("google-chrome");
        let chromium = position("chromium").expect("chromium");
        assert!(chrome < chromium, "{PATH_BROWSERS:?}");
        // Windows keeps Edge first and Chrome next: no reorder there.
        assert_eq!(PATH_BROWSERS[0], "msedge");
        assert_eq!(PATH_BROWSERS[1], "chrome");
        assert_eq!(PATH_BROWSERS.len(), 4, "{PATH_BROWSERS:?}");
    }

    #[test]
    fn devtools_active_port_needs_both_lines() {
        assert_eq!(
            parse_devtools_port("9222\n/devtools/browser/abc\n"),
            Some((9222, "/devtools/browser/abc".to_owned()))
        );
        assert_eq!(parse_devtools_port("9222\n"), None);
        assert_eq!(parse_devtools_port("no\n/devtools/browser/abc"), None);
        assert_eq!(parse_devtools_port(""), None);
    }

    #[test]
    fn urls_are_restricted_and_cleaned() {
        assert!(parse_url("http://127.0.0.1:8080/a?b=1#c", false).is_ok());
        assert_eq!(
            parse_url("http://127.0.0.1:8080/a?b=1#c", false)
                .unwrap()
                .clean,
            "http://127.0.0.1:8080/a"
        );
        assert!(parse_url("http://example.com/", false).is_err());
        assert!(parse_url("http://example.com/", true).is_ok());
        assert!(parse_url("file:///etc/passwd", true).is_err());
        assert!(parse_url("data:text/html,x", true).is_err());
        assert!(parse_url("about:blank", true).is_err());
        assert!(parse_url("ftp://example.com/", true).is_err());
        assert!(parse_url("javascript:alert(1)", true).is_err());
        assert!(parse_url("http://user@host/", true).is_err());
        assert!(parse_url("http://[::1]:8080/", false).is_ok());
        assert!(parse_url("http://host:no/", true).is_err());
        assert_eq!(
            clean_url("http://user:pass@example.com/a?b=1#c"),
            "http://example.com/a"
        );
    }

    #[test]
    fn stale_warning_names_the_candidate_or_the_missing_one() {
        assert!(stale_warning(Some("abcdef1234567890"), true)
            .unwrap()
            .contains("abcdef12"));
        assert!(stale_warning(None, true)
            .unwrap()
            .contains("no tiene candidato"));
        assert!(stale_warning(Some("abcdef12"), false).is_none());
    }

    #[test]
    fn viewport_is_bounded() {
        let viewport = parse_viewport("1280x800").expect("viewport");
        assert_eq!((viewport.w, viewport.h), (1280, 800));
        assert!(parse_viewport("100x800").is_err());
        assert!(parse_viewport("1280-800").is_err());
    }

    #[test]
    fn click_at_parses_two_finite_non_negative_numbers() {
        assert_eq!(parse_click_at("4,4").unwrap(), (4.0, 4.0));
        assert_eq!(parse_click_at(" 10.5 , 20 ").unwrap(), (10.5, 20.0));
        assert_eq!(parse_click_at("0,0").unwrap(), (0.0, 0.0));
        for bad in [
            "", "4", "a,b", "4,", ",4", "4,4,4", "-1,2", "4,-1", "NaN,2", "4,inf",
        ] {
            assert!(parse_click_at(bad).is_err(), "{bad:?} debía fallar");
        }
    }

    #[test]
    fn network_rows_drop_query_fragment_and_credentials() {
        let (host, path) = sanitize_network("http://user:pass@example.com:8080/a/b?c=1#d");
        assert_eq!(host, "example.com");
        assert_eq!(path, "/a/b");
        let (_, path) = sanitize_network("http://example.com?x=1");
        assert_eq!(path, "/");
    }

    #[test]
    fn favicon_responses_are_identified_without_ignoring_other_assets() {
        assert!(is_favicon("http://127.0.0.1:1/favicon.ico?x=1"));
        assert!(is_favicon("http://127.0.0.1:1/FAVICON.ICO"));
        assert!(!is_favicon("http://127.0.0.1:1/missing.png"));
        assert!(!is_favicon("http://127.0.0.1:1/icons/favicon.ico"));
    }

    #[test]
    fn a_readonly_profile_is_cleaned_without_a_shell() {
        let root = std::env::temp_dir().join(format!(
            "harpe-cleanup-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(root.join("nested")).expect("profile");
        let file = root.join("nested").join("Cache");
        fs::write(&file, b"x").expect("cache");
        let mut permissions = fs::metadata(&file).expect("metadata").permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).expect("readonly");
        assert!(cleanup_profile(&root).is_ok());
        assert!(!root.exists());
    }

    #[test]
    fn base64_round_trip_for_the_screenshot() {
        assert_eq!(decode_base64("aGVsbG8=").unwrap(), b"hello");
    }

    use cdp::CdpError;
    use std::collections::VecDeque;

    #[derive(Debug, Clone)]
    enum FakeCall {
        Call {
            method: String,
            params: Value,
            timeout: Duration,
        },
        Wait {
            method: String,
            timeout: Duration,
        },
        TakeEvents,
    }

    /// A scripted [`CdpDriver`]: each method pops its next reply and every
    /// call, wait and drain is recorded with the timeout it received.
    #[derive(Default)]
    struct FakeDriver {
        navigate: VecDeque<Result<Value, CdpError>>,
        waits: VecDeque<Result<Value, CdpError>>,
        evaluates: VecDeque<Result<Value, CdpError>>,
        events: VecDeque<Vec<Value>>,
        log: Vec<FakeCall>,
    }

    impl FakeDriver {
        fn new() -> Self {
            Self::default()
        }

        fn navigate(mut self, replies: impl IntoIterator<Item = Result<Value, CdpError>>) -> Self {
            self.navigate = replies.into_iter().collect();
            self
        }

        fn waits(mut self, replies: impl IntoIterator<Item = Result<Value, CdpError>>) -> Self {
            self.waits = replies.into_iter().collect();
            self
        }

        fn evaluates(mut self, replies: impl IntoIterator<Item = Result<Value, CdpError>>) -> Self {
            self.evaluates = replies.into_iter().collect();
            self
        }

        fn events(mut self, batches: impl IntoIterator<Item = Vec<Value>>) -> Self {
            self.events = batches.into_iter().collect();
            self
        }

        fn methods(&self) -> Vec<&str> {
            self.log
                .iter()
                .map(|call| match call {
                    FakeCall::Call { method, .. } => method.as_str(),
                    FakeCall::Wait { method, .. } => method.as_str(),
                    FakeCall::TakeEvents => "take_events",
                })
                .collect()
        }

        fn timeouts(&self) -> Vec<Duration> {
            self.log
                .iter()
                .filter_map(|call| match call {
                    FakeCall::Call { timeout, .. } | FakeCall::Wait { timeout, .. } => {
                        Some(*timeout)
                    }
                    FakeCall::TakeEvents => None,
                })
                .collect()
        }
    }

    impl CdpDriver for FakeDriver {
        async fn call(
            &mut self,
            method: &str,
            params: Value,
            timeout: Duration,
        ) -> Result<Value, CdpError> {
            self.log.push(FakeCall::Call {
                method: method.to_owned(),
                params: params.clone(),
                timeout,
            });
            match method {
                "Page.navigate" => self.navigate.pop_front().expect("guion de navigate"),
                "Runtime.evaluate" => self.evaluates.pop_front().expect("guion de evaluate"),
                other => panic!("llamada inesperada: {other}"),
            }
        }

        async fn wait_event(&mut self, method: &str, timeout: Duration) -> Result<Value, CdpError> {
            self.log.push(FakeCall::Wait {
                method: method.to_owned(),
                timeout,
            });
            assert_eq!(method, "Page.loadEventFired");
            self.waits.pop_front().expect("guion de wait_event")
        }

        fn take_events(&mut self) -> Vec<Value> {
            self.log.push(FakeCall::TakeEvents);
            self.events.pop_front().unwrap_or_default()
        }
    }

    fn nav_ok() -> Result<Value, CdpError> {
        Ok(json!({}))
    }

    fn nav_timeout() -> Result<Value, CdpError> {
        Err(CdpError::Timeout("CDP Page.navigate: timeout".to_owned()))
    }

    fn load_ok() -> Result<Value, CdpError> {
        Ok(json!({"method": "Page.loadEventFired", "params": {}}))
    }

    fn wait_timeout() -> Result<Value, CdpError> {
        Err(CdpError::Timeout(
            "timeout esperando Page.loadEventFired".to_owned(),
        ))
    }

    fn ready(state: &str) -> Result<Value, CdpError> {
        Ok(json!({"result": {"value": state}}))
    }

    #[tokio::test]
    async fn navigate_retries_once_on_timeout_and_keeps_the_first_problem() {
        let old_event = json!({
            "method": "Runtime.consoleAPICalled",
            "params": {"type": "log", "args": [{"value": "intento viejo"}]}
        });
        let mut fake = FakeDriver::new()
            .navigate([nav_timeout(), nav_ok()])
            .waits([load_ok()])
            .events([vec![old_event]]);
        let mut collector = Collector::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        let result = navigate_and_load(
            &mut fake,
            "http://127.0.0.1/x",
            deadline,
            false,
            &mut collector,
        )
        .await;
        assert!(result.loaded);
        assert!(!result.failed);
        assert_eq!(
            fake.methods(),
            vec![
                "Page.navigate",
                "take_events",
                "Page.navigate",
                "Page.loadEventFired"
            ]
        );
        assert_eq!(
            collector.problems,
            vec!["CDP: CDP Page.navigate: timeout (intento 1 de 2; se reintenta)"]
        );
        // The queued event of the timed-out attempt reached the collector
        // before the retry, not the new attempt's load wait.
        assert_eq!(collector.console.len(), 1);
        assert_eq!(collector.console[0].text, "intento viejo");
    }

    #[tokio::test]
    async fn navigate_gives_up_after_two_timeouts() {
        let mut fake = FakeDriver::new().navigate([nav_timeout(), nav_timeout()]);
        let mut collector = Collector::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        let result = navigate_and_load(
            &mut fake,
            "http://127.0.0.1/x",
            deadline,
            false,
            &mut collector,
        )
        .await;
        assert!(!result.loaded);
        assert!(result.failed);
        assert_eq!(
            fake.methods(),
            vec!["Page.navigate", "take_events", "Page.navigate"]
        );
        assert_eq!(
            collector.problems,
            vec![
                "CDP: CDP Page.navigate: timeout (intento 1 de 2; se reintenta)",
                "CDP: CDP Page.navigate: timeout",
            ]
        );
    }

    #[tokio::test]
    async fn navigate_does_not_retry_real_errors_or_closed_connections() {
        let deadline = Instant::now() + Duration::from_secs(30);
        // A closed connection or protocol error on the call: no retry.
        let mut fake = FakeDriver::new().navigate([Err(CdpError::Other(
            "CDP Page.navigate: conexión cerrada".to_owned(),
        ))]);
        let mut collector = Collector::new();
        let result = navigate_and_load(
            &mut fake,
            "http://127.0.0.1/x",
            deadline,
            false,
            &mut collector,
        )
        .await;
        assert!(!result.loaded);
        assert!(result.failed);
        assert_eq!(fake.methods(), vec!["Page.navigate"]);
        assert_eq!(
            collector.problems,
            vec!["CDP: CDP Page.navigate: conexión cerrada"]
        );

        // `errorText` from the browser: no retry and no load wait.
        let mut fake =
            FakeDriver::new().navigate([Ok(json!({"errorText": "net::ERR_NAME_NOT_RESOLVED"}))]);
        let mut collector = Collector::new();
        let result = navigate_and_load(
            &mut fake,
            "http://127.0.0.1/x",
            deadline,
            false,
            &mut collector,
        )
        .await;
        assert!(!result.loaded);
        assert!(result.failed);
        assert_eq!(fake.methods(), vec!["Page.navigate"]);
        assert_eq!(
            collector.problems,
            vec!["carga: net::ERR_NAME_NOT_RESOLVED"]
        );

        // A non-timeout wait error (closed connection) does not probe readyState.
        let mut fake = FakeDriver::new()
            .navigate([nav_ok()])
            .waits([Err(CdpError::Other("conexión CDP cerrada".to_owned()))]);
        let mut collector = Collector::new();
        let result = navigate_and_load(
            &mut fake,
            "http://127.0.0.1/x",
            deadline,
            false,
            &mut collector,
        )
        .await;
        assert!(!result.loaded);
        assert!(!result.failed);
        assert_eq!(fake.methods(), vec!["Page.navigate", "Page.loadEventFired"]);
        assert_eq!(collector.problems, vec!["carga: conexión CDP cerrada"]);
    }

    #[tokio::test]
    async fn navigate_does_not_retry_without_room_in_the_deadline() {
        let mut fake = FakeDriver::new().navigate([nav_timeout()]);
        let mut collector = Collector::new();
        let deadline = Instant::now() + Duration::from_millis(400);
        let result = navigate_and_load(
            &mut fake,
            "http://127.0.0.1/x",
            deadline,
            false,
            &mut collector,
        )
        .await;
        assert!(!result.loaded);
        assert!(result.failed);
        assert_eq!(fake.methods(), vec!["Page.navigate"]);
        assert_eq!(collector.problems, vec!["CDP: CDP Page.navigate: timeout"]);
        let timeout = fake.timeouts()[0];
        assert!(timeout <= Duration::from_millis(400), "{timeout:?}");
        assert!(timeout < NAVIGATE_TIMEOUT, "{timeout:?}");
    }

    #[tokio::test]
    async fn load_falls_back_to_complete_ready_state() {
        let mut fake = FakeDriver::new()
            .navigate([nav_ok()])
            .waits([wait_timeout()])
            .evaluates([ready("complete")]);
        let mut collector = Collector::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        let result = navigate_and_load(
            &mut fake,
            "http://127.0.0.1/x",
            deadline,
            false,
            &mut collector,
        )
        .await;
        assert!(result.loaded);
        assert!(!result.failed);
        assert_eq!(
            fake.methods(),
            vec!["Page.navigate", "Page.loadEventFired", "Runtime.evaluate"]
        );
        assert_eq!(
            collector.problems,
            vec!["carga: loadEventFired no llegó; document.readyState=complete"]
        );
        match &fake.log[2] {
            FakeCall::Call { params, .. } => {
                assert_eq!(params["expression"], "document.readyState")
            }
            other => panic!("se esperaba Runtime.evaluate: {other:?}"),
        }
    }

    #[tokio::test]
    async fn ready_state_interactive_keeps_waiting_for_the_event() {
        let mut fake = FakeDriver::new()
            .navigate([nav_ok()])
            .waits([wait_timeout(), wait_timeout(), load_ok()])
            .evaluates([ready("interactive"), ready("loading")]);
        let mut collector = Collector::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        let result = navigate_and_load(
            &mut fake,
            "http://127.0.0.1/x",
            deadline,
            false,
            &mut collector,
        )
        .await;
        assert!(result.loaded);
        assert!(!result.failed);
        assert_eq!(
            fake.methods(),
            vec![
                "Page.navigate",
                "Page.loadEventFired",
                "Runtime.evaluate",
                "Page.loadEventFired",
                "Runtime.evaluate",
                "Page.loadEventFired"
            ]
        );
        assert!(collector.problems.is_empty(), "{:?}", collector.problems);
    }

    #[tokio::test]
    async fn probe_failure_does_not_fail_the_load_by_itself() {
        let mut fake = FakeDriver::new()
            .navigate([nav_ok()])
            .waits([wait_timeout(), wait_timeout(), load_ok()])
            .evaluates([
                Err(CdpError::Timeout(
                    "CDP Runtime.evaluate: timeout".to_owned(),
                )),
                Err(CdpError::Other(
                    "CDP Runtime.evaluate: conexión cerrada".to_owned(),
                )),
            ]);
        let mut collector = Collector::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        let result = navigate_and_load(
            &mut fake,
            "http://127.0.0.1/x",
            deadline,
            false,
            &mut collector,
        )
        .await;
        assert!(result.loaded);
        assert!(!result.failed);
        assert_eq!(
            fake.methods(),
            vec![
                "Page.navigate",
                "Page.loadEventFired",
                "Runtime.evaluate",
                "Page.loadEventFired",
                "Runtime.evaluate",
                "Page.loadEventFired"
            ]
        );
        assert!(collector.problems.is_empty(), "{:?}", collector.problems);
    }

    #[tokio::test]
    async fn a_normal_load_makes_no_probe_calls() {
        let mut fake = FakeDriver::new().navigate([nav_ok()]).waits([load_ok()]);
        let mut collector = Collector::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        let result = navigate_and_load(
            &mut fake,
            "http://127.0.0.1/x",
            deadline,
            false,
            &mut collector,
        )
        .await;
        assert!(result.loaded);
        assert!(!result.failed);
        assert_eq!(fake.methods(), vec!["Page.navigate", "Page.loadEventFired"]);
        assert!(
            fake.log.iter().all(|call| !matches!(
                call,
                FakeCall::Call { method, .. } if method == "Runtime.evaluate"
            )),
            "camino verde sin sonda: {:?}",
            fake.methods()
        );
        assert!(collector.problems.is_empty(), "{:?}", collector.problems);
    }

    #[tokio::test]
    async fn every_wait_is_bounded_by_the_remaining_deadline() {
        // Short deadline: every timeout is capped by what is left, and the
        // retry drains queued events before its second Page.navigate.
        let mut fake = FakeDriver::new()
            .navigate([nav_timeout(), nav_ok()])
            .waits([wait_timeout(), load_ok()])
            .evaluates([ready("interactive")])
            .events([vec![]]);
        let mut collector = Collector::new();
        let deadline = Instant::now() + Duration::from_millis(1500);
        let result = navigate_and_load(
            &mut fake,
            "http://127.0.0.1/x",
            deadline,
            false,
            &mut collector,
        )
        .await;
        assert!(result.loaded);
        let methods = fake.methods();
        assert_eq!(
            methods,
            vec![
                "Page.navigate",
                "take_events",
                "Page.navigate",
                "Page.loadEventFired",
                "Runtime.evaluate",
                "Page.loadEventFired"
            ]
        );
        let timeouts = fake.timeouts();
        assert_eq!(timeouts.len(), 5);
        for timeout in &timeouts {
            assert!(
                *timeout <= Duration::from_millis(1500),
                "timeout {timeout:?} excede el deadline de 1,5 s"
            );
        }
        assert!(timeouts[0] < NAVIGATE_TIMEOUT, "{:?}", timeouts[0]);
        assert!(timeouts[2] < LOAD_SLICE, "{:?}", timeouts[2]);
        assert!(timeouts[3] < READY_PROBE_TIMEOUT, "{:?}", timeouts[3]);

        // Long deadline: each wait is capped by its own constant.
        let mut fake = FakeDriver::new()
            .navigate([nav_timeout(), nav_ok()])
            .waits([wait_timeout(), load_ok()])
            .evaluates([ready("interactive")])
            .events([vec![]]);
        let mut collector = Collector::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        let result = navigate_and_load(
            &mut fake,
            "http://127.0.0.1/x",
            deadline,
            false,
            &mut collector,
        )
        .await;
        assert!(result.loaded);
        let timeouts = fake.timeouts();
        assert_eq!(timeouts[0], NAVIGATE_TIMEOUT, "{:?}", timeouts[0]);
        assert_eq!(timeouts[1], NAVIGATE_TIMEOUT, "{:?}", timeouts[1]);
        assert_eq!(timeouts[2], LOAD_SLICE, "{:?}", timeouts[2]);
        assert_eq!(timeouts[3], READY_PROBE_TIMEOUT, "{:?}", timeouts[3]);
        assert_eq!(timeouts[4], LOAD_SLICE, "{:?}", timeouts[4]);
    }
}

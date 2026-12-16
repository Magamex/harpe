//! Real `harpe browser check` against a local HTTP server (no external network).

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Mutex;

/// Each check launches a real browser; running five at once under verify-all
/// can starve the CDP startup. Serialize the tests instead of raising the
/// engine's 10 s DevTools deadline.
static SERIAL: Mutex<()> = Mutex::new(());

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harpe-browser-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(path.join(".harpe")).expect("temp");
        Self { path }
    }

    fn dir(&self) -> PathBuf {
        self.path.join(".harpe")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct LocalServer {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl LocalServer {
    fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        listener.set_nonblocking(true).expect("nonblocking");
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    // Chrome opens helper connections (preconnect, favicon);
                    // handling them on the accept loop would stall the page.
                    Ok((stream, _)) => {
                        std::thread::spawn(move || handle_connection(stream));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        });
        Self {
            port,
            stop,
            handle: Some(handle),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}

impl Drop for LocalServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handle_connection(mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let mut raw = Vec::new();
    let mut buffer = [0u8; 1024];
    while !raw.windows(4).any(|window| window == b"\r\n\r\n") {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(count) => raw.extend_from_slice(&buffer[..count]),
        }
    }
    // A preconnect that never sent a request (or a request split past the
    // timeout) must not receive a default page: Chrome would take it as the
    // answer to a request it sends right after.
    if !raw.windows(4).any(|window| window == b"\r\n\r\n") {
        return;
    }
    let request = String::from_utf8_lossy(&raw);
    let path = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/")
        .split('?')
        .next()
        .unwrap_or("/")
        .to_owned();
    // A resource that accepts the connection and never answers: the page's
    // load event never fires and `document.readyState` never reaches complete.
    if path == "/never" {
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    let (status, body) = match path.as_str() {
        "/" => (200, main_page()),
        "/clean" => (200, clean_page()),
        "/slow" => (200, slow_page()),
        "/hang" => (200, hang_page()),
        "/at" => (200, at_page()),
        "/keys" => (200, keys_page()),
        "/redirect" => (302, String::new()),
        "/final" => (200, clean_page()),
        "/status500" => (500, "<html><body>error</body></html>".to_owned()),
        _ => (404, "not found".to_owned()),
    };
    let reason = match status {
        200 => "OK",
        302 => "Found",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "OK",
    };
    let mut response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if status == 302 {
        response.push_str("Location: /final\r\n");
    }
    response.push_str("\r\n");
    response.push_str(&body);
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn main_page() -> String {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "<!doctype html><html><head><title>Login</title></head><body>\
         <h1>hola mundo</h1><div id=\"form\">form</div>\
         <script>console.error('boom')</script>\
         <img src=\"/missing.png?cache={nonce}\" alt=\"missing\"></body></html>"
    )
}

fn clean_page() -> String {
    "<!doctype html><html><head><title>Clean</title></head><body>\
     <h1>hola mundo</h1><div id=\"form\">form</div></body></html>"
        .to_owned()
}

fn slow_page() -> String {
    "<!doctype html><html><head><title>Slow</title></head><body>\
     <div id=\"start\">start</div>\
     <script>setTimeout(function(){var d=document.createElement('div');d.id='late';d.textContent='late';document.body.appendChild(d);},300);</script>\
     </body></html>"
        .to_owned()
}

fn hang_page() -> String {
    "<!doctype html><html><head><title>Hang</title></head><body>\
     <div id=\"start\">start</div>\
     <img src=\"/never\" alt=\"hung\"></body></html>"
        .to_owned()
}

fn at_page() -> String {
    "<!doctype html><html><head><title>At</title></head><body style=\"margin:0\">\
     <div id=\"result\">no</div>\
     <script>document.addEventListener('click', function (event) { \
       document.getElementById('result').textContent = 'click ' + Math.round(event.clientX) + ',' + Math.round(event.clientY); \
     });</script></body></html>"
        .to_owned()
}

fn keys_page() -> String {
    "<!doctype html><html><head><title>Keys</title></head><body>\
     <input id=\"focus\" aria-label=\"foco\">\
     <div id=\"keys\"></div>\
     <script>\
     document.addEventListener('keydown', function (event) {\
       var box = document.getElementById('keys');\
       box.textContent += event.key === 'Enter' ? 'Enter' : event.key;\
     });\
     </script></body></html>"
        .to_owned()
}

fn harpe(args: &[&str]) -> Output {
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_harpe"))
            .args(args)
            .output()
            .expect("harpe")
    };
    let first = run();
    // A transient DevTools startup timeout is exit 2. Retry it once so the
    // suite reports engine failures, not machine load. Real check verdicts
    // (0/1) and deterministic exit 2 cases are not retried differently.
    if first.status.code() == Some(2) {
        run()
    } else {
        first
    }
}

/// AC-2: a navigation that never loads must fail the check fast and leave no
/// browser behind: the tree is killed instead of hanging with the harness. A
/// wait that can never match is reported in the evidence, not hidden.
#[test]
fn a_navigation_that_never_loads_fails_fast_and_leaves_no_profile() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    // A server that accepts the connection and never answers.
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().flatten() {
            held.push(stream);
        }
    });
    let temp = TempDir::new("blackhole");
    let profiles = temp.path.join("profiles");
    let started = std::time::Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .env("HARPE_PROFILE_ROOT", &profiles)
        .args([
            "browser",
            "check",
            "--url",
            &format!("http://127.0.0.1:{port}/x"),
            "--dir",
            temp.dir().to_str().expect("dir"),
            "--wait-selector",
            "#inexistente",
            "--json",
            "--timeout",
            "20",
        ])
        .output()
        .expect("harpe");
    let elapsed = started.elapsed();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(elapsed < Duration::from_secs(60), "{elapsed:?}");
    // The unreal wait is the first row and it failed: the evidence says why.
    let value = evidence(&output);
    assert_eq!(value["ok"], false, "{value}");
    assert_eq!(value["checks"][0]["kind"], "wait-selector", "{value}");
    assert_eq!(value["checks"][0]["ok"], false, "{value}");
    // The profile is only removed once the process tree is gone.
    let left: Vec<String> = fs::read_dir(&profiles)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with("harpe-cdp-"))
                .collect()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
}

/// AC-3: a page whose load event never fires because a resource is hung is
/// still a failure: `readyState` never reaches complete, the check ends at its
/// deadline and no profile is left behind.
#[test]
fn a_page_with_a_hung_resource_still_fails() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let server = LocalServer::start();
    let temp = TempDir::new("hang");
    let profiles = temp.path.join("profiles");
    let started = std::time::Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .env("HARPE_PROFILE_ROOT", &profiles)
        .args([
            "browser",
            "check",
            "--url",
            &server.url("/hang"),
            "--dir",
            temp.dir().to_str().expect("dir"),
            "--json",
            "--timeout",
            "8",
        ])
        .output()
        .expect("harpe");
    let elapsed = started.elapsed();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(elapsed < Duration::from_secs(15), "{elapsed:?}");
    let value = evidence(&output);
    assert_eq!(value["ok"], false, "{value}");
    let problems = value["problems"].to_string();
    assert!(
        problems.contains("carga: timeout esperando Page.loadEventFired"),
        "{problems}"
    );
    let left: Vec<String> = fs::read_dir(&profiles)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with("harpe-cdp-"))
                .collect()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
}

fn check(server: &LocalServer, dir: &Path, extra: &[&str]) -> Output {
    let url = server.url("/clean");
    let mut args = vec![
        "browser",
        "check",
        "--url",
        url.as_str(),
        "--dir",
        dir.to_str().expect("dir"),
        "--json",
    ];
    args.extend_from_slice(extra);
    harpe(&args)
}

fn evidence(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).expect("evidence JSON")
}

fn browser_available() -> bool {
    harpe_tui::browser::find_browser().is_ok()
}

fn default_profiles() -> BTreeSet<String> {
    let Ok(entries) = fs::read_dir(std::env::temp_dir()) else {
        return BTreeSet::new();
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with("harpe-cdp-"))
        .collect()
}

fn skip_without_browser() -> bool {
    if browser_available() {
        return false;
    }
    eprintln!("sin navegador: test de browser omitido");
    true
}

#[test]
fn a_clean_page_is_ok_and_evidence_drops_query_and_headers() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let server = LocalServer::start();
    let temp = TempDir::new("ok");
    let profiles = temp.path.join("profiles");
    let before = default_profiles();
    let url = format!("{}?secret=1#frag", server.url("/clean"));
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_harpe"))
            .env("HARPE_PROFILE_ROOT", &profiles)
            .args([
                "browser",
                "check",
                "--url",
                &url,
                "--dir",
                temp.dir().to_str().expect("dir"),
                "--json",
                "--screenshot",
                "--expect-selector",
                "#form",
                "--expect-text",
                "hola mundo",
                "--status",
                "200",
            ])
            .output()
            .expect("harpe")
    };
    let output = run();
    let output = if output.status.code() == Some(2) {
        run()
    } else {
        output
    };
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let after = default_profiles();
    assert_eq!(
        after.difference(&before).count(),
        0,
        "new profiles in TEMP: {:?}",
        after.difference(&before).collect::<Vec<_>>()
    );
    let remaining = fs::read_dir(&profiles)
        .map(|entries| entries.flatten().count())
        .unwrap_or(0);
    assert_eq!(
        remaining,
        0,
        "perfil temporal sin borrar en {}",
        profiles.display()
    );
    let value = evidence(&output);
    assert_eq!(value["ok"], true, "{value}");
    assert_eq!(value["problems"], serde_json::json!([]), "{value}");
    assert!(!value["url"].as_str().unwrap().contains('?'), "{value}");
    assert!(!value["url"].as_str().unwrap().contains('#'), "{value}");
    assert!(!value["final_url"].as_str().unwrap().contains('?'));
    let text = serde_json::to_string(&value).expect("json");
    assert!(!text.contains("secret=1"), "{text}");
    assert!(!text.contains("\"headers\""), "{text}");
    assert!(!text.contains("\"cookies\""), "{text}");
    let screenshot = value["screenshot"].as_str().expect("png");
    let root = temp.dir().join("evidence").join("browser");
    let files: Vec<_> = fs::read_dir(&root)
        .expect("evidence")
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("json"))
        .collect();
    assert_eq!(files.len(), 1);
    let json: Value =
        serde_json::from_slice(&fs::read(files[0].path()).expect("read")).expect("json file");
    assert_eq!(json["schema"], "harpe-evidence-browser/v1");
    let png = root.join(screenshot);
    assert!(png.is_file());
    assert!(fs::metadata(&png).expect("png").len() <= 2 * 1024 * 1024);
}

#[test]
fn console_error_and_a_404_fail_even_with_ignore_console() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let server = LocalServer::start();
    let temp = TempDir::new("fail");
    let url = server.url("/");
    let output = harpe(&[
        "browser",
        "check",
        "--url",
        &url,
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let value = evidence(&output);
    assert_eq!(value["ok"], false);
    let problems = value["problems"].to_string();
    assert!(problems.contains("console.error"), "{problems}");
    assert!(problems.contains("404"), "{problems}");

    let output = harpe(&[
        "browser",
        "check",
        "--url",
        &url,
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--json",
        "--ignore-console",
    ]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let value = evidence(&output);
    assert_eq!(value["ignored_console"], true);
    let problems = value["problems"].to_string();
    assert!(!problems.contains("console.error"), "{problems}");
    assert!(problems.contains("404"), "{problems}");
}

#[test]
fn redirects_waits_and_missing_selectors_are_reported() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let server = LocalServer::start();
    let temp = TempDir::new("waits");
    let redirect = server.url("/redirect");
    let output = harpe(&[
        "browser",
        "check",
        "--url",
        &redirect,
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--json",
        "--status",
        "200",
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let value = evidence(&output);
    assert!(value["final_url"].as_str().unwrap().ends_with("/final"));

    let slow = server.url("/slow");
    let output = harpe(&[
        "browser",
        "check",
        "--url",
        &slow,
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--json",
        "--wait-selector",
        "#late",
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");

    let clean = server.url("/clean");
    let output = harpe(&[
        "browser",
        "check",
        "--url",
        &clean,
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--json",
        "--wait-selector",
        "#nope",
        "--timeout",
        "2",
    ]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let value = evidence(&output);
    assert_eq!(value["checks"][0]["kind"], "wait-selector");
    assert_eq!(value["checks"][0]["ok"], false);
}

/// AC-2: `--wait-after-*` run after the keys and before `--click-after`, and
/// only when asked; the evidence keeps their own row.
#[test]
fn wait_after_flags_run_between_keys_and_late_click() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !browser_available() {
        return;
    }
    let temp = TempDir::new("wait-after");
    let server = LocalServer::start();
    let slow = server.url("/slow");
    let output = harpe(&[
        "browser",
        "check",
        "--url",
        &slow,
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--json",
        "--press",
        "Tab",
        "--wait-after-selector",
        "#late",
        "--click-after",
        "#late",
        "--expect-selector",
        "#late",
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let value = evidence(&output);
    let kinds: Vec<&str> = value["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .filter_map(|check| check["kind"].as_str())
        .collect();
    let press = kinds
        .iter()
        .position(|kind| *kind == "press")
        .expect("press");
    let wait = kinds
        .iter()
        .position(|kind| *kind == "wait-after-selector")
        .expect("wait-after");
    let click = kinds
        .iter()
        .position(|kind| *kind == "click")
        .expect("click");
    assert!(press < wait && wait < click, "{kinds:?}");

    // Without the flag the row is not there: the check is additive.
    let clean = server.url("/clean");
    let output = harpe(&[
        "browser",
        "check",
        "--url",
        &clean,
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--json",
        "--press",
        "Tab",
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let value = evidence(&output);
    let kinds: Vec<&str> = value["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .filter_map(|check| check["kind"].as_str())
        .collect();
    assert!(
        kinds.iter().all(|kind| !kind.starts_with("wait-after")),
        "{kinds:?}"
    );
}

/// AC-2: the text form of the after-key wait, with its own evidence row.
#[test]
fn wait_after_text_runs_after_keys_before_the_click() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !browser_available() {
        return;
    }
    let temp = TempDir::new("wait-after-text");
    let server = LocalServer::start();
    let slow = server.url("/slow");
    let output = harpe(&[
        "browser",
        "check",
        "--url",
        &slow,
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--json",
        "--press",
        "Tab",
        "--wait-after-text",
        "late",
        "--click-after",
        "#late",
        "--expect-text",
        "late",
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let value = evidence(&output);
    let kinds: Vec<&str> = value["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .filter_map(|check| check["kind"].as_str())
        .collect();
    let press = kinds
        .iter()
        .position(|kind| *kind == "press")
        .expect("press");
    let wait = kinds
        .iter()
        .position(|kind| *kind == "wait-after-text")
        .expect("wait-after-text");
    let click = kinds
        .iter()
        .position(|kind| *kind == "click")
        .expect("click");
    assert!(press < wait && wait < click, "{kinds:?}");

    // Without the flag, no row of that kind: the same additive rule as the
    // selector form.
    let clean = server.url("/clean");
    let output = harpe(&[
        "browser",
        "check",
        "--url",
        &clean,
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--json",
        "--press",
        "Tab",
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let value = evidence(&output);
    let kinds: Vec<&str> = value["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .filter_map(|check| check["kind"].as_str())
        .collect();
    assert!(
        kinds.iter().all(|kind| !kind.starts_with("wait-after")),
        "{kinds:?}"
    );
}

#[test]
fn candidate_match_and_mismatch_mark_stale() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let server = LocalServer::start();
    let temp = TempDir::new("candidate");
    let status = Command::new("git")
        .args(["init"])
        .current_dir(&temp.path)
        .status()
        .expect("git");
    assert!(status.success());
    fs::write(temp.path.join("file.txt"), "hola").expect("file");
    let paths = harpe_receipts::candidate_paths(&temp.path, &[]).expect("paths");
    assert!(!paths.is_empty());
    let candidate = harpe_receipts::hash_paths(&temp.path, &paths).expect("hash");

    let matching = check(&server, &temp.dir(), &["--candidate", &candidate]);
    assert_eq!(matching.status.code(), Some(0), "{matching:?}");
    assert_eq!(evidence(&matching)["stale"], false);

    let other = "0".repeat(64);
    let different = check(&server, &temp.dir(), &["--candidate", &other]);
    assert_eq!(different.status.code(), Some(0), "{different:?}");
    let value = evidence(&different);
    assert_eq!(value["stale"], true);
    assert_eq!(value["candidate"], other);
}

#[test]
fn a_missing_browser_is_exit_two_and_list_skips_broken_files() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let temp = TempDir::new("list");
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .env("HARPE_BROWSER", r"C:\no\existe\msedge.exe")
        .args(["browser", "check", "--url", "http://127.0.0.1:1/", "--json"])
        .output()
        .expect("harpe");
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("navegador no encontrado"), "{stderr}");

    let root = temp.dir().join("evidence").join("browser");
    fs::create_dir_all(&root).expect("root");
    let valid = serde_json::json!({
        "schema": "harpe-evidence-browser/v1",
        "at": "2026-12-05T10:00:00Z",
        "url": "http://127.0.0.1:9/clean",
        "final_url": "http://127.0.0.1:9/clean",
        "title": "Clean",
        "viewport": { "w": 1280, "h": 800 },
        "browser": { "name": "msedge", "version": "1" },
        "candidate": null,
        "stale": false,
        "ok": true,
        "duration_ms": 1,
        "checks": [],
        "console": [],
        "network": [],
        "screenshot": null,
        "ignored_console": false,
        "problems": []
    });
    fs::write(root.join("a.json"), valid.to_string()).expect("valid");
    fs::write(root.join("broken.json"), "{").expect("broken");
    let output = harpe(&[
        "browser",
        "list",
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let value: Value = serde_json::from_slice(&output.stdout).expect("list JSON");
    assert_eq!(value.as_array().map(Vec::len), Some(1));
    assert_eq!(value[0]["ok"], true);
}

/// AC-5: `--click-at x,y` clicks at those viewport coordinates with real
/// pointer input and leaves a `click-at` evidence row; bad values exit 2.
#[test]
fn click_at_clicks_at_coordinates_and_rejects_bad_values() {
    // Bad values are rejected by the parser before any browser is launched,
    // so they run even on a machine without Edge.
    for bad in ["abc", "1;2", "-1,2", "1,2,3", "NaN,3"] {
        let flag = format!("--click-at={bad}");
        let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
            .args(["browser", "check", "--url", "http://127.0.0.1:1/", &flag])
            .output()
            .expect("harpe");
        assert_eq!(output.status.code(), Some(2), "{bad}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("click-at"), "{bad}: {stderr}");
    }
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let server = LocalServer::start();
    let temp = TempDir::new("click-at");
    let url = server.url("/at");
    let output = harpe(&[
        "browser",
        "check",
        "--url",
        &url,
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--json",
        "--click-at",
        "50,60",
        "--expect-text",
        "click 50,60",
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let value = evidence(&output);
    assert_eq!(value["ok"], true, "{value}");
    let rows = value["checks"].as_array().expect("checks");
    let row = rows
        .iter()
        .find(|row| row["kind"] == "click-at")
        .expect("fila click-at");
    assert_eq!(row["value"], "50,60", "{value}");
    assert_eq!(row["ok"], true, "{value}");
}

#[test]
fn click_and_press_deliver_real_input() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !browser_available() {
        eprintln!("sin navegador: test omitido");
        return;
    }
    let server = LocalServer::start();
    let temp = TempDir::new("input");
    let url = server.url("/keys");
    let output = harpe(&[
        "browser",
        "check",
        "--url",
        url.as_str(),
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--click",
        "#focus",
        "--press",
        "a",
        "--press",
        "Enter",
        "--expect-selector",
        "#focus:focus",
        "--expect-text",
        "aEnter",
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let value = evidence(&output);
    assert_eq!(value["ok"], true, "{value}");
    let kinds: Vec<&str> = value["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .filter_map(|row| row["kind"].as_str())
        .collect();
    assert!(kinds.contains(&"click"), "{kinds:?}");
    assert!(kinds.contains(&"press"), "{kinds:?}");
}

#[test]
fn press_accepts_symbols_and_specials_and_refuses_unknown_keys() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !browser_available() {
        eprintln!("sin navegador: test omitido");
        return;
    }
    let server = LocalServer::start();
    let temp = TempDir::new("input-special");
    let url = server.url("/keys");
    let output = harpe(&[
        "browser",
        "check",
        "--url",
        url.as_str(),
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--press",
        "?",
        "--press",
        "Escape",
        "--press",
        "Tab",
        "--expect-text",
        "?EscapeTab",
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");

    // An unknown key is a usage error before the browser starts.
    let output = harpe(&[
        "browser",
        "check",
        "--url",
        url.as_str(),
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--press",
        "F13",
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("tecla desconocida"), "{stderr}");
    assert!(stderr.chars().count() < 200, "{stderr}");

    // A missing selector fails the check with evidence, without hanging.
    let output = harpe(&[
        "browser",
        "check",
        "--url",
        url.as_str(),
        "--dir",
        temp.dir().to_str().expect("dir"),
        "--click",
        "#no-existe",
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let value = evidence(&output);
    assert_eq!(value["ok"], false);
    assert!(
        value["problems"].as_array().is_some_and(|problems| problems
            .iter()
            .any(|problem| problem.as_str().is_some_and(|text| text.contains("clic")))),
        "{value}"
    );
}

/// `--expect-title` compares the document title exactly: a counter in it is a
/// page state no selector can see.
#[test]
fn expect_title_matches_and_reports_the_difference() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if skip_without_browser() {
        return;
    }
    let server = LocalServer::start();
    let temp = TempDir::new("title");
    let matched = check(&server, &temp.dir(), &["--expect-title", "Clean"]);
    assert_eq!(matched.status.code(), Some(0), "{matched:?}");
    let value = evidence(&matched);
    assert!(value["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .any(|check| check["kind"] == "title" && check["ok"] == true));
    let missed = check(&server, &temp.dir(), &["--expect-title", "(1) Clean"]);
    assert_eq!(missed.status.code(), Some(1), "{missed:?}");
    let value = evidence(&missed);
    let problems = value["problems"].to_string();
    assert!(problems.contains("título"), "{problems}");
}

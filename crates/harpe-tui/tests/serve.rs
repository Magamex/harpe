//! The read-only shell over a real daemon: URL, token, JSON and no writes.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn harpe() -> Command {
    Command::new(env!("CARGO_BIN_EXE_harpe"))
}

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
            "harpe-serve-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(path.join(".harpe")).expect("temp");
        fs::write(path.join("memo.txt"), "sin secretos\n").expect("seed");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct Harness {
    dir: TempDir,
    daemon: Option<Child>,
    serve: Option<Child>,
    pipe: String,
    port: u16,
}

impl Harness {
    fn start(label: &str) -> Self {
        Self::start_with(label, &[])
    }

    fn start_with(label: &str, extra: &[&str]) -> Self {
        Self::start_inner(label, extra, true, &[])
    }

    /// Same harness with extra environment for the `serve` child (how the `gh`
    /// stub is put first in `PATH`).
    #[allow(dead_code)]
    fn start_env(label: &str, extra: &[&str], env: &[(&str, &str)]) -> Self {
        Self::start_inner(label, extra, true, env)
    }

    fn start_without_daemon(label: &str) -> Self {
        Self::start_inner(label, &[], false, &[])
    }

    fn start_inner(label: &str, extra: &[&str], with_daemon: bool, env: &[(&str, &str)]) -> Self {
        let dir = TempDir::new(label);
        // Short on purpose: on Unix the pipe maps to `$TMPDIR/harpe-<name>.sock`
        // and `sun_path` is only 104 bytes on macOS.
        static NEXT_PIPE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let id = NEXT_PIPE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let pipe = format!(r"\\.\pipe\harpe-sv{}-{id}", std::process::id());
        let daemon = with_daemon.then(|| {
            harpe()
                .args(["server", "serve", "--pipe", &pipe])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("daemon")
        });
        if with_daemon {
            wait_for_pipe(&pipe);
        }

        let dir_arg = dir.path.join(".harpe").display().to_string();
        let mut args = vec![
            "serve",
            "--pipe",
            pipe.as_str(),
            "--dir",
            dir_arg.as_str(),
            "--token",
            "test-token",
            "--port",
            "0",
        ];
        args.extend_from_slice(extra);
        let mut command = harpe();
        command.current_dir(&dir.path).args(&args);
        for (name, value) in env {
            command.env(name, value);
        }
        let mut serve = command
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("serve");
        let stdout = serve.stdout.take().expect("stdout");
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(stdout).read_line(&mut line);
            let _ = sender.send(line);
        });
        let line = receiver
            .recv_timeout(Duration::from_secs(15))
            .expect("printed URL");
        let port = line
            .trim()
            .split("127.0.0.1:")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .and_then(|port| port.parse().ok())
            .unwrap_or_else(|| panic!("unexpected URL: {line:?}"));
        Self {
            dir,
            daemon,
            serve: Some(serve),
            pipe,
            port,
        }
    }

    fn open_session(&self) {
        self.open_session_at(&self.dir.path);
    }

    /// A session created straight on the daemon (the CLI path), with its own
    /// cwd and no title.
    fn open_session_at(&self, cwd: &Path) {
        #[cfg(windows)]
        let command = vec![
            "cmd.exe".to_owned(),
            "/c".to_owned(),
            "ping".to_owned(),
            "-n".to_owned(),
            "20".to_owned(),
            "127.0.0.1".to_owned(),
        ];
        #[cfg(not(windows))]
        let command = vec!["sleep".to_owned(), "20".to_owned()];
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime
            .block_on(harpe_server::client::new(
                &self.pipe,
                &command,
                None,
                None,
                Some(cwd),
            ))
            .expect("new session");
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
    ) -> (u16, String, Vec<u8>) {
        self.request_body(method, path, headers, None)
    }

    fn request_with_body(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (u16, String, Vec<u8>) {
        self.request_body(method, path, headers, Some(body))
    }

    fn request_body(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> (u16, String, Vec<u8>) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
            self.port
        );
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        if let Some(body) = body {
            request.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        request.push_str("\r\n");
        if let Some(body) = body {
            request.push_str(body);
        }
        stream.write_all(request.as_bytes()).expect("write");
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).expect("read");
        let split = raw
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .map(|index| index + 4)
            .unwrap_or(raw.len());
        let head = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
        let status = head
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or(0);
        (status, head, raw[split..].to_vec())
    }

    fn get(&self, path: &str, bearer: Option<&str>) -> (u16, Vec<u8>) {
        let mut headers = Vec::new();
        if let Some(token) = bearer {
            headers.push(("Authorization", format!("Bearer {token}")));
        }
        let owned: Vec<(&str, &str)> = headers
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let (status, _, body) = self.request("GET", path, &owned);
        (status, body)
    }

    fn state(&self) -> serde_json::Value {
        let (status, body) = self.get("/api/state", Some("test-token"));
        assert_eq!(status, 200);
        serde_json::from_slice(&body).expect("state JSON")
    }

    fn projects(&self) -> serde_json::Value {
        let (status, body) = self.get("/api/projects", Some("test-token"));
        assert_eq!(status, 200);
        serde_json::from_slice(&body).expect("projects JSON")
    }

    /// A declared project id by where it came from (`project` or `dir`).
    fn project_id(&self, source: &str) -> String {
        self.projects()["projects"]
            .as_array()
            .expect("projects")
            .iter()
            .find(|project| {
                project["sources"]
                    .as_array()
                    .is_some_and(|sources| sources.iter().any(|entry| entry == source))
            })
            .and_then(|project| project["id"].as_str())
            .unwrap_or_else(|| panic!("project with source {source}"))
            .to_owned()
    }

    fn post_session(&self, body: &serde_json::Value) -> (u16, serde_json::Value) {
        let origin = format!("http://127.0.0.1:{}", self.port);
        let (status, _, raw) = self.request_with_body(
            "POST",
            "/api/sessions",
            &[
                ("Authorization", "Bearer test-token"),
                ("Origin", origin.as_str()),
                ("Content-Type", "application/json"),
            ],
            &body.to_string(),
        );
        (
            status,
            serde_json::from_slice(&raw).unwrap_or(serde_json::json!({})),
        )
    }

    /// A repo with one commit, `.harpe/` ignored and one uncommitted change.
    fn prepare_ack_repo(&self) {
        let root = &self.dir.path;
        fs::write(root.join(".gitignore"), ".harpe/\n").expect("gitignore");
        fs::write(root.join("README.md"), "semilla\n").expect("seed");
        git_in(root, &["init", "-q"]);
        git_in(root, &["add", "-A"]);
        git_in(
            root,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@e",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "seed",
            ],
        );
        fs::write(root.join("README.md"), "semilla\ncambio\n").expect("change");
    }

    /// `harpe review freeze --approve` from the repository root, like a person
    /// reviewing in the CLI. Returns the frozen candidate.
    fn freeze(&self) -> String {
        let output = harpe()
            .args([
                "review",
                "freeze",
                "--repo",
                self.dir.path.to_str().expect("utf8"),
                "--approve",
            ])
            .current_dir(&self.dir.path)
            .output()
            .expect("freeze");
        assert!(
            output.status.success(),
            "freeze: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let value: serde_json::Value = serde_json::from_slice(&output.stdout).expect("freeze JSON");
        value["candidate"].as_str().expect("candidate").to_owned()
    }

    fn task_doc(title: &str, date: &str, pending: &str) -> String {
        format!(
            "# {title}\n\n- fecha: {date}\n- tamaño: grande\n- riesgo: alto\n- comprensión: clara\n- retomable: no\n\n## Especificación\n\nspec\n\n## Avance\n\n- avancé\n\n## Pendiente\n\n{pending}\n"
        )
    }

    fn write_task(&self, id: &str, text: &str) {
        let tasks = self.dir.path.join(".harpe").join("tasks");
        fs::create_dir_all(&tasks).expect("tasks");
        fs::write(tasks.join(format!("{id}.md")), text).expect("task");
    }

    fn post_ack(&self, body: &serde_json::Value) -> (u16, serde_json::Value) {
        self.post_review("/api/review/ack", body)
    }

    fn post_freeze(&self, body: &serde_json::Value) -> (u16, serde_json::Value) {
        self.post_review("/api/review/freeze", body)
    }

    fn post_review(&self, path: &str, body: &serde_json::Value) -> (u16, serde_json::Value) {
        let origin = format!("http://127.0.0.1:{}", self.port);
        let (status, _, raw) = self.request_with_body(
            "POST",
            path,
            &[
                ("Authorization", "Bearer test-token"),
                ("Origin", origin.as_str()),
                ("Content-Type", "application/json"),
            ],
            &body.to_string(),
        );
        (
            status,
            serde_json::from_slice(&raw).unwrap_or(serde_json::json!({})),
        )
    }

    fn candidate(&self) -> String {
        self.state()["loose"][0]["flow"]["candidate"]
            .as_str()
            .expect("candidate")
            .to_owned()
    }

    fn write_receipt(&self, candidate: &str) {
        let receipts = self.dir.path.join(".harpe").join("receipts");
        fs::create_dir_all(&receipts).expect("receipts");
        // The store contract: `<date>-<candidate12>-<rest>`.
        let id = format!("2026-12-08-{}-11111111", &candidate[..12]);
        fs::write(
            receipts.join(format!("{id}.json")),
            serde_json::to_string(&serde_json::json!({
                "id": id,
                "date": "2026-12-08",
                "candidate": candidate,
                "verdict": "ok",
                "passed": 1,
                "failed": 0,
                "checks": [],
            }))
            .expect("receipt"),
        )
        .expect("write");
    }

    fn freeze_path(&self, candidate: &str) -> PathBuf {
        self.dir
            .path
            .join(".harpe")
            .join("reviews")
            .join(format!("{candidate}.json"))
    }

    fn session_id(&self) -> String {
        self.state()["loose"][0]["id"]
            .as_str()
            .expect("session id")
            .to_owned()
    }

    fn ack_path(&self, candidate: &str) -> PathBuf {
        self.dir
            .path
            .join(".harpe")
            .join("reviews")
            .join(format!("{candidate}.ack.json"))
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.serve.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.stop();
    }
}

fn git_in(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn wait_for_pipe(pipe: &str) {
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if runtime
            .block_on(harpe_server::client::Client::open_retry(pipe, 1))
            .is_ok()
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("daemon pipe did not appear");
}

fn digest(root: &Path) -> Vec<u8> {
    fn walk(dir: &Path, out: &mut Vec<u8>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .expect("read")
            .map(|entry| entry.expect("entry").path())
            .collect();
        entries.sort();
        for path in entries {
            // A read-only `git status` still refreshes `.git/index`, so that
            // directory changes on its own; this check is about project files.
            if path.file_name().is_some_and(|name| name == ".git") {
                continue;
            }
            out.extend_from_slice(path.to_string_lossy().as_bytes());
            if path.is_dir() {
                walk(&path, out);
            } else {
                out.extend_from_slice(&fs::read(&path).expect("file"));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

#[test]
fn state_is_json_with_the_real_daemon() {
    let mut harness = Harness::start("state");
    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["schema"], "harpe-web/v1");
    assert_eq!(value["daemon"]["ok"], true);
    assert!(value["workspaces"].is_array());
    assert!(value["loose"].is_array());
    assert!(value["generated_at"].as_u64().unwrap_or(0) > 0);
    assert!(!String::from_utf8_lossy(&body).contains("test-token"));
    harness.stop();
}

#[test]
fn providers_detect_is_read_only_and_needs_the_token() {
    let mut harness = Harness::start("detect");
    let (status, _) = harness.get("/api/providers/detect", None);
    assert_eq!(status, 401);

    let (status, body) = harness.get("/api/providers/detect", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["schema"], "harpe-providers-detect/v1");
    assert!(value["runtimes"].is_array());
    // A failed probe is 200 with the error, never a 500.
    if let Some(error) = value.get("error") {
        assert!(error.is_string());
        assert!(value["runtimes"].as_array().expect("array").is_empty());
    }

    let (status, _, _) = harness.request(
        "POST",
        "/api/providers/detect",
        &[("Authorization", "Bearer test-token")],
    );
    assert_eq!(status, 405, "la ruta sólo lee");

    let (status, html) = harness.get("/config", Some("test-token"));
    assert_eq!(status, 200);
    let html = String::from_utf8_lossy(&html);
    assert!(html.contains("detect-panel"), "{html}");
    assert!(html.contains("modelos locales detectados"), "{html}");

    let (status, js) = harness.get("/config.js", Some("test-token"));
    assert_eq!(status, 200);
    let js = String::from_utf8_lossy(&js);
    assert!(js.contains("/api/providers/detect"), "{js}");
    assert!(js.contains("composeProvider"), "{js}");
    harness.stop();
}

fn project_id(harness: &Harness) -> String {
    let (status, body) = harness.get("/api/projects", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    value["projects"][0]["id"]
        .as_str()
        .expect("project id")
        .to_owned()
}

#[test]
fn projects_dedupe_and_warn_without_failing() {
    let base = std::env::temp_dir().join(format!("harpe-projects-base-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).expect("base");
    let missing =
        std::env::temp_dir().join(format!("harpe-projects-missing-{}", std::process::id()));
    let _ = fs::remove_dir_all(&missing);
    let base_s = base.display().to_string();
    let missing_s = missing.display().to_string();
    let extra = [
        "--project",
        base_s.as_str(),
        "--project",
        base_s.as_str(),
        "--project",
        missing_s.as_str(),
    ];
    let mut harness = Harness::start_with("projects", &extra);

    let (status, _) = harness.get("/api/projects", None);
    assert_eq!(status, 401);
    let (status, body) = harness.get("/api/projects", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let projects = value["projects"].as_array().expect("projects");
    assert_eq!(projects.len(), 2, "{value}");
    let canonical = fs::canonicalize(&base).expect("canonical");
    let hit = projects
        .iter()
        .find(|project| {
            project["root"]
                .as_str()
                .and_then(|root| fs::canonicalize(root).ok())
                .is_some_and(|root| root == canonical)
        })
        .expect("project base");
    assert_eq!(hit["sources"], serde_json::json!(["project"]));
    assert_eq!(
        hit["name"],
        base.file_name().expect("name").to_str().unwrap()
    );
    assert_eq!(hit["id"].as_str().map(str::len), Some(12));
    let dir_project = projects
        .iter()
        .find(|project| {
            project["root"]
                .as_str()
                .and_then(|root| fs::canonicalize(root).ok())
                .is_some_and(|root| root != canonical)
        })
        .expect("dir project");
    assert_eq!(dir_project["sources"], serde_json::json!(["dir"]));

    let warnings = value["warnings"].as_array().expect("warnings");
    assert!(
        warnings.iter().any(|warning| warning
            .as_str()
            .unwrap_or_default()
            .contains("harpe-projects-missing")),
        "{value}"
    );
    harness.stop();
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn files_listing_is_safe_and_bounded() {
    let mut harness = Harness::start("files");
    let root = harness.dir.path.clone();
    fs::create_dir_all(root.join("aa")).expect("aa");
    fs::write(root.join("aa/one.txt"), "uno\n").expect("one");
    fs::write(root.join("zz.txt"), "zeta\n").expect("zz");
    fs::create_dir_all(root.join(".git")).expect(".git");
    fs::write(root.join(".git/config"), "x").expect("config");
    let id = project_id(&harness);

    let (status, body) = harness.get(
        &format!("/api/files?project={id}&path="),
        Some("test-token"),
    );
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["project"], id);
    assert_eq!(value["path"], "");
    let names: Vec<&str> = value["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .map(|entry| entry["name"].as_str().expect("name"))
        .collect();
    let entries = value["entries"].as_array().expect("entries");
    let first_file = entries
        .iter()
        .position(|entry| entry["dir"] == serde_json::json!(false))
        .expect("a file");
    assert!(
        entries[..first_file]
            .iter()
            .all(|entry| entry["dir"] == serde_json::json!(true)),
        "directorios primero: {names:?}"
    );
    assert!(
        names.iter().position(|name| *name == "aa").expect("aa")
            < names.iter().position(|name| *name == "zz.txt").expect("zz"),
        "{names:?}"
    );
    assert!(names.contains(&"zz.txt"), "{names:?}");
    assert!(!names.contains(&".git"), "{names:?}");

    let (status, body) = harness.get(
        &format!("/api/files?project={id}&path=aa"),
        Some("test-token"),
    );
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let entry = &value["entries"][0];
    assert_eq!(entry["name"], "one.txt");
    assert_eq!(entry["path"], "aa/one.txt");
    assert_eq!(entry["dir"], false);
    assert_eq!(entry["size"], 4);

    for path in ["../../x", r"..\..\x", r"C:\Windows\win.ini", "/etc/passwd"] {
        let (status, _) = harness.get(
            &format!("/api/files?project={id}&path={path}"),
            Some("test-token"),
        );
        assert_eq!(status, 403, "{path}");
    }
    let (status, _) = harness.get("/api/files?project=nope&path=", Some("test-token"));
    assert_eq!(status, 404);

    // Symlinks are skipped in listings and refused as paths.
    let outside = root.join("outside");
    fs::create_dir_all(&outside).expect("outside");
    fs::write(outside.join("secret.txt"), "x").expect("secret");
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_dir(&outside, root.join("link")).is_ok();
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&outside, root.join("link")).is_ok();
    if linked {
        let (status, body) = harness.get(
            &format!("/api/files?project={id}&path="),
            Some("test-token"),
        );
        assert_eq!(status, 200);
        let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        let names: Vec<&str> = value["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .map(|entry| entry["name"].as_str().expect("name"))
            .collect();
        assert!(!names.contains(&"link"), "{names:?}");
        let (status, _) = harness.get(
            &format!("/api/files?project={id}&path=link"),
            Some("test-token"),
        );
        assert_eq!(status, 403);
    } else {
        eprintln!("no se pudo crear un symlink en esta máquina; se omite esa parte");
    }

    fs::create_dir_all(root.join("many")).expect("many");
    for index in 0..=500 {
        fs::write(root.join(format!("many/f{index:04}")), b"x").expect("many file");
    }
    let (status, _) = harness.get(
        &format!("/api/files?project={id}&path=many"),
        Some("test-token"),
    );
    assert_eq!(status, 413, "el tope de 500 entradas");
    harness.stop();
}

#[test]
fn file_viewer_reads_text_and_refuses_binary_and_big_files() {
    let mut harness = Harness::start("file-view");
    let root = harness.dir.path.clone();
    fs::create_dir_all(root.join("sub")).expect("sub");
    fs::write(root.join("nota.txt"), "hola\nmundo\n").expect("nota");
    fs::write(root.join("big.txt"), vec![b'a'; 256 * 1024 + 1]).expect("big");
    fs::write(root.join("bin.dat"), b"a\0b").expect("bin");
    let id = project_id(&harness);

    let (status, body) = harness.get(
        &format!("/api/file?project={id}&path=nota.txt"),
        Some("test-token"),
    );
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["content"], "hola\nmundo\n");
    assert_eq!(value["binary"], false);
    assert_eq!(value["size"], 11);
    assert_eq!(value["path"], "nota.txt");

    let (status, _) = harness.get(
        &format!("/api/file?project={id}&path=big.txt"),
        Some("test-token"),
    );
    assert_eq!(status, 413, "más de 256 KiB");

    let (status, body) = harness.get(
        &format!("/api/file?project={id}&path=bin.dat"),
        Some("test-token"),
    );
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["binary"], true);
    assert_eq!(value["content"], serde_json::Value::Null);

    let (status, _) = harness.get(
        &format!("/api/file?project={id}&path=../../x"),
        Some("test-token"),
    );
    assert_eq!(status, 403);
    let (status, _) = harness.get(
        &format!("/api/file?project={id}&path=sub"),
        Some("test-token"),
    );
    assert_eq!(status, 404, "un directorio no es un archivo");
    harness.stop();
}

#[test]
fn git_aliases_are_hidden_and_refused() {
    let mut harness = Harness::start("git-alias");
    let root = harness.dir.path.clone();
    // On Windows `.GIT` and `.git.` resolve to the same directory as `.git`;
    // on Unix they are distinct names, and the lexical rule still hides both.
    fs::create_dir_all(root.join(".GIT")).expect(".GIT");
    fs::write(root.join(".GIT/config"), "[core]\n").expect("config");
    fs::create_dir_all(root.join(".git.")).expect(".git.");
    fs::write(root.join(".git./config"), "[core]\n").expect("config alias");
    fs::write(root.join("README.md"), "hola\n").expect("readme");
    let id = project_id(&harness);

    let (status, body) = harness.get(
        &format!("/api/files?project={id}&path="),
        Some("test-token"),
    );
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let names: Vec<&str> = value["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .map(|entry| entry["name"].as_str().expect("name"))
        .collect();
    for name in &names {
        let trimmed = name.trim_end_matches(['.', ' ']);
        assert!(
            !trimmed.eq_ignore_ascii_case(".git"),
            "alias de .git listado: {names:?}"
        );
    }
    assert!(names.contains(&"README.md"), "{names:?}");

    for path in [".git/config", ".GIT/config", ".git./config", ".GIT"] {
        let (status, _) = harness.get(
            &format!("/api/file?project={id}&path={path}"),
            Some("test-token"),
        );
        assert_eq!(status, 403, "{path}");
    }
    for path in [".GIT", ".git.", ".git"] {
        let (status, _) = harness.get(
            &format!("/api/files?project={id}&path={path}"),
            Some("test-token"),
        );
        assert_eq!(status, 403, "{path}");
    }
    let (status, _) = harness.get(
        &format!("/api/file?project={id}&path=README.md"),
        Some("test-token"),
    );
    assert_eq!(status, 200);
    harness.stop();
}

#[test]
fn projects_page_has_the_tree_and_viewer_without_write_controls() {
    let mut harness = Harness::start("projects-page");
    let (status, html) = harness.get("/projects", Some("test-token"));
    assert_eq!(status, 200);
    let html = String::from_utf8_lossy(&html);
    assert!(html.contains(r#"id="tree""#), "{html}");
    assert!(html.contains(r#"id="lines""#), "{html}");
    assert!(html.contains("/projects.js"), "{html}");
    assert!(!html.contains("guardar"), "{html}");

    let (status, js) = harness.get("/projects.js", Some("test-token"));
    assert_eq!(status, 200);
    let js = String::from_utf8_lossy(&js);
    assert!(js.contains("/api/files"), "{js}");
    assert!(js.contains("/api/file?"), "{js}");
    assert!(!js.contains("innerHTML"), "{js}");

    let (status, index) = harness.get("/", Some("test-token"));
    assert_eq!(status, 200);
    assert!(String::from_utf8_lossy(&index).contains("proyectos"));
    let (status, config) = harness.get("/config", Some("test-token"));
    assert_eq!(status, 200);
    assert!(String::from_utf8_lossy(&config).contains("proyectos"));
    harness.stop();
}

#[test]
fn config_has_the_bot_form_and_the_composer() {
    let mut harness = Harness::start("bot-form");
    let (status, html) = harness.get("/config", Some("test-token"));
    assert_eq!(status, 200);
    let html = String::from_utf8_lossy(&html);
    for needle in [
        r#"id="bot-form""#,
        r#"id="bot-id""#,
        r#"id="bot-name""#,
        r#"id="bot-role""#,
        r#"id="bot-command""#,
        r#"id="bot-cwd""#,
        r#"id="bot-provider""#,
        r#"id="bot-memory""#,
        r#"id="bot-apply""#,
        r#"id="bot-clear""#,
    ] {
        assert!(html.contains(needle), "falta {needle}");
    }
    let (status, js) = harness.get("/config.js", Some("test-token"));
    assert_eq!(status, 200);
    let js = String::from_utf8_lossy(&js);
    for needle in ["composeBot", "editBot", "removeBot", "loadBotIntoForm"] {
        assert!(js.contains(needle), "falta {needle}");
    }
    assert!(!js.contains("innerHTML"), "{js}");
    harness.stop();
}

#[test]
fn config_validate_answers_without_writing() {
    let mut harness = Harness::start("config-validate");
    let dir = harness.dir.path.join(".harpe");
    let original = r#"{"schema":"harpe-bots/v1","bots":[]}"#;
    fs::write(dir.join("bots.json"), original).expect("bots");
    let origin = format!("http://127.0.0.1:{}", harness.port);
    let headers = [
        ("Authorization", "Bearer test-token"),
        ("Origin", origin.as_str()),
        ("Content-Type", "application/json"),
    ];

    let valid = r#"{"schema":"harpe-bots/v1","bots":[{"id":"a","name":"A","role":"reviewer","command":"opencode"}]}"#;
    let (status, _, body) =
        harness.request_with_body("POST", "/api/config/bots/validate", &headers, valid);
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["ok"], true, "{value}");

    let invalid = r#"{"schema":"harpe-bots/v1","bots":[{"id":"zz","name":"A","role":"reviewer","command":""}]}"#;
    let (status, _, body) =
        harness.request_with_body("POST", "/api/config/bots/validate", &headers, invalid);
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["ok"], false, "{value}");
    let error = value["error"].as_str().expect("error");
    assert!(error.contains("command"), "{error}");
    assert!(!error.contains("zz"), "no debe repetir valores: {error}");

    let bad_id = r#"{"schema":"harpe-bots/v1","bots":[{"id":"BAD","name":"A","role":"reviewer","command":"opencode"}]}"#;
    let (status, _, body) =
        harness.request_with_body("POST", "/api/config/bots/validate", &headers, bad_id);
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["ok"], false, "{value}");
    assert_eq!(value["error"], "id inválido");

    let (status, _, body) = harness.request_with_body(
        "POST",
        "/api/config/profile/validate",
        &headers,
        "no soy json",
    );
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"], "JSON inválido");

    let (status, _, _) =
        harness.request_with_body("POST", "/api/config/nope/validate", &headers, "{}");
    assert_eq!(status, 404);

    let without_token = [
        ("Origin", origin.as_str()),
        ("Content-Type", "application/json"),
    ];
    let (status, _, _) =
        harness.request_with_body("POST", "/api/config/bots/validate", &without_token, valid);
    assert_eq!(status, 401);

    let big = "a".repeat(harpe_tui::serve::config::MAX_BODY + 1);
    let (status, _, _) =
        harness.request_with_body("POST", "/api/config/bots/validate", &headers, &big);
    assert_eq!(status, 413);

    let after = fs::read(dir.join("bots.json")).expect("read");
    assert_eq!(after, original.as_bytes(), "validar no escribe");
    harness.stop();
}

#[test]
fn home_is_authenticated_with_a_strict_csp() {
    let mut harness = Harness::start("home");
    let (status, _) = harness.get("/home", None);
    assert_eq!(status, 401);

    let (status, head, body) =
        harness.request("GET", "/home", &[("Authorization", "Bearer test-token")]);
    assert_eq!(status, 200);
    assert!(head.contains("content-type: text/html"), "{head}");
    assert!(head.contains("script-src 'self'"), "{head}");
    assert!(!head.contains("unsafe-inline"), "{head}");
    let html = String::from_utf8_lossy(&body);
    for needle in [
        "/terminal-core.js",
        "/avisos.js",
        "/vendor/xterm.js",
        "/vendor/xterm.css",
        "/vendor/addon-fit.js",
        r#"href="/projects""#,
        r#"href="/config""#,
        r#"href="/browser""#,
    ] {
        assert!(html.contains(needle), "falta {needle}");
    }

    for asset in ["/home.css", "/home.js", "/terminal-core.js", "/avisos.js"] {
        let (status, _) = harness.get(asset, Some("test-token"));
        assert_eq!(status, 200, "{asset}");
    }

    // The notices module is served exactly as the disk has it, so the Node
    // harness and the page run the same bytes.
    let (status, avisos) = harness.get("/avisos.js", Some("test-token"));
    assert_eq!(status, 200);
    let on_disk =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/serve/assets/avisos.js"))
            .expect("avisos.js en disco");
    assert_eq!(avisos, on_disk, "/avisos.js no coincide con el disco");

    let (status, index) = harness.get("/", Some("test-token"));
    assert_eq!(status, 200);
    assert!(String::from_utf8_lossy(&index).contains("/home"));

    // `?t=` on /home sets the cookie and keeps a safe session, nothing else.
    let (status, head, _) = harness.request("GET", "/home?t=test-token&session=s2&other=1", &[]);
    assert_eq!(status, 302);
    let location = head
        .lines()
        .find(|line| line.starts_with("location:"))
        .unwrap_or_default()
        .trim()
        .to_owned();
    assert_eq!(location, "location: /home?session=s2", "{head}");
    let (status, head, _) = harness.request("GET", "/home?t=test-token&session=s2%26x%3D1", &[]);
    assert_eq!(status, 302);
    let location = head
        .lines()
        .find(|line| line.starts_with("location:"))
        .unwrap_or_default()
        .trim()
        .to_owned();
    assert_eq!(location, "location: /home", "{head}");

    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(
        value["capabilities"],
        serde_json::json!({"input": false, "resize": false, "start": false, "write": false})
    );
    harness.stop();
}

#[test]
fn sessions_are_created_and_closed_behind_the_start_flag() {
    let mut harness = Harness::start("session-gate");
    let origin = format!("http://127.0.0.1:{}", harness.port);
    let headers = [
        ("Authorization", "Bearer test-token"),
        ("Origin", origin.as_str()),
        ("Content-Type", "application/json"),
    ];
    let (status, _, _) =
        harness.request_with_body("POST", "/api/sessions", &headers, r#"{"kind":"shell"}"#);
    assert_eq!(status, 403, "sin --allow-start");
    let (status, _, _) =
        harness.request_with_body("POST", "/api/sessions/nope/close", &headers, "{}");
    assert_eq!(status, 403, "el gate va antes del 404");
    harness.stop();

    let mut harness = Harness::start_with("session-create", &["--allow-start"]);
    let origin = format!("http://127.0.0.1:{}", harness.port);
    let headers = [
        ("Authorization", "Bearer test-token"),
        ("Origin", origin.as_str()),
        ("Content-Type", "application/json"),
    ];
    let (status, _, body) =
        harness.request_with_body("POST", "/api/sessions", &headers, r#"{"kind":"shell"}"#);
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let id = value["id"].as_str().expect("id").to_owned();

    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let mut ids = Vec::new();
    for workspace in value["workspaces"].as_array().expect("workspaces") {
        for tab in workspace["tabs"].as_array().expect("tabs") {
            for session in tab["sessions"].as_array().expect("sessions") {
                ids.push(session["id"].as_str().unwrap_or_default().to_owned());
            }
        }
    }
    for session in value["loose"].as_array().expect("loose") {
        ids.push(session["id"].as_str().unwrap_or_default().to_owned());
    }
    assert!(ids.contains(&id), "la sesión nueva aparece en /api/state");

    for body in [
        r#"{"kind":"shell","command":"calc"}"#,
        r#"{"kind":"shell","cwd":"C:\\"}"#,
        r#"{"kind":"nope"}"#,
        r#"{"kind":"bot"}"#,
    ] {
        let (status, _, _) = harness.request_with_body("POST", "/api/sessions", &headers, body);
        assert_eq!(status, 400, "{body}");
    }
    let (status, _, _) = harness.request_with_body(
        "POST",
        "/api/sessions",
        &headers,
        r#"{"kind":"bot","id":"nope"}"#,
    );
    assert_eq!(status, 404);

    let close = format!("/api/sessions/{id}/close");
    let (status, _, _) = harness.request_with_body("POST", &close, &headers, "{}");
    assert_eq!(status, 200);
    let (status, _, _) = harness.request_with_body("POST", &close, &headers, "{}");
    assert_eq!(status, 404, "ya no está viva");
    let (status, _, _) =
        harness.request_with_body("POST", "/api/sessions/nope/close", &headers, "{}");
    assert_eq!(status, 404);
    harness.stop();
}

#[test]
fn state_carries_the_ack_reason_and_the_candidate() {
    let mut harness = Harness::start("inbox-ack");
    let dir = harness.dir.path.clone();
    fs::write(dir.join(".gitignore"), ".harpe/\n").expect("gitignore");
    fs::write(dir.join("README.md"), "semilla\n").expect("seed");
    git_in(&dir, &["init", "-q"]);
    git_in(&dir, &["add", "-A"]);
    git_in(
        &dir,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@e",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "seed",
        ],
    );
    fs::write(dir.join("README.md"), "semilla\ncambio\n").expect("change");
    harness.open_session();

    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let candidate = value["loose"][0]["flow"]["candidate"]
        .as_str()
        .expect("candidate")
        .to_owned();
    assert_eq!(candidate.len(), 64, "el SHA completo viaja al estado");

    let receipts = dir.join(".harpe").join("receipts");
    fs::create_dir_all(&receipts).expect("receipts");
    // The store contract: `<date>-<candidate12>-<rest>`.
    let receipt_id = format!("2026-12-08-{}-11111111", &candidate[..12]);
    fs::write(
        receipts.join(format!("{receipt_id}.json")),
        serde_json::to_string(&serde_json::json!({
            "id": receipt_id,
            "date": "2026-12-08",
            "candidate": candidate,
            "verdict": "ok",
            "passed": 1,
            "failed": 0,
            "checks": [],
        }))
        .expect("receipt"),
    )
    .expect("write");

    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["loose"][0]["flow"]["rule"], "ack-required");
    assert_eq!(value["loose"][0]["flow"]["candidate"], candidate);
    let inbox = value["inbox"].as_array().expect("inbox");
    assert_eq!(inbox.len(), 1, "{value}");
    assert_eq!(inbox[0]["reasons"], serde_json::json!(["acuse"]));
    assert!(inbox[0].get("age_ms").is_some());

    let (status, _) = harness.get("/api/state", None);
    assert_eq!(status, 401);
    harness.stop();
}

#[test]
fn state_without_a_daemon_has_an_empty_inbox() {
    let mut harness = Harness::start_without_daemon("inbox-down");
    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["daemon"]["ok"], false);
    assert_eq!(value["inbox"], serde_json::json!([]));
    harness.stop();
}

#[test]
fn an_ack_writes_the_artifact_and_a_second_is_already() {
    let mut harness = Harness::start_with("ack", &["--allow-write"]);
    harness.prepare_ack_repo();
    harness.open_session();
    let candidate = harness.freeze();
    let session = harness.session_id();

    let (status, value) = harness.post_ack(&serde_json::json!({
        "session": session,
        "candidate": candidate,
    }));
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["candidate"], candidate);
    assert_eq!(value["already"], false);
    assert!(value["level"].is_string(), "{value}");
    let path = harness.ack_path(&candidate);
    let first = fs::read(&path).expect("ack file");

    let (status, value) = harness.post_ack(&serde_json::json!({
        "session": harness.session_id(),
    }));
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["already"], true);
    assert_eq!(
        fs::read(&path).expect("ack file"),
        first,
        "un segundo acuse no reescribe el archivo"
    );
    harness.stop();
}

#[test]
fn a_stale_candidate_is_a_conflict_and_writes_no_ack() {
    let mut harness = Harness::start_with("ack-stale", &["--allow-write"]);
    harness.prepare_ack_repo();
    harness.open_session();
    let stale = harness.freeze();
    fs::write(harness.dir.path.join("OTRO.md"), "más\n").expect("change");

    let (status, value) = harness.post_ack(&serde_json::json!({
        "session": harness.session_id(),
        "candidate": stale,
    }));
    assert_eq!(status, 409, "{value}");
    assert_eq!(
        value["detail"],
        "el candidato cambió: congelá y revisá de nuevo"
    );
    let reviews = harness.dir.path.join(".harpe").join("reviews");
    let acks = fs::read_dir(&reviews)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .filter(|entry| entry.file_name().to_string_lossy().ends_with(".ack.json"))
                .count()
        })
        .unwrap_or(0);
    assert_eq!(acks, 0, "no se creó ningún acuse");
    harness.stop();
}

#[test]
fn without_allow_write_the_ack_is_forbidden_and_nothing_changes() {
    let mut harness = Harness::start("ack-off");
    harness.open_session();
    let before = digest(&harness.dir.path);

    let (status, value) = harness.post_ack(&serde_json::json!({
        "session": harness.session_id(),
    }));
    assert_eq!(status, 403, "{value}");
    assert_eq!(value["error"], "write disabled");
    assert_eq!(digest(&harness.dir.path), before, "el repo queda igual");
    harness.stop();
}

#[test]
fn a_freeze_writes_the_cli_artifact_and_a_second_is_already() {
    let mut harness = Harness::start_with("freeze", &["--allow-write"]);
    harness.prepare_ack_repo();
    harness.open_session();
    let candidate = harness.candidate();

    // Upper case is normalised: the artifact and the binding are lower case.
    let (status, value) = harness.post_freeze(&serde_json::json!({
        "session": harness.session_id(),
        "candidate": candidate.to_uppercase(),
    }));
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["candidate"], candidate);
    assert_eq!(value["already"], false);
    assert_eq!(value["files"], 1, "sólo README.md: {value}");
    assert!(value["level"].is_string(), "{value}");
    assert!(
        value["lenses"].is_array(),
        "las lentes van como arreglo, igual que el artefacto: {value}"
    );
    let path = harness.freeze_path(&candidate);
    let web = fs::read(&path).expect("freeze file");

    // Same repo, same candidate: the CLI writes byte-identical content.
    fs::remove_file(&path).expect("remove");
    let cli = harness.freeze();
    assert_eq!(cli, candidate);
    assert_eq!(
        fs::read(&path).expect("cli file"),
        web,
        "el congelado de la web y el de la CLI son idénticos"
    );

    let (status, value) = harness.post_freeze(&serde_json::json!({
        "session": harness.session_id(),
    }));
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["already"], true);
    assert_eq!(
        fs::read(&path).expect("freeze file"),
        web,
        "no se reescribe"
    );
    harness.stop();
}

#[test]
fn a_stale_freeze_candidate_is_a_conflict_and_writes_nothing() {
    let mut harness = Harness::start_with("freeze-stale", &["--allow-write"]);
    harness.prepare_ack_repo();
    harness.open_session();
    let stale = harness.candidate();
    fs::write(harness.dir.path.join("OTRO.md"), "más\n").expect("change");

    let (status, value) = harness.post_freeze(&serde_json::json!({
        "session": harness.session_id(),
        "candidate": stale,
    }));
    assert_eq!(status, 409, "{value}");
    assert_eq!(
        value["detail"],
        "el candidato cambió: recargá y congelá de nuevo"
    );
    assert!(!harness.freeze_path(&stale).exists(), "nada se escribió");
    assert!(
        !harness.dir.path.join(".harpe").join("reviews").exists(),
        "ni siquiera el directorio"
    );
    harness.stop();
}

#[test]
fn freezing_without_allow_write_is_forbidden_and_leaves_the_repo_alone() {
    let mut harness = Harness::start("freeze-off");
    harness.open_session();
    let before = digest(&harness.dir.path);

    let (status, value) = harness.post_freeze(&serde_json::json!({
        "session": harness.session_id(),
    }));
    assert_eq!(status, 403, "{value}");
    assert_eq!(value["error"], "write disabled");
    assert_eq!(digest(&harness.dir.path), before, "el repo queda igual");
    harness.stop();
}

#[test]
fn freeze_then_ack_closes_the_ack_step() {
    let mut harness = Harness::start_with("freeze-ack", &["--allow-write"]);
    harness.prepare_ack_repo();
    harness.open_session();
    let candidate = harness.candidate();
    harness.write_receipt(&candidate);
    assert_eq!(harness.state()["loose"][0]["flow"]["rule"], "ack-required");
    assert_eq!(harness.state()["loose"][0]["flow"]["frozen"], false);

    let (status, value) = harness.post_freeze(&serde_json::json!({
        "session": harness.session_id(),
    }));
    assert_eq!(status, 200, "{value}");
    assert_eq!(harness.state()["loose"][0]["flow"]["frozen"], true);

    let (status, value) = harness.post_ack(&serde_json::json!({
        "session": harness.session_id(),
        "candidate": candidate,
    }));
    assert_eq!(status, 200, "{value}");
    let state = harness.state();
    assert_ne!(state["loose"][0]["flow"]["rule"], "ack-required", "{state}");
    assert_eq!(state["pending"], 0);
    harness.stop();
}

#[test]
fn a_missing_session_or_a_foreign_key_is_refused() {
    let mut harness = Harness::start_with("ack-bad", &["--allow-write"]);
    harness.open_session();

    let (status, value) = harness.post_ack(&serde_json::json!({ "session": "nadie" }));
    assert_eq!(status, 404, "{value}");

    let (status, value) = harness.post_ack(&serde_json::json!({
        "session": "x",
        "repo": ".",
    }));
    assert_eq!(status, 400, "{value}");
    assert!(value["detail"].as_str().is_some_and(|d| d.contains("repo")));
    assert_eq!(
        harness
            .post_freeze(&serde_json::json!({ "session": "x", "checks": 1 }))
            .0,
        400
    );

    // Only `application/json`, with optional parameters: look-alike media types
    // are not the closed bodies these doors accept.
    let origin = format!("http://127.0.0.1:{}", harness.port);
    for content_type in [
        "application/jsonx",
        "application/json-patch+json",
        "text/plain",
        "application/x-json",
    ] {
        let (status, _, _) = harness.request_with_body(
            "POST",
            "/api/review/freeze",
            &[
                ("Authorization", "Bearer test-token"),
                ("Origin", origin.as_str()),
                ("Content-Type", content_type),
            ],
            r#"{"session":"x"}"#,
        );
        assert_eq!(status, 415, "{content_type}");
    }
    let (status, _, _) = harness.request_with_body(
        "POST",
        "/api/review/ack",
        &[
            ("Authorization", "Bearer test-token"),
            ("Origin", origin.as_str()),
            ("Content-Type", "application/json; charset=utf-8"),
        ],
        r#"{"session":"x"}"#,
    );
    assert_eq!(status, 404, "con parámetros sí se acepta");
    harness.stop();
}

#[test]
fn a_shell_opens_in_a_declared_project_and_the_state_labels_it() {
    let bucket = TempDir::new("project-roots");
    let project_b = bucket.path.join("proyecto-b");
    fs::create_dir_all(&project_b).expect("project");
    let project_b_arg = project_b.to_string_lossy().to_string();

    let mut harness =
        Harness::start_with("project", &["--allow-start", "--project", &project_b_arg]);
    // A session created outside every project: no attribution, honestly null.
    let elsewhere = TempDir::new("project-elsewhere");
    harness.open_session_at(&elsewhere.path);
    let outside = harness.session_id();
    let id = harness.project_id("project");
    let (status, value) = harness.post_session(&serde_json::json!({
        "kind": "shell",
        "project": id,
    }));
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["project"], id);
    let created = value["id"].as_str().expect("id").to_owned();

    let state = harness.state();
    let sessions = state["loose"].as_array().expect("loose");
    let found = sessions
        .iter()
        .find(|session| session["id"] == created)
        .expect("created session");
    assert_eq!(found["project"], id);
    let other = sessions
        .iter()
        .find(|session| session["id"] == outside)
        .expect("outside session");
    assert!(other["project"].is_null(), "{other}");
    harness.stop();
}

#[test]
fn a_created_shell_carries_its_title_and_the_others_do_not() {
    let bucket = TempDir::new("title-roots");
    let project_b = bucket.path.join("b");
    fs::create_dir_all(&project_b).expect("project");
    let project_b_arg = project_b.to_string_lossy().to_string();

    let mut harness = Harness::start_with("title", &["--allow-start", "--project", &project_b_arg]);
    // Created directly on the daemon, outside every declared project: no title
    // and no project.
    let outside_dir = TempDir::new("title-outside");
    harness.open_session_at(&outside_dir.path);
    let outside = harness.session_id();
    let id = harness.project_id("project");
    let (status, value) = harness.post_session(&serde_json::json!({
        "kind": "shell",
        "project": id,
    }));
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["project"], id);
    assert_eq!(value["title"], "shell · b");
    let created = value["id"].as_str().expect("id").to_owned();

    let state = harness.state();
    let sessions = state["loose"].as_array().expect("loose");
    let mine = sessions
        .iter()
        .find(|session| session["id"] == created)
        .expect("created session");
    assert_eq!(mine["title"], "shell · b");
    assert_eq!(mine["project"], id);
    let other = sessions
        .iter()
        .find(|session| session["id"] == outside)
        .expect("outside session");
    assert!(other["title"].is_null(), "{other}");
    assert!(other["project"].is_null(), "{other}");
    harness.stop();
}

#[test]
fn an_unknown_project_or_one_with_a_bot_is_refused() {
    let mut harness = Harness::start_with("project-bad", &["--allow-start"]);
    harness.open_session();
    let before = harness.state()["loose"].as_array().map_or(0, Vec::len);

    let (status, value) = harness.post_session(&serde_json::json!({
        "kind": "shell",
        "project": "no-existe",
    }));
    assert_eq!(status, 400, "{value}");
    assert!(value["detail"]
        .as_str()
        .is_some_and(|detail| detail.contains("desconocido")));

    let (status, value) = harness.post_session(&serde_json::json!({
        "kind": "shell",
        "project": "../otro",
    }));
    assert_eq!(status, 400, "{value}");

    let declared = harness.project_id("dir");
    let (status, value) = harness.post_session(&serde_json::json!({
        "kind": "bot",
        "id": "a",
        "project": declared,
    }));
    assert_eq!(status, 400, "{value}");
    assert!(value["detail"]
        .as_str()
        .is_some_and(|detail| detail.contains("bot")));
    assert_eq!(
        harness.state()["loose"].as_array().map_or(0, Vec::len),
        before,
        "no se creó ninguna sesión"
    );
    harness.stop();
}

#[test]
fn without_allow_start_a_project_shell_is_forbidden() {
    let mut harness = Harness::start("project-off");
    harness.open_session();
    let declared = harness.project_id("dir");
    let (status, value) = harness.post_session(&serde_json::json!({
        "kind": "shell",
        "project": declared,
    }));
    assert_eq!(status, 403, "{value}");
    assert_eq!(value["error"], "start disabled");
    harness.stop();
}

#[test]
fn state_lists_tasks_with_their_linked_session() {
    let mut harness = Harness::start("tasks");
    harness.write_task(
        "abierta",
        &Harness::task_doc("Corregir el parser", "2026-12-06", "- uno\n- dos\n- tres"),
    );
    harness.write_task(
        "cerrada",
        &Harness::task_doc("Otra cosa", "2026-12-07", "- (sin pendiente)"),
    );
    harness.open_session();

    // A busy suite can cross the section deadline and omit routing, which is
    // where the link lives: wait for a response that carries it.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut found = None;
    while Instant::now() < deadline {
        let (status, body) = harness.get("/api/state", Some("test-token"));
        assert_eq!(status, 200);
        let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        let linked = value["tasks"].as_array().is_some_and(|tasks| {
            tasks
                .first()
                .and_then(|task| task["sessions"].as_array())
                .is_some_and(|sessions| !sessions.is_empty())
        });
        if linked {
            found = Some(value);
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let value = found.expect("tasks con la sesión enlazada");
    let tasks = value["tasks"].as_array().expect("tasks");
    assert_eq!(tasks.len(), 2, "{value}");
    let open = &tasks[0];
    assert_eq!(open["id"], "abierta");
    assert_eq!(open["open"], true);
    assert_eq!(open["pending"], 3);
    assert_eq!(open["size"], "grande");
    assert_eq!(open["risk"], "alto");
    assert!(open["age_days"].as_u64().is_some(), "{open}");
    assert_eq!(open["sessions"].as_array().map(Vec::len), Some(1), "{open}");
    assert_eq!(
        open["session_ids"].as_array().map(Vec::len),
        Some(1),
        "{open}"
    );
    let closed = &tasks[1];
    assert_eq!(closed["open"], false);
    assert_eq!(closed["sessions"].as_array().map(Vec::len), Some(0));

    let (status, _) = harness.get("/api/state", None);
    assert_eq!(status, 401);
    harness.stop();
}

#[test]
fn tasks_are_listed_when_the_daemon_is_down() {
    let mut harness = Harness::start_without_daemon("tasks-down");
    harness.write_task(
        "abierta",
        &Harness::task_doc("Sigue viva", "2026-12-06", "- uno"),
    );
    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["daemon"]["ok"], false);
    let tasks = value["tasks"].as_array().expect("tasks");
    assert_eq!(tasks.len(), 1, "las tareas son archivos: {value}");
    assert_eq!(tasks[0]["id"], "abierta");
    harness.stop();
}

#[test]
fn a_corrupt_task_file_does_not_break_the_state() {
    let mut harness = Harness::start("tasks-corrupt");
    harness.write_task("buena", &Harness::task_doc("Buena", "2026-12-06", "- uno"));
    harness.write_task("rota", "esto no es una tarea");
    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let tasks = value["tasks"].as_array().expect("tasks");
    assert_eq!(tasks.len(), 1, "{value}");
    assert_eq!(tasks[0]["id"], "buena");
    let reason = value["partial_reason"].as_str().expect("reason");
    assert!(reason.contains("rota"), "{reason}");
    assert!(
        !reason.contains(harness.dir.path.to_string_lossy().as_ref()),
        "sin rutas en el estado: {reason}"
    );
    harness.stop();
}

#[test]
fn git_state_is_read_only_per_project_and_needs_the_token() {
    let repo = TempDir::new("git-repo");
    let plain = TempDir::new("git-plain");
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(&repo.path)
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q", "-b", "trunk"]);
    fs::write(repo.path.join("uno.txt"), "uno\n").expect("file");
    git(&["add", "-A"]);
    git(&[
        "-c",
        "user.name=T",
        "-c",
        "user.email=t@e",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "-m",
        "seed",
    ]);
    fs::write(repo.path.join("uno.txt"), "uno\ndos\n").expect("change");
    let repo_arg = repo.path.to_string_lossy().to_string();
    let plain_arg = plain.path.to_string_lossy().to_string();

    let mut harness =
        Harness::start_with("git", &["--project", &repo_arg, "--project", &plain_arg]);
    let (status, _) = harness.get("/api/git", None);
    assert_eq!(status, 401);

    let (status, body) = harness.get("/api/git", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["schema"], "harpe-git/v1");
    assert!(value["generated_at"].as_u64().unwrap_or(0) > 0);
    let rows = value["projects"].as_array().expect("projects");
    assert_eq!(
        rows.len(),
        3,
        "repo, carpeta común y el root de --dir: {value}"
    );
    let dirty = rows
        .iter()
        .find(|row| row["branch"] == "trunk")
        .expect("repo row");
    assert_eq!(dirty["dirty"], true);
    assert_eq!(dirty["changed"], 1);
    assert!(dirty["error"].is_null(), "{dirty}");
    let plain_row = rows
        .iter()
        .find(|row| row["error"] == "no repo")
        .expect("no repo row");
    assert!(plain_row["branch"].is_null(), "{plain_row}");
    assert_eq!(plain_row["changed"], 0);
    let text = String::from_utf8_lossy(&body);
    assert!(!text.contains(&repo_arg), "sin rutas: {text}");
    assert!(!text.contains("test-token"), "sin token: {text}");
    assert!(!text.contains("origin"), "sin remotos: {text}");

    let (status, _, _) = harness.request(
        "POST",
        "/api/git",
        &[("Authorization", "Bearer test-token")],
    );
    assert_eq!(status, 405, "sólo lectura");

    // `/api/state` keeps its shape and never grows a `git` key.
    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let state: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert!(state.get("git").is_none(), "{state}");
    assert!(state["tasks"].is_array());
    assert!(state["capabilities"].is_object());
    harness.stop();
}

#[test]
fn home_carries_the_shortcuts_help_and_the_boot_table() {
    let mut harness = Harness::start("shortcuts");
    let (status, head, body) =
        harness.request("GET", "/home", &[("Authorization", "Bearer test-token")]);
    assert_eq!(status, 200);
    assert!(head.contains("script-src 'self'"), "{head}");
    assert!(!head.contains("unsafe-inline"), "{head}");
    let html = String::from_utf8_lossy(&body);
    for id in ["help-view", "help-keys", "help-close"] {
        assert!(html.contains(&format!("id=\"{id}\"")), "falta {id}");
    }
    let marker = r#"<script type="application/json" id="home-boot">"#;
    let at = html.find(marker).expect("boot") + marker.len();
    let rest = &html[at..];
    let end = rest.find("</script>").expect("close");
    let boot: serde_json::Value = serde_json::from_str(&rest[..end]).expect("boot JSON");
    let shortcuts = boot["shortcuts"].as_array().expect("shortcuts");
    assert!(shortcuts.iter().any(|row| row["key"] == "?"), "{boot}");

    let (status, js) = harness.get("/home.js", Some("test-token"));
    assert_eq!(status, 200);
    let js = String::from_utf8_lossy(&js);
    assert!(!js.contains("innerHTML"), "sin innerHTML");
    assert!(js.contains("boot.shortcuts"), "la ayuda sale del boot");
    harness.stop();
}

/// AC-4: home.js wires the issue notices next to the PR ones: the
/// `createIssueAvisos` instance, `feed` before `githubRows` is overwritten, and
/// `clearPending` when the switch goes off.
#[test]
fn home_js_wires_issue_notices_in_order() {
    let mut harness = Harness::start("home-issue-notices");
    let (status, js) = harness.get("/home.js", Some("test-token"));
    assert_eq!(status, 200);
    let js = String::from_utf8_lossy(&js);
    assert!(
        js.contains("const issueAvisos = window.HarpeAvisos.createIssueAvisos({"),
        "falta la instancia issueAvisos"
    );
    assert!(
        js.contains("issueAvisos.feed(data)"),
        "falta issueAvisos.feed"
    );
    assert!(
        js.contains("issueAvisos.clearPending()"),
        "falta issueAvisos.clearPending"
    );
    let pr_feed = js.find("prAvisos.feed(data)").expect("prAvisos.feed");
    let issue_feed = js.find("issueAvisos.feed(data)").expect("issueAvisos.feed");
    let rows_at = js
        .find("githubRows = data.projects || []")
        .expect("githubRows");
    assert!(
        pr_feed < issue_feed && issue_feed < rows_at,
        "issueAvisos.feed va después de prAvisos.feed y antes de githubRows"
    );
    let clear_pr = js
        .find("prAvisos.clearPending()")
        .expect("prAvisos.clearPending");
    let clear_issue = js
        .find("issueAvisos.clearPending()")
        .expect("issueAvisos.clearPending");
    assert!(
        clear_pr < clear_issue,
        "clearPending de issue junto al de PR"
    );
    harness.stop();
}

#[test]
fn without_a_token_the_shell_is_unauthorized() {
    let mut harness = Harness::start("auth");
    let (status, body) = harness.get("/api/state", None);
    assert_eq!(status, 401);
    assert!(String::from_utf8_lossy(&body).contains("token"));

    let (status, _) = harness.get("/api/state", Some("wrong"));
    assert_eq!(status, 401);

    let (status, _) = harness.get("/api/health", Some("test-token"));
    assert_eq!(status, 200);

    let (status, html) = harness.get("/", Some("test-token"));
    assert_eq!(status, 200);
    let html = String::from_utf8_lossy(&html);
    assert!(html.contains("<noscript>"), "{html}");
    assert!(html.contains("app.js"), "{html}");

    // Only GET/HEAD; a foreign Origin is refused even with a valid token.
    let (status, _, _) = harness.request(
        "POST",
        "/api/state",
        &[("Authorization", "Bearer test-token")],
    );
    assert_eq!(status, 405);
    let (status, _, _) = harness.request(
        "GET",
        "/api/state",
        &[
            ("Authorization", "Bearer test-token"),
            ("Origin", "http://127.0.0.1:1"),
        ],
    );
    assert_eq!(status, 403);
    let (status, head, body) =
        harness.request("HEAD", "/", &[("Authorization", "Bearer test-token")]);
    assert_eq!(status, 200);
    assert!(body.is_empty(), "HEAD must not carry a body");
    assert!(head.contains("content-security-policy"), "{head}");

    // `?t=` logs in once and redirects with an HttpOnly cookie.
    let (status, head, _) = harness.request("GET", "/?t=test-token", &[]);
    assert_eq!(status, 302, "{head}");
    assert!(
        head.contains("set-cookie: harpe_session=test-token"),
        "{head}"
    );
    assert!(head.contains("httponly"), "{head}");
    let (status, _, _) = harness.request(
        "GET",
        "/api/state",
        &[("Cookie", "harpe_session=test-token")],
    );
    assert_eq!(status, 200);
    harness.stop();
}

#[test]
fn the_project_is_not_modified_by_reading() {
    let mut harness = Harness::start("readonly");
    git_in(&harness.dir.path, &["init", "-q"]);
    git_in(&harness.dir.path, &["add", "-A"]);
    git_in(
        &harness.dir.path,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@e",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "seed",
        ],
    );
    fs::write(harness.dir.path.join("memo.txt"), "cambio\n").expect("edit");

    let before = digest(&harness.dir.path);
    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert!(value["loose"].is_array());
    let (status, _) = harness.get("/", Some("test-token"));
    assert_eq!(status, 200);
    let (status, _) = harness.get("/api/providers/detect", Some("test-token"));
    assert_eq!(status, 200);
    let (status, body) = harness.get("/api/projects", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let id = value["projects"][0]["id"].as_str().expect("id").to_owned();
    let (status, _) = harness.get(
        &format!("/api/files?project={id}&path="),
        Some("test-token"),
    );
    assert_eq!(status, 200);
    let (status, _) = harness.get(
        &format!("/api/file?project={id}&path=memo.txt"),
        Some("test-token"),
    );
    assert_eq!(status, 200);
    assert_eq!(
        digest(&harness.dir.path),
        before,
        "reading wrote files (including .git/index)"
    );
    harness.stop();
}

#[test]
fn a_stale_cookie_does_not_lock_out_a_new_token() {
    let mut harness = Harness::start("stale");
    let (status, head, _) = harness.request(
        "GET",
        "/?t=test-token",
        &[("Cookie", "harpe_session=old-token")],
    );
    assert_eq!(status, 302, "{head}");
    assert!(
        head.contains("set-cookie: harpe_session=test-token"),
        "{head}"
    );

    let port = harness.port;
    let (status, _, _) = harness.request(
        "GET",
        "/api/state",
        &[
            ("Authorization", "Bearer test-token"),
            ("Origin", &format!("http://localhost:{port}")),
        ],
    );
    assert_eq!(status, 200);
    harness.stop();
}

#[test]
fn an_empty_token_is_a_startup_error() {
    let mut child = harpe()
        .args(["serve", "--token", "", "--port", "0"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("serve");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait().expect("status") {
            assert!(!status.success());
            let mut stderr = String::new();
            child
                .stderr
                .take()
                .expect("stderr")
                .read_to_string(&mut stderr)
                .expect("read");
            assert!(stderr.contains("--token no puede estar vacío"), "{stderr}");
            return;
        }
        assert!(
            Instant::now() < deadline,
            "serve did not reject an empty token"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn closing_serve_releases_the_port() {
    let mut harness = Harness::start("port");
    let port = harness.port;
    harness.stop();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return;
        }
        assert!(Instant::now() < deadline, "port {port} still bound");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn security_headers_and_no_store_are_present() {
    let mut harness = Harness::start("headers");
    let (_, html_head, _) = harness.request("GET", "/", &[("Authorization", "Bearer test-token")]);
    assert!(html_head.contains("content-security-policy"), "{html_head}");
    assert!(
        html_head.contains("referrer-policy: no-referrer"),
        "{html_head}"
    );
    assert!(
        html_head.contains("x-content-type-options: nosniff"),
        "{html_head}"
    );
    let (_, api_head, _) = harness.request(
        "GET",
        "/api/state",
        &[("Authorization", "Bearer test-token")],
    );
    assert!(api_head.contains("cache-control: no-store"), "{api_head}");
    harness.stop();
}

#[test]
fn assets_are_embedded_and_self_contained() {
    let mut harness = Harness::start("assets");
    let (status, _, js) =
        harness.request("GET", "/app.js", &[("Authorization", "Bearer test-token")]);
    assert_eq!(status, 200);
    let js = String::from_utf8_lossy(&js);
    assert!(js.contains("/api/state"), "{js}");
    assert!(!js.contains("http://"), "{js}");
    let (status, _, css) =
        harness.request("GET", "/app.css", &[("Authorization", "Bearer test-token")]);
    assert_eq!(status, 200);
    assert!(String::from_utf8_lossy(&css).contains("@media"));
    harness.stop();
}

#[test]
fn state_carries_the_new_sections_even_without_sessions() {
    let mut harness = Harness::start("sections");
    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert!(value["inbox"].is_array(), "{value}");
    assert!(value["partial"].is_boolean(), "{value}");
    assert!(value["partial_reason"].is_null() || value["partial_reason"].is_string());
    harness.stop();
}

#[test]
fn health_names_the_wire_protocol() {
    let mut harness = Harness::start("health");
    let (status, body) = harness.get("/api/health", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["ok"], true);
    assert_eq!(value["protocol"], 1);
    assert!(value["version"].as_str().unwrap_or("").starts_with("0."));
    harness.stop();
}

#[test]
fn a_real_session_carries_diff_routing_and_inbox() {
    let mut harness = Harness::start("live");
    git_in(&harness.dir.path, &["init", "-q"]);
    git_in(&harness.dir.path, &["add", "-A"]);
    git_in(
        &harness.dir.path,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@e",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "seed",
        ],
    );
    fs::write(harness.dir.path.join("memo.txt"), "cambio\n").expect("edit");
    harness.open_session();

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut found = None;
    while Instant::now() < deadline {
        let (status, body) = harness.get("/api/state", Some("test-token"));
        if status == 200 {
            let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
            let mut all: Vec<serde_json::Value> =
                value["loose"].as_array().cloned().unwrap_or_default();
            if let Some(workspaces) = value["workspaces"].as_array() {
                for workspace in workspaces {
                    for tab in workspace["tabs"].as_array().into_iter().flatten() {
                        all.extend(tab["sessions"].as_array().cloned().unwrap_or_default());
                    }
                }
            }
            // A busy run can cross the section deadline and omit routing; wait
            // for a response that carries both instead of failing on the first.
            if let Some(session) = all
                .into_iter()
                .find(|session| session["diff"].is_object() && session["routing"].is_object())
            {
                found = Some((value, session));
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let (value, session) = found.expect("a listed session");
    assert_eq!(session["diff"]["available"], true, "{session}");
    assert!(
        session["diff"]["files"].as_u64().unwrap_or(0) >= 1,
        "{session}"
    );
    assert!(session["routing"].is_object(), "{session}");
    assert!(value["inbox"].is_array(), "{value}");
    harness.stop();
}

/// The session's patch, on demand: token, files, rows, `+1`/`-1`, and no
/// absolute path or token in the body.
#[test]
fn api_diff_serves_the_session_patch_without_paths_or_token() {
    let harness = Harness::start("api-diff");
    harness.prepare_ack_repo();
    harness.open_session();
    let session = harness.session_id();
    let (status, _) = harness.get(&format!("/api/diff?session={session}"), None);
    assert_eq!(status, 401);
    let (status, body) = harness.get(&format!("/api/diff?session={session}"), Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("diff JSON");
    assert_eq!(value["schema"], "harpe-diff/v1");
    assert_eq!(value["available"], true);
    assert_eq!(value["session"], session);
    let files = value["files"].as_array().expect("files");
    let readme = files
        .iter()
        .find(|file| file["path"] == "README.md")
        .expect("README.md");
    assert_eq!(readme["status"], "modified");
    assert_eq!(readme["added"], 1);
    assert_eq!(readme["removed"], 0);
    assert!(readme["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .any(|row| row["kind"] == "add" && row["line"] == 2));
    let text = String::from_utf8_lossy(&body);
    assert!(
        !text.contains(&harness.dir.path.display().to_string()),
        "the body must not carry the temp path"
    );
    assert!(
        !text.contains("test-token"),
        "the body must not carry the token"
    );
}

/// An unknown session is 404, `POST` is 405, and a session with no directory
/// answers 200 with `available:false`.
#[test]
fn api_diff_rejects_unknown_sessions_and_says_sin_directorio() {
    let harness = Harness::start("api-diff-miss");
    harness.open_session_at(Path::new("."));
    let session = harness.session_id();
    let (status, _) = harness.get("/api/diff?session=no-existe", Some("test-token"));
    assert_eq!(status, 404);
    let (status, _, _) = harness.request(
        "POST",
        &format!("/api/diff?session={session}"),
        &[("Authorization", "Bearer test-token")],
    );
    assert_eq!(status, 405);
    let (status, body) = harness.get(&format!("/api/diff?session={session}"), Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("diff JSON");
    assert_eq!(value["available"], false);
    assert_eq!(value["reason"], "sin directorio");
}

/// `/api/diff` is additive: the poll keeps its schema and gains no patch.
#[test]
fn api_diff_does_not_change_the_state_poll() {
    let harness = Harness::start("api-diff-state");
    harness.prepare_ack_repo();
    harness.open_session();
    // The first poll can come without the diff summary (it has its own budget
    // under load), so warm it up instead of asserting on a cold read.
    let mut before = harness.state();
    for _ in 0..30 {
        if !before["loose"][0]["diff"].is_null() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        before = harness.state();
    }
    assert!(
        !before["loose"][0]["diff"].is_null(),
        "el poll no llegó a publicar el resumen del diff"
    );
    let session = harness.session_id();
    let (status, _) = harness.get(&format!("/api/diff?session={session}"), Some("test-token"));
    assert_eq!(status, 200);
    let after = harness.state();
    assert_eq!(after["schema"], "harpe-web/v1");
    let keys = |value: &serde_json::Value| {
        value
            .as_object()
            .expect("object")
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&before), keys(&after));
    assert_eq!(before["loose"][0]["id"], after["loose"][0]["id"]);
    // 0187: reading the patch is additive, the summary of the poll does not move.
    assert_eq!(before["loose"][0]["diff"], after["loose"][0]["diff"]);
    let text = serde_json::to_string(&after).expect("json");
    assert!(!text.contains("\"patch\""), "{text}");
}

/// One receipt written into the `.harpe` of the harness.
fn write_receipt(root: &Path, receipt: &harpe_receipts::Receipt) {
    let dir = root.join(".harpe/receipts");
    fs::create_dir_all(&dir).expect("receipts dir");
    fs::write(
        dir.join(format!("{}.json", receipt.id)),
        serde_json::to_string(receipt).expect("json"),
    )
    .expect("receipt");
}

fn sample_receipt(
    id: &str,
    verdict: &str,
    passed: usize,
    failed: usize,
) -> harpe_receipts::Receipt {
    harpe_receipts::Receipt {
        id: id.to_owned(),
        date: id[..10].to_owned(),
        candidate: "b".repeat(64),
        verdict: verdict.to_owned(),
        passed,
        failed,
        checks: (0..passed + failed)
            .map(|index| harpe_receipts::CheckResult {
                name: format!("check{index}"),
                command: vec!["cargo".to_owned(), "test".to_owned()],
                ok: index < passed,
                exit_code: Some(i32::from(index >= passed)),
                duration_ms: 10,
                output: if index < passed {
                    "todo bien".to_owned()
                } else {
                    "error[E0308]: tipos distintos".to_owned()
                },
                findings: Vec::new(),
            })
            .collect(),
    }
}

#[test]
fn api_receipts_lists_the_newest_receipt_without_paths_or_token() {
    let harness = Harness::start("api-receipts");
    write_receipt(
        &harness.dir.path,
        &sample_receipt("2026-12-09-abcdef123456-1a2b3c4d", "fallo", 4, 1),
    );
    let (status, _) = harness.get("/api/receipts", None);
    assert_eq!(status, 401);
    let (status, body) = harness.get("/api/receipts", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("receipts JSON");
    assert_eq!(value["schema"], "harpe-receipts/v1");
    let rows = value["receipts"].as_array().expect("rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["verdict"], "fallo");
    assert_eq!(rows[0]["passed"], 4);
    assert_eq!(rows[0]["failed"], 1);
    assert_eq!(rows[0]["checks"], 5);
    assert!(rows[0]["age_ms"].as_u64().is_some());
    let text = String::from_utf8_lossy(&body);
    assert!(!text.contains(&harness.dir.path.display().to_string()));
    assert!(!text.contains("test-token"));
    let (status, _, _) = harness.request(
        "POST",
        "/api/receipts",
        &[("Authorization", "Bearer test-token")],
    );
    assert_eq!(status, 405);
}

#[test]
fn api_receipt_serves_the_detail_and_404s_a_bad_id() {
    let harness = Harness::start("api-receipt");
    write_receipt(
        &harness.dir.path,
        &sample_receipt("2026-12-09-abcdef123456-1a2b3c4d", "fallo", 4, 1),
    );
    write_receipt(
        &harness.dir.path,
        &sample_receipt("2026-12-09-abcdef123456-2b3c4d5e", "sin checks", 0, 0),
    );
    let id = "2026-12-09-abcdef123456-1a2b3c4d";
    let (status, body) = harness.get(&format!("/api/receipts/{id}"), Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("receipt JSON");
    assert_eq!(value["schema"], "harpe-receipt/v1");
    let checks = value["receipt"]["checks"].as_array().expect("checks");
    assert_eq!(checks.len(), 5);
    let failed = checks
        .iter()
        .find(|check| check["ok"] == false)
        .expect("failed check");
    assert_eq!(failed["exit_code"], 1);
    assert!(failed["output"].as_str().unwrap_or("").contains("E0308"));
    let (status, _) = harness.get("/api/receipts/no-existe", Some("test-token"));
    assert_eq!(status, 404);
    let (status, _) = harness.get("/api/receipts/..%2Fx", Some("test-token"));
    assert_eq!(status, 404);
    let (status, body) = harness.get(
        "/api/receipts/2026-12-09-abcdef123456-2b3c4d5e",
        Some("test-token"),
    );
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("receipt JSON");
    assert_eq!(value["receipt"]["verdict"], "sin checks");
    assert_eq!(value["receipt"]["checks"].as_array().map(Vec::len), Some(0));
}

#[test]
fn api_receipts_leaves_the_state_poll_alone_and_an_empty_dir_is_honest() {
    let harness = Harness::start("api-receipts-state");
    harness.open_session();
    let before = harness.state();
    let (status, body) = harness.get("/api/receipts", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("receipts JSON");
    assert_eq!(value["receipts"].as_array().map(Vec::len), Some(0));
    assert!(value["error"].is_null());
    let after = harness.state();
    assert_eq!(after["schema"], "harpe-web/v1");
    let text = serde_json::to_string(&after).expect("json");
    assert!(!text.contains("\"receipts\""), "{text}");
    assert_eq!(before["loose"][0]["id"], after["loose"][0]["id"]);
}

/// `GET /api/search`: token, project id and query required; never a path.
#[test]
fn api_search_validates_the_request_and_returns_hits() {
    let harness = Harness::start("api-search");
    fs::write(harness.dir.path.join("notas.txt"), "alfa\nmarca aqui\n").expect("file");
    fs::create_dir_all(harness.dir.path.join("src")).expect("src");
    fs::write(
        harness.dir.path.join("src/marca-otra.txt"),
        "marca en src\n",
    )
    .expect("file");
    let project = harness.project_id("dir");
    let (status, _) = harness.get(&format!("/api/search?project={project}&q=marca"), None);
    assert_eq!(status, 401);
    let (status, _) = harness.get("/api/search?q=marca", Some("test-token"));
    assert_eq!(status, 400, "falta project");
    let (status, _) = harness.get(
        &format!("/api/search?project={project}"),
        Some("test-token"),
    );
    assert_eq!(status, 400, "falta q");
    let (status, _) = harness.get(
        &format!("/api/search?project={project}&q=m"),
        Some("test-token"),
    );
    assert_eq!(status, 400, "una letra no alcanza");
    let (status, _) = harness.get("/api/search?project=no-existe&q=marca", Some("test-token"));
    assert_eq!(status, 404, "proyecto desconocido");
    let (status, _, _) = harness.request(
        "POST",
        &format!("/api/search?project={project}&q=marca"),
        &[("Authorization", "Bearer test-token")],
    );
    assert_eq!(status, 405);
    let (status, body) = harness.get(
        &format!("/api/search?project={project}&q=marca"),
        Some("test-token"),
    );
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("search JSON");
    assert_eq!(value["schema"], "harpe-search/v1");
    let files = value["files"].as_array().expect("files");
    assert_eq!(files.len(), 2, "{value}");
    let content = files
        .iter()
        .find(|file| file["path"] == "notas.txt")
        .expect("content hit");
    assert_eq!(content["name"], false);
    assert_eq!(content["lines"][0]["line"], 2);
    assert!(content["lines"][0]["text"]
        .as_str()
        .unwrap_or("")
        .contains("marca"));
    let named = files
        .iter()
        .find(|file| file["path"] == "src/marca-otra.txt")
        .expect("name hit");
    assert_eq!(named["name"], true);
    assert!(value["scanned"]["files"].as_u64().unwrap_or(0) >= 2);
    assert_eq!(value["truncated"], false);
    assert_eq!(value["deadline"], false);
    let text = String::from_utf8_lossy(&body);
    assert!(!text.contains(&harness.dir.path.display().to_string()));
    assert!(!text.contains("test-token"));
}

/// A project without matches answers 200 with the counters, not a 404.
#[test]
fn api_search_without_matches_is_an_honest_empty() {
    let harness = Harness::start("api-search-empty");
    fs::write(harness.dir.path.join("a.txt"), "nada\n").expect("file");
    let project = harness.project_id("dir");
    let (status, body) = harness.get(
        &format!("/api/search?project={project}&q=zzz"),
        Some("test-token"),
    );
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("search JSON");
    assert_eq!(value["files"].as_array().map(Vec::len), Some(0));
    assert!(value["scanned"]["files"].as_u64().unwrap_or(0) >= 1);
}

/// The search is additive: the poll keeps its schema and gains no search key.
#[test]
fn api_search_does_not_change_the_state_poll() {
    let harness = Harness::start("api-search-state");
    fs::write(harness.dir.path.join("a.txt"), "marca\n").expect("file");
    harness.open_session();
    let before = harness.state();
    let project = harness.project_id("dir");
    let (status, _) = harness.get(
        &format!("/api/search?project={project}&q=marca"),
        Some("test-token"),
    );
    assert_eq!(status, 200);
    let after = harness.state();
    assert_eq!(after["schema"], "harpe-web/v1");
    assert_eq!(before["loose"][0]["id"], after["loose"][0]["id"]);
    let keys = |value: &serde_json::Value| {
        value
            .as_object()
            .expect("object")
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&before), keys(&after));
    let text = serde_json::to_string(&after).expect("json");
    assert!(!text.contains("\"search\""), "{text}");
}

/// A padded query is trimmed before validation: `"  "` and `" a "` cost a 400,
/// not a match against everything.
#[test]
fn api_search_trims_the_query_before_validating_it() {
    let harness = Harness::start("api-search-trim");
    fs::write(harness.dir.path.join("a.txt"), "alfa\n").expect("file");
    let project = harness.project_id("dir");
    for q in ["%20%20", "%20a%20", "a"] {
        let (status, _) = harness.get(
            &format!("/api/search?project={project}&q={q}"),
            Some("test-token"),
        );
        assert_eq!(status, 400, "q={q:?}");
    }
    let (status, body) = harness.get(
        &format!("/api/search?project={project}&q=%20alfa%20"),
        Some("test-token"),
    );
    assert_eq!(status, 200, "con recorte sí vale");
    let value: serde_json::Value = serde_json::from_slice(&body).expect("search JSON");
    assert_eq!(value["q"], "alfa");
    assert_eq!(value["files"].as_array().map(Vec::len), Some(1));
}

/// The notices switch is page state: strict CSP, no new endpoint, and the
/// control is in the HTML.
#[test]
fn the_home_ships_the_notices_switch_without_relaxing_csp() {
    let harness = Harness::start("home-notify");
    let (status, head, body) =
        harness.request("GET", "/home", &[("Authorization", "Bearer test-token")]);
    assert_eq!(status, 200);
    assert!(
        head.contains("content-security-policy: default-src 'self'"),
        "{head}"
    );
    assert!(!head.contains("unsafe-inline"), "{head}");
    let html = String::from_utf8_lossy(&body);
    assert!(html.contains("id=\"inbox-notify\""), "el control de avisos");
    assert!(html.contains("avisos: off"), "arranca apagado");
}

mod support;

/// The GitHub tests each start a `serve` and run `git` for every project while
/// the suite runs in parallel; the 300 ms remote budget and the 500 ms
/// eligibility window are tight under that load, so they take turns. The
/// deadline path itself is covered by `github_times_out_with_a_partial_answer`.
static GITHUB_SERIAL: Mutex<()> = Mutex::new(());

fn github_guard() -> std::sync::MutexGuard<'static, ()> {
    GITHUB_SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
/// A harness whose `serve` sees the `gh` stub first in `PATH` and a fixture.
fn github_harness_with_path(
    label: &str,
    fixture: &str,
    exit: &str,
    sleep_ms: &str,
    path: &str,
) -> (Harness, PathBuf) {
    let fixture = support::fixture(&format!("{label}.json"), fixture);
    let log = support::log_for(label);
    let fixture_text = fixture.to_str().expect("fixture").to_owned();
    let log_text = log.to_str().expect("log").to_owned();
    let path = path.to_owned();
    let env: Vec<(String, String)> = vec![
        ("PATH".to_owned(), path),
        ("HARPE_GH_FIXTURE".to_owned(), fixture_text),
        ("HARPE_GH_LOG".to_owned(), log_text),
        ("HARPE_GH_EXIT".to_owned(), exit.to_owned()),
        ("HARPE_GH_SLEEP_MS".to_owned(), sleep_ms.to_owned()),
    ];
    let refs: Vec<(&str, &str)> = env
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    (Harness::start_env(label, &["--allow-github"], &refs), log)
}

fn github_harness(label: &str, fixture: &str, exit: &str, sleep_ms: &str) -> (Harness, PathBuf) {
    let path = support::path_with_stub();
    github_harness_with_path(label, fixture, exit, sleep_ms, &path)
}

/// The harness with one project that is a git repo with a GitHub remote.
fn github_repo_with_path(
    label: &str,
    remotes: &[(&str, &str)],
    fixture: &str,
    exit: &str,
    sleep_ms: &str,
    path: &str,
) -> (Harness, PathBuf) {
    let path = path.to_owned();
    let log = support::log_for(label);
    // A temp folder per repo, created before the serve starts.
    let dir = std::env::temp_dir().join(format!("harpe-gh-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let mut args: Vec<String> = Vec::new();
    for (index, (name, remote)) in remotes.iter().enumerate() {
        let repo = dir.join(name);
        support::repo_with_remote(&repo, remote);
        args.push("--project".to_owned());
        args.push(repo.to_string_lossy().into_owned());
        let _ = index;
    }
    let fixture_path = support::fixture(&format!("{label}.json"), fixture);
    let env: Vec<(String, String)> = vec![
        ("PATH".to_owned(), path),
        (
            "HARPE_GH_FIXTURE".to_owned(),
            fixture_path.to_string_lossy().into_owned(),
        ),
        (
            "HARPE_GH_LOG".to_owned(),
            log.to_string_lossy().into_owned(),
        ),
        ("HARPE_GH_EXIT".to_owned(), exit.to_owned()),
        ("HARPE_GH_SLEEP_MS".to_owned(), sleep_ms.to_owned()),
    ];
    let mut extra: Vec<&str> = vec!["--allow-github"];
    for arg in &args {
        extra.push(arg.as_str());
    }
    let refs: Vec<(&str, &str)> = env
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    (Harness::start_env(label, &extra, &refs), log)
}

fn github_repo(
    label: &str,
    remotes: &[(&str, &str)],
    fixture: &str,
    exit: &str,
    sleep_ms: &str,
) -> (Harness, PathBuf) {
    let path = support::path_with_stub();
    github_repo_with_path(label, remotes, fixture, exit, sleep_ms, &path)
}

/// AC-1: without the flag the answer is gated and `gh` never runs.
#[test]
fn github_is_gated_off_and_never_spawns_gh() {
    let _guard = github_guard();
    // One GitHub project and a stub that logs: the gate must stop it before
    // any eligibility work, with no `gh` run at all.
    let bucket = std::env::temp_dir().join(format!("harpe-gh-gated-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&bucket);
    let repo = bucket.join("repo");
    support::repo_with_remote(&repo, "https://github.com/o/r.git");
    let repo_arg = repo.to_string_lossy().into_owned();
    let fixture = support::fixture(
        "gated.json",
        &support::batch(&[("p0", 1, "no", false, "", "SUCCESS")]),
    );
    let log = support::log_for("github-gated");
    let path = support::path_with_stub();
    let harness = Harness::start_env(
        "github-gated",
        &["--project", &repo_arg],
        &[
            ("PATH", &path),
            ("HARPE_GH_FIXTURE", fixture.to_str().expect("fixture")),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
        ],
    );
    let (status, body) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["schema"], "harpe-github/v1");
    assert_eq!(value["gated"], true);
    assert_eq!(value["projects"].as_array().map(Vec::len), Some(0));
    assert!(
        support::invocations_at(&log).is_empty(),
        "el gate no invoca gh"
    );
    let _ = std::fs::remove_dir_all(&bucket);
}

/// AC-12: the GitHub line and its separator ship hidden, so the first paint
/// never flashes a lone `·` before the data arrives.
#[test]
fn the_home_ships_the_github_line_hidden() {
    let harness = Harness::start("home-github-hidden");
    let (status, _, body) =
        harness.request("GET", "/home", &[("Authorization", "Bearer test-token")]);
    assert_eq!(status, 200);
    let html = String::from_utf8_lossy(&body);
    assert!(
        html.contains(r#"id="projects-github" class="github-head" hidden"#),
        "la línea de GitHub arranca oculta"
    );
    assert!(
        html.contains(r#"id="projects-git-sep" class="git-sep" hidden"#),
        "el separador arranca oculto"
    );
}

/// AC-2: `/api/github` needs the panel token and only reads.
#[test]
fn github_needs_the_token_and_only_reads() {
    let _guard = github_guard();
    let (harness, _log) = github_harness("github-token", &support::batch(&[]), "0", "0");
    let (status, _) = harness.get("/api/github", None);
    assert_eq!(status, 401);
    let (status, _, _) = harness.request(
        "POST",
        "/api/github",
        &[("Authorization", "Bearer test-token")],
    );
    assert_eq!(status, 405);
    let (status, _) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
}

/// AC-3: the open PR and its check counts, with no remote, path or token in the body.
#[test]
fn github_returns_the_open_pr_and_checks() {
    let _guard = github_guard();
    let fixture = support::batch(&[
        ("p0", 12, "arregla el poll", false, "APPROVED", "SUCCESS"),
        ("p1", 7, "otro repo", true, "CHANGES_REQUESTED", "FAILURE"),
    ]);
    let (harness, _log) = github_repo(
        "github-ok",
        &[
            ("uno", "git@github.com:o/r.git"),
            ("dos", "https://github.com/o/s.git"),
        ],
        &fixture,
        "0",
        "0",
    );
    let (status, body) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["gated"], false);
    let rows = value["projects"].as_array().expect("rows");
    let first = rows
        .iter()
        .find(|row| row["pull"]["number"] == 12)
        .expect("PR 12");
    assert_eq!(first["state"], "ok");
    assert_eq!(first["pull"]["title"], "arregla el poll");
    assert_eq!(first["pull"]["draft"], false);
    assert_eq!(first["pull"]["review"], "aprobado");
    assert_eq!(first["pull"]["checks"]["ok"], 1);
    let second = rows
        .iter()
        .find(|row| row["pull"]["number"] == 7)
        .expect("PR 7");
    assert_eq!(second["pull"]["draft"], true);
    assert_eq!(second["pull"]["review"], "cambios pedidos");
    assert_eq!(second["pull"]["checks"]["fail"], 1);
    // AC-1/AC-2: the same answer carries the short lists, with GitHub's URLs.
    assert_eq!(first["pulls"][0]["number"], 12);
    assert_eq!(first["pulls_total"], 1);
    assert_eq!(first["pulls_truncated"], false);
    assert_eq!(first["issues"][0]["number"], 112);
    assert_eq!(first["issues_total"], 1);
    assert!(first["pulls"][0]["url"]
        .as_str()
        .expect("url")
        .starts_with("https://github.com/"));
    // The remote, the token and the stub's path never travel in the body.
    let text = String::from_utf8_lossy(&body);
    assert!(!text.contains("git@github.com"), "{text}");
    assert!(!text.contains("test-token"), "{text}");
    assert!(!text.contains("harpe-gh-"), "{text}");
    assert!(!text.contains(".git"), "{text}");
}

/// AC-2: the lists come in the same batched answer, keep only GitHub URLs and
/// mark truncation from `totalCount`; a nested `issues` error degrades only
/// that list and leaves the pull.
#[test]
fn github_lists_pulls_and_issues_and_degrades_only_issues() {
    let _guard = github_guard();
    let fixture = support::lists(
        "p0",
        &[(12, "arregla el poll", false), (9, "otra cosa", true)],
        12,
        &[(40, "rompe el poll")],
        3,
    );
    let (harness, _log) = github_repo(
        "github-lists",
        &[("uno", "https://github.com/o/a.git")],
        &fixture,
        "0",
        "0",
    );
    let (status, body) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["partial"], false, "{value}");
    let row = value["projects"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["pull"]["number"] == 12)
        .expect("fila del PR");
    assert_eq!(row["state"], "ok", "{value}");
    assert_eq!(row["pulls"].as_array().map(Vec::len), Some(2), "{value}");
    assert_eq!(row["pulls_total"], 12);
    assert_eq!(row["pulls_truncated"], true);
    assert_eq!(row["issues"].as_array().map(Vec::len), Some(1));
    assert_eq!(row["issues_total"], 3);
    assert_eq!(row["issues_truncated"], true);
    assert!(row["issues_error"].is_null());
    assert_eq!(row["issues_recent"], serde_json::json!([]), "{value}");
    for key in ["pulls", "issues"] {
        for item in row[key].as_array().expect(key) {
            assert!(
                item["url"]
                    .as_str()
                    .expect("url")
                    .starts_with("https://github.com/"),
                "{value}"
            );
        }
    }

    // The same batch with the issue list refused: only that list is lost.
    let mut nested: serde_json::Value = serde_json::from_str(&fixture).expect("fixture");
    nested["data"]["p0"]["issues"] = serde_json::Value::Null;
    nested["errors"] = serde_json::json!([
        {"type": "RATE_LIMITED", "path": ["p0", "issues"], "message": "tarde"}
    ]);
    let nested_body = nested.to_string();
    let (nest, _log) = github_repo(
        "github-lists-nested",
        &[("uno", "https://github.com/o/a.git")],
        &nested_body,
        "1",
        "0",
    );
    let (status, body) = nest.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["partial"], true, "{value}");
    let row = value["projects"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["pull"]["number"] == 12)
        .expect("fila del PR");
    assert_eq!(row["state"], "ok", "{value}");
    assert_eq!(row["pull"]["number"], 12);
    assert_eq!(row["pulls"].as_array().map(Vec::len), Some(2));
    assert_eq!(row["issues"].as_array().map(Vec::is_empty), Some(true));
    assert_eq!(row["issues_error"], "rate");
    assert_eq!(row["issues_recent"], serde_json::json!([]), "{value}");

    // An error under `issuesRecent` degrades the same two issue aliases and
    // keeps the PR and its list.
    let mut recent_nested: serde_json::Value = serde_json::from_str(&fixture).expect("fixture");
    recent_nested["data"]["p0"]["issuesRecent"] = serde_json::Value::Null;
    recent_nested["errors"] = serde_json::json!([
        {"type": "RATE_LIMITED", "path": ["p0", "issuesRecent"], "message": "tarde"}
    ]);
    let (recent, _log) = github_repo(
        "github-lists-recent-nested",
        &[("uno", "https://github.com/o/a.git")],
        &recent_nested.to_string(),
        "1",
        "0",
    );
    let (status, body) = recent.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["partial"], true, "{value}");
    let row = value["projects"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["pull"]["number"] == 12)
        .expect("fila del PR");
    assert_eq!(row["state"], "ok", "{value}");
    assert_eq!(row["pull"]["number"], 12);
    assert_eq!(row["pulls"].as_array().map(Vec::len), Some(2));
    assert_eq!(row["issues_error"], "rate");
    assert_eq!(row["issues"], serde_json::json!([]), "{value}");
    assert_eq!(row["issues_recent"], serde_json::json!([]), "{value}");
}

/// AC-1/AC-2: `issues_recent` is additive on every ok row with the window's
/// state and camelCase timestamps; it caps at five nodes, drops bad states and
/// sanitizes timestamps, while pull/pulls/issues keep their shape.
#[test]
fn github_lists_recent_issues_additive_fields() {
    let _guard = github_guard();
    let mut fixture: serde_json::Value = serde_json::from_str(&support::lists(
        "p0",
        &[(12, "arregla el poll", false), (9, "otra cosa", true)],
        12,
        &[(40, "rompe el poll")],
        3,
    ))
    .expect("fixture");
    fixture["data"]["p0"]["issuesRecent"] = serde_json::json!({"nodes": [
        {"number": 40, "state": "OPEN", "createdAt": "2026-12-15T10:00:00Z", "closedAt": null, "updatedAt": "2026-12-15T10:05:00Z"},
        {"number": 39, "state": "CLOSED", "createdAt": "2026-12-14T10:00:00Z", "closedAt": "2026-12-15T09:00:00Z", "updatedAt": "2026-12-15T09:00:00Z"},
        {"number": 38, "state": "MERGED", "createdAt": "2026-12-14T10:00:00Z"},
        {"number": 37, "state": "OPEN", "createdAt": "2026-12-15T10:00:00Z\n", "updatedAt": "x".repeat(40)},
        {"number": 36, "state": "OPEN"},
        {"number": 35, "state": "OPEN"},
        {"number": 34, "state": "OPEN"}
    ]});
    let (harness, _log) = github_repo(
        "github-lists-recent",
        &[("uno", "https://github.com/o/a.git")],
        &fixture.to_string(),
        "0",
        "0",
    );
    let (status, body) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["partial"], false, "{value}");
    let row = value["projects"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["pull"]["number"] == 12)
        .expect("fila del PR");
    assert_eq!(row["state"], "ok", "{value}");
    assert_eq!(row["pull"]["number"], 12, "pull intacto");
    assert_eq!(row["pulls"].as_array().map(Vec::len), Some(2), "{value}");
    assert_eq!(row["pulls_total"], 12);
    assert_eq!(row["issues"].as_array().map(Vec::len), Some(1), "{value}");
    assert_eq!(row["issues_total"], 3);
    let recent = row["issues_recent"].as_array().expect("issues_recent");
    assert_eq!(recent.len(), 5, "máximo 5 nodos: {value}");
    assert_eq!(
        recent[0],
        serde_json::json!({
            "number": 40, "state": "OPEN",
            "createdAt": "2026-12-15T10:00:00Z", "closedAt": null,
            "updatedAt": "2026-12-15T10:05:00Z"
        })
    );
    assert_eq!(recent[1]["number"], 39);
    assert_eq!(recent[1]["state"], "CLOSED");
    assert_eq!(recent[1]["closedAt"], "2026-12-15T09:00:00Z");
    assert_eq!(recent[2]["number"], 37);
    assert!(recent[2]["createdAt"].is_null(), "timestamp con control");
    assert!(recent[2]["updatedAt"].is_null(), "timestamp largo");
    assert!(recent
        .iter()
        .all(|node| node["state"] == "OPEN" || node["state"] == "CLOSED"));
}

/// AC-4: a project with no repo or no GitHub remote is skipped, not batched.
#[test]
fn github_skips_projects_without_a_github_remote() {
    let _guard = github_guard();
    let fixture = support::batch(&[("p0", 3, "solo este", false, "", "SUCCESS")]);
    // One GitHub project, one without remote and one non-git: only p0 is asked.
    let (harness, log) = github_repo(
        "github-skip",
        &[("ght", "https://github.com/o/gh.git"), ("no", "")],
        &fixture,
        "0",
        "0",
    );
    let (status, body) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let rows = value["projects"].as_array().expect("rows");
    assert!(
        rows.iter().any(|row| row["state"] == "sin remoto"),
        "{value}"
    );
    assert!(rows.iter().any(|row| row["state"] == "sin repo"), "{value}");
    for row in rows {
        assert_eq!(row["issues_recent"], serde_json::json!([]), "{value}");
    }
    let lines = support::invocations_at(&log);
    let query = lines.join("\n");
    assert_eq!(support::calls(&log), 1, "{query}");
    assert!(query.contains("p0:"), "{query}");
    assert!(!query.contains("p1:"), "{query}");
}

/// AC-5: a partial batch keeps the rows that came back and names the rest.
/// AC-6: a body that cannot be read is one generic `error`, never a 500.
#[test]
fn github_keeps_ok_repos_when_the_batch_is_partial() {
    let _guard = github_guard();
    let fixture = support::partial(
        &[("p0", 21)],
        &[("p1", "NOT_FOUND"), ("p2", "RATE_LIMITED")],
    );
    let (harness, _log) = github_repo(
        "github-partial",
        &[
            ("uno", "https://github.com/o/a.git"),
            ("dos", "https://github.com/o/b.git"),
            ("tres", "https://github.com/o/c.git"),
        ],
        &fixture,
        "1",
        "0",
    );
    let (status, body) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["partial"], true, "{value}");
    let rows = value["projects"].as_array().expect("rows");
    let ok = rows
        .iter()
        .find(|row| row["pull"]["number"] == 21)
        .expect("PR 21");
    assert_eq!(ok["state"], "ok");
    let states: Vec<&str> = rows
        .iter()
        .filter_map(|row| row["state"].as_str())
        .filter(|state| *state != "ok" && *state != "sin repo" && *state != "sin remoto")
        .collect();
    assert!(states.contains(&"sin permiso"), "{value}");
    assert!(states.contains(&"rate"), "{value}");

    // A body that cannot be read is one generic failure, never a 500.
    let (broken, _broken_log) = github_repo(
        "github-broken",
        &[("uno", "https://github.com/o/a.git")],
        "{roto",
        "0",
        "0",
    );
    let (status, body) = broken.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert!(
        value["projects"]
            .as_array()
            .expect("rows")
            .iter()
            .any(|row| row["state"] == "error"),
        "{value}"
    );
}

/// AC-7: a slow `gh` is cut at the budget and answered as `deadline`, and the
/// child is killed and reaped: the marker it writes after sleeping never lands.
#[test]
fn github_times_out_with_a_partial_answer() {
    let _guard = github_guard();
    let (harness, log) = github_repo(
        "github-slow",
        &[("uno", "https://github.com/o/a.git")],
        &support::batch(&[("p0", 1, "tarde", false, "", "SUCCESS")]),
        "0",
        "4400",
    );
    let after = format!("{}.after", log.display());
    assert!(!std::path::Path::new(&after).exists());
    let started = Instant::now();
    let (status, body) = harness.get("/api/github", Some("test-token"));
    let elapsed = started.elapsed();
    assert_eq!(status, 200);
    assert!(elapsed >= Duration::from_millis(3800), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(8), "{elapsed:?}");
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["partial"], true, "{value}");
    assert!(
        value["projects"]
            .as_array()
            .expect("rows")
            .iter()
            .any(|row| row["state"] == "deadline"),
        "{value}"
    );
    assert!(
        !std::path::Path::new(&after).exists(),
        "el gh se mata y se reapea"
    );
}

/// AC-8: a missing install or a missing session keeps its own word.
#[test]
fn github_reports_missing_gh_and_missing_session() {
    let _guard = github_guard();
    // `git` is there (the project resolves its remote) but `gh` is not.
    let bucket = std::env::temp_dir().join(format!("harpe-gh-nogh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&bucket);
    let repo = bucket.join("repo");
    support::repo_with_remote(&repo, "https://github.com/o/a.git");
    let repo_arg = repo.to_string_lossy().into_owned();
    let no_gh = support::path_without_gh();
    let harness = Harness::start_env(
        "github-nogh",
        &["--allow-github", "--project", &repo_arg],
        &[("PATH", &no_gh)],
    );
    // A cold runner (macOS Xcode shim, suite in parallel) can take longer than
    // the 300 ms the remote probe gets and answer `deadline`; this AC is the
    // row's word, not the budget, so ask again a few times before failing.
    let value = github_until_resolved(&harness);
    assert!(
        value["projects"]
            .as_array()
            .expect("rows")
            .iter()
            .any(|row| row["state"] == "sin gh"),
        "{value}"
    );
    let _ = std::fs::remove_dir_all(&bucket);

    let (harness, _log) = github_repo(
        "github-nosesion",
        &[("uno", "https://github.com/o/a.git")],
        &support::batch(&[]),
        "4",
        "0",
    );
    let value = github_until_resolved(&harness);
    assert!(
        value["projects"]
            .as_array()
            .expect("rows")
            .iter()
            .any(|row| row["state"] == "sin sesión"),
        "{value}"
    );
}

/// A harness with independent fixtures for `gh <kind> view` (`"pull"` or
/// `"issue"`) and the comments `gh api graphql` query. `with_barrier` enables
/// the stub's parallel handshake only for the parallelism test.
#[allow(clippy::too_many_arguments)]
fn github_comments_harness_inner(
    label: &str,
    kind: &str,
    view_fixture: &str,
    view_exit: &str,
    view_sleep: &str,
    view_stderr: &str,
    comments_fixture: &str,
    comments_exit: &str,
    comments_sleep: &str,
    comments_stderr: &str,
    allow: bool,
    with_barrier: bool,
) -> (Harness, PathBuf) {
    let log = support::log_for(label);
    let path = support::path_with_stub();
    let dir = std::env::temp_dir().join(format!("harpe-gh-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let repo = dir.join("uno");
    support::repo_with_remote(&repo, "https://github.com/o/a.git");
    let repo_arg = repo.to_string_lossy().into_owned();
    let fixture = support::fixture(&format!("{label}-{kind}.json"), view_fixture);
    let comments = support::fixture(&format!("{label}-comments.json"), comments_fixture);
    let barrier = dir.join("barrier");
    let barrier_text = barrier.to_string_lossy().into_owned();
    if with_barrier {
        let _ = std::fs::remove_file(format!("{}.view", barrier.display()));
        let _ = std::fs::remove_file(format!("{}.comments", barrier.display()));
    }
    let mut extra: Vec<&str> = vec!["--project", &repo_arg];
    if allow {
        extra.insert(0, "--allow-github");
    }
    let prefix = if kind == "pull" {
        "HARPE_GH_PULL"
    } else {
        "HARPE_GH_ISSUE"
    };
    let fixture_var = format!("{prefix}_FIXTURE");
    let exit_var = format!("{prefix}_EXIT");
    let sleep_var = format!("{prefix}_SLEEP_MS");
    let stderr_var = format!("{prefix}_STDERR");
    let mut env: Vec<(&str, &str)> = vec![
        ("PATH", path.as_str()),
        ("HARPE_GH_LOG", log.to_str().expect("log")),
        (fixture_var.as_str(), fixture.to_str().expect("fixture")),
        (exit_var.as_str(), view_exit),
        (sleep_var.as_str(), view_sleep),
        (stderr_var.as_str(), view_stderr),
        (
            "HARPE_GH_COMMENTS_FIXTURE",
            comments.to_str().expect("comments"),
        ),
        ("HARPE_GH_COMMENTS_EXIT", comments_exit),
        ("HARPE_GH_COMMENTS_SLEEP_MS", comments_sleep),
        ("HARPE_GH_COMMENTS_STDERR", comments_stderr),
    ];
    if with_barrier {
        env.push(("HARPE_GH_BARRIER", barrier_text.as_str()));
    }
    let harness = Harness::start_env(label, &extra, &env);
    (harness, log)
}

/// The normal detail harness: no parallel handshake in the stub.
#[allow(clippy::too_many_arguments)]
fn github_comments_harness(
    label: &str,
    kind: &str,
    view_fixture: &str,
    view_exit: &str,
    view_sleep: &str,
    view_stderr: &str,
    comments_fixture: &str,
    comments_exit: &str,
    comments_sleep: &str,
    comments_stderr: &str,
    allow: bool,
) -> (Harness, PathBuf) {
    github_comments_harness_inner(
        label,
        kind,
        view_fixture,
        view_exit,
        view_sleep,
        view_stderr,
        comments_fixture,
        comments_exit,
        comments_sleep,
        comments_stderr,
        allow,
        false,
    )
}

/// The parallelism test's harness: `HARPE_GH_BARRIER` is passed only here.
#[allow(clippy::too_many_arguments)]
fn github_comments_barrier_harness(
    label: &str,
    kind: &str,
    view_fixture: &str,
    view_exit: &str,
    view_sleep: &str,
    view_stderr: &str,
    comments_fixture: &str,
    comments_exit: &str,
    comments_sleep: &str,
    comments_stderr: &str,
    allow: bool,
) -> (Harness, PathBuf) {
    github_comments_harness_inner(
        label,
        kind,
        view_fixture,
        view_exit,
        view_sleep,
        view_stderr,
        comments_fixture,
        comments_exit,
        comments_sleep,
        comments_stderr,
        allow,
        true,
    )
}

/// A harness with the batch fixture unused and one `gh pr view` fixture: the
/// pull detail has its own env names on the stub, with an empty comments thread.
fn github_pull_harness(
    label: &str,
    pull_fixture: &str,
    exit: &str,
    sleep_ms: &str,
    stderr: &str,
    allow: bool,
) -> (Harness, PathBuf) {
    let empty = support::comments("pr", 0, &[]);
    github_comments_harness(
        label,
        "pull",
        pull_fixture,
        exit,
        sleep_ms,
        stderr,
        &empty,
        "0",
        "0",
        "",
        allow,
    )
}

/// The id of the project row that is not the `--dir` parent.
fn github_project_id(harness: &Harness) -> String {
    let (status, body) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    value["projects"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["state"] != "sin repo")
        .and_then(|row| row["id"].as_str())
        .expect("project id")
        .to_owned()
}

/// AC-1/AC-2/AC-4: one detail per click with its own cache and checks.
#[test]
fn github_pull_detail_is_on_demand_and_cached() {
    let _guard = github_guard();
    let fixture = support::pull_with_checks(
        12,
        "arregla el poll",
        "OPEN",
        true,
        "MERGEABLE",
        "APPROVED",
        "topic",
        &[
            serde_json::json!({
                "name": "lint",
                "conclusion": "SUCCESS",
                "detailsUrl": "https://github.com/o/r/actions/runs/1/job/2"
            }),
            serde_json::json!({
                "context": "test",
                "state": "PENDING",
                "targetUrl": "https://circleci.com/pipeline/2"
            }),
        ],
    );
    let (harness, log) = github_pull_harness("github-pull", &fixture, "0", "0", "", true);
    let id = github_project_id(&harness);
    let url = format!("/api/github/pull?project={id}&number=12");
    let (status, body) = harness.get(&url, Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["schema"], "harpe-github-pull/v1", "{value}");
    assert_eq!(value["state"], "ok");
    assert_eq!(value["pull"]["number"], 12);
    assert_eq!(value["pull"]["title"], "arregla el poll");
    assert_eq!(value["pull"]["state"], "OPEN");
    assert_eq!(value["pull"]["isDraft"], true);
    assert_eq!(value["pull"]["mergeable"], "MERGEABLE");
    assert_eq!(value["pull"]["review"], "aprobado");
    assert_eq!(value["pull"]["head"], "topic");
    assert_eq!(value["checks"]["state"], "pending");
    assert_eq!(
        value["checks"]["items"].as_array().map(Vec::len),
        Some(2),
        "{value}"
    );
    assert_eq!(
        value["checks"]["items"][0]["url"], "https://github.com/o/r/actions/runs/1/job/2",
        "{value}"
    );
    assert_eq!(value["checks"]["items"][0]["name"], "lint", "{value}");
    assert!(
        value["checks"]["items"][1]["url"].is_null(),
        "host ajeno queda null: {value}"
    );
    assert_eq!(value["checks"]["items"][1]["name"], "test", "{value}");
    assert_eq!(
        value["comments"],
        serde_json::json!({"state": "ok", "total": 0, "truncated": false, "items": []}),
        "{value}"
    );
    let text = String::from_utf8_lossy(&body);
    assert!(!text.contains("git@"), "{text}");
    assert!(!text.contains("test-token"), "{text}");
    assert_eq!(support::pull_calls(&log), 1);
    assert_eq!(support::comment_calls(&log), 1);
    // The second click is the cache: no second process.
    let (status, _) = harness.get(&url, Some("test-token"));
    assert_eq!(status, 200);
    assert_eq!(support::pull_calls(&log), 1, "caché de 30 s");
    assert_eq!(support::comment_calls(&log), 1, "caché de 30 s");
}

/// AC-1/AC-3/AC-4: the words, the gate and the invalid inputs.
#[test]
fn github_pull_words_gate_and_invalid_input() {
    let _guard = github_guard();
    let fixture = support::pull(12, "x", "OPEN", false, "MERGEABLE", "", "main", &[]);
    let stderr = "GraphQL: Could not resolve to a PullRequest with the number of 12.";
    let (harness, log) = github_pull_harness("github-pull-words", &fixture, "1", "0", stderr, true);
    let (status, _) = harness.get("/api/github/pull?project=x&number=12", None);
    assert_eq!(status, 401);
    let id = github_project_id(&harness);
    let (status, body) = harness.get(
        &format!("/api/github/pull?project={id}&number=12"),
        Some("test-token"),
    );
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["state"], "sin PR", "{value}");
    assert!(value["pull"].is_null());
    assert!(value["comments"].is_null(), "{value}");
    let calls = support::pull_calls(&log);
    let comment_calls = support::comment_calls(&log);
    for url in [
        "/api/github/pull?project=nope&number=3".to_owned(),
        format!("/api/github/pull?project={id}&number=0"),
        format!("/api/github/pull?project={id}&number=1000001"),
        format!("/api/github/pull?project={id}&number=abc"),
    ] {
        let (status, body) = harness.get(&url, Some("test-token"));
        assert_eq!(status, 200, "{url}");
        let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(value["state"], "error", "{url}: {value}");
        assert!(value["comments"].is_null(), "{url}: {value}");
    }
    assert_eq!(support::pull_calls(&log), calls, "sin invocar gh");
    assert_eq!(
        support::comment_calls(&log),
        comment_calls,
        "sin invocar comentarios"
    );

    // No flag: gated, no pull, no comments and no process at all.
    let (gated, gated_log) =
        github_pull_harness("github-pull-gated", &fixture, "0", "0", "", false);
    let (status, body) = gated.get("/api/github/pull?project=x&number=12", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["gated"], true, "{value}");
    assert!(value["pull"].is_null());
    assert!(value["comments"].is_null(), "{value}");
    assert_eq!(support::pull_calls(&gated_log), 0);
    assert_eq!(support::comment_calls(&gated_log), 0);

    // Exit 4 keeps its own word.
    let (session, _) = github_pull_harness("github-pull-session", &fixture, "4", "0", "", true);
    let id = github_project_id(&session);
    let (_, body) = session.get(
        &format!("/api/github/pull?project={id}&number=12"),
        Some("test-token"),
    );
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["state"], "sin sesión", "{value}");
    assert!(value["comments"].is_null(), "{value}");
}

/// AC-3/AC-4: a slow `gh pr view` is cut at its own 3 s and reaped.
#[test]
fn github_pull_times_out_and_is_reaped() {
    let _guard = github_guard();
    let fixture = support::pull(12, "tarde", "OPEN", false, "MERGEABLE", "", "main", &[]);
    let (harness, log) = github_pull_harness("github-pull-slow", &fixture, "0", "3600", "", true);
    let id = github_project_id(&harness);
    let after = format!("{}.after", log.display());
    let calls_before = support::pull_calls(&log);
    // The batch call already wrote the marker; a killed pull must not rewrite it.
    let before = std::fs::metadata(&after)
        .and_then(|meta| meta.modified())
        .ok();
    let started = Instant::now();
    let (status, body) = harness.get(
        &format!("/api/github/pull?project={id}&number=12"),
        Some("test-token"),
    );
    let elapsed = started.elapsed();
    assert_eq!(status, 200);
    assert!(
        support::pull_calls(&log) > calls_before,
        "el stub arrancó: el log se escribe antes de dormir"
    );
    assert!(elapsed >= Duration::from_millis(2800), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(6), "{elapsed:?}");
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["state"], "deadline", "{value}");
    let later = std::fs::metadata(&after)
        .and_then(|meta| meta.modified())
        .ok();
    assert_eq!(before, later, "se mata y se reapea");
}

/// A harness with one `gh issue view` fixture (the batch stays unused) and an
/// empty comments thread.
fn github_issue_harness(
    label: &str,
    issue_fixture: &str,
    exit: &str,
    sleep_ms: &str,
    stderr: &str,
    allow: bool,
) -> (Harness, PathBuf) {
    let empty = support::comments("issue", 0, &[]);
    github_comments_harness(
        label,
        "issue",
        issue_fixture,
        exit,
        sleep_ms,
        stderr,
        &empty,
        "0",
        "0",
        "",
        allow,
    )
}

/// AC-1/AC-2: one issue per click, cached 30 s (also failures), 401/405.
#[test]
fn github_issue_detail_is_on_demand_and_cached() {
    let _guard = github_guard();
    let fixture = support::issue(
        7,
        "arregla el issue",
        "OPEN",
        "",
        "https://github.com/o/r/issues/7",
        "vilmibm",
        &["bug", "docs"],
        "cuerpo\nlinea",
    );
    let (harness, log) = github_issue_harness("github-issue", &fixture, "0", "0", "", true);
    let id = github_project_id(&harness);
    let url = format!("/api/github/issue?project={id}&number=7");
    let (status, _) = harness.get(&url, None);
    assert_eq!(status, 401);
    let headers = [("Content-Type", "application/json")];
    let (status, _, _) = harness.request_with_body("POST", &url, &headers, "{}");
    assert_eq!(status, 405);
    let (status, body) = harness.get(&url, Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["schema"], "harpe-github-issue/v1", "{value}");
    assert_eq!(value["project"], id.as_str());
    assert_eq!(value["number"], 7);
    assert_eq!(value["state"], "ok");
    assert_eq!(value["gated"], false);
    let issue = &value["issue"];
    assert_eq!(issue["number"], 7);
    assert_eq!(issue["title"], "arregla el issue");
    assert_eq!(issue["state"], "OPEN");
    assert!(issue["stateReason"].is_null(), "{value}");
    assert_eq!(issue["url"], "https://github.com/o/r/issues/7");
    assert_eq!(issue["author"], "vilmibm");
    assert_eq!(issue["labels"], serde_json::json!(["bug", "docs"]));
    assert_eq!(issue["labelsTruncated"], false);
    assert_eq!(issue["body"], "cuerpo\nlinea");
    assert_eq!(issue["bodyTruncated"], false);
    assert_eq!(
        value["comments"],
        serde_json::json!({"state": "ok", "total": 0, "truncated": false, "items": []}),
        "{value}"
    );
    let text = String::from_utf8_lossy(&body);
    assert!(!text.contains("git@"), "{text}");
    assert!(!text.contains(".git"), "{text}");
    assert!(!text.contains("test-token"), "{text}");
    assert!(!text.contains("harpe-gh-"), "{text}");
    assert_eq!(support::issue_calls(&log), 1);
    assert_eq!(support::comment_calls(&log), 1);
    // The second click is the cache: no second process.
    let (status, _) = harness.get(&url, Some("test-token"));
    assert_eq!(status, 200);
    assert_eq!(support::issue_calls(&log), 1, "caché de 30 s");
    assert_eq!(support::comment_calls(&log), 1, "caché de 30 s");

    // A failure is cached too: `sin issue` does not spawn `gh` again either.
    let missing = "GraphQL: Could not resolve to an issue or pull request with the number of 9.";
    let (harness, log) =
        github_issue_harness("github-issue-missing", &fixture, "1", "0", missing, true);
    let id = github_project_id(&harness);
    let url = format!("/api/github/issue?project={id}&number=9");
    for _ in 0..2 {
        let (status, body) = harness.get(&url, Some("test-token"));
        assert_eq!(status, 200);
        let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(value["state"], "sin issue", "{value}");
        assert!(value["issue"].is_null());
        assert!(value["comments"].is_null(), "{value}");
    }
    assert_eq!(support::issue_calls(&log), 1, "el fallo también se cachea");
}

/// AC-3/AC-4: the words, the gate, invalid inputs and a disguised PR.
#[test]
fn github_issue_words_gate_and_invalid_input() {
    let _guard = github_guard();
    let fixture = support::issue(
        3,
        "x",
        "CLOSED",
        "COMPLETED",
        "https://github.com/o/r/issues/3",
        "o",
        &[],
        "",
    );
    let missing = "Could not resolve to an issue or pull request with the number of 3.";
    let (harness, log) =
        github_issue_harness("github-issue-words", &fixture, "1", "0", missing, true);
    let id = github_project_id(&harness);
    let (status, body) = harness.get(
        &format!("/api/github/issue?project={id}&number=3"),
        Some("test-token"),
    );
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["state"], "sin issue", "{value}");
    assert!(value["issue"].is_null());
    assert!(value["comments"].is_null(), "{value}");
    let calls = support::issue_calls(&log);
    let comment_calls = support::comment_calls(&log);
    for url in [
        "/api/github/issue?project=nope&number=3".to_owned(),
        format!("/api/github/issue?project={id}&number=0"),
        format!("/api/github/issue?project={id}&number=1000001"),
        format!("/api/github/issue?project={id}&number=abc"),
        format!("/api/github/issue?project={id}"),
    ] {
        let (status, body) = harness.get(&url, Some("test-token"));
        assert_eq!(status, 200, "{url}");
        let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(value["state"], "error", "{url}: {value}");
        assert!(value["issue"].is_null());
        assert!(value["comments"].is_null(), "{url}: {value}");
    }
    assert_eq!(support::issue_calls(&log), calls, "sin invocar gh");
    assert_eq!(
        support::comment_calls(&log),
        comment_calls,
        "sin invocar comentarios"
    );

    // Gate: 200 gated, no issue, no comments, no process.
    let (gated, gated_log) =
        github_issue_harness("github-issue-gated", &fixture, "0", "0", "", false);
    let (status, body) = gated.get("/api/github/issue?project=x&number=3", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["gated"], true, "{value}");
    assert_eq!(value["state"], "gated", "{value}");
    assert!(value["issue"].is_null());
    assert!(value["comments"].is_null(), "{value}");
    assert_eq!(support::issue_calls(&gated_log), 0);
    assert_eq!(support::comment_calls(&gated_log), 0);

    // A disguised PR (gh issue view resolves it with exit 0) is `sin issue`.
    let disguised = support::issue_with_url(12, "https://github.com/o/r/pull/12", "MERGED");
    let (pr, _) = github_issue_harness("github-issue-pr", &disguised, "0", "0", "", true);
    let id = github_project_id(&pr);
    let (status, body) = pr.get(
        &format!("/api/github/issue?project={id}&number=12"),
        Some("test-token"),
    );
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["state"], "sin issue", "{value}");
    assert!(value["issue"].is_null());
    assert!(value["comments"].is_null(), "{value}");

    // Exit 4 keeps its own word; 403 and rate keep theirs.
    let (session, _) = github_issue_harness("github-issue-session", &fixture, "4", "0", "", true);
    let id = github_project_id(&session);
    let (_, body) = session.get(
        &format!("/api/github/issue?project={id}&number=3"),
        Some("test-token"),
    );
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["state"], "sin sesión", "{value}");
    assert!(value["comments"].is_null(), "{value}");
    for (label, stderr, word) in [
        (
            "github-issue-forbidden",
            "HTTP 403: Resource not accessible",
            "sin permiso",
        ),
        ("github-issue-rate", "API rate limit exceeded", "rate"),
    ] {
        let (other, _) = github_issue_harness(label, &fixture, "1", "0", stderr, true);
        let id = github_project_id(&other);
        let (_, body) = other.get(
            &format!("/api/github/issue?project={id}&number=3"),
            Some("test-token"),
        );
        let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(value["state"], word, "{label}: {value}");
        assert!(value["comments"].is_null(), "{label}: {value}");
    }

    // No gh on PATH is `sin gh`.
    let log = support::log_for("github-issue-nogh");
    let dir = std::env::temp_dir().join(format!("harpe-gh-issue-nogh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let repo = dir.join("uno");
    support::repo_with_remote(&repo, "https://github.com/o/a.git");
    let repo_arg = repo.to_string_lossy().into_owned();
    let no_gh = support::path_without_gh();
    let harness = Harness::start_env(
        "github-issue-nogh",
        &["--allow-github", "--project", &repo_arg],
        &[
            ("PATH", &no_gh),
            ("HARPE_GH_LOG", log.to_str().expect("log")),
        ],
    );
    let value = github_until_resolved_issue(&harness);
    assert_eq!(value["state"], "sin gh", "{value}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// AC-2/AC-4: one issue detail runs its view and one comments query, and the
/// 30 s cache covers both; the comments arrive as the report's comments object.
#[test]
fn github_issue_comments_are_fetched_and_cached() {
    let _guard = github_guard();
    let detail = support::issue(
        7,
        "arregla el issue",
        "OPEN",
        "",
        "https://github.com/o/r/issues/7",
        "vilmibm",
        &[],
        "cuerpo",
    );
    let comments = support::comments(
        "issue",
        2,
        &[
            (
                Some("ana"),
                "uno",
                false,
                Some("https://github.com/o/r/issues/7#issuecomment-1"),
            ),
            (Some("beto"), "dos", true, None),
        ],
    );
    let (harness, log) = github_comments_harness(
        "github-issue-comments",
        "issue",
        &detail,
        "0",
        "0",
        "",
        &comments,
        "0",
        "0",
        "",
        true,
    );
    let id = github_project_id(&harness);
    let url = format!("/api/github/issue?project={id}&number=7");
    let (status, body) = harness.get(&url, Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["state"], "ok", "{value}");
    assert_eq!(value["issue"]["title"], "arregla el issue");
    let block = &value["comments"];
    assert_eq!(block["state"], "ok", "{value}");
    assert_eq!(block["total"], 2, "{value}");
    assert_eq!(block["truncated"], false, "{value}");
    let items = block["items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["author"], "ana");
    assert_eq!(items[0]["body"], "uno");
    assert_eq!(items[0]["bodyTruncated"], false);
    assert_eq!(items[0]["minimized"], false);
    assert_eq!(
        items[0]["url"],
        "https://github.com/o/r/issues/7#issuecomment-1"
    );
    assert_eq!(items[1]["author"], "beto");
    assert_eq!(items[1]["body"], "dos");
    assert_eq!(items[1]["minimized"], true);
    assert!(items[1]["url"].is_null(), "{value}");
    assert_eq!(support::issue_calls(&log), 1);
    assert_eq!(support::comment_calls(&log), 1);
    let text = String::from_utf8_lossy(&body);
    assert!(!text.contains("git@"), "{text}");
    assert!(!text.contains("test-token"), "{text}");
    // Second GET inside 30 s: neither the view nor the comments run again.
    let (status, _) = harness.get(&url, Some("test-token"));
    assert_eq!(status, 200);
    assert_eq!(support::issue_calls(&log), 1, "caché de 30 s");
    assert_eq!(support::comment_calls(&log), 1, "caché de 30 s");
}

/// AC-2/AC-4: the PR detail runs one comments query on pullRequest and caches
/// both together.
#[test]
fn github_pr_comments_are_fetched_and_cached() {
    let _guard = github_guard();
    let detail = support::pull(
        12,
        "arregla el poll",
        "OPEN",
        false,
        "MERGEABLE",
        "",
        "main",
        &[],
    );
    let comments = support::comments(
        "pr",
        4,
        &[
            (
                Some("ana"),
                "primer comentario",
                false,
                Some("https://github.com/o/r/pull/12#issuecomment-1"),
            ),
            (None, "", true, None),
        ],
    );
    let (harness, log) = github_comments_harness(
        "github-pr-comments",
        "pull",
        &detail,
        "0",
        "0",
        "",
        &comments,
        "0",
        "0",
        "",
        true,
    );
    let id = github_project_id(&harness);
    let url = format!("/api/github/pull?project={id}&number=12");
    let (status, body) = harness.get(&url, Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["state"], "ok", "{value}");
    assert_eq!(value["pull"]["title"], "arregla el poll");
    let block = &value["comments"];
    assert_eq!(block["state"], "ok", "{value}");
    assert_eq!(block["total"], 4, "{value}");
    assert_eq!(block["truncated"], true, "{value}");
    let items = block["items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["author"], "ana");
    assert_eq!(items[0]["body"], "primer comentario");
    assert!(items[1]["author"].is_null(), "{value}");
    assert!(items[1]["body"].is_null(), "{value}");
    assert_eq!(items[1]["bodyTruncated"], false);
    assert_eq!(items[1]["minimized"], true);
    let lines = support::invocations_at(&log).join("\n");
    assert!(lines.contains("comments(last: 5)"), "{lines}");
    assert!(lines.contains("pullRequest(number: 12)"), "{lines}");
    assert_eq!(support::pull_calls(&log), 1);
    assert_eq!(support::comment_calls(&log), 1);
    let (status, _) = harness.get(&url, Some("test-token"));
    assert_eq!(status, 200);
    assert_eq!(support::pull_calls(&log), 1, "caché de 30 s");
    assert_eq!(support::comment_calls(&log), 1, "caché de 30 s");
}

/// AC-4: view and comments run in parallel with the same remaining budget.
/// The stub handshake (`HARPE_GH_BARRIER`) makes a sequential run fail
/// deterministically: the first process never sees its peer and exits 97.
#[test]
fn github_comments_run_in_parallel_with_the_detail() {
    let _guard = github_guard();
    let detail = support::issue(
        7,
        "en paralelo",
        "OPEN",
        "",
        "https://github.com/o/r/issues/7",
        "o",
        &[],
        "cuerpo",
    );
    let comments = support::comments("issue", 0, &[]);
    let (harness, log) = github_comments_barrier_harness(
        "github-comments-parallel",
        "issue",
        &detail,
        "0",
        "0",
        "",
        &comments,
        "0",
        "0",
        "",
        true,
    );
    let id = github_project_id(&harness);
    let started = Instant::now();
    let (status, body) = harness.get(
        &format!("/api/github/issue?project={id}&number=7"),
        Some("test-token"),
    );
    let elapsed = started.elapsed();
    assert_eq!(status, 200);
    assert!(elapsed < Duration::from_secs(3), "{elapsed:?}");
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["state"], "ok", "{value}");
    assert_eq!(value["issue"]["title"], "en paralelo");
    assert_eq!(value["comments"]["state"], "ok", "{value}");
    assert_eq!(support::issue_calls(&log), 1);
    assert_eq!(support::comment_calls(&log), 1);
}

/// AC-5: comments failures keep their word without losing an ok detail; a
/// failed detail discards the comments and returns `comments: null`.
#[test]
fn github_comments_degrade_without_losing_the_detail() {
    let _guard = github_guard();
    let detail = support::issue(
        7,
        "el detalle sobrevive",
        "OPEN",
        "",
        "https://github.com/o/r/issues/7",
        "o",
        &[],
        "cuerpo",
    );

    // GraphQL rate limit: comments state rate, empty total/items, detail ok.
    let rate_fixture = serde_json::json!({
        "errors": [{"type": "RATE_LIMITED", "message": "no"}]
    })
    .to_string();
    let (harness, log) = github_comments_harness(
        "github-comments-rate",
        "issue",
        &detail,
        "0",
        "0",
        "",
        &rate_fixture,
        "1",
        "0",
        "",
        true,
    );
    let id = github_project_id(&harness);
    let url = format!("/api/github/issue?project={id}&number=7");
    for _ in 0..2 {
        let (status, body) = harness.get(&url, Some("test-token"));
        assert_eq!(status, 200);
        let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(value["state"], "ok", "{value}");
        assert_eq!(value["issue"]["title"], "el detalle sobrevive");
        assert_eq!(
            value["comments"],
            serde_json::json!({"state": "rate", "total": 0, "truncated": false, "items": []}),
            "{value}"
        );
    }
    // The failed comments come from the same 30 s cache entry: no new process.
    assert_eq!(support::issue_calls(&log), 1);
    assert_eq!(
        support::comment_calls(&log),
        1,
        "el fallo también se cachea"
    );

    // `gh` logged out: comments say sin sesión, the detail stays.
    let ok_comments = support::comments("issue", 0, &[]);
    let (session, _) = github_comments_harness(
        "github-comments-session",
        "issue",
        &detail,
        "0",
        "0",
        "",
        &ok_comments,
        "4",
        "0",
        "",
        true,
    );
    let id = github_project_id(&session);
    let (_, body) = session.get(
        &format!("/api/github/issue?project={id}&number=7"),
        Some("test-token"),
    );
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["state"], "ok", "{value}");
    assert_eq!(value["issue"]["title"], "el detalle sobrevive");
    assert_eq!(
        value["comments"],
        serde_json::json!({"state": "sin sesión", "total": 0, "truncated": false, "items": []}),
        "{value}"
    );

    // Slow comments: cut at the 3 s budget (killed and reaped), detail stays.
    let (late, late_log) = github_comments_harness(
        "github-comments-late",
        "issue",
        &detail,
        "0",
        "0",
        "",
        &ok_comments,
        "0",
        "3600",
        "",
        true,
    );
    let id = github_project_id(&late);
    let after = format!("{}.comments.after", late_log.display());
    let before = std::fs::metadata(&after)
        .and_then(|meta| meta.modified())
        .ok();
    let started = Instant::now();
    let (status, body) = late.get(
        &format!("/api/github/issue?project={id}&number=7"),
        Some("test-token"),
    );
    let elapsed = started.elapsed();
    assert_eq!(status, 200);
    assert!(elapsed < Duration::from_secs(6), "{elapsed:?}");
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["state"], "ok", "{value}");
    assert_eq!(value["issue"]["title"], "el detalle sobrevive");
    assert_eq!(
        value["comments"],
        serde_json::json!({"state": "deadline", "total": 0, "truncated": false, "items": []}),
        "{value}"
    );
    // The stub writes its marker after its sleep; a killed child never does.
    std::thread::sleep(Duration::from_millis(700));
    let later = std::fs::metadata(&after)
        .and_then(|meta| meta.modified())
        .ok();
    assert_eq!(before, later, "comentarios lentos: se mata y se reapea");

    // A failed issue detail discards comments and returns comments: null.
    let stale = "GraphQL: Could not resolve to an issue or pull request with the number of 7.";
    let (missing, _) = github_comments_harness(
        "github-comments-sin-issue",
        "issue",
        &detail,
        "1",
        "0",
        stale,
        &ok_comments,
        "0",
        "0",
        "",
        true,
    );
    let id = github_project_id(&missing);
    let (_, body) = missing.get(
        &format!("/api/github/issue?project={id}&number=7"),
        Some("test-token"),
    );
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["state"], "sin issue", "{value}");
    assert!(value["issue"].is_null());
    assert!(value["comments"].is_null(), "{value}");

    // Same for a failed PR detail.
    let pull = support::pull(12, "x", "OPEN", false, "MERGEABLE", "", "main", &[]);
    let pr_comments = support::comments("pr", 1, &[(Some("ana"), "ignorado", false, None)]);
    let stale_pr = "GraphQL: Could not resolve to a PullRequest with the number of 12.";
    let (missing_pr, _) = github_comments_harness(
        "github-comments-sin-pr",
        "pull",
        &pull,
        "1",
        "0",
        stale_pr,
        &pr_comments,
        "0",
        "0",
        "",
        true,
    );
    let id = github_project_id(&missing_pr);
    let (_, body) = missing_pr.get(
        &format!("/api/github/pull?project={id}&number=12"),
        Some("test-token"),
    );
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["state"], "sin PR", "{value}");
    assert!(value["pull"].is_null());
    assert!(value["comments"].is_null(), "{value}");
}

/// AC-6: a project with no repo or no remote returns its word with
/// `comments: null` and spawns neither the view nor the comments query.
#[test]
fn github_comments_are_not_fetched_for_sin_repo_or_sin_remoto() {
    let _guard = github_guard();
    let path = support::path_with_stub();
    let dir = std::env::temp_dir().join(format!("harpe-gh-comments-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let no_repo = dir.join("sinrepo");
    let no_remote = dir.join("sinremoto");
    std::fs::create_dir_all(&no_repo).expect("sinrepo");
    std::fs::create_dir_all(no_remote.join(".git")).expect("sinremoto");
    let comments_fixture = support::fixture(
        "github-comments-skip.json",
        &support::comments("issue", 0, &[]),
    );
    let detail_fixture = support::fixture("github-comments-skip-detail.json", "{}");
    let no_repo_arg = no_repo.to_string_lossy().into_owned();
    let no_remote_arg = no_remote.to_string_lossy().into_owned();
    for (label, repo_arg, word) in [
        ("github-comments-sinrepo", no_repo_arg.as_str(), "sin repo"),
        (
            "github-comments-sinremoto",
            no_remote_arg.as_str(),
            "sin remoto",
        ),
    ] {
        let log = support::log_for(label);
        let harness = Harness::start_env(
            label,
            &["--allow-github", "--project", repo_arg],
            &[
                ("PATH", &path),
                ("HARPE_GH_LOG", log.to_str().expect("log")),
                ("HARPE_GH_FIXTURE", detail_fixture.to_str().expect("batch")),
                (
                    "HARPE_GH_ISSUE_FIXTURE",
                    detail_fixture.to_str().expect("detail"),
                ),
                (
                    "HARPE_GH_PULL_FIXTURE",
                    detail_fixture.to_str().expect("detail"),
                ),
                (
                    "HARPE_GH_COMMENTS_FIXTURE",
                    comments_fixture.to_str().expect("comments"),
                ),
            ],
        );
        let (status, body) = harness.get("/api/github", Some("test-token"));
        assert_eq!(status, 200);
        let rows: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        let id = rows["projects"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|row| row["state"] == word)
            .and_then(|row| row["id"].as_str())
            .expect("project id")
            .to_owned();
        for (kind, url) in [
            ("issue", format!("/api/github/issue?project={id}&number=1")),
            ("pull", format!("/api/github/pull?project={id}&number=1")),
        ] {
            let (status, body) = harness.get(&url, Some("test-token"));
            assert_eq!(status, 200, "{kind}");
            let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
            assert_eq!(value["state"], word, "{value}");
            assert!(value["comments"].is_null(), "{value}");
        }
        assert_eq!(support::issue_calls(&log), 0, "{label}");
        assert_eq!(support::pull_calls(&log), 0, "{label}");
        assert_eq!(support::comment_calls(&log), 0, "{label}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The project id and the state of an issue request, retrying a slow remote
/// probe like [`github_until_resolved`] does for the batch.
fn github_until_resolved_issue(harness: &Harness) -> serde_json::Value {
    let (status, body) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let rows: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let id = rows["projects"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["state"] != "sin repo")
        .and_then(|row| row["id"].as_str())
        .expect("project id")
        .to_owned();
    let mut last = serde_json::Value::Null;
    for _ in 0..8 {
        let (status, body) = harness.get(
            &format!("/api/github/issue?project={id}&number=3"),
            Some("test-token"),
        );
        assert_eq!(status, 200);
        last = serde_json::from_slice(&body).expect("JSON");
        if last["state"] != "deadline" {
            return last;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    panic!("el issue no salió de deadline: {last}");
}

/// AC-5: a slow `gh issue view` is cut at its own 3 s and reaped.
#[test]
fn github_issue_times_out_and_is_reaped() {
    let _guard = github_guard();
    let fixture = support::issue(
        7,
        "tarde",
        "OPEN",
        "",
        "https://github.com/o/r/issues/7",
        "o",
        &[],
        "",
    );
    let (harness, log) = github_issue_harness("github-issue-slow", &fixture, "0", "3600", "", true);
    let id = github_project_id(&harness);
    let after = format!("{}.after", log.display());
    let calls_before = support::issue_calls(&log);
    let before = std::fs::metadata(&after)
        .and_then(|meta| meta.modified())
        .ok();
    let started = Instant::now();
    let (status, body) = harness.get(
        &format!("/api/github/issue?project={id}&number=7"),
        Some("test-token"),
    );
    let elapsed = started.elapsed();
    assert_eq!(status, 200);
    assert!(
        support::issue_calls(&log) > calls_before,
        "el stub arrancó: el log se escribe antes de dormir"
    );
    assert!(elapsed >= Duration::from_millis(2800), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(6), "{elapsed:?}");
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["state"], "deadline", "{value}");
    assert!(value["issue"].is_null());
    let later = std::fs::metadata(&after)
        .and_then(|meta| meta.modified())
        .ok();
    assert_eq!(before, later, "se mata y se reapea");
}

/// `GET /api/github?refresh=1` until no eligible row is `deadline`, bounded.
/// A slow remote probe is the budget, not the vocabulary: the caller still
/// asserts the exact word it expects.
fn github_until_resolved(harness: &Harness) -> serde_json::Value {
    let mut last = serde_json::Value::Null;
    for _ in 0..8 {
        let (status, body) = harness.get("/api/github?refresh=1", Some("test-token"));
        assert_eq!(status, 200);
        last = serde_json::from_slice(&body).expect("JSON");
        let pending = last["projects"]
            .as_array()
            .expect("rows")
            .iter()
            .any(|row| row["state"] == "deadline");
        if !pending {
            return last;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    panic!("el sondeo del remoto no salió de `deadline`: {last}");
}

/// AC-9: the batch is cached for sixty seconds; `refresh=1` replaces it.
#[test]
fn github_caches_the_batch_for_sixty_seconds() {
    let _guard = github_guard();
    let (harness, log) = github_repo(
        "github-cache",
        &[("uno", "https://github.com/o/a.git")],
        &support::batch(&[("p0", 5, "cache", false, "", "SUCCESS")]),
        "0",
        "0",
    );
    let (status, _) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let (status, _) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    assert_eq!(support::calls(&log), 1);
    let (status, _) = harness.get("/api/github?refresh=1", Some("test-token"));
    assert_eq!(status, 200);
    assert_eq!(support::calls(&log), 2);
}

/// AC-8: the answer stays cached (the poll never forces `?refresh=1`); a PR
/// that starts failing only shows up on the explicit refresh.
#[test]
fn github_keeps_the_cached_state_until_a_refresh() {
    let _guard = github_guard();
    let (harness, _log) = github_repo(
        "github-refresh",
        &[("uno", "https://github.com/o/a.git")],
        &support::batch(&[("p0", 12, "uno", false, "APPROVED", "SUCCESS")]),
        "0",
        "0",
    );
    let (status, body) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let first: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let checks_state = |value: &serde_json::Value| {
        value["projects"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|row| row["pull"]["number"] == 12)
            .map(|row| {
                row["pull"]["checks"]["state"]
                    .as_str()
                    .unwrap_or("")
                    .to_owned()
            })
            .expect("PR 12")
    };
    assert_eq!(checks_state(&first), "ok", "{first}");

    // The stub re-reads its fixture on every run: now the checks fail.
    support::fixture(
        "github-refresh.json",
        &support::batch(&[("p0", 12, "uno", false, "APPROVED", "FAILURE")]),
    );
    let (status, body) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let cached: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(
        checks_state(&cached),
        "ok",
        "la caché no cambia sola: {cached}"
    );

    let (status, body) = harness.get("/api/github?refresh=1", Some("test-token"));
    assert_eq!(status, 200);
    let fresh: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(checks_state(&fresh), "fail", "{fresh}");
}

/// A command that stays alive long enough to be seen in `/api/state` and writes
/// nothing, so a fresh session really starts with no scrollback.
fn quiet_command() -> Vec<String> {
    #[cfg(windows)]
    {
        // `set /p` waits for a line on the PTY and prints nothing.
        vec![
            "cmd.exe".to_owned(),
            "/c".to_owned(),
            "set /p x=".to_owned(),
        ]
    }
    #[cfg(not(windows))]
    {
        vec!["/bin/sh".to_owned(), "-c".to_owned(), "sleep 20".to_owned()]
    }
}

fn write_sidecar(dir: &Path, cwd: &Path, command: &[String]) {
    let text = serde_json::json!({
        "schema": "harpe-mux-last/v1",
        "sessions": [{
            "id": "saved-1",
            "title": "shell guardado",
            "cwd": cwd.to_string_lossy(),
            "command": command,
            "saved_at": 7,
        }],
    });
    fs::create_dir_all(dir).expect("sidecar dir");
    fs::write(dir.join("mux-last.json"), text.to_string()).expect("sidecar");
}

/// The daemon's own view of one session: `/api/state` omits command and cwd.
fn session_info(pipe: &str, id: &str) -> serde_json::Value {
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut client = harpe_server::client::Client::open_retry(pipe, 3)
            .await
            .expect("daemon");
        let response = client
            .request(harpe_server::client::request(
                "session.list",
                serde_json::json!({}),
            ))
            .await
            .expect("session.list");
        response
            .as_array()
            .expect("array")
            .iter()
            .find(|session| session["id"] == id)
            .cloned()
            .expect("sesión en el daemon")
    })
}

/// Create a session straight on the daemon, the way a client does, and return
/// its first `SessionInfo`.
fn create_on_daemon(pipe: &str, command: &[String], cwd: &Path) -> serde_json::Value {
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut client = harpe_server::client::Client::open_retry(pipe, 3)
            .await
            .expect("daemon");
        let response = client
            .request(harpe_server::client::request(
                "session.create",
                serde_json::json!({
                    "command": command,
                    "cols": 120,
                    "rows": 50,
                    "cwd": cwd.to_string_lossy(),
                }),
            ))
            .await
            .expect("session.create");
        assert!(response.get("error").is_none(), "{response}");
        response
    })
}

/// The form Windows `canonicalize` returns; a no-op elsewhere.
fn verbatim(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(format!(r"\\?\{}", path.display()))
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// A command that writes the directory it starts in to `cwd.txt` there and
/// exits. The target is relative on purpose: a quoted absolute path does not
/// survive the daemon's `Command` quoting on Windows, and a `TEMP` with spaces
/// must still work.
fn cwd_command() -> Vec<String> {
    #[cfg(windows)]
    {
        vec![
            "cmd.exe".to_owned(),
            "/c".to_owned(),
            "cd > cwd.txt".to_owned(),
        ]
    }
    #[cfg(not(windows))]
    {
        vec![
            "/bin/sh".to_owned(),
            "-c".to_owned(),
            "pwd > cwd.txt".to_owned(),
        ]
    }
}

/// AC-4: the reopen list needs the token, tolerates a broken sidecar and only
/// marks entries inside a creatable project as reopenable.
#[test]
fn reopen_list_needs_token_and_tolerates_a_bad_sidecar() {
    let bucket = std::env::temp_dir().join(format!("harpe-reopen-list-{}", std::process::id()));
    let _ = fs::remove_dir_all(&bucket);
    let repo = bucket.join("repo");
    support::repo_with_remote(&repo, "https://github.com/o/a.git");
    let repo_arg = repo.to_string_lossy().into_owned();
    let mut harness = Harness::start_with("reopen-list", &["--project", &repo_arg]);
    let dir = harness.dir.path.join(".harpe");
    // AC-4: with no sidecar yet the list is empty, not an error.
    let (status, body) = harness.get("/api/reopen", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["entries"].as_array().map(Vec::len), Some(0));
    write_sidecar(&dir, &repo, &quiet_command());
    let (status, _) = harness.get("/api/reopen", None);
    assert_eq!(status, 401);
    let (status, body) = harness.get("/api/reopen", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let entries = value["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 1, "{value}");
    assert_eq!(entries[0]["id"], "saved-1");
    assert_eq!(entries[0]["title"], "shell guardado");
    let cwd = entries[0]["cwd"].as_str().expect("cwd");
    assert!(
        !cwd.starts_with(r"\\?\"),
        "cwd sin prefijo verbatim: {value}"
    );
    assert_eq!(entries[0]["reopenable"], true, "{value}");
    assert!(entries[0]["reason"].is_null(), "{value}");

    fs::write(dir.join("mux-last.json"), "{roto").expect("broken");
    let (status, body) = harness.get("/api/reopen", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["entries"].as_array().map(Vec::len), Some(0));
    harness.stop();
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-5: reopening takes command, cwd and title from the sidecar; the body is
/// closed, the gate applies, unknown entries are 404 and a cwd outside the
/// declared projects is 400. The new session is fresh.
#[test]
fn reopen_creates_a_fresh_session_from_the_sidecar_only() {
    let bucket = std::env::temp_dir().join(format!("harpe-reopen-new-{}", std::process::id()));
    let _ = fs::remove_dir_all(&bucket);
    let repo = bucket.join("repo");
    support::repo_with_remote(&repo, "https://github.com/o/a.git");
    let outside = bucket.join("outside");
    fs::create_dir_all(&outside).expect("outside");
    let repo_arg = repo.to_string_lossy().into_owned();
    let mut harness = Harness::start_with("reopen-new", &["--allow-start", "--project", &repo_arg]);
    let dir = harness.dir.path.join(".harpe");
    write_sidecar(&dir, &repo, &quiet_command());
    let origin = format!("http://127.0.0.1:{}", harness.port);
    let headers = [
        ("Authorization", "Bearer test-token"),
        ("Origin", origin.as_str()),
        ("Content-Type", "application/json"),
    ];

    // The body is closed: command, cwd, path and unknown fields are 400.
    for body in [
        r#"{"kind":"reopen","entry":"saved-1","command":["calc"]}"#,
        r#"{"kind":"reopen","entry":"saved-1","cwd":"C:/"}"#,
        r#"{"kind":"reopen","entry":"saved-1","path":"x"}"#,
        r#"{"kind":"reopen"}"#,
        r#"{"kind":"shell","entry":"saved-1"}"#,
    ] {
        let (status, _, _) = harness.request_with_body("POST", "/api/sessions", &headers, body);
        assert_eq!(status, 400, "{body}");
    }
    // The unknown entry, with everything else valid, is exactly 404.
    let (status, _, _) = harness.request_with_body(
        "POST",
        "/api/sessions",
        &headers,
        r#"{"kind":"reopen","entry":"nope"}"#,
    );
    assert_eq!(status, 404, "entrada desconocida");

    // A cwd outside the declared project is refused.
    write_sidecar(&dir, &outside, &quiet_command());
    let (status, _, body) = harness.request_with_body(
        "POST",
        "/api/sessions",
        &headers,
        r#"{"kind":"reopen","entry":"saved-1"}"#,
    );
    assert_eq!(status, 400, "{}", String::from_utf8_lossy(&body));

    // The happy path: a new id, the saved title, and a fresh session.
    write_sidecar(&dir, &repo, &quiet_command());
    // AC-10: `serve` only reads the sidecar; the new session never rewrites it.
    let before = fs::read(dir.join("mux-last.json")).expect("sidecar");
    let (status, _, body) = harness.request_with_body(
        "POST",
        "/api/sessions",
        &headers,
        r#"{"kind":"reopen","entry":"saved-1"}"#,
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let id = value["id"].as_str().expect("id").to_owned();
    assert_ne!(id, "saved-1", "id nuevo");
    assert_eq!(value["title"], "shell guardado");

    let (status, body) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let mut sessions = Vec::new();
    for workspace in value["workspaces"].as_array().expect("workspaces") {
        for tab in workspace["tabs"].as_array().expect("tabs") {
            sessions.extend(tab["sessions"].as_array().expect("sessions").clone());
        }
    }
    sessions.extend(value["loose"].as_array().expect("loose").clone());
    let opened_state = sessions
        .iter()
        .find(|session| session["id"] == id.as_str())
        .expect("sesión reabierta");
    assert_eq!(opened_state["state"], "Unknown", "{opened_state}");
    assert_eq!(opened_state["needs_decision"], false, "{opened_state}");
    assert!(opened_state["declared"].is_null(), "{opened_state}");
    // AC-5: the sidecar's command and cwd are the ones that opened it, and the
    // session starts with no scrollback.
    let opened = session_info(&harness.pipe, &id);
    assert_eq!(
        opened["command"],
        serde_json::json!(quiet_command()),
        "{opened}"
    );
    let canonical = fs::canonicalize(&repo).expect("canonical");
    let cwd = opened["cwd"].as_str().expect("cwd");
    assert!(
        !cwd.starts_with(r"\\?\"),
        "cwd sin prefijo verbatim: {opened}"
    );
    assert_eq!(
        fs::canonicalize(cwd).expect("canonical"),
        canonical,
        "{opened}"
    );
    // A fresh PTY starts with nothing but the child's own startup: the reopened
    // session matches a control session opened the same way, so no saved
    // scrollback came along. The wait lets both processes finish starting.
    // The control starts in the same directory, in the normal (non-verbatim)
    // form the reopened session now gets.
    let control = create_on_daemon(&harness.pipe, &quiet_command(), &repo);
    let control_id = control["id"].as_str().expect("id").to_owned();
    let (status, _) = harness.get("/api/state", Some("test-token"));
    assert_eq!(status, 200);
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let opened = session_info(&harness.pipe, &id);
    let control = session_info(&harness.pipe, &control_id);
    assert_eq!(opened["lines"], control["lines"], "{opened} {control}");
    assert_eq!(opened["bytes"], control["bytes"], "{opened} {control}");
    let after = fs::read(dir.join("mux-last.json")).expect("sidecar");
    assert_eq!(before, after, "serve no escribe el sidecar");
    harness.stop();
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-5/I-1: a relative cwd is resolved against this server and the session is
/// created in the same canonical directory that was validated. The daemon's
/// own cwd never decides where it opens.
#[test]
fn reopen_resolves_a_relative_cwd_before_creating() {
    let bucket = std::env::temp_dir().join(format!("harpe-reopen-rel-{}", std::process::id()));
    let _ = fs::remove_dir_all(&bucket);
    let mut harness = Harness::start_with("reopen-rel", &["--allow-start"]);
    // The serve child runs in the harness temp dir, and `--dir` declares its
    // parent as a creatable project; the daemon keeps the test's cwd.
    let inside = harness.dir.path.join("repo");
    fs::create_dir_all(&inside).expect("inside");
    let dir = harness.dir.path.join(".harpe");
    write_sidecar(&dir, std::path::Path::new("repo"), &quiet_command());
    let origin = format!("http://127.0.0.1:{}", harness.port);
    let headers = [
        ("Authorization", "Bearer test-token"),
        ("Origin", origin.as_str()),
        ("Content-Type", "application/json"),
    ];
    let (status, _, body) = harness.request_with_body(
        "POST",
        "/api/sessions",
        &headers,
        r#"{"kind":"reopen","entry":"saved-1"}"#,
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let id = value["id"].as_str().expect("id").to_owned();

    // The daemon spawned it in the canonical directory this server validated,
    // not in its own cwd joined with the relative sidecar path.
    let opened = session_info(&harness.pipe, &id);
    let canonical = fs::canonicalize(&inside).expect("canonical");
    let cwd = opened["cwd"].as_str().expect("cwd");
    assert!(
        !cwd.starts_with(r"\\?\"),
        "cwd sin prefijo verbatim: {opened}"
    );
    assert_eq!(
        fs::canonicalize(cwd).expect("canonical"),
        canonical,
        "{opened}"
    );
    harness.stop();
    let _ = fs::remove_dir_all(&bucket);
}

/// AC-5/I-1: the reopened child really starts in the saved cwd. The sidecar is
/// written in the verbatim form 0.32 v2 stored on Windows; before the fix the
/// web handed that form to `session.create` and `cmd.exe` started in
/// `C:\Windows`, so the probe file named the wrong directory.
#[test]
fn reopen_starts_the_child_in_the_saved_cwd() {
    let bucket = std::env::temp_dir().join(format!("harpe-reopen-cwd-{}", std::process::id()));
    let _ = fs::remove_dir_all(&bucket);
    let repo = bucket.join("repo");
    support::repo_with_remote(&repo, "https://github.com/o/a.git");
    let repo_arg = repo.to_string_lossy().into_owned();
    let mut harness = Harness::start_with("reopen-cwd", &["--allow-start", "--project", &repo_arg]);
    let dir = harness.dir.path.join(".harpe");
    let out = repo.join("cwd.txt");
    write_sidecar(&dir, &verbatim(&repo), &cwd_command());

    // The list already shows the normal form, never `\\?\`.
    let (status, body) = harness.get("/api/reopen", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    let cwd = value["entries"][0]["cwd"].as_str().expect("cwd");
    assert!(!cwd.starts_with(r"\\?\"), "{value}");
    assert_eq!(
        fs::canonicalize(cwd).expect("canonical"),
        fs::canonicalize(&repo).expect("canonical")
    );

    let origin = format!("http://127.0.0.1:{}", harness.port);
    let headers = [
        ("Authorization", "Bearer test-token"),
        ("Origin", origin.as_str()),
        ("Content-Type", "application/json"),
    ];
    let (status, _, body) = harness.request_with_body(
        "POST",
        "/api/sessions",
        &headers,
        r#"{"kind":"reopen","entry":"saved-1"}"#,
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));

    let deadline = Instant::now() + Duration::from_secs(15);
    while !out.is_file() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(out.is_file(), "el hijo no dejó su cwd");
    let effective = fs::read_to_string(&out).expect("cwd del hijo");
    assert_eq!(
        fs::canonicalize(effective.trim()).expect("canonical del hijo"),
        fs::canonicalize(&repo).expect("canonical"),
        "el hijo arrancó en {:?}",
        effective.trim()
    );
    harness.stop();
    let _ = fs::remove_dir_all(&bucket);
}
/// AC-10: no GitHub remote anywhere means no `gh` and no `partial`.
#[test]
fn github_without_remotes_never_spawns_gh() {
    let _guard = github_guard();
    let (harness, log) = github_repo(
        "github-noremote",
        &[("uno", "https://gitlab.com/o/a.git")],
        &support::batch(&[]),
        "0",
        "0",
    );
    let (status, body) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["partial"], false, "{value}");
    assert!(
        value["projects"]
            .as_array()
            .expect("rows")
            .iter()
            .any(|row| row["state"] == "sin remoto"),
        "{value}"
    );
    assert_eq!(support::calls(&log), 0);
}

/// AC-11: the GitHub endpoint leaves `/api/state` alone.
#[test]
fn github_does_not_change_the_state() {
    let _guard = github_guard();
    let (harness, _log) = github_repo(
        "github-state",
        &[("uno", "https://github.com/o/a.git")],
        &support::batch(&[("p0", 9, "state", false, "", "SUCCESS")]),
        "0",
        "0",
    );
    let before = harness.state();
    let (status, _) = harness.get("/api/github", Some("test-token"));
    assert_eq!(status, 200);
    let after = harness.state();
    assert_eq!(after["schema"], "harpe-web/v1");
    let text = serde_json::to_string(&after).expect("json");
    assert!(!text.contains("\"github\""), "{text}");
    let keys = |value: &serde_json::Value| {
        value
            .as_object()
            .expect("object")
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&before), keys(&after));
}

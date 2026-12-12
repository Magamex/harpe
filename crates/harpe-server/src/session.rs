//! Persistent sessions: one PTY worker thread, bounded scrollback and
//! independent subscribers that survive client disconnects.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use harpe_detector::detector::Detector;
use harpe_detector::state::AgentState;
/// The status types are part of `SessionInfo`, so clients name them through
/// here instead of depending on the detector crate.
pub use harpe_detector::state::{Declared, DeclaredKind, DeclaredState};
use harpe_pty::PtySession;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::delegation::{self, Delegation};
use crate::resources::ResourceUsage;

/// Maximum number of complete lines retained per session.
pub use harpe_client::SCROLLBACK_LIMIT;
const WORKER_POLL: Duration = Duration::from_millis(2);
const DRAIN_WINDOW: Duration = Duration::from_millis(5);
const EXIT_DRAIN: Duration = Duration::from_millis(300);
const MAX_GAP_BYTES: u64 = 64 * 1024;

/// A fresh segment of PTY output, tagged with its absolute byte position.
#[derive(Clone, Debug)]
pub struct OutputChunk {
    pub offset: u64,
    pub data: Vec<u8>,
}

#[derive(Debug)]
enum WorkerCmd {
    Input(Vec<u8>),
    Resize(u16, u16),
    Kill,
}

/// Byte buffer trimmed to a fixed number of complete lines.
#[derive(Debug, Default)]
struct Scrollback {
    data: Vec<u8>,
    start_offset: u64,
    newlines: usize,
}

impl Scrollback {
    fn push(&mut self, offset: u64, chunk: &[u8]) {
        let end = self.start_offset + self.data.len() as u64;
        let chunk = if offset < end {
            let skip = end - offset;
            match usize::try_from(skip) {
                Ok(skip) if skip < chunk.len() => &chunk[skip..],
                _ => return,
            }
        } else {
            if offset > end {
                let gap = (offset - end).min(MAX_GAP_BYTES);
                self.data.resize(self.data.len() + gap as usize, 0);
            }
            chunk
        };

        self.data.extend_from_slice(chunk);
        self.newlines += chunk.iter().filter(|byte| **byte == b'\n').count();
        while self.newlines > SCROLLBACK_LIMIT {
            let Some(position) = self.data.iter().position(|byte| *byte == b'\n') else {
                break;
            };
            let removed = position + 1;
            self.data.drain(..removed);
            self.start_offset += removed as u64;
            self.newlines -= 1;
        }
    }

    fn lines(&self) -> usize {
        self.newlines
    }

    fn bytes(&self) -> usize {
        self.data.len()
    }
}

struct SessionInner {
    command: Vec<String>,
    cols: u16,
    rows: u16,
    scrollback: Scrollback,
    total_bytes: u64,
    subscribers: HashMap<u64, UnboundedSender<OutputChunk>>,
    next_sub: u64,
    worker_tx: Sender<WorkerCmd>,
    /// Fed with every PTY chunk; bounded by the detector's own scrollback.
    detector: Detector,
    state: AgentState,
    /// Root of the process tree sampled for resource usage.
    pid: Option<u32>,
    /// Latest sample from `resources::spawn_sampler`, not read on demand.
    usage: ResourceUsage,
    /// Directory the PTY was started in, as given by the client.
    cwd: Option<PathBuf>,
    /// Name derived by the caller; the daemon only transports it.
    title: Option<String>,
}

/// A PTY plus the state shared by all of its attached clients.
#[derive(Clone)]
pub struct Session {
    inner: Arc<Mutex<SessionInner>>,
    alive: Arc<AtomicBool>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub command: Vec<String>,
    pub alive: bool,
    pub cols: u16,
    pub rows: u16,
    /// `AgentState::as_str()`, so the wire format stays plain JSON.
    pub state: String,
    /// True only while the agent waits for a human decision.
    pub needs_decision: bool,
    /// Bounded scrollback usage, for the sidebar's resource column.
    pub lines: usize,
    pub bytes: usize,
    pub limit_lines: usize,
    /// OS PID of the PTY child. Older daemons omit it.
    #[serde(default)]
    pub pid: Option<u32>,
    /// Latest sampled memory, CPU and descendant count. Older daemons omit it.
    #[serde(default)]
    pub usage: ResourceUsage,
    /// True for a panel launched by delegation. Clients can treat it as
    /// foreign without ever receiving a token in this public view.
    #[serde(default)]
    pub delegated: bool,
    /// Worktree of a delegated panel, so a client can show the same path the
    /// daemon removes. Human sessions keep it null.
    #[serde(default)]
    pub worktree: Option<PathBuf>,
    /// Repository that owns the worktree. Clients use it to write the local
    /// verdict in `<repo>/.harpe`; human sessions keep it null.
    #[serde(default)]
    pub repo: Option<PathBuf>,
    /// Working directory the PTY was started in. Relative paths are published
    /// as-is but clients never use them to attribute a project. Older daemons
    /// omit it.
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    /// Server-derived session name. Never text from a browser; delegated panels
    /// have none. Older daemons omit it.
    #[serde(default)]
    pub title: Option<String>,
    /// Last status the program declared through OSC 7501, if any. Older
    /// daemons omit it.
    #[serde(default)]
    pub declared: Option<Declared>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SessionStats {
    pub lines: usize,
    pub bytes: usize,
    pub total_bytes: u64,
    pub alive: bool,
    pub subscribers: usize,
    pub limit_lines: usize,
    pub pid: Option<u32>,
    pub usage: ResourceUsage,
}

/// Result of a successful `session.retire`.
#[derive(Debug, Clone)]
pub struct Retired {
    pub worktree: PathBuf,
    pub audit_path: PathBuf,
}

impl Session {
    /// Starts the child PTY, a worker thread and the async output forwarder.
    pub fn spawn(id: &str, command: Vec<String>, cols: u16, rows: u16) -> Result<Self> {
        Self::spawn_in(id, command, cols, rows, None, None)
    }

    /// Starts the child PTY in an isolated directory for a delegated panel.
    pub fn spawn_in(
        id: &str,
        command: Vec<String>,
        cols: u16,
        rows: u16,
        cwd: Option<&Path>,
        title: Option<&str>,
    ) -> Result<Self> {
        let pty = PtySession::spawn_with(&command, cols, rows, cwd).context("spawn PTY")?;
        let pid = pty.process_id();
        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
        let (out_tx, out_rx) = tokio::sync::mpsc::unbounded_channel::<OutputChunk>();
        let alive = Arc::new(AtomicBool::new(true));
        let worker_alive = Arc::clone(&alive);

        std::thread::Builder::new()
            .name(format!("harpe-pty-{id}"))
            .spawn(move || pty_worker(pty, cmd_rx, out_tx, worker_alive))
            .context("spawn PTY worker thread")?;

        let session = Self {
            inner: Arc::new(Mutex::new(SessionInner {
                command,
                cols: cols.max(1),
                rows: rows.max(1),
                scrollback: Scrollback::default(),
                total_bytes: 0,
                subscribers: HashMap::new(),
                next_sub: 1,
                worker_tx: cmd_tx,
                detector: Detector::with_default_config(cols.max(1), rows.max(1)),
                state: AgentState::Unknown,
                pid,
                usage: ResourceUsage::default(),
                cwd: cwd.map(Path::to_path_buf),
                title: title.map(str::to_owned),
            })),
            alive,
        };

        let forwarder = session.clone();
        tokio::spawn(async move { forwarder.forward(out_rx).await });
        Ok(session)
    }

    async fn forward(self, mut rx: UnboundedReceiver<OutputChunk>) {
        while let Some(chunk) = rx.recv().await {
            let mut inner = lock(&self.inner);
            observe_chunk(&mut inner, &chunk);
            let dead: Vec<u64> = inner
                .subscribers
                .iter_mut()
                .filter_map(|(sub, tx)| tx.send(chunk.clone()).err().map(|_| *sub))
                .collect();
            for sub in dead {
                inner.subscribers.remove(&sub);
            }
        }
        let mut inner = lock(&self.inner);
        inner.detector.mark_closed();
        inner.state = inner.detector.state();
    }

    /// Registers a subscriber and returns its id, a scrollback snapshot, the
    /// first live offset to accept and the receiving end of new chunks.
    pub fn attach(&self) -> Result<(u64, Vec<u8>, u64, UnboundedReceiver<OutputChunk>)> {
        let mut inner = lock(&self.inner);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let sub = inner.next_sub;
        inner.next_sub += 1;
        let snapshot = inner.scrollback.data.clone();
        let next_offset = inner.total_bytes;
        inner.subscribers.insert(sub, tx);
        Ok((sub, snapshot, next_offset, rx))
    }

    pub fn detach(&self, sub: u64) {
        lock(&self.inner).subscribers.remove(&sub);
    }

    pub fn write_input(&self, data: Vec<u8>) -> Result<()> {
        lock(&self.inner)
            .worker_tx
            .send(WorkerCmd::Input(data))
            .context("PTY worker is closed")
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        let mut inner = lock(&self.inner);
        inner.cols = cols.max(1);
        inner.rows = rows.max(1);
        let (cols, rows) = (inner.cols, inner.rows);
        inner.detector.resize(cols, rows);
        inner
            .worker_tx
            .send(WorkerCmd::Resize(cols, rows))
            .context("PTY worker is closed")
    }

    pub fn info(&self, id: &str) -> SessionInfo {
        let mut inner = lock(&self.inner);
        // The declaration expires on the wall clock: refresh it before reading.
        inner.detector.set_time_ms(now_ms());
        let declared: Option<Declared> = inner.detector.declared();
        inner.state = inner.detector.state();
        SessionInfo {
            id: id.to_owned(),
            command: inner.command.clone(),
            alive: self.alive.load(Ordering::Acquire),
            cols: inner.cols,
            rows: inner.rows,
            state: inner.state.as_str().to_owned(),
            needs_decision: needs_decision(inner.state),
            lines: inner.scrollback.lines(),
            bytes: inner.scrollback.bytes(),
            limit_lines: SCROLLBACK_LIMIT,
            pid: inner.pid,
            usage: inner.usage,
            delegated: false,
            worktree: None,
            repo: None,
            cwd: inner.cwd.clone(),
            title: inner.title.clone(),
            declared,
        }
    }

    pub fn stats(&self) -> SessionStats {
        let inner = lock(&self.inner);
        SessionStats {
            lines: inner.scrollback.lines(),
            bytes: inner.scrollback.bytes(),
            total_bytes: inner.total_bytes,
            alive: self.alive.load(Ordering::Acquire),
            subscribers: inner.subscribers.len(),
            limit_lines: SCROLLBACK_LIMIT,
            pid: inner.pid,
            usage: inner.usage,
        }
    }

    /// Stores the latest process-tree sample. Called by the daemon sampler,
    /// never by a client, so `session.list` stays a cheap read.
    pub fn set_usage(&self, usage: ResourceUsage) {
        lock(&self.inner).usage = usage;
    }

    pub fn close(&self) {
        self.alive.store(false, Ordering::Release);
        let mut inner = lock(&self.inner);
        let _ = inner.worker_tx.send(WorkerCmd::Kill);
        inner.subscribers.clear();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Keeps scrollback and agent state derived from the same PTY bytes, and
/// answers an OSC 7501 support query on the PTY itself.
fn observe_chunk(inner: &mut SessionInner, chunk: &OutputChunk) {
    inner.scrollback.push(chunk.offset, &chunk.data);
    inner.total_bytes = inner
        .total_bytes
        .max(chunk.offset + chunk.data.len() as u64);
    inner.detector.set_time_ms(now_ms());
    inner.detector.feed_bytes(&chunk.data);
    if let Some(reply) = inner.detector.take_detection_reply() {
        let _ = inner.worker_tx.send(WorkerCmd::Input(reply));
    }
    inner.state = inner.detector.state();
}

/// Wall clock in milliseconds, for the declaration's TTL.
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// Whether the agent waits for a human: a plugin permission prompt or a
/// declaration of `blocked`. No other state does.
fn needs_decision(state: AgentState) -> bool {
    matches!(state, AgentState::WaitingPermission | AgentState::Blocked)
}

fn publish_chunk(tx: &UnboundedSender<OutputChunk>, offset: &mut u64, bytes: Vec<u8>) -> bool {
    let len = bytes.len() as u64;
    if tx
        .send(OutputChunk {
            offset: *offset,
            data: bytes,
        })
        .is_err()
    {
        return false;
    }
    *offset += len;
    true
}

fn pty_worker(
    mut pty: PtySession,
    cmd_rx: Receiver<WorkerCmd>,
    out_tx: UnboundedSender<OutputChunk>,
    alive: Arc<AtomicBool>,
) {
    let mut offset = 0u64;

    loop {
        match cmd_rx.try_recv() {
            Ok(WorkerCmd::Input(bytes)) => {
                if pty.write(&bytes).is_err() {
                    break;
                }
            }
            Ok(WorkerCmd::Resize(cols, rows)) => {
                if pty.resize(cols, rows).is_err() {
                    break;
                }
            }
            Ok(WorkerCmd::Kill) => {
                pty.kill();
                let _ = pty.shutdown(EXIT_DRAIN);
                break;
            }
            Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {}
        }

        let deadline = Instant::now() + DRAIN_WINDOW;
        let mut drained = false;
        while Instant::now() < deadline {
            match pty.try_recv() {
                Some(bytes) => {
                    drained = true;
                    if !publish_chunk(&out_tx, &mut offset, bytes) {
                        break;
                    }
                }
                None => break,
            }
        }

        if matches!(pty.try_wait(), Ok(Some(_))) {
            // ConPTY may deliver the last bytes after the child has exited.
            let deadline = Instant::now() + EXIT_DRAIN;
            while Instant::now() < deadline && !pty.reader_done() {
                let mut received = false;
                while let Some(bytes) = pty.try_recv() {
                    received = true;
                    if !publish_chunk(&out_tx, &mut offset, bytes) {
                        break;
                    }
                }
                if !received {
                    std::thread::sleep(WORKER_POLL);
                }
            }
            while let Some(bytes) = pty.try_recv() {
                if !publish_chunk(&out_tx, &mut offset, bytes) {
                    break;
                }
            }
            break;
        }

        if !drained {
            std::thread::sleep(WORKER_POLL);
        }
    }

    alive.store(false, Ordering::Release);
}

/// Owns the sessions created by all connected clients, plus the scoped
/// permissions of the panels created by delegation.
#[derive(Clone, Default)]
pub struct SessionManager {
    sessions: Arc<Mutex<HashMap<String, Session>>>,
    delegations: Arc<Mutex<HashMap<String, Delegation>>>,
}

impl SessionManager {
    pub fn create(&self, command: Vec<String>, cols: u16, rows: u16) -> Result<SessionInfo> {
        self.create_in(command, cols, rows, None, None)
    }

    pub fn create_in(
        &self,
        command: Vec<String>,
        cols: u16,
        rows: u16,
        cwd: Option<&Path>,
        title: Option<&str>,
    ) -> Result<SessionInfo> {
        anyhow::ensure!(!command.is_empty(), "command must not be empty");
        let id = uuid::Uuid::new_v4().to_string();
        let session = Session::spawn_in(&id, command.clone(), cols, rows, cwd, title)?;
        let info = session.info(&id);
        lock(&self.sessions).insert(id, session);
        Ok(info)
    }

    /// Create a panel in its own worktree. Depth and panel counts come from
    /// this store, never from the request, so a client cannot raise its limits.
    pub fn create_delegated(
        &self,
        request: delegation::Request,
    ) -> Result<(SessionInfo, Delegation)> {
        let parent = self
            .get(&request.parent)
            .context("panel padre no encontrado")?;
        drop(parent);

        let parent_depth = self
            .delegation(&request.parent)
            .map(|entry| entry.depth)
            .unwrap_or(0);
        let depth = parent_depth.saturating_add(1);
        anyhow::ensure!(
            depth <= delegation::MAX_DEPTH,
            "profundidad {depth} supera el máximo de {}",
            delegation::MAX_DEPTH
        );

        let task_key = request
            .task
            .clone()
            .unwrap_or_else(|| request.parent.clone());
        let mut delegations = lock(&self.delegations);
        let panels = delegations
            .values()
            .filter(|entry| entry.task_key == task_key)
            .count()
            .saturating_add(1);
        anyhow::ensure!(
            panels <= delegation::MAX_PANELS,
            "límite de paneles por tarea alcanzado: {panels} de {}",
            delegation::MAX_PANELS
        );

        let mut info = self.create_in(
            request.command.clone(),
            request.cols,
            request.rows,
            Some(&request.worktree),
            None,
        )?;
        let entry = Delegation {
            token: delegation::new_token(),
            parent: request.parent.clone(),
            task_key,
            reason: request.reason.clone(),
            depth,
            panels,
            worktree: request.worktree.clone(),
            repo: request.repo.clone(),
        };
        delegations.insert(info.id.clone(), entry.clone());
        info.delegated = true;
        info.worktree = Some(request.worktree.clone());
        info.repo = Some(request.repo.clone());
        Ok((info, entry))
    }

    pub fn get(&self, id: &str) -> Option<Session> {
        lock(&self.sessions).get(id).cloned()
    }

    pub fn delegation(&self, id: &str) -> Option<Delegation> {
        lock(&self.delegations).get(id).cloned()
    }

    /// Human sessions stay on the old local-pipe contract. A delegated panel
    /// requires the token handed out at creation time.
    pub fn require_token(&self, id: &str, token: Option<&str>) -> Result<()> {
        if let Some(entry) = self.delegation(id) {
            let given = token.context("este panel delegado requiere token")?;
            anyhow::ensure!(given == entry.token, "el token del panel no coincide");
        }
        Ok(())
    }

    /// Destructive or out-of-panel actions need both the token and a human
    /// confirmation carried in the same request.
    pub fn require_approval(&self, id: &str, token: Option<&str>, approve: bool) -> Result<()> {
        self.require_token(id, token)?;
        if self.delegation(id).is_some() {
            anyhow::ensure!(
                approve,
                "se requiere aprobación explícita (--approve) para este panel ajeno"
            );
        }
        Ok(())
    }

    /// Send keys through a control request. Streaming input still goes through
    /// the attached connection, which carries the same token from `attach`.
    pub fn delegate_send(
        &self,
        id: &str,
        token: Option<&str>,
        approve: bool,
        data: Vec<u8>,
    ) -> Result<()> {
        self.require_approval(id, token, approve)?;
        let session = self.get(id).context("session not found")?;
        session.write_input(data)
    }

    pub fn list(&self) -> Vec<SessionInfo> {
        // Take the delegated map first: a panel creation holds this lock while
        // it locks `sessions`, so nesting them here in the other order could
        // deadlock.
        let delegated = lock(&self.delegations).clone();
        let sessions = lock(&self.sessions);
        let mut infos: Vec<_> = sessions
            .iter()
            .map(|(id, session)| {
                let mut info = session.info(id);
                if let Some(entry) = delegated.get(id) {
                    info.delegated = true;
                    info.worktree = Some(entry.worktree.clone());
                    info.repo = Some(entry.repo.clone());
                }
                info
            })
            .collect();
        infos.sort_by(|a, b| a.id.cmp(&b.id));
        infos
    }

    pub fn close(&self, id: &str) -> bool {
        let session = lock(&self.sessions).remove(id);
        lock(&self.delegations).remove(id);
        match session {
            Some(session) => {
                session.close();
                true
            }
            None => false,
        }
    }

    pub fn close_with(&self, id: &str, token: Option<&str>, approve: bool) -> Result<bool> {
        self.require_approval(id, token, approve)?;
        Ok(self.close(id))
    }

    /// Close a delegated panel and remove its worktree with the same motor as
    /// the CLI. The panel closes first: if the removal fails, the worktree
    /// stays on disk and the error goes back to the client.
    pub fn retire(&self, id: &str, token: Option<&str>, approve: bool) -> Result<Retired> {
        let entry = self.delegation(id).with_context(|| {
            format!("la sesión {id} no es un panel delegado; usa session.close")
        })?;
        self.require_approval(id, token, approve)?;
        self.close(id);
        let removed = harpe_delegate::remove(
            &entry.repo,
            &entry.repo.join(".harpe"),
            &entry.worktree,
            true,
        )?;
        Ok(Retired {
            worktree: entry.worktree,
            audit_path: removed.audit_path,
        })
    }

    pub fn clear(&self) {
        let sessions = std::mem::take(&mut *lock(&self.sessions));
        lock(&self.delegations).clear();
        for (_, session) in sessions {
            session.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn echo_command() -> Vec<String> {
        vec!["cmd.exe".to_owned(), "/c".to_owned(), "echo".to_owned()]
    }

    #[cfg(not(windows))]
    fn echo_command() -> Vec<String> {
        vec!["/bin/sh".to_owned(), "-c".to_owned(), "true".to_owned()]
    }

    #[test]
    fn create_publishes_the_cwd_and_the_title() {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime.block_on(async {
            let manager = SessionManager::default();
            let cwd = std::env::temp_dir();
            let info = manager
                .create_in(echo_command(), 80, 24, Some(&cwd), Some("shell · proyecto"))
                .expect("create");
            assert_eq!(info.cwd.as_deref(), Some(cwd.as_path()));
            assert_eq!(info.title.as_deref(), Some("shell · proyecto"));
            manager.close(&info.id);

            // Without them, both are absent: no invented values.
            let plain = manager.create(echo_command(), 80, 24).expect("create");
            assert!(plain.cwd.is_none(), "{plain:?}");
            assert!(plain.title.is_none(), "{plain:?}");
            manager.close(&plain.id);
        });
    }

    #[test]
    fn old_json_without_cwd_or_title_deserializes() {
        let old = serde_json::json!({
            "id": "s1",
            "command": ["cmd.exe"],
            "alive": true,
            "cols": 80,
            "rows": 24,
            "state": "Unknown",
            "needs_decision": false,
            "lines": 0,
            "bytes": 0,
            "limit_lines": 1000,
        });
        let info: SessionInfo = serde_json::from_value(old).expect("old JSON");
        assert!(info.cwd.is_none());
        assert!(info.title.is_none());

        let mut new = info.clone();
        new.cwd = Some(PathBuf::from("C:/repo"));
        new.title = Some("shell · repo".to_owned());
        let value = serde_json::to_value(&new).expect("JSON");
        let back: SessionInfo = serde_json::from_value(value).expect("round trip");
        assert_eq!(back.cwd, new.cwd);
        assert_eq!(back.title, new.title);
    }

    #[test]
    fn a_legacy_reader_ignores_the_new_fields() {
        /// The old shape: no `cwd`, no `title`, no `delegated`/`worktree`/`repo`.
        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        struct LegacyInfo {
            id: String,
            command: Vec<String>,
            alive: bool,
            cols: u16,
            rows: u16,
            state: String,
            needs_decision: bool,
            lines: usize,
            bytes: usize,
            limit_lines: usize,
        }

        let info = SessionInfo {
            id: "s1".to_owned(),
            command: vec!["cmd.exe".to_owned()],
            alive: true,
            cols: 80,
            rows: 24,
            state: "Unknown".to_owned(),
            needs_decision: false,
            lines: 0,
            bytes: 0,
            limit_lines: 1000,
            pid: None,
            usage: ResourceUsage::default(),
            delegated: false,
            worktree: None,
            repo: None,
            cwd: Some(PathBuf::from("C:/repo")),
            title: Some("shell · repo".to_owned()),
            declared: None,
        };
        let value = serde_json::to_value(&info).expect("JSON");
        let legacy: LegacyInfo =
            serde_json::from_value(value.clone()).expect("legacy reader ignores unknowns");
        assert_eq!(legacy.id, "s1");
        assert_eq!(legacy.command, vec!["cmd.exe".to_owned()]);
        assert_eq!(legacy.limit_lines, 1000);
    }

    #[test]
    fn scrollback_trims_complete_lines() {
        let mut scrollback = Scrollback::default();
        scrollback.push(0, b"one\ntwo\n");
        scrollback.push(7, b"three\n");
        assert_eq!(scrollback.lines(), 3);
        assert_eq!(scrollback.bytes(), 13);

        let mut lines = Vec::new();
        for n in 0..SCROLLBACK_LIMIT + 2 {
            lines.push(format!("line-{n}"));
        }
        let payload = format!("{}\n", lines.join("\n"));
        let mut capped = Scrollback::default();
        capped.push(0, payload.as_bytes());
        assert_eq!(capped.lines(), SCROLLBACK_LIMIT);
        assert!(capped.bytes() < payload.len());
    }

    #[test]
    fn scrollback_ignores_overlapping_chunks() {
        let mut scrollback = Scrollback::default();
        scrollback.push(0, b"abcdef");
        scrollback.push(3, b"defghi");
        assert_eq!(scrollback.bytes(), 9);
        assert_eq!(&scrollback.data, b"abcdefghi");
    }

    #[test]
    fn detector_follows_output_and_marks_closed() {
        let (worker_tx, _worker_rx) = mpsc::channel();
        let mut inner = SessionInner {
            command: vec!["opencode".to_owned()],
            cols: 80,
            rows: 24,
            scrollback: Scrollback::default(),
            total_bytes: 0,
            subscribers: HashMap::new(),
            next_sub: 1,
            worker_tx,
            detector: Detector::with_default_config(80, 24),
            state: AgentState::Unknown,
            pid: Some(1),
            usage: ResourceUsage::default(),
            cwd: None,
            title: None,
        };

        assert_eq!(inner.state, AgentState::Unknown);
        observe_chunk(
            &mut inner,
            &OutputChunk {
                offset: 0,
                data: b"esc interrupt".to_vec(),
            },
        );
        assert_eq!(inner.state, AgentState::Working);
        observe_chunk(
            &mut inner,
            &OutputChunk {
                offset: 13,
                data: b" Allow?".to_vec(),
            },
        );
        assert_eq!(inner.state, AgentState::WaitingPermission);

        inner.detector.mark_closed();
        inner.state = inner.detector.state();
        assert_eq!(inner.state, AgentState::Closed);
    }

    fn bare_inner() -> (SessionInner, Receiver<WorkerCmd>) {
        let (worker_tx, worker_rx) = mpsc::channel();
        (
            SessionInner {
                command: vec!["opencode".to_owned()],
                cols: 80,
                rows: 24,
                scrollback: Scrollback::default(),
                total_bytes: 0,
                subscribers: HashMap::new(),
                next_sub: 1,
                worker_tx,
                detector: Detector::with_default_config(80, 24),
                state: AgentState::Unknown,
                pid: Some(1),
                usage: ResourceUsage::default(),
                cwd: None,
                title: None,
            },
            worker_rx,
        )
    }

    /// AC-13: a support query is answered with the fixed reply, written to the
    /// PTY once, even when the query is split between chunks.
    #[test]
    fn a_support_query_is_answered_on_the_pty() {
        let (mut inner, worker_rx) = bare_inner();
        observe_chunk(
            &mut inner,
            &OutputChunk {
                offset: 0,
                data: b"\x1b]7501;".to_vec(),
            },
        );
        assert!(worker_rx.try_recv().is_err(), "todavía no hay consulta");
        observe_chunk(
            &mut inner,
            &OutputChunk {
                offset: 8,
                data: b"?\x1b\\".to_vec(),
            },
        );
        match worker_rx.try_recv() {
            Ok(WorkerCmd::Input(reply)) => assert_eq!(
                reply,
                b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\".to_vec()
            ),
            _ => panic!("sin respuesta de detección"),
        }
        assert!(worker_rx.try_recv().is_err(), "una sola respuesta");
    }

    /// AC-6: `declared` is additive. An old JSON without it decodes to `None`,
    /// the new object serializes `state` raw with `kind`, `msg` and `at`, and
    /// the protocol stays 1.
    #[test]
    fn declared_is_additive_and_a_legacy_reader_ignores_it() {
        let old = serde_json::json!({
            "id": "s1",
            "command": ["cmd.exe"],
            "alive": true,
            "cols": 80,
            "rows": 24,
            "state": "Unknown",
            "needs_decision": false,
            "lines": 0,
            "bytes": 0,
            "limit_lines": 1000,
        });
        let info: SessionInfo = serde_json::from_value(old).expect("old JSON");
        assert!(info.declared.is_none());

        let mut declared = info.clone();
        declared.declared = Some(harpe_detector::state::Declared {
            state: harpe_detector::state::DeclaredState::Blocked,
            kind: Some(harpe_detector::state::DeclaredKind::Permission),
            msg: Some("permiso".to_owned()),
            at: 42,
        });
        let value = serde_json::to_value(&declared).expect("JSON");
        assert_eq!(value["declared"]["state"], "blocked");
        assert_eq!(value["declared"]["kind"], "permission");
        assert_eq!(value["declared"]["msg"], "permiso");
        assert_eq!(value["declared"]["at"], 42);
        let back: SessionInfo = serde_json::from_value(value).expect("round trip");
        assert_eq!(back.declared, declared.declared);
        assert_eq!(crate::protocol::PROTOCOL, 1);
    }

    /// AC-7: only a permission prompt and a declared block need a person.
    #[test]
    fn needs_decision_covers_permission_and_blocked() {
        assert!(needs_decision(AgentState::WaitingPermission));
        assert!(needs_decision(AgentState::Blocked));
        for state in [
            AgentState::Unknown,
            AgentState::Working,
            AgentState::Retrying,
            AgentState::Done,
            AgentState::Error,
            AgentState::Closed,
        ] {
            assert!(!needs_decision(state), "{state}");
        }
    }

    /// A program that declares `blocked` (kind, message), then `working`, then
    /// `clear`, and stays alive. Well-formed sequences only: ConPTY rewrites
    /// some malformed ones (Tester's observation).
    fn declared_transitions() -> Vec<String> {
        #[cfg(windows)]
        {
            let script = r#"
$e = [string][char]27
[Console]::Write($e + ']7501;state=blocked:kind=permission:msg=SG9sYQ' + $e + '\')
Start-Sleep -Milliseconds 1500
[Console]::Write($e + ']7501;state=working' + $e + '\')
Start-Sleep -Milliseconds 1500
[Console]::Write($e + ']7501;state=clear' + $e + '\')
Start-Sleep -Seconds 30
"#;
            vec![
                "powershell".to_owned(),
                "-NoProfile".to_owned(),
                "-Command".to_owned(),
                script.to_owned(),
            ]
        }
        #[cfg(not(windows))]
        {
            let script = "printf '\\033]7501;state=blocked:kind=permission:msg=SG9sYQ\\033\\\\'; sleep 1.5; printf '\\033]7501;state=working\\033\\\\'; sleep 1.5; printf '\\033]7501;state=clear\\033\\\\'; sleep 30";
            vec!["/bin/sh".to_owned(), "-c".to_owned(), script.to_owned()]
        }
    }

    /// The same declaration split in two writes, with a real pause between
    /// them: the child leaves a marker file after the first half so the test
    /// knows the first half is already in the stream before the second one is
    /// written.
    fn declared_split(marker: &Path) -> Vec<String> {
        let marker = marker.to_string_lossy().to_string();
        #[cfg(windows)]
        {
            let script = format!(
                r#"
$e = [string][char]27
[Console]::Write($e + ']7501;state=blo')
[IO.File]::WriteAllText('{marker}', 'half')
Start-Sleep -Milliseconds 500
[Console]::Write('cked:kind=permission:msg=SG9sYQ' + $e + '\')
Start-Sleep -Seconds 30
"#
            );
            vec![
                "powershell".to_owned(),
                "-NoProfile".to_owned(),
                "-Command".to_owned(),
                script,
            ]
        }
        #[cfg(not(windows))]
        {
            let script = format!(
                "printf '\\033]7501;state=blo'; : > '{marker}'; sleep 0.5; printf 'cked:kind=permission:msg=SG9sYQ\\033\\\\'; sleep 30"
            );
            vec!["/bin/sh".to_owned(), "-c".to_owned(), script]
        }
    }

    fn wait_for<F>(session: &Session, id: &str, mut ready: F) -> SessionInfo
    where
        F: FnMut(&SessionInfo) -> bool,
    {
        let started = Instant::now();
        let mut last = session.info(id);
        while started.elapsed() < Duration::from_secs(20) {
            if ready(&last) {
                return last;
            }
            std::thread::sleep(Duration::from_millis(20));
            last = session.info(id);
        }
        panic!("tiempo agotado esperando el estado: {last:?}");
    }

    /// AC-12: a real PTY with a well-formed report shows `Blocked` with the
    /// declaration and `needs_decision`, a later `working` moves it, and a
    /// `clear` returns to the heuristic.
    #[test]
    fn a_real_pty_declares_blocked_working_and_clear() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let session = Session::spawn("decl", declared_transitions(), 80, 24).expect("spawn");

            let blocked = wait_for(&session, "decl", |info| info.state == "Blocked");
            assert!(blocked.needs_decision, "{blocked:?}");
            let declared = blocked.declared.as_ref().expect("declarado");
            assert_eq!(declared.state, DeclaredState::Blocked);
            assert_eq!(declared.kind, Some(DeclaredKind::Permission));
            assert_eq!(declared.msg.as_deref(), Some("Hola"));

            let working = wait_for(&session, "decl", |info| {
                info.declared
                    .as_ref()
                    .is_some_and(|d| d.state == DeclaredState::Working)
            });
            assert_eq!(working.state, "Working");
            assert!(!working.needs_decision, "{working:?}");

            let cleared = wait_for(&session, "decl", |info| info.declared.is_none());
            assert_eq!(cleared.state, "Unknown", "vuelve a la heurística");
            assert!(!cleared.needs_decision, "{cleared:?}");
            session.close();
        });
    }

    /// AC-12: the same report split in two writes gives the same declaration,
    /// and the first half alone declares nothing: the child pauses 500 ms
    /// between halves and marks the file when the first one is out, so the
    /// check happens before the second write reaches the PTY.
    #[test]
    fn a_real_pty_declares_a_split_report() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let marker =
                std::env::temp_dir().join(format!("harpe-decl-split-{}.txt", std::process::id()));
            let _ = std::fs::remove_file(&marker);
            let session =
                Session::spawn("decl-split", declared_split(&marker), 80, 24).expect("spawn");
            let started = Instant::now();
            while !marker.exists() && started.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(marker.exists(), "la primera mitad no llegó al PTY");
            // The first half is already in the stream; on its own it cannot
            // declare. The child waits 500 ms before the second write.
            std::thread::sleep(Duration::from_millis(200));
            let half = session.info("decl-split");
            assert!(
                half.declared.is_none(),
                "la primera mitad sola no declara: {half:?}"
            );

            let blocked = wait_for(&session, "decl-split", |info| info.state == "Blocked");
            let declared = blocked.declared.as_ref().expect("declarado");
            assert_eq!(declared.state, DeclaredState::Blocked);
            assert_eq!(declared.kind, Some(DeclaredKind::Permission));
            assert_eq!(declared.msg.as_deref(), Some("Hola"));
            let _ = std::fs::remove_file(&marker);
            session.close();
        });
    }

    #[tokio::test]
    async fn retire_refuses_a_human_session_without_touching_it() {
        let manager = SessionManager::default();
        let command = if cfg!(windows) {
            vec!["cmd.exe".to_owned(), "/c".to_owned(), "exit".to_owned()]
        } else {
            vec!["/bin/sh".to_owned(), "-c".to_owned(), "exit".to_owned()]
        };
        let info = manager.create(command, 80, 24).unwrap();
        assert!(info.worktree.is_none());

        let error = manager
            .retire(&info.id, None, false)
            .unwrap_err()
            .to_string();
        assert!(error.contains("no es un panel delegado"), "{error}");
        assert!(
            manager.list().iter().any(|entry| entry.id == info.id),
            "the human session was touched"
        );
        manager.close(&info.id);
    }
}

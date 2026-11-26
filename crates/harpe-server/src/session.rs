//! Persistent sessions: one PTY worker thread, bounded scrollback and
//! independent subscribers that survive client disconnects.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use harpe_detector::detector::Detector;
use harpe_detector::state::AgentState;
use harpe_pty::PtySession;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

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

impl Session {
    /// Starts the child PTY, a worker thread and the async output forwarder.
    pub fn spawn(id: &str, command: Vec<String>, cols: u16, rows: u16) -> Result<Self> {
        let pty = PtySession::spawn(&command, cols, rows).context("spawn PTY")?;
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
        let inner = lock(&self.inner);
        SessionInfo {
            id: id.to_owned(),
            command: inner.command.clone(),
            alive: self.alive.load(Ordering::Acquire),
            cols: inner.cols,
            rows: inner.rows,
            state: inner.state.as_str().to_owned(),
            needs_decision: inner.state == AgentState::WaitingPermission,
            lines: inner.scrollback.lines(),
            bytes: inner.scrollback.bytes(),
            limit_lines: SCROLLBACK_LIMIT,
            pid: inner.pid,
            usage: inner.usage,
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

/// Keeps scrollback and agent state derived from the same PTY bytes.
fn observe_chunk(inner: &mut SessionInner, chunk: &OutputChunk) {
    inner.scrollback.push(chunk.offset, &chunk.data);
    inner.total_bytes = inner
        .total_bytes
        .max(chunk.offset + chunk.data.len() as u64);
    inner.detector.feed_bytes(&chunk.data);
    inner.state = inner.detector.state();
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

/// Owns the sessions created by all connected clients.
#[derive(Clone, Default)]
pub struct SessionManager {
    sessions: Arc<Mutex<HashMap<String, Session>>>,
}

impl SessionManager {
    pub fn create(&self, command: Vec<String>, cols: u16, rows: u16) -> Result<SessionInfo> {
        anyhow::ensure!(!command.is_empty(), "command must not be empty");
        let id = uuid::Uuid::new_v4().to_string();
        let session = Session::spawn(&id, command.clone(), cols, rows)?;
        let info = session.info(&id);
        lock(&self.sessions).insert(id, session);
        Ok(info)
    }

    pub fn get(&self, id: &str) -> Option<Session> {
        lock(&self.sessions).get(id).cloned()
    }

    pub fn list(&self) -> Vec<SessionInfo> {
        let sessions = lock(&self.sessions);
        let mut infos: Vec<_> = sessions.iter().map(|(id, s)| s.info(id)).collect();
        infos.sort_by(|a, b| a.id.cmp(&b.id));
        infos
    }

    pub fn close(&self, id: &str) -> bool {
        let session = lock(&self.sessions).remove(id);
        match session {
            Some(session) => {
                session.close();
                true
            }
            None => false,
        }
    }

    pub fn clear(&self) {
        let sessions = std::mem::take(&mut *lock(&self.sessions));
        for (_, session) in sessions {
            session.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}

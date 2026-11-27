//! Native PTY sessions with an output reader thread.
//!
//! `PtySession` owns the child process, the PTY master and a background thread
//! that forwards bytes through an mpsc channel. Shutdown is always bounded:
//! ConPTY can leave the reader blocked after the child has been killed.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{ensure, Context, Result};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

pub mod recording;

pub use recording::Event;

const READ_CHUNK_SIZE: usize = 16 * 1024;
const QUERY_WINDOW: usize = 4096;
const QUERY_TAIL: usize = 64;
const CURSOR_POSITION_QUERY: &[u8] = b"\x1b[6n";
const DEVICE_ATTRIBUTES_QUERY: &[u8] = b"\x1b[0c";
const SHORT_DEVICE_ATTRIBUTES_QUERY: &[u8] = b"\x1b[c";
const CURSOR_POSITION_REPLY: &[u8] = b"\x1b[1;1R";
const DEVICE_ATTRIBUTES_REPLY: &[u8] = b"\x1b[?1;0c";

/// A running child process attached to a PTY.
pub struct PtySession {
    master: Option<Arc<Mutex<Box<dyn MasterPty + Send>>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    output_rx: Receiver<Vec<u8>>,
    reader_done: Arc<AtomicBool>,
    reader_finished: Option<Receiver<()>>,
    child: Box<dyn Child + Send + Sync>,
    started_at: Instant,
    events: Arc<Mutex<Vec<Event>>>,
    cols: u16,
    rows: u16,
}

impl PtySession {
    /// Starts `command` in a new PTY of at least one row and one column,
    /// inheriting the daemon's current directory.
    pub fn spawn(command: &[String], cols: u16, rows: u16) -> Result<Self> {
        Self::spawn_with(command, cols, rows, None)
    }

    /// Starts `command` in an isolated directory, for delegated worktrees.
    ///
    /// Only the child's `cwd` changes: no extra environment is inherited or
    /// cleared here, so the caller stays in control of that separate decision.
    pub fn spawn_with(
        command: &[String],
        cols: u16,
        rows: u16,
        cwd: Option<&std::path::Path>,
    ) -> Result<Self> {
        ensure!(!command.is_empty(), "command must not be empty");

        let cols = cols.max(1);
        let rows = rows.max(1);
        let pair = native_pty_system()
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("open PTY")?;

        let plan = CommandPlan::resolve(command);
        let mut builder = CommandBuilder::new(&plan.program);
        builder.args(&plan.args);
        builder.env("TERM", "xterm-256color");
        if let Some(dir) = cwd {
            builder.cwd(dir);
        }
        let child = pair.slave.spawn_command(builder).context("spawn child")?;
        drop(pair.slave);

        let reader = pair.master.try_clone_reader().context("clone PTY reader")?;
        let writer = Arc::new(Mutex::new(
            pair.master.take_writer().context("take PTY writer")?,
        ));
        let master = Arc::new(Mutex::new(pair.master));

        let (output_tx, output_rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let started_at = Instant::now();
        let events = Arc::new(Mutex::new(vec![Event::Start {
            t_ms: 0,
            cols,
            rows,
            command: plan.display,
        }]));
        let reader_done = Arc::new(AtomicBool::new(false));

        let reader_events = Arc::clone(&events);
        let reader_writer = Arc::clone(&writer);
        let reader_flag = Arc::clone(&reader_done);
        std::thread::spawn(move || {
            pump_output(
                reader,
                reader_writer,
                output_tx,
                reader_events,
                started_at,
                reader_flag,
            );
            let _ = finished_tx.send(());
        });

        Ok(Self {
            master: Some(master),
            writer,
            output_rx,
            reader_done,
            reader_finished: Some(finished_rx),
            child,
            started_at,
            events,
            cols,
            rows,
        })
    }

    /// Returns the next available chunk without blocking.
    pub fn try_recv(&self) -> Option<Vec<u8>> {
        self.output_rx.try_recv().ok()
    }

    /// Sends bytes to the child's PTY input.
    pub fn write(&self, bytes: &[u8]) -> Result<()> {
        let mut input = lock(&self.writer);
        input.write_all(bytes)?;
        input.flush()?;
        Ok(())
    }

    /// Resizes the PTY and records the change.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<()> {
        let cols = cols.max(1);
        let rows = rows.max(1);
        if (cols, rows) == (self.cols, self.rows) {
            return Ok(());
        }

        let Some(master) = &self.master else {
            anyhow::bail!("PTY is closed");
        };
        lock(master).resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        self.cols = cols;
        self.rows = rows;
        lock(&self.events).push(Event::Resize {
            t_ms: elapsed_ms(self.started_at),
            cols,
            rows,
        });
        Ok(())
    }

    /// Last successfully applied size, as `(cols, rows)`.
    pub fn size(&self) -> (u16, u16) {
        (self.cols, self.rows)
    }

    /// OS process id of the child behind the PTY, when the platform exposes it.
    pub fn process_id(&self) -> Option<u32> {
        self.child.process_id()
    }

    /// Whether the reader thread reached the end of its loop.
    pub fn reader_done(&self) -> bool {
        self.reader_done.load(Ordering::Acquire)
    }

    /// Polls the child without blocking.
    pub fn try_wait(&mut self) -> Result<Option<portable_pty::ExitStatus>> {
        Ok(self.child.try_wait()?)
    }

    /// Requests termination of the child; often needed before `shutdown`.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
    }

    /// Returns a snapshot of all recorded events.
    pub fn events(&self) -> Vec<Event> {
        lock(&self.events).clone()
    }

    /// Waits at most `timeout` for the reader thread and records `End`.
    ///
    /// Returns `false` when the timeout expires. The thread is detached in that
    /// case, because ConPTY may never unblock it.
    pub fn shutdown(&mut self, timeout: Duration) -> bool {
        let Some(finished) = self.reader_finished.take() else {
            return true;
        };

        let deadline = Instant::now() + timeout;
        // ConPTY keeps the output pipe open while the pseudo console is alive,
        // so the reader needs the master released once the child has exited.
        while Instant::now() < deadline {
            if matches!(self.try_wait(), Ok(Some(_))) {
                self.master.take();
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        let joined = match finished.recv_timeout(remaining) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => true,
            Err(RecvTimeoutError::Timeout) => false,
        };
        lock(&self.events).push(Event::End {
            t_ms: elapsed_ms(self.started_at),
        });
        joined
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        let _ = self.shutdown(Duration::from_millis(1000));
    }
}

/// Writes the accumulated events of a session to a JSONL file.
pub fn write_recording(path: &Path, events: &[Event]) -> Result<()> {
    recording::write_jsonl(path, events)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn elapsed_ms(started_at: Instant) -> u64 {
    started_at.elapsed().as_millis() as u64
}

/// Reader loop: forwards chunks and answers terminal queries that would
/// otherwise leave a TUI waiting for a response.
fn pump_output(
    mut reader: Box<dyn Read + Send>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    output_tx: Sender<Vec<u8>>,
    events: Arc<Mutex<Vec<Event>>>,
    started_at: Instant,
    done: Arc<AtomicBool>,
) {
    let mut buffer = [0u8; READ_CHUNK_SIZE];
    let mut query_history: Vec<u8> = Vec::new();

    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                let chunk = &buffer[..count];
                lock(&events).push(Event::Output {
                    t_ms: elapsed_ms(started_at),
                    data_b64: recording::b64_encode(chunk),
                });

                remember_queries(chunk, &mut query_history);
                if let Some(reply) = reply_for_query(&query_history) {
                    send_reply(&writer, reply);
                    query_history.clear();
                }

                if output_tx.send(chunk.to_vec()).is_err() {
                    break;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }

    done.store(true, Ordering::Release);
}

/// Keeps only a small tail: queries are short, and full PTY output can be large.
fn remember_queries(chunk: &[u8], history: &mut Vec<u8>) {
    history.extend_from_slice(chunk);
    if history.len() > QUERY_WINDOW {
        let discard = history.len() - QUERY_TAIL;
        history.drain(..discard);
    }
}

fn reply_for_query(history: &[u8]) -> Option<&'static [u8]> {
    if contains(history, CURSOR_POSITION_QUERY) {
        Some(CURSOR_POSITION_REPLY)
    } else if contains(history, DEVICE_ATTRIBUTES_QUERY)
        || contains(history, SHORT_DEVICE_ATTRIBUTES_QUERY)
    {
        Some(DEVICE_ATTRIBUTES_REPLY)
    } else {
        None
    }
}

fn contains(history: &[u8], needle: &[u8]) -> bool {
    history.len() >= needle.len() && history.windows(needle.len()).any(|w| w == needle)
}

fn send_reply(writer: &Mutex<Box<dyn Write + Send>>, reply: &[u8]) {
    if let Ok(mut input) = writer.lock() {
        let _ = input.write_all(reply);
        let _ = input.flush();
    }
}

/// Resolved program and arguments, plus the command as requested by the caller
/// for the recording.
struct CommandPlan {
    program: String,
    args: Vec<String>,
    display: Vec<String>,
}

impl CommandPlan {
    fn resolve(command: &[String]) -> Self {
        let program = &command[0];
        let args = command[1..].to_vec();
        let display = command.to_vec();

        if is_windows_shim(program) {
            let mut line = quote_cmd_arg(program);
            for arg in &args {
                line.push(' ');
                line.push_str(&quote_cmd_arg(arg));
            }
            Self {
                program: "cmd.exe".to_owned(),
                args: vec!["/c".to_owned(), line],
                display,
            }
        } else {
            Self {
                program: program.clone(),
                args,
                display,
            }
        }
    }
}

/// Quotes a token for the `cmd.exe /c` command line.
fn quote_cmd_arg(argument: &str) -> String {
    if argument.chars().any(|c| matches!(c, ' ' | '\t' | '"')) {
        format!("\"{}\"", argument.replace('"', "\"\""))
    } else {
        argument.to_owned()
    }
}

#[cfg(windows)]
fn is_windows_shim(program: &str) -> bool {
    let path = Path::new(program);
    if let Some(extension) = path.extension() {
        let extension = extension.to_string_lossy();
        return extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("ps1");
    }

    let Some(name) = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
    else {
        return false;
    };
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };

    std::env::split_paths(&path_var).any(|directory| {
        ["cmd", "ps1"]
            .into_iter()
            .any(|extension| directory.join(format!("{name}.{extension}")).is_file())
    })
}

#[cfg(not(windows))]
fn is_windows_shim(_program: &str) -> bool {
    false
}

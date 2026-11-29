//! Viewer session without terminal I/O.
//!
//! `ViewSession` owns a PTY, an emulator and a renderer, but never touches the
//! host terminal. The interactive loop and the tests drive the same code.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{Event as CtEvent, KeyCode, KeyEvent, KeyModifiers};
use harpe_emulator::{Emulator, ScreenSnapshot};
use harpe_pty::PtySession;
use ratatui::backend::Backend;
use serde::Serialize;

use crate::input;
use crate::render::{RenderStats, Renderer};

/// Result of one iteration of the viewer loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PumpOutcome {
    Running,
    ChildExited(String),
}

/// All counters produced by one viewer session.
#[derive(Debug, Default, Clone, Serialize)]
pub struct ViewStats {
    pub elapsed_ms: u64,
    pub pty_bytes: u64,
    pub pty_chunks: u64,
    pub key_events: u64,
    pub mouse_events: u64,
    pub paste_events: u64,
    pub focus_events: u64,
    pub resize_events: u64,
    pub emulator_ms_total: f64,
    pub emulator_ms_max: f64,
    pub render: RenderStats,
    pub reader_joined: bool,
    pub child_exit: Option<String>,
    pub exit_reason: String,
}

/// A single attached view: PTY input/output, terminal state and presentation.
pub struct ViewSession<B: Backend> {
    pub pty: PtySession,
    pub emu: Emulator,
    pub renderer: Renderer<B>,
    pub stats: ViewStats,
    pub last_snapshot: ScreenSnapshot,
    started: Instant,
}

impl<B: Backend> ViewSession<B>
where
    B::Error: Send + Sync + 'static,
{
    pub fn spawn(
        command: &[String],
        cols: u16,
        rows: u16,
        scrollback_lines: usize,
        fps: u16,
        backend: B,
    ) -> Result<Self> {
        let pty = PtySession::spawn(command, cols, rows)?;
        let emu = Emulator::new(cols, rows, scrollback_lines);
        let renderer = Renderer::new(backend, fps)?;
        let last_snapshot = emu.snapshot();
        Ok(Self {
            pty,
            emu,
            renderer,
            stats: ViewStats::default(),
            last_snapshot,
            started: Instant::now(),
        })
    }

    /// Drains PTY output, updates the emulator and draws when the view changed.
    pub fn pump(&mut self) -> Result<PumpOutcome> {
        if self.drain()? {
            self.last_snapshot = self.emu.snapshot();
        }
        self.renderer
            .draw_if_changed(&self.last_snapshot, &mut self.stats.render)?;

        if let Some(status) = self.pty.try_wait()? {
            // ConPTY may keep the output pipe open after the child exits. Give
            // the reader a short bounded window to deliver the final bytes.
            let deadline = Instant::now() + Duration::from_millis(300);
            while !self.pty.reader_done() && Instant::now() < deadline {
                let _ = self.drain()?;
                std::thread::sleep(Duration::from_millis(5));
            }
            let _ = self.drain()?;
            self.last_snapshot = self.emu.snapshot();
            let _ = self
                .renderer
                .draw_now(&self.last_snapshot, &mut self.stats.render);

            let text = format!("{status:?}");
            self.stats.child_exit = Some(text.clone());
            return Ok(PumpOutcome::ChildExited(text));
        }

        Ok(PumpOutcome::Running)
    }

    fn drain(&mut self) -> Result<bool> {
        let mut changed = false;
        while let Some(chunk) = self.pty.try_recv() {
            self.stats.pty_bytes += chunk.len() as u64;
            self.stats.pty_chunks += 1;

            let started = Instant::now();
            self.emu.process(&chunk)?;
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            self.stats.emulator_ms_total += elapsed_ms;
            if elapsed_ms > self.stats.emulator_ms_max {
                self.stats.emulator_ms_max = elapsed_ms;
            }
            changed = true;
        }
        Ok(changed)
    }

    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<()> {
        self.pty.resize(cols, rows)?;
        self.emu.resize(cols, rows);
        self.last_snapshot = self.emu.snapshot();
        self.stats.resize_events += 1;
        Ok(())
    }

    /// Returns `false` when the reserved exit chord was pressed.
    pub fn handle_key(&mut self, key: KeyEvent) -> Result<bool> {
        if input::is_exit_key(key) {
            return Ok(false);
        }
        self.stats.key_events += 1;

        let modes = self.last_snapshot.modes;

        // Shift+PageUp/PageDown scrolls history outside the alternate screen.
        if key.modifiers.contains(KeyModifiers::SHIFT)
            && !modes.alt_screen
            && matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
        {
            if key.code == KeyCode::PageUp {
                self.emu.scroll_page_up();
            } else {
                self.emu.scroll_page_down();
            }
            self.last_snapshot = self.emu.snapshot();
            return Ok(true);
        }

        if !self.last_snapshot.scrollback.at_bottom() && !input::is_ignored(key) {
            self.emu.scroll_bottom();
            self.last_snapshot = self.emu.snapshot();
        }

        let bytes = input::key_to_bytes(key, modes);
        if !bytes.is_empty() {
            self.pty.write(&bytes)?;
        }
        Ok(true)
    }

    pub fn handle_event(&mut self, event: CtEvent) -> Result<bool> {
        match event {
            CtEvent::Key(key) => self.handle_key(key),
            CtEvent::Paste(text) => {
                self.stats.paste_events += 1;
                let bytes = input::paste_to_bytes(&text, self.last_snapshot.modes);
                if !bytes.is_empty() {
                    self.pty.write(&bytes)?;
                }
                Ok(true)
            }
            CtEvent::Mouse(mouse) => {
                self.stats.mouse_events += 1;
                let modes = self.last_snapshot.modes;
                match input::wheel_action(mouse, modes) {
                    input::WheelAction::ScrollUp => {
                        self.emu.scroll_up_lines(input::WHEEL_LINES);
                        self.last_snapshot = self.emu.snapshot();
                    }
                    input::WheelAction::ScrollDown => {
                        self.emu.scroll_down_lines(input::WHEEL_LINES);
                        self.last_snapshot = self.emu.snapshot();
                    }
                    input::WheelAction::Forward => {
                        let bytes = input::mouse_to_bytes(mouse, modes);
                        if !bytes.is_empty() {
                            self.pty.write(&bytes)?;
                        }
                    }
                    input::WheelAction::Ignore => {}
                }
                Ok(true)
            }
            CtEvent::FocusGained | CtEvent::FocusLost => {
                self.stats.focus_events += 1;
                let gained = matches!(event, CtEvent::FocusGained);
                let bytes = input::focus_to_bytes(gained, self.last_snapshot.modes);
                if !bytes.is_empty() {
                    self.pty.write(&bytes)?;
                }
                Ok(true)
            }
            CtEvent::Resize(cols, rows) => {
                self.resize(cols, rows)?;
                Ok(true)
            }
        }
    }

    /// Shuts the reader down with a bounded wait and writes the recording.
    pub fn finish(mut self, record: Option<&Path>) -> Result<ViewStats> {
        let joined = self.pty.shutdown(Duration::from_millis(750));
        self.stats.reader_joined = joined || self.pty.reader_done();
        self.stats.elapsed_ms = self.started.elapsed().as_millis() as u64;
        if let Some(path) = record {
            harpe_pty::write_recording(path, &self.pty.events())?;
        }
        Ok(self.stats)
    }
}

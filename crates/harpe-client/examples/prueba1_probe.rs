//! Prueba 1 probe: continuous input against a real OpenCode PTY.
//!
//! This is test infrastructure, not product code. It drives the same emulator,
//! input translation and renderer used by `harpe attach` and `harpe mux`, and
//! reports only counters. It never prints screen content, prompts or tokens.
//! A human still has to do the visual pass; `visual_review` says so explicitly.

use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use harpe_client::input::{focus_to_bytes, key_to_bytes, mouse_to_bytes, paste_to_bytes};
use harpe_client::pipe::{request, Client};
use harpe_client::protocol::b64_decode;
use harpe_client::render::{RenderStats, Renderer};
use harpe_client::SCROLLBACK_LIMIT;
use harpe_emulator::{Emulator, Modes};
use ratatui::backend::TestBackend;
use serde_json::{json, Value};
use tokio::time::timeout;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

async fn send_input(client: &mut Client, bytes: Vec<u8>, counter: &mut u64) -> Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    *counter += 1;
    client
        .send_event(json!({
            "event": "input",
            "data": harpe_client::protocol::b64_encode(&bytes),
        }))
        .await
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut pipe = String::new();
    let mut id = String::new();
    let mut minutes = 30u64;
    let mut fps = 60u16;
    let mut out = String::new();
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--pipe" => pipe = args.next().context("--pipe needs a value")?,
            "--id" => id = args.next().context("--id needs a value")?,
            "--minutes" => minutes = args.next().context("--minutes needs a value")?.parse()?,
            "--fps" => fps = args.next().context("--fps needs a value")?.parse()?,
            "--out" => out = args.next().context("--out needs a value")?,
            other => bail!("unknown argument: {other}"),
        }
    }
    if pipe.is_empty() || id.is_empty() || out.is_empty() {
        bail!("--pipe, --id and --out are required");
    }

    let mut view = Client::open(&pipe).await?;
    let attached = view
        .request(request("session.attach", json!({ "id": id })))
        .await?;
    if attached.get("ok") != Some(&Value::Bool(true)) {
        bail!("session.attach failed: {attached}");
    }

    let (cols, rows) = (100u16, 35u16);
    let mut emulator = Emulator::new(cols, rows, SCROLLBACK_LIMIT);
    let mut renderer = Renderer::new(TestBackend::new(cols, rows), fps)?;
    let mut render = RenderStats::default();
    let mut control = Client::open(&pipe).await?;

    let mut key_events = 0u64;
    let mut paste_events = 0u64;
    let mut focus_events = 0u64;
    let mut mouse_events = 0u64;
    let mut resize_events = 0u64;
    let mut bytes_sent = 0u64;

    // Eight steps from the base document's manual protocol. Each entry is a
    // bounded label plus a closure-free description of the bytes to send.
    let step_labels = [
        (1, "prompt corto y Enter", "respuesta visible"),
        (
            2,
            "Esc durante una respuesta",
            "cancela sin salir del visor",
        ),
        (3, "flechas y movimiento del cursor", "historial y cursor"),
        (4, "Tab y Mayus+Tab", "no inserta texto"),
        (5, "pegado de varias lineas", "va al cuadro, no al chat"),
        (6, "tres redimensionados", "contenido reacomodado"),
        (7, "eventos de foco", "reenviados al agente"),
        (8, "clic y rueda", "mouse respondido si esta activo"),
    ];
    let mut steps = Vec::new();

    let started = Instant::now();
    let deadline = started + Duration::from_secs(minutes * 60);
    let mut next_sample = started + Duration::from_secs(30);
    let mut ping_at = started + Duration::from_secs(15);
    // Fit all eight steps into the requested run: the first one after startup
    // settles, then an even gap that leaves a short tail for the final sample.
    let first_step_secs = (minutes * 60 / 30).max(60);
    let step_gap_secs = ((minutes * 60).saturating_sub(first_step_secs + 120) / 7).max(30);
    let mut step_at = started + Duration::from_secs(first_step_secs);
    let mut step_index = 0usize;
    let mut memory_samples = Vec::new();
    let mut last_stats = control
        .request(request("session.stats", json!({ "id": id })))
        .await?;

    while Instant::now() < deadline {
        match timeout(Duration::from_millis(8), view.next_event()).await {
            Ok(Ok(Some(event))) => {
                if let Some(data) = event.get("data").and_then(Value::as_str) {
                    let bytes = b64_decode(data)?;
                    emulator.process(&bytes)?;
                    renderer.draw_if_changed(&emulator.snapshot(), &mut render)?;
                }
            }
            Ok(Ok(None)) => bail!("la conexión adjunta se cerró"),
            Ok(Err(error)) => return Err(error),
            Err(_) => {}
        }

        let now = Instant::now();
        if now >= step_at && step_index < step_labels.len() {
            let modes: Modes = emulator.snapshot().modes;
            let mut sent = 0u64;
            match step_index {
                0 => {
                    for ch in "HARPE PROBE 1".chars() {
                        send_input(
                            &mut view,
                            key_to_bytes(key(KeyCode::Char(ch), KeyModifiers::NONE), modes),
                            &mut key_events,
                        )
                        .await?;
                        sent += 1;
                    }
                    send_input(
                        &mut view,
                        key_to_bytes(key(KeyCode::Enter, KeyModifiers::NONE), modes),
                        &mut key_events,
                    )
                    .await?;
                    sent += 1;
                }
                1 => {
                    send_input(
                        &mut view,
                        key_to_bytes(key(KeyCode::Esc, KeyModifiers::NONE), modes),
                        &mut key_events,
                    )
                    .await?;
                    sent += 1;
                }
                2 => {
                    for code in [KeyCode::Up, KeyCode::Down, KeyCode::Left, KeyCode::Right] {
                        send_input(
                            &mut view,
                            key_to_bytes(key(code, KeyModifiers::NONE), modes),
                            &mut key_events,
                        )
                        .await?;
                        sent += 1;
                    }
                }
                3 => {
                    for event in [
                        key(KeyCode::Tab, KeyModifiers::NONE),
                        key(KeyCode::BackTab, KeyModifiers::SHIFT),
                    ] {
                        send_input(&mut view, key_to_bytes(event, modes), &mut key_events).await?;
                        sent += 1;
                    }
                }
                4 => {
                    send_input(
                        &mut view,
                        paste_to_bytes("linea 1\nlinea 2", modes),
                        &mut paste_events,
                    )
                    .await?;
                    sent += 1;
                }
                5 => {
                    for (w, h) in [(120, 40), (80, 24), (100, 35)] {
                        view.send_event(json!({
                            "event": "resize",
                            "cols": w,
                            "rows": h,
                        }))
                        .await?;
                        resize_events += 1;
                        sent += 1;
                        tokio::time::sleep(Duration::from_millis(400)).await;
                    }
                }
                6 => {
                    for gained in [true, false, true] {
                        send_input(&mut view, focus_to_bytes(gained, modes), &mut focus_events)
                            .await?;
                        sent += 1;
                    }
                }
                7 => {
                    let events = [
                        MouseEvent {
                            kind: MouseEventKind::Down(MouseButton::Left),
                            column: 10,
                            row: 5,
                            modifiers: KeyModifiers::NONE,
                        },
                        MouseEvent {
                            kind: MouseEventKind::Up(MouseButton::Left),
                            column: 10,
                            row: 5,
                            modifiers: KeyModifiers::NONE,
                        },
                        MouseEvent {
                            kind: MouseEventKind::ScrollDown,
                            column: 10,
                            row: 5,
                            modifiers: KeyModifiers::NONE,
                        },
                    ];
                    for event in events {
                        send_input(&mut view, mouse_to_bytes(event, modes), &mut mouse_events)
                            .await?;
                        sent += 1;
                    }
                }
                _ => unreachable!(),
            }
            let (index, action, expected) = step_labels[step_index];
            steps.push(json!({
                "index": index,
                "action": action,
                "expected": expected,
                "result": if sent > 0 { "ok" } else { "sin bytes" },
                "bytes_sent": sent,
            }));
            bytes_sent += sent;
            step_index += 1;
            step_at = now + Duration::from_secs(step_gap_secs);
        }

        if now >= ping_at {
            let modes = emulator.snapshot().modes;
            send_input(
                &mut view,
                key_to_bytes(key(KeyCode::Char(' '), KeyModifiers::NONE), modes),
                &mut key_events,
            )
            .await?;
            ping_at = now + Duration::from_secs(30);
        }

        if now >= next_sample {
            last_stats = control
                .request(request("session.stats", json!({ "id": id })))
                .await?;
            let snapshot = emulator.snapshot();
            memory_samples.push(json!({
                "lines": snapshot.scrollback.total_lines,
                "bytes": snapshot.bytes_processed,
                "version": snapshot.version,
            }));
            eprintln!(
                "sample {}: frames={} lines={}",
                memory_samples.len(),
                render.frames_drawn,
                snapshot.scrollback.total_lines
            );
            next_sample = now + Duration::from_secs(30);
        }
    }

    let snapshot = emulator.snapshot();
    renderer.draw_now(&snapshot, &mut render)?;
    let alive = last_stats
        .get("alive")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let lines = last_stats
        .get("lines")
        .and_then(Value::as_u64)
        .unwrap_or(snapshot.scrollback.total_lines as u64);
    let limit = last_stats
        .get("limit_lines")
        .and_then(Value::as_u64)
        .unwrap_or(SCROLLBACK_LIMIT as u64);

    let mut mean = render.frame_ms_total / render.frames_drawn.max(1) as f64;
    if !mean.is_finite() {
        mean = 0.0;
    }
    let report = json!({
        "schema": "harpe-emulation-long/v1",
        "generated": chrono_like_timestamp(),
        "minutes": minutes,
        "agent": "opencode",
        "surface": "attach",
        "exit": "detach",
        "steps": steps,
        "render": {
            "frames_drawn": render.frames_drawn,
            "frames_skipped_unchanged": render.frames_skipped_unchanged,
            "frames_skipped_fps": render.frames_skipped_fps,
            "frame_ms_total": (render.frame_ms_total * 1000.0).round() / 1000.0,
            "frame_ms_max": (render.frame_ms_max * 1000.0).round() / 1000.0,
            "frame_ms_mean": (mean * 1000.0).round() / 1000.0,
        },
        "input": {
            "key_events": key_events,
            "paste_events": paste_events,
            "focus_events": focus_events,
            "mouse_events": mouse_events,
            "resize_events": resize_events,
            "bytes_sent": bytes_sent,
        },
        "scrollback": {
            "lines": lines,
            "limit": limit,
            "display_offset": snapshot.scrollback.display_offset,
            "at_bottom": snapshot.scrollback.at_bottom(),
        },
        "emulator": {
            "bytes_processed": snapshot.bytes_processed,
            "version": snapshot.version,
            "cols": snapshot.cols,
            "rows": snapshot.rows,
            "alt_screen": snapshot.modes.alt_screen,
            "focus_mode": snapshot.modes.focus,
            "mouse_mode": snapshot.modes.mouse(),
        },
        "samples": memory_samples,
        "liveness": {
            "alive_at_end": alive,
            "deaths": if alive { 0 } else { 1 },
        },
        "visual_review": "pendiente",
        "verdict": if alive && render.frames_drawn > 0 { "PRUEBA1_PROBE OK" } else { "PRUEBA1_PROBE FAIL" },
    });
    std::fs::write(&out, serde_json::to_string_pretty(&report)? + "\n")?;
    eprintln!("informe escrito en {out}");
    Ok(())
}

fn chrono_like_timestamp() -> String {
    // RFC 3339 UTC without pulling in a time crate: seconds since epoch are
    // enough to date the evidence, and the wrapper records the wall clock too.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("unix:{secs}")
}

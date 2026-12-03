//! Diff overlay: state, key mapping and rendering for `Prefijo+G`.
//!
//! The mux owns the external effects (collect, clipboard, close); this module
//! keeps the cursor logic and the exact visual layout in one place so the fan
//! comparison can reuse it.

use std::path::Path;

use crossterm::event::KeyCode;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;

use crate::diff::{DiffLine, DiffView, Status as DiffStatus};

pub struct DiffState {
    pub view: DiffView,
    pub file: usize,
    pub line: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKey {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
    NextFile,
    PrevFile,
    Refresh,
    Copy,
    Close,
}

/// Map exactly the keys the overlay accepted before the extraction.
pub fn map_key(code: KeyCode) -> Option<DiffKey> {
    match code {
        KeyCode::Char('j') | KeyCode::Down => Some(DiffKey::Down),
        KeyCode::Char('k') | KeyCode::Up => Some(DiffKey::Up),
        KeyCode::PageDown => Some(DiffKey::PageDown),
        KeyCode::PageUp => Some(DiffKey::PageUp),
        KeyCode::Char('g') => Some(DiffKey::First),
        KeyCode::Char('G') => Some(DiffKey::Last),
        KeyCode::Char('n') => Some(DiffKey::NextFile),
        KeyCode::Char('p') => Some(DiffKey::PrevFile),
        KeyCode::Char('r') => Some(DiffKey::Refresh),
        KeyCode::Char('y') => Some(DiffKey::Copy),
        KeyCode::Esc | KeyCode::Char('q') => Some(DiffKey::Close),
        _ => None,
    }
}

/// Move the cursor. Refresh, Copy and Close are handled by the mux.
pub fn apply(state: &mut DiffState, key: DiffKey) {
    let count = state.view.files.len();
    let lines = state
        .view
        .files
        .get(state.file)
        .map(|file| file.lines.len())
        .unwrap_or(0);
    match key {
        DiffKey::Up => state.line = state.line.saturating_sub(1),
        DiffKey::Down => {
            if lines > 0 {
                state.line = (state.line + 1).min(lines - 1);
            }
        }
        DiffKey::PageUp => state.line = state.line.saturating_sub(10),
        DiffKey::PageDown => {
            state.line = (state.line + 10).min(lines.saturating_sub(1));
        }
        DiffKey::First => state.line = 0,
        DiffKey::Last => state.line = lines.saturating_sub(1),
        DiffKey::NextFile => {
            if count > 0 {
                state.file = (state.file + 1) % count;
                state.line = 0;
            }
        }
        DiffKey::PrevFile => {
            if count > 0 {
                state.file = (state.file + count - 1) % count;
                state.line = 0;
            }
        }
        DiffKey::Refresh | DiffKey::Copy | DiffKey::Close => {}
    }
}

/// Border title, with the path clipped by its tail on the shared helper.
pub fn title(dir: &Path, width: u16) -> String {
    let path = crate::mux_run::clip_tail(
        &dir.display().to_string(),
        usize::from(width.saturating_sub(10)),
    );
    format!(" diff: {path} ")
}

/// Draw exactly the previous overlay: summary, file list, body and footer.
pub fn render(frame: &mut Frame, area: Rect, title: &str, state: &DiffState, notice: Option<&str>) {
    let rect = crate::help::help_rect(area, 20);
    frame.render_widget(Clear, rect);
    let inner_width = rect.width.saturating_sub(2);
    let total_files = state.view.files.len();
    let added: usize = state.view.files.iter().map(|file| file.added).sum();
    let removed: usize = state.view.files.iter().map(|file| file.removed).sum();
    frame.render_widget(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Cyan))
            .title(title),
        rect,
    );
    let summary_note = if total_files == 0 {
        String::new()
    } else {
        state
            .view
            .notes
            .first()
            .map(|note| format!(" · {note}"))
            .unwrap_or_default()
    };
    frame.render_widget(
        Paragraph::new(fit_diff(
            &format!("{total_files} archivos · +{added} −{removed}{summary_note}"),
            inner_width,
        ))
        .style(Style::default().fg(Color::Yellow)),
        Rect::new(rect.x + 1, rect.y + 1, inner_width, 1),
    );

    let footer_y = rect.y + rect.height - 1;
    let inner_height = rect.height.saturating_sub(2);
    let list_visible = inner_height >= 8 && total_files > 0;
    let file = state.view.files.get(state.file);
    let (body_y, page) = if list_visible {
        let list_rows = total_files.min(6);
        let start = state
            .file
            .saturating_sub(list_rows / 2)
            .min(total_files.saturating_sub(list_rows));
        for (offset, listed) in state
            .view
            .files
            .iter()
            .skip(start)
            .take(list_rows)
            .enumerate()
        {
            let index = start + offset;
            let marker = if index == state.file { "▸ " } else { "  " };
            let suffix = match listed.status {
                DiffStatus::Added => " · nuevo",
                DiffStatus::Deleted => " · borrado",
                DiffStatus::Renamed => " · renombrado",
                DiffStatus::Binary => " · binario",
                DiffStatus::Modified => "",
            };
            let text = format!(
                "{marker}{} +{} −{}{suffix}",
                listed.path, listed.added, listed.removed
            );
            let mut style = if listed.status == DiffStatus::Binary {
                Style::default().fg(Color::Magenta)
            } else {
                Style::default().fg(Color::Gray)
            };
            if index == state.file {
                style = style.add_modifier(Modifier::REVERSED);
            }
            frame.render_widget(
                Paragraph::new(fit_diff(&text, inner_width)).style(style),
                Rect::new(rect.x + 1, rect.y + 2 + offset as u16, inner_width, 1),
            );
        }
        let separator_y = rect.y + 2 + list_rows as u16;
        frame.render_widget(
            Paragraph::new("─".repeat(usize::from(inner_width)))
                .style(Style::default().fg(Color::Gray)),
            Rect::new(rect.x + 1, separator_y, inner_width, 1),
        );
        let body_y = separator_y + 1;
        (body_y, usize::from(footer_y.saturating_sub(body_y)).max(1))
    } else {
        if let Some(file) = file {
            let suffix = match file.status {
                DiffStatus::Added => " · nuevo",
                DiffStatus::Deleted => " · borrado",
                DiffStatus::Renamed => " · renombrado",
                DiffStatus::Binary => " · binario",
                DiffStatus::Modified => "",
            };
            let header = format!("{} +{} −{}{suffix}", file.path, file.added, file.removed);
            let header_style = if file.status == DiffStatus::Binary {
                Style::default().fg(Color::Magenta)
            } else {
                Style::default().fg(Color::Gray)
            };
            frame.render_widget(
                Paragraph::new(fit_diff(&header, inner_width)).style(header_style),
                Rect::new(rect.x + 1, rect.y + 2, inner_width, 1),
            );
        }
        let body_y = rect.y + 3;
        (body_y, usize::from(footer_y.saturating_sub(body_y)).max(1))
    };

    if let Some(file) = file {
        let start = state.line.saturating_sub(page.saturating_sub(1));
        for (offset, (kind, text)) in file.lines.iter().skip(start).take(page).enumerate() {
            let index = start + offset;
            let y = body_y.saturating_add(offset as u16);
            if y >= footer_y {
                break;
            }
            let mut style = if file.status == DiffStatus::Binary {
                Style::default().fg(Color::Magenta)
            } else {
                match kind {
                    DiffLine::Add => Style::default().fg(Color::Green),
                    DiffLine::Del => Style::default().fg(Color::Red),
                    DiffLine::Hunk => Style::default().fg(Color::Cyan),
                    DiffLine::Meta => Style::default().fg(Color::Gray),
                    DiffLine::Context => Style::default(),
                }
            };
            if index == state.line {
                style = style.add_modifier(Modifier::REVERSED);
            }
            frame.render_widget(
                Paragraph::new(fit_diff(text, inner_width)).style(style),
                Rect::new(rect.x + 1, y, inner_width, 1),
            );
        }
        let position = if file.lines.is_empty() {
            0
        } else {
            state.line.min(file.lines.len() - 1) + 1
        };
        let footer = notice.map(str::to_owned).unwrap_or_else(|| {
            format!(
                "archivo {}/{} · línea {}/{} · j/k n/p g/G r y · Esc",
                state.file + 1,
                total_files,
                position,
                file.lines.len()
            )
        });
        frame.render_widget(
            Paragraph::new(fit_diff(&footer, inner_width))
                .alignment(Alignment::Center)
                .style(Style::default().fg(Color::Gray)),
            Rect::new(rect.x + 1, footer_y, inner_width, 1),
        );
    } else {
        frame.render_widget(
            Paragraph::new(fit_diff(
                state
                    .view
                    .notes
                    .first()
                    .map_or("(sin archivos)", String::as_str),
                inner_width,
            ))
            .style(Style::default().fg(Color::Gray)),
            Rect::new(rect.x + 1, rect.y + 2, inner_width, 1),
        );
        if rect.height >= 3 {
            frame.render_widget(
                Paragraph::new("Esc/q cierra")
                    .alignment(Alignment::Center)
                    .style(Style::default().fg(Color::Gray)),
                Rect::new(rect.x + 1, footer_y, inner_width, 1),
            );
        }
    }
}

pub(crate) fn fit_diff(text: &str, width: u16) -> String {
    let width = usize::from(width);
    if width == 0 {
        return String::new();
    }
    let flat: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if flat.chars().count() <= width {
        return flat;
    }
    let mut clipped: String = flat.chars().take(width.saturating_sub(1)).collect();
    clipped.push('…');
    clipped
}

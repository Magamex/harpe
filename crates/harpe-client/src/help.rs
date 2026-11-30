//! Bounded help geometry shared by the viewer and the TUI, plus the attached
//! viewer's own F1 table. Pure code: no terminal, daemon or file is touched.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;

use crate::input::is_exit_key;

/// Widest help panel, leaving room for the session behind it.
pub const HELP_MAX_WIDTH: u16 = 64;
/// Border rows included; tables stay shorter than this.
pub const HELP_MAX_LINES: usize = 23;
/// Longest table line before clipping to the panel width.
pub const HELP_MAX_CHARS: usize = 64;

/// Section titles start at column zero; body lines are indented.
pub fn is_heading(line: &str) -> bool {
    !line.starts_with(' ')
}

/// Shortens one line to a panel row without cutting a UTF-8 character or
/// leaving a newline that would spill into the next row.
pub fn fit_line(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let flat: String = text
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    let mut chars = flat.chars();
    let mut line: String = chars.by_ref().take(width - 1).collect();
    if chars.next().is_some() {
        line.push('…');
    }
    line
}

/// Centred panel capped by both the terminal and the table size. A tiny
/// terminal gets a clipped table, never a panel outside the screen.
pub fn help_rect(area: Rect, lines: usize) -> Rect {
    let width = area.width.min(HELP_MAX_WIDTH);
    let wanted = u16::try_from(lines)
        .unwrap_or(u16::MAX)
        .saturating_add(2)
        .min(HELP_MAX_LINES as u16);
    let height = area.height.min(wanted);
    Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    )
}

/// Draws one centred help panel over whatever is already on the frame. Only
/// the fixed table is rendered: no snapshot, session id or file content.
pub fn render_help_panel(frame: &mut Frame, area: Rect, title: &str, lines: &[String]) {
    let rect = help_rect(area, lines.len());
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Cyan))
            .title(title.to_owned()),
        rect,
    );
    let inner_width = rect.width.saturating_sub(2);
    let visible = usize::from(rect.height.saturating_sub(2));
    for (index, line) in lines.iter().take(visible).enumerate() {
        let style = if index == 0 {
            Style::default().fg(Color::Cyan)
        } else if is_heading(line) {
            Style::default().fg(Color::Yellow)
        } else {
            Style::default()
        };
        frame.render_widget(
            Paragraph::new(fit_line(line, usize::from(inner_width))).style(style),
            Rect::new(rect.x + 1, rect.y + 1 + index as u16, inner_width, 1),
        );
    }
}

/// What the viewer does with one key press relative to its help overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewerHelpAction {
    Open,
    Close,
    Pass,
}

/// `F1` toggles; any other press closes an open overlay. The detach chord is
/// reported as `Pass` so the viewer still sees it and closes the session.
pub fn viewer_help_action(key: KeyEvent, open: bool) -> ViewerHelpAction {
    if key.kind == KeyEventKind::Release || is_exit_key(key) {
        return ViewerHelpAction::Pass;
    }
    if open {
        ViewerHelpAction::Close
    } else if key.code == KeyCode::F(1) {
        ViewerHelpAction::Open
    } else {
        ViewerHelpAction::Pass
    }
}

/// Title shown in the viewer overlay.
pub const VIEWER_HELP_TITLE: &str = " Ayuda del visor ";

/// The attached viewer's key table. It describes only what that viewer does;
/// the mux and the sidebar have their own tables.
pub fn viewer_help_lines() -> Vec<String> {
    vec![
        " Ayuda del visor · F1 cierra".to_owned(),
        "Controles".to_owned(),
        " F1            abre o cierra esta ayuda".to_owned(),
        " F2            buscar en scrollback".to_owned(),
        " F3 / Mayús+F3 coincidencia siguiente / anterior".to_owned(),
        " F4            modo copia: v marca · y copia · Esc sale".to_owned(),
        " Ctrl+Shift+Q  desadjunta y deja vivo el PTY".to_owned(),
        " Mayús+RePág   historial local sin pantalla alternativa".to_owned(),
        " Mayús+ReAv    historial local sin pantalla alternativa".to_owned(),
        " rueda         historial local; con ratón del hijo va al PTY".to_owned(),
        " cualquier tecla cierra esta ayuda".to_owned(),
        " el resto      va al proceso hijo".to_owned(),
    ]
}

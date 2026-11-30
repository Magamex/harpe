//! Pure state and bounded text for the mux's shortcut help overlay.
//!
//! No terminal, daemon, file or network is involved. The interactive loop only
//! decides when to open and close it; this module owns the short, fixed table
//! of keys and the geometry that keeps it inside any terminal.

use crossterm::event::{KeyEvent, KeyEventKind};
use ratatui::layout::Rect;

/// Widest help panel. It leaves room for the panes behind it on normal screens
/// and still fits a 64-column terminal.
pub const HELP_MAX_WIDTH: u16 = 64;
/// Border rows included: the table and its footer are shorter than this.
pub const HELP_MAX_LINES: usize = 23;
/// Longest rendered line, before clipping to the panel width.
pub const HELP_MAX_CHARS: usize = 64;

/// Whether the overlay is visible. Everything else about it is derived.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HelpState {
    pub open: bool,
}

/// The only decision the overlay makes about a key press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpAction {
    Close,
    Ignore,
}

impl HelpState {
    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }
}

/// Key releases can arrive after a press and must not close the overlay twice.
pub fn help_action(key: KeyEvent) -> HelpAction {
    if key.kind == KeyEventKind::Release {
        HelpAction::Ignore
    } else {
        HelpAction::Close
    }
}

/// Section titles start at column zero; body lines are indented so a key can
/// never be mistaken for a heading.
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

/// Fixed key table. The prefix comes from the CLI so the help never promises a
/// chord that this run does not accept. No pane id, note, path or hash crosses
/// into the overlay.
pub fn help_lines(prefix: &str) -> Vec<String> {
    vec![
        format!(" Prefijo {prefix} · ? esta ayuda"),
        "Paneles".to_owned(),
        " n · p         panel siguiente / anterior".to_owned(),
        " 0..9          enfocar por índice".to_owned(),
        " Espacio       cambiar de layout".to_owned(),
        "Tabs y workspaces".to_owned(),
        " t · T         tab siguiente / anterior".to_owned(),
        " w · W         workspace siguiente / anterior".to_owned(),
        " c · a · x     crear · agregar · cerrar tab".to_owned(),
        "Vista".to_owned(),
        " /             buscar en scrollback".to_owned(),
        " ] · [         coincidencia siguiente / anterior".to_owned(),
        " v             copia: v marca · y copia · Esc sale".to_owned(),
        " f             perfil del panel: off / anterior".to_owned(),
        " P             prompt compuesto, con y/N".to_owned(),
        " s             guardar layout, con y/N".to_owned(),
        " g             aviso de decisión más antiguo".to_owned(),
        "Salida".to_owned(),
        " d             desadjuntar del mux".to_owned(),
        " q · Esc       salir del mux".to_owned(),
        " Ctrl+Shift+Q  desadjunta · cualquier tecla cierra".to_owned(),
    ]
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

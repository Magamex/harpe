//! Bounded help geometry shared by the viewer and the TUI, plus the attached
//! viewer's own F1 table. Pure code: no terminal, daemon or file is touched.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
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
/// Upper bound for the plain-text dump printed by `harpe keys`.
pub const KEYS_MAX_LINES: usize = 80;
pub const KEYS_MAX_CHARS: usize = 4000;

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

/// Which fixed table `harpe keys` prints. The CLI maps its own value names to
/// these variants; the tables themselves stay in this module so the overlays
/// and the read-only dump cannot drift apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyView {
    Mux,
    Agents,
    Viewer,
}

/// The mux table. The prefix comes from the CLI so it never promises a chord
/// that the running mux would reject. It is flattened and capped first, so a
/// strange prefix cannot inject extra rows into the help or the dump.
pub fn mux_help_lines(prefix: &str) -> Vec<String> {
    vec![
        format!(" Prefijo {} · ? esta ayuda", fit_line(prefix, 24)),
        "Paneles".to_owned(),
        " n · p · 0..9  panel sig/ant · índice".to_owned(),
        " Espacio       cambiar de layout".to_owned(),
        " arrastrar borde  redimensionar (no en tiled)".to_owned(),
        "Tabs y workspaces".to_owned(),
        " t · T         tab sig/ant · m/M mueve · ,/. reordena".to_owned(),
        " w · W         workspace sig/ant · </> mueve · N nuevo".to_owned(),
        " c · a · x     crear/agregar/cerrar · r/R renombra".to_owned(),
        " en picker     / filtra · - excluye · D delega · b · V · L".to_owned(),
        "Vista".to_owned(),
        " / busca · ] · [   coincidencia sig/ant".to_owned(),
        " v             copia: v marca · y copia · Esc sale".to_owned(),
        " f             perfil del panel: off / anterior".to_owned(),
        " P             prompt compuesto, con y/N".to_owned(),
        " s guardar · o reabrir · : paleta".to_owned(),
        " g decisión · h historial · G diff · L ruta:línea".to_owned(),
        " C comparar · i cola · B difundir".to_owned(),
        " e flujo · I bandeja · K capacidades · Y confianza".to_owned(),
        " O salida · X buscar en el tab · Z zoom · H relevo".to_owned(),
        "Salida".to_owned(),
        " d desadjuntar · q · Esc salir".to_owned(),
        " Ctrl+Shift+Q  desadjunta · cualquier tecla cierra".to_owned(),
    ]
}

/// The agent sidebar table, also used by its `?` overlay.
pub fn agents_help_lines() -> Vec<String> {
    vec![
        " Ayuda de agentes · ? cierra".to_owned(),
        "Controles".to_owned(),
        " j / abajo     seleccionar siguiente".to_owned(),
        " k / arriba    seleccionar anterior".to_owned(),
        " Enter / clic  adjuntar la sesión".to_owned(),
        " ?             abrir o cerrar esta ayuda".to_owned(),
        " /             filtra; prefijos con espacio (Y) · - excluye".to_owned(),
        " estado:/flujo:/paso:  filtrar por estado derivado".to_owned(),
        " rev:/a:/d:     evidencia; delegado: si/no".to_owned(),
        " Esc           cerrar; ↑/↓ navegan el filtro".to_owned(),
        " y             copiar el id de la fila al portapapeles".to_owned(),
        " c             copiar el detalle de la fila al portapapeles".to_owned(),
        " q / Esc       salir de la barra lateral".to_owned(),
        " cualquier tecla cierra esta ayuda".to_owned(),
    ]
}

/// The only copy decisions the sidebar makes. Unmodified `y` copies the id and
/// unmodified `c` copies the detail; modifiers, releases and pastes never copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentsCopyAction {
    Id,
    Detail,
    Ignore,
}

/// Maps a press to a sidebar clipboard action. The caller owns the selection
/// and the actual clipboard handoff, so this remains a pure, testable table.
pub fn agents_copy_action(key: KeyEvent) -> AgentsCopyAction {
    if key.kind == KeyEventKind::Release {
        return AgentsCopyAction::Ignore;
    }
    let modified = key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
    match key.code {
        KeyCode::Char('y' | 'Y') if !modified => AgentsCopyAction::Id,
        KeyCode::Char('c' | 'C') if !modified => AgentsCopyAction::Detail,
        _ => AgentsCopyAction::Ignore,
    }
}

/// Bounds for a clipboard handoff from the sidebar. Long commands and details
/// are trimmed on character boundaries so a copied line cannot flood the
/// clipboard or hide the id at the front.
pub const AGENTS_ROW_CLIPBOARD_MAX_CHARS: usize = 512;

/// Bounds a clipboard payload without inventing content. Line breaks are kept
/// when the caller is copying a detail pane; other control characters and
/// escape sequences never cross into the clipboard.
pub fn agents_row_clipboard(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if out.chars().count() >= AGENTS_ROW_CLIPBOARD_MAX_CHARS {
            break;
        }
        if ch == '\u{1b}' || (ch.is_control() && ch != '\n' && ch != '\r') {
            continue;
        }
        out.push(ch);
    }
    out
}

/// The only decisions the sidebar's filter bar makes about a key press. The
/// caller owns the rows and the selection; this table stays pure and is shared
/// by the help overlay and `harpe keys`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentsFilterAction {
    Open,
    Close,
    Input(char),
    Backspace,
    Move(isize),
    Attach,
    Ignore,
}

/// `/` opens a fresh filter. While it is open every char is typed into the
/// query (including `q`, `j` and `k`), only the arrow keys walk the visible
/// rows, `Enter` attaches and `Esc` cancels without changing which row is
/// selected. Modified keys and releases are ignored so terminal shortcuts keep
/// their meaning.
pub fn agents_filter_action(key: KeyEvent, open: bool) -> AgentsFilterAction {
    if key.kind == KeyEventKind::Release {
        return AgentsFilterAction::Ignore;
    }
    let modified = key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
    if modified {
        return AgentsFilterAction::Ignore;
    }
    if !open {
        return if key.code == KeyCode::Char('/') {
            AgentsFilterAction::Open
        } else {
            AgentsFilterAction::Ignore
        };
    }
    match key.code {
        KeyCode::Esc => AgentsFilterAction::Close,
        KeyCode::Enter => AgentsFilterAction::Attach,
        KeyCode::Backspace => AgentsFilterAction::Backspace,
        KeyCode::Up => AgentsFilterAction::Move(-1),
        KeyCode::Down => AgentsFilterAction::Move(1),
        KeyCode::Char(ch) if !ch.is_control() => AgentsFilterAction::Input(ch),
        _ => AgentsFilterAction::Ignore,
    }
}

/// Concatenates the requested tables with short section names. No session id,
/// note, path, hash or file content is read: the input is only a prefix.
pub fn keys_lines(views: &[KeyView], prefix: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for view in views {
        match view {
            KeyView::Mux => {
                lines.push("mux".to_owned());
                lines.extend(mux_help_lines(prefix));
            }
            KeyView::Agents => {
                lines.push("agentes".to_owned());
                lines.extend(agents_help_lines());
            }
            KeyView::Viewer => {
                lines.push("visor".to_owned());
                lines.extend(viewer_help_lines());
            }
        }
    }
    lines.truncate(KEYS_MAX_LINES);
    lines
}

/// Plain text for `harpe keys`, with one trailing newline and a hard cap that
/// respects character boundaries.
pub fn keys_text(views: &[KeyView], prefix: &str) -> String {
    let mut text = keys_lines(views, prefix).join("\n");
    if text.chars().count() > KEYS_MAX_CHARS {
        text = text
            .chars()
            .take(KEYS_MAX_CHARS.saturating_sub(1))
            .collect();
        text.push('…');
    }
    text.push('\n');
    text
}

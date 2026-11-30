//! Pure state and bounded text for the mux's shortcut help overlay.
//!
//! No terminal, daemon, file or network is involved. The interactive loop only
//! decides when to open and close it; this module owns the short, fixed table
//! of keys and the geometry that keeps it inside any terminal.

use crossterm::event::{KeyEvent, KeyEventKind};

pub use harpe_client::help::{
    fit_line, help_rect, is_heading, render_help_panel, HELP_MAX_CHARS, HELP_MAX_LINES,
    HELP_MAX_WIDTH,
};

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

/// Agent sidebar keys. `?` toggles the overlay; everything else is described
/// here without reading session ids, notes or file contents.
pub fn agents_help_lines() -> Vec<String> {
    vec![
        " Ayuda de agentes · ? cierra".to_owned(),
        "Controles".to_owned(),
        " j / abajo     seleccionar siguiente".to_owned(),
        " k / arriba    seleccionar anterior".to_owned(),
        " Enter / clic  adjuntar la sesión".to_owned(),
        " ?             abrir o cerrar esta ayuda".to_owned(),
        " q / Esc       salir de la barra lateral".to_owned(),
        " cualquier tecla cierra esta ayuda".to_owned(),
    ]
}

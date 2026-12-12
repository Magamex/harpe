//! Action palette: a discoverable list of existing mux actions.
//!
//! It never adds behaviour: each row carries the same `MuxAction` the regular
//! prefix key produces, and the mux dispatches it through the same match.

use crate::mux::MuxAction;

pub const MAX_VISIBLE: usize = 12;

pub struct Entry {
    pub action: MuxAction,
    pub name: &'static str,
    pub shortcut: &'static str,
    pub group: &'static str,
    pub description: &'static str,
}

static ENTRIES: &[Entry] = &[
    Entry {
        action: MuxAction::FocusNext,
        name: "panel siguiente",
        shortcut: "n",
        group: "Panel",
        description: "Enfocar el panel siguiente del tab.",
    },
    Entry {
        action: MuxAction::FocusPrev,
        name: "panel anterior",
        shortcut: "p",
        group: "Panel",
        description: "Enfocar el panel anterior del tab.",
    },
    Entry {
        action: MuxAction::CycleLayout,
        name: "cambiar layout",
        shortcut: "Espacio",
        group: "Panel",
        description: "Pasar al siguiente layout del tab.",
    },
    Entry {
        action: MuxAction::Zoom,
        name: "zoom del panel",
        shortcut: "Z",
        group: "Panel",
        description: "Ampliar o restaurar el panel enfocado.",
    },
    Entry {
        action: MuxAction::Diff,
        name: "ver diff",
        shortcut: "G",
        group: "Vista",
        description: "Abrir el diff de sólo lectura del panel.",
    },
    Entry {
        action: MuxAction::Compare,
        name: "comparar fan",
        shortcut: "C",
        group: "Vista",
        description: "Comparar los paneles del fan activo.",
    },
    Entry {
        action: MuxAction::Output,
        name: "filtrar salida",
        shortcut: "O",
        group: "Vista",
        description: "Filtrar la salida del panel enfocado.",
    },
    Entry {
        action: MuxAction::CrossSearch,
        name: "buscar en el tab",
        shortcut: "X",
        group: "Vista",
        description: "Buscar una cadena en todos los paneles del tab.",
    },
    Entry {
        action: MuxAction::Capabilities,
        name: "capacidades del panel",
        shortcut: "K",
        group: "Vista",
        description: "Ver agente, estado y convenciones del panel.",
    },
    Entry {
        action: MuxAction::TrustLevel,
        name: "nivel de confianza",
        shortcut: "Y",
        group: "Vista",
        description: "Cambiar el nivel de entrada del panel delegado.",
    },
    Entry {
        action: MuxAction::Queue,
        name: "encolar mensaje",
        shortcut: "i",
        group: "Vista",
        description: "Encolar un mensaje para el panel enfocado.",
    },
    Entry {
        action: MuxAction::Broadcast,
        name: "difundir al fan",
        shortcut: "B",
        group: "Vista",
        description: "Encolar el mismo mensaje en todos los paneles del fan.",
    },
    Entry {
        action: MuxAction::Inbox,
        name: "bandeja de pendientes",
        shortcut: "I",
        group: "Vista",
        description: "Ver paneles con permiso, error, cola o cierre.",
    },
    Entry {
        action: MuxAction::ComposePrompt,
        name: "prompt compuesto",
        shortcut: "P",
        group: "Vista",
        description: "Componer el prompt de relevo con confirmación.",
    },
    Entry {
        action: MuxAction::History,
        name: "historial de avisos",
        shortcut: "h",
        group: "Vista",
        description: "Abrir el historial acotado de avisos.",
    },
    Entry {
        action: MuxAction::ShowHelp,
        name: "ayuda",
        shortcut: "?",
        group: "Vista",
        description: "Mostrar la tabla de atajos.",
    },
    Entry {
        action: MuxAction::NextTab,
        name: "tab siguiente",
        shortcut: "t",
        group: "Tabs",
        description: "Pasar al tab siguiente del workspace.",
    },
    Entry {
        action: MuxAction::PrevTab,
        name: "tab anterior",
        shortcut: "T",
        group: "Tabs",
        description: "Pasar al tab anterior del workspace.",
    },
    Entry {
        action: MuxAction::NewTab,
        name: "crear tab",
        shortcut: "c",
        group: "Tabs",
        description: "Crear un tab desde el picker.",
    },
    Entry {
        action: MuxAction::AddToTab,
        name: "agregar al tab",
        shortcut: "a",
        group: "Tabs",
        description: "Agregar sesiones al tab activo.",
    },
    Entry {
        action: MuxAction::CloseTab,
        name: "cerrar tab",
        shortcut: "x",
        group: "Tabs",
        description: "Cerrar el tab sin cerrar sus sesiones.",
    },
    Entry {
        action: MuxAction::RenameTab,
        name: "renombrar tab",
        shortcut: "r",
        group: "Tabs",
        description: "Cambiar el nombre del tab activo.",
    },
    Entry {
        action: MuxAction::MoveToNextTab,
        name: "mover panel al tab siguiente",
        shortcut: "m",
        group: "Tabs",
        description: "Mover el panel enfocado al tab siguiente.",
    },
    Entry {
        action: MuxAction::NextWorkspace,
        name: "workspace siguiente",
        shortcut: "w",
        group: "Workspaces",
        description: "Pasar al workspace siguiente.",
    },
    Entry {
        action: MuxAction::PrevWorkspace,
        name: "workspace anterior",
        shortcut: "W",
        group: "Workspaces",
        description: "Pasar al workspace anterior.",
    },
    Entry {
        action: MuxAction::NewWorkspaceWithPanel,
        name: "nuevo workspace",
        shortcut: "N",
        group: "Workspaces",
        description: "Crear un workspace con el panel enfocado.",
    },
    Entry {
        action: MuxAction::RenameWorkspace,
        name: "renombrar workspace",
        shortcut: "R",
        group: "Workspaces",
        description: "Cambiar el nombre del workspace activo.",
    },
    Entry {
        action: MuxAction::SaveLayout,
        name: "guardar layout",
        shortcut: "s",
        group: "Sesión",
        description: "Guardar el layout local con confirmación.",
    },
    Entry {
        action: MuxAction::Reopen,
        name: "reabrir sesión",
        shortcut: "o",
        group: "Sesión",
        description: "Abrir en un tab nuevo una sesión guardada.",
    },
    Entry {
        action: MuxAction::Flow,
        name: "flujo: siguiente paso",
        shortcut: "e",
        group: "Trabajo",
        description: "Ver el paso válido por panel del tab.",
    },
];

pub fn entries() -> &'static [Entry] {
    ENTRIES
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Palette {
    pub query: String,
    pub cursor: usize,
}

impl Palette {
    pub fn new() -> Self {
        Self::default()
    }

    fn matches(&self) -> Vec<&'static Entry> {
        let needle = self.query.to_lowercase();
        ENTRIES
            .iter()
            .filter(|entry| {
                needle.is_empty()
                    || entry.name.to_lowercase().contains(&needle)
                    || entry.description.to_lowercase().contains(&needle)
                    || entry.shortcut.to_lowercase().contains(&needle)
            })
            .collect()
    }

    /// First 12 matches in registry (group) order.
    pub fn visible(&self) -> Vec<&'static Entry> {
        let mut found = self.matches();
        found.truncate(MAX_VISIBLE);
        found
    }

    pub fn total(&self) -> usize {
        self.matches().len()
    }

    pub fn clamp(&mut self) {
        let len = self.visible().len();
        self.cursor = self.cursor.min(len.saturating_sub(1));
    }

    pub fn move_by(&mut self, delta: isize) {
        let len = self.visible().len();
        if len == 0 {
            self.cursor = 0;
            return;
        }
        let current = self.cursor.min(len - 1) as isize;
        self.cursor = (current + delta).clamp(0, len as isize - 1) as usize;
    }

    /// Selected action. The caller closes the palette before dispatching it.
    pub fn accept(&self) -> Option<MuxAction> {
        self.visible().get(self.cursor).map(|entry| entry.action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry_has_no_duplicates_or_empty_fields() {
        let mut actions: Vec<MuxAction> = Vec::new();
        let mut shortcuts = std::collections::HashSet::new();
        for entry in entries() {
            assert!(!actions.contains(&entry.action), "{:?}", entry.action);
            actions.push(entry.action);
            assert!(shortcuts.insert(entry.shortcut), "{}", entry.shortcut);
            assert!(!entry.name.is_empty());
            assert!(!entry.shortcut.is_empty());
            assert!(!entry.group.is_empty());
            assert!(!entry.description.is_empty());
        }
        assert!(entries().len() >= 25);
    }

    #[test]
    fn filtering_is_substring_case_insensitive_over_name_description_and_shortcut() {
        let mut palette = Palette::new();
        palette.query = "diff".to_owned();
        assert_eq!(palette.visible()[0].action, MuxAction::Diff);
        palette.query = "GUARDAR".to_owned();
        assert_eq!(palette.visible()[0].action, MuxAction::SaveLayout);
        palette.query = "G".to_owned();
        assert!(palette
            .visible()
            .iter()
            .any(|entry| entry.action == MuxAction::Diff));
    }

    #[test]
    fn an_empty_query_lists_everything_and_a_miss_lists_nothing() {
        let mut palette = Palette::new();
        assert_eq!(palette.visible().len(), MAX_VISIBLE);
        assert!(palette.total() > MAX_VISIBLE);
        palette.query = "zzzz".to_owned();
        assert!(palette.visible().is_empty());
        assert_eq!(palette.accept(), None);
    }

    #[test]
    fn accept_returns_the_cursor_action_and_an_empty_list_does_not() {
        let mut palette = Palette::new();
        palette.cursor = 0;
        assert_eq!(palette.accept(), Some(entries()[0].action));
        palette.move_by(2);
        assert_eq!(palette.cursor, 2);
        palette.query = "sin coincidencia".to_owned();
        palette.clamp();
        assert_eq!(palette.cursor, 0);
        assert_eq!(palette.accept(), None);
    }

    #[test]
    fn the_visible_list_is_capped_and_move_by_stays_in_range() {
        let mut palette = Palette::new();
        assert_eq!(palette.visible().len(), MAX_VISIBLE);
        palette.move_by(100);
        assert_eq!(palette.cursor, MAX_VISIBLE - 1);
        palette.move_by(-100);
        assert_eq!(palette.cursor, 0);
        palette.query = "a".to_owned();
        palette.move_by(1);
        assert!(palette.cursor < palette.visible().len());
    }
}

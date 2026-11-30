//! The renderer paints frozen search matches without touching the child text,
//! and a change of selection forces one frame even when the PTY is idle.

use harpe_client::render::{RenderStats, Renderer};
use harpe_client::search::{highlight_rows, SearchState};
use harpe_emulator::{Emulator, SearchMatch};
use ratatui::backend::TestBackend;
use ratatui::style::Modifier;

fn search(index: usize) -> SearchState {
    let mut state = SearchState {
        query: "ABC".to_owned(),
        open: true,
        ..Default::default()
    };
    state.set_matches(vec![
        SearchMatch { line: 0, column: 0 },
        SearchMatch { line: 0, column: 4 },
    ]);
    state.index = index;
    state
}

#[test]
fn el_resaltado_se_dibuja_y_cambia_con_la_selección() {
    let mut emulator = Emulator::new(12, 3, 12);
    emulator.process(b"ABC ABC").unwrap();
    let snapshot = emulator.snapshot();
    let mut renderer = Renderer::new(TestBackend::new(12, 3), 10_000).unwrap();
    let mut stats = RenderStats::default();

    let first = search(0);
    let marks = highlight_rows(&first, 0, 3, 12, (0, 0));
    assert!(renderer
        .draw_if_changed_with_search(&snapshot, &mut stats, Some("/ABC  ?1/2"), &marks,)
        .unwrap());
    assert_eq!(renderer.buffer()[(0, 0)].symbol(), "A");
    assert!(renderer.buffer()[(2, 0)]
        .modifier
        .contains(Modifier::REVERSED));
    assert!(renderer.buffer()[(6, 0)]
        .modifier
        .contains(Modifier::UNDERLINED));

    let second = search(1);
    let marks = highlight_rows(&second, 0, 3, 12, (0, 0));
    assert!(renderer
        .draw_if_changed_with_search(&snapshot, &mut stats, Some("/ABC  ?2/2"), &marks,)
        .unwrap());
    assert!(renderer.buffer()[(2, 0)]
        .modifier
        .contains(Modifier::UNDERLINED));
    assert!(renderer.buffer()[(6, 0)]
        .modifier
        .contains(Modifier::REVERSED));
}

#[test]
fn cerrar_la_búsqueda_quita_el_resalto_y_deja_la_cache_en_reposo() {
    let mut emulator = Emulator::new(12, 3, 12);
    emulator.process(b"ABC ABC").unwrap();
    let snapshot = emulator.snapshot();
    let mut renderer = Renderer::new(TestBackend::new(12, 3), 10_000).unwrap();
    let mut stats = RenderStats::default();
    let marks = highlight_rows(&search(0), 0, 3, 12, (0, 0));

    renderer
        .draw_if_changed_with_search(&snapshot, &mut stats, Some("/ABC  ?1/2"), &marks)
        .unwrap();
    assert!(renderer
        .draw_if_changed_with_search(&snapshot, &mut stats, None, &Default::default())
        .unwrap());
    assert!(!renderer.buffer()[(2, 0)]
        .modifier
        .contains(Modifier::REVERSED));
    assert!(!renderer.buffer()[(6, 0)]
        .modifier
        .contains(Modifier::UNDERLINED));

    let skipped = stats.frames_skipped_unchanged;
    assert!(!renderer
        .draw_if_changed_with_search(&snapshot, &mut stats, None, &Default::default())
        .unwrap());
    assert_eq!(stats.frames_skipped_unchanged, skipped + 1);
}

//! Contracts for search highlights: they come from the frozen match list, map
//! to viewport cells, clip to the pane and mark only the selected match.

use harpe_client::search::{highlight_rows, SearchState};
use harpe_emulator::SearchMatch;

fn state(query: &str, matches: &[(i32, usize)], index: usize) -> SearchState {
    let mut search = SearchState {
        query: query.to_owned(),
        open: true,
        ..Default::default()
    };
    search.set_matches(
        matches
            .iter()
            .map(|&(line, column)| SearchMatch { line, column })
            .collect(),
    );
    search.index = index.min(matches.len().saturating_sub(1));
    search
}

#[test]
fn todas_las_coincidencias_se_pintan_y_sólo_la_actual_se_marca() {
    let search = state("ab", &[(0, 1), (1, 3)], 0);
    let marks = highlight_rows(&search, 0, 3, 10, (0, 0));
    assert_eq!(marks.matches, vec![(0, 1, 2), (1, 3, 4)]);
    assert_eq!(marks.current, vec![(0, 1, 2)]);

    let search = state("ab", &[(0, 1), (1, 3)], 1);
    let marks = highlight_rows(&search, 0, 3, 10, (0, 0));
    assert_eq!(marks.current, vec![(1, 3, 4)]);
}

#[test]
fn scrollback_y_scroll_horizontal_recortan_celdas() {
    let search = state("xy", &[(-1, 2), (2, 0)], 0);
    let marks = highlight_rows(&search, 1, 3, 10, (0, 0));
    // Line -1 enters at row 0; line 2 falls below a three-row viewport.
    assert_eq!(marks.matches, vec![(0, 2, 3)]);
    assert_eq!(marks.current, vec![(0, 2, 3)]);

    let search = state("xy", &[(0, 5)], 0);
    let marks = highlight_rows(&search, 0, 3, 10, (4, 0));
    assert_eq!(marks.matches, vec![(0, 1, 2)]);
    // The second character of the hit is still visible.
    let marks = highlight_rows(&search, 0, 3, 10, (6, 0));
    assert_eq!(marks.matches, vec![(0, 0, 0)]);
    let marks = highlight_rows(&search, 0, 3, 10, (7, 0));
    assert!(marks.matches.is_empty());
}

#[test]
fn una_coincidencia_envuelta_cruza_filas() {
    let search = state("abcd", &[(0, 3)], 0);
    let marks = highlight_rows(&search, 0, 3, 4, (0, 0));
    assert_eq!(marks.matches, vec![(0, 3, 3), (1, 0, 2)]);
    assert_eq!(marks.current, vec![(0, 3, 3), (1, 0, 2)]);
}

#[test]
fn cerrar_o_quitar_el_query_no_deja_resaltos() {
    let mut search = state("ab", &[(0, 0)], 0);
    search.close();
    assert!(highlight_rows(&search, 0, 3, 10, (0, 0)).matches.is_empty());

    search.open();
    search.query.clear();
    assert!(highlight_rows(&search, 0, 3, 10, (0, 0)).matches.is_empty());

    search.query = "ab".to_owned();
    assert!(highlight_rows(&search, 0, 0, 10, (0, 0)).matches.is_empty());
    assert!(highlight_rows(&search, 0, 3, 0, (0, 0)).matches.is_empty());
}

#[test]
fn los_resaltos_siguen_a_la_lista_congelada_no_a_nueva_salida() {
    let mut search = state("ab", &[(0, 0), (1, 0)], 0);
    assert_eq!(highlight_rows(&search, 0, 3, 10, (0, 0)).matches.len(), 2);
    // New child output does not move the frozen match list; navigation only
    // changes which cell is marked.
    search.next_match();
    let marks = highlight_rows(&search, 0, 3, 10, (0, 0));
    assert_eq!(marks.matches.len(), 2);
    assert_eq!(marks.current, vec![(1, 0, 1)]);
    search.prev_match();
    assert_eq!(
        highlight_rows(&search, 0, 3, 10, (0, 0)).current,
        vec![(0, 0, 1)]
    );
}

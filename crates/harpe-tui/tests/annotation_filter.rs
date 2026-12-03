//! Annotation-list filtering: pure matches and the rendered list/header/footer.

use std::path::PathBuf;

use harpe_tui::diff::{DiffFile, DiffLine, DiffRow, DiffView, Status};
use harpe_tui::diff_annotations::{filter_annotations, Annotations, Slot};
use harpe_tui::diff_overlay::{self, DiffState, DiffUi};
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;

fn file() -> DiffFile {
    DiffFile {
        path: "src/a.rs".to_owned(),
        status: Status::Modified,
        added: 1,
        removed: 1,
        lines: vec![
            row(DiffLine::Add, "+uno", Some(42)),
            row(DiffLine::Del, "-dos", Some(7)),
            row(DiffLine::Context, " tres", Some(9)),
        ],
    }
}

fn row(kind: DiffLine, text: &str, line: Option<u32>) -> DiffRow {
    DiffRow {
        kind,
        text: text.to_owned(),
        line,
    }
}

fn notes() -> Annotations {
    let file = file();
    let dir = PathBuf::from("C:/repo");
    let mut notes = Annotations::default();
    for (index, (kind, text, line, note)) in [
        (DiffLine::Add, "+uno", 42, "primera"),
        (DiffLine::Del, "-dos", 7, "del cuidado"),
        (DiffLine::Context, " tres", 9, "tercera"),
    ]
    .iter()
    .enumerate()
    {
        notes
            .put(
                Slot {
                    dir: dir.clone(),
                    path: file.path.clone(),
                    kind: *kind,
                    text: (*text).to_owned(),
                    occurrence: 1,
                    index,
                    file_line: Some(*line),
                },
                note,
            )
            .unwrap();
    }
    notes
}

fn flat(terminal: &Terminal<TestBackend>) -> String {
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            out.push_str(buffer[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

fn draw(annotations: &Annotations, filter: &str, editing: bool) -> String {
    let state = DiffState {
        view: DiffView {
            dir: PathBuf::from("C:/repo"),
            files: vec![file()],
            notes: Vec::new(),
            truncated: false,
        },
        file: 0,
        line: 0,
    };
    let ui = DiffUi {
        annotations,
        editor: None,
        list: true,
        cursor: 0,
        filter,
        editing_filter: editing,
    };
    let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
    terminal
        .draw(|frame| {
            diff_overlay::render(
                frame,
                Rect::new(0, 0, 80, 20),
                " diff: C:/repo ",
                &state,
                None,
                &ui,
            )
        })
        .unwrap();
    flat(&terminal)
}

#[test]
fn filtering_matches_path_note_kind_and_line_case_insensitively() {
    let notes = notes();
    let all = notes.of_dir(&PathBuf::from("C:/repo"));
    assert_eq!(filter_annotations(&all, "A.RS").len(), 3);
    assert_eq!(filter_annotations(&all, "primera").len(), 1);
    assert_eq!(filter_annotations(&all, "DEL").len(), 1);
    assert_eq!(filter_annotations(&all, "context").len(), 1);
    assert_eq!(filter_annotations(&all, "42").len(), 1);
    assert!(filter_annotations(&all, "C:/REPO").is_empty());
}

#[test]
fn an_empty_filter_keeps_everything_and_a_miss_keeps_order() {
    let notes = notes();
    let all = notes.of_dir(&PathBuf::from("C:/repo"));
    assert_eq!(filter_annotations(&all, "").len(), 3);
    assert!(filter_annotations(&all, "zzz").is_empty());
}

#[test]
fn the_rendered_list_shows_only_matches_and_the_count() {
    let text = draw(&notes(), "del", false);
    assert!(text.contains("anotaciones · 1/3 · filtro: del"), "{text}");
    assert!(text.contains("del cuidado"), "{text}");
    assert!(!text.contains("primera"), "{text}");
}

#[test]
fn editing_shows_the_filter_footer() {
    let text = draw(&notes(), "del", true);
    assert!(
        text.contains("filtro: del · Enter aplica · Esc limpia"),
        "{text}"
    );
}

#[test]
fn no_matches_show_sin_coincidencias_without_closing() {
    let text = draw(&notes(), "zzz", false);
    assert!(text.contains("anotaciones · 0/3 · filtro: zzz"), "{text}");
    assert!(text.contains("sin coincidencias"), "{text}");
}

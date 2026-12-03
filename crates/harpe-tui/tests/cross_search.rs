//! Cross-panel search contracts over real emulators fed by bytes.

use harpe_emulator::Emulator;
use harpe_tui::cross_search::{collect, display_line, jump, Hit, PANEL_GONE};

fn emu(lines: &[&str]) -> Emulator {
    let mut emu = Emulator::new(80, 8, 10_000);
    for line in lines {
        emu.process(format!("{line}\r\n").as_bytes()).unwrap();
    }
    emu
}

#[test]
fn a_hit_points_at_its_panel_and_scroll_stays_coherent() {
    let mut first = emu(&[]);
    for index in 0..200 {
        first
            .process(format!("panel uno {index}\r\n").as_bytes())
            .unwrap();
    }
    first.process(b"aguja aqui\r\n").unwrap();
    let second = emu(&["panel dos sin nada"]);
    let report = collect(
        &[("fan1".to_owned(), &first), ("fan2".to_owned(), &second)],
        "aguja",
        200,
    );
    assert_eq!(report.total, 1);
    let hit = &report.hits[0];
    assert_eq!(hit.panel, 0);
    assert_eq!(hit.label, "fan1");

    first.scroll_to_line(hit.line);
    let snapshot = first.snapshot();
    assert!(snapshot.scrollback.display_offset > 0);
    assert!(snapshot.scrollback.display_offset <= snapshot.scrollback.total_lines);
    assert!(!snapshot.scrollback.at_bottom());
    assert_eq!(
        display_line(hit.line, snapshot.scrollback.total_lines),
        (hit.line + snapshot.scrollback.total_lines as i32 + 1) as usize
    );
}

#[test]
fn scrolling_to_an_ancient_line_clamps_without_panicking() {
    let mut emu = emu(&["uno", "dos", "tres"]);
    emu.scroll_to_line(i32::MIN);
    let snapshot = emu.snapshot();
    assert!(snapshot.scrollback.display_offset <= snapshot.scrollback.total_lines);
    emu.scroll_to_line(0);
    let snapshot = emu.snapshot();
    assert_eq!(snapshot.scrollback.display_offset, 0);
}

#[test]
fn a_panel_without_pane_does_not_contribute_and_jump_warns() {
    let first = emu(&["aguja"]);
    let second = emu(&["otra aguja"]);
    let report = collect(&[("fan1".to_owned(), &first)], "aguja", 200);
    assert_eq!(report.per_panel, vec![1]);
    assert_eq!(report.total, 1);
    assert_eq!(report.hits[0].panel, 0);
    assert_eq!(jump(&report, 0, &[true]).map(|hit| hit.panel), Ok(0));
    assert_eq!(jump(&report, 0, &[false]), Err(PANEL_GONE));
    assert_eq!(PANEL_GONE, "ese panel ya no está");

    // The omitted second emulator was never part of the report.
    let both = collect(
        &[("fan1".to_owned(), &first), ("fan2".to_owned(), &second)],
        "aguja",
        200,
    );
    assert_eq!(both.total, 2);
    assert!(both.hits.iter().all(|hit: &Hit| hit.panel < 2));
}

#[test]
fn refreshing_after_more_bytes_adds_hits_and_keeps_order() {
    let mut first = emu(&["aguja uno"]);
    let mut second = emu(&["sin nada"]);
    let before = collect(
        &[("fan1".to_owned(), &first), ("fan2".to_owned(), &second)],
        "aguja",
        200,
    );
    assert_eq!(before.per_panel, vec![1, 0]);

    first.process(b"aguja dos\r\n").unwrap();
    second.process(b"aguja tres\r\n").unwrap();
    let after = collect(
        &[("fan1".to_owned(), &first), ("fan2".to_owned(), &second)],
        "aguja",
        200,
    );
    assert_eq!(after.per_panel, vec![2, 1]);
    assert_eq!(after.total, 3);
    let labels: Vec<&str> = after.hits.iter().map(|hit| hit.label.as_str()).collect();
    assert_eq!(labels, vec!["fan1", "fan1", "fan2"]);
}

//! Pure layout ratio contracts: weighted sizes, fallbacks and coverage.

use harpe_tui::layout::{compute_layout, compute_layout_with, LayoutMode, Split};
use ratatui::layout::Rect;

fn body(width: u16, height: u16) -> Rect {
    Rect::new(0, 1, width, height)
}

fn split(mode: LayoutMode, widths: &[u16], heights: &[u16]) -> Split {
    Split {
        mode,
        widths: widths.to_vec(),
        heights: heights.to_vec(),
    }
}

fn widths(rects: &[Rect]) -> Vec<u16> {
    rects.iter().map(|rect| rect.width).collect()
}

#[test]
fn none_matches_todays_geometry_for_every_mode_and_count() {
    for mode in LayoutMode::ALL {
        for count in 1..=5 {
            let area = body(118, 40);
            assert_eq!(
                compute_layout_with(mode, area, count, None),
                compute_layout(mode, area, count),
                "{mode:?} {count}"
            );
        }
    }
}

#[test]
fn even_horizontal_uses_weights() {
    let area = body(120, 40);
    let rects = compute_layout_with(
        LayoutMode::EvenHorizontal,
        area,
        2,
        Some(&split(LayoutMode::EvenHorizontal, &[3, 1], &[])),
    );
    assert_eq!(widths(&rects), vec![90, 30]);
}

#[test]
fn remainder_goes_to_the_first_slots() {
    let area = body(100, 20);
    let rects = compute_layout_with(
        LayoutMode::EvenHorizontal,
        area,
        3,
        Some(&split(LayoutMode::EvenHorizontal, &[1, 1, 1], &[])),
    );
    assert_eq!(widths(&rects), vec![34, 33, 33]);
}

#[test]
fn main_horizontal_uses_the_pair_and_keeps_even_rows() {
    let area = body(120, 40);
    let rects = compute_layout_with(
        LayoutMode::MainHorizontal,
        area,
        3,
        Some(&split(LayoutMode::MainHorizontal, &[1, 2], &[])),
    );
    assert_eq!(rects[0], Rect::new(0, 1, 40, 40));
    assert_eq!(rects[1], Rect::new(40, 1, 80, 20));
    assert_eq!(rects[2], Rect::new(40, 21, 80, 20));
}

#[test]
fn main_vertical_uses_the_pair_exactly() {
    let area = body(80, 40);
    let rects = compute_layout_with(
        LayoutMode::MainVertical,
        area,
        3,
        Some(&split(LayoutMode::MainVertical, &[], &[2, 1])),
    );
    assert_eq!(rects[0], Rect::new(0, 1, 80, 27));
    assert_eq!(rects[1], Rect::new(0, 28, 40, 13));
    assert_eq!(rects[2], Rect::new(40, 28, 40, 13));
}

#[test]
fn wrong_mode_or_length_falls_back_to_todays_geometry() {
    let area = body(120, 40);
    for split in [
        split(LayoutMode::EvenVertical, &[1, 1], &[]),
        split(LayoutMode::EvenHorizontal, &[1, 1, 1], &[]),
        split(LayoutMode::MainHorizontal, &[1], &[]),
        split(LayoutMode::EvenHorizontal, &[1, 1], &[1, 1]),
    ] {
        assert_eq!(
            compute_layout_with(LayoutMode::EvenHorizontal, area, 2, Some(&split)),
            compute_layout(LayoutMode::EvenHorizontal, area, 2)
        );
    }
}

#[test]
fn zero_weights_or_zero_sizes_fall_back() {
    let area = body(120, 40);
    for weights in [[0, 1], [1, 0], [0, 0]] {
        let split = split(LayoutMode::EvenHorizontal, &weights, &[]);
        assert_eq!(
            compute_layout_with(LayoutMode::EvenHorizontal, area, 2, Some(&split)),
            compute_layout(LayoutMode::EvenHorizontal, area, 2)
        );
    }
    let tiny = body(1, 40);
    let split = split(LayoutMode::EvenHorizontal, &[1, 1], &[]);
    assert_eq!(
        compute_layout_with(LayoutMode::EvenHorizontal, tiny, 2, Some(&split)),
        compute_layout(LayoutMode::EvenHorizontal, tiny, 2)
    );
}

#[test]
fn tiled_never_uses_a_split() {
    let area = body(120, 40);
    let split = split(LayoutMode::Tiled, &[1, 1], &[1, 1]);
    assert_eq!(
        compute_layout_with(LayoutMode::Tiled, area, 4, Some(&split)),
        compute_layout(LayoutMode::Tiled, area, 4)
    );
}

#[test]
fn areas_never_overlap_and_cover_the_body() {
    let area = body(118, 40);
    let cases = [
        (
            LayoutMode::EvenHorizontal,
            3,
            split(LayoutMode::EvenHorizontal, &[3, 2, 1], &[]),
        ),
        (
            LayoutMode::EvenVertical,
            3,
            split(LayoutMode::EvenVertical, &[], &[1, 2, 1]),
        ),
        (
            LayoutMode::MainHorizontal,
            3,
            split(LayoutMode::MainHorizontal, &[1, 2], &[]),
        ),
        (
            LayoutMode::MainVertical,
            3,
            split(LayoutMode::MainVertical, &[], &[2, 1]),
        ),
        (LayoutMode::Tiled, 4, split(LayoutMode::Tiled, &[1], &[1])),
    ];
    for (mode, count, split) in cases {
        let rects = compute_layout_with(mode, area, count, Some(&split));
        assert_eq!(rects.len(), count);
        let total: u32 = rects
            .iter()
            .map(|rect| u32::from(rect.width) * u32::from(rect.height))
            .sum();
        assert_eq!(
            total,
            u32::from(area.width) * u32::from(area.height),
            "{mode:?}"
        );
        for (index, left) in rects.iter().enumerate() {
            for right in rects.iter().skip(index + 1) {
                let overlap_x = left.x < right.x + right.width && right.x < left.x + left.width;
                let overlap_y = left.y < right.y + right.height && right.y < left.y + left.height;
                assert!(!(overlap_x && overlap_y), "{mode:?}: {left:?} {right:?}");
            }
        }
    }
}

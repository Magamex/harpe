//! Pure contracts for divider hit-testing and pair resizing.

use harpe_tui::layout::{
    compute_layout, compute_layout_with, divider_at, divider_at_with, resize_pair,
    visible_rects_with, DividerAxis, LayoutMode, Split, MIN_PTY_COLS, MIN_PTY_ROWS,
};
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

#[test]
fn even_horizontal_exposes_every_internal_boundary_in_two_cells() {
    let body = body(120, 40);
    let rects = compute_layout(LayoutMode::EvenHorizontal, body, 3);
    for (index, rect) in rects.iter().enumerate().take(2) {
        let boundary = rect.right();
        for x in [boundary - 1, boundary] {
            let divider =
                divider_at(LayoutMode::EvenHorizontal, body, 3, (x, 7)).expect("internal divider");
            assert_eq!(divider.axis, DividerAxis::X);
            assert_eq!(divider.index, index);
            assert_eq!(divider.boundary, boundary);
        }
    }
    // Outer border and the middle of a panel are never dividers.
    assert!(divider_at(LayoutMode::EvenHorizontal, body, 3, (body.x, 7)).is_none());
    assert!(divider_at(LayoutMode::EvenHorizontal, body, 3, (body.right(), 7)).is_none());
    assert!(divider_at(LayoutMode::EvenHorizontal, body, 3, (rects[0].x + 10, 7)).is_none());
}

#[test]
fn even_vertical_exposes_every_internal_boundary_in_two_cells() {
    let body = body(80, 40);
    let rects = compute_layout(LayoutMode::EvenVertical, body, 3);
    for (index, rect) in rects.iter().enumerate().take(2) {
        let boundary = rect.bottom();
        for y in [boundary - 1, boundary] {
            let divider =
                divider_at(LayoutMode::EvenVertical, body, 3, (11, y)).expect("internal divider");
            assert_eq!(divider.axis, DividerAxis::Y);
            assert_eq!(divider.index, index);
            assert_eq!(divider.boundary, boundary);
        }
    }
    assert!(divider_at(LayoutMode::EvenVertical, body, 3, (11, body.y)).is_none());
    assert!(divider_at(LayoutMode::EvenVertical, body, 3, (11, body.bottom())).is_none());
    assert!(divider_at(LayoutMode::EvenVertical, body, 3, (11, rects[0].y + 3)).is_none());
}

#[test]
fn main_layouts_only_expose_the_main_side_boundary() {
    let horizontal = body(120, 40);
    let rects = compute_layout(LayoutMode::MainHorizontal, horizontal, 3);
    let boundary = rects[0].right();
    assert_eq!(
        divider_at(LayoutMode::MainHorizontal, horizontal, 3, (boundary - 1, 4)),
        Some(harpe_tui::layout::Divider {
            axis: DividerAxis::X,
            index: 0,
            boundary,
        })
    );
    // The rows of the secondary stack are even and not draggable.
    let stack_boundary = rects[1].bottom();
    assert!(divider_at(
        LayoutMode::MainHorizontal,
        horizontal,
        3,
        (rects[1].x + 5, stack_boundary - 1)
    )
    .is_none());

    let vertical = body(80, 40);
    let rects = compute_layout(LayoutMode::MainVertical, vertical, 3);
    let boundary = rects[0].bottom();
    assert_eq!(
        divider_at(LayoutMode::MainVertical, vertical, 3, (9, boundary)),
        Some(harpe_tui::layout::Divider {
            axis: DividerAxis::Y,
            index: 0,
            boundary,
        })
    );
    // The columns of the secondary stack are even and not draggable either.
    let stack_boundary = rects[1].right();
    assert!(divider_at(
        LayoutMode::MainVertical,
        vertical,
        3,
        (stack_boundary - 1, rects[1].y + 3)
    )
    .is_none());
}

#[test]
fn tiled_and_single_pane_tabs_have_no_divider() {
    let area = body(120, 40);
    assert!(divider_at(LayoutMode::Tiled, area, 4, (60, 20)).is_none());
    for mode in LayoutMode::ALL {
        assert!(divider_at(mode, area, 1, (60, 20)).is_none());
        assert!(divider_at(mode, area, 0, (60, 20)).is_none());
    }
}

#[test]
fn a_point_outside_the_body_never_hits() {
    let area = body(120, 40);
    let rects = compute_layout(LayoutMode::EvenHorizontal, area, 2);
    let boundary = rects[0].right();
    assert!(divider_at(LayoutMode::EvenHorizontal, area, 2, (boundary, 0)).is_none());
    assert!(divider_at(
        LayoutMode::EvenHorizontal,
        area,
        2,
        (boundary, area.bottom())
    )
    .is_none());
    assert!(divider_at(LayoutMode::EvenHorizontal, area, 2, (boundary + 100, 4)).is_none());
}

#[test]
fn the_hit_test_follows_the_actual_split() {
    let area = body(120, 40);
    let model = split(LayoutMode::EvenHorizontal, &[3, 1], &[]);
    let divider = divider_at_with(LayoutMode::EvenHorizontal, area, 2, Some(&model), (89, 5))
        .expect("weighted divider");
    assert_eq!(divider.boundary, 90);
    assert_eq!(divider.index, 0);
    // The plain geometry boundary is elsewhere, so the split really changed it.
    assert!(divider_at(LayoutMode::EvenHorizontal, area, 2, (89, 5)).is_none());
}

#[test]
fn visible_rects_with_honors_the_split_and_the_zoom() {
    let area = body(120, 40);
    let model = split(LayoutMode::EvenHorizontal, &[3, 1], &[]);
    let expected: Vec<(usize, Rect)> =
        compute_layout_with(LayoutMode::EvenHorizontal, area, 2, Some(&model))
            .into_iter()
            .enumerate()
            .collect();
    assert_eq!(
        visible_rects_with(LayoutMode::EvenHorizontal, area, 2, Some(&model), None),
        expected
    );
    // The plain wrapper still ignores a split; only the new one sees it.
    assert_ne!(
        harpe_tui::layout::visible_rects(LayoutMode::EvenHorizontal, area, 2, None),
        expected
    );
    assert_eq!(
        visible_rects_with(LayoutMode::EvenHorizontal, area, 2, Some(&model), Some(1)),
        vec![(1, area)]
    );
    assert_eq!(
        visible_rects_with(LayoutMode::EvenHorizontal, area, 2, Some(&model), Some(9)),
        expected
    );
}

#[test]
fn moving_a_pair_keeps_the_sum() {
    let mut sizes = vec![50, 70];
    assert!(resize_pair(&mut sizes, 0, 10, 1));
    assert_eq!(sizes, vec![60, 60]);
    assert_eq!(sizes.iter().map(|size| u32::from(*size)).sum::<u32>(), 120);
    assert!(resize_pair(&mut sizes, 0, -7, 1));
    assert_eq!(sizes.iter().map(|size| u32::from(*size)).sum::<u32>(), 120);
}

#[test]
fn min_one_moves_a_pair_of_thirty_nine_to_one_and_back() {
    let mut sizes = vec![20, 19];
    assert!(resize_pair(&mut sizes, 0, -19, 1));
    assert_eq!(sizes, vec![1, 38]);
    assert!(resize_pair(&mut sizes, 0, 19, 1));
    assert_eq!(sizes, vec![20, 19]);
}

#[test]
fn a_pair_of_two_cannot_move() {
    let mut sizes = vec![1, 1];
    assert!(!resize_pair(&mut sizes, 0, 1, 1));
    assert!(!resize_pair(&mut sizes, 0, -1, 1));
    assert_eq!(sizes, vec![1, 1]);
}

#[test]
fn explicit_minimums_still_clamp() {
    let mut columns = vec![50, 50];
    assert!(resize_pair(&mut columns, 0, 100, MIN_PTY_COLS));
    assert_eq!(columns, vec![60, 40]);
    assert!(resize_pair(&mut columns, 0, -100, MIN_PTY_COLS));
    assert_eq!(columns, vec![40, 60]);

    let mut rows = vec![30, 30];
    assert!(resize_pair(&mut rows, 0, 100, MIN_PTY_ROWS));
    assert_eq!(rows, vec![36, 24]);
    assert!(resize_pair(&mut rows, 0, -100, MIN_PTY_ROWS));
    assert_eq!(rows, vec![24, 36]);
}

#[test]
fn the_real_body_can_be_dragged_in_both_axes() {
    // Terminal 120x40: the body is 120x39, so even-vertical starts at 20/19.
    let area = Rect::new(0, 1, 120, 39);
    let rects = compute_layout(LayoutMode::EvenVertical, area, 2);
    let mut heights: Vec<u16> = rects.iter().map(|rect| rect.height).collect();
    assert_eq!(heights, vec![20, 19]);
    assert!(resize_pair(&mut heights, 0, -1, 1));
    assert_eq!(heights, vec![19, 20]);

    // 62 columns with two panes used to be blocked by the 40-column clamp.
    let narrow = Rect::new(0, 1, 62, 39);
    let rects = compute_layout(LayoutMode::EvenHorizontal, narrow, 2);
    let mut widths: Vec<u16> = rects.iter().map(|rect| rect.width).collect();
    assert_eq!(widths, vec![31, 31]);
    assert!(resize_pair(&mut widths, 0, -6, 1));
    assert_eq!(widths, vec![25, 37]);
}

#[test]
fn a_pair_shorter_than_an_explicit_minimum_cannot_move() {
    let mut sizes = vec![20, 20];
    assert!(!resize_pair(&mut sizes, 0, 5, MIN_PTY_COLS));
    assert_eq!(sizes, vec![20, 20]);

    let mut too_narrow = vec![39, 30];
    assert!(!resize_pair(&mut too_narrow, 0, 5, MIN_PTY_COLS));
    assert_eq!(too_narrow, vec![39, 30]);
}

#[test]
fn the_last_slot_or_an_unknown_pair_cannot_move() {
    let mut sizes = vec![50, 50];
    assert!(!resize_pair(&mut sizes, 1, 5, 1));
    assert!(!resize_pair(&mut sizes, 9, 5, 1));
    assert_eq!(sizes, vec![50, 50]);
}

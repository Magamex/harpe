//! Pure pane geometry for the multiplexor.
//!
//! Rects are computed with integer arithmetic so they never overlap and always
//! cover the requested area (except `Tiled` when `count` is not a perfect grid).

use ratatui::layout::Rect;
use serde::{de, Deserialize, Deserializer, Serialize, Serializer};

/// Layout cycle available through the prefix key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayoutMode {
    #[default]
    EvenHorizontal,
    EvenVertical,
    MainHorizontal,
    MainVertical,
    Tiled,
}

impl LayoutMode {
    pub const ALL: [Self; 5] = [
        Self::EvenHorizontal,
        Self::EvenVertical,
        Self::MainHorizontal,
        Self::MainVertical,
        Self::Tiled,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::EvenHorizontal => "even-horizontal",
            Self::EvenVertical => "even-vertical",
            Self::MainHorizontal => "main-horizontal",
            Self::MainVertical => "main-vertical",
            Self::Tiled => "tiled",
        }
    }

    pub fn next(self) -> Self {
        let index = Self::ALL.iter().position(|mode| *mode == self).unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.as_str() == value)
    }
}

impl Serialize for LayoutMode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for LayoutMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| de::Error::custom(format!("layout desconocido: {text:?}")))
    }
}

/// Optional per-tab ratio model. `widths` applies to horizontal layouts and
/// `heights` to vertical ones; the unused axis stays empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    pub mode: LayoutMode,
    pub widths: Vec<u16>,
    pub heights: Vec<u16>,
}

/// Splits `length` into `count` sizes, giving leftover cells to the first slots.
fn split(length: u16, count: usize) -> Vec<u16> {
    if count == 0 {
        return Vec::new();
    }
    let base = length / count as u16;
    let extra = length % count as u16;
    (0..count)
        .map(|index| base + u16::from(index < extra as usize))
        .collect()
}

fn offsets(start: u16, sizes: &[u16]) -> Vec<u16> {
    let mut cursor = start;
    let mut result = Vec::with_capacity(sizes.len());
    for size in sizes {
        result.push(cursor);
        cursor = cursor.saturating_add(*size);
    }
    result
}

fn columns(area: Rect, widths: &[u16]) -> Vec<Rect> {
    offsets(area.x, widths)
        .into_iter()
        .zip(widths)
        .map(|(x, width)| Rect::new(x, area.y, *width, area.height))
        .collect()
}

fn rows(area: Rect, heights: &[u16]) -> Vec<Rect> {
    offsets(area.y, heights)
        .into_iter()
        .zip(heights)
        .map(|(y, height)| Rect::new(area.x, y, area.width, *height))
        .collect()
}

/// Computes one rectangle per pane for `mode` inside `area`. No split ratios.
pub fn compute_layout(mode: LayoutMode, area: Rect, count: usize) -> Vec<Rect> {
    compute_layout_with(mode, area, count, None)
}

/// Weighted sizes for a valid split. Returns `None` for wrong slot count,
/// zero weights or any zero result so the caller falls back unchanged.
fn weighted(weights: &[u16], total: u16, slots: usize) -> Option<Vec<u16>> {
    if weights.len() != slots || weights.contains(&0) {
        return None;
    }
    let sum: u64 = weights.iter().map(|weight| u64::from(*weight)).sum();
    if sum == 0 {
        return None;
    }
    let total_u64 = u64::from(total);
    let mut sizes: Vec<u16> = weights
        .iter()
        .map(|weight| (total_u64 * u64::from(*weight) / sum) as u16)
        .collect();
    let assigned: u64 = sizes.iter().map(|size| u64::from(*size)).sum();
    let remainder = total_u64.saturating_sub(assigned) as usize;
    for size in sizes.iter_mut().take(remainder) {
        *size = size.saturating_add(1);
    }
    if sizes.contains(&0) {
        None
    } else {
        Some(sizes)
    }
}

/// Try only the ratio model. `None` means the split is not applicable or would
/// produce a zero-sized pane, so the plain layout must win.
fn split_layout(mode: LayoutMode, area: Rect, count: usize, model: &Split) -> Option<Vec<Rect>> {
    if model.mode != mode || count == 1 || mode == LayoutMode::Tiled {
        return None;
    }
    match mode {
        LayoutMode::EvenHorizontal => {
            if !model.heights.is_empty() {
                return None;
            }
            let widths = weighted(&model.widths, area.width, count)?;
            Some(columns(area, &widths))
        }
        LayoutMode::EvenVertical => {
            if !model.widths.is_empty() {
                return None;
            }
            let heights = weighted(&model.heights, area.height, count)?;
            Some(rows(area, &heights))
        }
        LayoutMode::MainHorizontal => {
            if !model.heights.is_empty() {
                return None;
            }
            let widths = weighted(&model.widths, area.width, 2)?;
            let main = widths[0];
            let side_width = widths[1];
            let mut result = vec![Rect::new(area.x, area.y, main, area.height)];
            let side = Rect::new(area.x + main, area.y, side_width, area.height);
            result.extend(rows(side, &split(side.height, count - 1)));
            Some(result)
        }
        LayoutMode::MainVertical => {
            if !model.widths.is_empty() {
                return None;
            }
            let heights = weighted(&model.heights, area.height, 2)?;
            let main = heights[0];
            let side_height = heights[1];
            let mut result = vec![Rect::new(area.x, area.y, area.width, main)];
            let side = Rect::new(area.x, area.y + main, area.width, side_height);
            result.extend(columns(side, &split(side.width, count - 1)));
            Some(result)
        }
        LayoutMode::Tiled => None,
    }
}

/// Computes one rectangle per pane, optionally honoring per-tab ratios.
pub fn compute_layout_with(
    mode: LayoutMode,
    area: Rect,
    count: usize,
    ratios: Option<&Split>,
) -> Vec<Rect> {
    if count == 0 || area.width == 0 || area.height == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![area];
    }
    if let Some(model) = ratios {
        if let Some(rects) = split_layout(mode, area, count, model) {
            return rects;
        }
    }

    match mode {
        LayoutMode::EvenHorizontal => columns(area, &split(area.width, count)),
        LayoutMode::EvenVertical => rows(area, &split(area.height, count)),
        LayoutMode::MainHorizontal => {
            let main = if area.width <= 1 {
                area.width
            } else {
                (area.width * 2 / 3).clamp(1, area.width - 1)
            };
            let mut result = vec![Rect::new(area.x, area.y, main, area.height)];
            let side = Rect::new(area.x + main, area.y, area.width - main, area.height);
            result.extend(rows(side, &split(side.height, count - 1)));
            result
        }
        LayoutMode::MainVertical => {
            let main = if area.height <= 1 {
                area.height
            } else {
                (area.height * 2 / 3).clamp(1, area.height - 1)
            };
            let mut result = vec![Rect::new(area.x, area.y, area.width, main)];
            let side = Rect::new(area.x, area.y + main, area.width, area.height - main);
            result.extend(columns(side, &split(side.width, count - 1)));
            result
        }
        LayoutMode::Tiled => {
            let cols = (count as f64).sqrt().ceil() as usize;
            let rows_count = count.div_ceil(cols);
            let widths = split(area.width, cols);
            let heights = split(area.height, rows_count);
            let xs = offsets(area.x, &widths);
            let ys = offsets(area.y, &heights);
            (0..count)
                .map(|index| {
                    let col = index % cols;
                    let row = index / cols;
                    Rect::new(xs[col], ys[row], widths[col], heights[row])
                })
                .collect()
        }
    }
}

/// Axis of an internal divider: `X` separates columns, `Y` separates rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DividerAxis {
    X,
    Y,
}

/// A draggable internal edge. `index` is the first slot of the pair it moves
/// and `boundary` is the first cell of the second slot (an x or a y).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Divider {
    pub axis: DividerAxis,
    pub index: usize,
    pub boundary: u16,
}

/// Two-cell hit zone around an internal divider. `tiled`, a single pane and
/// points outside the body have no divider; the outer border is never one.
pub fn divider_at(
    mode: LayoutMode,
    body: Rect,
    count: usize,
    point: (u16, u16),
) -> Option<Divider> {
    divider_at_with(mode, body, count, None, point)
}

/// Same as `divider_at`, but over the exact rects a split produces. The plain
/// variant is enough for tests and for a tab without ratios.
pub fn divider_at_with(
    mode: LayoutMode,
    body: Rect,
    count: usize,
    split: Option<&Split>,
    point: (u16, u16),
) -> Option<Divider> {
    if count < 2 || mode == LayoutMode::Tiled {
        return None;
    }
    let (x, y) = point;
    if x < body.x || y < body.y || x >= body.right() || y >= body.bottom() {
        return None;
    }
    let rects = compute_layout_with(mode, body, count, split);
    if rects.len() != count {
        return None;
    }
    match mode {
        LayoutMode::EvenHorizontal | LayoutMode::MainHorizontal => {
            let last = if mode == LayoutMode::MainHorizontal {
                1
            } else {
                count - 1
            };
            for (index, rect) in rects.iter().enumerate().take(last) {
                let boundary = rect.right();
                if boundary > body.x
                    && boundary < body.right()
                    && (x == boundary || x + 1 == boundary)
                {
                    return Some(Divider {
                        axis: DividerAxis::X,
                        index,
                        boundary,
                    });
                }
            }
        }
        LayoutMode::EvenVertical | LayoutMode::MainVertical => {
            let last = if mode == LayoutMode::MainVertical {
                1
            } else {
                count - 1
            };
            for (index, rect) in rects.iter().enumerate().take(last) {
                let boundary = rect.bottom();
                if boundary > body.y
                    && boundary < body.bottom()
                    && (y == boundary || y + 1 == boundary)
                {
                    return Some(Divider {
                        axis: DividerAxis::Y,
                        index,
                        boundary,
                    });
                }
            }
        }
        LayoutMode::Tiled => return None,
    }
    None
}

/// Moves `delta` cells between `sizes[index]` and `sizes[index + 1]`, keeping
/// both at `min` or more and the pair total unchanged. Returns whether any
/// cell moved; a pair shorter than `2 * min` never moves.
pub fn resize_pair(sizes: &mut [u16], index: usize, delta: i32, min: u16) -> bool {
    let Some(&left) = sizes.get(index) else {
        return false;
    };
    let Some(&right) = sizes.get(index + 1) else {
        return false;
    };
    let total = u32::from(left) + u32::from(right);
    if total < u32::from(min) * 2 {
        return false;
    }
    let low = i64::from(min);
    let high = i64::from(total) - low;
    let target = (i64::from(left) + i64::from(delta)).clamp(low, high);
    if target == i64::from(left) {
        return false;
    }
    sizes[index] = target as u16;
    sizes[index + 1] = (total - target as u32) as u16;
    true
}

/// Size advertised to a live child. Narrow panes clip the viewport instead of
/// forcing the TUI to redraw at an unreadable width.
pub const MIN_PTY_COLS: u16 = 40;
pub const MIN_PTY_ROWS: u16 = 24;

pub fn pty_size(rect: Rect, terminal: (u16, u16)) -> (u16, u16) {
    let width = rect
        .width
        .saturating_sub(2)
        .max(1)
        .max(MIN_PTY_COLS)
        .min(terminal.0);
    let height = rect
        .height
        .saturating_sub(2)
        .max(1)
        .max(MIN_PTY_ROWS)
        .min(terminal.1);
    (width, height)
}

/// Rects to draw for one tab. A valid zoom index gets the whole body; anything
/// else falls back to the normal layout, including invalid/stale indices.
pub fn visible_rects(
    mode: LayoutMode,
    area: Rect,
    count: usize,
    zoom: Option<usize>,
) -> Vec<(usize, Rect)> {
    visible_rects_with(mode, area, count, None, zoom)
}

/// Same as `visible_rects`, but the zoomed-out layout honors the tab's split.
/// The render, the titles and the PTY resize all derive from this list, so a
/// missing split here would draw even geometry while the bar showed other sizes.
pub fn visible_rects_with(
    mode: LayoutMode,
    area: Rect,
    count: usize,
    split: Option<&Split>,
    zoom: Option<usize>,
) -> Vec<(usize, Rect)> {
    match zoom {
        Some(index) if index < count => vec![(index, area)],
        _ => compute_layout_with(mode, area, count, split)
            .into_iter()
            .enumerate()
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body() -> Rect {
        Rect::new(0, 1, 120, 40)
    }

    #[test]
    fn a_valid_zoom_is_the_single_full_body_rect() {
        let visible = visible_rects(LayoutMode::EvenHorizontal, body(), 3, Some(1));
        assert_eq!(visible, vec![(1, body())]);
    }

    #[test]
    fn zoom_keeps_the_focused_panel_index() {
        let visible = visible_rects(LayoutMode::Tiled, body(), 4, Some(3));
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].0, 3);
    }

    #[test]
    fn leaving_zoom_restores_every_layout_rect() {
        let normal = visible_rects(LayoutMode::MainVertical, body(), 4, None);
        let layout = compute_layout(LayoutMode::MainVertical, body(), 4);
        assert_eq!(normal.len(), 4);
        assert_eq!(
            normal.into_iter().map(|(_, rect)| rect).collect::<Vec<_>>(),
            layout
        );
    }

    #[test]
    fn an_invalid_zoom_index_falls_back_without_panicking() {
        let visible = visible_rects(LayoutMode::EvenVertical, body(), 2, Some(9));
        assert_eq!(visible.len(), 2);
        assert_eq!(visible[0].0, 0);
        assert_eq!(visible[1].0, 1);
    }

    #[test]
    fn an_empty_tab_or_zero_area_has_no_rects() {
        assert!(visible_rects(LayoutMode::Tiled, body(), 0, Some(0)).is_empty());
        assert!(visible_rects(LayoutMode::Tiled, Rect::new(0, 1, 0, 0), 2, None).is_empty());
    }

    #[test]
    fn a_tiny_zoom_rect_still_uses_the_pty_minimum() {
        assert_eq!(pty_size(Rect::new(0, 1, 10, 5), (80, 24)), (40, 24));
        assert_eq!(pty_size(Rect::new(0, 1, 120, 40), (200, 60)), (118, 38));
    }
}

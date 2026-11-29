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

/// Computes one rectangle per pane for `mode` inside `area`.
pub fn compute_layout(mode: LayoutMode, area: Rect, count: usize) -> Vec<Rect> {
    if count == 0 || area.width == 0 || area.height == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![area];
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

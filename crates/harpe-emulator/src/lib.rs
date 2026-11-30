//! Harpe's terminal emulation boundary.
//!
//! This crate is the only workspace crate that depends on `alacritty_terminal`.
//! Consumers receive owned [`ScreenSnapshot`] values and never see backend
//! types such as `vte` colors or `alacritty_terminal` grids.

mod emulator;

pub use emulator::Emulator;

/// Upper bound on the matches returned by one search query.
pub const MAX_SEARCH_MATCHES: usize = 500;

/// Upper bound on the bytes returned by one copy selection.
pub const MAX_COPY_BYTES: usize = 16 * 1024;

/// One literal match found in the terminal buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    /// Grid line where the match starts; negative lines are scrollback.
    pub line: i32,
    /// Character column within the joined logical line.
    pub column: usize,
}

/// Inclusive grid rectangle to copy. Negative lines are scrollback; columns
/// are zero-based cell positions, so a double-width character occupies two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextRange {
    pub start_line: i32,
    pub start_col: u16,
    pub end_line: i32,
    pub end_col: u16,
}

/// A foreground or background color, normalized away from `vte` types.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Paint {
    /// Use the terminal's default color.
    #[default]
    Reset,
    /// One of the 256 indexed colors.
    Indexed(u8),
    /// A 24-bit RGB color.
    Rgb(u8, u8, u8),
}

/// Text attributes attached to one screen cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellFlags {
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub double_underline: bool,
    pub reverse: bool,
    /// The backend tracks blinking on the cursor, not on individual cells.
    pub blink: bool,
    pub strike: bool,
    /// First cell of a double-width character.
    pub wide: bool,
    /// Padding cell that follows a double-width character.
    pub wide_spacer: bool,
}

/// One visible cell of the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenCell {
    /// Grapheme to render. Tabs and NUL are normalized to a space.
    pub text: String,
    pub fg: Paint,
    pub bg: Paint,
    pub flags: CellFlags,
    /// 1 for a normal cell, 2 for a wide character, 0 for its spacer cell.
    pub width: u8,
}

/// Shape requested through the DECSCUSR escape sequence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Block,
    Underline,
    Bar,
    HollowBlock,
    Hidden,
}

/// Visual style of the text cursor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorStyle {
    pub shape: CursorShape,
    pub blinking: bool,
}

/// Cursor position and appearance, using zero-based visible screen coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub row: u16,
    pub col: u16,
    pub visible: bool,
    pub style: CursorStyle,
}

/// Terminal modes that a multiplexor must forward to or from the child.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modes {
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    pub focus: bool,
    pub alt_screen: bool,
    pub mouse_click: bool,
    pub mouse_drag: bool,
    pub mouse_motion: bool,
    pub sgr_mouse: bool,
}

impl Modes {
    /// Whether the child requested any kind of mouse reporting.
    pub fn mouse(&self) -> bool {
        self.mouse_click || self.mouse_drag || self.mouse_motion
    }
}

/// Scrollback state at the time of a snapshot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scrollback {
    /// History lines retained outside the visible screen.
    pub total_lines: usize,
    /// Lines scrolled up from the bottom; zero means the live view.
    pub display_offset: usize,
}

impl Scrollback {
    /// Whether the view is showing the newest line.
    pub fn at_bottom(&self) -> bool {
        self.display_offset == 0
    }
}

/// Immutable view of the terminal, owned entirely by Harpe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenSnapshot {
    pub cols: u16,
    pub rows: u16,
    /// Row-major grid with `cols * rows` entries.
    pub cells: Vec<ScreenCell>,
    pub cursor: Cursor,
    pub modes: Modes,
    pub title: Option<String>,
    pub scrollback: Scrollback,
    pub bytes_processed: u64,
    /// Changed on every mutation; renderers can use it as a cache key.
    pub version: u64,
}

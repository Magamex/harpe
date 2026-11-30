//! Shared copy-mode state, re-exported for the mux.
//!
//! The model lives in `harpe-client` so the attached viewer can use exactly
//! the same bounds, selection geometry and clipboard handoff.

pub use harpe_client::copy::{
    clears_copy_notice, copy_action, copy_bounds, copy_marker, point_at, selection_rows,
    viewer_copy_action, write_clipboard, CopyAction, CopyPoint, CopyState, ViewerCopyAction,
    MAX_COPY_MARKER_CHARS,
};

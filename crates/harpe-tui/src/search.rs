//! Shared bounded literal search, re-exported for the mux.
//!
//! The state lives in `harpe-client` so the attached viewer can use exactly
//! the same caps and frozen-match semantics without a second implementation.

pub use harpe_client::search::{
    fit_bar, viewer_search_action, SearchState, ViewerSearchAction, MAX_MARKER_CHARS,
    MAX_QUERY_CHARS,
};

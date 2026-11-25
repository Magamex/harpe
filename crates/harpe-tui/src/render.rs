//! Rendering lives in `harpe-client` and is re-exported here so both
//! `harpe_tui::render::*` and `harpe_client::render::*` refer to one implementation.

pub use harpe_client::render::*;

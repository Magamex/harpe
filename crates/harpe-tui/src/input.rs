//! Input translation lives in `harpe-client` and is re-exported here so both
//! `harpe_tui::input::*` and `harpe_client::input::*` refer to one implementation.

pub use harpe_client::input::*;

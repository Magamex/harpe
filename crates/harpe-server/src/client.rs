//! Pipe client API, implemented in `harpe-client` and re-exported here so
//! existing callers (`harped`, `harpe` CLI and integration tests) keep working.

pub use harpe_client::pipe::{list, new, request, shutdown, stats, Client};
pub use harpe_client::view::attach_view;

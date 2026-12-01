//! Pipe client API, implemented in `harpe-client` and re-exported here so
//! existing callers (`harpe server` CLI and integration tests) keep working.

pub use harpe_client::pipe::{
    close_with, delegate, delegate_send, list, new, request, retire, shutdown, stats, Client,
};
pub use harpe_client::view::{attach_view, attach_view_with_token};

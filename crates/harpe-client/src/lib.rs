//! Shared client-side logic for the daemon viewer and the TUI.
//!
//! Both `harpe-server` (daemon-side `attach_view`) and `harpe-tui` use these
//! modules. Keeping them here avoids a `harpe-tui <-> harpe-server` cycle.

/// Maximum number of complete lines retained per session.
///
/// Owned here because both the server's session store and the attached viewer
/// need the same bound. `harpe_server::session` re-exports it.
pub const SCROLLBACK_LIMIT: usize = 10_000;

pub mod copy;
pub mod help;
pub mod input;
pub mod pipe;
pub mod protocol;
pub mod render;
pub mod search;
pub mod view;

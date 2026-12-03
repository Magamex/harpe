//! Presentation layer for Harpe: input translation, rendering, viewer session
//! and the interactive/replay loops.

pub mod agents;
pub mod annotations;
pub mod broadcast;
pub mod command;
pub mod compose;
pub mod copy;
pub mod delegation;
pub mod diff;
pub mod diff_annotations;
pub mod diff_overlay;
pub mod fan;
pub mod fanout;
pub mod help;
pub mod history;
pub mod input;
pub mod layout;
pub mod layout_store;
pub mod memory;
pub mod message;
pub mod mux;
pub mod mux_run;
pub mod notices;
pub mod notify;
pub mod panel_trust;
pub mod picker;
pub mod queue;
pub mod rename;
pub mod render;
pub mod review;
pub mod run;
pub mod search;
pub mod session;
pub mod trace;
pub mod workflow;
pub mod workspaces;

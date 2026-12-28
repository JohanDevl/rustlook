//! The heart of Rustlook: models, sync engine and mail actions.
//!
//! This crate never depends on GPUI. It runs headless, which is what the tests, the dev tools
//! and the MCP server use. Dependencies point one way: `ui -> core -> (bridge, store)` and
//! `mcp -> core`.
#![forbid(unsafe_code)]

pub mod actions;
pub mod attachments;
pub mod calendar;
pub mod compose;
pub mod config;
pub mod demo;
pub mod drafts;
pub mod engine;
pub mod html;
pub mod logging;
pub mod meetings;
pub mod owa_source;
pub mod paths;
pub mod source;
pub mod update;

pub use rustlook_bridge as bridge;
pub use rustlook_store as store;

/// The name of the application, as shown to the user and used for its folders.
pub const APP_NAME: &str = "Rustlook";

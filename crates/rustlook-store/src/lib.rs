//! The local cache of Rustlook: SQLite with FTS5, behind versioned migrations.
//!
//! The UI paints from this cache before any network answer, and search works offline on it.
//! No secret is ever stored here: the Microsoft session lives in the web engine's own profile.
#![forbid(unsafe_code)]

mod error;
mod migrations;
mod store;

pub use error::{Result, StoreError};
pub use migrations::latest_version;
pub use store::Store;

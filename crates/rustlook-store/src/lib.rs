//! The local cache of Rustlook: SQLite with FTS5, behind versioned migrations.
//!
//! The UI paints from this cache before any network answer, and search works offline on it.
//! No secret is ever stored here: the Microsoft session lives in the web engine's own profile.
#![forbid(unsafe_code)]

mod accounts;
mod error;
mod events;
mod folders;
mod messages;
mod migrations;
mod models;
mod outbox;
mod people;
mod photos;
mod search;
mod store;

pub use error::{Result, StoreError};
pub use events::CachedEvents;
pub use migrations::latest_version;
pub use models::{
    Account, Attachment, Attendee, Busy, Event, EventDetails, Folder, FolderKind, Importance,
    Meeting, Message, MessageBody, MessageKind, NewAttachment, NewFolder, NewMessage, OutboxEntry,
    OutboxState, Recipient, Standing, UpsertStats,
};
pub use people::{fold, fold_char};
pub use photos::CachedPhoto;
pub use search::{Field, HIGHLIGHT_END, HIGHLIGHT_START, SearchHit, SearchQuery};
pub use store::Store;

//! Reading mail without a web engine.
//!
//! GPUI draws native elements, not HTML. A message body goes through two steps:
//!
//! 1. [`sanitize`]: scripts, frames, forms, event handlers, dangerous URLs and CSS are removed.
//! 2. [`Document::from_html`]: what is left becomes a small tree of paragraphs, headings,
//!    lists, quotes, preformatted text, simple tables and pictures.
//!
//! Remote pictures are part of the tree but are never fetched by this module: the UI decides,
//! and blocks them unless the user asks for them or trusts the sender. Pictures carried by
//! the message itself (`cid:` and `data:`) are always shown.
//!
//! Plain text mail takes [`Document::from_plain_text`]. [`Document::to_text`] gives the text
//! back, for the search index and for quoting in a reply.

mod convert;
mod display;
mod dump;
mod highlight;
mod model;
mod plain;
mod rich;
mod sanitize;
mod serialize;
mod text;

pub use display::ImageDecision;
pub use highlight::find_matches;
pub use model::{Block, Cell, Document, Image, ImageSource, Inline, Table, TextRun, TextStyle};
pub use rich::{
    CONTENT_SECURITY_POLICY, PageOptions, WebPage, attachment_ids, sanitize_rich, web_page,
};
pub use sanitize::sanitize;
pub use serialize::escape;

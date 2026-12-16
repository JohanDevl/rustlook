//! The bridge between Rustlook and a signed-in Outlook Web page.
//!
//! Rustlook never talks to Microsoft 365 itself. It drives a Chromium engine it controls
//! (WebView2 on Windows, an installed Chromium browser on Linux and macOS), the user signs in
//! there, and every API call is a `fetch` run inside that page over the Chrome DevTools
//! Protocol. Tokens and cookies stay in the page: only JSON answers come back to Rust.
//!
//! What is here so far: the session states shown to the UI ([`SessionState`]), the error type
//! ([`BridgeError`]) and the scrubbing of anything that looks like a credential before it is
//! logged or written to disk ([`redact`]).
//!
//! The engine hosts, the CDP client and the `owa` endpoint module arrive with milestone M1.

pub mod error;
pub mod redact;
pub mod session;

pub use error::BridgeError;
pub use session::SessionState;

/// Where the signed-in page lives. Rustlook only ever loads this origin and Microsoft's
/// sign-in pages in its engine.
pub const OWA_START_URL: &str = "https://outlook.office.com/mail/";

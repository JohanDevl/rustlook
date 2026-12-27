//! How AI agents work with Rustlook.
//!
//! - [`server`]: the MCP server the app hosts on this computer, off by default. Its tools
//!   read the mailboxes and the folders the user allowed. Saving a draft, sending it, moving and deleting each
//!   have a permission of their own, all off until the user turns them on.
//! - [`install`]: writes that server into the settings of the agents that can use it.
//! - [`writer`]: has an agent installed on this computer write a reply to one message, from
//!   its text alone, without a way to act on the computer.
#![forbid(unsafe_code)]

mod auth;
mod files;
mod hub;
mod ids;
pub mod install;
mod machine;
mod server;
mod text;
mod token;
mod tools;
pub mod writer;

pub use hub::{Event, Hub, Quote, Quoting};
pub use machine::Machine;
pub use server::{Server, ServerError, start};
pub use token::{TokenFile, random_hex};

/// Where the server is, and what opens it.
#[derive(Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub url: String,
    pub token: String,
}

impl Endpoint {
    pub fn new(port: u16, token: impl Into<String>) -> Self {
        Endpoint {
            url: format!("http://127.0.0.1:{port}/mcp"),
            token: token.into(),
        }
    }
}

// The token opens the mailbox to who has it: it is not to end up in a log.
impl std::fmt::Debug for Endpoint {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Endpoint")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

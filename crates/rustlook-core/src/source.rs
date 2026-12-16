//! What the sync and the actions need from a mailbox, whatever serves it.
//!
//! The real implementation talks to Outlook Web through the bridge. [`crate::demo`] has one
//! that lives in memory, for the tests and for running the app without an account.

use rustlook_bridge::BridgeError;
use rustlook_bridge::engine::BoxFuture;
use rustlook_store::{NewAttachment, NewFolder, NewMessage};

/// Why a call to the mailbox failed, from the point of view of what to do next.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    /// The session is gone. Pending actions wait until the user signs in again.
    #[error("sign-in required")]
    SignInRequired,
    /// Offline, throttled, timed out: worth trying again later.
    #[error("temporarily unavailable: {0}")]
    Unavailable(String),
    /// The server refused. Trying again will not help.
    #[error("refused by the server: {0}")]
    Refused(String),
}

impl SourceError {
    /// Whether the same call may succeed later without any change.
    pub fn is_transient(&self) -> bool {
        !matches!(self, SourceError::Refused(_))
    }
}

impl From<BridgeError> for SourceError {
    fn from(error: BridgeError) -> Self {
        match &error {
            BridgeError::SignInRequired => SourceError::SignInRequired,
            BridgeError::Http { .. } if !error.is_retryable() => {
                SourceError::Refused(error.to_string())
            }
            // An answer Rustlook cannot read will not get better by asking again.
            BridgeError::Decode(_) => SourceError::Refused(error.to_string()),
            _ => SourceError::Unavailable(error.to_string()),
        }
    }
}

pub type SourceResult<T> = Result<T, SourceError>;

/// The owner of the mailbox.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mailbox {
    pub address: String,
    pub display_name: String,
}

/// A slice of a folder, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessagePage {
    pub messages: Vec<NewMessage>,
}

/// The body of a message as the server gives it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FetchedBody {
    pub content: BodyContent,
    pub attachments: Vec<NewAttachment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyContent {
    Html(String),
    Text(String),
}

impl Default for BodyContent {
    fn default() -> Self {
        BodyContent::Text(String::new())
    }
}

/// A mailbox on a server.
pub trait MailSource: Send + Sync {
    /// Who the mailbox belongs to.
    fn mailbox(&self) -> BoxFuture<'_, SourceResult<Mailbox>>;

    /// Every mail folder, parents before their children, in display order.
    fn folders(&self) -> BoxFuture<'_, SourceResult<Vec<NewFolder>>>;

    /// `limit` message headers of a folder starting at `offset`, newest first.
    fn messages<'a>(
        &'a self,
        folder_remote_id: &'a str,
        offset: usize,
        limit: usize,
    ) -> BoxFuture<'a, SourceResult<MessagePage>>;

    /// The body and the attachment list of one message.
    fn body<'a>(&'a self, remote_id: &'a str) -> BoxFuture<'a, SourceResult<FetchedBody>>;

    fn set_read<'a>(
        &'a self,
        remote_ids: &'a [String],
        read: bool,
    ) -> BoxFuture<'a, SourceResult<()>>;

    fn set_flagged<'a>(
        &'a self,
        remote_ids: &'a [String],
        flagged: bool,
    ) -> BoxFuture<'a, SourceResult<()>>;

    /// Moves messages to a folder. Returns, for each message in order, its id after the move
    /// when the server gave it a new one.
    fn move_messages<'a>(
        &'a self,
        remote_ids: &'a [String],
        to_folder_remote_id: &'a str,
    ) -> BoxFuture<'a, SourceResult<Vec<Option<String>>>>;

    /// Deletes messages for good. Moving to the deleted items is a move.
    fn delete_messages<'a>(&'a self, remote_ids: &'a [String]) -> BoxFuture<'a, SourceResult<()>>;
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn bridge_errors_say_what_to_do_next() {
        assert_eq!(
            SourceError::from(BridgeError::SignInRequired),
            SourceError::SignInRequired
        );
        for transient in [
            BridgeError::Timeout(Duration::from_secs(1)),
            BridgeError::Network("offline".into()),
            BridgeError::http(429, "slow down", None),
            BridgeError::http(503, "", None),
            BridgeError::protocol("page gone"),
            BridgeError::NoEngine("no browser".into()),
        ] {
            let error = SourceError::from(transient);
            assert!(matches!(error, SourceError::Unavailable(_)), "{error}");
            assert!(error.is_transient());
        }
        for refused in [
            BridgeError::http(400, "bad id", None),
            BridgeError::http(404, "gone", None),
            BridgeError::Decode("missing field".into()),
        ] {
            let error = SourceError::from(refused);
            assert!(matches!(error, SourceError::Refused(_)), "{error}");
            assert!(!error.is_transient());
        }
        assert!(SourceError::SignInRequired.is_transient());
    }
}

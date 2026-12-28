//! What the sync and the actions need from a mailbox, whatever serves it.
//!
//! The real implementation talks to Outlook Web through the bridge. [`crate::demo`] has one
//! that lives in memory, for the tests and for running the app without an account.

use rustlook_bridge::BridgeError;
use rustlook_bridge::engine::BoxFuture;
pub use rustlook_bridge::owa::personas::{Detail, DetailKind};
pub use rustlook_bridge::settings::{Area, Key, Kind, Settings, Value};
use rustlook_store::{
    Attendee, Event, Meeting, MessageKind, NewAttachment, NewFolder, NewMessage, Recipient,
};

use crate::compose::{CarriedFile, OutgoingMessage};
use crate::meetings::MeetingReply;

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
            // An answer Rustlook cannot read will not get better by asking again, and neither
            // will a call Outlook Web took and refused.
            BridgeError::Decode(_) | BridgeError::Service { .. } => {
                SourceError::Refused(error.to_string())
            }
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
    /// The full recipients, when the server gives them with the body. The message list
    /// often only has display names.
    pub recipients: Option<Recipients>,
    /// Whether the sender is a colleague, when the server says it with the body.
    pub sender_internal: Option<bool>,
    /// Whether the message is about a meeting: the message always says it.
    pub kind: MessageKind,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recipients {
    pub to: Vec<Recipient>,
    pub cc: Vec<Recipient>,
    pub bcc: Vec<Recipient>,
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

/// What the server says of an event once it is opened.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FetchedEvent {
    pub attendees: Vec<Attendee>,
    pub location: String,
    pub organizer: Recipient,
    /// Where to join the meeting, as the organizer wrote it.
    pub join_url: Option<String>,
    pub notes: BodyContent,
}

/// A kind of change of the mailbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WriteKind {
    /// Read and unread marks, follow-up flags.
    Marks,
    /// Moves between folders, and deletes, which are moves to the deleted items.
    Moves,
    /// Saving and discarding drafts.
    Drafts,
    /// Sending a draft.
    Send,
    /// Adding files to a draft, before it is sent.
    Attachments,
    /// Changing the settings of the mailbox, except its automatic replies.
    Settings,
    /// Changing the automatic replies: mail leaves with them, so they are a kind of their own.
    Replies,
    /// Answering invitations, which changes the calendar and may tell the organizer.
    Meetings,
}

impl WriteKind {
    /// What changing the settings of `area` is.
    pub fn of_settings(area: Area) -> Self {
        match area {
            Area::Replies => WriteKind::Replies,
            _ => WriteKind::Settings,
        }
    }
}

/// Which changes of the mailbox are allowed. On a real mailbox each kind is opened on its
/// own, once its requests have been tried there with its owner watching.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Writes {
    pub marks: bool,
    pub moves: bool,
    pub drafts: bool,
    pub send: bool,
    pub attachments: bool,
    pub settings: bool,
    pub replies: bool,
    pub meetings: bool,
}

impl Writes {
    pub const NONE: Writes = Writes {
        marks: false,
        moves: false,
        drafts: false,
        send: false,
        attachments: false,
        settings: false,
        replies: false,
        meetings: false,
    };
    pub const ALL: Writes = Writes {
        marks: true,
        moves: true,
        drafts: true,
        send: true,
        attachments: true,
        settings: true,
        replies: true,
        meetings: true,
    };

    pub fn allows(self, kind: WriteKind) -> bool {
        match kind {
            WriteKind::Marks => self.marks,
            WriteKind::Moves => self.moves,
            WriteKind::Drafts => self.drafts,
            WriteKind::Send => self.send,
            WriteKind::Attachments => self.attachments,
            WriteKind::Settings => self.settings,
            WriteKind::Replies => self.replies,
            WriteKind::Meetings => self.meetings,
        }
    }

    /// What both allow.
    pub fn and(self, other: Writes) -> Writes {
        Writes {
            marks: self.marks && other.marks,
            moves: self.moves && other.moves,
            drafts: self.drafts && other.drafts,
            send: self.send && other.send,
            attachments: self.attachments && other.attachments,
            settings: self.settings && other.settings,
            replies: self.replies && other.replies,
            meetings: self.meetings && other.meetings,
        }
    }

    /// The same permissions with `kind` allowed.
    pub fn with(mut self, kind: WriteKind) -> Self {
        match kind {
            WriteKind::Marks => self.marks = true,
            WriteKind::Moves => self.moves = true,
            WriteKind::Drafts => self.drafts = true,
            WriteKind::Send => self.send = true,
            WriteKind::Attachments => self.attachments = true,
            WriteKind::Settings => self.settings = true,
            WriteKind::Replies => self.replies = true,
            WriteKind::Meetings => self.meetings = true,
        }
        self
    }
}

/// A message the server found, with the folder it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundMessage {
    pub folder_remote_id: String,
    pub message: NewMessage,
}

/// A draft as the server keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedDraft {
    pub remote_id: String,
    pub change_key: Option<String>,
    /// Whether this save made the draft as an answer to its original, which the server then
    /// keeps in the same conversation.
    pub threaded: bool,
    /// The files of the original the server put in the draft when this save made it.
    pub carried: Vec<CarriedFile>,
}

/// The connection to the mailbox: is there a session, and how to get one.
pub trait Session: Send + Sync {
    /// Gets ready to talk to the mailbox. `Ok(false)` when the user has to sign in first.
    fn connect(&self) -> BoxFuture<'_, SourceResult<bool>>;

    /// Lets the user sign in (for Outlook Web: shows the browser window) and waits until
    /// the session is there.
    fn sign_in(&self) -> BoxFuture<'_, SourceResult<()>>;

    /// Closes the connection. The session itself stays for the next start.
    fn disconnect(&self) -> BoxFuture<'_, ()>;

    /// Closes the connection and forgets the session: the user signs in from nothing the
    /// next time, with any account.
    fn forget(&self) -> BoxFuture<'_, ()>;
}

fn no_calendar() -> SourceError {
    SourceError::Refused("this mailbox has no calendar".into())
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

    /// The content of a file attached to a message.
    fn attachment<'a>(
        &'a self,
        message_remote_id: &'a str,
        attachment_remote_id: &'a str,
    ) -> BoxFuture<'a, SourceResult<Vec<u8>>>;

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

    /// Whether [`MailSource::delete_messages`] removes messages for good. A source that only
    /// ever moves them to the deleted items says `false`: deleting what is already there
    /// then does nothing.
    fn deletes_for_good(&self) -> bool {
        true
    }

    /// Throws a draft away. By default a draft is deleted like any message.
    fn discard_draft<'a>(&'a self, remote_id: &'a str) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            self.delete_messages(std::slice::from_ref(&remote_id.to_owned()))
                .await
        })
    }

    /// Saves the message as a draft: a new one, or the one it names. A new one that replies
    /// to or forwards a message is made from it when the source can.
    fn save_draft<'a>(
        &'a self,
        message: &'a OutgoingMessage,
    ) -> BoxFuture<'a, SourceResult<SavedDraft>>;

    /// Gives the saved draft that `message` names the files of `message` it does not have
    /// yet, and returns the version of the draft that has them all. Asking twice adds
    /// nothing. Sends nothing.
    fn attach_files<'a>(
        &'a self,
        message: &'a OutgoingMessage,
    ) -> BoxFuture<'a, SourceResult<Option<String>>> {
        // A source whose drafts keep their files when they are saved has nothing to add.
        Box::pin(async move { Ok(message.change_key.clone()) })
    }

    /// Sends a saved draft, as it is written in `message` (which names the draft), with its
    /// files. With [`MailSource::answer_meeting`], this is the one call that mail leaves with.
    fn send_draft<'a>(&'a self, message: &'a OutgoingMessage) -> BoxFuture<'a, SourceResult<()>>;

    /// The meeting a message is about, with what the calendar knows of it.
    fn meeting<'a>(&'a self, remote_id: &'a str) -> BoxFuture<'a, SourceResult<Meeting>> {
        let _ = remote_id;
        Box::pin(async { Err(no_calendar()) })
    }

    /// Answers the invitation `remote_id`. The calendar follows, and the organizer gets the
    /// answer when `reply` says so. The server may file the invitation away.
    fn answer_meeting<'a>(
        &'a self,
        remote_id: &'a str,
        reply: &'a MeetingReply,
    ) -> BoxFuture<'a, SourceResult<()>> {
        let _ = (remote_id, reply);
        Box::pin(async { Err(no_calendar()) })
    }

    /// Takes the meeting that the message `remote_id` calls off out of the calendar.
    fn remove_meeting<'a>(&'a self, remote_id: &'a str) -> BoxFuture<'a, SourceResult<()>> {
        let _ = remote_id;
        Box::pin(async { Err(no_calendar()) })
    }

    /// What the calendar has from `from` to `to`, in Unix milliseconds. Each occurrence of a
    /// recurring event is an event.
    fn events<'a>(&'a self, from: i64, to: i64) -> BoxFuture<'a, SourceResult<Vec<Event>>> {
        let _ = (from, to);
        Box::pin(async { Err(no_calendar()) })
    }

    /// Who attends an event of the calendar, and what it is about.
    fn event<'a>(&'a self, remote_id: &'a str) -> BoxFuture<'a, SourceResult<FetchedEvent>> {
        let _ = remote_id;
        Box::pin(async { Err(no_calendar()) })
    }

    /// Searches the whole mailbox on the server, newest first. This complements the search
    /// of the cache, which only knows what was synced.
    fn search<'a>(
        &'a self,
        text: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, SourceResult<Vec<FoundMessage>>>;

    /// People of the directory whose name or address starts with `text`.
    fn find_people<'a>(
        &'a self,
        text: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, SourceResult<Vec<Recipient>>>;

    /// The photo of the person at `address` (JPEG, PNG, GIF or WebP bytes), `None` when they
    /// have none.
    fn photo<'a>(&'a self, address: &'a str) -> BoxFuture<'a, SourceResult<Option<Vec<u8>>>> {
        let _ = address;
        Box::pin(async { Ok(None) })
    }

    /// What the mailbox and the directory know of the person at `address`, in the order to
    /// show it. Nothing for someone they do not know.
    fn person_details<'a>(&'a self, address: &'a str) -> BoxFuture<'a, SourceResult<Vec<Detail>>> {
        let _ = address;
        Box::pin(async { Ok(Vec::new()) })
    }

    /// The settings of the mailbox kept in `area`. One the server does not have is not
    /// there.
    fn settings(&self, area: Area) -> BoxFuture<'_, SourceResult<Settings>> {
        let _ = area;
        Box::pin(async { Ok(Settings::new()) })
    }

    /// Changes some settings of `area`, and leaves the others as they are.
    fn change_settings<'a>(
        &'a self,
        area: Area,
        changes: &'a Settings,
    ) -> BoxFuture<'a, SourceResult<()>> {
        let _ = (area, changes);
        Box::pin(async {
            Err(SourceError::Refused(
                "this mailbox has no settings to change".into(),
            ))
        })
    }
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

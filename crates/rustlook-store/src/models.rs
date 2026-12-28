//! What the cache stores. Ids named `id` are local row ids; `remote_id` is the server's.

use serde::{Deserialize, Serialize};

/// A mailbox the user signed in to. Never holds a credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: i64,
    pub address: String,
    pub display_name: String,
    /// The last session state seen, as `rustlook_bridge::SessionState` serializes it.
    pub session_state: String,
}

/// The folders every mailbox has, and all the others.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderKind {
    Inbox,
    Sent,
    Drafts,
    Archive,
    Deleted,
    Junk,
    #[default]
    Custom,
}

impl FolderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FolderKind::Inbox => "inbox",
            FolderKind::Sent => "sent",
            FolderKind::Drafts => "drafts",
            FolderKind::Archive => "archive",
            FolderKind::Deleted => "deleted",
            FolderKind::Junk => "junk",
            FolderKind::Custom => "custom",
        }
    }

    /// Unknown names are custom folders, so a newer cache never breaks an older build.
    pub fn parse(text: &str) -> FolderKind {
        match text {
            "inbox" => FolderKind::Inbox,
            "sent" => FolderKind::Sent,
            "drafts" => FolderKind::Drafts,
            "archive" => FolderKind::Archive,
            "deleted" => FolderKind::Deleted,
            "junk" => FolderKind::Junk,
            _ => FolderKind::Custom,
        }
    }
}

/// A folder as the server describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewFolder {
    pub remote_id: String,
    pub parent_remote_id: Option<String>,
    pub name: String,
    pub kind: FolderKind,
    pub total_count: i64,
    pub unread_count: i64,
}

/// A folder in the cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub id: i64,
    pub account_id: i64,
    pub remote_id: String,
    pub parent_remote_id: Option<String>,
    pub name: String,
    pub kind: FolderKind,
    pub total_count: i64,
    pub unread_count: i64,
    pub position: i64,
    /// Where the incremental sync of this folder stands.
    pub sync_cursor: Option<String>,
    pub synced_at: Option<i64>,
}

/// A sender or a recipient.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Recipient {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub address: String,
}

impl Recipient {
    pub fn new(name: impl Into<String>, address: impl Into<String>) -> Self {
        Recipient {
            name: name.into(),
            address: address.into(),
        }
    }

    /// The name, or the address when there is no name.
    pub fn label(&self) -> &str {
        if self.name.trim().is_empty() {
            &self.address
        } else {
            &self.name
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Importance {
    Low,
    #[default]
    Normal,
    High,
}

impl Importance {
    pub fn as_str(self) -> &'static str {
        match self {
            Importance::Low => "low",
            Importance::Normal => "normal",
            Importance::High => "high",
        }
    }

    pub fn parse(text: &str) -> Importance {
        match text {
            "low" => Importance::Low,
            "high" => Importance::High,
            _ => Importance::Normal,
        }
    }
}

/// What a message is to a calendar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum MessageKind {
    /// Mail like any other.
    #[default]
    Message,
    /// An invitation to a meeting, or the new version of one.
    Invitation,
    /// Somebody's answer to an invitation.
    Answer,
    /// A meeting that is called off.
    Cancellation,
}

impl MessageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            MessageKind::Message => "message",
            MessageKind::Invitation => "invitation",
            MessageKind::Answer => "answer",
            MessageKind::Cancellation => "cancellation",
        }
    }

    pub fn parse(text: &str) -> MessageKind {
        match text {
            "invitation" => MessageKind::Invitation,
            "answer" => MessageKind::Answer,
            "cancellation" => MessageKind::Cancellation,
            _ => MessageKind::Message,
        }
    }

    /// Whether the message is about a meeting.
    pub fn is_meeting(self) -> bool {
        self != MessageKind::Message
    }
}

/// Where someone stands with a meeting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// No answer yet, or not known.
    #[default]
    Unanswered,
    Organizer,
    Accepted,
    Tentative,
    /// Not attending, but kept posted.
    Followed,
    Declined,
}

/// The meeting a message is about. Times are Unix milliseconds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meeting {
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub all_day: bool,
    pub recurring: bool,
    pub location: String,
    pub organizer: Recipient,
    /// The answer of the owner of the mailbox. In somebody's answer: theirs.
    pub standing: Standing,
    /// A newer version of the invitation was sent since.
    pub out_of_date: bool,
    /// What else is in the calendar at that time.
    pub conflicts: Vec<String>,
    /// How many there are, which may be more than those named.
    pub conflict_count: usize,
    /// The new time somebody proposes in their answer: start and end.
    pub proposed: Option<(i64, i64)>,
    /// The page to join the meeting on, of a service Rustlook knows.
    pub join_url: Option<String>,
    /// Whether the message can be answered.
    pub can_answer: bool,
    /// Whether the answer can propose another time.
    pub can_propose: bool,
    /// Whether the meeting can be followed without attending it.
    pub can_follow: bool,
    /// Whether the meeting, called off, can be taken out of the calendar.
    pub can_remove: bool,
}

/// How the time of an event shows to others.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Busy {
    Free,
    Tentative,
    /// Busy, or not known.
    #[default]
    Busy,
    Away,
    /// Working, but not at the usual place.
    Elsewhere,
}

/// An event of the calendar, or one occurrence of a recurring one. Times are Unix
/// milliseconds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Event {
    pub remote_id: String,
    pub subject: String,
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub recurring: bool,
    /// Called off by its organizer, and still in the calendar.
    pub cancelled: bool,
    /// Whether others take part, as opposed to a note to oneself.
    pub meeting: bool,
    pub busy: Busy,
    /// The answer of the owner of the mailbox.
    pub standing: Standing,
    pub location: String,
    pub organizer: Recipient,
    /// The page to join the meeting on, of a service Rustlook knows.
    pub join_url: Option<String>,
}

/// Somebody invited to an event, with their answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Attendee {
    pub person: Recipient,
    pub optional: bool,
    pub standing: Standing,
}

/// What is only known of an event once it was opened.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EventDetails {
    pub attendees: Vec<Attendee>,
    /// The text the organizer wrote in the event, without its layout.
    pub notes: String,
    /// The place and the organizer, for when the calendar did not list them.
    pub location: String,
    pub organizer: Recipient,
    /// The page to join the meeting on, when only the event itself says it.
    pub join_url: Option<String>,
}

/// The header of a message as the server lists it. The body comes separately, on demand.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewMessage {
    pub remote_id: String,
    pub conversation_id: Option<String>,
    pub sender: Recipient,
    pub to: Vec<Recipient>,
    pub cc: Vec<Recipient>,
    pub bcc: Vec<Recipient>,
    pub subject: String,
    pub preview: String,
    pub received_at: Option<i64>,
    pub sent_at: Option<i64>,
    pub is_read: bool,
    pub is_flagged: bool,
    pub is_draft: bool,
    pub importance: Importance,
    pub categories: Vec<String>,
    pub has_attachments: bool,
    pub size: i64,
    pub change_key: Option<String>,
    /// Whether the sender belongs to the mailbox's own organization, as the server says.
    pub sender_internal: bool,
    /// What the message is to a calendar. `None` as long as the server did not say.
    pub kind: Option<MessageKind>,
}

/// A message header in the cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub id: i64,
    pub account_id: i64,
    pub folder_id: i64,
    pub remote_id: String,
    pub conversation_id: Option<String>,
    pub sender: Recipient,
    pub to: Vec<Recipient>,
    pub cc: Vec<Recipient>,
    pub bcc: Vec<Recipient>,
    pub subject: String,
    pub preview: String,
    pub received_at: Option<i64>,
    pub sent_at: Option<i64>,
    pub is_read: bool,
    pub is_flagged: bool,
    pub is_draft: bool,
    pub importance: Importance,
    pub categories: Vec<String>,
    pub has_attachments: bool,
    pub size: i64,
    pub change_key: Option<String>,
    /// Whether the body is in the cache.
    pub has_body: bool,
    /// Whether the sender belongs to the mailbox's own organization, as the server says.
    pub sender_internal: bool,
    /// What the message is to a calendar. `None` as long as the server did not say.
    pub kind: Option<MessageKind>,
}

/// The body of a message, once it was fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageBody {
    pub html: String,
    /// The text of the body, as indexed for the search.
    pub text: String,
    pub fetched_at: i64,
    /// The body as its sender styled it, for a view that can draw HTML. `None` for a body
    /// cached before Rustlook kept it.
    pub rich: Option<String>,
    /// Whether the message itself said if its sender is a colleague (see
    /// [`Message::sender_internal`]).
    pub sender_checked: bool,
    /// Whether [`Message::kind`] is known.
    pub kind_known: bool,
}

/// A file attached to a message, as the server describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewAttachment {
    pub remote_id: String,
    pub name: String,
    pub mime_type: String,
    pub size: i64,
    pub is_inline: bool,
    pub content_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub id: i64,
    pub message_id: i64,
    pub remote_id: String,
    pub name: String,
    pub mime_type: String,
    pub size: i64,
    pub is_inline: bool,
    pub content_id: Option<String>,
    /// Where the downloaded file is cached.
    pub local_path: Option<String>,
}

/// What a batch of messages changed in the cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpsertStats {
    pub inserted: usize,
    pub updated: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutboxState {
    Pending,
    InFlight,
    Failed,
}

impl OutboxState {
    pub fn as_str(self) -> &'static str {
        match self {
            OutboxState::Pending => "pending",
            OutboxState::InFlight => "in_flight",
            OutboxState::Failed => "failed",
        }
    }

    pub fn parse(text: &str) -> OutboxState {
        match text {
            "in_flight" => OutboxState::InFlight,
            "failed" => OutboxState::Failed,
            _ => OutboxState::Pending,
        }
    }
}

/// A local action waiting for the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxEntry {
    pub id: i64,
    pub account_id: i64,
    /// What to do, e.g. `mark_read`. The meaning belongs to `rustlook-core`.
    pub kind: String,
    /// The arguments and what is needed to undo the action locally, as JSON.
    pub payload: String,
    pub state: OutboxState,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub created_at: i64,
    pub next_attempt_at: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_kinds_round_trip_and_unknown_ones_are_custom() {
        for kind in [
            FolderKind::Inbox,
            FolderKind::Sent,
            FolderKind::Drafts,
            FolderKind::Archive,
            FolderKind::Deleted,
            FolderKind::Junk,
            FolderKind::Custom,
        ] {
            assert_eq!(FolderKind::parse(kind.as_str()), kind);
        }
        assert_eq!(FolderKind::parse("scheduled"), FolderKind::Custom);
    }

    #[test]
    fn importance_and_outbox_state_round_trip() {
        for importance in [Importance::Low, Importance::Normal, Importance::High] {
            assert_eq!(Importance::parse(importance.as_str()), importance);
        }
        for state in [
            OutboxState::Pending,
            OutboxState::InFlight,
            OutboxState::Failed,
        ] {
            assert_eq!(OutboxState::parse(state.as_str()), state);
        }
    }

    #[test]
    fn a_recipient_without_name_shows_its_address() {
        assert_eq!(Recipient::new("Ada", "ada@example.com").label(), "Ada");
        assert_eq!(
            Recipient::new("  ", "ada@example.com").label(),
            "ada@example.com"
        );
    }
}

//! The mailbox behind Outlook Web, through the bridge.
//!
//! This is where the answers of `rustlook_bridge::owa` become what the cache stores. The
//! calls that change the mailbox are refused here unless they are allowed, and the app only
//! allows those that were checked on a real mailbox with its owner watching ([`PROVEN`], which
//! names the one exception).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use rustlook_bridge::engine::BoxFuture;
use rustlook_bridge::owa::body::{BodyText, MessageDetails};
use rustlook_bridge::owa::calendar;
use rustlook_bridge::owa::folders::Folder as OwaFolder;
use rustlook_bridge::owa::items::{MessageSummary, Person};
use rustlook_bridge::owa::meetings::{self, ItemKind, MeetingDetails};
use rustlook_bridge::owa::write::{self, ItemRef, ResponseKind};
use rustlook_bridge::{Bridge, BridgeError, LiveBridge, Request, SessionState, owa};
use rustlook_store::{
    Attendee, Busy, Event, FolderKind, Importance, Meeting, MessageKind, NewAttachment, NewFolder,
    NewMessage, Recipient, Standing,
};

use crate::compose::{CarriedFile, ComposeKind, OutgoingMessage};
use crate::html::Document;
use crate::meetings::{MeetingAnswer, MeetingReply};
use crate::source::{
    Area, BodyContent, Detail, FetchedBody, FetchedEvent, FoundMessage, MailSource, Mailbox,
    MessagePage, Recipients, SavedDraft, Session, Settings, SourceError, SourceResult, WriteKind,
};

/// How long the user gets to sign in once the browser window is shown.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Folders of the server that are of no use in a mail client.
const HIDDEN_FOLDERS: [&str; 4] = ["syncissues", "conflicts", "localfailures", "serverfailures"];

fn kind_of(distinguished: Option<&str>) -> FolderKind {
    match distinguished {
        Some("inbox") => FolderKind::Inbox,
        Some("drafts") => FolderKind::Drafts,
        Some("sentitems") => FolderKind::Sent,
        Some("deleteditems") => FolderKind::Deleted,
        Some("junkemail") => FolderKind::Junk,
        Some("archive") => FolderKind::Archive,
        _ => FolderKind::Custom,
    }
}

/// Where a folder goes among its siblings: the well-known ones first, in the usual order.
fn rank(kind: FolderKind) -> u8 {
    match kind {
        FolderKind::Inbox => 0,
        FolderKind::Drafts => 1,
        FolderKind::Sent => 2,
        FolderKind::Deleted => 3,
        FolderKind::Junk => 4,
        FolderKind::Archive => 5,
        FolderKind::Custom => 6,
    }
}

/// The mail folders of the tree, parents before their children, ready for the folder pane.
pub fn mail_folders(root_id: &str, folders: &[OwaFolder]) -> Vec<NewFolder> {
    let hidden = |folder: &OwaFolder| {
        !folder.holds_mail()
            || folder
                .distinguished
                .as_deref()
                .is_some_and(|name| HIDDEN_FOLDERS.contains(&name))
    };
    let mut children: HashMap<&str, Vec<&OwaFolder>> = HashMap::new();
    for folder in folders.iter().filter(|folder| !hidden(folder)) {
        let parent = folder.parent_id.as_deref().unwrap_or(root_id);
        children.entry(parent).or_default().push(folder);
    }
    for siblings in children.values_mut() {
        siblings.sort_by_key(|folder| {
            (
                rank(kind_of(folder.distinguished.as_deref())),
                folder.display_name.to_lowercase(),
            )
        });
    }
    let mut ordered = Vec::new();
    // Depth first from the root: what hangs under a hidden folder is never reached.
    let mut pending: Vec<&OwaFolder> = children
        .get(root_id)
        .map(|top| top.iter().rev().copied().collect())
        .unwrap_or_default();
    while let Some(folder) = pending.pop() {
        ordered.push(NewFolder {
            remote_id: folder.id.clone(),
            parent_remote_id: folder.parent_id.clone().filter(|parent| parent != root_id),
            name: folder.display_name.clone(),
            kind: kind_of(folder.distinguished.as_deref()),
            total_count: folder.total_count,
            unread_count: folder.unread_count,
        });
        if let Some(below) = children.get(folder.id.as_str()) {
            pending.extend(below.iter().rev().copied());
        }
    }
    ordered
}

fn recipient(person: Person) -> Recipient {
    Recipient::new(person.name, person.address)
}

fn message_kind(kind: ItemKind) -> MessageKind {
    match kind {
        ItemKind::Message => MessageKind::Message,
        ItemKind::Request => MessageKind::Invitation,
        ItemKind::Response => MessageKind::Answer,
        ItemKind::Cancellation => MessageKind::Cancellation,
    }
}

fn standing(standing: meetings::Standing) -> Standing {
    match standing {
        meetings::Standing::Unanswered => Standing::Unanswered,
        meetings::Standing::Organizer => Standing::Organizer,
        meetings::Standing::Accepted => Standing::Accepted,
        meetings::Standing::Tentative => Standing::Tentative,
        meetings::Standing::Followed => Standing::Followed,
        meetings::Standing::Declined => Standing::Declined,
    }
}

/// The event as the cache stores it.
fn event(event: calendar::Event) -> Event {
    Event {
        remote_id: event.id,
        subject: event.subject,
        start: event.start,
        end: event.end,
        all_day: event.all_day,
        recurring: event.recurring,
        cancelled: event.cancelled,
        meeting: event.meeting,
        busy: match event.busy {
            calendar::Busy::Free => Busy::Free,
            calendar::Busy::Tentative => Busy::Tentative,
            calendar::Busy::Busy => Busy::Busy,
            calendar::Busy::Away => Busy::Away,
            calendar::Busy::Elsewhere => Busy::Elsewhere,
        },
        standing: standing(event.standing),
        location: event.location,
        organizer: recipient(event.organizer),
        join_url: event.join_url,
    }
}

/// The meeting as the cache stores it.
fn meeting(details: MeetingDetails) -> Meeting {
    Meeting {
        start: details.start,
        end: details.end,
        all_day: details.all_day,
        recurring: details.recurring,
        location: details.location,
        organizer: recipient(details.organizer),
        standing: standing(details.standing),
        out_of_date: details.out_of_date,
        conflicts: details.conflicts,
        conflict_count: details.conflict_count,
        proposed: details.proposed,
        join_url: details.join_url,
        can_answer: details.possible.answer,
        can_propose: details.possible.propose_time,
        can_follow: details.possible.follow,
        can_remove: details.possible.remove,
    }
}

/// A line of the server's list as the cache stores it.
pub fn new_message(summary: MessageSummary) -> NewMessage {
    // The list only has the display names of the recipients; the addresses come with the body.
    let to = summary
        .display_to
        .split(';')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| Recipient::new(name, ""))
        .collect();
    NewMessage {
        remote_id: summary.id,
        conversation_id: summary.conversation_id,
        sender: recipient(summary.from),
        to,
        cc: Vec::new(),
        bcc: Vec::new(),
        subject: summary.subject,
        preview: summary.preview,
        received_at: summary.received_at,
        sent_at: summary.sent_at,
        is_read: summary.is_read,
        is_flagged: summary.is_flagged,
        is_draft: summary.is_draft,
        importance: match summary.importance.as_str() {
            "High" => Importance::High,
            "Low" => Importance::Low,
            _ => Importance::Normal,
        },
        categories: Vec::new(),
        has_attachments: summary.has_attachments,
        size: summary.size,
        change_key: summary.change_key,
        sender_internal: summary.from_internal,
        kind: summary.kind.map(message_kind),
    }
}

/// The details of a message as the engine takes them.
pub fn fetched_body(details: MessageDetails) -> FetchedBody {
    let people = |people: Vec<Person>| people.into_iter().map(recipient).collect();
    FetchedBody {
        content: match details.body {
            BodyText::Html(html) => BodyContent::Html(html),
            BodyText::Plain(text) => BodyContent::Text(text),
        },
        attachments: details
            .attachments
            .into_iter()
            .map(|attachment| NewAttachment {
                remote_id: attachment.id,
                name: attachment.name,
                mime_type: attachment.content_type,
                size: attachment.size,
                is_inline: attachment.is_inline,
                content_id: attachment.content_id,
            })
            .collect(),
        recipients: Some(Recipients {
            to: people(details.to),
            cc: people(details.cc),
            bcc: people(details.bcc),
        }),
        sender_internal: details.from_internal,
        kind: message_kind(details.kind),
    }
}

pub use crate::source::Writes;

/// The kinds of writes whose requests have run on a real mailbox, with its owner watching,
/// and did what they should. The app never writes anything else to Outlook Web, whatever
/// the settings ask for. A kind joins this list in the commit that records its trial.
///
/// 2026-12-16, macOS, `rustlook-dev write-check` run by the owner of the mailbox: drafts
/// (create, edit, discard), marks (read, unread, flag, unflag), moves (to the archive and
/// back, delete to the deleted items) and sending to oneself (received, copy kept).
///
/// 2026-12-17, macOS, `rustlook-dev write-check --drafts --attachments --send-to-self
/// --moves`, run with the owner's consent: files (`CreateAttachment`) are added to a draft,
/// adding them again adds nothing, they stay through a move, and the message sent to oneself
/// arrives with its file.
///
/// 2026-12-26, macOS, `rustlook-dev write-check --settings`, run with the owner's consent:
/// one setting of each area (messages, display, view, calendar, junk mail) is changed, read
/// back, and put back, and the others stay as they were.
///
/// The automatic replies have only been read there so far.
///
/// `meetings` is the one exception to the rule: on 2026-12-27 the owner of the project chose
/// to allow it before its trial. No answer to an invitation has run on a real mailbox yet, and
/// `rustlook-dev write-check --meetings` still has to try them.
pub const PROVEN: Writes = Writes {
    marks: true,
    moves: true,
    drafts: true,
    send: true,
    attachments: true,
    settings: true,
    replies: false,
    meetings: true,
};

/// Whether replies and forwards made from their original (`ReplyToItem`, `ReplyAllToItem`,
/// `ForwardItem`) have run on a real mailbox, with its owner watching, and did what they
/// should. The app would save them as new messages that quote the original otherwise.
///
/// 2026-12-18, macOS, `rustlook-dev write-check --drafts --attachments --send-to-self
/// --replies --moves`, run by the owner of the mailbox: a reply, a reply to all and a forward
/// are drafts of the conversation of their original, with the recipients and the quote they
/// were given and nothing else; the forward has the file of its original; a recipient taken
/// out stays out; the reply sent to oneself arrives in the conversation.
pub const THREADED_REPLIES_PROVEN: bool = true;

/// `wanted`, limited to what is [`PROVEN`].
pub fn proven(wanted: Writes) -> Writes {
    wanted.and(PROVEN)
}

/// A mailbox of Outlook Web, read through a [`Bridge`]. It only reads unless it is allowed
/// some [`Writes`].
pub struct OwaSource {
    bridge: Arc<dyn Bridge>,
    writes: Writes,
    threaded_replies: bool,
}

/// What a reply or a forward starts from, as the server has it now.
struct Reference {
    kind: ResponseKind,
    item: ItemRef,
    files: Vec<CarriedFile>,
}

impl OwaSource {
    /// A source that only reads.
    pub fn new(bridge: Arc<dyn Bridge>) -> Self {
        OwaSource {
            bridge,
            writes: Writes::NONE,
            threaded_replies: false,
        }
    }

    /// The same source, allowed to make `writes`.
    pub fn allowing(mut self, writes: Writes) -> Self {
        self.writes = writes;
        self
    }

    /// The same source, making replies and forwards from their original when `threaded`. They
    /// are new messages that quote it otherwise.
    pub fn threading_replies(mut self, threaded: bool) -> Self {
        self.threaded_replies = threaded;
        self
    }

    /// A message in its current version, with the answer that has the rest of it. Asked now,
    /// not taken from the cache: reading a message is enough to change its version.
    async fn current(
        &self,
        remote_id: &str,
    ) -> Result<(Option<ItemRef>, serde_json::Value), BridgeError> {
        let request = owa::body::get_item_request(remote_id);
        let answer = self.bridge.send(request).await?.body;
        Ok((write::parse_written_item(&answer)?, answer))
    }

    /// The message about a meeting to act on, once that is allowed.
    async fn meeting_message(&self, remote_id: &str) -> SourceResult<ItemRef> {
        if !self.writes.meetings {
            return not_enabled();
        }
        let (item, _) = self.current(remote_id).await?;
        item.ok_or_else(|| SourceError::Refused("the message is gone".into()))
    }

    /// Looks up the message that `message` answers or forwards. `None` when there is none.
    async fn reference(&self, message: &OutgoingMessage) -> Result<Option<Reference>, BridgeError> {
        let kind = match message.kind {
            ComposeKind::New => return Ok(None),
            ComposeKind::Reply => ResponseKind::Reply,
            ComposeKind::ReplyAll => ResponseKind::ReplyAll,
            ComposeKind::Forward => ResponseKind::Forward,
        };
        let Some(original) = &message.reference else {
            return Ok(None);
        };
        let (Some(item), answer) = self.current(original).await? else {
            return Ok(None);
        };
        let files = match kind {
            ResponseKind::Forward => owa::body::parse_item(&answer)?
                .attachments
                .into_iter()
                .filter(|file| !file.is_inline)
                .map(|file| CarriedFile {
                    name: file.name,
                    size: u64::try_from(file.size).unwrap_or_default(),
                })
                .collect(),
            ResponseKind::Reply | ResponseKind::ReplyAll => Vec::new(),
        };
        Ok(Some(Reference { kind, item, files }))
    }

    /// Makes the draft of a reply or a forward from its original. `None` when there is no
    /// original to make it from.
    async fn create_response(
        &self,
        message: &OutgoingMessage,
    ) -> Result<Option<SavedDraft>, BridgeError> {
        let Some(reference) = self.reference(message).await? else {
            return Ok(None);
        };
        let request =
            write::create_response_request(reference.kind, &reference.item, &outgoing(message));
        let answer = self.bridge.send(request).await?.body;
        let written = write::parse_written_item(&answer)?.ok_or_else(|| {
            BridgeError::Decode("Outlook Web did not say which draft it created".into())
        })?;
        Ok(Some(SavedDraft {
            remote_id: written.id,
            change_key: written.change_key,
            threaded: true,
            carried: reference.files,
        }))
    }

    /// Sends a request that changes the mailbox, when `allowed`.
    async fn write(&self, allowed: bool, request: Request) -> SourceResult<serde_json::Value> {
        if !allowed {
            return not_enabled();
        }
        Ok(self.bridge.send(request).await?.body)
    }
}

fn not_enabled<T>() -> SourceResult<T> {
    Err(SourceError::Refused(
        "changing the mailbox through Outlook Web is not enabled yet".into(),
    ))
}

fn person(recipient: &Recipient) -> Person {
    Person {
        name: recipient.name.clone(),
        address: recipient.address.clone(),
    }
}

fn outgoing(message: &OutgoingMessage) -> write::Outgoing {
    let people = |recipients: &[Recipient]| recipients.iter().map(person).collect();
    write::Outgoing {
        subject: message.subject.clone(),
        html: message.html.clone(),
        to: people(&message.to),
        cc: people(&message.cc),
        bcc: people(&message.bcc),
    }
}

fn item(remote_id: &str) -> ItemRef {
    ItemRef {
        id: remote_id.to_owned(),
        change_key: None,
    }
}

impl MailSource for OwaSource {
    fn mailbox(&self) -> BoxFuture<'_, SourceResult<Mailbox>> {
        Box::pin(async move {
            let owner = owa::whoami(&*self.bridge).await?;
            Ok(Mailbox {
                address: owner.address,
                display_name: owner.display_name,
            })
        })
    }

    fn folders(&self) -> BoxFuture<'_, SourceResult<Vec<NewFolder>>> {
        Box::pin(async move {
            let tree = owa::folders::folders(&*self.bridge).await?;
            Ok(mail_folders(&tree.root_id, &tree.folders))
        })
    }

    fn messages<'a>(
        &'a self,
        folder_remote_id: &'a str,
        offset: usize,
        limit: usize,
    ) -> BoxFuture<'a, SourceResult<MessagePage>> {
        Box::pin(async move {
            let page = owa::items::messages(&*self.bridge, folder_remote_id, offset, limit).await?;
            Ok(MessagePage {
                messages: page.messages.into_iter().map(new_message).collect(),
            })
        })
    }

    fn body<'a>(&'a self, remote_id: &'a str) -> BoxFuture<'a, SourceResult<FetchedBody>> {
        Box::pin(async move {
            let details = owa::body::details(&*self.bridge, remote_id).await?;
            Ok(fetched_body(details))
        })
    }

    fn attachment<'a>(
        &'a self,
        _message_remote_id: &'a str,
        attachment_remote_id: &'a str,
    ) -> BoxFuture<'a, SourceResult<Vec<u8>>> {
        Box::pin(async move {
            Ok(owa::attachments::attachment(&*self.bridge, attachment_remote_id).await?)
        })
    }

    fn set_read<'a>(
        &'a self,
        remote_ids: &'a [String],
        read: bool,
    ) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            for remote_id in remote_ids {
                let request = write::set_read_request(&item(remote_id), read);
                let answer = self.write(self.writes.marks, request).await?;
                write::parse_written_item(&answer)?;
            }
            Ok(())
        })
    }

    fn set_flagged<'a>(
        &'a self,
        remote_ids: &'a [String],
        flagged: bool,
    ) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            for remote_id in remote_ids {
                let request = write::set_flag_request(&item(remote_id), flagged);
                let answer = self.write(self.writes.marks, request).await?;
                write::parse_written_item(&answer)?;
            }
            Ok(())
        })
    }

    fn move_messages<'a>(
        &'a self,
        remote_ids: &'a [String],
        to_folder_remote_id: &'a str,
    ) -> BoxFuture<'a, SourceResult<Vec<Option<String>>>> {
        Box::pin(async move {
            let request = write::move_items_request(remote_ids, to_folder_remote_id);
            let answer = self.write(self.writes.moves, request).await?;
            Ok(write::parse_moved_items(&answer, remote_ids.len())?)
        })
    }

    fn delete_messages<'a>(&'a self, remote_ids: &'a [String]) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            let request = write::delete_items_request(remote_ids);
            let answer = self.write(self.writes.moves, request).await?;
            owa::ews::response_messages(&answer)?;
            Ok(())
        })
    }

    /// Rustlook never deletes for good from Outlook Web: the deleted items are emptied in
    /// Outlook, or by the retention rules of the organization.
    fn deletes_for_good(&self) -> bool {
        false
    }

    fn discard_draft<'a>(&'a self, remote_id: &'a str) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            // The right to write drafts covers throwing one's own draft away.
            let request = write::delete_items_request(std::slice::from_ref(&remote_id.to_owned()));
            let answer = self.write(self.writes.drafts, request).await?;
            owa::ews::response_messages(&answer)?;
            Ok(())
        })
    }

    fn save_draft<'a>(
        &'a self,
        message: &'a OutgoingMessage,
    ) -> BoxFuture<'a, SourceResult<SavedDraft>> {
        Box::pin(async move {
            if !self.writes.drafts {
                return not_enabled();
            }
            if self.threaded_replies && message.remote_id.is_none() {
                match self.create_response(message).await {
                    Ok(Some(saved)) => return Ok(saved),
                    Ok(None) => {}
                    // Refused, so nothing was created: the original is gone, for instance.
                    // What was typed matters more than the conversation it belongs to. Any
                    // other failure may have left a draft behind and is told as it is.
                    Err(error @ BridgeError::Service { .. }) => {
                        tracing::warn!(%error, "the draft is saved as a new message");
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            // Files go to the draft when it is sent (see `attach_files`): saving it, every
            // few seconds while it is written, only writes its text.
            let content = outgoing(message);
            let request = match &message.remote_id {
                Some(remote_id) => write::update_draft_request(
                    &ItemRef {
                        id: remote_id.clone(),
                        change_key: message.change_key.clone(),
                    },
                    &content,
                ),
                None => write::create_draft_request(&content),
            };
            let answer = self.write(true, request).await?;
            let written = write::parse_written_item(&answer)?;
            match (written, &message.remote_id) {
                (Some(written), _) => Ok(SavedDraft {
                    remote_id: written.id,
                    change_key: written.change_key,
                    ..SavedDraft::default()
                }),
                // An update that gives no item back left the draft where it was.
                (None, Some(remote_id)) => Ok(SavedDraft {
                    remote_id: remote_id.clone(),
                    ..SavedDraft::default()
                }),
                (None, None) => Err(SourceError::Refused(
                    "Outlook Web did not say which draft it created".into(),
                )),
            }
        })
    }

    fn attach_files<'a>(
        &'a self,
        message: &'a OutgoingMessage,
    ) -> BoxFuture<'a, SourceResult<Option<String>>> {
        Box::pin(async move {
            if message.attachments.is_empty() {
                return Ok(message.change_key.clone());
            }
            if !self.writes.attachments {
                return Err(SourceError::Refused(
                    "sending files through Outlook Web is not enabled yet".into(),
                ));
            }
            let Some(remote_id) = &message.remote_id else {
                return Err(SourceError::Refused("the draft was never saved".into()));
            };
            // What the draft already has, by name: a send that failed half-way, or a draft
            // reopened, must not get its files twice.
            let details = owa::body::details(&*self.bridge, remote_id).await?;
            let mut on_server: Vec<String> = details
                .attachments
                .into_iter()
                .filter(|file| !file.is_inline)
                .map(|file| file.name)
                .collect();
            // A file of the forwarded message is not the one the user added, even when both
            // have the same name.
            for file in &message.carried {
                if let Some(position) = on_server.iter().position(|name| *name == file.name) {
                    on_server.remove(position);
                }
            }
            let mut change_key = message.change_key.clone();
            for file in &message.attachments {
                if let Some(position) = on_server.iter().position(|name| *name == file.name) {
                    on_server.remove(position);
                    continue;
                }
                // At most the limit of a message (25 MB), read once, at the send.
                let content = std::fs::read(&file.path).map_err(|error| {
                    SourceError::Refused(format!("{} cannot be read: {error}", file.name))
                })?;
                let draft = ItemRef {
                    id: remote_id.clone(),
                    change_key: change_key.clone(),
                };
                let request = write::create_attachment_request(
                    &draft,
                    &write::FileToAttach {
                        name: &file.name,
                        content_type: &file.mime_type,
                        content: &content,
                    },
                );
                let answer = self.write(true, request).await?;
                if let Some(written) = write::parse_created_attachment(&answer)? {
                    change_key = written.change_key;
                }
            }
            Ok(change_key)
        })
    }

    fn send_draft<'a>(&'a self, message: &'a OutgoingMessage) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            if !self.writes.send {
                return not_enabled();
            }
            let Some(remote_id) = &message.remote_id else {
                return Err(SourceError::Refused("the draft was never saved".into()));
            };
            let change_key = self.attach_files(message).await?;
            let draft = ItemRef {
                id: remote_id.clone(),
                change_key,
            };
            let request = write::send_draft_request(&draft, &outgoing(message));
            let answer = self.write(true, request).await?;
            write::parse_written_item(&answer)?;
            Ok(())
        })
    }

    fn meeting<'a>(&'a self, remote_id: &'a str) -> BoxFuture<'a, SourceResult<Meeting>> {
        Box::pin(async move { Ok(meeting(meetings::meeting(&*self.bridge, remote_id).await?)) })
    }

    fn events<'a>(&'a self, from: i64, to: i64) -> BoxFuture<'a, SourceResult<Vec<Event>>> {
        Box::pin(async move {
            let events = calendar::view(&*self.bridge, from, to).await?;
            Ok(events.into_iter().map(event).collect())
        })
    }

    fn event<'a>(&'a self, remote_id: &'a str) -> BoxFuture<'a, SourceResult<FetchedEvent>> {
        Box::pin(async move {
            let details = calendar::details(&*self.bridge, remote_id).await?;
            Ok(FetchedEvent {
                attendees: details
                    .attendees
                    .into_iter()
                    .map(|attendee| Attendee {
                        person: recipient(attendee.person),
                        optional: attendee.optional,
                        standing: standing(attendee.standing),
                    })
                    .collect(),
                location: details.location,
                organizer: recipient(details.organizer),
                join_url: details.join_url,
                notes: match details.notes {
                    Some(calendar::Notes::Html(html)) => BodyContent::Html(html),
                    Some(calendar::Notes::Text(text)) => BodyContent::Text(text),
                    None => BodyContent::default(),
                },
            })
        })
    }

    fn answer_meeting<'a>(
        &'a self,
        remote_id: &'a str,
        reply: &'a MeetingReply,
    ) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            let invitation = self.meeting_message(remote_id).await?;
            let comment = reply.comment.trim();
            // What was typed is text: it is written so, whatever it looks like.
            let html = (!comment.is_empty()).then(|| Document::from_plain_text(comment).to_html());
            let request = write::answer_meeting_request(
                &invitation,
                match reply.answer {
                    MeetingAnswer::Accept => write::MeetingAnswer::Accept,
                    MeetingAnswer::Tentative => write::MeetingAnswer::Tentative,
                    MeetingAnswer::Follow => write::MeetingAnswer::Follow,
                    MeetingAnswer::Decline => write::MeetingAnswer::Decline,
                },
                html.as_deref(),
                reply.proposed,
                reply.notify,
            )?;
            let answer = self.write(self.writes.meetings, request).await?;
            owa::ews::check_flat_answer(&answer)?;
            Ok(())
        })
    }

    fn remove_meeting<'a>(&'a self, remote_id: &'a str) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            let cancellation = self.meeting_message(remote_id).await?;
            let request = write::remove_meeting_request(&cancellation);
            let answer = self.write(self.writes.meetings, request).await?;
            owa::ews::response_messages(&answer)?;
            Ok(())
        })
    }

    fn search<'a>(
        &'a self,
        text: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, SourceResult<Vec<FoundMessage>>> {
        Box::pin(async move {
            let found = owa::search::search(&*self.bridge, text, limit).await?;
            Ok(found
                .into_iter()
                .filter_map(|summary| {
                    Some(FoundMessage {
                        folder_remote_id: summary.folder_id.clone()?,
                        message: new_message(summary),
                    })
                })
                .collect())
        })
    }

    fn find_people<'a>(
        &'a self,
        text: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, SourceResult<Vec<Recipient>>> {
        Box::pin(async move {
            let people = owa::people::people(&*self.bridge, text, limit).await?;
            Ok(people.into_iter().map(recipient).collect())
        })
    }

    fn photo<'a>(&'a self, address: &'a str) -> BoxFuture<'a, SourceResult<Option<Vec<u8>>>> {
        Box::pin(async move { Ok(owa::photos::photo(&*self.bridge, address).await?) })
    }

    fn person_details<'a>(&'a self, address: &'a str) -> BoxFuture<'a, SourceResult<Vec<Detail>>> {
        Box::pin(async move { Ok(owa::personas::persona(&*self.bridge, address).await?) })
    }

    fn settings(&self, area: Area) -> BoxFuture<'_, SourceResult<Settings>> {
        Box::pin(async move { Ok(owa::settings::settings(&*self.bridge, area).await?) })
    }

    fn change_settings<'a>(
        &'a self,
        area: Area,
        changes: &'a Settings,
    ) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            if !self.writes.allows(WriteKind::of_settings(area)) {
                return not_enabled();
            }
            Ok(owa::settings::change(&*self.bridge, area, changes).await?)
        })
    }
}

/// The session of the real bridge: the browser engine and the Microsoft sign-in.
impl Session for LiveBridge {
    fn connect(&self) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async move { Ok(self.start().await? == SessionState::SignedIn) })
    }

    fn sign_in(&self) -> BoxFuture<'_, SourceResult<()>> {
        Box::pin(async move { Ok(LiveBridge::sign_in(self, SIGN_IN_TIMEOUT).await?) })
    }

    fn disconnect(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Err(error) = self.shutdown().await {
                tracing::warn!(%error, "the engine did not stop cleanly");
            }
        })
    }

    fn forget(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Err(error) = self.forget_session().await {
                tracing::warn!(%error, "the session could not be deleted");
            }
        })
    }
}

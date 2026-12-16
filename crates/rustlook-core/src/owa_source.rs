//! The mailbox behind Outlook Web, through the bridge.
//!
//! This is where the answers of `rustlook_bridge::owa` become what the cache stores. For now
//! the mailbox is only read: the calls that change it are refused here, and stay refused
//! until each of them has been checked on a real mailbox with its owner watching.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use rustlook_bridge::engine::BoxFuture;
use rustlook_bridge::owa::body::{BodyText, MessageDetails};
use rustlook_bridge::owa::folders::Folder as OwaFolder;
use rustlook_bridge::owa::items::{MessageSummary, Person};
use rustlook_bridge::{Bridge, LiveBridge, SessionState, owa};
use rustlook_store::{FolderKind, Importance, NewAttachment, NewFolder, NewMessage, Recipient};

use crate::compose::OutgoingMessage;
use crate::source::{
    BodyContent, FetchedBody, FoundMessage, MailSource, Mailbox, MessagePage, Recipients,
    SavedDraft, Session, SourceError, SourceResult,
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
    }
}

/// A mailbox of Outlook Web, read through a [`Bridge`].
pub struct OwaSource {
    bridge: Arc<dyn Bridge>,
}

impl OwaSource {
    pub fn new(bridge: Arc<dyn Bridge>) -> Self {
        OwaSource { bridge }
    }
}

fn not_enabled<T>() -> SourceResult<T> {
    Err(SourceError::Refused(
        "changing the mailbox through Outlook Web is not enabled yet".into(),
    ))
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

    fn attachment<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, SourceResult<Vec<u8>>> {
        Box::pin(async {
            Err(SourceError::Refused(
                "downloading attachments from Outlook Web is not wired yet".into(),
            ))
        })
    }

    fn set_read<'a>(&'a self, _: &'a [String], _: bool) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async { not_enabled() })
    }

    fn set_flagged<'a>(&'a self, _: &'a [String], _: bool) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async { not_enabled() })
    }

    fn move_messages<'a>(
        &'a self,
        _: &'a [String],
        _: &'a str,
    ) -> BoxFuture<'a, SourceResult<Vec<Option<String>>>> {
        Box::pin(async { not_enabled() })
    }

    fn delete_messages<'a>(&'a self, _: &'a [String]) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async { not_enabled() })
    }

    fn save_draft<'a>(&'a self, _: &'a OutgoingMessage) -> BoxFuture<'a, SourceResult<SavedDraft>> {
        Box::pin(async { not_enabled() })
    }

    fn send_draft<'a>(&'a self, _: &'a str) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async { not_enabled() })
    }

    fn search<'a>(
        &'a self,
        _: &'a str,
        _: usize,
    ) -> BoxFuture<'a, SourceResult<Vec<FoundMessage>>> {
        // The search of Outlook Web is not wired yet: the cache answers alone.
        Box::pin(async { Ok(Vec::new()) })
    }

    fn find_people<'a>(
        &'a self,
        _: &'a str,
        _: usize,
    ) -> BoxFuture<'a, SourceResult<Vec<Recipient>>> {
        // The directory search of Outlook Web is not wired yet: the cache completes alone.
        Box::pin(async { Ok(Vec::new()) })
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
}

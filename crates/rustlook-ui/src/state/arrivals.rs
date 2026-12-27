//! New mail, for what tells the user about it outside the window, and the way back from there
//! to a message.

use gpui_kit::Context;
use rustlook_core::store::{FolderKind, Message};

use super::{AppState, StateEvent};

/// What to show of a mailbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The mailbox as it was left.
    AsLeft,
    Inbox,
    /// This message, open, in its folder.
    Message(i64),
}

impl AppState {
    /// Announces the mail that came since the last time.
    pub(super) fn tell_arrivals(&mut self, cx: &mut Context<Self>) {
        match self.engine.take_arrivals() {
            Ok(arrived) if arrived.is_empty() => {}
            Ok(arrived) => cx.emit(StateEvent::MailArrived(arrived)),
            Err(error) => tracing::warn!(%error, "new mail could not be told"),
        }
    }

    /// Whether the list shows the inbox.
    pub fn lists_inbox(&self) -> bool {
        self.search.is_none()
            && self
                .folder()
                .is_some_and(|folder| folder.kind == FolderKind::Inbox)
    }

    /// How many messages of the inbox are unread.
    pub fn inbox_unread(&self) -> i64 {
        self.folder_of_kind(FolderKind::Inbox)
            .map_or(0, |inbox| inbox.unread_count)
    }

    /// Whether this message is still in the inbox, unread.
    pub fn is_waiting(&self, message_id: i64) -> bool {
        matches!(self.engine.unread_in_inbox(message_id), Ok(Some(_)))
    }

    /// The message the server knows under this id, when the cache has it.
    pub fn message_by_remote_id(&self, remote_id: &str) -> Option<Message> {
        let account = self.account.as_ref()?;
        let store = self.engine.store();
        store
            .message_by_remote_id(account.id, remote_id)
            .ok()
            .flatten()
    }

    /// Shows this place of the mailbox. A message that is gone leaves its inbox.
    pub fn go_to(&mut self, place: Place, cx: &mut Context<Self>) {
        let message = match place {
            Place::AsLeft => return,
            Place::Inbox => None,
            Place::Message(id) => self.engine.store().message(id).ok().flatten(),
        };
        let Some(message) = message else {
            return self.open_folder_of_kind(FolderKind::Inbox, cx);
        };
        self.open_folder(message.folder_id, cx);
        // In a list of conversations, the line is the one of its newest message.
        self.selected = self.head_of(message.id).or(Some(message.id));
        self.open(message.id, cx);
        cx.emit(StateEvent::SelectionChanged);
    }
}

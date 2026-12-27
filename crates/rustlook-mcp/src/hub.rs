//! What the server and the app share: the mailboxes, what the user allows now, and the news of
//! what agents did.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockWriteGuard};

use rustlook_core::compose::QuoteLabels;
use rustlook_core::config::Mcp;
use rustlook_core::engine::MailEngine;
use rustlook_core::store::Message;
use tokio::sync::mpsc::UnboundedSender;

use crate::ids::{inside, outside};

/// Something an agent did that the window has to show. The ids are those of the cache of the
/// mailbox it is told to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A draft was saved in the Drafts folder.
    DraftSaved { message_id: i64, subject: String },
    /// A draft was sent.
    Sent { subject: String, to: String },
    /// Messages went to another folder, in the cache: the server is still to be told.
    Moved { count: usize, folder_id: i64 },
    /// Messages went to the deleted items, in the cache: the server is still to be told.
    Deleted { count: usize },
}

/// The words above a quoted message, in the language of the window.
#[derive(Debug, Clone, Default)]
pub struct Quote {
    pub labels: QuoteLabels,
    pub date: String,
}

pub type Quoting = Arc<dyn Fn(&Message) -> Quote + Send + Sync>;

struct Joined {
    engine: MailEngine,
    events: UnboundedSender<Event>,
}

struct Shared {
    access: Mcp,
    /// The mailboxes of the app, by number, whether agents may reach them or not.
    mailboxes: BTreeMap<u32, Joined>,
}

/// Read again by every call of a tool, so that a right taken away in the settings is gone at
/// once, for the agents already connected too.
pub struct Hub {
    shared: RwLock<Shared>,
    quoting: Quoting,
    /// The drafts agents saved since Rustlook started and that the user has not opened: the
    /// only ones they may send. By the id agents have for it, with the id the server gave each: the cache may
    /// give the first to another message once the draft is gone.
    drafts: Mutex<HashMap<i64, String>>,
    /// One message leaves at a time, so that none is sent twice.
    pub(crate) sending: tokio::sync::Mutex<()>,
}

impl Hub {
    pub fn new(access: Mcp, quoting: Quoting) -> Arc<Self> {
        Arc::new(Hub {
            shared: RwLock::new(Shared {
                access,
                mailboxes: BTreeMap::new(),
            }),
            quoting,
            drafts: Mutex::default(),
            sending: tokio::sync::Mutex::default(),
        })
    }

    /// One more mailbox of the app. Agents reach it once the user allows it. What they do there
    /// is told through `events`.
    pub fn join(&self, mailbox: u32, engine: MailEngine, events: UnboundedSender<Event>) {
        let joined = Joined { engine, events };
        self.write().mailboxes.insert(mailbox, joined);
    }

    /// The app no longer has this mailbox.
    pub fn leave(&self, mailbox: u32) {
        self.write().mailboxes.remove(&mailbox);
        self.drafts()
            .retain(|id, _| inside(*id).is_some_and(|(of, _)| of != mailbox));
    }

    /// What agents may do from now on, and the engine of a mailbox with the rights the app has
    /// there itself.
    pub fn update(&self, mailbox: u32, engine: MailEngine, access: Mcp) {
        let mut shared = self.write();
        shared.access = access;
        if let Some(joined) = shared.mailboxes.get_mut(&mailbox) {
            joined.engine = engine;
        }
    }

    /// The user opened this draft: from now on only they send it.
    pub fn take_over(&self, mailbox: u32, draft_id: i64) {
        self.drafts().remove(&outside(mailbox, draft_id));
    }

    /// The drafts agents may send.
    pub(crate) fn drafts(&self) -> MutexGuard<'_, HashMap<i64, String>> {
        self.drafts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Shared> {
        self.shared.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the user allows, and the mailboxes agents may reach.
    pub(crate) fn now(&self) -> (Mcp, Vec<(u32, MailEngine)>) {
        let shared = self.shared.read().unwrap_or_else(PoisonError::into_inner);
        let reached = shared
            .mailboxes
            .iter()
            .filter(|(number, _)| shared.access.may_reach(**number))
            .map(|(number, joined)| (*number, joined.engine.clone()))
            .collect();
        (shared.access.clone(), reached)
    }

    pub(crate) fn quote(&self, message: &Message) -> Quote {
        (self.quoting)(message)
    }

    pub(crate) fn tell(&self, mailbox: u32, event: Event) {
        let shared = self.shared.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(joined) = shared.mailboxes.get(&mailbox) {
            // Without a window to tell, the draft is in the Drafts folder all the same.
            _ = joined.events.send(event);
        }
    }
}

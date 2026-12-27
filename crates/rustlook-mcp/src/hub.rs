//! What the server and the app share: the mailbox, what the user allows now, and the news of
//! what agents did.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use rustlook_core::compose::QuoteLabels;
use rustlook_core::config::Mcp;
use rustlook_core::engine::MailEngine;
use rustlook_core::store::Message;
use tokio::sync::mpsc::UnboundedSender;

/// Something an agent did that the window has to show.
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

struct Shared {
    engine: MailEngine,
    access: Mcp,
}

/// Read again by every call of a tool, so that a right taken away in the settings is gone at
/// once, for the agents already connected too.
pub struct Hub {
    shared: RwLock<Shared>,
    quoting: Quoting,
    events: UnboundedSender<Event>,
    /// The drafts agents saved since Rustlook started and that the user has not opened: the
    /// only ones they may send. By message id, with the id the server gave each: the cache may
    /// give the first to another message once the draft is gone.
    drafts: Mutex<HashMap<i64, String>>,
    /// One message leaves at a time, so that none is sent twice.
    pub(crate) sending: tokio::sync::Mutex<()>,
}

impl Hub {
    pub fn new(
        engine: MailEngine,
        access: Mcp,
        quoting: Quoting,
        events: UnboundedSender<Event>,
    ) -> Arc<Self> {
        Arc::new(Hub {
            shared: RwLock::new(Shared { engine, access }),
            quoting,
            events,
            drafts: Mutex::default(),
            sending: tokio::sync::Mutex::default(),
        })
    }

    /// What agents may do from now on, and the engine with the rights the app has itself.
    pub fn update(&self, engine: MailEngine, access: Mcp) {
        *self.shared.write().unwrap_or_else(PoisonError::into_inner) = Shared { engine, access };
    }

    /// The user opened this draft: from now on only they send it.
    pub fn take_over(&self, draft_id: i64) {
        self.drafts().remove(&draft_id);
    }

    /// The drafts agents may send.
    pub(crate) fn drafts(&self) -> MutexGuard<'_, HashMap<i64, String>> {
        self.drafts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn now(&self) -> (MailEngine, Mcp) {
        let shared = self.shared.read().unwrap_or_else(PoisonError::into_inner);
        (shared.engine.clone(), shared.access.clone())
    }

    pub(crate) fn quote(&self, message: &Message) -> Quote {
        (self.quoting)(message)
    }

    pub(crate) fn tell(&self, event: Event) {
        // Without a window to tell, the draft is in the Drafts folder all the same.
        _ = self.events.send(event);
    }
}

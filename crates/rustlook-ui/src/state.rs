//! What the window shows: the account, its folders, the open folder, the open message.
//!
//! [`AppState`] is the one model of the app. It reads the cache for everything it shows, so
//! the UI never waits for the network, and asks the [`MailEngine`] for the rest in the
//! background.

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui_kit::{AppContext as _, Context, Entity, EventEmitter, Image, ImageFormat, Task};
use rustlook_core::attachments::data_url;
use rustlook_core::compose::{Draft, Original, QuoteLabels};
use rustlook_core::config::{Config, RemotePictures};
use rustlook_core::engine::{EngineError, EngineResult, MailEngine};
use rustlook_core::html::{Document, ImageSource, PageOptions, web_page};
use rustlook_core::source::{Detail, Session, SourceError, WriteKind, Writes};
use rustlook_core::store::{
    Account, Attachment, Folder, FolderKind, Message, OutboxEntry, Recipient, SearchHit,
    SearchQuery,
};

use crate::updates::Updates;

mod agents;
mod arrivals;
mod calendar;
mod meetings;
mod outlook;
mod preferences;

pub use agents::{AgentReply, Ask, ServerStatus, quote};
pub use arrivals::Place;
pub use calendar::{CalendarStatus, EventView};
pub use meetings::{MeetingDone, MeetingView};
pub use outlook::{Density, ListLook, MailboxSettings, Saved};

/// How many messages of a folder are listed at once.
const LIST_LIMIT: usize = 5000;
const SEARCH_LIMIT: usize = 500;
/// How many people a recipient field offers at once.
const PEOPLE_LIMIT: usize = 6;
/// The server is asked by itself when the cache finds fewer messages than this.
const SERVER_SEARCH_BELOW: usize = 10;
const SERVER_SEARCH_MIN_CHARS: usize = 3;
const SERVER_SEARCH_LIMIT: usize = 50;
/// How long after the last keystroke the server is asked.
const SERVER_SEARCH_DELAY: Duration = Duration::from_millis(600);
/// A picture shown in the text of a message is not fetched by itself above this size.
const INLINE_IMAGE_LIMIT: i64 = 5 * 1024 * 1024;
/// How many pictures of one message are fetched from the web at once.
const REMOTE_PICTURES_LIMIT: usize = 60;

/// The async runtime the engine runs on. GPUI has its own executor for the interface.
pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("rustlook-engine")
            .build()
            .expect("the engine runtime starts")
    })
}

/// What the engine is doing, for the status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Activity {
    Idle,
    Syncing,
    Offline,
    SignInRequired,
    /// The browser window is shown and the user is signing in to Microsoft 365.
    SigningIn,
    /// Somebody else signed in, at this address: that session was dropped, and the user has
    /// to sign in as the owner of this mailbox.
    OtherMailbox(String),
    Failed(String),
}

/// The body of the open message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Loading,
    Ready {
        document: Document,
        /// The HTML handed to the text view, with pictures blocked or not.
        html: String,
        /// Remote pictures that are not shown.
        blocked_images: usize,
        /// The whole page for the web view, when one draws the message.
        page: Option<String>,
        /// The pictures from the web the page does not have, by address.
        missing_pictures: Vec<String>,
    },
    Failed(String),
}

/// The message in the reading pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub message: Message,
    pub body: Body,
    pub attachments: Vec<Attachment>,
    /// The meeting the message is about, when it is about one.
    pub meeting: Option<MeetingView>,
    /// The pictures the text shows from its own attachments, as `data:` URLs by content id.
    pub inline_images: HashMap<String, String>,
    /// The message as its sender styled it, for the web view.
    pub rich: Option<String>,
    /// The pictures fetched from the web for the web view, as `data:` URLs by address.
    pub remote_pictures: HashMap<String, String>,
    /// The pictures already asked for, so that one that fails is not asked for again.
    pictures_asked: HashSet<String>,
}

/// The results of a search, shown in place of the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    pub text: String,
    pub hits: Vec<SearchHit>,
    /// Where the search of the whole mailbox on the server stands.
    pub server: ServerSearch,
}

/// The search on the server completes the search of the cache, which answers at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerSearch {
    NotAsked,
    Running,
    /// The server answered, with this many messages the cache did not have.
    Done(usize),
    Failed(String),
}

/// Something the views have to react to beyond redrawing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateEvent {
    /// The list shows other messages now (another folder, a search, a sync).
    ListChanged,
    /// Another message is selected.
    SelectionChanged,
    /// An agent changed something in the mailbox: see [`AppState::take_agent_news`].
    AgentActed,
    /// The reply to this message, asked of an agent, is written.
    AgentWrote(i64),
    /// An agent could not write the reply it was asked for.
    AgentFailed(String),
    /// The invitation or the cancellation in this message was dealt with.
    MeetingDone(i64, MeetingDone),
    /// It was not, or the server did not say so.
    MeetingFailed(i64, String),
    /// The mailbox that was being added is one Rustlook has already, at this address.
    AlreadyHere(String),
    /// New mail in the inbox, newest first.
    MailArrived(Vec<Message>),
}

/// How many people of the list have their photo asked for, from the top: the others are
/// far down and are asked for when the list brings them up.
const PHOTOS_PER_LIST: usize = 120;

/// The person whose face stands for a message: who wrote it, or in the sent items and the
/// drafts, whom it goes to.
pub fn face_of(message: &Message, sent_folder: bool) -> Option<&str> {
    let person = if sent_folder {
        message.to.first()?
    } else {
        &message.sender
    };
    Some(person.address.as_str()).filter(|address| address.contains('@'))
}

/// A picture from its bytes, for GPUI.
fn photo_image(bytes: Vec<u8>) -> Option<Arc<Image>> {
    let format = if bytes.starts_with(b"\x89PNG") {
        ImageFormat::Png
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        ImageFormat::Jpeg
    } else if bytes.starts_with(b"GIF8") {
        ImageFormat::Gif
    } else if bytes.starts_with(b"RIFF") {
        ImageFormat::Webp
    } else {
        return None;
    };
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

/// What is known of a person whose card was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersonDetails {
    Loading,
    /// In the order to show them; empty when nobody knows this person.
    Ready(Vec<Detail>),
    /// Asked again when the card is opened again.
    Failed,
}

/// The key of a person in [`AppState::photo`] and [`AppState::person_details`].
fn person_key(address: &str) -> String {
    address.trim().to_lowercase()
}

pub struct AppState {
    engine: MailEngine,
    engine_runtime: EngineRuntime,
    /// The connection to the mailbox, when there is one to open and to sign in to.
    session: Option<Arc<dyn Session>>,
    /// Whether the session answered the last time it was used.
    connected: bool,
    config: Config,
    /// The changes of the mailbox this run may make at most: the connection to the mailbox
    /// was opened for these.
    granted: Writes,
    /// The settings of the mailbox, shared with Outlook on the web.
    outlook: MailboxSettings,
    /// Whether the text of old messages was dropped from the cache in this run.
    old_bodies_dropped: bool,
    /// Where the settings are written when the user changes one from the window.
    config_path: Option<PathBuf>,
    /// The updates of Rustlook itself, for a build that has any.
    updates: Option<Entity<Updates>>,
    /// The AI agents of this computer, when they may be worked with.
    agents: Option<agents::Agents>,
    /// Whether this is the in-memory demo mailbox.
    pub demo: bool,
    pub account: Option<Account>,
    pub folders: Vec<Folder>,
    pub folder_id: Option<i64>,
    pub messages: Vec<Message>,
    /// Whether the list shows one line per conversation: its newest message in the folder.
    pub by_conversation: bool,
    /// In that view, the newest message of each conversation of the folder.
    heads: HashSet<i64>,
    pub search: Option<Search>,
    pub selected: Option<i64>,
    pub opened: Option<Opened>,
    pub activity: Activity,
    pub pending_actions: i64,
    pub failed_actions: Vec<OutboxEntry>,
    /// Messages whose remote pictures the user asked to see.
    images_allowed: HashSet<i64>,
    /// Bumped whenever another message opens, so a late body does not land in the wrong one.
    open_generation: u64,
    sync_task: Option<Task<()>>,
    body_task: Option<Task<()>>,
    meeting_task: Option<Task<()>>,
    meetings: meetings::Meetings,
    calendar: calendar::Calendar,
    poll_task: Option<Task<()>>,
    /// Stops the connection or the sign-in under way.
    connecting: Option<tokio::task::AbortHandle>,
    /// The addresses of the other mailboxes of the window.
    others: Vec<String>,
    /// Whether this is the mailbox the window shows, out of several.
    shown: bool,
    search_task: Option<Task<()>>,
    inline_task: Option<Task<()>>,
    pictures_task: Option<Task<()>>,
    /// `Some(dark)` when the window draws messages in a web view.
    web_view: Option<bool>,
    /// The photos of people, by lower-case address; `None` for someone who has none.
    photos: HashMap<String, Option<Arc<Image>>>,
    /// The people whose photo is still to ask for, in the order they are shown.
    photo_queue: VecDeque<String>,
    photo_task: Option<Task<()>>,
    /// The people whose card was opened in this run, by lower-case address.
    details: HashMap<String, PersonDetails>,
}

impl EventEmitter<StateEvent> for AppState {}

fn activity_for(error: &EngineError) -> Activity {
    match error {
        EngineError::Source(SourceError::SignInRequired) => Activity::SignInRequired,
        EngineError::OtherMailbox(address) => Activity::OtherMailbox(address.clone()),
        EngineError::Source(SourceError::Unavailable(_)) | EngineError::ActionsPending(_) => {
            Activity::Offline
        }
        other => Activity::Failed(other.to_string()),
    }
}

/// Where the engine's work runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineRuntime {
    /// GPUI's own background threads. Enough for the demo mailbox, and what the tests use
    /// because the test executor controls them.
    Gpui,
    /// The tokio runtime, which the bridge to Outlook Web needs.
    Tokio,
}

impl AppState {
    pub fn new(engine: MailEngine, config: Config, demo: bool) -> Self {
        AppState {
            granted: engine.writes(),
            outlook: MailboxSettings::default(),
            old_bodies_dropped: false,
            engine,
            engine_runtime: if demo {
                EngineRuntime::Gpui
            } else {
                EngineRuntime::Tokio
            },
            session: None,
            connected: false,
            by_conversation: config.general.conversations,
            heads: HashSet::new(),
            config,
            config_path: None,
            updates: None,
            agents: None,
            demo,
            account: None,
            folders: Vec::new(),
            folder_id: None,
            messages: Vec::new(),
            search: None,
            selected: None,
            opened: None,
            activity: Activity::Idle,
            pending_actions: 0,
            failed_actions: Vec::new(),
            images_allowed: HashSet::new(),
            open_generation: 0,
            sync_task: None,
            body_task: None,
            meeting_task: None,
            meetings: meetings::Meetings::default(),
            calendar: calendar::Calendar::default(),
            poll_task: None,
            connecting: None,
            others: Vec::new(),
            shown: true,
            search_task: None,
            inline_task: None,
            pictures_task: None,
            web_view: None,
            photos: HashMap::new(),
            photo_queue: VecDeque::new(),
            photo_task: None,
            details: HashMap::new(),
        }
    }

    /// With a connection to open before the first sync, and to sign in to when asked.
    pub fn with_session(mut self, session: Arc<dyn Session>) -> Self {
        self.session = Some(session);
        self
    }

    /// With the file the settings changed from the window are saved to.
    pub fn with_config_path(mut self, path: PathBuf) -> Self {
        self.config_path = Some(path);
        self
    }

    /// With the updates of Rustlook itself.
    pub fn with_updates(mut self, updates: Entity<Updates>) -> Self {
        self.updates = Some(updates);
        self
    }

    /// The updates of Rustlook itself. `None` for a build that has none.
    pub fn updates(&self) -> Option<&Entity<Updates>> {
        self.updates.as_ref()
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Whether the mailbox is only read: no action changes it.
    pub fn is_read_only(&self) -> bool {
        self.engine.is_read_only()
    }

    /// Whether this kind of change is allowed on this mailbox.
    pub fn may(&self, kind: WriteKind) -> bool {
        self.engine.may(kind)
    }

    /// Whether there is a connection to open, as opposed to a mailbox that is just there.
    pub fn has_session(&self) -> bool {
        self.session.is_some()
    }

    /// Whether the user can be offered to sign in.
    pub fn can_sign_in(&self) -> bool {
        self.session.is_some()
            && matches!(
                self.activity,
                Activity::SignInRequired | Activity::OtherMailbox(_)
            )
    }

    /// Tells this mailbox which ones are beside it.
    pub(crate) fn set_others(&mut self, others: Vec<String>, cx: &mut Context<Self>) {
        if self.others != others {
            self.others = others;
            cx.notify();
        }
    }

    /// The address mail leaves from, when there are several mailboxes to tell apart.
    pub fn sender_to_show(&self) -> Option<&str> {
        let account = self.account.as_ref()?;
        (!self.others.is_empty()).then_some(account.address.as_str())
    }

    /// Whether the window shows this mailbox. New mail is looked for less often in the
    /// others.
    pub(crate) fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.shown != shown {
            self.shown = shown;
            if self.poll_task.is_some() {
                self.start_polling(cx);
            }
        }
    }

    /// Runs engine work off the UI thread and hands the result back. `None` when the work
    /// was dropped before it finished.
    fn engine_task<T: Send + 'static>(
        &self,
        cx: &Context<Self>,
        future: impl Future<Output = T> + Send + 'static,
    ) -> Task<Option<T>> {
        match self.engine_runtime {
            EngineRuntime::Gpui => cx.background_spawn(async move { Some(future.await) }),
            EngineRuntime::Tokio => {
                let handle = runtime().spawn(future);
                cx.background_spawn(async move { handle.await.ok() })
            }
        }
    }

    /// The same for what opens the connection, which can take minutes and is stopped when
    /// the mailbox is removed.
    fn connection_task<T: Send + 'static>(
        &mut self,
        cx: &Context<Self>,
        future: impl Future<Output = T> + Send + 'static,
    ) -> Task<Option<T>> {
        match self.engine_runtime {
            EngineRuntime::Gpui => self.engine_task(cx, future),
            EngineRuntime::Tokio => {
                let handle = runtime().spawn(future);
                self.connecting = Some(handle.abort_handle());
                cx.background_spawn(async move { handle.await.ok() })
            }
        }
    }

    pub fn folder(&self) -> Option<&Folder> {
        self.folders
            .iter()
            .find(|folder| Some(folder.id) == self.folder_id)
    }

    pub fn folder_of_kind(&self, kind: FolderKind) -> Option<&Folder> {
        self.folders.iter().find(|folder| folder.kind == kind)
    }

    /// The messages in the list: the hits of the search, or the open folder, one message
    /// per conversation when the list is grouped that way.
    pub fn listed(&self) -> Vec<&Message> {
        match &self.search {
            Some(search) => search.hits.iter().map(|hit| &hit.message).collect(),
            None if self.by_conversation => self
                .messages
                .iter()
                .filter(|message| self.heads.contains(&message.id))
                .collect(),
            None => self.messages.iter().collect(),
        }
    }

    /// Whether the list is showing conversations right now. Search results are always
    /// messages.
    fn grouped(&self) -> bool {
        self.by_conversation && self.search.is_none()
    }

    /// The messages of the open folder that belong to the conversation of `id`, newest
    /// first. A message without conversation is alone in its own.
    pub fn conversation_of(&self, id: i64) -> Vec<&Message> {
        let Some(message) = self.messages.iter().find(|message| message.id == id) else {
            return Vec::new();
        };
        match &message.conversation_id {
            Some(conversation) => self
                .messages
                .iter()
                .filter(|other| other.conversation_id.as_ref() == Some(conversation))
                .collect(),
            None => vec![message],
        }
    }

    /// What a line of the grouped list says beyond its newest message: how many messages
    /// the conversation has here, and whether one of them is unread.
    pub fn conversation_summary(&self, id: i64) -> Option<(usize, bool)> {
        if !self.grouped() {
            return None;
        }
        let messages = self.conversation_of(id);
        Some((
            messages.len(),
            messages.iter().any(|message| !message.is_read),
        ))
    }

    /// One line per conversation, or one per message.
    pub fn toggle_conversations(&mut self, cx: &mut Context<Self>) {
        self.by_conversation = !self.by_conversation;
        self.config.general.conversations = self.by_conversation;
        self.save_config();
        // The line of the open message may be gone: its conversation takes its place.
        if let Some(opened) = self.opened.as_ref().map(|opened| opened.message.id) {
            self.selected = self.head_of(opened).or(Some(opened));
        }
        self.reload_messages(cx);
        cx.emit(StateEvent::SelectionChanged);
    }

    /// The line of the list that stands for `id`: itself, or the newest message of its
    /// conversation when the list is grouped.
    fn head_of(&self, id: i64) -> Option<i64> {
        if !self.grouped() {
            return Some(id);
        }
        self.conversation_of(id).first().map(|message| message.id)
    }

    /// Opens the message `step` places away in the conversation of the open one: `1` for
    /// the one before it in time, `-1` for the one after. The list stays where it is.
    pub fn step_in_conversation(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(opened) = self.opened.as_ref().map(|opened| opened.message.id) else {
            return;
        };
        let conversation: Vec<i64> = self
            .conversation_of(opened)
            .iter()
            .map(|message| message.id)
            .collect();
        let Some(position) = conversation.iter().position(|id| *id == opened) else {
            return;
        };
        let target = (position as isize + step).clamp(0, conversation.len() as isize - 1);
        if target as usize != position {
            self.open(conversation[target as usize], cx);
        }
    }

    /// Opens a message of the conversation shown in the reading pane.
    pub fn open_in_conversation(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.opened.as_ref().map(|opened| opened.message.id) != Some(id) {
            self.open(id, cx);
        }
    }

    fn position(&self, id: i64) -> Option<usize> {
        self.listed().iter().position(|message| message.id == id)
    }

    // -----------------------------------------------------------------------------------
    // Cache to state
    // -----------------------------------------------------------------------------------

    /// Shows what the cache holds, before anything comes from the network.
    pub fn load_cache(&mut self, cx: &mut Context<Self>) {
        let store = self.engine.store();
        self.account = store
            .accounts()
            .ok()
            .and_then(|accounts| accounts.into_iter().next());
        self.reload_folders();
        if self.folder_id.is_none() {
            self.folder_id = self
                .folder_of_kind(FolderKind::Inbox)
                .or(self.folders.first())
                .map(|folder| folder.id);
        }
        self.reload_messages(cx);
        self.follow_calendar(cx);
    }

    fn reload_folders(&mut self) {
        let Some(account) = &self.account else {
            return;
        };
        let store = self.engine.store();
        self.folders = store.folders(account.id).unwrap_or_default();
        self.pending_actions = store.pending_outbox_count(account.id).unwrap_or_default();
        self.failed_actions = self.engine.failed_actions(account.id).unwrap_or_default();
        if self.folder().is_none() {
            self.folder_id = self
                .folder_of_kind(FolderKind::Inbox)
                .or(self.folders.first())
                .map(|folder| folder.id);
        }
    }

    fn reload_messages(&mut self, cx: &mut Context<Self>) {
        let store = self.engine.store();
        self.messages = match self.folder_id {
            Some(folder_id) => store
                .messages_in_folder(folder_id, LIST_LIMIT, 0)
                .unwrap_or_default(),
            None => Vec::new(),
        };
        // The folder lists newest first: the first message seen of a conversation heads it.
        let mut seen: HashSet<&str> = HashSet::new();
        self.heads = self
            .messages
            .iter()
            .filter(|message| match &message.conversation_id {
                Some(conversation) => seen.insert(conversation.as_str()),
                None => true,
            })
            .map(|message| message.id)
            .collect();
        if let (Some(search), Some(account)) = (&mut self.search, &self.account) {
            let query = SearchQuery::parse(&search.text, local_offset_minutes());
            search.hits = store
                .search(account.id, None, &query, SEARCH_LIMIT)
                .unwrap_or_default();
        }
        // The open message may have changed (read, flagged) or be gone.
        if let Some(opened) = &mut self.opened {
            match store.message(opened.message.id).ok().flatten() {
                Some(message) => opened.message = message,
                None => self.opened = None,
            }
        }
        if let Some(selected) = self.selected
            && self.position(selected).is_none()
        {
            // A new message may now head the conversation that was selected.
            self.selected = self
                .head_of(selected)
                .filter(|head| self.position(*head).is_some());
        }
        self.want_photos(cx);
        cx.emit(StateEvent::ListChanged);
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.reload_folders();
        self.reload_messages(cx);
    }

    /// The photo of the person at `address`, once it is known.
    pub fn photo(&self, address: &str) -> Option<Arc<Image>> {
        self.photos.get(&person_key(address)).cloned().flatten()
    }

    /// What is known of the person at `address`, once [`AppState::want_person_details`] asked.
    pub fn person_details(&self, address: &str) -> Option<&PersonDetails> {
        self.details.get(&person_key(address))
    }

    /// Asks what is known of the person at `address`, their photo included, unless it was
    /// already told in this run.
    pub fn want_person_details(&mut self, address: &str, cx: &mut Context<Self>) {
        let key = person_key(address);
        // The list only asks for the photos of the people it shows, not of every recipient.
        if !self.photos.contains_key(&key) {
            self.photo_queue.retain(|queued| *queued != key);
            self.photo_queue.push_front(key.clone());
            if self.photo_task.is_none() {
                self.fetch_photos(cx);
            }
        }
        if matches!(
            self.details.get(&key),
            Some(PersonDetails::Loading | PersonDetails::Ready(_))
        ) {
            return;
        }
        self.details.insert(key.clone(), PersonDetails::Loading);
        let engine = self.engine.clone();
        let asked = address.to_owned();
        let work = self.engine_task(cx, async move { engine.person_details(&asked).await });
        cx.spawn(async move |this, cx| {
            let details = match work.await {
                Some(Ok(details)) => PersonDetails::Ready(details),
                Some(Err(error)) => {
                    tracing::debug!(%error, "the details of a person could not be fetched");
                    PersonDetails::Failed
                }
                None => PersonDetails::Failed,
            };
            _ = this.update(cx, |state, cx| {
                state.details.insert(key, details);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Asks for the photos of the people the list and the open message show, top first.
    fn want_photos(&mut self, cx: &mut Context<Self>) {
        let sent_folder = self
            .folder()
            .is_some_and(|folder| matches!(folder.kind, FolderKind::Sent | FolderKind::Drafts));
        let listed = self
            .messages
            .iter()
            .map(|message| face_of(message, sent_folder));
        let found = self
            .search
            .iter()
            .flat_map(|search| search.hits.iter().map(|hit| face_of(&hit.message, false)));
        let opened = self
            .opened
            .iter()
            .map(|opened| face_of(&opened.message, false));
        let owner = self
            .account
            .iter()
            .map(|account| Some(account.address.as_str()));
        let mut seen = HashSet::new();
        let wanted: Vec<String> = opened
            .chain(owner)
            .chain(found)
            .chain(listed)
            .flatten()
            .map(person_key)
            .filter(|key| !self.photos.contains_key(key) && seen.insert(key.clone()))
            .take(PHOTOS_PER_LIST)
            .collect();
        if wanted.is_empty() {
            return;
        }
        // The newest wish goes first: it is what is on screen now.
        self.photo_queue = wanted.into();
        if self.photo_task.is_none() {
            self.fetch_photos(cx);
        }
    }

    /// Asks for the photos of the queue one at a time, and shows each as it comes. Stops at
    /// the first failure (offline, signed out): the next reload asks again.
    fn fetch_photos(&mut self, cx: &mut Context<Self>) {
        let Some(account_id) = self.account.as_ref().map(|account| account.id) else {
            return;
        };
        let engine = self.engine.clone();
        self.photo_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |state, cx| {
                    let address = state.photo_queue.pop_front()?;
                    let engine = engine.clone();
                    let asked = address.clone();
                    Some((
                        address,
                        state
                            .engine_task(cx, async move { engine.photo(account_id, &asked).await }),
                    ))
                });
                let Ok(Some((address, work))) = next else {
                    break;
                };
                let outcome = work.await;
                let carry_on = this.update(cx, |state, cx| match outcome {
                    Some(Ok(bytes)) => {
                        let image = bytes.and_then(photo_image);
                        let found = image.is_some();
                        state.photos.insert(address, image);
                        if found {
                            cx.emit(StateEvent::ListChanged);
                            cx.notify();
                        }
                        true
                    }
                    // Offline or signed out: the next reload asks again.
                    Some(Err(EngineError::Source(
                        SourceError::SignInRequired | SourceError::Unavailable(_),
                    )))
                    | None => {
                        state.photo_queue.clear();
                        false
                    }
                    // Refused for this person: not asked again until the app restarts.
                    Some(Err(error)) => {
                        tracing::debug!(%error, "a photo could not be fetched");
                        state.photos.insert(address, None);
                        true
                    }
                });
                if !matches!(carry_on, Ok(true)) {
                    break;
                }
            }
            _ = this.update(cx, |state, _| state.photo_task = None);
        }));
    }

    // -----------------------------------------------------------------------------------
    // Sync
    // -----------------------------------------------------------------------------------

    /// Connects when needed, identifies the mailbox when it is not known yet, then syncs.
    pub fn sync(&mut self, cx: &mut Context<Self>) {
        if matches!(self.activity, Activity::Syncing | Activity::SigningIn) {
            return;
        }
        self.activity = Activity::Syncing;
        cx.notify();
        let engine = self.engine.clone();
        let known = self.account.as_ref().map(|account| account.id);
        let session = self.session.clone().filter(|_| !self.connected);
        let others = self.others.clone();
        let work = self.connection_task(cx, async move {
            if let Some(session) = &session
                && !session.connect().await?
            {
                return Err(SourceError::SignInRequired.into());
            }
            let account_id = match (known, &session) {
                (Some(id), Some(session)) => {
                    // The user may have signed in as somebody else since.
                    let checked = engine.check_owner(id).await;
                    if let Err(EngineError::OtherMailbox(_)) = &checked {
                        // At once: nothing of this mailbox may go out through that session.
                        session.forget().await;
                    }
                    checked?;
                    id
                }
                (Some(id), None) => id,
                (None, _) => engine.identify_beside(&others).await?.id,
            };
            engine.sync(account_id).await.map(|_| ())
        });
        self.sync_task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            _ = this.update(cx, |state, cx| state.sync_finished(outcome, cx));
        }));
    }

    fn sync_finished(&mut self, outcome: Option<EngineResult<()>>, cx: &mut Context<Self>) {
        // After a failure the connection is looked at again before the next sync.
        let back = !self.connected;
        self.connected = matches!(outcome, Some(Ok(())));
        if self.connected && back {
            // What could not be read meanwhile is asked again at once.
            self.outdate_calendar();
        }
        if let Some(Err(EngineError::AlreadyHere(address))) = &outcome {
            cx.emit(StateEvent::AlreadyHere(address.clone()));
        }
        self.activity = match outcome {
            Some(Ok(())) => Activity::Idle,
            Some(Err(error)) => {
                tracing::warn!(%error, "sync failed");
                activity_for(&error)
            }
            None => Activity::Failed("the sync stopped unexpectedly".into()),
        };
        if self.account.is_none() {
            self.load_cache(cx);
        } else {
            self.reload(cx);
        }
        // Whatever the outcome: the inbox comes first, and a later folder may have failed.
        self.tell_arrivals(cx);
        self.follow_meeting(cx);
        if self.connected {
            self.drop_old_bodies();
            self.read_settings_once(cx);
        }
        // From the cache when the sync did not go through.
        self.follow_calendar(cx);
    }

    /// Checks for new mail, unless the user has to sign in: there is nothing to ask yet.
    pub fn check_mail(&mut self, cx: &mut Context<Self>) {
        if !matches!(
            self.activity,
            Activity::Syncing
                | Activity::SigningIn
                | Activity::SignInRequired
                | Activity::OtherMailbox(_)
        ) {
            self.sync(cx);
        }
    }

    /// Checks for new mail from now on: often while Rustlook is in front, rarely otherwise.
    pub fn start_polling(&mut self, cx: &mut Context<Self>) {
        let focused = Duration::from_secs(self.config.sync.poll_focused_seconds);
        let background = Duration::from_secs(self.config.sync.poll_background_seconds);
        self.poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(in_front) =
                    this.update(cx, |state, cx| state.shown && cx.active_window().is_some())
                else {
                    break;
                };
                let wait = if in_front { focused } else { background };
                cx.background_executor().timer(wait).await;
                let alive = this.update(cx, |state, cx| state.check_mail(cx));
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    /// Lets the user sign in, in the window of the session, then syncs.
    pub fn sign_in(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        if matches!(self.activity, Activity::Syncing | Activity::SigningIn) {
            return;
        }
        self.activity = Activity::SigningIn;
        cx.notify();
        let work = self.connection_task(cx, async move { session.sign_in().await });
        self.sync_task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            _ = this.update(cx, |state, cx| match outcome {
                Some(Ok(())) => {
                    state.activity = Activity::Idle;
                    state.sync(cx);
                }
                Some(Err(error)) => {
                    tracing::warn!(%error, "sign-in failed");
                    state.activity = match error {
                        // The user gave up or ran out of time: the offer stands.
                        SourceError::SignInRequired | SourceError::Unavailable(_) => {
                            Activity::SignInRequired
                        }
                        other => Activity::Failed(other.to_string()),
                    };
                    cx.notify();
                }
                None => {
                    state.activity = Activity::SignInRequired;
                    cx.notify();
                }
            });
        }));
    }

    /// Closes the connection to the mailbox, waiting for it: the engine behind it writes
    /// the session to disk on the way out. For the moment the app quits.
    pub fn disconnect(&mut self) {
        if let Some(session) = self.release() {
            runtime().block_on(session.disconnect());
        }
    }

    /// Stops the work on this mailbox and hands over its connection, to be closed. `None`
    /// when there is nothing to close.
    pub(crate) fn release(&mut self) -> Option<Arc<dyn Session>> {
        // First, while there is a mailbox to answer them from.
        self.stop_agents();
        self.sync_task = None;
        self.body_task = None;
        self.poll_task = None;
        self.calendar.stop();
        self.session
            .take()
            .filter(|_| self.engine_runtime == EngineRuntime::Tokio)
    }

    /// The same for a mailbox the user removes: a sign-in under way ends too, so that it
    /// does not bring the browser back.
    pub(crate) fn retire(&mut self) -> Option<Arc<dyn Session>> {
        if let Some(connecting) = self.connecting.take() {
            connecting.abort();
        }
        self.photo_task = None;
        self.search_task = None;
        let session = self.session.take();
        self.release();
        session
    }

    /// Sends the queued actions to the server in the background.
    fn flush(&mut self, cx: &mut Context<Self>) {
        let Some(account_id) = self.account.as_ref().map(|account| account.id) else {
            return;
        };
        let engine = self.engine.clone();
        let work = self.engine_task(cx, async move { engine.flush_outbox(account_id).await });
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            _ = this.update(cx, |state, cx| {
                match outcome {
                    Some(Ok(report)) if report.waiting == 0 => {
                        if state.activity != Activity::Syncing {
                            state.activity = Activity::Idle;
                        }
                    }
                    Some(Ok(_)) => state.activity = Activity::Offline,
                    Some(Err(error)) => state.activity = activity_for(&error),
                    None => {}
                }
                // A refused action was undone in the cache: show the cache again.
                state.reload(cx);
            });
        })
        .detach();
    }

    // -----------------------------------------------------------------------------------
    // Navigation
    // -----------------------------------------------------------------------------------

    pub fn open_folder(&mut self, folder_id: i64, cx: &mut Context<Self>) {
        if self.folder_id == Some(folder_id) && self.search.is_none() {
            return;
        }
        self.folder_id = Some(folder_id);
        self.search = None;
        self.close_message(cx);
        self.reload_messages(cx);
        cx.emit(StateEvent::SelectionChanged);
    }

    pub fn open_folder_of_kind(&mut self, kind: FolderKind, cx: &mut Context<Self>) {
        if let Some(folder_id) = self.folder_of_kind(kind).map(|folder| folder.id) {
            self.open_folder(folder_id, cx);
        }
    }

    /// Searches the cache. An empty text goes back to the folder.
    pub fn set_search(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.trim();
        if text.is_empty() {
            self.search_task = None;
            if self.search.take().is_some() {
                self.close_message(cx);
                self.reload_messages(cx);
                cx.emit(StateEvent::SelectionChanged);
            }
            return;
        }
        if self
            .search
            .as_ref()
            .is_some_and(|search| search.text == text)
        {
            return;
        }
        self.search = Some(Search {
            text: text.to_owned(),
            hits: Vec::new(),
            server: ServerSearch::NotAsked,
        });
        self.close_message(cx);
        self.reload_messages(cx);
        cx.emit(StateEvent::SelectionChanged);
        self.schedule_server_search(cx);
    }

    /// The words of the search, to mark in the list and in the open message.
    pub fn highlight_terms(&self) -> Vec<String> {
        self.search
            .as_ref()
            .map(|search| {
                SearchQuery::parse(&search.text, local_offset_minutes())
                    .highlight_terms()
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Asks the server by itself when the cache finds little, once the typing has stopped.
    fn schedule_server_search(&mut self, cx: &mut Context<Self>) {
        let few = self
            .search
            .as_ref()
            .is_some_and(|search| search.hits.len() < SERVER_SEARCH_BELOW);
        let long_enough = self
            .search
            .as_ref()
            .is_some_and(|search| search.text.chars().count() >= SERVER_SEARCH_MIN_CHARS);
        if !few || !long_enough {
            self.search_task = None;
            return;
        }
        self.search_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SERVER_SEARCH_DELAY).await;
            _ = this.update(cx, |state, cx| state.search_server(cx));
        }));
    }

    /// Searches the whole mailbox on the server, and shows what it adds to the results.
    pub fn search_server(&mut self, cx: &mut Context<Self>) {
        let (Some(search), Some(account_id)) = (
            &mut self.search,
            self.account.as_ref().map(|account| account.id),
        ) else {
            return;
        };
        if search.server == ServerSearch::Running {
            return;
        }
        search.server = ServerSearch::Running;
        let text = search.text.clone();
        cx.notify();
        let engine = self.engine.clone();
        let asked = text.clone();
        let work = self.engine_task(cx, async move {
            engine
                .search_server(account_id, &asked, SERVER_SEARCH_LIMIT)
                .await
        });
        self.search_task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            _ = this.update(cx, |state, cx| {
                // The answer to a search the user has left is of no use any more.
                let Some(search) = state.search.as_mut().filter(|search| search.text == text)
                else {
                    return;
                };
                search.server = match outcome {
                    Some(Ok(added)) => ServerSearch::Done(added),
                    Some(Err(error)) => {
                        tracing::warn!(%error, "server search failed");
                        ServerSearch::Failed(error.to_string())
                    }
                    None => ServerSearch::Failed("the search stopped unexpectedly".into()),
                };
                state.reload(cx);
            });
        }));
    }

    /// Nothing selected, nothing in the reading pane.
    fn close_message(&mut self, cx: &mut Context<Self>) {
        self.leave_message(None, cx);
        self.selected = None;
        self.opened = None;
        self.open_generation += 1;
        self.body_task = None;
        self.meeting_task = None;
        self.meetings.dealt_with = None;
        self.inline_task = None;
        self.pictures_task = None;
    }

    /// Selects a message and opens it in the reading pane.
    pub fn select(&mut self, id: Option<i64>, cx: &mut Context<Self>) {
        if self.selected == id {
            return;
        }
        self.selected = id;
        cx.emit(StateEvent::SelectionChanged);
        match id {
            Some(id) => self.open(id, cx),
            None => {
                self.leave_message(None, cx);
                self.opened = None;
                cx.notify();
            }
        }
    }

    /// Moves the selection by `step` messages, staying in the list.
    pub fn select_relative(&mut self, step: isize, cx: &mut Context<Self>) {
        let listed = self.listed();
        if listed.is_empty() {
            return;
        }
        let last = listed.len() as isize - 1;
        let target = match self.selected.and_then(|id| self.position(id)) {
            Some(position) => (position as isize + step).clamp(0, last),
            None if step < 0 => last,
            None => 0,
        };
        let id = listed[target as usize].id;
        self.select(Some(id), cx);
    }

    fn open(&mut self, id: i64, cx: &mut Context<Self>) {
        self.leave_message(Some(id), cx);
        let store = self.engine.store();
        let Some(message) = store.message(id).ok().flatten() else {
            self.opened = None;
            cx.notify();
            return;
        };
        self.open_generation += 1;
        self.meeting_task = None;
        self.meetings.dealt_with = None;
        let generation = self.open_generation;
        let meeting = self.meeting_view(&message);
        self.opened = Some(Opened {
            message,
            meeting,
            body: Body::Loading,
            attachments: Vec::new(),
            inline_images: HashMap::new(),
            rich: None,
            remote_pictures: HashMap::new(),
            pictures_asked: HashSet::new(),
        });
        cx.notify();
        let engine = self.engine.clone();
        let neighbours = self.neighbours(id);
        let body = self.engine_task(cx, {
            let engine = engine.clone();
            async move { engine.body(id).await }
        });
        self.body_task = Some(cx.spawn(async move |this, cx| {
            let outcome = body.await;
            let prefetch = this.update(cx, |state, cx| {
                if state.open_generation == generation {
                    state.body_arrived(id, outcome, cx);
                }
                // A head start on what the user is likely to read next.
                state.engine_task(cx, async move { engine.prefetch_bodies(&neighbours).await })
            });
            if let Ok(prefetch) = prefetch {
                prefetch.await;
            }
        }));
    }

    /// The messages just after and before `id` in the list.
    fn neighbours(&self, id: i64) -> Vec<i64> {
        let listed = self.listed();
        let Some(position) = listed.iter().position(|message| message.id == id) else {
            return Vec::new();
        };
        [position + 1, position + 2, position.wrapping_sub(1)]
            .into_iter()
            .filter_map(|index| listed.get(index).map(|message| message.id))
            .collect()
    }

    fn body_arrived(
        &mut self,
        id: i64,
        outcome: Option<EngineResult<rustlook_core::store::MessageBody>>,
        cx: &mut Context<Self>,
    ) {
        let attachments = self.engine.store().attachments(id).unwrap_or_default();
        // The message itself says more than its line in the list: its recipients, and
        // whether its sender is a colleague, whose pictures then show.
        let header = self.engine.store().message(id).ok().flatten();
        let Some(opened) = self
            .opened
            .as_mut()
            .filter(|opened| opened.message.id == id)
        else {
            return;
        };
        opened.attachments = attachments;
        if let Some(header) = header {
            opened.message = header;
        }
        opened.body = match outcome {
            Some(Ok(body)) => {
                opened.rich = body.rich;
                Body::Ready {
                    document: Document::from_sanitized_html(&body.html),
                    html: String::new(),
                    blocked_images: 0,
                    page: None,
                    missing_pictures: Vec::new(),
                }
            }
            Some(Err(error)) => {
                if let EngineError::Source(_) = &error {
                    self.activity = activity_for(&error);
                }
                Body::Failed(error.to_string())
            }
            None => Body::Failed("the message could not be loaded".into()),
        };
        let unread = !opened.message.is_read && matches!(opened.body, Body::Ready { .. });
        // The pictures the text shows from its own attachments are part of the message:
        // they are fetched without asking, unlike pictures from the web.
        // Those of the styled body count too: the native drawing flattens the nested tables
        // of a signature and can lose pictures on the way.
        let wanted: Vec<String> = match &opened.body {
            Body::Ready { document, .. } => document
                .attachment_ids()
                .into_iter()
                .map(content_key)
                .chain(
                    opened
                        .rich
                        .as_deref()
                        .map(rustlook_core::html::attachment_ids)
                        .unwrap_or_default()
                        .iter()
                        .map(|id| content_key(id)),
                )
                .collect(),
            _ => Vec::new(),
        };
        let inline: Vec<(String, i64, String)> = opened
            .attachments
            .iter()
            .filter(|file| file.size <= INLINE_IMAGE_LIMIT)
            .filter_map(|file| {
                let key = content_key(file.content_id.as_deref()?);
                wanted
                    .contains(&key)
                    .then(|| (key, file.id, file.mime_type.clone()))
            })
            .collect();
        self.redraw_body(cx);
        self.load_meeting(cx);
        if !inline.is_empty() {
            self.load_inline_images(id, inline, cx);
        }
        // A mailbox that is only read keeps its unread marks.
        if unread && self.engine.may(WriteKind::Marks) {
            self.message_seen(id, cx);
        }
    }

    /// Whether the remote pictures of the open message may show.
    fn remote_pictures_allowed(&self) -> bool {
        self.opened.as_ref().is_some_and(|opened| {
            let message = &opened.message;
            let in_junk = self
                .folders
                .iter()
                .any(|folder| folder.id == message.folder_id && folder.kind == FolderKind::Junk);
            let by_policy = !in_junk
                && match self.config.images.remote {
                    RemotePictures::Always => true,
                    RemotePictures::Organization => message.sender_internal,
                    RemotePictures::Ask => false,
                };
            by_policy
                || self.images_allowed.contains(&message.id)
                || self.config.is_trusted_sender(&message.sender.address)
        })
    }

    /// Draws the open message again from what is known now: its pictures, the words searched
    /// for, and the look of the window. Then fetches the pictures from the web it may show
    /// and does not have yet.
    fn redraw_body(&mut self, cx: &mut Context<Self>) {
        let terms = self.highlight_terms();
        let allow_remote = self.remote_pictures_allowed();
        let web = self.web_view;
        let font_size = self.config.general.font_size;
        let Some(opened) = self.opened.as_mut() else {
            return;
        };
        let Body::Ready { document, .. } = &opened.body else {
            cx.notify();
            return;
        };
        opened.body = ready_body(
            document.clone(),
            &Look {
                allow_remote,
                terms: &terms,
                inline_images: &opened.inline_images,
                remote_pictures: &opened.remote_pictures,
                rich: opened.rich.as_deref(),
                web,
                font_size,
            },
        );
        let wanted: Vec<String> = match &opened.body {
            Body::Ready {
                missing_pictures, ..
            } if allow_remote => missing_pictures
                .iter()
                .filter(|url| !opened.pictures_asked.contains(*url))
                .take(REMOTE_PICTURES_LIMIT)
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        opened.pictures_asked.extend(wanted.iter().cloned());
        let message_id = opened.message.id;
        cx.notify();
        if !wanted.is_empty() {
            self.load_remote_pictures(message_id, wanted, cx);
        }
    }

    /// Fetches pictures of the open message from the web, for the web view, which never
    /// fetches anything itself.
    fn load_remote_pictures(&mut self, message_id: i64, urls: Vec<String>, cx: &mut Context<Self>) {
        let fetching = runtime().spawn_blocking(move || {
            urls.into_iter()
                .filter_map(|url| match crate::pictures::fetch_as_data_url(&url) {
                    Ok(data) => Some((url, data)),
                    Err(error) => {
                        tracing::debug!(%error, "a picture could not be fetched");
                        None
                    }
                })
                .collect::<Vec<_>>()
        });
        self.pictures_task = Some(cx.spawn(async move |this, cx| {
            let Ok(pictures) = cx.background_spawn(fetching).await else {
                return;
            };
            _ = this.update(cx, |state, cx| {
                let Some(opened) = state
                    .opened
                    .as_mut()
                    .filter(|opened| opened.message.id == message_id)
                else {
                    return;
                };
                opened.remote_pictures.extend(pictures);
                state.redraw_body(cx);
            });
        }));
    }

    /// Tells whether messages are drawn by a web view, and whether the window is dark. The
    /// window calls this when it has a web view, and when its appearance changes.
    pub fn set_web_view(&mut self, dark: Option<bool>, cx: &mut Context<Self>) {
        if self.web_view != dark {
            self.web_view = dark;
            self.redraw_body(cx);
        }
    }

    /// Fetches the pictures a message shows from its own attachments, then draws them.
    fn load_inline_images(
        &mut self,
        message_id: i64,
        inline: Vec<(String, i64, String)>,
        cx: &mut Context<Self>,
    ) {
        let engine = self.engine.clone();
        let work = self.engine_task(cx, async move {
            let mut images = HashMap::new();
            for (key, attachment_id, mime_type) in inline {
                // A picture that cannot be fetched keeps its placeholder.
                if let Ok(bytes) = engine.attachment_bytes(attachment_id).await {
                    images.insert(key, data_url(&mime_type, &bytes));
                }
            }
            images
        });
        self.inline_task = Some(cx.spawn(async move |this, cx| {
            let Some(images) = work.await else {
                return;
            };
            _ = this.update(cx, |state, cx| {
                let Some(opened) = state
                    .opened
                    .as_mut()
                    .filter(|opened| opened.message.id == message_id)
                else {
                    return;
                };
                opened.inline_images = images;
                state.redraw_body(cx);
            });
        }));
    }

    /// The attachment as a file on disk, downloaded if it was not yet.
    pub fn attachment_file(
        &self,
        attachment_id: i64,
        cx: &Context<Self>,
    ) -> Task<Result<PathBuf, String>> {
        let engine = self.engine.clone();
        let task = self.engine_task(
            cx,
            async move { engine.attachment_file(attachment_id).await },
        );
        cx.background_spawn(async move {
            match task.await {
                Some(Ok(path)) => Ok(path),
                Some(Err(error)) => Err(error.to_string()),
                None => Err("the download stopped unexpectedly".into()),
            }
        })
    }

    /// Opens the selected message again, after a failure.
    pub fn retry_body(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.opened.as_ref().map(|opened| opened.message.id) {
            self.open(id, cx);
        }
    }

    /// Shows the remote pictures of the open message.
    pub fn show_images(&mut self, cx: &mut Context<Self>) {
        let Some(opened) = &self.opened else {
            return;
        };
        self.images_allowed.insert(opened.message.id);
        self.redraw_body(cx);
    }

    /// Shows the remote pictures of the open message, and of every message of its sender
    /// from now on. The sender joins the trusted senders of the settings.
    pub fn trust_sender(&mut self, cx: &mut Context<Self>) {
        let Some(address) = self
            .opened
            .as_ref()
            .map(|opened| opened.message.sender.address.clone())
        else {
            return;
        };
        if self.config.trust_sender(&address) {
            self.save_config();
        }
        self.show_images(cx);
    }

    // -----------------------------------------------------------------------------------
    // Actions
    // -----------------------------------------------------------------------------------

    /// The message the keyboard actions apply to.
    fn target(&self) -> Option<&Message> {
        let id = self.selected?;
        self.listed().into_iter().find(|message| message.id == id)
    }

    /// The messages the keyboard actions apply to: the selected one, or its whole
    /// conversation in this folder when the list shows conversations.
    fn target_ids(&self) -> Vec<i64> {
        let Some(id) = self.target().map(|message| message.id) else {
            return Vec::new();
        };
        if self.grouped() {
            self.conversation_of(id)
                .iter()
                .map(|message| message.id)
                .collect()
        } else {
            vec![id]
        }
    }

    fn after_action(&mut self, outcome: EngineResult<usize>, cx: &mut Context<Self>) {
        match outcome {
            Ok(_) => {
                self.reload(cx);
                self.flush(cx);
            }
            Err(error) => {
                tracing::warn!(%error, "action failed");
                self.activity = Activity::Failed(error.to_string());
                cx.notify();
            }
        }
    }

    pub fn mark_read(&mut self, ids: &[i64], read: bool, cx: &mut Context<Self>) {
        let outcome = self.engine.mark_read(ids, read);
        self.after_action(outcome, cx);
    }

    /// Whether every message the actions apply to passes `test`.
    fn all_targets(&self, test: impl Fn(&Message) -> bool) -> bool {
        let ids = self.target_ids();
        self.messages
            .iter()
            .chain(
                self.search
                    .iter()
                    .flat_map(|search| &search.hits)
                    .map(|hit| &hit.message),
            )
            .filter(|message| ids.contains(&message.id))
            .all(test)
    }

    pub fn toggle_read(&mut self, cx: &mut Context<Self>) {
        let ids = self.target_ids();
        if !ids.is_empty() {
            // A conversation with anything unread is marked read; one all read, unread.
            let read = self.all_targets(|message| message.is_read);
            self.forget_seen(&ids);
            self.mark_read(&ids, !read, cx);
        }
    }

    pub fn toggle_flag(&mut self, cx: &mut Context<Self>) {
        if let Some((id, flagged)) = self
            .target()
            .map(|message| (message.id, message.is_flagged))
        {
            // The flag is a mark on one message: the one the line shows.
            let outcome = self.engine.set_flagged(&[id], !flagged);
            self.after_action(outcome, cx);
        }
    }

    /// Runs an action that takes the selected message (or conversation) out of the list,
    /// then selects the line that takes its place.
    fn remove_selected(
        &mut self,
        action: impl FnOnce(&MailEngine, &[i64]) -> EngineResult<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.target().map(|message| message.id) else {
            return;
        };
        let ids = self.target_ids();
        let position = self.position(id).unwrap_or_default();
        self.forget_seen(&ids);
        let outcome = action(&self.engine, &ids);
        let removed = matches!(outcome, Ok(count) if count > 0);
        self.after_action(outcome, cx);
        if removed && self.position(id).is_none() {
            self.select_place(position, cx);
        }
    }

    /// Selects the line that takes the place of the one that was at `position`.
    fn select_place(&mut self, position: usize, cx: &mut Context<Self>) {
        let next = {
            let listed = self.listed();
            self.place_after_removal(position)
                .and_then(|place| listed.get(place).or(listed.last()))
                .map(|message| message.id)
        };
        match next {
            Some(next) => {
                self.selected = None;
                self.select(Some(next), cx);
            }
            None => {
                self.close_message(cx);
                cx.emit(StateEvent::SelectionChanged);
                cx.notify();
            }
        }
    }

    pub fn archive_selected(&mut self, cx: &mut Context<Self>) {
        self.remove_selected(|engine, ids| engine.archive(ids), cx);
    }

    pub fn delete_selected(&mut self, cx: &mut Context<Self>) {
        self.remove_selected(|engine, ids| engine.delete(ids), cx);
    }

    pub fn move_selected(&mut self, folder_id: i64, cx: &mut Context<Self>) {
        self.remove_selected(|engine, ids| engine.move_to(ids, folder_id), cx);
    }

    // -----------------------------------------------------------------------------------
    // Writing
    // -----------------------------------------------------------------------------------

    /// The address of the mailbox, to keep its owner out of the recipients of a reply.
    fn own_address(&self) -> String {
        self.account
            .as_ref()
            .map(|account| account.address.clone())
            .unwrap_or_default()
    }

    /// A reply to the open message, or to everyone on it, with the original quoted. `None`
    /// until the message is open with its body.
    pub fn reply_draft(&self, all: bool, labels: &QuoteLabels, date: &str) -> Option<Draft> {
        self.reply_to(self.opened.as_ref()?.message.id, all, labels, date)
    }

    /// The same for any message whose body is in the cache.
    fn reply_to(
        &self,
        message_id: i64,
        all: bool,
        labels: &QuoteLabels,
        date: &str,
    ) -> Option<Draft> {
        self.with_original(message_id, labels, date, |original| {
            Draft::reply(original, &self.own_address(), all)
        })
    }

    /// A forward of the open message.
    pub fn forward_draft(&self, labels: &QuoteLabels, date: &str) -> Option<Draft> {
        self.with_original(
            self.opened.as_ref()?.message.id,
            labels,
            date,
            Draft::forward,
        )
    }

    fn with_original(
        &self,
        message_id: i64,
        labels: &QuoteLabels,
        date: &str,
        build: impl FnOnce(&Original<'_>) -> Draft,
    ) -> Option<Draft> {
        let store = self.engine.store();
        // The cache has the body as it was sanitized, whatever the reading pane shows of it.
        let body = store.body(message_id).ok().flatten()?;
        // And the recipients in full, which came with the body.
        let message = store.message(message_id).ok().flatten()?;
        Some(build(&Original {
            message: &message,
            html: &body.html,
            date,
            labels,
        }))
    }

    /// Runs engine work that takes the account, and hands back its result as text on
    /// failure: that is all a form has to show.
    fn draft_task<T: Send + 'static, F>(
        &self,
        cx: &Context<Self>,
        work: impl FnOnce(MailEngine, i64) -> F + Send + 'static,
    ) -> Task<Result<T, String>>
    where
        F: Future<Output = EngineResult<T>> + Send,
    {
        let Some(account_id) = self.account.as_ref().map(|account| account.id) else {
            return Task::ready(Err("no mailbox".into()));
        };
        let engine = self.engine.clone();
        let task = self.engine_task(cx, async move { work(engine, account_id).await });
        cx.background_spawn(async move {
            match task.await {
                Some(Ok(value)) => Ok(value),
                Some(Err(error)) => Err(error.to_string()),
                None => Err("the work stopped unexpectedly".into()),
            }
        })
    }

    /// Saves the draft on the server. Hands it back with the id the server gave it.
    pub fn save_draft(&self, mut draft: Draft, cx: &Context<Self>) -> Task<Result<Draft, String>> {
        self.draft_task(cx, async move |engine, account_id| {
            engine.save_draft(account_id, &mut draft).await?;
            Ok(draft)
        })
    }

    /// Sends the draft. Only ever called after the user confirmed. Hands the draft back with
    /// the outcome: it was saved on the way, even when it could not be sent.
    pub fn send_draft(
        &self,
        mut draft: Draft,
        cx: &Context<Self>,
    ) -> Task<Result<(Draft, EngineResult<()>), String>> {
        self.draft_task(cx, async move |engine, account_id| {
            let outcome = engine.send_draft(account_id, &mut draft).await;
            Ok((draft, outcome))
        })
    }

    pub fn discard_draft(&self, draft: Draft, cx: &Context<Self>) -> Task<Result<(), String>> {
        self.draft_task(cx, async move |engine, account_id| {
            engine.discard_draft(account_id, &draft).await
        })
    }

    /// Opens a message of the Drafts folder for editing.
    pub fn open_draft(&self, message_id: i64, cx: &Context<Self>) -> Task<Result<Draft, String>> {
        if let Some(agents) = &self.agents {
            agents.take_over(message_id);
        }
        self.draft_task(cx, async move |engine, _| {
            engine.open_draft(message_id).await
        })
    }

    /// People to complete a recipient field with.
    pub fn find_people(&self, text: String, cx: &Context<Self>) -> Task<Vec<Recipient>> {
        let task = self.draft_task(cx, async move |engine, account_id| {
            engine.find_people(account_id, &text, PEOPLE_LIMIT).await
        });
        cx.background_spawn(async move { task.await.unwrap_or_default() })
    }

    /// Shows what a save, a send or a discard changed, and fetches what the server did
    /// with it (a sent message lands in the sent items).
    pub fn drafts_changed(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
        self.sync(cx);
    }

    pub fn dismiss_failed_action(&mut self, entry_id: i64, cx: &mut Context<Self>) {
        let _ = self.engine.dismiss_failed_action(entry_id);
        self.reload_folders();
        cx.notify();
    }
}

/// A content id as a message and its attachment list both name it: without the angle
/// brackets some mailers put around it, whatever the case.
fn content_key(id: &str) -> String {
    id.trim().trim_matches(['<', '>']).to_lowercase()
}

/// What decides how the open message is drawn.
struct Look<'a> {
    allow_remote: bool,
    terms: &'a [String],
    /// Pictures of the message itself, as `data:` URLs by content id.
    inline_images: &'a HashMap<String, String>,
    /// Pictures from the web that were fetched, as `data:` URLs by address.
    remote_pictures: &'a HashMap<String, String>,
    /// The message as its sender styled it, when the cache has it.
    rich: Option<&'a str>,
    /// `Some(dark)` when a web view draws the message.
    web: Option<bool>,
    font_size: f32,
}

fn ready_body(document: Document, look: &Look<'_>) -> Body {
    let terms: Vec<&str> = look.terms.iter().map(String::as_str).collect();
    let attachment = |id: &str| {
        look.inline_images
            .get(&content_key(id))
            .map(|url| ImageSource::Embedded(url.clone()))
    };
    let shown = document
        .for_display(look.allow_remote, &attachment)
        .highlighted(&terms);
    // The page for the web view: the styled message when the cache has it, the plain one
    // otherwise. The view never fetches: every picture is one Rustlook fetched or carries.
    let page = look.web.map(|dark| {
        let plain;
        let rich = match look.rich {
            Some(rich) => rich,
            None => {
                plain = document.to_html();
                &plain
            }
        };
        web_page(
            rich,
            &PageOptions {
                dark,
                font_size: look.font_size,
                picture: &|source| match source.strip_prefix("cid:") {
                    Some(id) => look.inline_images.get(&content_key(id)).cloned(),
                    None if look.allow_remote => look.remote_pictures.get(source).cloned(),
                    None => None,
                },
                marks: &terms,
            },
        )
    });
    let native_blocked = document.remote_image_count() - shown.remote_image_count();
    let (page, missing_pictures) = match page {
        Some(page) => (Some(page.html), page.missing_pictures),
        None => (None, Vec::new()),
    };
    Body::Ready {
        blocked_images: match &page {
            Some(_) if look.allow_remote => 0,
            Some(_) => missing_pictures.len(),
            None => native_blocked,
        },
        html: shown.to_html(),
        document,
        page,
        missing_pictures,
    }
}

/// The offset of the local time zone from UTC, in minutes, for `before:` and `after:`.
pub fn local_offset_minutes() -> i32 {
    jiff::ZonedDateTime::now().offset().seconds() / 60
}

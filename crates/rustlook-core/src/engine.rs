//! The mail engine: keeps the cache in step with the mailbox.
//!
//! - First sync: the folders, then the latest messages of the inbox, then the other folders.
//! - Later syncs: only the folders whose counters moved (and always the inbox), stopping at
//!   the first page that brings nothing new.
//! - Bodies are fetched when a message is opened, then cached.
//!
//! The local actions (mark read, move, delete...) are in [`crate::actions`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rustlook_store::{
    Account, Folder, FolderKind, Message, MessageBody, NewMessage, Store, StoreError,
};

use crate::config;
use crate::html::{Document, sanitize, sanitize_rich};
use crate::source::{
    Area, BodyContent, Detail, MailSource, Settings, SourceError, WriteKind, Writes,
};

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error(transparent)]
    Source(#[from] SourceError),
    #[error(transparent)]
    Store(#[from] StoreError),
    /// Local actions could not be sent yet. Syncing now would bring back the old state of
    /// the messages they changed, so the sync waits for them.
    #[error("{0} local actions are still waiting for the server")]
    ActionsPending(i64),
    #[error("message {0} is not in the cache")]
    UnknownMessage(i64),
    #[error("folder {0} is not in the cache")]
    UnknownFolder(i64),
    #[error("the mailbox has no {0} folder")]
    NoSuchFolder(&'static str),
    #[error("the messages belong to different accounts")]
    MixedAccounts,
    #[error("attachment {0} is not in the cache")]
    UnknownAttachment(i64),
    #[error("the attachment could not be written: {0}")]
    AttachmentFile(String),
    #[error("account {0} is not in the cache")]
    UnknownAccount(i64),
    /// Somebody else signed in: the cache is not theirs.
    #[error("the session is the one of {0}, not of this mailbox")]
    OtherMailbox(String),
    /// Rustlook has this mailbox beside the one that was being added.
    #[error("the mailbox of {0} is already there")]
    AlreadyHere(String),
    #[error("draft {0} is not in the cache")]
    UnknownDraft(String),
    #[error("message {0} is not a draft")]
    NotADraft(i64),
    /// The message has no recipient, a wrong address or files that are too large.
    #[error("the message cannot be sent as it is")]
    NotSendable(Vec<crate::compose::Problem>),
    /// The forward was saved without the files of its original, which nobody was told yet.
    #[error("the files of the original message are not in this forward")]
    FilesLeftOut,
    /// The message is not an invitation to answer, or does not call a meeting off.
    #[error("message {0} has no such meeting")]
    NotThatMeeting(i64),
    /// The time proposed ends before it starts, or nobody would be told of it.
    #[error("the time proposed is not one")]
    WrongProposal,
    /// This kind of change is not allowed on this mailbox.
    #[error("this change is not enabled for this mailbox")]
    ReadOnly,
}

pub type EngineResult<T> = Result<T, EngineError>;

/// How much the sync fetches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncOptions {
    /// Messages of the inbox fetched by the first sync.
    pub initial_inbox_messages: usize,
    /// Messages of every other folder fetched by the first sync.
    pub initial_folder_messages: usize,
    /// Messages asked from the server per call.
    pub page_size: usize,
}

impl Default for SyncOptions {
    fn default() -> Self {
        SyncOptions::from(&config::Sync::default())
    }
}

impl From<&config::Sync> for SyncOptions {
    fn from(sync: &config::Sync) -> Self {
        SyncOptions {
            initial_inbox_messages: sync.initial_inbox_messages,
            initial_folder_messages: sync.initial_folder_messages,
            page_size: 50,
        }
    }
}

/// What the sync of one folder changed in the cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FolderReport {
    pub inserted: usize,
    pub updated: usize,
    pub removed: usize,
    /// Calls made to the server.
    pub pages: usize,
}

/// What a whole sync changed in the cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Folders whose messages were looked at.
    pub folders_synced: usize,
    pub inserted: usize,
    pub updated: usize,
    pub removed: usize,
}

impl SyncReport {
    fn add(&mut self, folder: FolderReport) {
        self.folders_synced += 1;
        self.inserted += folder.inserted;
        self.updated += folder.updated;
        self.removed += folder.removed;
    }

    pub fn changed_anything(&self) -> bool {
        self.inserted + self.updated + self.removed > 0
    }
}

/// Now, in Unix milliseconds.
/// How long a sent draft may still be listed in the Drafts folder of the server. Seen on a
/// real mailbox: a few seconds.
const SENT_DRAFT_LINGER: std::time::Duration = std::time::Duration::from_secs(180);

/// How long a photo, or knowing that someone has none, is trusted before asking again.
const PHOTO_FRESHNESS_SECONDS: i64 = 7 * 24 * 3600;

/// How much older than the newest message of the inbox a message may be and still be new mail:
/// the server may list two messages in another order than the one they were received in.
const LATE_ARRIVAL_MILLIS: i64 = 10 * 60 * 1000;

/// Whether two addresses are the same one, which the case does not change. Two unknown ones
/// are not.
fn same_address(one: &str, other: &str) -> bool {
    let (one, other) = (one.trim(), other.trim());
    !one.is_empty() && one.to_lowercase() == other.to_lowercase()
}

pub(crate) fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// The cache and the mailbox it mirrors.
#[derive(Clone)]
pub struct MailEngine {
    pub(crate) store: Arc<Store>,
    pub(crate) source: Arc<dyn MailSource>,
    options: SyncOptions,
    /// The changes of the mailbox this engine may make.
    writes: Writes,
    /// The drafts sent a moment ago, by server id.
    sent: Arc<std::sync::Mutex<HashMap<String, std::time::Instant>>>,
    /// The new mail nobody was told about yet, by message id.
    arrived: Arc<std::sync::Mutex<Vec<i64>>>,
    /// Where downloaded attachments are kept.
    pub(crate) attachment_dir: Option<Arc<std::path::PathBuf>>,
}

impl MailEngine {
    pub fn new(store: Arc<Store>, source: Arc<dyn MailSource>, options: SyncOptions) -> Self {
        MailEngine {
            store,
            source,
            options,
            writes: Writes::ALL,
            sent: Arc::default(),
            arrived: Arc::default(),
            attachment_dir: None,
        }
    }

    /// With a folder to keep downloaded attachments in. Without one, they go to a folder of
    /// the temporary files of the OS.
    pub fn with_attachment_dir(mut self, folder: impl Into<std::path::PathBuf>) -> Self {
        self.attachment_dir = Some(Arc::new(folder.into()));
        self
    }

    /// An engine that reads the mailbox and never changes it: every action is refused before
    /// it touches the cache or the server.
    pub fn read_only(self) -> Self {
        self.allowing(Writes::NONE)
    }

    /// An engine that may only make these changes of the mailbox. The others are refused
    /// before they touch the cache or the server.
    pub fn allowing(mut self, writes: Writes) -> Self {
        self.writes = writes;
        self
    }

    /// Remembers that a draft was sent, for the short while it may still be listed.
    pub(crate) fn remember_sent(&self, remote_id: &str) {
        if let Ok(mut sent) = self.sent.lock() {
            sent.insert(remote_id.to_owned(), std::time::Instant::now());
        }
    }

    /// The drafts sent in the last minutes.
    fn recently_sent(&self) -> HashSet<String> {
        let Ok(mut sent) = self.sent.lock() else {
            return HashSet::new();
        };
        sent.retain(|_, at| at.elapsed() < SENT_DRAFT_LINGER);
        sent.keys().cloned().collect()
    }

    /// The mail that came to the inbox since this was last asked, newest first, without what
    /// was read, moved or deleted in the meantime.
    ///
    /// Apart from the report of a sync on purpose: a sync that fails half-way has cached new
    /// mail all the same, and the next one would not find it new any more.
    pub fn take_arrivals(&self) -> EngineResult<Vec<Message>> {
        let ids = match self.arrived.lock() {
            Ok(mut arrived) => std::mem::take(&mut *arrived),
            Err(_) => return Ok(Vec::new()),
        };
        let mut messages = Vec::new();
        for id in ids {
            if let Some(message) = self.unread_in_inbox(id)? {
                messages.push(message);
            }
        }
        messages.sort_by_key(|message| std::cmp::Reverse(message.received_at));
        Ok(messages)
    }

    /// The message with this id while it waits in the inbox to be read.
    pub fn unread_in_inbox(&self, message_id: i64) -> EngineResult<Option<Message>> {
        let Some(message) = self.store.message(message_id)?.filter(|it| !it.is_read) else {
            return Ok(None);
        };
        let folder = self.store.folder(message.folder_id)?;
        let in_inbox = folder.is_some_and(|folder| folder.kind == FolderKind::Inbox);
        Ok(in_inbox.then_some(message))
    }

    /// From when on a message the inbox did not have is new mail. `None` for a folder that
    /// announces none: only the inbox does, once its first sync has filled it.
    fn new_mail_since(&self, folder: &Folder) -> EngineResult<Option<i64>> {
        if folder.kind != FolderKind::Inbox || folder.synced_at.is_none() {
            return Ok(None);
        }
        // The clock of the server when it can be told, else the one of this computer.
        let known = self.store.newest_received(folder.id)?.or(folder.synced_at);
        Ok(known.map(|known| known - LATE_ARRIVAL_MILLIS))
    }

    /// Those of `messages` that are new mail: unread, just received, and not a message the
    /// cache has in another folder.
    fn new_mail(
        &self,
        account_id: i64,
        since: Option<i64>,
        messages: &[NewMessage],
    ) -> EngineResult<Vec<String>> {
        let Some(since) = since else {
            return Ok(Vec::new());
        };
        let mut found = Vec::new();
        for message in messages {
            if !message.is_read
                && !message.is_draft
                && message.received_at.is_some_and(|at| at >= since)
                && self
                    .store
                    .message_by_remote_id(account_id, &message.remote_id)?
                    .is_none()
            {
                found.push(message.remote_id.clone());
            }
        }
        Ok(found)
    }

    /// Keeps the messages just cached for [`MailEngine::take_arrivals`].
    fn remember_arrivals(&self, account_id: i64, remote_ids: &[String]) -> EngineResult<()> {
        for remote_id in remote_ids {
            let message = self.store.message_by_remote_id(account_id, remote_id)?;
            if let (Some(message), Ok(mut arrived)) = (message, self.arrived.lock()) {
                arrived.push(message.id);
            }
        }
        Ok(())
    }

    /// Whether nothing at all may be changed.
    pub fn is_read_only(&self) -> bool {
        self.writes == Writes::NONE
    }

    /// The changes of the mailbox this engine may make.
    pub fn writes(&self) -> Writes {
        self.writes
    }

    /// Whether this kind of change is allowed.
    pub fn may(&self, kind: WriteKind) -> bool {
        self.writes.allows(kind)
    }

    /// Refuses when the mailbox may not be changed this way.
    pub(crate) fn check_writable(&self, kind: WriteKind) -> EngineResult<()> {
        if self.may(kind) {
            Ok(())
        } else {
            Err(EngineError::ReadOnly)
        }
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// The settings of the mailbox kept in `area`, as the server has them now.
    pub async fn settings(&self, area: Area) -> EngineResult<Settings> {
        Ok(self.source.settings(area).await?)
    }

    /// Changes some settings of `area`, and reads them back: what the server kept is what
    /// counts, not what was asked.
    pub async fn change_settings(&self, area: Area, changes: &Settings) -> EngineResult<Settings> {
        self.check_writable(WriteKind::of_settings(area))?;
        self.source.change_settings(area, changes).await?;
        self.settings(area).await
    }

    /// Asks the mailbox who it belongs to and records the account as signed in.
    pub async fn identify(&self) -> EngineResult<Account> {
        self.identify_beside(&[]).await
    }

    /// The same for a mailbox added beside `others`, by address: one of these is refused
    /// before anything is recorded.
    pub async fn identify_beside(&self, others: &[String]) -> EngineResult<Account> {
        let mailbox = self.source.mailbox().await?;
        if others
            .iter()
            .any(|other| same_address(other, &mailbox.address))
        {
            return Err(EngineError::AlreadyHere(mailbox.address));
        }
        let account = self
            .store
            .upsert_account(&mailbox.address, &mailbox.display_name)?;
        self.store.set_session_state(account.id, "signed_in")?;
        Ok(Account {
            session_state: "signed_in".to_owned(),
            ..account
        })
    }

    /// Makes sure the mailbox that answers is the one the cache was filled from. To be called
    /// after each connection: the user may have signed in as somebody else.
    ///
    /// A mailbox whose address changed still has the folders the cache knows: it keeps its
    /// cache under the new address.
    pub async fn check_owner(&self, account_id: i64) -> EngineResult<()> {
        let mailbox = match self.source.mailbox().await {
            Ok(mailbox) => mailbox,
            Err(error @ (SourceError::SignInRequired | SourceError::Unavailable(_))) => {
                return Err(error.into());
            }
            // Outlook does not say: that alone must not keep the user from their mail.
            Err(error) => {
                tracing::warn!(%error, "the owner of the mailbox could not be checked");
                return Ok(());
            }
        };
        let account = self
            .store
            .account(account_id)?
            .ok_or(EngineError::UnknownAccount(account_id))?;
        if mailbox.address.trim().is_empty() || same_address(&account.address, &mailbox.address) {
            return Ok(());
        }
        let cached = self.store.folders(account_id)?;
        let served = self.source.folders().await?;
        let same_mailbox = served.iter().any(|folder| {
            cached
                .iter()
                .any(|known| known.remote_id == folder.remote_id)
        });
        if !same_mailbox {
            return Err(EngineError::OtherMailbox(mailbox.address));
        }
        tracing::info!("the address of the mailbox changed");
        Ok(self
            .store
            .rename_account(account_id, &mailbox.address, &mailbox.display_name)?)
    }

    /// Makes the cached folders match the mailbox.
    pub async fn sync_folders(&self, account_id: i64) -> EngineResult<Vec<Folder>> {
        let folders = self.source.folders().await?;
        Ok(self.store.replace_folders(account_id, &folders)?)
    }

    /// Syncs the messages of one folder. The first time, the latest ones up to the configured
    /// number; afterwards, page by page until a page brings nothing new.
    pub async fn sync_folder(&self, folder_id: i64) -> EngineResult<FolderReport> {
        let folder = self
            .store
            .folder(folder_id)?
            .ok_or(EngineError::UnknownFolder(folder_id))?;
        let first = folder.synced_at.is_none();
        let target = match (first, folder.kind) {
            (false, _) => usize::MAX,
            (true, FolderKind::Inbox) => self.options.initial_inbox_messages,
            (true, _) => self.options.initial_folder_messages,
        };
        let cached: HashMap<String, Option<String>> =
            self.store.remote_keys(folder.id)?.into_iter().collect();
        let new_since = self.new_mail_since(&folder)?;
        let mut report = FolderReport::default();
        let mut seen: HashSet<String> = HashSet::new();
        let mut oldest_seen: Option<i64> = None;
        let mut reached_end = false;
        let mut offset = 0;
        while offset < target {
            let limit = self.options.page_size.min(target - offset).max(1);
            let mut page = self
                .source
                .messages(&folder.remote_id, offset, limit)
                .await?;
            report.pages += 1;
            let count = page.messages.len();
            // A draft that was just sent lingers on the server for a moment: it must not
            // come back in the list as if it had not been sent.
            if folder.kind == FolderKind::Drafts {
                let sent = self.recently_sent();
                page.messages
                    .retain(|message| !sent.contains(&message.remote_id));
            }
            let changed: Vec<NewMessage> = page
                .messages
                .iter()
                .filter(|message| match cached.get(&message.remote_id) {
                    // Without a change key there is no telling: write it again.
                    Some(key) => key.is_none() || *key != message.change_key,
                    None => true,
                })
                .cloned()
                .collect();
            let new_mail = self.new_mail(folder.account_id, new_since, &changed)?;
            let stats = self.store.upsert_messages(folder.id, &changed)?;
            self.remember_arrivals(folder.account_id, &new_mail)?;
            report.inserted += stats.inserted;
            report.updated += stats.updated;
            for message in &page.messages {
                if let Some(received) = message.received_at {
                    oldest_seen = Some(oldest_seen.map_or(received, |oldest| oldest.min(received)));
                }
                seen.insert(message.remote_id.clone());
            }
            offset += count;
            if count < limit {
                reached_end = true;
                break;
            }
            if !first && changed.is_empty() {
                break;
            }
        }
        // What the cache has in the window the server just listed, but the server did not
        // list, is gone: deleted or moved elsewhere. Messages that share the timestamp of the
        // oldest one listed may sit on the next page, so they are left alone.
        let window = match (reached_end, oldest_seen) {
            (true, _) => Some(None),
            (false, Some(oldest)) => Some(Some(oldest + 1)),
            (false, None) => None,
        };
        if let Some(since) = window {
            let gone: Vec<String> = self
                .store
                .remote_ids_since(folder.id, since)?
                .into_iter()
                .filter(|remote_id| !seen.contains(remote_id))
                .collect();
            report.removed = self.store.forget_remote_ids(folder.account_id, &gone)?;
        }
        self.store.set_folder_sync(folder.id, None, now_millis())?;
        Ok(report)
    }

    /// Sends the pending actions, then syncs the folders and the messages of those that need
    /// it: the inbox first, then the folders never synced or whose counters moved.
    pub async fn sync(&self, account_id: i64) -> EngineResult<SyncReport> {
        self.sync_where(account_id, |_| true).await
    }

    /// Like [`MailEngine::sync`] for the inbox alone: what the poller runs most often.
    pub async fn sync_inbox(&self, account_id: i64) -> EngineResult<SyncReport> {
        self.sync_where(account_id, |folder| folder.kind == FolderKind::Inbox)
            .await
    }

    async fn sync_where(
        &self,
        account_id: i64,
        wanted: impl Fn(&Folder) -> bool,
    ) -> EngineResult<SyncReport> {
        let flushed = self.flush_outbox(account_id).await?;
        if flushed.waiting > 0 {
            return Err(EngineError::ActionsPending(flushed.waiting));
        }
        let before: HashMap<String, (i64, i64)> = self
            .store
            .folders(account_id)?
            .into_iter()
            .map(|folder| (folder.remote_id, (folder.total_count, folder.unread_count)))
            .collect();
        let mut folders = self.sync_folders(account_id).await?;
        folders.sort_by_key(|folder| folder.kind != FolderKind::Inbox);
        let mut report = SyncReport::default();
        for folder in folders.iter().filter(|folder| wanted(folder)) {
            let moved =
                before.get(&folder.remote_id) != Some(&(folder.total_count, folder.unread_count));
            if folder.kind == FolderKind::Inbox || folder.synced_at.is_none() || moved {
                report.add(self.sync_folder(folder.id).await?);
            }
        }
        Ok(report)
    }

    /// The body of a message: from the cache, else fetched, sanitized and cached.
    ///
    /// A body cached before Rustlook kept its styling is fetched once more when the server
    /// can be reached; offline, the plain one is all there is and it does.
    pub async fn body(&self, message_id: i64) -> EngineResult<MessageBody> {
        let cached = self.store.body(message_id)?;
        // A body cached before Rustlook kept its styled version, or before the message said
        // whether its sender is a colleague or whether it is about a meeting, is fetched once
        // more.
        if let Some(body) = &cached
            && body.rich.is_some()
            && body.sender_checked
            && body.kind_known
        {
            return Ok(body.clone());
        }
        let message = self
            .store
            .message(message_id)?
            .ok_or(EngineError::UnknownMessage(message_id))?;
        let fetched = match (self.source.body(&message.remote_id).await, cached) {
            (Ok(fetched), _) => fetched,
            (Err(_), Some(plain)) => return Ok(plain),
            (Err(error), None) => return Err(error.into()),
        };
        let (html, rich) = match fetched.content {
            BodyContent::Html(html) => (sanitize(&html), sanitize_rich(&html)),
            BodyContent::Text(text) => {
                let html = Document::from_plain_text(&text).to_html();
                (html.clone(), html)
            }
        };
        let text = Document::from_sanitized_html(&html).to_text();
        self.store.set_body(message_id, &html, &text)?;
        self.store.set_rich_body(message_id, &rich)?;
        if let Some(recipients) = &fetched.recipients {
            self.store.set_recipients(
                message_id,
                &recipients.to,
                &recipients.cc,
                &recipients.bcc,
            )?;
        }
        self.store
            .replace_attachments(message_id, &fetched.attachments)?;
        self.store.set_kind(message_id, fetched.kind)?;
        if let Some(internal) = fetched.sender_internal {
            self.store.set_sender_internal(message_id, internal)?;
        }
        self.store
            .body(message_id)?
            .ok_or(EngineError::UnknownMessage(message_id))
    }

    /// The photo of the person at `address`, from the cache while it is fresh, otherwise
    /// from the server. `None` when they have none. Offline, a stale photo is still given.
    pub async fn photo(&self, account_id: i64, address: &str) -> EngineResult<Option<Vec<u8>>> {
        let now = now_millis() / 1000;
        let cached = self.store.photo(account_id, address)?;
        if let Some(cached) = &cached
            && now - cached.fetched_at < PHOTO_FRESHNESS_SECONDS
        {
            return Ok(cached.data.clone());
        }
        match (self.source.photo(address).await, cached) {
            (Ok(data), _) => {
                self.store
                    .set_photo(account_id, address, data.as_deref(), now)?;
                Ok(data)
            }
            (Err(_), Some(stale)) => Ok(stale.data),
            (Err(error), None) => Err(error.into()),
        }
    }

    /// What the mailbox and the directory know of the person at `address`, asked from the
    /// server each time: it is only wanted when someone looks at the card of that person.
    pub async fn person_details(&self, address: &str) -> EngineResult<Vec<Detail>> {
        Ok(self.source.person_details(address).await?)
    }

    /// Asks the server to search the whole mailbox and adds what it finds to the cache, each
    /// message in its folder. Returns how many messages the cache did not have. Searching
    /// the cache again then gives local and server results merged, each message once.
    pub async fn search_server(
        &self,
        account_id: i64,
        text: &str,
        limit: usize,
    ) -> EngineResult<usize> {
        if text.trim().is_empty() {
            return Ok(0);
        }
        let found = self.source.search(text, limit).await?;
        let folders: HashMap<String, i64> = self
            .store
            .folders(account_id)?
            .into_iter()
            .map(|folder| (folder.remote_id, folder.id))
            .collect();
        let mut added = 0;
        for found in found {
            // A folder Rustlook does not show (calendar, contacts) or does not know yet.
            let Some(folder_id) = folders.get(&found.folder_remote_id) else {
                continue;
            };
            let known = self
                .store
                .message_by_remote_id(account_id, &found.message.remote_id)?;
            // What the cache has is at least as fresh as a search result, and may carry
            // local changes that are still waiting to be sent.
            if known.is_none() {
                self.store.upsert_messages(*folder_id, &[found.message])?;
                added += 1;
            }
        }
        Ok(added)
    }

    /// Fetches the bodies that are not cached yet, e.g. of the neighbours of the message
    /// being read. Stops quietly at the first failure: this is only a head start.
    pub async fn prefetch_bodies(&self, message_ids: &[i64]) -> usize {
        let mut fetched = 0;
        for id in message_ids {
            match self.store.body(*id) {
                Ok(Some(_)) => continue,
                Ok(None) => {}
                Err(_) => break,
            }
            if self.body(*id).await.is_err() {
                break;
            }
            fetched += 1;
        }
        fetched
    }

    /// Drops the cached bodies older than the retention of the settings, and the events of the
    /// calendar as old as them. Returns how many bodies went.
    pub fn purge_old_bodies(&self, sync: &config::Sync, now: i64) -> EngineResult<usize> {
        let retention = config::Config {
            sync: sync.clone(),
            ..config::Config::default()
        };
        match retention.body_retention_cutoff(now) {
            Some(cutoff) => {
                self.store.purge_events_before(cutoff)?;
                Ok(self.store.purge_bodies_before(cutoff)?)
            }
            None => Ok(0),
        }
    }
}

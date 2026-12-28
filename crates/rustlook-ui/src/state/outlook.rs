//! The settings of the mailbox, which Rustlook shares with Outlook on the web.
//!
//! They are read from the server and changed there. As in Outlook, what the user changes in
//! the settings window is kept aside until it is saved. A few of these settings also decide
//! how Rustlook behaves: they are read once after the first sync.

use std::collections::BTreeMap;
use std::time::Duration;

use gpui_kit::{Context, Task};
use rustlook_core::engine::EngineError;
use rustlook_core::source::{Area, Key, Settings, SourceError, Value, WriteKind};

use super::{AppState, StateEvent};

/// The areas with settings Rustlook itself follows.
const FOLLOWED: [Area; 2] = [Area::Mail, Area::View];
/// And the one with the density of the list.
const LOOK: Area = Area::Display;

/// How the last save ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    /// The server has everything as asked.
    Kept,
    /// The server took the change, and still has another value for these.
    Changed(Vec<Key>),
    Failed(String),
}

/// What is known of the settings of the mailbox, and what the user is changing.
#[derive(Default)]
pub struct MailboxSettings {
    /// As the server had them when they were last read.
    kept: BTreeMap<Area, Settings>,
    /// Why an area could not be read.
    failed: BTreeMap<Area, String>,
    /// What the user changed and did not save yet.
    edits: Settings,
    reading: bool,
    saving: bool,
    saved: Option<Saved>,
    task: Option<Task<()>>,
    /// Marks the open message as read once it was open long enough.
    seen_task: Option<Task<()>>,
    /// The open message, to mark as read when another one opens.
    seen: Option<i64>,
}

impl MailboxSettings {
    /// The setting as the window shows it: as the user is changing it, or as it is kept.
    pub fn shown(&self, key: Key) -> Option<&Value> {
        self.edits.get(&key).or_else(|| self.kept(key))
    }

    /// The setting as the server has it.
    pub fn kept(&self, key: Key) -> Option<&Value> {
        self.kept.get(&key.area())?.get(&key)
    }

    pub fn is_known(&self, area: Area) -> bool {
        self.kept.contains_key(&area)
    }

    /// Why the settings of `area` are not there.
    pub fn failure(&self, area: Area) -> Option<&str> {
        self.failed.get(&area).map(String::as_str)
    }

    pub fn edits(&self) -> &Settings {
        &self.edits
    }

    pub fn is_reading(&self) -> bool {
        self.reading
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    pub fn saved(&self) -> Option<&Saved> {
        self.saved.as_ref()
    }

    /// Whether saving would turn automatic replies on, or change them while they are.
    pub fn sends_replies(&self) -> bool {
        self.edits.keys().any(|key| key.area() == Area::Replies)
            && !matches!(
                self.shown(Key::ReplyState),
                None | Some(Value::Choice("off"))
            )
    }

    fn is_on(&self, key: Key, unknown: bool) -> bool {
        match self.kept(key) {
            Some(Value::Toggle(on)) => *on,
            _ => unknown,
        }
    }

    fn choice(&self, key: Key) -> Option<&'static str> {
        match self.kept(key) {
            Some(Value::Choice(word)) => Some(word),
            _ => None,
        }
    }
}

/// How tall a line of the message list is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Density {
    #[default]
    Full,
    Medium,
    Compact,
}

/// How the message list is drawn, from the settings of the mailbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListLook {
    /// Whether the sender is above the subject, or under it.
    pub sender_first: bool,
    /// Whether a line shows the start of the message.
    pub preview: bool,
    pub pictures: bool,
    pub date_headers: bool,
    pub density: Density,
}

/// When an unread message that was opened is marked as read.
enum Seen {
    Now,
    After(Duration),
    OnLeaving,
    Never,
}

impl AppState {
    pub fn outlook(&self) -> &MailboxSettings {
        &self.outlook
    }

    /// Whether the settings kept in `area` may be changed from here.
    pub fn may_change_settings(&self, area: Area) -> bool {
        self.may(WriteKind::of_settings(area))
    }

    pub fn list_look(&self) -> ListLook {
        let settings = &self.outlook;
        ListLook {
            sender_first: settings.is_on(Key::SenderFirst, true),
            preview: settings.is_on(Key::MessagePreview, true),
            pictures: settings.is_on(Key::SenderPictures, true),
            date_headers: settings.is_on(Key::DateHeaders, true),
            density: match settings.choice(Key::Density) {
                Some("medium") => Density::Medium,
                Some("compact") => Density::Compact,
                _ => Density::Full,
            },
        }
    }

    /// Whether a new message has its Bcc field from the start.
    pub fn always_show_bcc(&self) -> bool {
        self.outlook.is_on(Key::AlwaysShowBcc, false)
    }

    /// Reads the settings Rustlook follows, unless they are known already.
    pub(super) fn read_settings_once(&mut self, cx: &mut Context<Self>) {
        let areas: Vec<Area> = FOLLOWED
            .into_iter()
            .chain([LOOK])
            .filter(|area| !self.outlook.is_known(*area) && self.outlook.failure(*area).is_none())
            .collect();
        self.read_areas(areas, cx);
    }

    /// Reads every setting of the mailbox again.
    pub fn read_settings(&mut self, cx: &mut Context<Self>) {
        self.read_areas(Area::ALL.to_vec(), cx);
    }

    pub(super) fn read_areas(&mut self, areas: Vec<Area>, cx: &mut Context<Self>) {
        if areas.is_empty() || self.outlook.reading || self.outlook.saving {
            return;
        }
        self.outlook.reading = true;
        cx.notify();
        let engine = self.engine.clone();
        let work = self.engine_task(cx, async move {
            let mut read = Vec::new();
            for area in areas {
                read.push((area, engine.settings(area).await));
            }
            read
        });
        self.outlook.task = Some(cx.spawn(async move |this, cx| {
            let read = work.await.unwrap_or_default();
            _ = this.update(cx, |state, cx| {
                state.outlook.reading = false;
                for (area, outcome) in read {
                    match outcome {
                        Ok(settings) => state.settings_read(area, settings),
                        Err(error) => {
                            tracing::warn!(area = area.name(), %error, "settings not read");
                            let transient = matches!(
                                &error,
                                EngineError::Source(
                                    SourceError::SignInRequired | SourceError::Unavailable(_)
                                )
                            );
                            // What is known still stands while the server is away.
                            if !(transient && state.outlook.is_known(area)) {
                                state.outlook.failed.insert(area, error.to_string());
                            }
                        }
                    }
                }
                state.settings_changed(cx);
            });
        }));
    }

    fn settings_read(&mut self, area: Area, settings: Settings) {
        self.outlook.failed.remove(&area);
        // An edit that says what the server has by now changes nothing.
        self.outlook
            .edits
            .retain(|key, value| key.area() != area || settings.get(key) != Some(value));
        self.outlook.kept.insert(area, settings);
    }

    /// What follows the settings is drawn again.
    fn settings_changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(StateEvent::ListChanged);
        cx.notify();
    }

    /// Changes a setting in the window. Nothing leaves before [`AppState::save_settings`].
    pub fn edit_setting(&mut self, key: Key, value: Value, cx: &mut Context<Self>) {
        if !key.kind().accepts(&value) || !self.may_change_settings(key.area()) {
            return;
        }
        self.outlook.saved = None;
        if self.outlook.kept(key) == Some(&value) {
            self.outlook.edits.remove(&key);
        } else {
            self.outlook.edits.insert(key, value);
        }
        cx.notify();
    }

    /// Forgets the changes that were not saved.
    pub fn discard_settings(&mut self, cx: &mut Context<Self>) {
        self.outlook.edits.clear();
        self.outlook.saved = None;
        cx.notify();
    }

    /// Sends the changes to the server, area by area, and shows what it kept. What could not
    /// be saved stays in the window.
    pub fn save_settings(&mut self, cx: &mut Context<Self>) {
        if self.outlook.edits.is_empty() || self.outlook.saving {
            return;
        }
        let mut changes: BTreeMap<Area, Settings> = BTreeMap::new();
        for (key, value) in &self.outlook.edits {
            changes
                .entry(key.area())
                .or_default()
                .insert(*key, value.clone());
        }
        self.outlook.saving = true;
        self.outlook.reading = false;
        self.outlook.saved = None;
        cx.notify();
        let engine = self.engine.clone();
        let work = self.engine_task(cx, async move {
            let mut done = Vec::new();
            for (area, changes) in changes {
                let outcome = engine.change_settings(area, &changes).await;
                done.push((area, changes, outcome));
            }
            done
        });
        self.outlook.task = Some(cx.spawn(async move |this, cx| {
            let done = work.await;
            _ = this.update(cx, |state, cx| {
                state.outlook.saving = false;
                state.outlook.saved = Some(match done {
                    Some(done) => state.settings_saved(done),
                    None => Saved::Failed("the save stopped unexpectedly".into()),
                });
                state.settings_changed(cx);
            });
        }));
    }

    fn settings_saved(
        &mut self,
        done: Vec<(Area, Settings, Result<Settings, EngineError>)>,
    ) -> Saved {
        let mut different = Vec::new();
        let mut failure = None;
        for (area, asked, outcome) in done {
            match outcome {
                Ok(settings) => {
                    for (key, value) in asked {
                        if settings.get(&key) != Some(&value) {
                            different.push(key);
                        }
                        // Unless the user changed it again in the meantime.
                        if self.outlook.edits.get(&key) == Some(&value) {
                            self.outlook.edits.remove(&key);
                        }
                    }
                    self.settings_read(area, settings);
                }
                Err(error) => {
                    tracing::warn!(area = area.name(), %error, "settings not saved");
                    failure.get_or_insert(error.to_string());
                }
            }
        }
        match failure {
            Some(failure) => Saved::Failed(failure),
            None if different.is_empty() => Saved::Kept,
            None => Saved::Changed(different),
        }
    }

    // -----------------------------------------------------------------------------------
    // What Rustlook does with them
    // -----------------------------------------------------------------------------------

    fn when_seen(&self) -> Seen {
        match self.outlook.choice(Key::MarkAsRead) {
            Some("never") => Seen::Never,
            Some("on_leaving") => Seen::OnLeaving,
            Some("delayed") => match self.outlook.kept(Key::MarkAsReadDelay) {
                Some(Value::Number(seconds)) if *seconds > 0 => {
                    Seen::After(Duration::from_secs(*seconds as u64))
                }
                _ => Seen::Now,
            },
            _ => Seen::Now,
        }
    }

    /// An unread message is open with its text: it is marked as read now, later, or not.
    pub(super) fn message_seen(&mut self, id: i64, cx: &mut Context<Self>) {
        match self.when_seen() {
            Seen::Now => self.mark_read(&[id], true, cx),
            Seen::Never => {}
            Seen::OnLeaving => self.outlook.seen = Some(id),
            Seen::After(delay) => {
                self.outlook.seen_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    _ = this.update(cx, |state, cx| state.mark_read(&[id], true, cx));
                }));
            }
        }
    }

    /// The open message gives way to `next`, or to nothing.
    pub(super) fn leave_message(&mut self, next: Option<i64>, cx: &mut Context<Self>) {
        if self.outlook.seen.is_some() && self.outlook.seen == next {
            return;
        }
        self.outlook.seen_task = None;
        if let Some(seen) = self.outlook.seen.take() {
            self.mark_read(&[seen], true, cx);
        }
    }

    /// The user decided for these messages: they are no longer marked as read by themselves.
    pub(super) fn forget_seen(&mut self, ids: &[i64]) {
        self.outlook.seen_task = None;
        self.outlook.seen.take_if(|seen| ids.contains(seen));
    }

    /// The place in the list that is selected once the line at `position` is gone.
    pub(super) fn place_after_removal(&self, position: usize) -> Option<usize> {
        match self.outlook.choice(Key::AfterRemoval) {
            Some("list") => None,
            Some("previous") => Some(position.saturating_sub(1)),
            _ => Some(position),
        }
    }
}

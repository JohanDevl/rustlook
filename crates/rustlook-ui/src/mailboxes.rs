//! The mailboxes of the window: each one is an [`AppState`] of its own, with its cache, its
//! browser profile and its session. All of them keep in step with their server; the window
//! shows one at a time.
//!
//! `config.toml` is one for all: a setting changed from one mailbox reaches the others.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Subscription};
use rustlook_core::config::Config;
use rustlook_core::paths::FIRST_MAILBOX;
use rustlook_core::source::Session;
use rustlook_core::store::Message;

use crate::state::{Activity, AppState, Place, StateEvent, runtime};

/// Where the files of the mailboxes are: makes room for one more, and clears it.
pub trait Host {
    /// One more mailbox, empty, with its number. Nobody has signed in to it yet.
    fn open(&self, config: &Config, cx: &mut App) -> Result<(u32, Entity<AppState>), String>;

    /// Notes that this mailbox is removed: from here on it never comes back.
    fn mark_removed(&self, number: u32) -> Result<(), String>;

    /// Closes the connection of a mailbox marked as removed, and deletes its session and its
    /// files, in the background.
    fn delete(&self, number: u32, session: Option<Arc<dyn Session>>);
}

/// Something about the mailboxes the window has to show.
#[derive(Clone)]
pub enum MailboxesEvent {
    /// The window shows another mailbox from now on.
    Shown,
    /// Something happened in a mailbox the window does not show.
    Elsewhere(Entity<AppState>, StateEvent),
    /// The mailbox that was being added is one Rustlook has already: it was not added.
    AlreadyHere(String),
    /// New mail in the inbox of a mailbox, shown or not, newest first.
    MailArrived(Entity<AppState>, Vec<Message>),
    /// The window has to show this place of a mailbox.
    Reveal(Entity<AppState>, Place),
}

struct Mailbox {
    number: u32,
    state: Entity<AppState>,
    _subscriptions: [Subscription; 2],
}

/// What the list of mailboxes says of one of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// The name of its owner, or their address. `None` until they have signed in.
    pub name: Option<String>,
    pub address: String,
    pub unread: i64,
    /// Whether the user has to sign in again.
    pub signed_out: bool,
}

impl Summary {
    pub fn of(state: &AppState) -> Self {
        let address = state
            .account
            .as_ref()
            .map(|account| account.address.clone())
            .unwrap_or_default();
        let name = state
            .account
            .as_ref()
            .map(|account| account.display_name.trim())
            .map(|name| if name.is_empty() { &address } else { name }.to_owned());
        Summary {
            name,
            unread: state.inbox_unread(),
            signed_out: matches!(
                state.activity,
                Activity::SignInRequired | Activity::OtherMailbox(_)
            ),
            address,
        }
    }
}

/// The mailboxes, in the order they were added. There is always one.
pub struct Mailboxes {
    all: Vec<Mailbox>,
    shown: usize,
    host: Option<Rc<dyn Host>>,
    /// The settings every mailbox has.
    config: Config,
}

impl EventEmitter<MailboxesEvent> for Mailboxes {}

impl Mailboxes {
    /// One mailbox, with no way to add another.
    pub fn only(state: Entity<AppState>, cx: &mut App) -> Entity<Self> {
        Mailboxes::new(state, Vec::new(), None, cx)
    }

    /// The first mailbox, which is shown, and those added beside it with their numbers.
    pub fn new(
        first: Entity<AppState>,
        added: Vec<(u32, Entity<AppState>)>,
        host: Option<Rc<dyn Host>>,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            let config = first.read(cx).config().clone();
            let mut mailboxes = Mailboxes {
                all: Vec::new(),
                shown: 0,
                host,
                config,
            };
            mailboxes.push(FIRST_MAILBOX, first, cx);
            for (number, state) in added {
                state.update(cx, |state, cx| state.set_shown(false, cx));
                mailboxes.push(number, state, cx);
            }
            mailboxes.tell_others(cx);
            mailboxes
        })
    }

    fn push(&mut self, number: u32, state: Entity<AppState>, cx: &mut Context<Self>) {
        let subscriptions = [
            cx.observe(&state, Self::on_change),
            cx.subscribe(&state, Self::on_event),
        ];
        self.all.push(Mailbox {
            number,
            state,
            _subscriptions: subscriptions,
        });
    }

    /// The mailbox the window shows.
    pub fn shown(&self) -> &Entity<AppState> {
        &self.all[self.shown].state
    }

    pub fn states(&self) -> impl Iterator<Item = &Entity<AppState>> {
        self.all.iter().map(|mailbox| &mailbox.state)
    }

    /// The mailboxes with their numbers.
    pub fn numbered(&self) -> impl Iterator<Item = (u32, &Entity<AppState>)> {
        self.all
            .iter()
            .map(|mailbox| (mailbox.number, &mailbox.state))
    }

    /// The first mailbox, which is never removed. It runs the server for AI agents.
    pub fn first(&self) -> &Entity<AppState> {
        &self.all[0].state
    }

    /// Whether there are several, to choose from.
    pub fn several(&self) -> bool {
        self.all.len() > 1
    }

    pub fn can_add(&self) -> bool {
        self.host.is_some()
    }

    /// Whether this mailbox can be removed. The first one stays: it runs the server for AI
    /// agents.
    pub fn can_remove(&self, state: &Entity<AppState>) -> bool {
        self.host.is_some()
            && self
                .position(state)
                .is_some_and(|index| self.all[index].number != FIRST_MAILBOX)
    }

    fn position(&self, state: &Entity<AppState>) -> Option<usize> {
        self.all.iter().position(|mailbox| mailbox.state == *state)
    }

    /// Shows this mailbox in the window.
    pub fn show(&mut self, state: &Entity<AppState>, cx: &mut Context<Self>) {
        if let Some(index) = self.position(state).filter(|index| *index != self.shown) {
            let before = self.shown().clone();
            before.update(cx, |state, cx| state.set_shown(false, cx));
            self.now_shows(index, cx);
        }
    }

    /// Goes to a place of a mailbox, in the window when there is one: it may have a message to
    /// save first. The next window opens there otherwise.
    pub fn reveal(&mut self, state: &Entity<AppState>, place: Place, cx: &mut Context<Self>) {
        if cx.windows().is_empty() {
            self.show(state, cx);
            state.update(cx, |state, cx| state.go_to(place, cx));
        } else {
            cx.emit(MailboxesEvent::Reveal(state.clone(), place));
        }
    }

    fn now_shows(&mut self, index: usize, cx: &mut Context<Self>) {
        self.shown = index;
        self.shown().clone().update(cx, |state, cx| {
            state.set_shown(true, cx);
            // Nothing to look for until somebody has signed in, and it would be in the way of
            // the sign-in.
            if state.account.is_some() {
                state.check_mail(cx);
            }
        });
        cx.emit(MailboxesEvent::Shown);
        cx.notify();
    }

    /// The mailbox after the one shown, and the first one after the last.
    pub fn next(&self) -> &Entity<AppState> {
        &self.all[(self.shown + 1) % self.all.len()].state
    }

    /// Adds a mailbox, shows it and lets the user sign in to it. One nobody has signed in to
    /// yet is used first.
    pub fn add(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let Some(host) = self.host.clone() else {
            return Ok(());
        };
        let waiting = self
            .states()
            .find(|state| state.read(cx).account.is_none())
            .cloned();
        let state = match waiting {
            Some(state) => state,
            None => {
                let (number, state) = host.open(&self.config, cx)?;
                self.push(number, state.clone(), cx);
                self.forget_number(number, cx);
                self.tell_others(cx);
                state
            }
        };
        self.show(&state, cx);
        state.update(cx, |state, cx| {
            if state.has_session() {
                state.sign_in(cx);
            } else {
                state.sync(cx);
            }
        });
        Ok(())
    }

    /// Removes a mailbox from this computer: its cache, its session and its files. Nothing
    /// changes on the server.
    pub fn remove(
        &mut self,
        state: &Entity<AppState>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (Some(host), Some(index)) = (self.host.clone(), self.position(state)) else {
            return Ok(());
        };
        if !self.can_remove(state) {
            return Ok(());
        }
        // Before anything else: whatever happens next, the mailbox is gone at the next start.
        host.mark_removed(self.all[index].number)?;
        let removed = self.all.remove(index);
        if index == self.shown {
            // The first one is never removed: there is one before.
            self.now_shows(index - 1, cx);
        } else if index < self.shown {
            self.shown -= 1;
        }
        let session = removed.state.update(cx, |state, _| state.retire());
        host.delete(removed.number, session);
        self.forget_number(removed.number, cx);
        self.tell_others(cx);
        cx.notify();
        Ok(())
    }

    /// What the settings say of an earlier mailbox that had the same number is not about this
    /// one: agents may not reach it, and the calendar shows it.
    fn forget_number(&self, number: u32, cx: &mut Context<Self>) {
        self.first().clone().update(cx, |state, cx| {
            if state.config().mcp.mailboxes.contains(&number) {
                state.change_agent_access(|mcp| mcp.allow_mailbox(number, false), cx);
            }
            if state.config().calendar.hidden_mailboxes.contains(&number) {
                state.change_calendar(|calendar| calendar.show_mailbox(number, true), cx);
            }
        });
    }

    /// Looks for new mail in every mailbox.
    pub fn check_mail(&self, cx: &mut Context<Self>) {
        for mailbox in &self.all {
            mailbox.state.update(cx, |state, cx| state.check_mail(cx));
        }
    }

    /// Closes every connection, waiting for them. For the moment the app quits.
    pub fn disconnect(&self, cx: &mut Context<Self>) {
        // All at once: each browser takes a moment to write its session to disk.
        let closing: Vec<_> = self
            .all
            .iter()
            .filter_map(|mailbox| mailbox.state.update(cx, |state, _| state.release()))
            .map(|session| runtime().spawn(async move { session.disconnect().await }))
            .collect();
        runtime().block_on(async {
            for closed in closing {
                _ = closed.await;
            }
        });
    }

    fn on_change(&mut self, changed: Entity<AppState>, cx: &mut Context<Self>) {
        if *changed.read(cx).config() != self.config {
            self.config = changed.read(cx).config().clone();
            for mailbox in self.all.iter().filter(|mailbox| mailbox.state != changed) {
                mailbox
                    .state
                    .update(cx, |state, cx| state.adopt_config(&self.config, cx));
            }
        }
        self.tell_others(cx);
        // The list of mailboxes says how many messages are unread in each.
        cx.notify();
    }

    fn on_event(&mut self, state: Entity<AppState>, event: &StateEvent, cx: &mut Context<Self>) {
        match event {
            StateEvent::AlreadyHere(address) => self.drop_duplicate(&state, address, cx),
            StateEvent::MailArrived(messages) => {
                cx.emit(MailboxesEvent::MailArrived(state, messages.clone()));
            }
            _ if state != *self.shown() => {
                cx.emit(MailboxesEvent::Elsewhere(state, event.clone()));
            }
            _ => {}
        }
    }

    /// The user signed in, for a new mailbox, to one that is there already: shows that one.
    fn drop_duplicate(&mut self, state: &Entity<AppState>, address: &str, cx: &mut Context<Self>) {
        let known = self
            .states()
            .find(|known| {
                let account = known.read(cx).account.as_ref();
                account.is_some_and(|account| account.address.eq_ignore_ascii_case(address.trim()))
            })
            .cloned();
        if let Some(known) = known.filter(|_| state == self.shown()) {
            self.show(&known, cx);
        }
        if let Err(reason) = self.remove(state, cx) {
            tracing::warn!(%reason, "a mailbox added twice could not be removed");
        }
        cx.emit(MailboxesEvent::AlreadyHere(address.to_owned()));
    }

    /// Tells each mailbox the addresses of the others.
    fn tell_others(&self, cx: &mut Context<Self>) {
        let addresses: Vec<Option<String>> = self
            .states()
            .map(|state| {
                let account = state.read(cx).account.as_ref();
                account.map(|account| account.address.clone())
            })
            .collect();
        for (index, mailbox) in self.all.iter().enumerate() {
            let others = addresses
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .filter_map(|(_, address)| address.clone())
                .collect();
            mailbox
                .state
                .update(cx, |state, cx| state.set_others(others, cx));
        }
    }
}

//! What tells the user about new mail outside the window: a notification of the OS, a sound,
//! and the number of unread messages on the icon of Rustlook. None of it needs a window.
//!
//! The notifications themselves are the ones of GPUI: the notification center on macOS, toasts
//! on Windows, the desktop's service on Linux. macOS only shows those of an app that runs from
//! its bundle, not of one started by Cargo.

use std::collections::HashSet;

use gpui_kit::{
    App, AppContext as _, Context, Entity, Global, SharedString, Subscription, SystemNotification,
    SystemNotificationResponse,
};
use rustlook_core::APP_NAME;
use rustlook_core::store::Message;

use crate::i18n::{Pair, Text, t};
use crate::mailboxes::{Mailboxes, MailboxesEvent};
use crate::state::{Activity, AppState, Place};
use crate::workspace::one_line;
use crate::{chime, shell};

/// Who Rustlook is for the OS. The same as in the bundle of macOS.
const IDENTIFIER: &str = "io.github.johandevl.rustlook";

/// More new messages than this at once make one notification for all of them: the first check
/// of the morning may bring dozens.
const ONE_BY_ONE: usize = 3;
/// How many notifications are watched, to take them back once their message is read.
const WATCHED: usize = 50;

const NAME_LENGTH: usize = 80;
const SUBJECT_LENGTH: usize = 120;
const PREVIEW_LENGTH: usize = 160;

const NEW_MESSAGES: Pair = Pair("new messages", "nouveaux messages");
const SIGN_IN_TITLE: Pair = Pair("Sign in again", "Reconnectez-vous");
const SIGN_IN_BODY: Pair = Pair(
    "Your Outlook session has ended: new mail no longer reaches Rustlook.",
    "Votre session Outlook a pris fin : les nouveaux messages n'arrivent plus dans Rustlook.",
);

/// What a click on a notification leads to. It travels as the tag of the notification, which
/// macOS keeps from one run to the next. So a message goes by its id on the server: the cache
/// may give its own ids again.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Message { mailbox: u32, remote_id: String },
    Inbox(u32),
    SignIn(u32),
}

impl Target {
    fn tag(&self) -> SharedString {
        match self {
            Target::Message { mailbox, remote_id } => format!("message:{mailbox}:{remote_id}"),
            Target::Inbox(mailbox) => format!("inbox:{mailbox}"),
            Target::SignIn(mailbox) => format!("sign-in:{mailbox}"),
        }
        .into()
    }

    fn parse(tag: &str) -> Option<Target> {
        let (kind, rest) = tag.split_once(':')?;
        match kind {
            "message" => {
                let (mailbox, remote_id) = rest.split_once(':')?;
                Some(Target::Message {
                    mailbox: mailbox.parse().ok()?,
                    remote_id: remote_id.to_owned(),
                })
            }
            "inbox" => Some(Target::Inbox(rest.parse().ok()?)),
            "sign-in" => Some(Target::SignIn(rest.parse().ok()?)),
            _ => None,
        }
    }

    fn mailbox(&self) -> u32 {
        match self {
            Target::Message { mailbox, .. } | Target::Inbox(mailbox) | Target::SignIn(mailbox) => {
                *mailbox
            }
        }
    }
}

/// A notification about messages, for as long as one of them is unread in the inbox.
struct Posted {
    target: Target,
    messages: Vec<i64>,
}

struct Notifier {
    mailboxes: Entity<Mailboxes>,
    posted: Vec<Posted>,
    /// The mailboxes whose user knows that they have to sign in again.
    signed_out: HashSet<u32>,
    /// The number the icon shows.
    unread: i64,
    _subscriptions: [Subscription; 2],
}

struct Running(Entity<Notifier>);

impl Global for Running {}

/// Tells the OS who Rustlook is. To be called first: Windows shows no notification without it.
pub fn identify(cx: &App) {
    cx.set_app_identity(IDENTIFIER, APP_NAME);
}

/// Has macOS ask the user, once and for all, whether Rustlook may show notifications and a
/// number on its icon. GPUI only asks with the first notification, which would then be lost,
/// and not for the number.
#[cfg(target_os = "macos")]
pub fn ask_permission() {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSBundle, NSError};
    use objc2_user_notifications::{UNAuthorizationOptions, UNUserNotificationCenter};

    // Outside of a bundle, macOS ends the process that asks.
    if NSBundle::mainBundle().bundleIdentifier().is_none() {
        return;
    }
    let asked = std::thread::Builder::new()
        .name("notification-permission".into())
        .spawn(|| {
            let answered = RcBlock::new(|granted: Bool, _: *mut NSError| {
                tracing::debug!(granted = granted.as_bool(), "permission to notify");
            });
            UNUserNotificationCenter::currentNotificationCenter()
                .requestAuthorizationWithOptions_completionHandler(
                    UNAuthorizationOptions::Alert
                        | UNAuthorizationOptions::Sound
                        | UNAuthorizationOptions::Badge,
                    &answered,
                );
        });
    if let Err(error) = asked {
        tracing::warn!(%error, "macOS could not be asked for the right to notify");
    }
}

/// The other systems do not ask.
#[cfg(not(target_os = "macos"))]
pub fn ask_permission() {}

/// Starts to tell about the new mail of these mailboxes. To be called once, after
/// [`identify`] and [`shell::init`].
pub fn init(mailboxes: Entity<Mailboxes>, cx: &mut App) {
    let notifier = cx.new(|cx| {
        let subscriptions = [
            cx.observe(&mailboxes, |this: &mut Notifier, _, cx| this.refresh(cx)),
            cx.subscribe(&mailboxes, |this, _, event, cx| {
                if let MailboxesEvent::MailArrived(state, messages) = event {
                    this.announce(state, messages, cx);
                }
            }),
        ];
        let mut notifier = Notifier {
            mailboxes,
            posted: Vec::new(),
            signed_out: HashSet::new(),
            unread: 0,
            _subscriptions: subscriptions,
        };
        notifier.refresh(cx);
        notifier
    });
    cx.set_global(Running(notifier));
    cx.on_system_notification_response(respond);
}

/// The user clicked a notification, maybe one of an earlier run.
fn respond(response: SystemNotificationResponse, cx: &mut App) {
    if let Some(notifier) = cx.try_global::<Running>().map(|running| running.0.clone())
        && let Some(target) = Target::parse(&response.tag)
    {
        let mailboxes = notifier.read(cx).mailboxes.clone();
        let state = state_of(&mailboxes, target.mailbox(), cx);
        if let Some(state) = state {
            let place = match &target {
                Target::Message { remote_id, .. } => state
                    .read(cx)
                    .message_by_remote_id(remote_id)
                    .map_or(Place::Inbox, |message| Place::Message(message.id)),
                Target::Inbox(_) => Place::Inbox,
                Target::SignIn(_) => Place::AsLeft,
            };
            mailboxes.update(cx, |mailboxes, cx| mailboxes.reveal(&state, place, cx));
        }
        cx.dismiss_system_notification(&response.tag).detach();
    }
    shell::show(cx);
}

fn state_of(mailboxes: &Entity<Mailboxes>, number: u32, cx: &App) -> Option<Entity<AppState>> {
    mailboxes
        .read(cx)
        .numbered()
        .find(|(other, _)| *other == number)
        .map(|(_, state)| state.clone())
}

/// Whether the user has Rustlook before their eyes.
fn in_front(cx: &mut App) -> bool {
    cx.windows().into_iter().any(|window| {
        window
            .update(cx, |_, window, _| window.is_window_active())
            .unwrap_or(false)
    })
}

impl Notifier {
    /// Tells about new mail, newest first, unless the user sees it come.
    fn announce(&mut self, state: &Entity<AppState>, messages: &[Message], cx: &mut Context<Self>) {
        let mailboxes = self.mailboxes.read(cx);
        let Some((mailbox, _)) = mailboxes.numbered().find(|(_, other)| *other == state) else {
            return;
        };
        let on_screen = mailboxes.shown() == state && state.read(cx).lists_inbox();
        let settings = state.read(cx).config().notifications.clone();
        if !settings.announces() || (on_screen && in_front(cx)) {
            return;
        }
        let owner = state.read(cx).sender_to_show().map(str::to_owned);
        if messages.len() > ONE_BY_ONE {
            self.post_together(mailbox, messages, owner.as_deref(), cx);
        } else {
            // The newest one last, where the OS puts it on top.
            for message in messages.iter().rev() {
                let target = Target::Message {
                    mailbox,
                    remote_id: message.remote_id.clone(),
                };
                let (title, body) = about(message, owner.as_deref());
                self.post(target, vec![message.id], title, body, cx);
            }
        }
        if settings.sound {
            chime::play();
        }
    }

    /// One notification for many messages. It counts those of the one it replaces that are
    /// still to be read.
    fn post_together(
        &mut self,
        mailbox: u32,
        messages: &[Message],
        owner: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let target = Target::Inbox(mailbox);
        let mut ids: Vec<i64> = messages.iter().map(|message| message.id).collect();
        if let Some(state) = state_of(&self.mailboxes, mailbox, cx) {
            let earlier = self
                .posted
                .iter()
                .filter(|posted| posted.target == target)
                .flat_map(|posted| &posted.messages)
                .filter(|id| state.read(cx).is_waiting(**id));
            ids.extend(earlier);
        }
        let title = titled(&format!("{} {}", ids.len(), NEW_MESSAGES.t()), owner);
        let mut senders: Vec<String> = Vec::new();
        for message in messages {
            let sender = shortened(message.sender.label(), NAME_LENGTH);
            if !senders.contains(&sender) {
                senders.push(sender);
            }
        }
        let body = shortened(&senders.join(", "), PREVIEW_LENGTH);
        self.post(target, ids, title, body, cx);
    }

    fn post(
        &mut self,
        target: Target,
        messages: Vec<i64>,
        title: String,
        body: String,
        cx: &mut Context<Self>,
    ) {
        show(&target, title, &body, cx);
        self.posted.retain(|posted| posted.target != target);
        self.posted.push(Posted { target, messages });
        // The oldest ones then stay until the user or the OS clears them.
        let excess = self.posted.len().saturating_sub(WATCHED);
        self.posted.drain(..excess);
    }

    /// Follows what changed in the mailboxes: the number of unread messages, the messages that
    /// were read here or elsewhere, the sessions that ended.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.count_unread(cx);
        self.take_back(cx);
        self.watch_sessions(cx);
    }

    fn count_unread(&mut self, cx: &mut Context<Self>) {
        let mailboxes = self.mailboxes.read(cx);
        let badge = mailboxes.first().read(cx).config().notifications.badge;
        let unread = mailboxes
            .states()
            .map(|state| state.read(cx).inbox_unread())
            .sum();
        let unread = if badge { unread } else { 0 };
        if self.unread != unread {
            self.unread = unread;
            shell::show_unread(unread, cx);
        }
    }

    /// Takes back the notifications with nothing left to read.
    fn take_back(&mut self, cx: &mut Context<Self>) {
        let mailboxes = self.mailboxes.clone();
        self.posted.retain(|posted| {
            let state = state_of(&mailboxes, posted.target.mailbox(), cx);
            let waits = state.is_some_and(|state| {
                let state = state.read(cx);
                posted.messages.iter().any(|id| state.is_waiting(*id))
            });
            if !waits {
                cx.dismiss_system_notification(&posted.target.tag())
                    .detach();
            }
            waits
        });
    }

    /// Without a session no new mail comes, which nobody would notice with the window closed.
    fn watch_sessions(&mut self, cx: &mut Context<Self>) {
        let states: Vec<(u32, Entity<AppState>)> = self
            .mailboxes
            .read(cx)
            .numbered()
            .map(|(number, state)| (number, state.clone()))
            .collect();
        self.signed_out
            .retain(|number| states.iter().any(|(other, _)| other == number));
        for (number, state) in states {
            let app = state.read(cx);
            if app.activity == Activity::Idle {
                if self.signed_out.remove(&number) {
                    cx.dismiss_system_notification(&Target::SignIn(number).tag())
                        .detach();
                }
            } else if app.account.is_some() && app.can_sign_in() && self.signed_out.insert(number) {
                let announces = app.config().notifications.announces();
                let owner = app.sender_to_show().map(str::to_owned);
                if announces && !in_front(cx) {
                    let title = titled(SIGN_IN_TITLE.t(), owner.as_deref());
                    show(&Target::SignIn(number), title, SIGN_IN_BODY.t(), cx);
                }
            }
        }
    }
}

fn show(target: &Target, title: String, body: &str, cx: &App) {
    let body = if cfg!(target_os = "linux") {
        without_markup(body)
    } else {
        body.to_owned()
    };
    cx.show_system_notification(SystemNotification {
        tag: target.tag(),
        title: title.into(),
        body: body.into(),
        actions: Vec::new(),
    });
}

/// The title and the text of the notification about one message.
fn about(message: &Message, owner: Option<&str>) -> (String, String) {
    let title = titled(&shortened(message.sender.label(), NAME_LENGTH), owner);
    let subject = shortened(&message.subject, SUBJECT_LENGTH);
    let subject = if subject.is_empty() {
        t(Text::NoSubject).to_owned()
    } else {
        subject
    };
    let preview = shortened(&message.preview, PREVIEW_LENGTH);
    let body = if preview.is_empty() {
        subject
    } else {
        format!("{subject}\n{preview}")
    };
    (title, body)
}

/// With the mailbox it is about, when there are several.
fn titled(title: &str, owner: Option<&str>) -> String {
    match owner {
        Some(owner) => format!("{title} · {owner}"),
        None => title.to_owned(),
    }
}

/// `text` on one line, cut after `length` characters. What mail puts in it that is no text
/// goes: Windows refuses a notification with control characters.
fn shortened(text: &str, length: usize) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let text = one_line(&text);
    match text.char_indices().nth(length) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text,
    }
}

/// Linux desktops read markup in the text of a notification, links and pictures included: what
/// a sender wrote must stay text.
fn without_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_survives_its_trip_as_a_tag() {
        for target in [
            Target::Message {
                mailbox: 2,
                remote_id: "AAMk:a/b+c==".into(),
            },
            Target::Inbox(1),
            Target::SignIn(3),
        ] {
            assert_eq!(Target::parse(&target.tag()), Some(target));
        }
        for tag in ["", "message", "message:1", "message:x:id", "inbox:", "?:1"] {
            assert_eq!(Target::parse(tag), None, "{tag}");
        }
    }

    #[test]
    fn a_text_is_cut_between_two_characters() {
        assert_eq!(shortened(" Été\r\n\tà\0 Paris ", 80), "Été à Paris");
        assert_eq!(shortened("Été à Paris", 5), "Été à…");
        assert_eq!(shortened("Été à Paris", 4), "Été…");
        assert_eq!(shortened("Été", 3), "Été");
    }

    #[test]
    fn what_a_sender_wrote_is_no_markup() {
        assert_eq!(
            without_markup("<img src='x'> R&amp;D"),
            "&lt;img src='x'&gt; R&amp;amp;D"
        );
    }
}

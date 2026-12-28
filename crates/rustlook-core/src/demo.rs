//! A mailbox that lives in memory.
//!
//! [`DemoSource`] implements [`MailSource`] without any server. The tests drive the sync and
//! the actions with it, and `rustlook --demo` shows the app with invented mail, so nobody
//! needs a real account to try, develop or take a screenshot.

use std::collections::HashMap;
use std::sync::Mutex;

use jiff::ToSpan as _;
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use rustlook_bridge::engine::BoxFuture;
use rustlook_store::{
    Attendee, Busy, Event, FolderKind, Importance, Meeting, MessageKind, NewAttachment, NewFolder,
    NewMessage, Recipient, Standing,
};

use crate::compose::{CarriedFile, ComposeKind, OutgoingMessage};
use crate::meetings::{MeetingAnswer, MeetingReply};
use crate::source::{
    Area, BodyContent, Detail, DetailKind, FetchedBody, FetchedEvent, FoundMessage, Key, Kind,
    MailSource, Mailbox, MessagePage, SavedDraft, Session, Settings, SourceError, SourceResult,
    Value,
};

/// What the ids of the files added to a draft start with, unlike those of a forwarded message.
const ADDED_FILE: &str = "file-";

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

struct DemoMessage {
    folder: String,
    header: NewMessage,
    body: BodyContent,
    attachments: Vec<NewAttachment>,
}

/// The pictures of the demo mailbox: a screenshot sent as a file and one shown in the text.
const DEMO_SETTINGS_PNG: &[u8] = include_bytes!("../assets/demo-settings.png");
const DEMO_TOGGLE_PNG: &[u8] = include_bytes!("../assets/demo-toggle.png");

#[derive(Default)]
struct State {
    mailbox: Mailbox,
    folders: Vec<NewFolder>,
    messages: Vec<DemoMessage>,
    offline: bool,
    signed_out: bool,
    refusal: Option<String>,
    /// The folder whose messages cannot be listed.
    broken_folder: Option<String>,
    /// Whether replies and forwards are saved as new messages, as when Outlook Web refuses to
    /// make them from their original.
    plain_replies: bool,
    new_ids_on_move: bool,
    calls: Vec<String>,
    revision: u64,
    /// The people of the organization, beyond those who wrote.
    directory: Vec<Recipient>,
    drafts_made: u64,
    /// The content of the attachments, by attachment id.
    files: HashMap<String, Vec<u8>>,
    /// The settings of the mailbox, all areas together.
    settings: Settings,
    /// The meetings the messages are about, by message id.
    meetings: HashMap<String, Meeting>,
    /// The answers given to invitations, by message id.
    answers: Vec<(String, MeetingReply)>,
    /// The calendar, and what its events say once they are opened, by event id.
    events: Vec<Event>,
    event_details: HashMap<String, FetchedEvent>,
    /// Whether the calendar cannot be read, while the mail can.
    broken_calendar: bool,
}

impl State {
    /// Records a change asked of the "server": it fails like a read, and is refused when a
    /// refusal is staged.
    fn enter_change(&mut self, call: String) -> SourceResult<()> {
        self.enter(call)?;
        match self.refusal.take() {
            Some(reason) => Err(SourceError::Refused(reason)),
            None => Ok(()),
        }
    }

    /// Records a read: it fails when the "server" is away or the session expired. A staged
    /// refusal is left for the next change: reads also run on their own in the background
    /// (bodies read ahead, photos), and would otherwise take it at random.
    fn enter(&mut self, call: String) -> SourceResult<()> {
        self.calls.push(call);
        if self.signed_out {
            return Err(SourceError::SignInRequired);
        }
        if self.offline {
            return Err(SourceError::Unavailable("offline".into()));
        }
        Ok(())
    }

    fn touch(&mut self, index: usize) {
        self.revision += 1;
        self.messages[index].header.change_key = Some(format!("ck{}", self.revision));
    }

    fn folder_of(&self, kind: FolderKind) -> SourceResult<String> {
        self.folders
            .iter()
            .find(|folder| folder.kind == kind)
            .map(|folder| folder.remote_id.clone())
            .ok_or_else(|| {
                SourceError::Refused(format!("the mailbox has no {} folder", kind.as_str()))
            })
    }

    /// Deletes an invitation that was answered, when the settings say so, as Outlook does.
    fn file_answered(&mut self, index: usize) -> SourceResult<()> {
        if self.settings.get(&Key::DeleteAnsweredInvitations) == Some(&Value::Toggle(true)) {
            self.messages[index].folder = self.folder_of(FolderKind::Deleted)?;
        }
        self.touch(index);
        Ok(())
    }

    fn position(&self, remote_id: &str) -> Option<usize> {
        self.messages
            .iter()
            .position(|message| message.header.remote_id == remote_id)
    }
}

/// The settings a demo mailbox starts with.
fn initial_settings() -> Settings {
    let on = Value::Toggle(true);
    let off = Value::Toggle(false);
    let mut settings: Settings = Key::ALL
        .iter()
        .map(|key| {
            let value = match key.kind() {
                Kind::Toggle => off.clone(),
                Kind::Choice(words) => Value::Choice(words[0]),
                Kind::Number { min, .. } => Value::Number(min),
                Kind::Text => Value::Text(String::new()),
                Kind::List => Value::List(Vec::new()),
                Kind::Moment => Value::Moment(crate::engine::now_millis() / HOUR * HOUR),
            };
            (*key, value)
        })
        .collect();
    for key in [
        Key::SenderFirst,
        Key::MessagePreview,
        Key::AttachmentPreviews,
        Key::LinkPreviews,
        Key::ForgottenAttachments,
        Key::ActionConfirmations,
        Key::SuggestedReplies,
        Key::DateHeaders,
        Key::SenderPictures,
        Key::ShowFavorites,
        Key::WorksMonday,
        Key::WorksTuesday,
        Key::WorksWednesday,
        Key::WorksThursday,
        Key::WorksFriday,
        Key::DeleteAnsweredInvitations,
        Key::Weather,
    ] {
        settings.insert(key, on.clone());
    }
    settings.extend([
        (Key::Grouping, Value::Choice("messages")),
        (Key::SwipeLeft, Value::Choice("delete")),
        (Key::SwipeRight, Value::Choice("read")),
        (Key::WorkStarts, Value::Number(8 * 60)),
        (Key::WorkEnds, Value::Number(17 * 60)),
        (Key::DefaultReminder, Value::Number(15)),
        (Key::DefaultDuration, Value::Number(30)),
        (
            Key::BlockedSenders,
            Value::List(vec!["prizes@example.net".into()]),
        ),
        (Key::SafeSenders, Value::List(vec!["example.org".into()])),
    ]);
    settings
}

/// An in-memory mailbox.
#[derive(Default)]
pub struct DemoSource {
    state: Mutex<State>,
}

impl DemoSource {
    /// A mailbox without folders or messages.
    pub fn empty(address: &str, display_name: &str) -> Self {
        let source = DemoSource::default();
        let mut state = source.lock();
        state.mailbox = Mailbox {
            address: address.to_owned(),
            display_name: display_name.to_owned(),
        };
        state.settings = initial_settings();
        drop(state);
        source
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("demo mailbox")
    }

    pub fn add_folder(&self, remote_id: &str, name: &str, kind: FolderKind, parent: Option<&str>) {
        self.lock().folders.push(NewFolder {
            remote_id: remote_id.to_owned(),
            parent_remote_id: parent.map(str::to_owned),
            name: name.to_owned(),
            kind,
            ..NewFolder::default()
        });
    }

    /// Saves the next replies and forwards as new messages instead of making them from their
    /// original.
    pub fn refuse_threading(&self) {
        self.lock().plain_replies = true;
    }

    /// Puts a message on the "server".
    pub fn add_message(&self, folder_remote_id: &str, mut header: NewMessage, body: BodyContent) {
        let mut state = self.lock();
        state.revision += 1;
        header.change_key = Some(format!("ck{}", state.revision));
        header.kind.get_or_insert_default();
        state.messages.push(DemoMessage {
            folder: folder_remote_id.to_owned(),
            header,
            body,
            attachments: Vec::new(),
        });
    }

    pub fn add_attachments(&self, remote_id: &str, attachments: Vec<NewAttachment>) {
        let mut state = self.lock();
        if let Some(index) = state.position(remote_id) {
            state.messages[index].header.has_attachments =
                attachments.iter().any(|attachment| !attachment.is_inline);
            state.messages[index].attachments = attachments;
        }
    }

    /// Puts a message about a meeting on the "server".
    pub fn add_meeting(
        &self,
        folder_remote_id: &str,
        header: NewMessage,
        body: BodyContent,
        meeting: Meeting,
    ) {
        self.lock()
            .meetings
            .insert(header.remote_id.clone(), meeting);
        self.add_message(folder_remote_id, header, body);
    }

    /// The answers given to invitations, oldest first, each with the id of its invitation.
    pub fn answers(&self) -> Vec<(String, MeetingReply)> {
        self.lock().answers.clone()
    }

    /// Adds messages about meetings to the inbox of [`DemoSource::sample`]: an invitation
    /// that clashes with another meeting, a series, an answer and a cancellation.
    pub fn add_sample_meetings(&self, now: i64) {
        let me = Recipient::new("Demo User", "demo.user@example.com");
        // On the hour, tomorrow.
        let soon = now / HOUR * HOUR + DAY;
        let organized = |name: &str, start: i64, length: i64| Meeting {
            start: Some(start),
            end: Some(start + length),
            organizer: person(name),
            ..Meeting::default()
        };
        let add = |id: &str, from: &str, subject: &str, minutes: i64, kind, text: &str, meeting| {
            let html = format!("<p>{text}</p>");
            let received = now - minutes * MINUTE;
            let header = NewMessage {
                remote_id: id.to_owned(),
                conversation_id: Some(format!("conversation-{id}")),
                sender: person(from),
                to: vec![me.clone()],
                subject: subject.to_owned(),
                preview: crate::html::Document::from_html(&html).to_text(),
                received_at: Some(received),
                sent_at: Some(received),
                size: 4096,
                kind: Some(kind),
                ..NewMessage::default()
            };
            self.add_meeting("inbox", header, BodyContent::Html(html), meeting);
        };
        add(
            "demo-invitation",
            "Grace Hopper",
            "Release plan review",
            5,
            MessageKind::Invitation,
            "Hi, let us go through the release plan together. <a href=\"https://teams.microsoft.com/l/meetup-join/demo\">Join the meeting</a>",
            Meeting {
                location: "Room Turing".into(),
                conflicts: vec!["Weekly sync".into()],
                conflict_count: 1,
                can_answer: true,
                can_propose: true,
                can_follow: true,
                ..organized("Grace Hopper", soon, HOUR)
            },
        );
        add(
            "demo-series",
            "Alan Turing",
            "Reading group",
            26 * 60,
            MessageKind::Invitation,
            "One paper every week. Bring yours.",
            Meeting {
                recurring: true,
                location: "Library".into(),
                standing: Standing::Tentative,
                can_answer: true,
                ..organized("Alan Turing", soon + 3 * DAY, HOUR / 2)
            },
        );
        add(
            "demo-answer",
            "Ada Lovelace",
            "Declined: Architecture workshop",
            27 * 60,
            MessageKind::Answer,
            "I am away that day. Would the day after work?",
            Meeting {
                standing: Standing::Declined,
                proposed: Some((soon + 2 * DAY, soon + 2 * DAY + 2 * HOUR)),
                ..organized("Demo User", soon + DAY, 2 * HOUR)
            },
        );
        add(
            "demo-cancelled",
            "Katherine Johnson",
            "Canceled: Budget review",
            28 * 60,
            MessageKind::Cancellation,
            "The budget is approved: no need to meet.",
            Meeting {
                can_remove: true,
                ..organized("Katherine Johnson", soon + 2 * DAY, HOUR)
            },
        );
    }

    /// Puts an event in the calendar.
    pub fn add_event(&self, event: Event) {
        self.lock().events.push(event);
    }

    /// What an event says once it is opened.
    pub fn set_event_details(&self, remote_id: &str, details: FetchedEvent) {
        self.lock()
            .event_details
            .insert(remote_id.to_owned(), details);
    }

    /// Takes an event out of the calendar, as another device would.
    pub fn remove_event(&self, remote_id: &str) {
        self.lock()
            .events
            .retain(|event| event.remote_id != remote_id);
    }

    /// The calendar cannot be read from now on, or can again. The mail is not concerned.
    pub fn break_calendar(&self, broken: bool) {
        self.lock().broken_calendar = broken;
    }

    /// Adds a few weeks of invented events around `now`, at the hours of `zone`.
    pub fn add_sample_events(&self, now: i64, zone: &TimeZone) {
        let week = Week::around(now, zone);
        let teams = |id: &str| Some(format!("https://teams.microsoft.com/l/meetup-join/{id}"));
        for day in (-7_i64..14).filter(|day| day.rem_euclid(7) < 5) {
            let start = week.at(day, 9, 30);
            self.add_event(Event {
                recurring: true,
                join_url: teams("standup"),
                ..invited(
                    &format!("event-standup-{day}"),
                    "Stand-up",
                    "Grace Hopper",
                    start,
                    15,
                )
            });
        }
        // The next hour but one, whatever the day: there is always something to come.
        let soon = now / HOUR * HOUR + 2 * HOUR;
        self.add_event(Event {
            standing: Standing::Tentative,
            busy: Busy::Tentative,
            location: "Room Turing".into(),
            join_url: teams("demo"),
            ..invited(
                "event-review",
                "Release plan review",
                "Grace Hopper",
                soon,
                60,
            )
        });
        let answered = |name: &str, optional, standing| Attendee {
            person: person(name),
            optional,
            standing,
        };
        self.set_event_details(
            "event-review",
            FetchedEvent {
                attendees: vec![
                    answered("Ada Lovelace", false, Standing::Accepted),
                    answered("Alan Turing", false, Standing::Declined),
                    answered("Katherine Johnson", true, Standing::Unanswered),
                ],
                notes: BodyContent::Html(
                    "<p>Hi, let us go through the release plan together.</p><ul><li>What is left</li><li>Who tests what</li></ul>".into(),
                ),
                ..FetchedEvent::default()
            },
        );
        self.add_event(Event {
            standing: Standing::Unanswered,
            busy: Busy::Tentative,
            location: "Library".into(),
            ..invited(
                "event-reading",
                "Reading group",
                "Alan Turing",
                soon + HOUR / 2,
                60,
            )
        });
        self.add_event(Event {
            standing: Standing::Organizer,
            location: "Room Lovelace".into(),
            ..invited(
                "event-planning",
                "Sprint planning",
                "Demo User",
                week.at(0, 14, 0),
                90,
            )
        });
        self.add_event(Event {
            meeting: false,
            standing: Standing::Organizer,
            ..invited(
                "event-focus",
                "Write the release notes",
                "Demo User",
                week.at(1, 10, 0),
                120,
            )
        });
        self.add_event(Event {
            all_day: true,
            end: week.at(4, 0, 0),
            busy: Busy::Elsewhere,
            location: "Lyon".into(),
            ..invited(
                "event-offsite",
                "Team offsite",
                "Katherine Johnson",
                week.at(2, 0, 0),
                0,
            )
        });
        self.add_event(Event {
            cancelled: true,
            busy: Busy::Free,
            ..invited(
                "event-budget",
                "Canceled: Budget review",
                "Katherine Johnson",
                week.at(3, 16, 0),
                60,
            )
        });
        self.add_event(Event {
            location: "Room Turing".into(),
            ..invited(
                "event-workshop",
                "Architecture workshop",
                "Ada Lovelace",
                week.at(8, 9, 0),
                180,
            )
        });
        self.add_event(Event {
            standing: Standing::Declined,
            busy: Busy::Free,
            ..invited(
                "event-webinar",
                "Vendor webinar",
                "Prize Office",
                week.at(9, 15, 0),
                60,
            )
        });
    }

    /// The same for the mailbox of [`DemoSource::second`].
    pub fn add_second_events(&self, now: i64, zone: &TimeZone) {
        let week = Week::around(now, zone);
        for day in [0, 7] {
            self.add_event(Event {
                recurring: true,
                location: "Studio".into(),
                ..invited(
                    &format!("studio-monday-{day}"),
                    "Studio meeting",
                    "Hedy Lamarr",
                    week.at(day, 11, 0),
                    60,
                )
            });
        }
        let soon = now / HOUR * HOUR + 2 * HOUR;
        self.add_event(Event {
            join_url: Some("https://acme.zoom.us/j/123456".into()),
            ..invited(
                "studio-call",
                "Call about the invoice",
                "Annie Easley",
                soon,
                30,
            )
        });
        self.add_event(Event {
            all_day: true,
            end: week.at(12, 0, 0),
            busy: Busy::Away,
            meeting: false,
            standing: Standing::Organizer,
            ..invited("studio-away", "Away", "Demo User", week.at(10, 0, 0), 0)
        });
    }

    /// Gives an attachment its content.
    pub fn set_attachment_content(&self, attachment_remote_id: &str, content: Vec<u8>) {
        self.lock()
            .files
            .insert(attachment_remote_id.to_owned(), content);
    }

    /// Removes a message as another device would.
    pub fn remove_message(&self, remote_id: &str) {
        self.lock()
            .messages
            .retain(|message| message.header.remote_id != remote_id);
    }

    /// Changes a message as another device would.
    /// Says whether the sender of a message is a colleague, without a new version of the
    /// message. Only its body tells, as in Outlook Web.
    pub fn set_sender_internal(&self, remote_id: &str, internal: bool) {
        let mut state = self.lock();
        if let Some(index) = state.position(remote_id) {
            state.messages[index].header.sender_internal = internal;
        }
    }

    pub fn edit_message(&self, remote_id: &str, edit: impl FnOnce(&mut NewMessage)) {
        let mut state = self.lock();
        if let Some(index) = state.position(remote_id) {
            edit(&mut state.messages[index].header);
            state.touch(index);
        }
    }

    /// Moves a message as another device would.
    pub fn relocate_message(&self, remote_id: &str, folder_remote_id: &str) {
        let mut state = self.lock();
        if let Some(index) = state.position(remote_id) {
            state.messages[index].folder = folder_remote_id.to_owned();
            state.touch(index);
        }
    }

    /// The folder and header of a message as the "server" has them.
    pub fn server_message(&self, remote_id: &str) -> Option<(String, NewMessage)> {
        let state = self.lock();
        state.position(remote_id).map(|index| {
            (
                state.messages[index].folder.clone(),
                state.messages[index].header.clone(),
            )
        })
    }

    pub fn message_count(&self) -> usize {
        self.lock().messages.len()
    }

    /// Every call fails as if the network was down.
    pub fn set_offline(&self, offline: bool) {
        self.lock().offline = offline;
    }

    /// Every call fails as if the session had expired.
    pub fn set_signed_out(&self, signed_out: bool) {
        self.lock().signed_out = signed_out;
    }

    /// Changes settings as Outlook on the web would.
    pub fn set_settings(&self, changes: impl IntoIterator<Item = (Key, Value)>) {
        self.lock().settings.extend(changes);
    }

    /// The settings as the "server" has them.
    pub fn server_settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    /// The next change (not a read) is refused by the "server" with `reason`.
    pub fn refuse_next(&self, reason: &str) {
        self.lock().refusal = Some(reason.to_owned());
    }

    /// The messages of this folder cannot be listed, while everything else answers.
    pub fn fail_messages_of(&self, folder_remote_id: Option<&str>) {
        self.lock().broken_folder = folder_remote_id.map(str::to_owned);
    }

    /// Whether a move gives the message a new id, as some servers do.
    pub fn set_new_ids_on_move(&self, enabled: bool) {
        self.lock().new_ids_on_move = enabled;
    }

    /// Adds someone to the directory of the organization.
    pub fn add_to_directory(&self, name: &str, address: &str) {
        self.lock().directory.push(Recipient::new(name, address));
    }

    /// The body of a message as the "server" has it.
    pub fn server_body(&self, remote_id: &str) -> Option<BodyContent> {
        let state = self.lock();
        state
            .position(remote_id)
            .map(|index| state.messages[index].body.clone())
    }

    /// The ids of the messages of a folder on the "server", in no particular order.
    pub fn server_folder(&self, folder_remote_id: &str) -> Vec<String> {
        self.lock()
            .messages
            .iter()
            .filter(|message| message.folder == folder_remote_id)
            .map(|message| message.header.remote_id.clone())
            .collect()
    }

    /// The calls made so far, e.g. `messages inbox 0 50`.
    pub fn calls(&self) -> Vec<String> {
        self.lock().calls.clone()
    }

    pub fn clear_calls(&self) {
        self.lock().calls.clear();
    }
}

/// The demo mailbox is always there. `set_signed_out` stands in for a session that has to be
/// renewed, and `sign_in` for the user doing so.
impl Session for DemoSource {
    fn connect(&self) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.calls.push("connect".into());
            if state.offline {
                return Err(SourceError::Unavailable("offline".into()));
            }
            Ok(!state.signed_out)
        })
    }

    fn sign_in(&self) -> BoxFuture<'_, SourceResult<()>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.calls.push("sign_in".into());
            state.signed_out = false;
            Ok(())
        })
    }

    fn disconnect(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.lock().calls.push("disconnect".into());
        })
    }

    fn forget(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let mut state = self.lock();
            state.calls.push("forget".into());
            state.signed_out = true;
        })
    }
}

impl MailSource for DemoSource {
    fn mailbox(&self) -> BoxFuture<'_, SourceResult<Mailbox>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter("mailbox".into())?;
            Ok(state.mailbox.clone())
        })
    }

    fn folders(&self) -> BoxFuture<'_, SourceResult<Vec<NewFolder>>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter("folders".into())?;
            let folders = state
                .folders
                .iter()
                .map(|folder| {
                    let inside = || {
                        state
                            .messages
                            .iter()
                            .filter(|message| message.folder == folder.remote_id)
                    };
                    NewFolder {
                        total_count: inside().count() as i64,
                        unread_count: inside().filter(|message| !message.header.is_read).count()
                            as i64,
                        ..folder.clone()
                    }
                })
                .collect();
            Ok(folders)
        })
    }

    fn messages<'a>(
        &'a self,
        folder_remote_id: &'a str,
        offset: usize,
        limit: usize,
    ) -> BoxFuture<'a, SourceResult<MessagePage>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter(format!("messages {folder_remote_id} {offset} {limit}"))?;
            if state.broken_folder.as_deref() == Some(folder_remote_id) {
                return Err(SourceError::Unavailable(
                    "the folder does not answer".into(),
                ));
            }
            let mut headers: Vec<&NewMessage> = state
                .messages
                .iter()
                .filter(|message| message.folder == folder_remote_id)
                .map(|message| &message.header)
                .collect();
            headers.sort_by(|left, right| {
                right
                    .received_at
                    .cmp(&left.received_at)
                    .then_with(|| right.remote_id.cmp(&left.remote_id))
            });
            Ok(MessagePage {
                messages: headers
                    .into_iter()
                    .skip(offset)
                    .take(limit)
                    // As in Outlook Web, the list calls every sender an outside address: only
                    // the message, with its body, says who is a colleague.
                    .map(|header| NewMessage {
                        sender_internal: false,
                        ..header.clone()
                    })
                    .collect(),
            })
        })
    }

    fn body<'a>(&'a self, remote_id: &'a str) -> BoxFuture<'a, SourceResult<FetchedBody>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter(format!("body {remote_id}"))?;
            let index = state
                .position(remote_id)
                .ok_or_else(|| SourceError::Refused(format!("no message {remote_id}")))?;
            Ok(FetchedBody {
                content: state.messages[index].body.clone(),
                attachments: state.messages[index].attachments.clone(),
                recipients: None,
                sender_internal: Some(state.messages[index].header.sender_internal),
                kind: state.messages[index].header.kind.unwrap_or_default(),
            })
        })
    }

    fn attachment<'a>(
        &'a self,
        message_remote_id: &'a str,
        attachment_remote_id: &'a str,
    ) -> BoxFuture<'a, SourceResult<Vec<u8>>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter(format!(
                "attachment {message_remote_id} {attachment_remote_id}"
            ))?;
            let listed = state.position(message_remote_id).is_some_and(|index| {
                state.messages[index]
                    .attachments
                    .iter()
                    .any(|attachment| attachment.remote_id == attachment_remote_id)
            });
            state
                .files
                .get(attachment_remote_id)
                .filter(|_| listed)
                .cloned()
                .ok_or_else(|| {
                    SourceError::Refused(format!("no attachment {attachment_remote_id}"))
                })
        })
    }

    fn set_read<'a>(
        &'a self,
        remote_ids: &'a [String],
        read: bool,
    ) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter_change(format!("set_read {} {read}", remote_ids.join(",")))?;
            for remote_id in remote_ids {
                if let Some(index) = state.position(remote_id) {
                    state.messages[index].header.is_read = read;
                    state.touch(index);
                }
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
            let mut state = self.lock();
            state.enter_change(format!("set_flagged {} {flagged}", remote_ids.join(",")))?;
            for remote_id in remote_ids {
                if let Some(index) = state.position(remote_id) {
                    state.messages[index].header.is_flagged = flagged;
                    state.touch(index);
                }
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
            let mut state = self.lock();
            state.enter_change(format!(
                "move {} {to_folder_remote_id}",
                remote_ids.join(",")
            ))?;
            if !state
                .folders
                .iter()
                .any(|folder| folder.remote_id == to_folder_remote_id)
            {
                return Err(SourceError::Refused(format!(
                    "no folder {to_folder_remote_id}"
                )));
            }
            let mut new_ids = Vec::with_capacity(remote_ids.len());
            for remote_id in remote_ids {
                let Some(index) = state.position(remote_id) else {
                    new_ids.push(None);
                    continue;
                };
                state.messages[index].folder = to_folder_remote_id.to_owned();
                state.touch(index);
                if state.new_ids_on_move {
                    let new_id = format!("{remote_id}+{}", state.revision);
                    state.messages[index].header.remote_id = new_id.clone();
                    new_ids.push(Some(new_id));
                } else {
                    new_ids.push(None);
                }
            }
            Ok(new_ids)
        })
    }

    fn delete_messages<'a>(&'a self, remote_ids: &'a [String]) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter_change(format!("delete {}", remote_ids.join(",")))?;
            state
                .messages
                .retain(|message| !remote_ids.contains(&message.header.remote_id));
            Ok(())
        })
    }

    fn save_draft<'a>(
        &'a self,
        message: &'a OutgoingMessage,
    ) -> BoxFuture<'a, SourceResult<SavedDraft>> {
        Box::pin(async move {
            let mut state = self.lock();
            let existing = message
                .remote_id
                .as_deref()
                .and_then(|remote_id| state.position(remote_id));
            state.enter_change(format!(
                "save_draft {}",
                message.remote_id.as_deref().unwrap_or("new")
            ))?;
            // As Outlook does: an answer joins the conversation of its original, and a
            // forward takes the files of the original along.
            let original = message
                .reference
                .as_deref()
                .filter(|_| existing.is_none() && message.kind != ComposeKind::New)
                .filter(|_| !state.plain_replies)
                .and_then(|reference| state.position(reference));
            let carried: Vec<NewAttachment> = match (existing, original) {
                (Some(index), _) => state.messages[index]
                    .attachments
                    .iter()
                    .filter(|file| !file.remote_id.starts_with(ADDED_FILE))
                    .cloned()
                    .collect(),
                (None, Some(index)) if message.kind == ComposeKind::Forward => state.messages
                    [index]
                    .attachments
                    .iter()
                    .filter(|file| !file.is_inline)
                    .cloned()
                    .collect(),
                _ => Vec::new(),
            };
            let conversation_id = existing
                .or(original)
                .and_then(|index| state.messages[index].header.conversation_id.clone());
            let header = NewMessage {
                sender: Recipient::new(&state.mailbox.display_name, &state.mailbox.address),
                to: message.to.clone(),
                cc: message.cc.clone(),
                bcc: message.bcc.clone(),
                subject: message.subject.clone(),
                preview: message.preview.clone(),
                received_at: Some(message.composed_at),
                is_read: true,
                is_draft: true,
                has_attachments: !(message.attachments.is_empty() && carried.is_empty()),
                size: message.html.len() as i64,
                ..NewMessage::default()
            };
            let added = message
                .attachments
                .iter()
                .enumerate()
                .map(|(index, file)| NewAttachment {
                    remote_id: format!("{ADDED_FILE}{index}"),
                    name: file.name.clone(),
                    mime_type: file.mime_type.clone(),
                    size: file.size as i64,
                    is_inline: false,
                    content_id: None,
                });
            let attachments = carried.iter().cloned().chain(added).collect();
            let index = match existing {
                Some(index) => index,
                None => {
                    // A draft that is gone from the server (deleted elsewhere) is made again.
                    state.drafts_made += 1;
                    let folder = state.folder_of(FolderKind::Drafts)?;
                    let remote_id = format!("draft-{}", state.drafts_made);
                    state.messages.push(DemoMessage {
                        folder,
                        header: NewMessage {
                            remote_id,
                            ..NewMessage::default()
                        },
                        body: BodyContent::default(),
                        attachments: Vec::new(),
                    });
                    state.messages.len() - 1
                }
            };
            let draft = &mut state.messages[index];
            draft.header = NewMessage {
                remote_id: draft.header.remote_id.clone(),
                conversation_id,
                ..header
            };
            draft.body = BodyContent::Html(message.html.clone());
            draft.attachments = attachments;
            state.touch(index);
            Ok(SavedDraft {
                remote_id: state.messages[index].header.remote_id.clone(),
                change_key: state.messages[index].header.change_key.clone(),
                threaded: original.is_some(),
                carried: carried
                    .into_iter()
                    .map(|file| CarriedFile {
                        name: file.name,
                        size: u64::try_from(file.size).unwrap_or_default(),
                    })
                    .collect(),
            })
        })
    }

    fn send_draft<'a>(&'a self, message: &'a OutgoingMessage) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            let remote_id = message.remote_id.as_deref().unwrap_or_default();
            let mut state = self.lock();
            state.enter_change(format!("send_draft {remote_id}"))?;
            let index = state
                .position(remote_id)
                .filter(|index| state.messages[*index].header.is_draft)
                .ok_or_else(|| SourceError::Refused(format!("no draft {remote_id}")))?;
            let sent = state.folder_of(FolderKind::Sent)?;
            let me = state.mailbox.address.clone();
            let message = &mut state.messages[index];
            message.folder = sent;
            message.header.is_draft = false;
            message.header.sent_at = message.header.received_at;
            let to_me = message
                .header
                .to
                .iter()
                .chain(&message.header.cc)
                .chain(&message.header.bcc)
                .any(|person| person.address.eq_ignore_ascii_case(&me));
            let copy = to_me.then(|| DemoMessage {
                folder: String::new(),
                header: NewMessage {
                    remote_id: format!("{remote_id}-received"),
                    is_read: false,
                    bcc: Vec::new(),
                    ..message.header.clone()
                },
                body: message.body.clone(),
                attachments: message.attachments.clone(),
            });
            state.touch(index);
            // Mail sent to oneself comes back, as it does on a real server.
            if let Some(mut copy) = copy {
                copy.folder = state.folder_of(FolderKind::Inbox)?;
                state.messages.push(copy);
                let last = state.messages.len() - 1;
                state.touch(last);
            }
            Ok(())
        })
    }

    fn meeting<'a>(&'a self, remote_id: &'a str) -> BoxFuture<'a, SourceResult<Meeting>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter(format!("meeting {remote_id}"))?;
            state
                .meetings
                .get(remote_id)
                .cloned()
                .ok_or_else(|| SourceError::Refused(format!("{remote_id} is not about a meeting")))
        })
    }

    fn events<'a>(&'a self, from: i64, to: i64) -> BoxFuture<'a, SourceResult<Vec<Event>>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter(format!("events {from} {to}"))?;
            if state.broken_calendar {
                return Err(SourceError::Unavailable("HTTP 500".into()));
            }
            let within = |event: &&Event| event.start < to && event.end > from;
            Ok(state.events.iter().filter(within).cloned().collect())
        })
    }

    fn event<'a>(&'a self, remote_id: &'a str) -> BoxFuture<'a, SourceResult<FetchedEvent>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter(format!("event {remote_id}"))?;
            if state.broken_calendar || !state.events.iter().any(|it| it.remote_id == remote_id) {
                return Err(SourceError::Refused(format!("no event {remote_id}")));
            }
            Ok(state
                .event_details
                .get(remote_id)
                .cloned()
                .unwrap_or_default())
        })
    }

    fn answer_meeting<'a>(
        &'a self,
        remote_id: &'a str,
        reply: &'a MeetingReply,
    ) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter_change(format!("answer_meeting {remote_id}"))?;
            let index = state
                .position(remote_id)
                .ok_or_else(|| SourceError::Refused(format!("no message {remote_id}")))?;
            let meeting = state
                .meetings
                .get_mut(remote_id)
                .filter(|meeting| meeting.can_answer)
                .ok_or_else(|| SourceError::Refused("nothing to answer".into()))?;
            meeting.standing = reply.answer.standing();
            let organizer = meeting.organizer.clone();
            state.answers.push((remote_id.to_owned(), reply.clone()));
            if reply.notify {
                let word = match reply.answer {
                    MeetingAnswer::Accept => "Accepted",
                    MeetingAnswer::Tentative | MeetingAnswer::Follow => "Tentative",
                    MeetingAnswer::Decline => "Declined",
                };
                let sent = state.folder_of(FolderKind::Sent)?;
                let invitation = &state.messages[index].header;
                let header = NewMessage {
                    remote_id: format!("{remote_id}-answer-{}", state.answers.len()),
                    conversation_id: invitation.conversation_id.clone(),
                    sender: Recipient::new(&state.mailbox.display_name, &state.mailbox.address),
                    to: vec![organizer],
                    subject: format!("{word}: {}", invitation.subject),
                    preview: reply.comment.clone(),
                    received_at: Some(crate::engine::now_millis()),
                    is_read: true,
                    ..NewMessage::default()
                };
                state.messages.push(DemoMessage {
                    folder: sent,
                    header,
                    body: BodyContent::Text(reply.comment.clone()),
                    attachments: Vec::new(),
                });
                let last = state.messages.len() - 1;
                state.touch(last);
            }
            state.file_answered(index)
        })
    }

    fn remove_meeting<'a>(&'a self, remote_id: &'a str) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter_change(format!("remove_meeting {remote_id}"))?;
            let index = state
                .position(remote_id)
                .ok_or_else(|| SourceError::Refused(format!("no message {remote_id}")))?;
            let meeting = state
                .meetings
                .get_mut(remote_id)
                .filter(|meeting| meeting.can_remove)
                .ok_or_else(|| SourceError::Refused("nothing to remove".into()))?;
            meeting.can_remove = false;
            state.file_answered(index)
        })
    }

    fn search<'a>(
        &'a self,
        text: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, SourceResult<Vec<FoundMessage>>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter(format!("search {text}"))?;
            let words: Vec<String> = rustlook_store::fold(text)
                .split_whitespace()
                .map(str::to_owned)
                .collect();
            let mut found: Vec<FoundMessage> = state
                .messages
                .iter()
                .filter(|message| {
                    let body = match &message.body {
                        BodyContent::Html(html) => crate::html::Document::from_html(html).to_text(),
                        BodyContent::Text(text) => text.clone(),
                    };
                    let header = &message.header;
                    let everything = rustlook_store::fold(&format!(
                        "{} {} {} {} {body}",
                        header.subject, header.sender.name, header.sender.address, header.preview
                    ));
                    !words.is_empty() && words.iter().all(|word| everything.contains(word))
                })
                .map(|message| FoundMessage {
                    folder_remote_id: message.folder.clone(),
                    message: message.header.clone(),
                })
                .collect();
            found.sort_by_key(|found| std::cmp::Reverse(found.message.received_at));
            found.truncate(limit);
            Ok(found)
        })
    }

    fn find_people<'a>(
        &'a self,
        text: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, SourceResult<Vec<Recipient>>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter(format!("find_people {text}"))?;
            let typed = text.trim().to_lowercase();
            let starts = |text: &str| {
                text.to_lowercase()
                    .split(|character: char| !character.is_alphanumeric())
                    .any(|word| word.starts_with(&typed))
            };
            Ok(state
                .directory
                .iter()
                .filter(|person| {
                    !typed.is_empty() && (starts(&person.name) || starts(&person.address))
                })
                .take(limit)
                .cloned()
                .collect())
        })
    }

    fn photo<'a>(&'a self, address: &'a str) -> BoxFuture<'a, SourceResult<Option<Vec<u8>>>> {
        Box::pin(async move {
            self.lock().enter(format!("photo {address}"))?;
            Ok(DEMO_PHOTOS
                .iter()
                .find(|(name, _)| person(name).address.eq_ignore_ascii_case(address))
                .map(|(_, photo)| photo.to_vec()))
        })
    }

    fn person_details<'a>(&'a self, address: &'a str) -> BoxFuture<'a, SourceResult<Vec<Detail>>> {
        Box::pin(async move {
            self.lock().enter(format!("person_details {address}"))?;
            Ok(DEMO_DETAILS
                .iter()
                .filter(|(name, ..)| person(name).address.eq_ignore_ascii_case(address))
                .map(|(_, kind, value)| Detail::new(*kind, *value))
                .collect())
        })
    }

    fn settings(&self, area: Area) -> BoxFuture<'_, SourceResult<Settings>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.enter(format!("settings {}", area.name()))?;
            Ok(state
                .settings
                .iter()
                .filter(|(key, _)| key.area() == area)
                .map(|(key, value)| (*key, value.clone()))
                .collect())
        })
    }

    fn change_settings<'a>(
        &'a self,
        area: Area,
        changes: &'a Settings,
    ) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            let mut state = self.lock();
            let names: Vec<&str> = changes.keys().map(|key| key.name()).collect();
            state.enter_change(format!(
                "change_settings {} {}",
                area.name(),
                names.join(",")
            ))?;
            for (key, value) in changes.iter().filter(|(key, _)| key.area() == area) {
                if !key.kind().accepts(value) {
                    return Err(SourceError::Refused(format!("bad value: {}", key.name())));
                }
                state.settings.insert(*key, value.clone());
            }
            Ok(())
        })
    }
}

// ---------------------------------------------------------------------------------------
// Invented mail for `--demo`
// ---------------------------------------------------------------------------------------

/// Drawn portraits for some of the demo people; the others show their initials.
const DEMO_PHOTOS: [(&str, &[u8]); 3] = [
    (
        "Grace Hopper",
        include_bytes!("../assets/demo/grace-hopper.png"),
    ),
    (
        "Alan Turing",
        include_bytes!("../assets/demo/alan-turing.png"),
    ),
    (
        "Ada Lovelace",
        include_bytes!("../assets/demo/ada-lovelace.png"),
    ),
];

/// What the directory knows of some of the demo people. The numbers are of the ranges kept
/// for fiction.
const DEMO_DETAILS: [(&str, DetailKind, &str); 13] = [
    ("Grace Hopper", DetailKind::JobTitle, "Head of Compilers"),
    ("Grace Hopper", DetailKind::Department, "Engineering"),
    ("Grace Hopper", DetailKind::Company, "Example Ltd"),
    ("Grace Hopper", DetailKind::Office, "Harbour, floor 3"),
    ("Grace Hopper", DetailKind::WorkPhone, "+1 202 555 0143"),
    ("Grace Hopper", DetailKind::MobilePhone, "+1 202 555 0178"),
    (
        "Grace Hopper",
        DetailKind::WorkAddress,
        "12 Example Street, 20001 Washington, United States",
    ),
    ("Ada Lovelace", DetailKind::JobTitle, "Analyst"),
    ("Ada Lovelace", DetailKind::Department, "Engines"),
    ("Ada Lovelace", DetailKind::Office, "B-204"),
    ("Ada Lovelace", DetailKind::WorkPhone, "+44 20 7946 0123"),
    ("Alan Turing", DetailKind::JobTitle, "Researcher"),
    ("Alan Turing", DetailKind::MobilePhone, "+44 7700 900123"),
];

/// The week around a moment, to place events in.
struct Week {
    monday: Date,
    zone: TimeZone,
}

impl Week {
    fn around(now: i64, zone: &TimeZone) -> Self {
        let today = jiff::Timestamp::from_millisecond(now)
            .unwrap_or_default()
            .to_zoned_datetime(zone.clone())
            .date();
        let since_monday = today.weekday().since(Weekday::Monday);
        Week {
            monday: today.saturating_sub(i64::from(since_monday).days()),
            zone: zone.clone(),
        }
    }

    /// The Unix milliseconds of a time of day, `day` days after Monday.
    fn at(&self, day: i64, hour: i8, minute: i8) -> i64 {
        self.monday
            .saturating_add(day.days())
            .at(hour, minute, 0, 0)
            .to_zoned_datetime(self.zone.clone())
            .map(|zoned| zoned.timestamp().as_millisecond())
            .unwrap_or_default()
    }
}

/// An event somebody invited to, and that was accepted.
fn invited(id: &str, subject: &str, from: &str, start: i64, minutes: i64) -> Event {
    Event {
        remote_id: id.to_owned(),
        subject: subject.to_owned(),
        start,
        end: start + minutes * MINUTE,
        meeting: true,
        standing: Standing::Accepted,
        organizer: person(from),
        ..Event::default()
    }
}

fn person(name: &str) -> Recipient {
    let address = format!("{}@example.com", name.to_lowercase().replace(' ', "."));
    Recipient::new(name, address)
}

struct Sample {
    id: &'static str,
    folder: &'static str,
    from: &'static str,
    subject: &'static str,
    /// How long ago it arrived, in minutes.
    age_minutes: i64,
    read: bool,
    flagged: bool,
    body: &'static str,
}

const SAMPLES: [Sample; 12] = [
    Sample {
        id: "demo-01",
        folder: "inbox",
        from: "Grace Hopper",
        subject: "Release plan for 0.2",
        age_minutes: 12,
        read: false,
        flagged: true,
        body: "<p>Hi,</p><p>The <b>release plan</b> is almost ready. What is left:</p><ul><li>keyboard shortcuts in the command palette</li><li>the <a href=\"https://example.com/review/42\">design review</a> on Thursday</li><li>packaging for the three OS</li></ul><p>Can you look at it before <i>Friday</i>?</p><p>Grace</p>",
    },
    Sample {
        id: "demo-02",
        folder: "inbox",
        from: "Alan Turing",
        subject: "Re: Screenshot of the settings bug",
        age_minutes: 47,
        read: false,
        flagged: false,
        body: "<p>Reproduced on my machine. The toggle sends the right value, the list just does not refresh.</p><blockquote><p>The setting looks saved, but the old value comes back after a restart.</p><blockquote><p>Which build is it?</p></blockquote></blockquote><p><img src=\"cid:toggle@demo.example\" alt=\"The toggle\" width=\"240\" height=\"80\"></p><p>Alan</p>",
    },
    Sample {
        id: "demo-03",
        folder: "inbox",
        from: "Example Weekly",
        subject: "Meet the new dashboard",
        age_minutes: 3 * 60,
        read: true,
        flagged: false,
        body: "<div style=\"display:none\">This week: the new dashboard</div><table role=\"presentation\"><tr><td><img src=\"https://cdn.example.net/hero.jpg\" alt=\"The new dashboard\" width=\"600\" height=\"280\"><h1>Meet the new dashboard</h1><p>All your numbers in <strong>one place</strong>.</p><p><a href=\"https://click.example.net/c/def456\">Try it now</a></p></td></tr></table><img src=\"https://track.example.net/open.gif\" width=\"1\" height=\"1\">",
    },
    Sample {
        id: "demo-04",
        folder: "inbox",
        from: "Ada Lovelace",
        subject: "Chiffres du trimestre",
        age_minutes: 26 * 60,
        read: true,
        flagged: false,
        body: "<p>Bonjour,</p><p>Voici les chiffres du trimestre :</p><table border=\"1\"><tr><th>Produit</th><th>Ventes</th><th>Écart</th></tr><tr><td>Thé vert</td><td>1 240</td><td>+12 %</td></tr><tr><td>Café moulu</td><td>980</td><td>−3 %</td></tr></table><p>Bonne lecture,<br>Ada</p>",
    },
    Sample {
        id: "demo-05",
        folder: "inbox",
        from: "Build Bot",
        subject: "[ci] main is green again",
        age_minutes: 2 * 24 * 60,
        read: true,
        flagged: false,
        body: "<p>All checks passed on <code>main</code>.</p><pre>ubuntu-latest   ok   6m 12s\nwindows-latest  ok  11m 40s\nmacos-latest    ok   8m 03s</pre>",
    },
    Sample {
        id: "demo-06",
        folder: "inbox",
        from: "Katherine Johnson",
        subject: "Déjeuner jeudi ?",
        age_minutes: 4 * 24 * 60,
        read: true,
        flagged: false,
        body: "<p>Salut, tu es libre jeudi midi ? Il y a un nouveau restaurant près du bureau.</p><p>Katherine</p>",
    },
    Sample {
        id: "demo-07",
        folder: "inbox",
        from: "Margaret Hamilton",
        subject: "Notes from the architecture review",
        age_minutes: 9 * 24 * 60,
        read: true,
        flagged: false,
        body: "<h2>Decisions</h2><ol><li>The cache is the source of truth for the UI.</li><li>Every action goes through the outbox.</li></ol><h2>Open questions</h2><p>How do we show a failed action? See the <a href=\"https://example.com/notes/review\">full notes</a>.</p>",
    },
    Sample {
        id: "demo-08",
        folder: "sent",
        from: "Demo User",
        subject: "Re: Release plan for 0.2",
        age_minutes: 5,
        read: true,
        flagged: false,
        body: "<p>Looks good to me. I will review the packaging part tomorrow.</p>",
    },
    Sample {
        id: "demo-09",
        folder: "drafts",
        from: "Demo User",
        subject: "Ideas for the offline mode",
        age_minutes: 90,
        read: true,
        flagged: false,
        body: "<p>Draft: queue everything, replay in order, show what is pending in the status bar.</p>",
    },
    Sample {
        id: "demo-10",
        folder: "archive",
        from: "Grace Hopper",
        subject: "Welcome to the team",
        age_minutes: 40 * 24 * 60,
        read: true,
        flagged: false,
        body: "<p>Welcome! Here is everything you need for your first week.</p>",
    },
    Sample {
        id: "demo-11",
        folder: "junk",
        from: "Prize Office",
        subject: "You have won!!!",
        age_minutes: 6 * 60,
        read: false,
        flagged: false,
        body: "<p>Click <a href=\"https://prize.example.net/claim\">https://bank.example.com/login</a> to claim your prize.</p><script>steal()</script>",
    },
    Sample {
        id: "demo-12",
        folder: "projects-rustlook",
        from: "Alan Turing",
        subject: "Plain text still matters",
        age_minutes: 3 * 24 * 60 + 30,
        read: true,
        flagged: false,
        body: "",
    },
];

const PLAIN_BODY: &str = "Hi,\n\nNot every mail is HTML. This one is plain text, with a link:\nhttps://example.com/plain-text\n\n> Do we keep line breaks?\n> And quotes?\n\nYes to both.\n\nAlan";

impl DemoSource {
    /// A second, small mailbox, of somebody else: its folders and messages share nothing with
    /// those of [`DemoSource::sample`].
    pub fn second(now: i64) -> Self {
        let source = DemoSource::empty("demo.user@example.org", "Demo User (Studio)");
        for (remote_id, name, kind) in [
            ("studio-inbox", "Inbox", FolderKind::Inbox),
            ("studio-drafts", "Drafts", FolderKind::Drafts),
            ("studio-sent", "Sent Items", FolderKind::Sent),
            ("studio-deleted", "Deleted Items", FolderKind::Deleted),
            ("studio-archive", "Archive", FolderKind::Archive),
        ] {
            source.add_folder(remote_id, name, kind, None);
        }
        let me = Recipient::new("Demo User (Studio)", "demo.user@example.org");
        for (index, (from, subject, text)) in [
            (
                "Hedy Lamarr",
                "Welcome to the studio",
                "Hi,\n\nThis mailbox is a second one, beside the first. Each has its own cache and its own session.\n\nHedy",
            ),
            (
                "Annie Easley",
                "Invoice for January",
                "Hello,\n\nCould you confirm the amount before Friday?\n\nAnnie",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let received = now - (index as i64 + 1) * HOUR;
            let header = NewMessage {
                remote_id: format!("studio-{:02}", index + 1),
                conversation_id: Some(format!("studio-conversation-{index}")),
                sender: person(from),
                to: vec![me.clone()],
                subject: subject.to_owned(),
                preview: text.split_whitespace().collect::<Vec<_>>().join(" "),
                received_at: Some(received),
                sent_at: Some(received),
                size: text.len() as i64,
                ..NewMessage::default()
            };
            source.add_message("studio-inbox", header, BodyContent::Text(text.to_owned()));
        }
        source
    }

    /// Another mailbox answers from now on, as when somebody else signs in.
    pub fn turn_into(&self, other: DemoSource) {
        let other = other.state.into_inner().expect("demo mailbox");
        *self.lock() = other;
    }

    /// The owner of the mailbox gets another name or address.
    pub fn set_owner(&self, address: &str, display_name: &str) {
        self.lock().mailbox = Mailbox {
            address: address.to_owned(),
            display_name: display_name.to_owned(),
        };
    }

    /// A mailbox with a few folders and invented messages. `now` is the current time in Unix
    /// milliseconds; `filler` adds that many short messages to the inbox, to try long lists.
    pub fn sample(now: i64, filler: usize) -> Self {
        let source = DemoSource::empty("demo.user@example.com", "Demo User");
        for (remote_id, name, kind, parent) in [
            ("inbox", "Inbox", FolderKind::Inbox, None),
            ("drafts", "Drafts", FolderKind::Drafts, None),
            ("sent", "Sent Items", FolderKind::Sent, None),
            ("deleted", "Deleted Items", FolderKind::Deleted, None),
            ("junk", "Junk Email", FolderKind::Junk, None),
            ("archive", "Archive", FolderKind::Archive, None),
            ("projects", "Projects", FolderKind::Custom, None),
            (
                "projects-rustlook",
                "Rustlook",
                FolderKind::Custom,
                Some("projects"),
            ),
        ] {
            source.add_folder(remote_id, name, kind, parent);
        }
        for name in [
            "Dorothy Vaughan",
            "Mary Jackson",
            "Annie Easley",
            "Hedy Lamarr",
        ] {
            let colleague = person(name);
            source.add_to_directory(&colleague.name, &colleague.address);
        }
        let me = Recipient::new("Demo User", "demo.user@example.com");
        for sample in &SAMPLES {
            let received = now - sample.age_minutes * MINUTE;
            let (body, preview) = if sample.body.is_empty() {
                (
                    BodyContent::Text(PLAIN_BODY.to_owned()),
                    PLAIN_BODY.to_owned(),
                )
            } else {
                let text = crate::html::Document::from_html(sample.body).to_text();
                (BodyContent::Html(sample.body.to_owned()), text)
            };
            let from_me = sample.from == "Demo User";
            let header = NewMessage {
                remote_id: sample.id.to_owned(),
                conversation_id: Some(format!(
                    "conversation-{}",
                    sample.subject.trim_start_matches("Re: ")
                )),
                sender: if from_me {
                    me.clone()
                } else {
                    person(sample.from)
                },
                to: vec![if from_me {
                    person("Grace Hopper")
                } else {
                    me.clone()
                }],
                subject: sample.subject.to_owned(),
                preview: preview
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(140)
                    .collect(),
                received_at: Some(received),
                sent_at: Some(received - MINUTE),
                is_read: sample.read,
                is_flagged: sample.flagged,
                is_draft: sample.folder == "drafts",
                importance: if sample.flagged {
                    Importance::High
                } else {
                    Importance::Normal
                },
                size: sample.body.len() as i64 + 2048,
                ..NewMessage::default()
            };
            source.add_message(sample.folder, header, body);
        }
        source.add_attachments(
            "demo-02",
            vec![
                NewAttachment {
                    remote_id: "demo-02-a1".into(),
                    name: "settings.png".into(),
                    mime_type: "image/png".into(),
                    size: DEMO_SETTINGS_PNG.len() as i64,
                    ..NewAttachment::default()
                },
                NewAttachment {
                    remote_id: "demo-02-a2".into(),
                    name: "toggle.png".into(),
                    mime_type: "image/png".into(),
                    size: DEMO_TOGGLE_PNG.len() as i64,
                    is_inline: true,
                    content_id: Some("toggle@demo.example".into()),
                },
            ],
        );
        source.set_attachment_content("demo-02-a1", DEMO_SETTINGS_PNG.to_vec());
        source.set_attachment_content("demo-02-a2", DEMO_TOGGLE_PNG.to_vec());
        let senders = [
            "Grace Hopper",
            "Alan Turing",
            "Ada Lovelace",
            "Katherine Johnson",
            "Build Bot",
        ];
        let topics = [
            "Weekly sync",
            "Budget review",
            "Lunch menu",
            "Deploy finished",
            "Question about the roadmap",
            "Meeting notes",
        ];
        for index in 0..filler {
            let received = now - 10 * DAY - index as i64 * 7 * HOUR;
            let subject = format!("{} #{}", topics[index % topics.len()], index + 1);
            let header = NewMessage {
                remote_id: format!("filler-{index:05}"),
                conversation_id: Some(format!("filler-conversation-{index}")),
                sender: person(senders[index % senders.len()]),
                to: vec![me.clone()],
                preview: format!("This is filler message {} of the demo mailbox.", index + 1),
                subject,
                received_at: Some(received),
                sent_at: Some(received),
                is_read: index % 5 != 0,
                size: 1500,
                ..NewMessage::default()
            };
            let body = BodyContent::Html(format!(
                "<p>This is filler message {} of the demo mailbox.</p>",
                index + 1
            ));
            source.add_message("inbox", header, body);
        }
        source.clear_calls();
        source
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run<T>(future: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn the_sample_mailbox_has_the_usual_folders_and_counts_its_messages() {
        let source = DemoSource::sample(1_800_000_000_000, 0);
        let folders = run(source.folders()).unwrap();
        let inbox = folders
            .iter()
            .find(|folder| folder.kind == FolderKind::Inbox)
            .unwrap();
        assert_eq!(inbox.total_count, 7);
        assert_eq!(inbox.unread_count, 2);
        for kind in [
            FolderKind::Sent,
            FolderKind::Drafts,
            FolderKind::Deleted,
            FolderKind::Junk,
            FolderKind::Archive,
        ] {
            assert!(folders.iter().any(|folder| folder.kind == kind), "{kind:?}");
        }
        let child = folders
            .iter()
            .find(|folder| folder.remote_id == "projects-rustlook")
            .unwrap();
        assert_eq!(child.parent_remote_id.as_deref(), Some("projects"));
    }

    #[test]
    fn messages_come_newest_first_in_pages() {
        let source = DemoSource::sample(1_800_000_000_000, 30);
        let first = run(source.messages("inbox", 0, 10)).unwrap().messages;
        let second = run(source.messages("inbox", 10, 10)).unwrap().messages;
        assert_eq!(first.len(), 10);
        assert_eq!(first[0].remote_id, "demo-01");
        assert!(
            first
                .iter()
                .chain(&second)
                .collect::<Vec<_>>()
                .windows(2)
                .all(|pair| pair[0].received_at >= pair[1].received_at)
        );
        assert_eq!(
            run(source.messages("inbox", 30, 10))
                .unwrap()
                .messages
                .len(),
            7
        );
        assert_eq!(
            source.calls(),
            [
                "messages inbox 0 10",
                "messages inbox 10 10",
                "messages inbox 30 10"
            ]
        );
    }

    #[test]
    fn failures_can_be_staged() {
        let source = DemoSource::sample(0, 0);
        source.set_offline(true);
        assert!(matches!(
            run(source.folders()),
            Err(SourceError::Unavailable(_))
        ));
        source.set_offline(false);
        source.set_signed_out(true);
        assert_eq!(run(source.mailbox()), Err(SourceError::SignInRequired));
        source.set_signed_out(false);
        source.refuse_next("quota");
        assert!(run(source.folders()).is_ok(), "a read leaves the refusal");
        let ids = vec!["demo-01".to_owned()];
        assert_eq!(
            run(source.set_read(&ids, true)).unwrap_err(),
            SourceError::Refused("quota".into())
        );
        assert!(
            run(source.set_read(&ids, true)).is_ok(),
            "only the next change is refused"
        );
    }

    #[test]
    fn actions_change_the_server_side() {
        let source = DemoSource::sample(0, 0);
        let ids = vec!["demo-01".to_owned()];
        run(source.set_read(&ids, true)).unwrap();
        run(source.set_flagged(&ids, false)).unwrap();
        let (folder, header) = source.server_message("demo-01").unwrap();
        assert_eq!(folder, "inbox");
        assert!(header.is_read && !header.is_flagged);

        assert_eq!(run(source.move_messages(&ids, "archive")).unwrap(), [None]);
        assert_eq!(source.server_message("demo-01").unwrap().0, "archive");
        assert!(run(source.move_messages(&ids, "nowhere")).is_err());

        source.set_new_ids_on_move(true);
        let new_id = run(source.move_messages(&ids, "inbox")).unwrap()[0]
            .clone()
            .unwrap();
        assert!(source.server_message("demo-01").is_none());
        run(source.delete_messages(std::slice::from_ref(&new_id))).unwrap();
        assert!(source.server_message(&new_id).is_none());
    }

    #[test]
    fn bodies_are_html_or_text() {
        let source = DemoSource::sample(0, 0);
        assert!(matches!(
            run(source.body("demo-01")).unwrap().content,
            BodyContent::Html(_)
        ));
        assert!(matches!(
            run(source.body("demo-12")).unwrap().content,
            BodyContent::Text(_)
        ));
        assert_eq!(run(source.body("demo-02")).unwrap().attachments.len(), 2);
        assert!(run(source.body("missing")).is_err());
    }
}

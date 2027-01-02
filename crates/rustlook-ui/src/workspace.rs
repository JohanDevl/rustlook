//! The main window: folders, message list and reading pane side by side, a status bar below.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::Image;
use gpui_kit::base::Disableable as _;
use gpui_kit::base::actions::Confirm;
use gpui_kit::component::TitleBar;
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::list::{List, ListDelegate, ListEvent, ListItem, ListState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::text::TextView;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IndexPath, Sizable as _, Theme, WindowExt as _, button::Button,
    button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, App, AppContext as _, Context, ElementId, Entity, FocusHandle, Focusable, FontWeight,
    HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, Role,
    ScrollHandle, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, Subscription, Task, TestSupportExt as _, Window, canvas, div, point, px,
};
use jiff::tz::TimeZone;
use rustlook_core::attachments::opens_safely;
use rustlook_core::compose::Draft;
use rustlook_core::html::find_matches;
use rustlook_core::source::WriteKind;
use rustlook_core::store::{Folder, FolderKind, Message, MessageKind, Recipient};
use rustlook_core::store::{HIGHLIGHT_END, HIGHLIGHT_START};
use rustlook_mcp::Quote;

use crate::agent;
use crate::calendar::CalendarPane;
use crate::compose::{ComposeEvent, ComposeView};
use crate::dates::{self, DateGroup};
use crate::i18n::{Pair, Text, language, t};
use crate::keymap::{self, *};
use crate::mail_view::{MailView, ScrollBy};
use crate::mailboxes::{Mailboxes, MailboxesEvent, Summary};
use crate::palette::{self, Entry, Mode};
use crate::person;
use crate::shell;
use crate::state::{
    Activity, AgentReply, AppState, Body, Density, ListLook, Opened, Place, ServerSearch,
    StateEvent, face_of, quote,
};
use crate::updates::{Announcement, Status};

/// The height of a line of the message list, with the start of the message in it.
fn row_height(look: ListLook) -> f32 {
    let height = match look.density {
        Density::Full => 68.,
        Density::Medium => 62.,
        Density::Compact => 57.,
    };
    if look.preview { height } else { height - 18. }
}

const ONE_MINUTE: Duration = Duration::from_secs(60);

/// One line of the message list, ready to draw.
#[derive(Clone)]
struct Row {
    id: i64,
    sender: SharedString,
    subject: SharedString,
    preview: SharedString,
    /// Where the words of the search are in each line, to mark them.
    sender_marks: Vec<Range<usize>>,
    subject_marks: Vec<Range<usize>>,
    preview_marks: Vec<Range<usize>>,
    date: SharedString,
    unread: bool,
    flagged: bool,
    has_attachments: bool,
    draft: bool,
    /// Whether the message is about a meeting.
    meeting: bool,
    /// How many messages the line stands for, when it stands for a conversation.
    count: usize,
    /// The face of who the line is about, when they have a photo.
    photo: Option<Arc<Image>>,
}

fn now_millis() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// `text` on one line: line breaks, tabs and runs of spaces become one space. A line of
/// the list has room for one line of each text; a preview such as "Hello,\n\nHere is…"
/// would otherwise spill over the next message.
pub(crate) fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Row {
    fn new(
        message: &Message,
        sent_folder: bool,
        now: i64,
        zone: &TimeZone,
        found: Option<&Found<'_>>,
        conversation: Option<(usize, bool)>,
    ) -> Row {
        // In the sent items and the drafts, who it goes to says more than who wrote it.
        let who = if sent_folder {
            let names: Vec<&str> = message
                .to
                .iter()
                .map(|recipient| recipient.label())
                .collect();
            one_line(&format!("{}: {}", t(Text::To), names.join(", ")))
        } else {
            one_line(message.sender.label())
        };
        let subject = if message.subject.trim().is_empty() {
            t(Text::NoSubject).to_owned()
        } else {
            one_line(&message.subject)
        };
        // In search results, the line under the subject is the excerpt around the match.
        let preview = one_line(
            found
                .and_then(|found| found.excerpts.get(&message.id))
                .filter(|excerpt| !excerpt.is_empty())
                .unwrap_or(&message.preview),
        );
        let marks = |text: &str| match found {
            Some(found) => find_matches(text, &found.terms),
            None => Vec::new(),
        };
        Row {
            id: message.id,
            sender_marks: marks(&who),
            subject_marks: marks(&subject),
            preview_marks: marks(&preview),
            sender: who.into(),
            subject: subject.into(),
            preview: preview.into(),
            date: dates::short(message.received_at, now, zone, language()).into(),
            photo: None,
            // A conversation is unread as long as one of its messages is.
            unread: conversation.map_or(!message.is_read, |(_, unread)| unread),
            flagged: message.is_flagged,
            has_attachments: message.has_attachments,
            draft: message.is_draft,
            meeting: message.kind.is_some_and(MessageKind::is_meeting),
            count: conversation.map_or(1, |(count, _)| count),
        }
    }
}

/// What a search adds to the lines of the list.
struct Found<'a> {
    terms: Vec<&'a str>,
    /// The excerpt around the first match of each message, by message id.
    excerpts: HashMap<i64, String>,
}

/// A line of the list with the words of the search marked.
fn marked(text: SharedString, marks: &[Range<usize>], color: gpui_kit::Hsla) -> StyledText {
    let highlights = marks.iter().map(|range| {
        (
            range.clone(),
            HighlightStyle {
                background_color: Some(color),
                ..HighlightStyle::default()
            },
        )
    });
    StyledText::new(text).with_highlights(highlights)
}

/// The message list grouped by date.
struct MessageListDelegate {
    /// One section for all the messages when the list has no date headers.
    sections: Vec<(DateGroup, Vec<Row>)>,
    look: ListLook,
    selected: Option<IndexPath>,
}

impl MessageListDelegate {
    fn set_messages(
        &mut self,
        messages: &[&Message],
        sent_folder: bool,
        found: Option<&Found<'_>>,
        conversations: &HashMap<i64, (usize, bool)>,
        photos: &HashMap<i64, Arc<Image>>,
    ) {
        let now = now_millis();
        let zone = TimeZone::system();
        self.sections.clear();
        for message in messages {
            let group = dates::group(message.received_at, now, &zone);
            let conversation = conversations.get(&message.id).copied();
            let mut row = Row::new(message, sent_folder, now, &zone, found, conversation);
            row.photo = photos.get(&message.id).cloned();
            match self.sections.last_mut() {
                Some((last, rows)) if *last == group || !self.look.date_headers => rows.push(row),
                _ => self.sections.push((group, vec![row])),
            }
        }
    }

    fn index_of(&self, id: i64) -> Option<IndexPath> {
        self.sections
            .iter()
            .enumerate()
            .find_map(|(section, (_, rows))| {
                rows.iter()
                    .position(|row| row.id == id)
                    .map(|row| IndexPath::new(row).section(section))
            })
    }

    fn row(&self, ix: IndexPath) -> Option<&Row> {
        self.sections.get(ix.section)?.1.get(ix.row)
    }
}

impl ListDelegate for MessageListDelegate {
    type Item = ListItem;

    fn sections_count(&self, _: &App) -> usize {
        self.sections.len()
    }

    fn items_count(&self, section: usize, _: &App) -> usize {
        self.sections.get(section).map_or(0, |(_, rows)| rows.len())
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<Self::Item> {
        let row = self.row(ix)?.clone();
        let look = self.look;
        let selected = Some(ix) == self.selected;
        let muted = cx.theme().muted_foreground;
        let weight = if row.unread {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        };
        let mark = cx.theme().warning.opacity(0.35);
        let accent = cx.theme().link;
        // What stands in the first column of an Outlook list: who the mail is from.
        let avatar_name = row
            .sender
            .trim_start_matches(|c: char| !c.is_alphanumeric())
            .to_owned();
        let line = |text: StyledText| {
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_sm()
                .child(text)
        };
        let sender = line(marked(row.sender, &row.sender_marks, mark)).font_weight(weight);
        let subject = h_flex()
            .flex_1()
            .overflow_hidden()
            .gap_2()
            .when(row.draft, |line| {
                line.child(
                    div()
                        .flex_none()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(format!("[{}]", t(Text::Draft))),
                )
            })
            .child(
                line(marked(row.subject, &row.subject_marks, mark)).when(row.unread, |subject| {
                    subject.font_weight(FontWeight::SEMIBOLD).text_color(accent)
                }),
            );
        let (first, second) = if look.sender_first {
            (sender.into_any_element(), subject.into_any_element())
        } else {
            (subject.into_any_element(), sender.into_any_element())
        };
        let date = div()
            .flex_none()
            .text_xs()
            .when(row.unread, |date| {
                date.font_weight(FontWeight::SEMIBOLD).text_color(accent)
            })
            .when(!row.unread, |date| date.text_color(muted))
            .child(row.date);
        let top = h_flex()
            .w_full()
            .gap_2()
            .child(first)
            .when(row.count > 1, |line| {
                line.child(
                    div()
                        .flex_none()
                        .px_1()
                        .rounded_sm()
                        .bg(cx.theme().muted)
                        .text_xs()
                        .text_color(muted)
                        .child(row.count.to_string()),
                )
            })
            .when(row.meeting, |line| {
                line.child(
                    Icon::new(gpui_kit::assets::IconName::Calendar)
                        .xsmall()
                        .text_color(accent),
                )
            })
            .when(row.has_attachments, |line| {
                line.child(
                    Icon::new(gpui_kit::assets::IconName::Paperclip)
                        .xsmall()
                        .text_color(muted),
                )
            })
            .when(row.flagged, |line| {
                line.child(
                    Icon::new(gpui_kit::assets::IconName::Flag)
                        .xsmall()
                        .text_color(cx.theme().danger),
                )
            });
        let texts = v_flex()
            .flex_1()
            .overflow_hidden()
            .pr_3()
            .map(|texts| match look.density {
                Density::Full => texts.pt_1p5().gap_0p5(),
                Density::Medium => texts.pt(px(4.)),
                Density::Compact => texts.pt(px(1.)),
            })
            .when(!look.pictures, |texts| texts.pl_2())
            .child(top)
            .child(h_flex().w_full().gap_2().child(second).child(date))
            .when(look.preview, |texts| {
                texts.child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_xs()
                        .text_color(muted)
                        .child(marked(row.preview, &row.preview_marks, mark)),
                )
            });
        Some(
            ListItem::new(("message", row.id as u64))
                .selected(selected)
                .h(px(row_height(look)))
                .p_0()
                .child(
                    h_flex()
                        .size_full()
                        .items_start()
                        // Nothing of a line ever spills over the next one.
                        .overflow_hidden()
                        // The selected mail is plainly blue, as in Outlook.
                        .when(selected, |line| line.bg(cx.theme().list_active))
                        // Unread mail has a blue edge, as in Outlook.
                        .child(
                            div()
                                .flex_none()
                                .w(px(3.))
                                .h_full()
                                .when(row.unread, |edge| edge.bg(accent)),
                        )
                        .when(look.pictures, |line| {
                            line.child(
                                div().flex_none().pl_2().pr_2().pt_2().child(
                                    Avatar::new()
                                        .name(avatar_name)
                                        .when_some(row.photo.clone(), |avatar, photo| {
                                            avatar.src(photo)
                                        })
                                        .small(),
                                ),
                            )
                        })
                        .child(texts),
                ),
        )
    }

    fn render_section_header(
        &mut self,
        section: usize,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<impl IntoElement> {
        let (group, _) = self
            .sections
            .get(section)
            .filter(|_| self.look.date_headers)?;
        Some(
            div()
                .px_3()
                .py_1()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().muted_foreground)
                .child(t(group.title())),
        )
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(cx.theme().muted_foreground)
            .child(t(Text::NoMessages))
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        self.selected = ix;
        cx.notify();
    }
}

/// The name of a folder: translated for the well-known ones, as the server says otherwise.
pub fn folder_name(folder: &Folder) -> SharedString {
    match folder.kind {
        FolderKind::Inbox => t(Text::Inbox).into(),
        FolderKind::Drafts => t(Text::Drafts).into(),
        FolderKind::Sent => t(Text::SentItems).into(),
        FolderKind::Deleted => t(Text::DeletedItems).into(),
        FolderKind::Junk => t(Text::JunkEmail).into(),
        FolderKind::Archive => t(Text::Archive).into(),
        FolderKind::Custom => folder.name.clone().into(),
    }
}

pub fn folder_icon(kind: FolderKind) -> gpui_kit::assets::IconName {
    use gpui_kit::assets::IconName;
    match kind {
        FolderKind::Inbox => IconName::Inbox,
        FolderKind::Drafts => IconName::FilePen,
        FolderKind::Sent => IconName::Send,
        FolderKind::Deleted => IconName::Trash,
        FolderKind::Junk => IconName::ShieldAlert,
        FolderKind::Archive => IconName::Archive,
        FolderKind::Custom => IconName::Folder,
    }
}

/// How deep a folder sits under the top-level folders.
fn folder_depth(folder: &Folder, folders: &[Folder]) -> usize {
    let mut depth = 0;
    let mut parent = folder.parent_remote_id.as_deref();
    while let Some(parent_id) = parent {
        let Some(found) = folders.iter().find(|other| other.remote_id == parent_id) else {
            break;
        };
        depth += 1;
        parent = found.parent_remote_id.as_deref();
        if depth > 16 {
            break;
        }
    }
    depth
}

/// What happens once the message being written is saved.
enum AfterCompose {
    CloseWindow,
    ShowMailbox(Entity<AppState>),
    Reveal(Entity<AppState>, Place),
    AddMailbox,
}

pub struct Workspace {
    mailboxes: Entity<Mailboxes>,
    /// The mailbox shown, out of these.
    state: Entity<AppState>,
    _state_subscriptions: [Subscription; 2],
    list: Entity<ListState<MessageListDelegate>>,
    search_input: Entity<InputState>,
    search_open: bool,
    /// The message being written, shown in place of the reading pane.
    compose: Option<Entity<ComposeView>>,
    /// The answer to the open invitation, while it is prepared.
    pub(crate) answer: Option<crate::meeting::AnswerForm>,
    /// The calendar, which takes the place of the mail while it is shown.
    pub(crate) calendar: CalendarPane,
    _compose_subscription: Option<Subscription>,
    /// What waits for the message being written to be saved.
    after_compose: Option<AfterCompose>,
    /// The file of the attachment opened last.
    last_attachment: Option<std::path::PathBuf>,
    /// The web view that draws the open message, where the OS has one.
    mail_view: Option<Rc<RefCell<MailView>>>,
    /// Whether the frame being drawn has a message for the web view.
    web_shown: Cell<bool>,
    /// The message whose recipients are all shown, however many they are.
    all_people_of: Option<i64>,
    /// Whether the welcome screen is shown in place of the panes.
    welcome_shown: bool,
    focus: FocusHandle,
    folders_focus: FocusHandle,
    reader_focus: FocusHandle,
    reader_scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
    /// Draws the window again each minute: the calendar shows what time it is.
    _tick: Task<()>,
}

impl Workspace {
    pub fn new(mailboxes: Entity<Mailboxes>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = mailboxes.read(cx).shown().clone();
        let delegate = MessageListDelegate {
            sections: Vec::new(),
            look: state.read(cx).list_look(),
            selected: None,
        };
        let list = cx.new(|cx| ListState::new(delegate, window, cx));
        // The window may be a new one on a search made in the one before.
        let searched = state
            .read(cx)
            .search
            .as_ref()
            .map(|search| search.text.clone());
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t(Text::SearchPlaceholder))
                .default_value(searched.clone().unwrap_or_default())
        });
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            this.update(cx, |this, cx| this.may_close(cx))
                .unwrap_or(true)
        });
        let mut subscriptions = vec![
            cx.observe(&mailboxes, |_, _, cx| cx.notify()),
            cx.subscribe_in(&mailboxes, window, Self::on_mailboxes_event),
            cx.observe_window_bounds(window, |_, window, cx| {
                shell::remember_bounds(window.window_bounds(), cx);
            }),
            cx.subscribe_in(&list, window, Self::on_list_event),
            cx.subscribe_in(&search_input, window, Self::on_search_event),
            // With the theme left to the system, light and dark follow it while the app runs.
            cx.observe_window_appearance(window, |this, window, cx| {
                let follows_system = this.state.read(cx).config().general.theme
                    == rustlook_core::config::Theme::System;
                if follows_system {
                    Theme::sync_system_appearance(Some(window), cx);
                }
                this.tell_appearance(cx);
            }),
        ];
        if let Some(updates) = state.read(cx).updates().cloned() {
            subscriptions.push(cx.observe(&updates, |_, _, cx| cx.notify()));
            subscriptions.push(cx.subscribe_in(
                &updates,
                window,
                |this, _, _: &Announcement, window, cx| this.tell_update(window, cx),
            ));
            // What was found before the window opened. The window must be complete first.
            cx.defer_in(window, |this, window, cx| this.tell_update(window, cx));
        }
        // What agents did while there was no window.
        cx.defer_in(window, |this, window, cx| {
            let states: Vec<_> = this.mailboxes.read(cx).states().cloned().collect();
            for state in &states {
                agent::tell(state, window, cx);
            }
        });
        // Messages are drawn by the web view of the OS when the settings ask for it and the
        // OS has one; the state then prepares pages for it.
        let wants_web =
            state.read(cx).config().general.mail_view == rustlook_core::config::MailView::Web;
        let mail_view = wants_web
            .then(|| MailView::new(window, cx))
            .flatten()
            .map(|view| Rc::new(RefCell::new(view)));
        if mail_view.is_some() {
            let dark = cx.theme().is_dark();
            state.update(cx, |state, cx| state.set_web_view(Some(dark), cx));
        }
        let today = mailboxes.read(cx).first().read(cx).clock().today();
        let tick = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(ONE_MINUTE).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        let mut workspace = Workspace {
            _state_subscriptions: Self::follow(&state, window, cx),
            mailboxes,
            state,
            list,
            search_input,
            search_open: searched.is_some(),
            compose: None,
            answer: None,
            calendar: CalendarPane::new(today, cx),
            _compose_subscription: None,
            after_compose: None,
            last_attachment: None,
            mail_view,
            web_shown: Cell::new(false),
            all_people_of: None,
            welcome_shown: false,
            focus: cx.focus_handle(),
            folders_focus: cx.focus_handle(),
            reader_focus: cx.focus_handle(),
            reader_scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
            _tick: tick,
        };
        workspace.refresh_list(window, cx);
        workspace.focus_list(window, cx);
        workspace
    }

    /// The mailbox the window shows.
    pub fn state(&self) -> &Entity<AppState> {
        &self.state
    }

    pub fn mailboxes(&self) -> &Entity<Mailboxes> {
        &self.mailboxes
    }

    fn follow(
        state: &Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Subscription; 2] {
        [
            cx.observe(state, |_, _, cx| cx.notify()),
            cx.subscribe_in(state, window, Self::on_state_event),
        ]
    }

    /// Shows another mailbox, as it was left: its folder, its search, its open message. A
    /// message being written is saved first, in the mailbox it is written from.
    pub(crate) fn show_mailbox(
        &mut self,
        state: &Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_calendar(cx);
        if self.state == *state {
            return self.focus_list(window, cx);
        }
        if self.waits_for_compose(AfterCompose::ShowMailbox(state.clone()), cx) {
            return;
        }
        self.mailboxes
            .update(cx, |mailboxes, cx| mailboxes.show(state, cx));
        self.turn_to_shown(window, cx);
    }

    /// Shows a place of a mailbox the user asked for from outside the window. A message being
    /// written is saved first: it would hide the one asked for.
    fn reveal(
        &mut self,
        state: &Entity<AppState>,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_calendar(cx);
        let stays = self.state == *state && place == Place::AsLeft;
        if stays || self.waits_for_compose(AfterCompose::Reveal(state.clone(), place), cx) {
            return;
        }
        self.show_mailbox(state, window, cx);
        if self.search_open && place != Place::AsLeft {
            self.close_search(window, cx);
        }
        self.state.update(cx, |state, cx| state.go_to(place, cx));
        self.focus_list(window, cx);
    }

    fn add_mailbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mailboxes.read(cx).can_add()
            || self.waits_for_compose(AfterCompose::AddMailbox, cx)
        {
            return;
        }
        let added = self.mailboxes.update(cx, |mailboxes, cx| mailboxes.add(cx));
        if let Err(reason) = added {
            window.push_notification(format!("{}: {reason}", MAILBOX_NOT_ADDED.t()), cx);
        }
        self.turn_to_shown(window, cx);
    }

    /// Asks before the mailbox shown is removed, unless nobody ever signed in to it.
    fn remove_mailbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.clone();
        if !self.mailboxes.read(cx).can_remove(&state) {
            return window.push_notification(MAILBOX_STAYS.t(), cx);
        }
        if self.compose.is_some() {
            return window.push_notification(t(Text::UpdateCloseMessage), cx);
        }
        let app = state.read(cx);
        let Some(address) = app.account.as_ref().map(|account| account.address.clone()) else {
            return self.forget_mailbox(&state, window, cx);
        };
        let mut description = format!("{address}\n\n{}", REMOVE_HELP.t());
        if app.pending_actions > 0 {
            description = format!("{description} {}", REMOVE_PENDING.t());
        }
        let description = SharedString::from(description);
        let owner = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (owner, state) = (owner.clone(), state.clone());
            alert
                .title(REMOVE_TITLE.t())
                .description(description.clone())
                .confirm()
                .ok_text(REMOVE.t())
                .cancel_text(t(Text::Cancel))
                .on_ok(move |_, window, cx| {
                    _ = owner.update(cx, |this, cx| this.forget_mailbox(&state, window, cx));
                    true
                })
        });
    }

    fn forget_mailbox(
        &mut self,
        state: &Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let removed = self
            .mailboxes
            .update(cx, |mailboxes, cx| mailboxes.remove(state, cx));
        if let Err(reason) = removed {
            window.push_notification(format!("{}: {reason}", MAILBOX_NOT_REMOVED.t()), cx);
        }
        self.turn_to_shown(window, cx);
    }

    /// Whether `next` has to wait for the message being written to be saved. It then happens
    /// by itself, or not at all when the message cannot be saved.
    fn waits_for_compose(&mut self, next: AfterCompose, cx: &mut Context<Self>) -> bool {
        let Some(compose) = self.compose.clone() else {
            return false;
        };
        // It may have something to say.
        self.leave_calendar(cx);
        self.after_compose = Some(next);
        compose.update(cx, |compose, cx| compose.close(cx));
        true
    }

    /// Draws the mailbox that is shown now, when it is another one.
    fn turn_to_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.mailboxes.read(cx).shown().clone();
        if self.state == state {
            return;
        }
        self._state_subscriptions = Self::follow(&state, window, cx);
        self.state = state;
        self.last_attachment = None;
        self.all_people_of = None;
        self.answer = None;
        let searched = self
            .state
            .read(cx)
            .search
            .as_ref()
            .map(|search| search.text.clone());
        self.search_open = searched.is_some();
        self.search_input.update(cx, |input, cx| {
            input.set_value(searched.unwrap_or_default(), window, cx);
        });
        self.tell_appearance(cx);
        self.refresh_list(window, cx);
        self.reader_scroll.set_offset(point(px(0.), px(0.)));
        // The list keeps its place from one mailbox to the next, which means nothing here.
        self.list.update(cx, |list, cx| {
            let index = list.selected_index().unwrap_or_default();
            if list.delegate().row(index).is_some() {
                list.scroll_to_item(index, ScrollStrategy::Top, window, cx);
            }
        });
        self.focus_list(window, cx);
        cx.notify();
    }

    fn on_mailboxes_event(
        &mut self,
        _: &Entity<Mailboxes>,
        event: &MailboxesEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            MailboxesEvent::Shown => self.turn_to_shown(window, cx),
            MailboxesEvent::Elsewhere(state, StateEvent::AgentActed) => {
                agent::tell(state, window, cx);
            }
            MailboxesEvent::Elsewhere(_, StateEvent::AgentFailed(reason)) => {
                Self::tell_agent_failed(reason, window, cx);
            }
            MailboxesEvent::Elsewhere(
                _,
                event @ (StateEvent::MeetingDone(..) | StateEvent::MeetingFailed(..)),
            ) => {
                Self::tell_meeting(event, window, cx);
            }
            MailboxesEvent::Elsewhere(..) => {}
            MailboxesEvent::AlreadyHere(address) => {
                let notice = Notification::info(format!("{} {address}", ALREADY_HERE.t()))
                    .placement(Anchor::BottomLeft);
                window.push_notification(notice, cx);
            }
            MailboxesEvent::Reveal(state, place) => self.reveal(state, *place, window, cx),
            // For the notifications, which do not need a window.
            MailboxesEvent::MailArrived(..) => {}
        }
    }

    fn tell_agent_failed(reason: &str, window: &mut Window, cx: &mut Context<Self>) {
        let notice = Notification::error(format!("{}: {reason}", agent::FAILED.t()))
            .placement(Anchor::BottomLeft);
        window.push_notification(notice, cx);
    }

    /// Whether the window may close now. With a message being written, the message is saved
    /// first and the window closes by itself after that, or stays when it cannot be saved.
    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        !self.waits_for_compose(AfterCompose::CloseWindow, cx)
    }

    fn refresh_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let sent_folder = state.search.is_none()
            && state
                .folder()
                .is_some_and(|folder| matches!(folder.kind, FolderKind::Sent | FolderKind::Drafts));
        let look = state.list_look();
        let selected = state.selected;
        let listed: Vec<Message> = state.listed().into_iter().cloned().collect();
        let terms = state.highlight_terms();
        let conversations: HashMap<i64, (usize, bool)> = listed
            .iter()
            .filter_map(|message| Some((message.id, state.conversation_summary(message.id)?)))
            .collect();
        let photos: HashMap<i64, Arc<Image>> = listed
            .iter()
            .filter_map(|message| Some((message.id, state.photo(face_of(message, sent_folder)?)?)))
            .collect();
        let excerpts: Option<HashMap<i64, String>> = state.search.as_ref().map(|search| {
            search
                .hits
                .iter()
                .map(|hit| {
                    let excerpt: String = hit
                        .snippet
                        .chars()
                        .filter(|character| ![HIGHLIGHT_START, HIGHLIGHT_END].contains(character))
                        .collect();
                    (
                        hit.message.id,
                        excerpt.split_whitespace().collect::<Vec<_>>().join(" "),
                    )
                })
                .collect()
        });
        self.list.update(cx, |list, cx| {
            let references: Vec<&Message> = listed.iter().collect();
            let found = excerpts.map(|excerpts| Found {
                terms: terms.iter().map(String::as_str).collect(),
                excerpts,
            });
            list.delegate_mut().look = look;
            list.delegate_mut().set_messages(
                &references,
                sent_folder,
                found.as_ref(),
                &conversations,
                &photos,
            );
            let index = selected.and_then(|id| list.delegate().index_of(id));
            list.set_selected_index(index, window, cx);
            cx.notify();
        });
    }

    fn on_state_event(
        &mut self,
        _: &Entity<AppState>,
        event: &StateEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            StateEvent::ListChanged => self.refresh_list(window, cx),
            StateEvent::SelectionChanged => {
                let selected = self.state.read(cx).selected;
                self.list.update(cx, |list, cx| {
                    let index = selected.and_then(|id| list.delegate().index_of(id));
                    if list.selected_index() != index {
                        list.set_selected_index(index, window, cx);
                    }
                    if let Some(index) = index {
                        // A row already in view stays where it is.
                        list.scroll_to_item(index, ScrollStrategy::Nearest, window, cx);
                    }
                });
                // A new message starts at its top.
                self.reader_scroll.set_offset(point(px(0.), px(0.)));
                self.drop_stale_answer(window, cx);
            }
            StateEvent::MeetingDone(..) | StateEvent::MeetingFailed(..) => {
                self.on_meeting_event(event, window, cx);
            }
            StateEvent::AgentActed => agent::tell(&self.state.clone(), window, cx),
            StateEvent::AgentWrote(message_id) => {
                // Only over the message it answers: the status bar keeps it otherwise.
                let opened = self.state.read(cx).opened.as_ref();
                if !self.calendar_shown()
                    && opened.is_some_and(|opened| opened.message.id == *message_id)
                    && !window.has_active_dialog(cx)
                {
                    self.open_agent_reply(window, cx);
                }
            }
            StateEvent::AgentFailed(reason) => Self::tell_agent_failed(reason, window, cx),
            // For the list of mailboxes, which drops the one that was being added.
            StateEvent::AlreadyHere(_) => {}
            // For the notifications, by way of the list of mailboxes.
            StateEvent::MailArrived(_) => {}
        }
    }

    fn on_list_event(
        &mut self,
        list: &Entity<ListState<MessageListDelegate>>,
        event: &ListEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (ListEvent::Select(ix) | ListEvent::Confirm(ix)) = event else {
            return;
        };
        let id = list.read(cx).delegate().row(*ix).map(|row| row.id);
        self.state.update(cx, |state, cx| state.select(id, cx));
    }

    fn on_search_event(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let text = input.read(cx).value().to_string();
                self.search_open = !text.trim().is_empty();
                if self.search_open {
                    self.leave_calendar(cx);
                }
                self.state
                    .update(cx, |state, cx| state.set_search(&text, cx));
            }
            InputEvent::Focus => self.search_open = true,
            InputEvent::PressEnter { .. } => {
                self.focus_list(window, cx);
                self.state.update(cx, |state, cx| {
                    // Enter also asks the server, whatever the cache found.
                    state.search_server(cx);
                    if state.selected.is_none() {
                        state.select_relative(1, cx);
                    }
                });
            }
            _ => {}
        }
    }

    /// Gives the keys back to the messages, or to the calendar while it is shown.
    pub(crate) fn focus_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.calendar_shown() {
            return self.focus_calendar(window, cx);
        }
        self.list.update(cx, |list, cx| list.focus(window, cx));
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = true;
        self.search_input
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = false;
        self.search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.state.update(cx, |state, cx| state.set_search("", cx));
        self.focus_list(window, cx);
        cx.notify();
    }

    /// Opens the folder `step` places after the open one, in the order of the pane.
    fn step_folder(&mut self, step: isize, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            if state.folders.is_empty() {
                return;
            }
            let last = state.folders.len() as isize - 1;
            let current = state
                .folders
                .iter()
                .position(|folder| Some(folder.id) == state.folder_id)
                .unwrap_or(0) as isize;
            let id = state.folders[(current + step).clamp(0, last) as usize].id;
            state.open_folder(id, cx);
        });
    }

    /// Scrolls the open message.
    fn scroll_reader(&mut self, amount: Scroll, cx: &mut Context<Self>) {
        // The web view scrolls its own page. The native body under it stays put: the view is
        // laid over it, and would move with it.
        if let Some(view) = self.mail_view.as_ref().filter(|_| self.web_shown.get()) {
            view.borrow().scroll(match amount {
                Scroll::Lines(lines) => ScrollBy::Lines(lines),
                Scroll::Pages(pages) => ScrollBy::Pages(pages),
                Scroll::Top => ScrollBy::Top,
                Scroll::Bottom => ScrollBy::Bottom,
            });
            return;
        }
        let pane = self.calendar_scroll().unwrap_or(&self.reader_scroll);
        let page = pane.bounds().size.height;
        let max = pane.max_offset().y;
        let offset = pane.offset();
        let line = px(40.);
        let y: Pixels = match amount {
            Scroll::Lines(lines) => offset.y - line * lines as f32,
            Scroll::Pages(pages) => offset.y - (page - line) * pages as f32,
            Scroll::Top => px(0.),
            Scroll::Bottom => -max,
        };
        pane.set_offset(point(offset.x, y.clamp(-max, px(0.))));
        cx.notify();
    }

    /// Runs a command by its name in the keymap. Keys and the palette both end here.
    pub fn perform(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.calendar_command(command, window, cx) {
            return;
        }
        let in_folders = self.folders_focus.is_focused(window);
        match command {
            "next" if in_folders => self.step_folder(1, cx),
            "previous" if in_folders => self.step_folder(-1, cx),
            "next" => self
                .state
                .update(cx, |state, cx| state.select_relative(1, cx)),
            "previous" => self
                .state
                .update(cx, |state, cx| state.select_relative(-1, cx)),
            // What this mailbox does not let Rustlook change yet only says so.
            "toggle_read" | "toggle_flag" if !self.state.read(cx).may(WriteKind::Marks) => {
                window.push_notification(t(Text::ReadOnlyNotice), cx);
            }
            "archive" | "delete" | "move" if !self.state.read(cx).may(WriteKind::Moves) => {
                window.push_notification(t(Text::ReadOnlyNotice), cx);
            }
            "compose" | "reply" | "reply_all" | "forward" | "reply_with_agent"
                if !self.state.read(cx).may(WriteKind::Drafts) =>
            {
                window.push_notification(t(Text::ReadOnlyNotice), cx);
            }
            // On the welcome screen, Enter is the one thing to do.
            "open" if self.welcome(cx).is_some() => {
                self.state.update(cx, |state, cx| state.sign_in(cx));
            }
            "sign_in" => self.state.update(cx, |state, cx| state.sign_in(cx)),
            "open" => {
                self.state.update(cx, |state, cx| {
                    if state.selected.is_none() {
                        state.select_relative(1, cx);
                    }
                });
                // A draft opens to be written on, when the mailbox may be written to.
                let draft = self
                    .state
                    .read(cx)
                    .opened
                    .as_ref()
                    .filter(|opened| opened.message.is_draft)
                    .map(|opened| opened.message.id);
                match draft {
                    Some(id) if self.state.read(cx).may(WriteKind::Drafts) => {
                        self.edit_draft(id, window, cx)
                    }
                    _ => window.focus(&self.reader_focus, cx),
                }
            }
            "archive" => self
                .state
                .update(cx, |state, cx| state.archive_selected(cx)),
            "delete" => self.state.update(cx, |state, cx| state.delete_selected(cx)),
            "toggle_read" => self.state.update(cx, |state, cx| state.toggle_read(cx)),
            "toggle_flag" => self.state.update(cx, |state, cx| state.toggle_flag(cx)),
            "move" => {
                if self.state.read(cx).selected.is_some() {
                    palette::open(self, Mode::MoveTo, window, cx);
                }
            }
            "show_images" => self.state.update(cx, |state, cx| state.show_images(cx)),
            "trust_sender" => self.state.update(cx, |state, cx| state.trust_sender(cx)),
            "toggle_conversations" => {
                self.state
                    .update(cx, |state, cx| state.toggle_conversations(cx));
                self.focus_list(window, cx);
            }
            "older_in_conversation" => self
                .state
                .update(cx, |state, cx| state.step_in_conversation(1, cx)),
            "newer_in_conversation" => self
                .state
                .update(cx, |state, cx| state.step_in_conversation(-1, cx)),
            "open_attachment" => {
                let files: Vec<i64> = self
                    .state
                    .read(cx)
                    .opened
                    .iter()
                    .flat_map(|opened| &opened.attachments)
                    .filter(|file| !file.is_inline)
                    .map(|file| file.id)
                    .collect();
                match files[..] {
                    [] => window.push_notification(t(Text::NoAttachment), cx),
                    [only] => self.open_attachment(only, window, cx),
                    _ => palette::open(self, Mode::Attachments, window, cx),
                }
            }
            "go_inbox" => self.go_to(FolderKind::Inbox, window, cx),
            "go_sent" => self.go_to(FolderKind::Sent, window, cx),
            "go_drafts" => self.go_to(FolderKind::Drafts, window, cx),
            "next_mailbox" => {
                let next = self.mailboxes.read(cx).next().clone();
                self.show_mailbox(&next, window, cx);
            }
            "add_mailbox" => self.add_mailbox(window, cx),
            "remove_mailbox" => self.remove_mailbox(window, cx),
            "refresh" => self.state.update(cx, |state, cx| state.sync(cx)),
            "search" => self.open_search(window, cx),
            "palette" => palette::open(self, Mode::Everything, window, cx),
            "focus_folders" => window.focus(&self.folders_focus, cx),
            "focus_messages" => self.focus_list(window, cx),
            "focus_reader" => window.focus(&self.reader_focus, cx),
            "open_in_outlook" => cx.open_url(rustlook_core::bridge::OWA_START_URL),
            "toggle_theme" => {
                let theme = if cx.theme().is_dark() {
                    rustlook_core::config::Theme::Light
                } else {
                    rustlook_core::config::Theme::Dark
                };
                self.state
                    .update(cx, |state, cx| state.set_theme(theme, cx));
                crate::settings::apply_theme(theme, window, cx);
                self.tell_appearance(cx);
            }
            "do_not_disturb" => self.toggle_do_not_disturb(window, cx),
            "settings" => crate::settings::open(self, window, cx),
            "update" => self.update_rustlook(window, cx),
            "quit" => cx.quit(),
            "compose" | "reply" | "reply_all" | "forward" => self.write(command, window, cx),
            "reply_with_agent" => agent::open(self, window, cx),
            "accept_meeting" | "tentative_meeting" | "decline_meeting" | "follow_meeting"
            | "propose_time" | "remove_meeting" | "join_meeting" => {
                // The message being written has the pane, and the meeting is not in sight.
                if self.compose.is_none() {
                    self.meeting_command(command, window, cx);
                }
            }
            "send" if self.compose.is_none() => self.send_answer(window, cx),
            "send" | "attach" | "remove_attachment" | "discard_draft" => {
                if let Some(compose) = self.compose.clone() {
                    compose.update(cx, |compose, cx| match command {
                        "send" => compose.request_send(window, cx),
                        "attach" => compose.pick_files(cx),
                        "remove_attachment" => compose.remove_last_attachment(cx),
                        _ => compose.discard(cx),
                    });
                }
            }
            _ => {}
        }
    }

    /// Downloads an attachment if needed, then hands it to the OS: opened with the app the
    /// OS has for it, or only shown in its folder when it is a kind of file the OS would run.
    pub fn open_attachment(
        &mut self,
        attachment_id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = self
            .state
            .update(cx, |state, cx| state.attachment_file(attachment_id, cx));
        cx.spawn_in(window, async move |this, cx| {
            let outcome = file.await;
            _ = this.update_in(cx, |this, window, cx| match outcome {
                Ok(path) => {
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    this.last_attachment = Some(path.clone());
                    if opens_safely(&name) {
                        cx.open_with_system(&path);
                    } else {
                        window.push_notification(t(Text::AttachmentNotOpened), cx);
                        cx.reveal_path(&path);
                    }
                }
                Err(reason) => window
                    .push_notification(format!("{} : {reason}", t(Text::AttachmentFailed)), cx),
            });
        })
        .detach();
    }

    /// The file of the attachment opened last, once it is on disk.
    pub fn last_attachment(&self) -> Option<&std::path::Path> {
        self.last_attachment.as_deref()
    }

    /// Tells the state whether the window is dark, for the pages of the web view.
    pub(crate) fn tell_appearance(&mut self, cx: &mut Context<Self>) {
        if self.mail_view.is_some() {
            let dark = cx.theme().is_dark();
            self.state
                .update(cx, |state, cx| state.set_web_view(Some(dark), cx));
        }
    }

    /// Pauses what tells of new mail, or takes it up again.
    fn toggle_do_not_disturb(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut notifications = self.state.read(cx).config().notifications.clone();
        notifications.do_not_disturb = !notifications.do_not_disturb;
        let notice = if notifications.do_not_disturb {
            QUIET_ON
        } else {
            QUIET_OFF
        };
        self.state.update(cx, |state, cx| {
            state.set_notifications(notifications, cx);
        });
        window.push_notification(notice.t(), cx);
    }

    /// Does the next step of an update: looks for one, installs it, starts again on it. An
    /// update Rustlook cannot install is left to the user, on the page of the release.
    fn update_rustlook(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(updates) = self.state.read(cx).updates().cloned() else {
            window.push_notification(t(Text::UpdatesNotHere), cx);
            return;
        };
        match updates.read(cx).status().clone() {
            Status::Available(offer) if offer.file.is_some() => {
                updates.update(cx, |updates, cx| updates.install(cx));
            }
            Status::Available(offer)
            | Status::Failed {
                offer: Some(offer), ..
            } => cx.open_url(&offer.page),
            Status::Installed(_) if self.compose.is_some() => {
                window.push_notification(t(Text::UpdateCloseMessage), cx);
            }
            Status::Installed(_) => updates.update(cx, |updates, cx| updates.restart(cx)),
            Status::Unknown | Status::UpToDate | Status::Failed { offer: None, .. } => {
                updates.update(cx, |updates, cx| updates.check(cx));
            }
            Status::Checking | Status::Downloading { .. } | Status::Installing(_) => {}
        }
    }

    /// What the button of an update says, and whether it does something now.
    fn update_label(status: &Status) -> Option<(String, bool)> {
        Some(match status {
            Status::Available(offer) => {
                let verb = if offer.file.is_some() {
                    Text::UpdateTo
                } else {
                    Text::UpdateDownload
                };
                (format!("{} {}", t(verb), offer.name()), true)
            }
            Status::Downloading { offer, percent } => {
                let text = t(Text::UpdateDownloading);
                (format!("{text} {} ({percent} %)", offer.name()), false)
            }
            Status::Installing(offer) => (
                format!("{} {}…", t(Text::UpdateInstalling), offer.name()),
                false,
            ),
            Status::Installed(_) => (t(Text::UpdateRestart).to_owned(), true),
            Status::Failed {
                offer: Some(offer), ..
            } => (
                format!("{} {}", t(Text::UpdateDownload), offer.name()),
                true,
            ),
            Status::Unknown
            | Status::Checking
            | Status::UpToDate
            | Status::Failed { offer: None, .. } => return None,
        })
    }

    /// The text of the notification of an update: what happened, then the build or the reason on
    /// a line of its own. The notification is narrow and shares its width with the button.
    fn update_notice(status: &Status) -> Notification {
        let (title, message) = match status {
            Status::Available(offer) => (Text::UpdateNoticeAvailable, offer.name().to_owned()),
            Status::Installed(offer) => (Text::UpdateNoticeInstalled, offer.name().to_owned()),
            Status::Failed {
                reason,
                offer: Some(_),
            } => (Text::UpdateFailed, reason.to_string()),
            Status::Failed {
                reason,
                offer: None,
            } => (Text::UpdateCheckFailed, reason.to_string()),
            Status::Unknown
            | Status::Checking
            | Status::UpToDate
            | Status::Downloading { .. }
            | Status::Installing(_) => {
                return Notification::info(crate::settings::update_status(status));
            }
        };
        Notification::info(message).title(t(title))
    }

    /// The button of that notification: only the verb, the text next to it names the build.
    fn update_notice_button(status: &Status) -> Option<&'static str> {
        match status {
            Status::Available(offer) if offer.file.is_some() => Some(t(Text::UpdateNoticeInstall)),
            Status::Available(_) | Status::Failed { offer: Some(_), .. } => {
                Some(t(Text::UpdateDownload))
            }
            Status::Installed(_) => Some(t(Text::UpdateNoticeRestart)),
            Status::Unknown
            | Status::Checking
            | Status::UpToDate
            | Status::Downloading { .. }
            | Status::Installing(_)
            | Status::Failed { offer: None, .. } => None,
        }
    }

    /// Tells where the update stands, with the button of its next step.
    fn tell_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        /// One notification at a time: the next step replaces the one before.
        struct UpdateNotice;
        let updates = self.state.read(cx).updates().cloned();
        let Some(status) = updates
            .and_then(|updates| updates.update(cx, |updates, _| updates.take_announcement()))
        else {
            return;
        };
        // Over the folders: the web view of the reading pane would cover it on the right.
        let notice = Self::update_notice(&status)
            .id::<UpdateNotice>()
            .placement(Anchor::BottomLeft);
        let notice = match Self::update_notice_button(&status) {
            Some(label) => {
                let workspace = cx.entity().downgrade();
                notice.action(move |_, _, cx| {
                    let workspace = workspace.clone();
                    Button::new("update-notice")
                        .primary()
                        .xsmall()
                        .label(label)
                        .on_click(cx.listener(move |notice, _, window, cx| {
                            notice.dismiss(window, cx);
                            _ = workspace.update(cx, |workspace, cx| {
                                workspace.update_rustlook(window, cx);
                            });
                        }))
                })
            }
            _ => notice,
        };
        window.push_notification(notice, cx);
    }

    /// The compose pane, when a message is being written.
    pub fn compose(&self) -> Option<&Entity<ComposeView>> {
        self.compose.as_ref()
    }

    /// Starts a new message, a reply or a forward in the compose pane.
    fn write(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.compose.is_some() {
            // One message at a time: the one being written keeps the pane.
            return;
        }
        let draft = if command == "compose" {
            Some(Draft::new())
        } else {
            let state = self.state.read(cx);
            let Quote { labels, date } = state
                .opened
                .as_ref()
                .map(|opened| quote(&opened.message))
                .unwrap_or_default();
            match command {
                "reply" => state.reply_draft(false, &labels, &date),
                "reply_all" => state.reply_draft(true, &labels, &date),
                _ => state.forward_draft(&labels, &date),
            }
        };
        match draft {
            Some(draft) => self.open_compose(draft, window, cx),
            None => window.push_notification(t(Text::OpenAMessageFirst), cx),
        }
    }

    /// Starts a new message to `person`, with the same limits as any other new message.
    pub(crate) fn write_to(
        &mut self,
        person: Recipient,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.state.read(cx).may(WriteKind::Drafts) {
            window.push_notification(t(Text::ReadOnlyNotice), cx);
            return;
        }
        if self.compose.is_some() {
            return;
        }
        let draft = Draft {
            to: vec![person],
            ..Draft::new()
        };
        self.open_compose(draft, window, cx);
    }

    /// Opens the reply an agent has written, once nothing else is being written.
    pub(crate) fn open_agent_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.compose.is_some() {
            window.push_notification(t(Text::UpdateCloseMessage), cx);
            return;
        }
        let draft = self
            .state
            .update(cx, |state, cx| state.take_agent_reply(cx));
        if let Some(draft) = draft {
            self.open_compose(draft, window, cx);
        }
    }

    /// Opens a message of the Drafts folder in the compose pane.
    pub(crate) fn edit_draft(
        &mut self,
        message_id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.compose.is_some() {
            return;
        }
        let opening = self
            .state
            .update(cx, |state, cx| state.open_draft(message_id, cx));
        cx.spawn_in(window, async move |this, cx| {
            let outcome = opening.await;
            _ = this.update_in(cx, |this, window, cx| match outcome {
                Ok(draft) if this.compose.is_none() => this.open_compose(draft, window, cx),
                Ok(_) => {}
                Err(reason) => window.push_notification(reason, cx),
            });
        })
        .detach();
    }

    fn open_compose(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.clone();
        let compose = cx.new(|cx| ComposeView::new(state, draft, window, cx));
        self._compose_subscription = Some(cx.subscribe_in(
            &compose,
            window,
            |this, _, event: &ComposeEvent, window, cx| {
                let next = this.after_compose.take();
                if *event == ComposeEvent::Kept {
                    return;
                }
                this.compose = None;
                this._compose_subscription = None;
                match next {
                    Some(AfterCompose::CloseWindow) => return window.remove_window(),
                    Some(AfterCompose::ShowMailbox(state)) => {
                        this.show_mailbox(&state, window, cx);
                    }
                    Some(AfterCompose::Reveal(state, place)) => {
                        this.reveal(&state, place, window, cx);
                    }
                    Some(AfterCompose::AddMailbox) => this.add_mailbox(window, cx),
                    None => {}
                }
                if *event == ComposeEvent::Sent {
                    window.push_notification(t(Text::MessageSent), cx);
                }
                this.focus_list(window, cx);
                cx.notify();
            },
        ));
        self.compose = Some(compose);
        self.leave_calendar(cx);
        cx.notify();
    }

    fn go_to(&mut self, kind: FolderKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_open {
            self.close_search(window, cx);
        }
        self.state
            .update(cx, |state, cx| state.open_folder_of_kind(kind, cx));
        self.focus_list(window, cx);
    }

    /// Runs what the user picked in the palette.
    pub fn run_entry(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(entry, Entry::Run(_)) {
            self.leave_calendar(cx);
        }
        match entry {
            Entry::Run(command) => self.perform(command, window, cx),
            Entry::OpenFolder(id) => {
                if self.search_open {
                    self.close_search(window, cx);
                }
                self.state.update(cx, |state, cx| state.open_folder(id, cx));
                self.focus_list(window, cx);
            }
            Entry::OpenAttachment(id) => self.open_attachment(id, window, cx),
            Entry::ShowMailbox(index) => {
                let state = self.mailboxes.read(cx).states().nth(index).cloned();
                if let Some(state) = state {
                    self.show_mailbox(&state, window, cx);
                }
            }
            Entry::MoveTo(id) => {
                self.state
                    .update(cx, |state, cx| state.move_selected(id, cx));
                self.focus_list(window, cx);
            }
            Entry::OpenMessage(id) => {
                self.state
                    .update(cx, |state, cx| state.select(Some(id), cx));
                self.focus_list(window, cx);
            }
        }
    }

    // -----------------------------------------------------------------------------------
    // Panes
    // -----------------------------------------------------------------------------------

    fn render_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let open = if state.search.is_some() {
            None
        } else {
            state.folder_id
        };
        let folders = state.folders.clone();
        let mailboxes = self.mailboxes.read(cx);
        let (several, can_add) = (mailboxes.several(), mailboxes.can_add());
        // One mailbox alone needs no list: only its owner is named.
        let account = state.account.clone().filter(|_| !several);
        let focused = self.folders_focus.is_focused(window);
        v_flex()
            .id("folders")
            .key_context(keymap::FOLDERS_CONTEXT)
            .track_focus(&self.folders_focus)
            .size_full()
            .overflow_y_scroll()
            .bg(cx.theme().sidebar)
            .p_2()
            .gap_0p5()
            .child(self.render_tabs(cx))
            .when(several, |sidebar| sidebar.child(self.render_mailboxes(cx)))
            .when_some(account, |sidebar, account| {
                sidebar.child(
                    v_flex()
                        .px_2()
                        .pb_2()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(account.display_name),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(account.address),
                        ),
                )
            })
            .children(folders.iter().map(|folder| {
                let id = folder.id;
                let active = open == Some(id);
                let depth = folder_depth(folder, &folders);
                h_flex()
                    .id(("folder", id as u64))
                    .w_full()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .pl(px(8. + 16. * depth as f32))
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .text_sm()
                    .cursor_pointer()
                    .when(active, |row| {
                        row.bg(cx.theme().sidebar_accent)
                            .text_color(cx.theme().sidebar_accent_foreground)
                    })
                    // The keyboard cursor of the pane is the open folder.
                    .when(active && focused, |row| row.border_color(cx.theme().ring))
                    .hover(|row| row.bg(cx.theme().sidebar_accent))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_entry(Entry::OpenFolder(id), window, cx);
                    }))
                    .child(Icon::new(folder_icon(folder.kind)).small())
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .when(folder.unread_count > 0, |name| {
                                name.font_weight(FontWeight::SEMIBOLD)
                            })
                            .child(folder_name(folder)),
                    )
                    .when(folder.unread_count > 0, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().link)
                                .child(folder.unread_count.to_string()),
                        )
                    })
            }))
            .when(can_add, |sidebar| {
                sidebar.child(
                    h_flex().pt_2().child(
                        Button::new("add-mailbox")
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(gpui_kit::assets::IconName::Plus))
                            .label(t(Text::AddMailbox))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.perform("add_mailbox", window, cx);
                            })),
                    ),
                )
            })
    }

    /// The mailboxes to choose from, above the folders of the one shown.
    fn render_mailboxes(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mailboxes = self.mailboxes.read(cx);
        let rows: Vec<(Entity<AppState>, Summary, bool)> = mailboxes
            .states()
            .map(|state| {
                (
                    state.clone(),
                    Summary::of(state.read(cx)),
                    mailboxes.can_remove(state),
                )
            })
            .collect();
        v_flex()
            .pb_2()
            .mb_2()
            .gap_0p5()
            .border_b_1()
            .border_color(cx.theme().border)
            .children(rows.into_iter().enumerate().map(|(index, row)| {
                let (state, summary, removable) = row;
                let active = state == self.state;
                let name = summary
                    .name
                    .unwrap_or_else(|| t(Text::SignInRequired).to_owned());
                h_flex()
                    .id(("mailbox", index))
                    .w_full()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(cx.theme().radius)
                    .cursor_pointer()
                    .when(active, |row| {
                        row.bg(cx.theme().sidebar_accent)
                            .text_color(cx.theme().sidebar_accent_foreground)
                    })
                    .hover(|row| row.bg(cx.theme().sidebar_accent))
                    .role(Role::Button)
                    .aria_label(format!("{name} {}", summary.address))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.show_mailbox(&state, window, cx);
                    }))
                    .child(
                        v_flex()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(
                                div()
                                    .text_sm()
                                    .text_ellipsis()
                                    .when(active, |name| name.font_weight(FontWeight::SEMIBOLD))
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_ellipsis()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(summary.address),
                            ),
                    )
                    .when(summary.signed_out, |row| {
                        row.child(
                            Icon::new(gpui_kit::assets::IconName::TriangleAlert)
                                .small()
                                .text_color(cx.theme().warning),
                        )
                    })
                    .when(summary.unread > 0, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().link)
                                .child(summary.unread.to_string()),
                        )
                    })
                    .when(active && removable, |row| {
                        row.child(
                            Button::new("remove-mailbox")
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(gpui_kit::assets::IconName::X))
                                .tooltip(t(Text::RemoveMailbox))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.perform("remove_mailbox", window, cx);
                                })),
                        )
                    })
                    .test_support()
            }))
    }

    /// The blue bar at the top of the window: the name of the app, the search, the account.
    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let owner = state
            .account
            .as_ref()
            .map(|account| account.display_name.clone());
        let owner_photo = state
            .account
            .as_ref()
            .and_then(|account| state.photo(&account.address));
        let on_bar = gpui_kit::white();
        TitleBar::new()
            // The button Rustlook draws itself on Linux goes the way of the others.
            .on_close_window(cx.listener(|this, _, window, cx| {
                if this.may_close(cx) {
                    window.remove_window();
                }
            }))
            .bg(cx.theme().title_bar)
            .border_color(cx.theme().title_bar_border)
            .child(
                h_flex()
                    .w_full()
                    .h_full()
                    .gap_3()
                    .pr_3()
                    .child(
                        h_flex()
                            .flex_none()
                            .w(px(150.))
                            .gap_1p5()
                            .child(gpui_kit::img(crate::logo::mark()).size(px(20.)).flex_none())
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(on_bar)
                                    .child(rustlook_core::APP_NAME),
                            ),
                    )
                    .child(
                        h_flex().flex_1().justify_center().child(
                            div()
                                .w(px(560.))
                                .rounded(cx.theme().radius)
                                .bg(cx.theme().background)
                                .child(
                                    Input::new(&self.search_input)
                                        .xsmall()
                                        .appearance(false)
                                        .cleanable(true)
                                        .prefix(
                                            Icon::new(gpui_kit::assets::IconName::Search)
                                                .xsmall()
                                                .text_color(cx.theme().link),
                                        ),
                                ),
                        ),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .w(px(150.))
                            .gap_2()
                            .justify_end()
                            .child(
                                Button::new("open-settings")
                                    .ghost()
                                    .xsmall()
                                    .icon(
                                        Icon::new(gpui_kit::assets::IconName::Settings)
                                            .text_color(on_bar),
                                    )
                                    .tooltip(t(Text::Settings))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.perform("settings", window, cx);
                                    })),
                            )
                            .when_some(owner, |slot, owner| {
                                slot.child(
                                    Avatar::new()
                                        .name(owner)
                                        .when_some(owner_photo, |avatar, photo| avatar.src(photo))
                                        .xsmall(),
                                )
                            }),
                    ),
            )
    }

    /// The bar of the commands used most, as in Outlook: one click away, and each says its
    /// key in its tooltip.
    fn render_commands(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::assets::IconName;
        let state = self.state.read(cx);
        let selected = state.selected.is_some();
        let opened = state.opened.is_some();
        let composing = self.compose.is_some();
        let button = |id: &'static str,
                      icon: IconName,
                      label: Text,
                      command: &'static str,
                      enabled: bool,
                      cx: &mut Context<Self>| {
            Button::new(id)
                .ghost()
                .small()
                .icon(Icon::new(icon).text_color(cx.theme().link))
                .label(t(label))
                .disabled(!enabled)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.perform(command, window, cx);
                }))
        };
        let separator = |cx: &mut Context<Self>| {
            div()
                .flex_none()
                .w(px(1.))
                .h(px(20.))
                .mx_1()
                .bg(cx.theme().border)
        };
        h_flex()
            .flex_none()
            .h(px(44.))
            .px_3()
            .gap_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(
                Button::new("new-mail")
                    .primary()
                    .small()
                    .icon(Icon::new(IconName::SquarePen))
                    .label(t(Text::NewMail))
                    .disabled(composing)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.perform("compose", window, cx);
                    })),
            )
            .child(separator(cx))
            .child(button(
                "cmd-delete",
                IconName::Trash,
                Text::Delete,
                "delete",
                selected,
                cx,
            ))
            .child(button(
                "cmd-archive",
                IconName::Archive,
                Text::ArchiveShort,
                "archive",
                selected,
                cx,
            ))
            .child(button(
                "cmd-move",
                IconName::FolderInput,
                Text::MoveTo,
                "move",
                selected,
                cx,
            ))
            .child(separator(cx))
            .child(button(
                "cmd-reply",
                IconName::Reply,
                Text::Reply,
                "reply",
                opened,
                cx,
            ))
            .child(button(
                "cmd-reply-all",
                IconName::ReplyAll,
                Text::ReplyAll,
                "reply_all",
                opened,
                cx,
            ))
            .child(button(
                "cmd-forward",
                IconName::Forward,
                Text::Forward,
                "forward",
                opened,
                cx,
            ))
            .child(separator(cx))
            .child(button(
                "cmd-read",
                IconName::MailOpen,
                Text::ReadUnread,
                "toggle_read",
                selected,
                cx,
            ))
            .child(button(
                "cmd-flag",
                IconName::Flag,
                Text::Flag,
                "toggle_flag",
                selected,
                cx,
            ))
            .child(div().flex_1())
            .child(button(
                "cmd-sync",
                IconName::RefreshCw,
                Text::Sync,
                "refresh",
                true,
                cx,
            ))
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let title: SharedString = match (&state.search, state.folder()) {
            (Some(search), _) => {
                let unit = if search.hits.len() == 1 {
                    Text::OneResult
                } else {
                    Text::Results
                };
                let server = match &search.server {
                    ServerSearch::NotAsked | ServerSearch::Done(0) => String::new(),
                    ServerSearch::Running => format!(" · {}", t(Text::SearchingServer)),
                    ServerSearch::Done(added) => format!(" · +{added} {}", t(Text::FromServer)),
                    ServerSearch::Failed(_) => format!(" · {}", t(Text::ServerSearchFailed)),
                };
                format!("{} {}{server}", search.hits.len(), t(unit)).into()
            }
            (None, Some(folder)) => folder_name(folder),
            (None, None) => "".into(),
        };
        let searching = state.search.is_some();
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .flex_none()
                    .h(px(44.))
                    .px_4()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .when(!searching, |title| {
                                title.text_base().font_weight(FontWeight::SEMIBOLD)
                            })
                            .when(searching, |title| {
                                title.text_sm().text_color(cx.theme().muted_foreground)
                            })
                            .child(title),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    // Enter in the list is Rustlook's "open": the first message when none
                    // is selected, then on to the reading pane.
                    .capture_action(cx.listener(|this, _: &Confirm, window, cx| {
                        this.perform("open", window, cx);
                        cx.stop_propagation();
                    }))
                    .child(List::new(&self.list)),
            )
    }

    fn render_reader(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let state = self.state.read(cx);
        let Some(opened) = state.opened.clone() else {
            return div()
                .id("reader-empty")
                .key_context(keymap::READER_CONTEXT)
                .track_focus(&self.reader_focus)
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(t(Text::SelectAMessage))
                .into_any_element();
        };
        self.render_opened(opened, cx).into_any_element()
    }

    /// A line of recipients under the sender. Each name opens the card of its person; past
    /// [`PEOPLE_SHOWN`], a last entry brings the others.
    fn render_people(
        &self,
        id: &'static str,
        title: Text,
        message_id: i64,
        people: &[Recipient],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shown = if self.all_people_of == Some(message_id) {
            people.len()
        } else {
            people.len().min(PEOPLE_SHOWN)
        };
        let hidden = people.len() - shown;
        h_flex()
            .id(id)
            .w_full()
            .flex_wrap()
            .gap_x_1()
            // Hundreds of recipients leave room for the message.
            .max_h(px(120.))
            .overflow_y_scroll()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(div().flex_none().child(format!("{} :", t(title))))
            .children(people[..shown].iter().enumerate().map(|(index, person)| {
                h_flex()
                    .max_w_full()
                    .child(person_name((id, index), person, cx))
                    .when(index + 1 < people.len(), |entry| {
                        entry.child(div().flex_none().child(","))
                    })
            }))
            .when(hidden > 0, |line| {
                line.child(
                    div()
                        .id((id, people.len()))
                        .flex_none()
                        .cursor_pointer()
                        .text_color(cx.theme().link)
                        .hover(|more| more.underline())
                        .role(Role::Button)
                        .aria_label(format!("+{hidden} {}", t(Text::MorePeople)))
                        .child(format!("+{hidden} {}", t(Text::MorePeople)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.all_people_of = Some(message_id);
                            cx.notify();
                        }))
                        .test_support(),
                )
            })
    }

    fn render_opened(&self, opened: Opened, cx: &mut Context<Self>) -> impl IntoElement {
        let message = &opened.message;
        let agents = self.state.read(cx).has_agents();
        let zone = TimeZone::system();
        let muted = cx.theme().muted_foreground;
        let subject = if message.subject.trim().is_empty() {
            t(Text::NoSubject).to_owned()
        } else {
            message.subject.clone()
        };
        let body = match &opened.body {
            Body::Loading => div()
                .text_sm()
                .text_color(muted)
                .child(t(Text::Loading))
                .into_any_element(),
            Body::Failed(reason) => {
                v_flex()
                    .gap_2()
                    .child(Label::new(t(Text::BodyUnavailable)))
                    .child(div().text_xs().text_color(muted).child(reason.clone()))
                    .child(Button::new("retry").small().label(t(Text::Retry)).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.state.update(cx, |state, cx| state.retry_body(cx));
                        }),
                    ))
                    .into_any_element()
            }
            Body::Ready { html, .. } => TextView::html(("body", message.id as u64), html.clone())
                .selectable(true)
                // A link says where it really goes before it is followed.
                .link_tooltip(|url, window, cx| {
                    let target = url.clone();
                    Tooltip::element(move |_, _| div().max_w(px(520.)).child(target.clone()))
                        .build(window, cx)
                })
                .on_link_click(|url, _, _, cx| cx.open_url(url))
                .into_any_element(),
        };
        let blocked = match &opened.body {
            Body::Ready { blocked_images, .. } => *blocked_images,
            _ => 0,
        };
        // Where there is a web view, it draws the message over the place of the body. The
        // native body stays underneath: it shows while a dialog covers the window, which a
        // native view would otherwise sit on top of.
        let web = match (&self.mail_view, &opened.body) {
            (
                Some(view),
                Body::Ready {
                    page: Some(page), ..
                },
            ) => {
                view.borrow_mut().show(page);
                Some(view.clone())
            }
            _ => None,
        };
        self.web_shown.set(web.is_some());
        // The other messages of the conversation in this folder, to step through.
        let thread: Vec<(i64, String, bool)> = {
            let state = self.state.read(cx);
            let now = now_millis();
            state
                .conversation_of(message.id)
                .into_iter()
                .map(|other| {
                    let label = format!(
                        "{} · {}",
                        other.sender.label(),
                        dates::short(other.received_at, now, &zone, language())
                    );
                    (other.id, label, other.id == message.id)
                })
                .collect()
        };
        use gpui_kit::assets::IconName;
        let action = |id: &'static str,
                      icon: IconName,
                      tip: Text,
                      command: &'static str,
                      cx: &mut Context<Self>| {
            Button::new(id)
                .ghost()
                .small()
                .icon(Icon::new(icon))
                .tooltip(t(tip))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.perform(command, window, cx);
                }))
        };
        let sender_name = message.sender.label().to_owned();
        let sender_photo = self.state.read(cx).photo(&message.sender.address);
        let files: Vec<_> = opened
            .attachments
            .iter()
            .filter(|file| !file.is_inline)
            .cloned()
            .collect();
        v_flex()
            .size_full()
            .bg(cx.theme().muted)
            // The subject stands above the message, as the title of the pane.
            .child(
                div()
                    .flex_none()
                    .px_5()
                    .pt_4()
                    .pb_3()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(subject),
            )
            .when(thread.len() > 1, |reader| {
                reader.child(
                    h_flex()
                        .id("conversation")
                        .flex_none()
                        .px_5()
                        .pb_2()
                        .gap_2()
                        .overflow_x_scroll()
                        .text_xs()
                        .child(div().flex_none().text_color(muted).child(format!(
                            "{} {}",
                            thread.len(),
                            t(Text::InConversation)
                        )))
                        .children(thread.iter().map(|(id, label, current)| {
                            let id = *id;
                            div()
                                .id(("thread", id as u64))
                                .flex_none()
                                .px_2()
                                .py_0p5()
                                .rounded(cx.theme().radius)
                                .border_1()
                                .border_color(cx.theme().border)
                                .bg(cx.theme().background)
                                .cursor_pointer()
                                .when(*current, |chip| {
                                    chip.border_color(cx.theme().link)
                                        .text_color(cx.theme().link)
                                })
                                .hover(|chip| chip.bg(cx.theme().accent))
                                .child(label.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.state
                                        .update(cx, |state, cx| state.open_in_conversation(id, cx));
                                }))
                        })),
                )
            })
            // The message itself is a card, as in Outlook.
            .child(
                v_flex()
                    .flex_1()
                    .overflow_hidden()
                    .mx_4()
                    .mb_4()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .child(
                        h_flex()
                            .flex_none()
                            .items_start()
                            .gap_3()
                            .p_4()
                            .child(
                                div().flex_none().child(
                                    Avatar::new()
                                        .name(sender_name.clone())
                                        .when_some(sender_photo, |avatar, photo| avatar.src(photo)),
                                ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .overflow_hidden()
                                    .gap_0p5()
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(person_name(
                                                        "sender",
                                                        &message.sender,
                                                        cx,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(muted)
                                                    .child(message.sender.address.clone()),
                                            ),
                                    )
                                    .when(!message.to.is_empty(), |header| {
                                        header.child(self.render_people(
                                            "to",
                                            Text::To,
                                            message.id,
                                            &message.to,
                                            cx,
                                        ))
                                    })
                                    .when(!message.cc.is_empty(), |header| {
                                        header.child(self.render_people(
                                            "cc",
                                            Text::Cc,
                                            message.id,
                                            &message.cc,
                                            cx,
                                        ))
                                    }),
                            )
                            .child(
                                v_flex()
                                    .flex_none()
                                    .items_end()
                                    .gap_1()
                                    .child(
                                        h_flex()
                                            .gap_0p5()
                                            .child(action(
                                                "read-reply",
                                                IconName::Reply,
                                                Text::Reply,
                                                "reply",
                                                cx,
                                            ))
                                            .child(action(
                                                "read-reply-all",
                                                IconName::ReplyAll,
                                                Text::ReplyAll,
                                                "reply_all",
                                                cx,
                                            ))
                                            .child(action(
                                                "read-forward",
                                                IconName::Forward,
                                                Text::Forward,
                                                "forward",
                                                cx,
                                            ))
                                            .when(agents, |bar| {
                                                bar.child(action(
                                                    "read-agent",
                                                    IconName::Bot,
                                                    Text::ReplyWithAgent,
                                                    "reply_with_agent",
                                                    cx,
                                                ))
                                            })
                                            .child(action(
                                                "open-in-outlook",
                                                IconName::ExternalLink,
                                                Text::OpenInOutlook,
                                                "open_in_outlook",
                                                cx,
                                            )),
                                    )
                                    .child(div().text_xs().text_color(muted).child(dates::long(
                                        message.received_at,
                                        &zone,
                                        language(),
                                    ))),
                            ),
                    )
                    .when(!files.is_empty(), |card| {
                        card.child(
                            h_flex()
                                .flex_none()
                                .px_4()
                                .pb_3()
                                .gap_2()
                                .flex_wrap()
                                .children(files.iter().map(|file| {
                                    let id = file.id;
                                    h_flex()
                                        .id(("attachment", id as u64))
                                        .gap_2()
                                        .px_3()
                                        .py_1p5()
                                        .rounded(cx.theme().radius)
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .bg(cx.theme().muted)
                                        .text_xs()
                                        .cursor_pointer()
                                        .hover(|chip| chip.bg(cx.theme().accent))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_attachment(id, window, cx);
                                        }))
                                        .child(
                                            Icon::new(IconName::Paperclip)
                                                .small()
                                                .text_color(cx.theme().link),
                                        )
                                        .child(
                                            v_flex()
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .child(file.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(muted)
                                                        .child(format_size(file.size)),
                                                ),
                                        )
                                })),
                        )
                    })
                    .children(self.render_meeting(&opened, cx))
                    .when(blocked > 0, |card| {
                        card.child(
                            h_flex()
                                .flex_none()
                                .mx_4()
                                .mb_2()
                                .px_3()
                                .py_1()
                                .gap_3()
                                .rounded(cx.theme().radius)
                                .bg(cx.theme().muted)
                                .text_xs()
                                .child(div().flex_1().child(t(Text::RemoteImagesBlocked)))
                                .child(
                                    Button::new("show-images")
                                        .xsmall()
                                        .label(t(Text::ShowImages))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.state
                                                .update(cx, |state, cx| state.show_images(cx));
                                        })),
                                )
                                .child(
                                    Button::new("trust-sender")
                                        .ghost()
                                        .xsmall()
                                        .label(t(Text::AlwaysShowFrom))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.state
                                                .update(cx, |state, cx| state.trust_sender(cx));
                                        })),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("reader")
                            .key_context(keymap::READER_CONTEXT)
                            .track_focus(&self.reader_focus)
                            .track_scroll(&self.reader_scroll)
                            .relative()
                            .flex_1()
                            .overflow_y_scroll()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .px_5()
                            .py_4()
                            .child(body)
                            .when_some(web, |reader, view| {
                                reader.child(
                                    canvas(
                                        move |bounds, window, cx| {
                                            let covered = window.has_active_dialog(cx);
                                            view.borrow_mut().place((!covered).then_some(bounds));
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                            }),
                    ),
            )
    }

    /// Whether there is no mailbox to show yet.
    pub(crate) fn is_welcoming(&self, cx: &App) -> bool {
        self.welcome(cx).is_some()
    }

    /// What to show in place of the panes while there is no mailbox to show yet.
    fn welcome(&self, cx: &App) -> Option<Welcome> {
        let state = self.state.read(cx);
        if state.account.is_some() || !state.has_session() {
            return None;
        }
        match state.activity {
            Activity::SignInRequired | Activity::OtherMailbox(_) => Some(Welcome::SignIn),
            Activity::SigningIn => Some(Welcome::SigningIn),
            Activity::Syncing => Some(Welcome::Connecting),
            _ => None,
        }
    }

    fn render_welcome(&self, welcome: Welcome, cx: &mut Context<Self>) -> impl IntoElement {
        // A mailbox that is being added can be given up: the others are one click away.
        let can_give_up = self.mailboxes.read(cx).can_remove(&self.state);
        let panel = v_flex()
            .items_center()
            .gap_3()
            .max_w(px(460.))
            .child(gpui_kit::img(crate::logo::tile()).size(px(96.)).mb_2());
        let panel = match welcome {
            Welcome::Connecting => panel.child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(t(Text::Connecting)),
            ),
            Welcome::SignIn | Welcome::SigningIn => panel
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t(Text::SignInTitle)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_center()
                        .text_color(cx.theme().muted_foreground)
                        .child(t(Text::SignInHelp)),
                )
                .child(if welcome == Welcome::SignIn {
                    Button::new("welcome-sign-in")
                        .primary()
                        .label(t(Text::SignIn))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.update(cx, |state, cx| state.sign_in(cx));
                        }))
                        .into_any_element()
                } else {
                    div()
                        .text_sm()
                        .text_color(cx.theme().warning)
                        .child(t(Text::SigningIn))
                        .into_any_element()
                }),
        };
        let panel = panel.when(can_give_up, |panel| {
            panel.child(
                Button::new("give-up-mailbox")
                    .ghost()
                    .label(t(Text::Cancel))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.perform("remove_mailbox", window, cx);
                    })),
            )
        });
        div()
            .id("welcome")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(panel)
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let next_event = self.render_next_event(cx);
        let state = self.state.read(cx);
        let (text, color) = match &state.activity {
            Activity::Idle => (t(Text::Synced).to_owned(), cx.theme().muted_foreground),
            Activity::Syncing => (t(Text::Syncing).to_owned(), cx.theme().muted_foreground),
            Activity::Offline => (t(Text::Offline).to_owned(), cx.theme().warning),
            Activity::SignInRequired => (t(Text::SignInRequired).to_owned(), cx.theme().warning),
            Activity::SigningIn => (t(Text::SigningIn).to_owned(), cx.theme().warning),
            Activity::OtherMailbox(address) => (
                format!("{} {address}", OTHER_MAILBOX.t()),
                cx.theme().warning,
            ),
            Activity::Failed(reason) => (
                format!("{}: {reason}", t(Text::SyncFailed)),
                cx.theme().danger,
            ),
        };
        let unread = state
            .folder_of_kind(FolderKind::Inbox)
            .map_or(0, |inbox| inbox.unread_count);
        let pending = state.pending_actions;
        let failed = state.failed_actions.first().cloned();
        let demo = state.demo;
        let read_only = state.is_read_only();
        let update = state
            .updates()
            .and_then(|updates| Self::update_label(updates.read(cx).status()));
        let agent_reply = state.agent_reply().map(|reply| match reply {
            AgentReply::Writing { agent, .. } => h_flex()
                .gap_1()
                .child(format!("{} {}", agent.name(), agent::WRITING.t()))
                .child(
                    Button::new("status-agent-stop")
                        .ghost()
                        .xsmall()
                        .label(agent::STOP.t())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.update(cx, |state, cx| state.stop_agent(cx));
                        })),
                )
                .into_any_element(),
            AgentReply::Written { agent, .. } => Button::new("status-agent-open")
                .primary()
                .xsmall()
                .label(format!("{} {}", agent::OPEN_REPLY.t(), agent.name()))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_agent_reply(window, cx);
                }))
                .into_any_element(),
        });
        // The welcome screen has its own button.
        let can_sign_in = state.can_sign_in() && state.account.is_some();
        StatusBar::new()
            .left(
                h_flex()
                    .gap_3()
                    .text_xs()
                    .when(demo, |bar| {
                        bar.child(div().text_color(cx.theme().primary).child(t(Text::Demo)))
                    })
                    .when(read_only, |bar| {
                        bar.child(
                            div()
                                .text_color(cx.theme().muted_foreground)
                                .child(t(Text::ReadOnly)),
                        )
                    })
                    .child(div().text_color(color).child(text))
                    .when(can_sign_in, |bar| {
                        bar.child(
                            Button::new("status-sign-in")
                                .ghost()
                                .xsmall()
                                .label(t(Text::SignIn))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.update(cx, |state, cx| state.sign_in(cx));
                                })),
                        )
                    })
                    .children(agent_reply)
                    .when(pending > 0, |bar| {
                        bar.child(format!("{pending} {}", t(Text::PendingActions)))
                    })
                    .when_some(failed, |bar, entry| {
                        let id = entry.id;
                        bar.child(
                            h_flex()
                                .gap_1()
                                .text_color(cx.theme().danger)
                                .child(format!(
                                    "{}: {}",
                                    t(Text::ActionFailed),
                                    entry.last_error.unwrap_or_default()
                                ))
                                .child(
                                    Button::new("dismiss-failed")
                                        .ghost()
                                        .xsmall()
                                        .label(t(Text::Dismiss))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.state.update(cx, |state, cx| {
                                                state.dismiss_failed_action(id, cx)
                                            });
                                        })),
                                ),
                        )
                    }),
            )
            .right(
                h_flex()
                    .gap_3()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .when_some(update, |bar, (label, enabled)| {
                        bar.child(
                            Button::new("status-update")
                                .primary()
                                .xsmall()
                                .label(label)
                                .disabled(!enabled)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.perform("update", window, cx);
                                })),
                        )
                    })
                    .children(next_event)
                    .child(format!("{unread} {}", t(Text::Unread))),
            )
    }
}

const QUIET_ON: Pair = Pair(
    "Do not disturb is on: new mail makes no notification and no sound",
    "Ne pas déranger est activé : un nouveau message ne fait ni notification ni son",
);
const QUIET_OFF: Pair = Pair("Do not disturb is off", "Ne pas déranger est désactivé");
const REMOVE_TITLE: Pair = Pair("Remove this mailbox?", "Retirer cette boîte ?");
const REMOVE: Pair = Pair("Remove", "Retirer");
const REMOVE_HELP: Pair = Pair(
    "Its messages and its session are deleted from this computer. Nothing changes in Outlook, and you can add it again.",
    "Ses messages et sa session sont supprimés de cet ordinateur. Rien ne change dans Outlook, et vous pourrez l'ajouter de nouveau.",
);
const REMOVE_PENDING: Pair = Pair(
    "What you did and Outlook does not know yet is lost.",
    "Ce que vous avez fait et qu'Outlook ne sait pas encore est perdu.",
);
const MAILBOX_STAYS: Pair = Pair(
    "The first mailbox cannot be removed",
    "La première boîte ne peut pas être retirée",
);
const MAILBOX_NOT_ADDED: Pair = Pair(
    "The mailbox could not be added",
    "La boîte n'a pas pu être ajoutée",
);
const MAILBOX_NOT_REMOVED: Pair = Pair(
    "The mailbox could not be removed",
    "La boîte n'a pas pu être retirée",
);
const ALREADY_HERE: Pair = Pair(
    "This mailbox is already in Rustlook:",
    "Cette boîte est déjà dans Rustlook :",
);
const OTHER_MAILBOX: Pair = Pair(
    "Sign in as the owner of this mailbox, not as",
    "Connectez-vous avec le compte de cette boîte, pas avec",
);

/// How many recipients a line of the open message shows before the user asks for the others.
const PEOPLE_SHOWN: usize = 10;

/// The name of someone on the open message. A click opens their card.
fn person_name<I: Into<ElementId>>(
    id: I,
    person: &Recipient,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<I> {
    let opened = person.clone();
    div()
        .id(id)
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .cursor_pointer()
        .hover(|name| name.text_color(cx.theme().link).underline())
        .role(Role::Button)
        .aria_label(person.label().to_owned())
        .child(person.label().to_owned())
        .on_click(cx.listener(move |this, _, window, cx| {
            person::open(this, opened.clone(), window, cx);
        }))
        .test_support()
}

/// What the window shows before there is a mailbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Welcome {
    Connecting,
    SignIn,
    SigningIn,
}

/// How far to scroll the open message.
#[derive(Clone, Copy)]
enum Scroll {
    Lines(i32),
    Pages(i32),
    Top,
    Bottom,
}

fn format_size(bytes: i64) -> String {
    const KB: f64 = 1024.;
    let bytes = bytes.max(0) as f64;
    if bytes < KB {
        format!("{bytes:.0} B")
    } else if bytes < KB * KB {
        format!("{:.0} KB", bytes / KB)
    } else {
        format!("{:.1} MB", bytes / KB / KB)
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Routes actions of the keymap to [`Workspace::perform`].
macro_rules! route {
    ($element:expr, $cx:expr, $($action:ident => $command:literal),* $(,)?) => {
        $element$(.on_action($cx.listener(|this, _: &$action, window, cx| {
            this.perform($command, window, cx);
        })))*
    };
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.web_shown.set(false);
        let welcome = self.welcome(cx);
        if welcome.is_some() != self.welcome_shown {
            // The panes come and go with their focus: the keys must keep a place to land.
            self.welcome_shown = welcome.is_some();
            if self.welcome_shown {
                window.focus(&self.focus, cx);
            } else {
                self.focus_list(window, cx);
            }
        }
        let root = div()
            .id("workspace")
            .key_context(keymap::CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground);
        let root = route!(root, cx,
            NextMessage => "next",
            PreviousMessage => "previous",
            OpenMessage => "open",
            ArchiveMessage => "archive",
            DeleteMessage => "delete",
            ToggleRead => "toggle_read",
            ToggleFlag => "toggle_flag",
            MoveToFolder => "move",
            Reply => "reply",
            ReplyAll => "reply_all",
            Forward => "forward",
            ReplyWithAgent => "reply_with_agent",
            Compose => "compose",
            Search => "search",
            GoToInbox => "go_inbox",
            GoToSent => "go_sent",
            GoToDrafts => "go_drafts",
            GoToCalendar => "go_calendar",
            CalendarToday => "calendar_today",
            CalendarPrevious => "calendar_previous",
            CalendarNext => "calendar_next",
            CalendarDay => "calendar_day",
            CalendarWorkWeek => "calendar_work_week",
            CalendarWeek => "calendar_week",
            NextMailbox => "next_mailbox",
            AddMailbox => "add_mailbox",
            RemoveMailbox => "remove_mailbox",
            CommandPalette => "palette",
            Refresh => "refresh",
            SignIn => "sign_in",
            SendMessage => "send",
            AttachFiles => "attach",
            RemoveAttachment => "remove_attachment",
            DiscardDraft => "discard_draft",
            FocusFolders => "focus_folders",
            FocusMessages => "focus_messages",
            FocusReader => "focus_reader",
            ShowImages => "show_images",
            TrustSender => "trust_sender",
            ToggleConversations => "toggle_conversations",
            OlderInConversation => "older_in_conversation",
            NewerInConversation => "newer_in_conversation",
            OpenAttachment => "open_attachment",
            OpenInOutlook => "open_in_outlook",
            AcceptMeeting => "accept_meeting",
            TentativeMeeting => "tentative_meeting",
            DeclineMeeting => "decline_meeting",
            FollowMeeting => "follow_meeting",
            ProposeTime => "propose_time",
            RemoveMeeting => "remove_meeting",
            JoinMeeting => "join_meeting",
            ToggleTheme => "toggle_theme",
            ToggleDoNotDisturb => "do_not_disturb",
            UpdateRustlook => "update",
            OpenSettings => "settings",
            Quit => "quit",
        );
        let tree = root
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.calendar_shown() {
                    this.close_event(cx);
                    this.focus_list(window, cx);
                } else if let Some(compose) = this.compose.clone() {
                    compose.update(cx, |compose, cx| compose.close(cx));
                } else if this.answer.is_some() {
                    this.close_answer(window, cx);
                } else if this.search_open || this.state.read(cx).search.is_some() {
                    this.close_search(window, cx);
                } else {
                    this.focus_list(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ScrollDown, _, cx| {
                this.scroll_reader(Scroll::Lines(1), cx);
            }))
            .on_action(cx.listener(|this, _: &ScrollUp, _, cx| {
                this.scroll_reader(Scroll::Lines(-1), cx);
            }))
            .on_action(cx.listener(|this, _: &ScrollPageDown, _, cx| {
                this.scroll_reader(Scroll::Pages(1), cx);
            }))
            .on_action(cx.listener(|this, _: &ScrollPageUp, _, cx| {
                this.scroll_reader(Scroll::Pages(-1), cx);
            }))
            .on_action(cx.listener(|this, _: &ScrollToTop, _, cx| {
                this.scroll_reader(Scroll::Top, cx);
            }))
            .on_action(cx.listener(|this, _: &ScrollToBottom, _, cx| {
                this.scroll_reader(Scroll::Bottom, cx);
            }))
            .child(self.render_title_bar(cx))
            .when(welcome.is_none(), |root| {
                if self.calendar_shown() {
                    root.child(self.render_calendar_commands(cx))
                } else {
                    root.child(self.render_commands(cx))
                }
            })
            .child(match welcome {
                Some(welcome) => div()
                    .flex_1()
                    .overflow_hidden()
                    .child(self.render_welcome(welcome, cx)),
                None if self.calendar_shown() => div().flex_1().overflow_hidden().child(
                    h_resizable("calendar-panes")
                        .child(
                            resizable_panel()
                                .size(px(230.))
                                .size_range(px(160.)..px(420.))
                                .child(self.render_calendar_sidebar(cx)),
                        )
                        .child(self.render_calendar(cx).into_any_element()),
                ),
                None => div().flex_1().overflow_hidden().child(
                    h_resizable("panes")
                        .child(
                            resizable_panel()
                                .size(px(230.))
                                .size_range(px(160.)..px(420.))
                                .child(self.render_sidebar(window, cx)),
                        )
                        .child(
                            resizable_panel()
                                .size(px(380.))
                                .size_range(px(260.)..px(720.))
                                .child(self.render_list(cx)),
                        )
                        .child(match &self.compose {
                            Some(compose) => compose.clone().into_any_element(),
                            None => self.render_reader(cx),
                        }),
                ),
            })
            .child(self.render_status(cx));
        // No message for the web view in this frame: it leaves the screen.
        if !self.web_shown.get()
            && let Some(view) = &self.mail_view
        {
            view.borrow_mut().place(None);
        }
        tree
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_of_the_list_is_one_line_whatever_the_message_says() {
        assert_eq!(
            one_line("Bonjour,\r\n\r\nChers collaborateurs,\n\tvoici"),
            "Bonjour, Chers collaborateurs, voici"
        );
        assert_eq!(one_line("  Ho Ho Ho !  \n"), "Ho Ho Ho !");
        assert_eq!(one_line("RE:\u{a0}Plan"), "RE: Plan");
        assert_eq!(one_line(""), "");
    }
}

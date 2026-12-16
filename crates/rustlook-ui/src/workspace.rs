//! The main window: folders, message list and reading pane side by side, a status bar below.

use std::collections::HashMap;
use std::ops::Range;

use gpui_kit::base::actions::Confirm;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::list::{List, ListDelegate, ListEvent, ListItem, ListState};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::text::TextView;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IndexPath, Sizable as _, Theme, ThemeMode, WindowExt as _,
    button::Button, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, FontWeight, HighlightStyle,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, ScrollHandle,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText,
    Subscription, Window, div, point, px,
};
use jiff::tz::TimeZone;
use rustlook_core::attachments::opens_safely;
use rustlook_core::compose::{Draft, QuoteLabels};
use rustlook_core::html::find_matches;
use rustlook_core::source::WriteKind;
use rustlook_core::store::{Folder, FolderKind, Message};
use rustlook_core::store::{HIGHLIGHT_END, HIGHLIGHT_START};

use crate::compose::{ComposeEvent, ComposeView};
use crate::dates::{self, DateGroup};
use crate::i18n::{Text, language, t};
use crate::keymap::{self, *};
use crate::palette::{self, Entry, Mode};
use crate::state::{Activity, AppState, Body, Opened, ServerSearch, StateEvent};

const ROW_HEIGHT: f32 = 66.;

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
    /// How many messages the line stands for, when it stands for a conversation.
    count: usize,
}

fn now_millis() -> i64 {
    jiff::Timestamp::now().as_millisecond()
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
            format!("{}: {}", t(Text::To), names.join(", "))
        } else {
            message.sender.label().to_owned()
        };
        let subject = if message.subject.trim().is_empty() {
            t(Text::NoSubject).to_owned()
        } else {
            message.subject.clone()
        };
        // In search results, the line under the subject is the excerpt around the match.
        let preview = found
            .and_then(|found| found.excerpts.get(&message.id))
            .filter(|excerpt| !excerpt.is_empty())
            .cloned()
            .unwrap_or_else(|| message.preview.clone());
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
            // A conversation is unread as long as one of its messages is.
            unread: conversation.map_or(!message.is_read, |(_, unread)| unread),
            flagged: message.is_flagged,
            has_attachments: message.has_attachments,
            draft: message.is_draft,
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
    sections: Vec<(DateGroup, Vec<Row>)>,
    selected: Option<IndexPath>,
}

impl MessageListDelegate {
    fn set_messages(
        &mut self,
        messages: &[&Message],
        sent_folder: bool,
        found: Option<&Found<'_>>,
        conversations: &HashMap<i64, (usize, bool)>,
    ) {
        let now = now_millis();
        let zone = TimeZone::system();
        self.sections.clear();
        for message in messages {
            let group = dates::group(message.received_at, now, &zone);
            let conversation = conversations.get(&message.id).copied();
            let row = Row::new(message, sent_folder, now, &zone, found, conversation);
            match self.sections.last_mut() {
                Some((last, rows)) if *last == group => rows.push(row),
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
        let selected = Some(ix) == self.selected;
        let muted = cx.theme().muted_foreground;
        let weight = if row.unread {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        };
        let mark = cx.theme().warning.opacity(0.35);
        Some(
            ListItem::new(("message", row.id as u64))
                .selected(selected)
                .h(px(ROW_HEIGHT))
                .px_3()
                .py_1p5()
                .child(
                    v_flex()
                        .w_full()
                        .overflow_hidden()
                        .gap_0p5()
                        .child(
                            h_flex()
                                .w_full()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(8.))
                                        .h(px(8.))
                                        .flex_none()
                                        .rounded_full()
                                        .when(row.unread, |dot| dot.bg(cx.theme().primary)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_sm()
                                        .font_weight(weight)
                                        .child(marked(row.sender, &row.sender_marks, mark)),
                                )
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
                                .when(row.has_attachments, |line| {
                                    line.child(
                                        Icon::new(gpui_kit::assets::IconName::Paperclip).xsmall(),
                                    )
                                })
                                .when(row.flagged, |line| {
                                    line.child(
                                        Icon::new(gpui_kit::assets::IconName::Flag)
                                            .xsmall()
                                            .text_color(cx.theme().danger),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(row.date),
                                ),
                        )
                        .child(
                            h_flex()
                                .pl_4()
                                .gap_1()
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
                                    div()
                                        .flex_1()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_sm()
                                        .font_weight(weight)
                                        .child(marked(row.subject, &row.subject_marks, mark)),
                                ),
                        )
                        .child(
                            div()
                                .pl_4()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_xs()
                                .text_color(muted)
                                .child(marked(row.preview, &row.preview_marks, mark)),
                        ),
                ),
        )
    }

    fn render_section_header(
        &mut self,
        section: usize,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<impl IntoElement> {
        let (group, _) = self.sections.get(section)?;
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

pub struct Workspace {
    state: Entity<AppState>,
    list: Entity<ListState<MessageListDelegate>>,
    search_input: Entity<InputState>,
    search_open: bool,
    /// The message being written, shown in place of the reading pane.
    compose: Option<Entity<ComposeView>>,
    _compose_subscription: Option<Subscription>,
    /// The file of the attachment opened last.
    last_attachment: Option<std::path::PathBuf>,
    /// Whether the welcome screen is shown in place of the panes.
    welcome_shown: bool,
    focus: FocusHandle,
    folders_focus: FocusHandle,
    reader_focus: FocusHandle,
    reader_scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let delegate = MessageListDelegate {
            sections: Vec::new(),
            selected: None,
        };
        let list = cx.new(|cx| ListState::new(delegate, window, cx));
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t(Text::SearchMail)));
        let subscriptions = vec![
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.subscribe_in(&state, window, Self::on_state_event),
            cx.subscribe_in(&list, window, Self::on_list_event),
            cx.subscribe_in(&search_input, window, Self::on_search_event),
            // With the theme left to the system, light and dark follow it while the app runs.
            cx.observe_window_appearance(window, |this, window, cx| {
                let follows_system = this.state.read(cx).config().general.theme
                    == rustlook_core::config::Theme::System;
                if follows_system {
                    Theme::sync_system_appearance(Some(window), cx);
                }
            }),
        ];
        let mut workspace = Workspace {
            state,
            list,
            search_input,
            search_open: false,
            compose: None,
            _compose_subscription: None,
            last_attachment: None,
            welcome_shown: false,
            focus: cx.focus_handle(),
            folders_focus: cx.focus_handle(),
            reader_focus: cx.focus_handle(),
            reader_scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        workspace.refresh_list(window, cx);
        workspace.focus_list(window, cx);
        workspace
    }

    pub fn state(&self) -> &Entity<AppState> {
        &self.state
    }

    fn refresh_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let sent_folder = state.search.is_none()
            && state
                .folder()
                .is_some_and(|folder| matches!(folder.kind, FolderKind::Sent | FolderKind::Drafts));
        let selected = state.selected;
        let listed: Vec<Message> = state.listed().into_iter().cloned().collect();
        let terms = state.highlight_terms();
        let conversations: HashMap<i64, (usize, bool)> = listed
            .iter()
            .filter_map(|message| Some((message.id, state.conversation_summary(message.id)?)))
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
            list.delegate_mut().set_messages(
                &references,
                sent_folder,
                found.as_ref(),
                &conversations,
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
                        list.scroll_to_item(index, ScrollStrategy::Center, window, cx);
                    }
                });
                // A new message starts at its top.
                self.reader_scroll.set_offset(point(px(0.), px(0.)));
            }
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
                self.state
                    .update(cx, |state, cx| state.set_search(&text, cx));
            }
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

    fn focus_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let page = self.reader_scroll.bounds().size.height;
        let max = self.reader_scroll.max_offset().y;
        let offset = self.reader_scroll.offset();
        let line = px(40.);
        let y: Pixels = match amount {
            Scroll::Lines(lines) => offset.y - line * lines as f32,
            Scroll::Pages(pages) => offset.y - (page - line) * pages as f32,
            Scroll::Top => px(0.),
            Scroll::Bottom => -max,
        };
        self.reader_scroll
            .set_offset(point(offset.x, y.clamp(-max, px(0.))));
        cx.notify();
    }

    /// Runs a command by its name in the keymap. Keys and the palette both end here.
    pub fn perform(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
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
            "compose" | "reply" | "reply_all" | "forward"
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
            "refresh" => self.state.update(cx, |state, cx| state.sync(cx)),
            "search" => self.open_search(window, cx),
            "palette" => palette::open(self, Mode::Everything, window, cx),
            "focus_folders" => window.focus(&self.folders_focus, cx),
            "focus_messages" => self.focus_list(window, cx),
            "focus_reader" => window.focus(&self.reader_focus, cx),
            "open_in_outlook" => cx.open_url(rustlook_core::bridge::OWA_START_URL),
            "toggle_theme" => {
                let mode = if cx.theme().is_dark() {
                    ThemeMode::Light
                } else {
                    ThemeMode::Dark
                };
                Theme::change(mode, Some(window), cx);
            }
            "quit" => cx.quit(),
            "compose" | "reply" | "reply_all" | "forward" => self.write(command, window, cx),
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
            let labels = QuoteLabels {
                from: t(Text::From).into(),
                sent: t(Text::Sent).into(),
                to: t(Text::To).into(),
                cc: t(Text::Cc).into(),
                subject: t(Text::Subject).into(),
                forwarded: t(Text::ForwardedMessage).into(),
            };
            let state = self.state.read(cx);
            let date = state
                .opened
                .as_ref()
                .map(|opened| {
                    let message = &opened.message;
                    dates::long(
                        message.sent_at.or(message.received_at),
                        &TimeZone::system(),
                        language(),
                    )
                })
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

    /// Opens a message of the Drafts folder in the compose pane.
    fn edit_draft(&mut self, message_id: i64, window: &mut Window, cx: &mut Context<Self>) {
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
                this.compose = None;
                this._compose_subscription = None;
                if *event == ComposeEvent::Sent {
                    window.push_notification(t(Text::MessageSent), cx);
                }
                this.focus_list(window, cx);
                cx.notify();
            },
        ));
        self.compose = Some(compose);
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
        let account = state.account.clone();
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
                                .text_color(cx.theme().primary)
                                .child(folder.unread_count.to_string()),
                        )
                    })
            }))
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
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .flex_none()
                    .h(px(40.))
                    .px_3()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .when(self.search_open, |bar| {
                        bar.child(
                            Input::new(&self.search_input)
                                .small()
                                .cleanable(true)
                                .prefix(Icon::new(gpui_kit::assets::IconName::Search).small()),
                        )
                    })
                    .when(!self.search_open, |bar| {
                        bar.child(
                            div()
                                .flex_1()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title.clone()),
                        )
                        .child(
                            Button::new("search")
                                .ghost()
                                .small()
                                .icon(Icon::new(gpui_kit::assets::IconName::Search))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_search(window, cx);
                                })),
                        )
                    }),
            )
            .when(self.search_open && state.search.is_some(), |list| {
                list.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(title),
                )
            })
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

    fn render_opened(&self, opened: Opened, cx: &mut Context<Self>) -> impl IntoElement {
        let message = &opened.message;
        let zone = TimeZone::system();
        let muted = cx.theme().muted_foreground;
        let subject = if message.subject.trim().is_empty() {
            t(Text::NoSubject).to_owned()
        } else {
            message.subject.clone()
        };
        let people = |recipients: &[rustlook_core::store::Recipient]| {
            recipients
                .iter()
                .map(|recipient| recipient.label().to_owned())
                .collect::<Vec<_>>()
                .join(", ")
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
        v_flex()
            .size_full()
            .child(
                v_flex()
                    .flex_none()
                    .p_4()
                    .gap_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(subject),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(message.sender.label().to_owned()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(message.sender.address.clone()),
                            )
                            .child(div().flex_1())
                            .child(div().text_xs().text_color(muted).child(dates::long(
                                message.received_at,
                                &zone,
                                language(),
                            )))
                            .child(
                                Button::new("open-in-outlook")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(gpui_kit::assets::IconName::ExternalLink))
                                    .tooltip(t(Text::OpenInOutlook))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.perform("open_in_outlook", window, cx);
                                    })),
                            ),
                    )
                    .when(!message.to.is_empty(), |header| {
                        header.child(div().text_xs().text_color(muted).child(format!(
                            "{} : {}",
                            t(Text::To),
                            people(&message.to)
                        )))
                    })
                    .when(!message.cc.is_empty(), |header| {
                        header.child(div().text_xs().text_color(muted).child(format!(
                            "{} : {}",
                            t(Text::Cc),
                            people(&message.cc)
                        )))
                    })
                    .when(
                        opened.attachments.iter().any(|file| !file.is_inline),
                        |header| {
                            header.child(
                                h_flex().pt_1().gap_2().flex_wrap().children(
                                    opened
                                        .attachments
                                        .iter()
                                        .filter(|file| !file.is_inline)
                                        .map(|file| {
                                            let id = file.id;
                                            h_flex()
                                                .id(("attachment", id as u64))
                                                .gap_1()
                                                .px_2()
                                                .py_0p5()
                                                .rounded(cx.theme().radius)
                                                .border_1()
                                                .border_color(cx.theme().border)
                                                .text_xs()
                                                .cursor_pointer()
                                                .hover(|chip| chip.bg(cx.theme().accent))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.open_attachment(id, window, cx);
                                                    },
                                                ))
                                                .child(
                                                    Icon::new(
                                                        gpui_kit::assets::IconName::Paperclip,
                                                    )
                                                    .xsmall(),
                                                )
                                                .child(file.name.clone())
                                                .child(
                                                    div()
                                                        .text_color(muted)
                                                        .child(format_size(file.size)),
                                                )
                                        }),
                                ),
                            )
                        },
                    ),
            )
            .when(thread.len() > 1, |reader| {
                reader.child(
                    h_flex()
                        .id("conversation")
                        .flex_none()
                        .px_4()
                        .py_1()
                        .gap_2()
                        .overflow_x_scroll()
                        .border_b_1()
                        .border_color(cx.theme().border)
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
                                .cursor_pointer()
                                .when(*current, |chip| chip.bg(cx.theme().accent))
                                .hover(|chip| chip.bg(cx.theme().accent))
                                .child(label.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.state
                                        .update(cx, |state, cx| state.open_in_conversation(id, cx));
                                }))
                        })),
                )
            })
            .when(blocked > 0, |reader| {
                reader.child(
                    h_flex()
                        .flex_none()
                        .px_4()
                        .py_1()
                        .gap_3()
                        .bg(cx.theme().muted)
                        .text_xs()
                        .child(div().flex_1().child(t(Text::RemoteImagesBlocked)))
                        .child(
                            Button::new("show-images")
                                .xsmall()
                                .label(t(Text::ShowImages))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.update(cx, |state, cx| state.show_images(cx));
                                })),
                        )
                        .child(
                            Button::new("trust-sender")
                                .ghost()
                                .xsmall()
                                .label(t(Text::AlwaysShowFrom))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.update(cx, |state, cx| state.trust_sender(cx));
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
                    .flex_1()
                    .overflow_y_scroll()
                    .px_4()
                    .py_3()
                    .child(body),
            )
    }

    /// What to show in place of the panes while there is no mailbox to show yet.
    fn welcome(&self, cx: &App) -> Option<Welcome> {
        let state = self.state.read(cx);
        if state.account.is_some() || !state.has_session() {
            return None;
        }
        match state.activity {
            Activity::SignInRequired => Some(Welcome::SignIn),
            Activity::SigningIn => Some(Welcome::SigningIn),
            Activity::Syncing => Some(Welcome::Connecting),
            _ => None,
        }
    }

    fn render_welcome(&self, welcome: Welcome, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = v_flex().items_center().gap_3().max_w(px(460.));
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
        div()
            .id("welcome")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(panel)
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let (text, color) = match &state.activity {
            Activity::Idle => (t(Text::Synced).to_owned(), cx.theme().muted_foreground),
            Activity::Syncing => (t(Text::Syncing).to_owned(), cx.theme().muted_foreground),
            Activity::Offline => (t(Text::Offline).to_owned(), cx.theme().warning),
            Activity::SignInRequired => (t(Text::SignInRequired).to_owned(), cx.theme().warning),
            Activity::SigningIn => (t(Text::SigningIn).to_owned(), cx.theme().warning),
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
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{unread} {}", t(Text::Unread))),
            )
    }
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
            Compose => "compose",
            Search => "search",
            GoToInbox => "go_inbox",
            GoToSent => "go_sent",
            GoToDrafts => "go_drafts",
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
            ToggleTheme => "toggle_theme",
            Quit => "quit",
        );
        root.on_action(cx.listener(|this, _: &Escape, window, cx| {
            if let Some(compose) = this.compose.clone() {
                compose.update(cx, |compose, cx| compose.close(cx));
            } else if this.search_open {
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
        .child(match welcome {
            Some(welcome) => div()
                .flex_1()
                .overflow_hidden()
                .child(self.render_welcome(welcome, cx)),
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
        .child(self.render_status(cx))
    }
}

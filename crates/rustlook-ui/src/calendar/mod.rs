//! The calendar: the events of every mailbox together, by day, work week or week.
//!
//! It takes the place of the folders, the list and the reading pane, which stay as they were
//! behind it. Each mailbox has its colour, and can be left out. Nothing is changed from here:
//! an invitation is answered from its message.
//!
//! An event is known by its mailbox and its id: the ids of a mailbox mean nothing in another.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, point, px,
    relative, rgb,
};
use jiff::civil::Date;
use rustlook_core::config::CalendarView;
use rustlook_core::store::{Attendee, Busy, Event, EventDetails, Standing};

use crate::dates;
use crate::i18n::{Pair, Text, language, t};
use crate::keymap;
use crate::mailboxes::Summary;
use crate::meeting::{
    CANCELLED, NOTHING_TO_JOIN, ORGANIZED_BY, SERIES, YOU_ACCEPTED, YOU_DECLINED, YOU_FOLLOW,
    YOU_TENTATIVE, YOURS, host_of,
};
use crate::state::{Activity, AppState, CalendarStatus, EventView};
use crate::workspace::{Workspace, one_line};

mod layout;

use layout::{Banner, Block};

/// The height of an hour, in pixels.
const HOUR: f32 = 48.;
/// The width of the hours on the left.
const HOURS_WIDTH: f32 = 56.;
/// The height of an event that lasts whole days.
const BANNER: f32 = 22.;
/// How many rows of those are shown before they scroll.
const BANNER_ROWS: usize = 4;
const DETAILS_WIDTH: f32 = 320.;

const NO_TITLE: Pair = Pair("(No title)", "(Sans titre)");
const CALENDARS: Pair = Pair("Calendars", "Calendriers");
const NOT_READ: Pair = Pair(
    "These days were not read yet",
    "Ces jours n'ont pas encore été lus",
);
const UNREADABLE: Pair = Pair(
    "The calendar could not be read",
    "Le calendrier n'a pas pu être lu",
);
const MAYBE_OLD: Pair = Pair("may be out of date", "peut ne pas être à jour");
const NEXT: Pair = Pair("Next:", "À venir :");
const ATTENDEES: Pair = Pair("Attendees", "Participants");
const OPTIONAL: Pair = Pair("optional", "facultatif");
const NO_DETAILS: Pair = Pair(
    "Who attends could not be read",
    "Les participants n'ont pas pu être lus",
);
const NOT_ANSWERED: Pair = Pair(
    "You have not answered. Do it from the invitation, or in Outlook.",
    "Vous n'avez pas répondu. Faites-le depuis l'invitation, ou dans Outlook.",
);
const FREE: Pair = Pair("Shown as free", "Affiché comme disponible");
const AWAY: Pair = Pair("Shown as away", "Affiché comme absent");
const ELSEWHERE: Pair = Pair("Working elsewhere", "Travail à un autre endroit");
const ACCEPTED: Pair = Pair("accepted", "accepté");
const TENTATIVE: Pair = Pair("tentative", "provisoire");
const DECLINED: Pair = Pair("declined", "refusé");
const NO_ANSWER: Pair = Pair("no answer", "sans réponse");
const NOTHING_SELECTED: Pair = Pair(
    "Select an event first.",
    "Sélectionnez d'abord un événement.",
);
const CLOSE: Pair = Pair("Close", "Fermer");

/// The colours of the mailboxes, from Outlook's own.
const COLORS: [u32; 6] = [0x0f6cbd, 0xca5010, 0x038387, 0x8764b8, 0x498205, 0xc239b3];

/// Which event is open.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Selected {
    /// The number of its mailbox.
    mailbox: u32,
    id: String,
    /// Occurrences may share their id.
    start: i64,
}

impl Selected {
    fn is(&self, entry: &Entry) -> bool {
        self.mailbox == entry.mailbox
            && self.start == entry.event.start
            && self.id == entry.event.remote_id
    }
}

/// An event with the mailbox it is in.
#[derive(Clone)]
struct Entry {
    mailbox: u32,
    event: Event,
}

impl Entry {
    fn key(&self) -> Selected {
        Selected {
            mailbox: self.mailbox,
            id: self.event.remote_id.clone(),
            start: self.event.start,
        }
    }

    fn title(&self) -> String {
        let title = one_line(&self.event.subject);
        if title.is_empty() {
            NO_TITLE.t().to_owned()
        } else {
            title
        }
    }
}

/// The calendar of the window, shown or not.
pub(crate) struct CalendarPane {
    shown: bool,
    /// The day the user is at. The days around it that are shown depend on the view.
    day: Date,
    /// A day of the month in the side pane.
    month: Date,
    selected: Option<Selected>,
    focus: FocusHandle,
    /// The side pane takes the focus on a click: the keys of the calendar go on from there.
    side_focus: FocusHandle,
    scroll: ScrollHandle,
    /// Whether the hours were brought to the start of the work day once.
    placed: bool,
}

impl CalendarPane {
    pub(crate) fn new(today: Date, cx: &App) -> Self {
        CalendarPane {
            shown: false,
            day: today,
            month: today,
            selected: None,
            focus: cx.focus_handle(),
            side_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            placed: false,
        }
    }
}

fn color_of(mailbox: u32) -> Hsla {
    let index = mailbox.saturating_sub(1) as usize % COLORS.len();
    rgb(COLORS[index]).into()
}

fn standing_word(standing: Standing) -> &'static str {
    match standing {
        Standing::Accepted | Standing::Organizer => ACCEPTED.t(),
        Standing::Tentative | Standing::Followed => TENTATIVE.t(),
        Standing::Declined => DECLINED.t(),
        Standing::Unanswered => NO_ANSWER.t(),
    }
}

impl Workspace {
    /// Whether the calendar is shown in place of the mail.
    pub fn calendar_shown(&self) -> bool {
        self.calendar.shown
    }

    /// The first mailbox decides what a week is and when it is.
    fn calendar_state<'a>(&self, cx: &'a App) -> &'a AppState {
        self.mailboxes().read(cx).first().read(cx)
    }

    fn calendar_view(&self, cx: &App) -> CalendarView {
        self.calendar_state(cx).config().calendar.view
    }

    /// The days shown, in order. A work week leaves some out.
    pub fn calendar_days(&self, cx: &App) -> Vec<Date> {
        let state = self.calendar_state(cx);
        let day = self.calendar.day;
        let first = state.first_day_of_week(day);
        let week = (0..7).map(|offset| dates::add_days(first, offset));
        match state.config().calendar.view {
            CalendarView::Day => vec![day],
            CalendarView::Week => week.collect(),
            CalendarView::WorkWeek => {
                let worked: Vec<Date> = week.clone().filter(|day| state.works_on(*day)).collect();
                if worked.is_empty() {
                    week.collect()
                } else {
                    worked
                }
            }
        }
    }

    /// The mailboxes whose events are shown.
    fn calendar_states(&self, cx: &App) -> Vec<(u32, Entity<AppState>)> {
        let hidden = &self.calendar_state(cx).config().calendar.hidden_mailboxes;
        let mailboxes = self.mailboxes().read(cx);
        mailboxes
            .numbered()
            // One mailbox alone has nothing to be told apart from.
            .filter(|(number, _)| !mailboxes.several() || !hidden.contains(number))
            .map(|(number, state)| (number, state.clone()))
            .collect()
    }

    /// The events of the days shown, of all the mailboxes, those that start first before the
    /// others.
    fn calendar_entries(&self, days: &[Date], cx: &App) -> Vec<Entry> {
        let (Some(first), Some(last)) = (days.first(), days.last()) else {
            return Vec::new();
        };
        let zone = self.calendar_state(cx).clock().zone();
        let mut entries: Vec<Entry> = Vec::new();
        for (mailbox, state) in self.calendar_states(cx) {
            let events = state.read(cx).events_of(*first, *last).into_iter();
            let shown = events.filter(|event| {
                layout::days_of(event, &zone)
                    .is_some_and(|(from, to)| days.iter().any(|day| (from..=to).contains(day)))
            });
            entries.extend(shown.map(|event| Entry {
                mailbox,
                event: event.clone(),
            }));
        }
        entries.sort_by_key(|entry| (entry.event.start, entry.mailbox));
        entries
    }

    /// Tells every mailbox which days are shown.
    fn follow_days(&mut self, cx: &mut Context<Self>) {
        let days = self.calendar_days(cx);
        let (Some(first), Some(last)) = (days.first().copied(), days.last().copied()) else {
            return;
        };
        let states: Vec<_> = self.mailboxes().read(cx).states().cloned().collect();
        for state in states {
            state.update(cx, |state, cx| state.show_days(first, last, cx));
        }
        cx.notify();
    }

    fn show_calendar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.calendar.shown = true;
        self.follow_days(cx);
        if !self.calendar.placed {
            self.calendar.placed = true;
            let (start, _) = self.calendar_state(cx).work_hours();
            self.scroll_to_minute(start - 30);
        }
        window.focus(&self.calendar.focus, cx);
    }

    /// Goes back to the mail, as it was left.
    pub(crate) fn leave_calendar(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.calendar.shown, false) {
            return;
        }
        let states: Vec<_> = self.mailboxes().read(cx).states().cloned().collect();
        for state in states {
            state.update(cx, |state, _| state.hide_days());
        }
        cx.notify();
    }

    pub(crate) fn focus_calendar(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.calendar.focus, cx);
    }

    fn scroll_to_minute(&self, minute: i32) {
        let y = minute.max(0) as f32 * HOUR / 60.;
        self.calendar.scroll.set_offset(point(px(0.), px(-y)));
    }

    /// What scrolls while the calendar is shown.
    pub(crate) fn calendar_scroll(&self) -> Option<&ScrollHandle> {
        self.calendar.shown.then_some(&self.calendar.scroll)
    }

    /// Runs a command while the calendar is shown, or one about the calendar. Returns whether
    /// that was all: the others are for the mail.
    pub(crate) fn calendar_command(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let about_calendar = command == "go_calendar" || command.starts_with("calendar_");
        if self.is_welcoming(cx) {
            return about_calendar;
        }
        if about_calendar && !self.calendar.shown {
            self.show_calendar(window, cx);
        }
        if !self.calendar.shown {
            return false;
        }
        match command {
            "go_calendar" => {}
            "calendar_today" => {
                let today = self.calendar_state(cx).clock().today();
                self.go_to_day(today, cx);
            }
            "calendar_previous" => self.step_period(-1, cx),
            "calendar_next" => self.step_period(1, cx),
            "calendar_day" => self.set_calendar_view(CalendarView::Day, cx),
            "calendar_work_week" => self.set_calendar_view(CalendarView::WorkWeek, cx),
            "calendar_week" => self.set_calendar_view(CalendarView::Week, cx),
            "next" => self.step_event(1, cx),
            "previous" => self.step_event(-1, cx),
            "open" if self.calendar.selected.is_none() => self.step_event(1, cx),
            "join_meeting" => self.join_selected(window, cx),
            "refresh" => self.refresh_calendar(cx),
            "open_in_outlook" => cx.open_url(rustlook_core::bridge::OWA_CALENDAR_URL),
            "focus_folders" | "focus_messages" | "focus_reader" => self.focus_calendar(window, cx),
            // About Rustlook, whatever it shows.
            "palette" | "settings" | "toggle_theme" | "do_not_disturb" | "update" | "sign_in"
            | "quit" => return false,
            // These show the mail.
            "go_inbox" | "go_sent" | "go_drafts" | "next_mailbox" | "add_mailbox"
            | "remove_mailbox" | "search" | "compose" => {
                self.leave_calendar(cx);
                self.focus_list(window, cx);
                return false;
            }
            // The rest acts on a message, which is not in sight.
            _ => {}
        }
        true
    }

    fn go_to_day(&mut self, day: Date, cx: &mut Context<Self>) {
        self.calendar.day = day;
        self.calendar.month = day;
        self.calendar.selected = None;
        self.follow_days(cx);
    }

    fn step_period(&mut self, step: i64, cx: &mut Context<Self>) {
        let days = match self.calendar_view(cx) {
            CalendarView::Day => 1,
            CalendarView::WorkWeek | CalendarView::Week => 7,
        };
        self.go_to_day(dates::add_days(self.calendar.day, step * days), cx);
    }

    fn set_calendar_view(&mut self, view: CalendarView, cx: &mut Context<Self>) {
        let first = self.mailboxes().read(cx).first().clone();
        first.update(cx, |state, cx| {
            state.change_calendar(|calendar| calendar.view = view, cx);
        });
        self.follow_days(cx);
    }

    fn toggle_calendar(&mut self, mailbox: u32, cx: &mut Context<Self>) {
        let first = self.mailboxes().read(cx).first().clone();
        first.update(cx, |state, cx| {
            let hidden = state.config().calendar.hidden_mailboxes.contains(&mailbox);
            state.change_calendar(|calendar| calendar.show_mailbox(mailbox, hidden), cx);
        });
        let selected = self.calendar.selected.as_ref();
        if selected.is_some_and(|selected| selected.mailbox == mailbox) {
            self.calendar.selected = None;
        }
        cx.notify();
    }

    fn refresh_calendar(&mut self, cx: &mut Context<Self>) {
        self.mailboxes().clone().update(cx, |mailboxes, cx| {
            for state in mailboxes.states() {
                state.update(cx, |state, _| state.outdate_calendar());
            }
            // The calendar comes after the mail, once it is known whose session it is.
            mailboxes.check_mail(cx);
        });
    }

    /// Selects the event `step` places after the selected one, or the first that is not over.
    fn step_event(&mut self, step: isize, cx: &mut Context<Self>) {
        let days = self.calendar_days(cx);
        let entries = self.calendar_entries(&days, cx);
        let Some(last) = entries.len().checked_sub(1) else {
            return;
        };
        let current = self
            .calendar
            .selected
            .as_ref()
            .and_then(|selected| entries.iter().position(|entry| selected.is(entry)));
        let index = match current {
            Some(index) => (index as isize + step).clamp(0, last as isize) as usize,
            None => {
                let now = self.calendar_state(cx).clock().now();
                let coming = |entry: &Entry| !entry.event.all_day && entry.event.end > now;
                entries.iter().position(coming).unwrap_or(0)
            }
        };
        self.select_event(entries[index].key(), cx);
        self.reveal_event(&entries[index].event, cx);
    }

    fn select_event(&mut self, selected: Selected, cx: &mut Context<Self>) {
        let state = self
            .mailboxes()
            .read(cx)
            .numbered()
            .find(|(number, _)| *number == selected.mailbox)
            .map(|(_, state)| state.clone());
        if let Some(state) = state {
            state.update(cx, |state, cx| state.open_event(&selected.id, cx));
        }
        self.calendar.selected = Some(selected);
        cx.notify();
    }

    /// Brings the hours of an event into view.
    fn reveal_event(&self, event: &Event, cx: &App) {
        let zone = self.calendar_state(cx).clock().zone();
        let Some(start) = dates::local(event.start, &zone).filter(|_| !layout::is_banner(event))
        else {
            return;
        };
        let minute = i32::from(start.hour()) * 60 + i32::from(start.minute());
        let top = px(minute as f32 * HOUR / 60.);
        let seen = -self.calendar.scroll.offset().y;
        let page = self.calendar.scroll.bounds().size.height;
        if top < seen || top + px(HOUR) > seen + page {
            self.scroll_to_minute(minute - 60);
        }
    }

    /// Closes the event that is open. Returns whether there was one.
    pub(crate) fn close_event(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        self.calendar.selected.take().is_some()
    }

    fn selected_entry(&self, cx: &App) -> Option<Entry> {
        let selected = self.calendar.selected.as_ref()?;
        let days = self.calendar_days(cx);
        self.calendar_entries(&days, cx)
            .into_iter()
            .find(|entry| selected.is(entry))
    }

    /// What is known of an event beyond the calendar.
    fn view_of<'a>(&self, entry: &Entry, cx: &'a App) -> Option<&'a EventView> {
        let mailboxes = self.mailboxes().read(cx);
        let (_, state) = mailboxes
            .numbered()
            .find(|(number, _)| *number == entry.mailbox)?;
        state.read(cx).event_view(&entry.event.remote_id)
    }

    /// The page to join an event on: from the calendar, or from the event itself.
    fn join_url(&self, entry: &Entry, cx: &App) -> Option<String> {
        entry
            .event
            .join_url
            .clone()
            .or_else(|| match self.view_of(entry, cx) {
                Some(EventView::Ready(details)) => details.join_url.clone(),
                _ => None,
            })
    }

    fn join_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry(cx) else {
            return window.push_notification(NOTHING_SELECTED.t(), cx);
        };
        match self.join_url(&entry, cx) {
            Some(url) => cx.open_url(&url),
            None => window.push_notification(NOTHING_TO_JOIN.t(), cx),
        }
    }

    /// The next event of the mailboxes shown.
    fn next_entry(&self, cx: &App) -> Option<Entry> {
        self.calendar_states(cx)
            .into_iter()
            .filter_map(|(mailbox, state)| {
                Some(Entry {
                    mailbox,
                    event: state.read(cx).next_event()?.clone(),
                })
            })
            .min_by_key(|entry| (entry.event.start, entry.mailbox))
    }

    // -----------------------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------------------

    /// What comes next, for the status bar. A click shows it in the calendar.
    pub(crate) fn render_next_event(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        const LONGEST: usize = 40;
        let entry = self.next_entry(cx)?;
        let clock = self.calendar_state(cx).clock();
        let zone = clock.zone();
        let when = dates::upcoming(entry.event.start, clock.now(), &zone, language());
        let mut title = entry.title();
        if title.chars().count() > LONGEST {
            title = title.chars().take(LONGEST).collect::<String>() + "…";
        }
        let day = dates::local_date(entry.event.start, &zone)?;
        let key = entry.key();
        Some(
            Button::new("status-next-event")
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::Calendar))
                .label(format!("{} {when} {title}", NEXT.t()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.perform("go_calendar", window, cx);
                    this.go_to_day(day, cx);
                    this.select_event(key.clone(), cx);
                    if let Some(entry) = this.selected_entry(cx) {
                        this.reveal_event(&entry.event, cx);
                    }
                }))
                .into_any_element(),
        )
    }

    /// The two things the window can show, above its side pane.
    pub(crate) fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let calendar = self.calendar.shown;
        let tab = |id: &'static str,
                   icon: IconName,
                   label: Text,
                   active: bool,
                   cx: &mut Context<Self>| {
            h_flex()
                .id(id)
                .flex_1()
                .min_w_0()
                .justify_center()
                .gap_1p5()
                .py_1()
                .rounded(cx.theme().radius)
                .text_sm()
                .cursor_pointer()
                .role(Role::Tab)
                .aria_label(t(label))
                .aria_selected(active)
                .map(|tab| {
                    if active {
                        tab.bg(cx.theme().background)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().link)
                    } else {
                        tab.text_color(cx.theme().muted_foreground)
                            .hover(|tab| tab.text_color(cx.theme().foreground))
                    }
                })
                .child(Icon::new(icon).small())
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(t(label)),
                )
        };
        h_flex()
            .flex_none()
            .w_full()
            .mb_2()
            .p_0p5()
            .gap_0p5()
            .rounded(cx.theme().radius)
            .bg(cx.theme().sidebar_accent)
            .id("tabs")
            .role(Role::TabList)
            .child(
                tab("tab-mail", IconName::Mail, Text::Mail, !calendar, cx)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.leave_calendar(cx);
                        this.focus_list(window, cx);
                    }))
                    .test_support(),
            )
            .child(
                tab(
                    "tab-calendar",
                    IconName::Calendar,
                    Text::Calendar,
                    calendar,
                    cx,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.perform("go_calendar", window, cx);
                }))
                .test_support(),
            )
    }

    /// The bar above the calendar: where it is, and how many days it shows.
    pub(crate) fn render_calendar_commands(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let days = self.calendar_days(cx);
        let title = match (days.first(), days.last()) {
            (Some(first), Some(last)) => dates::period(*first, *last, language()),
            _ => String::new(),
        };
        let view = self.calendar_view(cx);
        let views = [
            (CalendarView::Day, Text::Day, "calendar_day"),
            (CalendarView::WorkWeek, Text::WorkWeek, "calendar_work_week"),
            (CalendarView::Week, Text::Week, "calendar_week"),
        ];
        h_flex()
            .flex_none()
            .h(px(44.))
            .px_3()
            .gap_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(runs(
                Button::new("calendar_today").small().label(t(Text::Today)),
                "calendar_today",
                cx,
            ))
            .child(runs(
                Button::new("calendar_previous")
                    .ghost()
                    .small()
                    .icon(Icon::new(IconName::ChevronLeft))
                    .tooltip(t(Text::CalendarPrevious)),
                "calendar_previous",
                cx,
            ))
            .child(runs(
                Button::new("calendar_next")
                    .ghost()
                    .small()
                    .icon(Icon::new(IconName::ChevronRight))
                    .tooltip(t(Text::CalendarNext)),
                "calendar_next",
                cx,
            ))
            .child(
                div()
                    .id("calendar-period")
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_weight(FontWeight::SEMIBOLD)
                    .role(Role::Heading)
                    .aria_label(title.clone())
                    .child(title)
                    .test_support(),
            )
            .children(views.map(|(shown, label, command)| {
                runs(
                    Button::new(command)
                        .ghost()
                        .small()
                        .label(t(label))
                        .selected(view == shown),
                    command,
                    cx,
                )
            }))
            .child(runs(
                Button::new("calendar_sync")
                    .ghost()
                    .small()
                    .icon(Icon::new(IconName::RefreshCw).text_color(cx.theme().link))
                    .label(t(Text::Sync)),
                "refresh",
                cx,
            ))
    }

    /// The side pane: the month, and the calendars of the mailboxes.
    pub(crate) fn render_calendar_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("calendar-side")
            .key_context(keymap::CALENDAR_CONTEXT)
            .track_focus(&self.calendar.side_focus)
            .size_full()
            .overflow_y_scroll()
            .bg(cx.theme().sidebar)
            .p_2()
            .gap_0p5()
            .child(self.render_tabs(cx))
            .child(self.render_month(cx))
            .child(
                div()
                    .px_2()
                    .pt_3()
                    .pb_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground)
                    .child(CALENDARS.t()),
            )
            .children(self.render_calendars(cx))
    }

    fn render_month(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.calendar_state(cx);
        let today = state.clock().today();
        let shown = self.calendar_days(cx);
        let first = self.calendar.month.first_of_month();
        let start = state.first_day_of_week(first);
        let (accent, on_accent) = (cx.theme().primary, cx.theme().primary_foreground);
        let muted = cx.theme().muted_foreground;
        let turn = |id: &'static str, icon: IconName, to: Date, cx: &mut Context<Self>| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(Icon::new(icon))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.calendar.month = to;
                    cx.notify();
                }))
        };
        let (before, after) = (
            dates::add_days(first, -1),
            dates::add_days(first.last_of_month(), 1),
        );
        v_flex()
            .gap_0p5()
            .child(
                h_flex()
                    .pl_2()
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(dates::month_and_year(first, language())),
                    )
                    .child(turn("month-before", IconName::ChevronLeft, before, cx))
                    .child(turn("month-after", IconName::ChevronRight, after, cx)),
            )
            .child(h_flex().children((0..7).map(|offset| {
                let name = dates::weekday(dates::add_days(start, offset), language());
                let initial: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
                div()
                    .flex_1()
                    .text_center()
                    .text_xs()
                    .text_color(muted)
                    .child(initial)
            })))
            .children((0..6).map(|week| {
                h_flex().children((0..7).map(|offset| {
                    let place = week * 7 + offset;
                    let day = dates::add_days(start, place);
                    let is_today = day == today;
                    div()
                        .id(("month-day", place as u64))
                        .flex_1()
                        .py_0p5()
                        .rounded(cx.theme().radius)
                        .text_center()
                        .text_xs()
                        .cursor_pointer()
                        .when(day.month() != first.month(), |cell| cell.text_color(muted))
                        .when(shown.contains(&day), |cell| {
                            cell.bg(cx.theme().sidebar_accent)
                        })
                        .when(is_today, |cell| {
                            cell.bg(accent)
                                .text_color(on_accent)
                                .font_weight(FontWeight::SEMIBOLD)
                        })
                        .when(!is_today, |cell| {
                            cell.hover(|cell| cell.bg(cx.theme().sidebar_accent))
                        })
                        .role(Role::Button)
                        .aria_label(dates::period(day, day, language()))
                        .child(day.day().to_string())
                        .on_click(cx.listener(move |this, _, _, cx| this.go_to_day(day, cx)))
                        .test_support()
                }))
            }))
    }

    /// A line per mailbox: its colour, whether its events are shown, and what is wrong.
    fn render_calendars(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let days = self.calendar_days(cx);
        let (Some(first), Some(last)) = (days.first().copied(), days.last().copied()) else {
            return Vec::new();
        };
        let hidden = &self.calendar_state(cx).config().calendar.hidden_mailboxes;
        let mailboxes = self.mailboxes().read(cx);
        let several = mailboxes.several();
        let rows: Vec<_> = mailboxes
            .numbered()
            .map(|(number, state)| {
                let read = state.read(cx);
                let status = read.calendar_status(first, last);
                (
                    number,
                    state.clone(),
                    Summary::of(read),
                    several && hidden.contains(&number),
                    notice(&read.activity, &status),
                    read.can_sign_in(),
                )
            })
            .collect();
        rows.into_iter()
            .map(|(number, state, summary, hidden, notice, can_sign_in)| {
                let name = summary
                    .name
                    .unwrap_or_else(|| t(Text::SignInRequired).to_owned());
                let icon = if hidden {
                    IconName::Square
                } else {
                    IconName::SquareCheck
                };
                let muted = cx.theme().muted_foreground;
                h_flex()
                    .id(("calendar", number as usize))
                    .w_full()
                    .items_start()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(cx.theme().radius)
                    .when(several, |row| {
                        row.cursor_pointer()
                            .hover(|row| row.bg(cx.theme().sidebar_accent))
                            .role(Role::CheckBox)
                            .aria_label(format!("{name} {}", summary.address))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_calendar(number, cx);
                            }))
                    })
                    .child(if several {
                        Icon::new(icon)
                            .small()
                            .text_color(color_of(number))
                            .into_any_element()
                    } else {
                        div()
                            .flex_none()
                            .mt_1()
                            .size(px(12.))
                            .rounded(px(3.))
                            .bg(color_of(number))
                            .into_any_element()
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .when(hidden, |name| name.text_color(muted))
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_color(muted)
                                    .child(summary.address),
                            )
                            .when_some(notice, |texts, notice| {
                                texts.child(
                                    div().text_xs().text_color(cx.theme().warning).child(notice),
                                )
                            })
                            .when(can_sign_in, |texts| {
                                texts.child(
                                    h_flex().pt_1().child(
                                        Button::new(("calendar-sign-in", number as usize))
                                            .xsmall()
                                            .label(t(Text::SignIn))
                                            .on_click(cx.listener(move |_, _, _, cx| {
                                                cx.stop_propagation();
                                                state.update(cx, |state, cx| state.sign_in(cx));
                                            })),
                                    ),
                                )
                            }),
                    )
                    .test_support()
                    .into_any_element()
            })
            .collect()
    }

    /// The days with their events, and the event that is open beside them.
    pub(crate) fn render_calendar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let days = self.calendar_days(cx);
        let entries = self.calendar_entries(&days, cx);
        let clock = self.calendar_state(cx).clock();
        let (zone, today) = (clock.zone(), clock.today());
        let now = dates::local(clock.now(), &zone)
            .map(|now| i32::from(now.hour()) * 60 + i32::from(now.minute()));
        let work = self.calendar_state(cx).work_hours();
        let events: Vec<&Event> = entries.iter().map(|entry| &entry.event).collect();
        let banners = layout::banners(&events, &days, &zone);
        let blocks = layout::blocks(&events, &days, &zone);
        let line = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let grid = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.render_day_names(&days, today, cx))
            .when(!banners.is_empty(), |grid| {
                grid.child(self.render_banners(&entries, &banners, days.len(), cx))
            })
            .child(
                div()
                    .id("calendar-hours")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.calendar.scroll)
                    .child(
                        h_flex()
                            .relative()
                            .items_start()
                            .w_full()
                            .h(px(24. * HOUR))
                            .child(div().flex_none().w(px(HOURS_WIDTH)).h_full())
                            .children(days.iter().enumerate().map(|(column, day)| {
                                let here = blocks.iter().filter(|block| block.column == column);
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .border_l_1()
                                    .border_color(line)
                                    .children(self.render_rest(*day, work, cx))
                                    .children(here.map(|block| {
                                        self.render_block(&entries[block.event], block, cx)
                                    }))
                                    .when_some(now.filter(|_| *day == today), |column, now| {
                                        column.child(
                                            div()
                                                .absolute()
                                                .left_0()
                                                .right_0()
                                                .top(px(now as f32 * HOUR / 60.))
                                                .h(px(2.))
                                                .bg(cx.theme().danger),
                                        )
                                    })
                            }))
                            .children((1..24).map(|hour| {
                                let y = f32::from(hour) * HOUR;
                                div()
                                    .absolute()
                                    .left_0()
                                    .top(px(y - 8.))
                                    .w(px(HOURS_WIDTH - 8.))
                                    .text_right()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(dates::hour(hour, language()))
                            })),
                    ),
            );
        h_flex()
            .id("calendar-pane")
            .key_context(keymap::CALENDAR_CONTEXT)
            .track_focus(&self.calendar.focus)
            .size_full()
            .items_start()
            .bg(cx.theme().background)
            .child(grid)
            .when_some(self.selected_entry(cx), |pane, entry| {
                pane.child(self.render_event(&entry, cx))
            })
    }

    fn render_day_names(
        &self,
        days: &[Date],
        today: Date,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().flex_none().w(px(HOURS_WIDTH)))
            .children(days.iter().enumerate().map(|(index, day)| {
                let day = *day;
                h_flex()
                    .id(("calendar-day", index))
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .py_1()
                    .gap_1p5()
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .text_sm()
                    .cursor_pointer()
                    .when(day == today, |name| {
                        name.text_color(cx.theme().link)
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .hover(|name| name.bg(cx.theme().muted))
                    .child(div().text_base().child(day.day().to_string()))
                    .child(dates::weekday(day, language()))
                    // One day alone, as in Outlook.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.go_to_day(day, cx);
                        this.set_calendar_view(CalendarView::Day, cx);
                    }))
            }))
    }

    /// The hours of a day: a line for each, and those the user does not work in grey.
    fn render_rest(&self, day: Date, work: (i32, i32), cx: &App) -> Vec<AnyElement> {
        let works = self.calendar_state(cx).works_on(day);
        let (start, end) = if works { work } else { (0, 0) };
        let grey = cx.theme().muted;
        let line = cx.theme().border.opacity(0.6);
        let rest = [(0, start), (end, layout::MINUTES_PER_DAY)]
            .into_iter()
            .filter(|(from, to)| from < to)
            .map(|(from, to)| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(from as f32 * HOUR / 60.))
                    .h(px((to - from) as f32 * HOUR / 60.))
                    .bg(grey)
                    .into_any_element()
            });
        let lines = (1..24).map(|hour: u8| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(f32::from(hour) * HOUR))
                .h(px(1.))
                .bg(line)
                .into_any_element()
        });
        rest.chain(lines).collect()
    }

    /// What an event looks like, whatever its size.
    fn event_box(
        &self,
        id: usize,
        entry: &Entry,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let event = &entry.event;
        let selected = self
            .calendar
            .selected
            .as_ref()
            .is_some_and(|selected| selected.is(entry));
        let color = color_of(entry.mailbox);
        let off = event.cancelled || event.standing == Standing::Declined;
        let unsure = matches!(
            event.standing,
            Standing::Tentative | Standing::Followed | Standing::Unanswered
        ) && event.meeting;
        let strength = match (
            off,
            unsure || event.busy == Busy::Free,
            cx.theme().is_dark(),
        ) {
            (true, _, _) => 0.06,
            (_, true, false) => 0.1,
            (_, false, false) => 0.22,
            (_, true, true) => 0.2,
            (_, false, true) => 0.4,
        };
        let key = entry.key();
        div()
            .id(("event", id))
            .overflow_hidden()
            .rounded(px(3.))
            .border_1()
            .border_color(if selected { color } else { color.opacity(0.45) })
            .when(unsure, |block| block.border_dashed())
            // Nothing of the grid shows through.
            .bg(cx.theme().background)
            .text_xs()
            .cursor_pointer()
            .when(off, |block| {
                block.line_through().text_color(cx.theme().muted_foreground)
            })
            .role(Role::Button)
            .aria_label(self.event_label(entry, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus_calendar(window, cx);
                this.select_event(key.clone(), cx);
            }))
            .child(div().absolute().inset_0().bg(color.opacity(if selected {
                strength + 0.2
            } else {
                strength
            })))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(3.))
                    .bg(color.opacity(if off { 0.4 } else { 1. })),
            )
    }

    /// An event in words, for whoever does not see it.
    fn event_label(&self, entry: &Entry, cx: &App) -> String {
        let event = &entry.event;
        let zone = self.calendar_state(cx).clock().zone();
        let when = dates::span(event.start, event.end, event.all_day, &zone, language());
        format!("{}, {when}", entry.title())
    }

    fn render_block(&self, entry: &Entry, block: &Block, cx: &mut Context<Self>) -> AnyElement {
        let event = &entry.event;
        let zone = self.calendar_state(cx).clock().zone();
        let height = block.height as f32 * HOUR / 60.;
        let hours = dates::hours(event.start, event.end, &zone, language());
        let details: SharedString = match event.location.as_str() {
            "" => hours.into(),
            place => format!("{hours} · {}", one_line(place)).into(),
        };
        self.event_box(block.column * 10_000 + block.event, entry, cx)
            .absolute()
            .top(px(block.top as f32 * HOUR / 60.))
            .h(px(height - 1.))
            .left(relative(block.lane as f32 / block.lanes as f32))
            .w(relative(0.97 / block.lanes as f32))
            .child(
                v_flex()
                    .size_full()
                    .relative()
                    .pl_2()
                    .pr_1()
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(entry.title()),
                            )
                            .when(event.join_url.is_some() && block.lanes == 1, |line| {
                                line.child(Icon::new(IconName::Video).xsmall())
                            }),
                    )
                    .when(height >= 36., |texts| {
                        texts.child(
                            div()
                                .overflow_hidden()
                                .text_color(cx.theme().muted_foreground)
                                .child(details),
                        )
                    }),
            )
            .test_support()
            .into_any_element()
    }

    /// The events that last whole days, above the hours.
    fn render_banners(
        &self,
        entries: &[Entry],
        banners: &[Banner],
        columns: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows = banners
            .iter()
            .map(|banner| banner.row + 1)
            .max()
            .unwrap_or(0);
        let columns = columns.max(1) as f32;
        h_flex()
            .id("calendar-banners")
            .flex_none()
            .w_full()
            .items_start()
            .max_h(px(BANNER_ROWS as f32 * BANNER + 6.))
            .overflow_y_scroll()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().flex_none().w(px(HOURS_WIDTH)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .flex_none()
                    .h(px(rows as f32 * BANNER + 4.))
                    .children(banners.iter().map(|banner| {
                        let entry = &entries[banner.event];
                        let wide = (banner.last - banner.first + 1) as f32;
                        self.event_box(1_000_000 + banner.event, entry, cx)
                            .absolute()
                            .top(px(banner.row as f32 * BANNER + 2.))
                            .h(px(BANNER - 2.))
                            .left(relative(banner.first as f32 / columns))
                            .w(relative(wide / columns - 0.005))
                            .child(
                                div()
                                    .relative()
                                    .pl_2()
                                    .pr_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(entry.title()),
                            )
                            .test_support()
                    })),
            )
    }

    /// The event that is open: when, where, with whom, and what about.
    fn render_event(&self, entry: &Entry, cx: &mut Context<Self>) -> impl IntoElement {
        let event = &entry.event;
        let zone = self.calendar_state(cx).clock().zone();
        let muted = cx.theme().muted_foreground;
        let view = self.view_of(entry, cx).cloned();
        let details = match &view {
            Some(EventView::Ready(details)) => Some(details),
            _ => None,
        };
        let line = |icon: IconName, text: String| {
            h_flex()
                .gap_2()
                .items_start()
                .text_sm()
                .child(Icon::new(icon).small().text_color(muted))
                .child(div().flex_1().min_w_0().child(text))
        };
        // The calendar may leave out what the event itself says.
        let or_else = |known: &str, other: fn(&EventDetails) -> &str| {
            match (known, details) {
                ("", Some(details)) => other(details),
                _ => known,
            }
            .to_owned()
        };
        let place = or_else(&event.location, |details| &details.location);
        let organizer = or_else(event.organizer.label(), |details| details.organizer.label());
        let owner = self
            .mailboxes()
            .read(cx)
            .numbered()
            .find(|(number, _)| *number == entry.mailbox)
            .map(|(_, state)| Summary::of(state.read(cx)).address)
            .filter(|_| self.mailboxes().read(cx).several());
        let standing = if event.cancelled {
            Some(CANCELLED)
        } else if !event.meeting {
            None
        } else {
            Some(match event.standing {
                Standing::Organizer => YOURS,
                Standing::Accepted => YOU_ACCEPTED,
                Standing::Tentative => YOU_TENTATIVE,
                Standing::Followed => YOU_FOLLOW,
                Standing::Declined => YOU_DECLINED,
                Standing::Unanswered => NOT_ANSWERED,
            })
        };
        let busy = match event.busy {
            Busy::Free => Some(FREE),
            Busy::Away => Some(AWAY),
            Busy::Elsewhere => Some(ELSEWHERE),
            Busy::Busy | Busy::Tentative => None,
        };
        let host = self.join_url(entry, cx).as_deref().map(host_of);
        v_flex()
            .id("event-details")
            .role(Role::Group)
            .aria_label(entry.title())
            .flex_none()
            .w(px(DETAILS_WIDTH))
            .h_full()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(cx.theme().border)
            .p_4()
            .gap_3()
            .child(
                h_flex()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(event.cancelled, |title| title.line_through())
                            .child(entry.title()),
                    )
                    .child(
                        Button::new("close-event")
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(IconName::X))
                            .tooltip(CLOSE.t())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_event(cx);
                                this.focus_calendar(window, cx);
                            })),
                    ),
            )
            .child(line(
                IconName::Clock,
                dates::span(event.start, event.end, event.all_day, &zone, language()),
            ))
            .when(event.recurring, |pane| {
                pane.child(line(IconName::Repeat, SERIES.t().into()))
            })
            .when(!place.is_empty(), |pane| {
                pane.child(line(IconName::MapPin, place))
            })
            .when(event.meeting && !organizer.is_empty(), |pane| {
                pane.child(line(
                    IconName::User,
                    format!("{} {organizer}", ORGANIZED_BY.t()),
                ))
            })
            .when_some(owner, |pane, owner| {
                pane.child(
                    h_flex()
                        .gap_2()
                        .text_sm()
                        .child(
                            div()
                                .flex_none()
                                .mx_0p5()
                                .size(px(12.))
                                .rounded(px(3.))
                                .bg(color_of(entry.mailbox)),
                        )
                        .child(div().flex_1().min_w_0().child(owner)),
                )
            })
            .children(
                [standing, busy]
                    .into_iter()
                    .flatten()
                    .map(|text| div().text_sm().text_color(muted).child(text.t())),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .when_some(host, |row, host| {
                        row.child(
                            Button::new("join-event")
                                .primary()
                                .small()
                                .icon(Icon::new(IconName::Video))
                                .label(t(Text::JoinMeeting))
                                // Where it leads, before it is followed.
                                .tooltip(host)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.perform("join_meeting", window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("event-in-outlook")
                            .ghost()
                            .small()
                            .icon(Icon::new(IconName::ExternalLink))
                            .label(t(Text::OpenInOutlook))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.perform("open_in_outlook", window, cx);
                            })),
                    ),
            )
            .map(|pane| match view {
                Some(EventView::Ready(details)) => pane.children(render_details(&details, cx)),
                Some(EventView::Failed(reason)) => pane.child(
                    v_flex()
                        .gap_1()
                        .child(div().text_sm().child(NO_DETAILS.t()))
                        .child(div().text_xs().text_color(muted).child(reason)),
                ),
                Some(EventView::Loading) | None => {
                    pane.child(div().text_sm().text_color(muted).child(t(Text::Loading)))
                }
            })
            .test_support()
    }
}

/// A button that runs a command.
fn runs(button: Button, command: &'static str, cx: &mut Context<Workspace>) -> Button {
    button.on_click(cx.listener(move |this, _, window, cx| this.perform(command, window, cx)))
}

/// Who attends, then what the organizer wrote.
fn render_details(details: &EventDetails, cx: &App) -> Vec<AnyElement> {
    let muted = cx.theme().muted_foreground;
    let mut parts = Vec::new();
    if !details.attendees.is_empty() {
        parts.push(
            v_flex()
                .gap_1()
                .text_sm()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                    "{} ({})",
                    ATTENDEES.t(),
                    details.attendees.len()
                )))
                .children(details.attendees.iter().map(|attendee| {
                    let icon = match attendee.standing {
                        Standing::Accepted | Standing::Organizer => IconName::CircleCheck,
                        Standing::Declined => IconName::CircleX,
                        _ => IconName::CircleQuestionMark,
                    };
                    h_flex()
                        .gap_2()
                        .items_start()
                        .child(Icon::new(icon).small().text_color(muted))
                        .child(div().flex_1().min_w_0().child(attendee_text(attendee)))
                }))
                .into_any_element(),
        );
    }
    if !details.notes.is_empty() {
        parts.push(
            div()
                .pt_3()
                .border_t_1()
                .border_color(cx.theme().border)
                .text_sm()
                .child(details.notes.clone())
                .into_any_element(),
        );
    }
    parts
}

/// `Ada Lovelace: accepted, optional`.
fn attendee_text(attendee: &Attendee) -> String {
    let answer = standing_word(attendee.standing);
    let name = attendee.person.label();
    if attendee.optional {
        format!("{name}: {answer}, {}", OPTIONAL.t())
    } else {
        format!("{name}: {answer}")
    }
}

/// What the user has to know of the calendar of a mailbox, when something is wrong with it.
fn notice(activity: &Activity, status: &CalendarStatus) -> Option<String> {
    let old = |reason: &str| {
        if status.known {
            format!("{reason}: {}", MAYBE_OLD.t())
        } else {
            reason.to_owned()
        }
    };
    match activity {
        Activity::SignInRequired | Activity::OtherMailbox(_) => Some(old(t(Text::SignInRequired))),
        Activity::SigningIn => Some(t(Text::SigningIn).to_owned()),
        Activity::Offline => Some(old(t(Text::Offline))),
        _ => match &status.failure {
            Some(reason) => Some(format!("{}: {reason}", UNREADABLE.t())),
            None if status.known => None,
            None if status.loading || *activity == Activity::Syncing => {
                Some(t(Text::Loading).to_owned())
            }
            None => Some(NOT_READ.t().to_owned()),
        },
    }
}

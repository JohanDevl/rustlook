//! The calendar of a mailbox, week by week.
//!
//! It is read after the mail and apart from it: a calendar that cannot be read says so in the
//! calendar, and nowhere else. The cache answers first, then the server.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

use gpui_kit::{Context, Task};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use rustlook_core::engine::EngineResult;
use rustlook_core::source::{Area, Key, Value};
use rustlook_core::store::{CachedEvents, Event, EventDetails, Standing};

use super::AppState;
use crate::dates::{self, Clock};

/// How long a week is taken as it was read, unless the user asks for it again.
const FRESHNESS: Duration = Duration::from_secs(5 * 60);
/// How long an event that has started is still the next one: time to be a little late.
const STILL_NEXT: i64 = 10 * 60_000;

/// A week of the calendar, from Monday.
#[derive(Default)]
struct Week {
    events: Vec<Event>,
    /// Whether the server ever told what is in it.
    known: bool,
    /// When it was read in this run.
    checked: Option<Instant>,
    /// Why it could not be read the last time.
    failure: Option<String>,
    task: Option<Task<()>>,
}

/// What an opened event says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventView {
    Loading,
    Ready(EventDetails),
    Failed(String),
}

/// How the days asked for stand.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CalendarStatus {
    pub loading: bool,
    /// Whether the server ever told what is in all of these days.
    pub known: bool,
    pub failure: Option<String>,
}

#[derive(Default)]
pub(super) struct Calendar {
    clock: Clock,
    weeks: BTreeMap<Date, Week>,
    /// The weeks the window shows, by their Monday. The current one and the next are always
    /// kept in step, for what comes next.
    shown: BTreeSet<Date>,
    details: HashMap<String, EventView>,
    details_task: Option<Task<()>>,
}

impl Calendar {
    /// Stops what is being read.
    pub(super) fn stop(&mut self) {
        self.details_task = None;
        for week in self.weeks.values_mut() {
            week.task = None;
        }
    }
}

/// From when to when a week goes, in Unix milliseconds.
fn range(monday: Date, zone: &TimeZone) -> (i64, i64) {
    let next = dates::add_days(monday, 7);
    (dates::midnight(monday, zone), dates::midnight(next, zone))
}

/// The Mondays of the weeks these days are in.
fn mondays(first: Date, last: Date) -> impl Iterator<Item = Date> {
    let last = dates::week_start(last);
    std::iter::successors(Some(dates::week_start(first)), |monday| {
        Some(dates::add_days(*monday, 7))
    })
    .take_while(move |monday| *monday <= last)
}

impl AppState {
    /// With a clock of its own, for the tests.
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.calendar.clock = clock;
        self
    }

    pub fn clock(&self) -> &Clock {
        &self.calendar.clock
    }

    /// The weeks to keep in step with the server.
    fn followed_weeks(&self) -> BTreeSet<Date> {
        let today = self.calendar.clock.today();
        mondays(today, dates::add_days(today, 7))
            .chain(self.calendar.shown.iter().copied())
            .collect()
    }

    /// The window shows these days from now on: what the cache has of them is there at once,
    /// and the server is asked for the rest.
    pub fn show_days(&mut self, first: Date, last: Date, cx: &mut Context<Self>) {
        self.calendar.shown = mondays(first, last).collect();
        self.follow_calendar(cx);
        self.read_calendar_settings(cx);
    }

    /// The window no longer shows the calendar.
    pub fn hide_days(&mut self) {
        self.calendar.shown.clear();
    }

    /// Everything is asked again at the next occasion, however recent.
    pub fn outdate_calendar(&mut self) {
        for week in self.calendar.weeks.values_mut() {
            week.checked = None;
        }
    }

    /// Reads the weeks to follow: from the cache those that are not there yet, then from the
    /// server those that were not read for a while.
    pub(super) fn follow_calendar(&mut self, cx: &mut Context<Self>) {
        let Some(account_id) = self.account.as_ref().map(|account| account.id) else {
            return;
        };
        let zone = self.calendar.clock.zone();
        for monday in self.followed_weeks() {
            let (from, to) = range(monday, &zone);
            if !self.calendar.weeks.contains_key(&monday) {
                let cached = self.engine.cached_events(account_id, from, to);
                let cached = cached.unwrap_or_else(|error| {
                    tracing::warn!(%error, "the calendar could not be read from the cache");
                    CachedEvents::default()
                });
                let week = Week {
                    known: cached.fetched_at.is_some(),
                    events: cached.events,
                    ..Week::default()
                };
                self.calendar.weeks.insert(monday, week);
                cx.notify();
            }
            // Without a sync that went through, there is no telling whose session it is.
            if !self.connected {
                continue;
            }
            let Some(week) = self.calendar.weeks.get(&monday) else {
                continue;
            };
            let fresh = week.checked.is_some_and(|at| at.elapsed() < FRESHNESS);
            if fresh || week.task.is_some() {
                continue;
            }
            let engine = self.engine.clone();
            let work =
                self.engine_task(cx, async move { engine.events(account_id, from, to).await });
            let task = cx.spawn(async move |this, cx| {
                let outcome = work.await;
                _ = this.update(cx, |state, cx| state.week_read(monday, outcome, cx));
            });
            if let Some(week) = self.calendar.weeks.get_mut(&monday) {
                week.task = Some(task);
            }
            cx.notify();
        }
    }

    fn week_read(
        &mut self,
        monday: Date,
        outcome: Option<EngineResult<CachedEvents>>,
        cx: &mut Context<Self>,
    ) {
        let Some(week) = self.calendar.weeks.get_mut(&monday) else {
            return;
        };
        week.task = None;
        // A failure counts too: a server that keeps refusing is not asked after every sync, which
        // would slow the mail down.
        week.checked = Some(Instant::now());
        week.failure = match outcome {
            Some(Ok(read)) => {
                week.events = read.events;
                week.known = true;
                None
            }
            Some(Err(error)) => {
                tracing::warn!(%error, "the calendar could not be read");
                Some(error.to_string())
            }
            None => Some("the work stopped unexpectedly".into()),
        };
        cx.notify();
    }

    /// The events of these days, those that start first before the others. Declined ones are
    /// left out when the settings of the mailbox say so.
    pub fn events_of(&self, first: Date, last: Date) -> Vec<&Event> {
        let zone = self.calendar.clock.zone();
        let to = dates::midnight(dates::add_days(last, 1), &zone);
        let from = dates::midnight(first, &zone);
        // A whole day may be counted from the midnight of somewhere else.
        let margin = |event: &Event| if event.all_day { 14 * 3_600_000 } else { 0 };
        let declined_shown =
            self.outlook.kept(Key::ShowDeclinedEvents) != Some(&Value::Toggle(false));
        let mut events: Vec<&Event> = mondays(first, last)
            .filter_map(|monday| self.calendar.weeks.get(&monday))
            .flat_map(|week| &week.events)
            .filter(|event| {
                let margin = margin(event);
                event.start < to + margin && (event.end > from - margin || event.start >= from)
            })
            .filter(|event| declined_shown || event.standing != Standing::Declined)
            .collect();
        events.sort_by_key(|event| (event.start, std::cmp::Reverse(event.end), &event.remote_id));
        // One that goes on from a week to the next is in both.
        events.dedup_by_key(|event| (event.start, &event.remote_id));
        events
    }

    /// How these days stand.
    pub fn calendar_status(&self, first: Date, last: Date) -> CalendarStatus {
        let weeks: Vec<Option<&Week>> = mondays(first, last)
            .map(|monday| self.calendar.weeks.get(&monday))
            .collect();
        CalendarStatus {
            loading: weeks.iter().flatten().any(|week| week.task.is_some()),
            known: weeks.iter().all(|week| week.is_some_and(|week| week.known)),
            failure: weeks.iter().flatten().find_map(|week| week.failure.clone()),
        }
    }

    /// The next thing the user has to be at, within a week. One that has just started counts.
    pub fn next_event(&self) -> Option<&Event> {
        let today = self.calendar.clock.today();
        let now = self.calendar.clock.now();
        self.events_of(today, dates::add_days(today, 7))
            .into_iter()
            .filter(|event| !event.all_day && !event.cancelled)
            .filter(|event| event.standing != Standing::Declined)
            .find(|event| event.end > now && event.start + STILL_NEXT > now)
    }

    pub fn event_view(&self, remote_id: &str) -> Option<&EventView> {
        self.calendar.details.get(remote_id)
    }

    /// Asks who attends an event and what it is about. What the cache knows is there at once.
    pub fn open_event(&mut self, remote_id: &str, cx: &mut Context<Self>) {
        let Some(account_id) = self.account.as_ref().map(|account| account.id) else {
            return;
        };
        let cached = self.engine.cached_event_details(account_id, remote_id);
        let view = match cached {
            Ok(Some(details)) => EventView::Ready(details),
            _ => EventView::Loading,
        };
        self.calendar.details.insert(remote_id.to_owned(), view);
        cx.notify();
        let (engine, id) = (self.engine.clone(), remote_id.to_owned());
        let work = self.engine_task(cx, async move {
            let details = engine.event_details(account_id, &id).await;
            (id, details)
        });
        self.calendar.details_task = Some(cx.spawn(async move |this, cx| {
            let Some((id, outcome)) = work.await else {
                return;
            };
            _ = this.update(cx, |state, cx| {
                let view = match outcome {
                    Ok(details) => EventView::Ready(details),
                    Err(error) => EventView::Failed(error.to_string()),
                };
                state.calendar.details.insert(id, view);
                cx.notify();
            });
        }));
    }

    /// Whether the user works on this day, as the settings of the mailbox say: Monday to
    /// Friday when they are not known.
    pub fn works_on(&self, date: Date) -> bool {
        let day = date.weekday().to_monday_zero_offset();
        let key = match day {
            0 => Key::WorksMonday,
            1 => Key::WorksTuesday,
            2 => Key::WorksWednesday,
            3 => Key::WorksThursday,
            4 => Key::WorksFriday,
            5 => Key::WorksSaturday,
            _ => Key::WorksSunday,
        };
        match self.outlook.kept(key) {
            Some(Value::Toggle(works)) => *works,
            _ => day < 5,
        }
    }

    /// From when to when the user works, in minutes after midnight.
    pub fn work_hours(&self) -> (i32, i32) {
        let minutes = |key, unknown| match self.outlook.kept(key) {
            Some(Value::Number(minutes)) => i32::try_from(*minutes).unwrap_or(unknown),
            _ => unknown,
        };
        let (start, end) = (
            minutes(Key::WorkStarts, 8 * 60),
            minutes(Key::WorkEnds, 18 * 60),
        );
        if start < end {
            (start, end)
        } else {
            (0, 24 * 60)
        }
    }

    /// The first day of the week `date` is in, as the settings of the mailbox count it.
    pub fn first_day_of_week(&self, date: Date) -> Date {
        let first = match self.outlook.kept(Key::WeekStart) {
            Some(Value::Choice(word)) => match *word {
                "tuesday" => 1,
                "wednesday" => 2,
                "thursday" => 3,
                "friday" => 4,
                "saturday" => 5,
                "sunday" => 6,
                _ => 0,
            },
            _ => 0,
        };
        let day = i64::from(date.weekday().to_monday_zero_offset());
        dates::add_days(date, -(day - first).rem_euclid(7))
    }

    /// Reads the settings the calendar follows, unless they are known already.
    fn read_calendar_settings(&mut self, cx: &mut Context<Self>) {
        let asked =
            self.outlook.is_known(Area::Calendar) || self.outlook.failure(Area::Calendar).is_some();
        if self.connected && !asked {
            self.read_areas(vec![Area::Calendar], cx);
        }
    }
}

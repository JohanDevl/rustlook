//! The calendar in the cache.

use rustlook_store::{Attendee, Event, EventDetails, Recipient, Store};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
const WEEK: i64 = 7 * DAY;
/// 2027-01-11T00:00:00Z, a Monday.
const MONDAY: i64 = 1_799_625_600_000;

fn event(remote_id: &str, start: i64, end: i64) -> Event {
    Event {
        remote_id: remote_id.into(),
        subject: format!("Event {remote_id}"),
        start,
        end,
        organizer: Recipient::new("Ada Lovelace", "ada@example.com"),
        ..Event::default()
    }
}

fn calendar() -> (Store, i64) {
    let store = Store::open_in_memory().unwrap();
    let account = store.upsert_account("me@example.com", "Me").unwrap().id;
    (store, account)
}

fn ids(store: &Store, account: i64, from: i64, to: i64) -> Vec<String> {
    let cached = store.events(account, from, to).unwrap();
    cached.events.into_iter().map(|it| it.remote_id).collect()
}

#[test]
fn a_week_comes_back_in_order_and_says_when_it_was_read() {
    let (store, account) = calendar();
    let week = (MONDAY, MONDAY + WEEK);
    let late = event("late", MONDAY + 15 * HOUR, MONDAY + 16 * HOUR);
    let early = event("early", MONDAY + 9 * HOUR, MONDAY + 10 * HOUR);
    store
        .replace_events(account, week, &[late.clone(), early.clone()], 42)
        .unwrap();
    let cached = store.events(account, week.0, week.1).unwrap();
    assert_eq!(cached.events, [early, late]);
    assert_eq!(cached.fetched_at, Some(42));
    let day = store.events(account, MONDAY, MONDAY + DAY).unwrap();
    assert_eq!(day.fetched_at, Some(42), "a day of a week that was read");
    let next = store.events(account, week.1, week.1 + WEEK).unwrap();
    assert_eq!(next.fetched_at, None, "nobody looked there");
}

#[test]
fn what_the_server_has_takes_the_place_of_what_was_known() {
    let (store, account) = calendar();
    let week = (MONDAY, MONDAY + WEEK);
    let next = (MONDAY + WEEK, MONDAY + 2 * WEEK);
    let across = event("across", MONDAY + WEEK - HOUR, MONDAY + WEEK + HOUR);
    let gone = event("gone", MONDAY, MONDAY + HOUR);
    let point = event("point", MONDAY + WEEK, MONDAY + WEEK);
    store
        .replace_events(account, week, &[gone, across.clone()], 1)
        .unwrap();
    store
        .replace_events(account, next, &[across.clone(), point], 2)
        .unwrap();
    assert_eq!(ids(&store, account, week.0, week.1), ["gone", "across"]);
    assert_eq!(ids(&store, account, next.0, next.1), ["across", "point"]);
    store.replace_events(account, week, &[across], 3).unwrap();
    assert_eq!(
        ids(&store, account, week.0, week.1),
        ["across"],
        "neither kept once it is gone, nor there twice"
    );
    assert_eq!(ids(&store, account, next.0, next.1), ["across", "point"]);
}

#[test]
fn occurrences_that_share_an_id_are_all_kept() {
    let (store, account) = calendar();
    let week = (MONDAY, MONDAY + WEEK);
    let occurrences = [0, 1, 2].map(|day| {
        let start = MONDAY + day * DAY + 9 * HOUR;
        event("series", start, start + HOUR)
    });
    store
        .replace_events(account, week, &occurrences, 1)
        .unwrap();
    assert_eq!(ids(&store, account, week.0, week.1).len(), 3);
}

#[test]
fn the_details_of_an_event_last_as_long_as_it_does() {
    let (store, account) = calendar();
    let week = (MONDAY, MONDAY + WEEK);
    let kept = event("kept", MONDAY, MONDAY + HOUR);
    let details = EventDetails {
        attendees: vec![Attendee {
            person: Recipient::new("Grace Hopper", "grace@example.com"),
            ..Attendee::default()
        }],
        notes: "Agenda".into(),
        ..EventDetails::default()
    };
    store
        .replace_events(account, week, std::slice::from_ref(&kept), 1)
        .unwrap();
    store.set_event_details(account, "kept", &details).unwrap();
    store.replace_events(account, week, &[kept], 2).unwrap();
    assert_eq!(store.event_details(account, "kept").unwrap(), Some(details));
    store.replace_events(account, week, &[], 3).unwrap();
    assert_eq!(store.event_details(account, "kept").unwrap(), None);
}

#[test]
fn events_long_gone_leave_the_cache() {
    let (store, account) = calendar();
    let (week, next) = ((MONDAY, MONDAY + WEEK), (MONDAY + WEEK, MONDAY + 2 * WEEK));
    let old = event("old", MONDAY, MONDAY + HOUR);
    let new = event("new", next.0, next.0 + HOUR);
    store.replace_events(account, week, &[old], 1).unwrap();
    store.replace_events(account, next, &[new], 1).unwrap();
    assert_eq!(store.purge_events_before(next.0).unwrap(), 1);
    assert_eq!(ids(&store, account, week.0, next.1), ["new"]);
    let emptied = store.events(account, week.0, week.1).unwrap();
    assert_eq!(emptied.fetched_at, None, "no longer known to be free");
}

#[test]
fn the_calendar_of_an_account_is_its_own() {
    let (store, account) = calendar();
    let other = store.upsert_account("you@example.com", "You").unwrap().id;
    let week = (MONDAY, MONDAY + WEEK);
    let mine = event("mine", MONDAY, MONDAY + HOUR);
    store.replace_events(account, week, &[mine], 1).unwrap();
    store.replace_events(other, week, &[], 1).unwrap();
    assert_eq!(ids(&store, account, week.0, week.1), ["mine"]);
    assert!(ids(&store, other, week.0, week.1).is_empty());
}

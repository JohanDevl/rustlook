//! The calendar of the mailbox: what is in it between two moments, and one event in full.
//!
//! `GetCalendarView` gives what an agenda shows. The server repeats recurring events itself:
//! every occurrence comes as an item of its own. Who attends and what the event is about are
//! only in `GetCalendarEvent`, asked when an event is opened.
//!
//! Only the main calendar of the mailbox is read. Like for invitations, whatever the server
//! leaves out is not known, never an error, as long as an event says when it takes place.

use serde_json::{Value, json};

use crate::bridge::Bridge;
use crate::error::BridgeError;
use crate::owa::ews::{check_flat_answer, distinguished_folder, envelope};
use crate::owa::items::Person;
use crate::owa::meetings::{
    self, Standing, date, first_item, flag, get_calendar_event_request, join_url, location,
    organizer, own_standing, person, recurring, text,
};
use crate::owa::service_request;
use crate::request::Request;

/// How the time of an event shows to others.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Busy {
    Free,
    Tentative,
    /// Busy, or not known.
    #[default]
    Busy,
    Away,
    /// Working, but not at the usual place.
    Elsewhere,
}

/// An event of the calendar, or one occurrence of a recurring one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub subject: String,
    /// Unix milliseconds.
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub recurring: bool,
    pub cancelled: bool,
    /// Whether others take part, as opposed to a note to oneself.
    pub meeting: bool,
    pub busy: Busy,
    pub standing: Standing,
    pub location: String,
    pub organizer: Person,
    /// Where to join the meeting, when the server says. It comes from the organizer.
    pub join_url: Option<String>,
}

/// Somebody invited to an event, with their answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Attendee {
    pub person: Person,
    pub optional: bool,
    pub standing: Standing,
}

/// The text the organizer wrote in the event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notes {
    Html(String),
    Text(String),
}

/// What only the event itself says, not the agenda.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EventDetails {
    pub attendees: Vec<Attendee>,
    pub location: String,
    pub organizer: Person,
    pub join_url: Option<String>,
    pub notes: Option<Notes>,
}

/// Asks for the events that touch the time from `from` to `to`, in Unix milliseconds.
pub fn get_calendar_view_request(from: i64, to: i64) -> Result<Request, BridgeError> {
    let body = json!({
        "CalendarId": {
            "__type": "TargetFolderId:#Exchange",
            "BaseFolderId": distinguished_folder("calendar"),
        },
        "RangeStart": range_date(from)?,
        "RangeEnd": range_date(to)?,
    });
    Ok(service_request(
        "GetCalendarView",
        envelope("GetCalendarView", body),
        true,
    ))
}

/// The dates of the range have no offset: they are read in the time zone of the header, UTC.
fn range_date(millis: i64) -> Result<String, BridgeError> {
    jiff::Timestamp::from_millisecond(millis)
        .map(|timestamp| timestamp.strftime("%Y-%m-%dT%H:%M:%S.000").to_string())
        .map_err(|_| BridgeError::protocol(format!("{millis} is not a date")))
}

/// Reads the answer of [`get_calendar_view_request`].
pub fn parse_calendar_view(answer: &Value) -> Result<Vec<Event>, BridgeError> {
    check_flat_answer(answer)?;
    let items = match answer.pointer("/Body/Items") {
        Some(Value::Array(items)) => items.as_slice(),
        Some(Value::Null) => &[],
        // Not the same as an empty calendar.
        _ => return Err(BridgeError::Decode("the answer has no events".into())),
    };
    // The rule of a recurring event, whose occurrences are listed on their own.
    let listed: Vec<&Value> = items
        .iter()
        .filter(|item| text(item, "CalendarItemType") != "RecurringMaster")
        .collect();
    let events: Vec<Event> = listed.iter().filter_map(|item| event(item)).collect();
    if events.len() < listed.len() {
        tracing::warn!(
            unreadable = listed.len() - events.len(),
            "events without an id or a date"
        );
        if events.is_empty() {
            return Err(BridgeError::Decode("no event could be read".into()));
        }
    }
    Ok(events)
}

fn event(item: &Value) -> Option<Event> {
    let start = date(item, "Start")?;
    let id = item.pointer("/ItemId/Id")?.as_str()?;
    Some(Event {
        id: id.to_owned(),
        subject: text(item, "Subject").trim().to_owned(),
        start,
        end: date(item, "End").unwrap_or(start).max(start),
        all_day: flag(item, "IsAllDayEvent") == Some(true),
        recurring: recurring(item),
        cancelled: flag(item, "IsCancelled") == Some(true),
        meeting: flag(item, "IsMeeting") == Some(true),
        busy: match text(item, "FreeBusyType") {
            "Free" => Busy::Free,
            "Tentative" => Busy::Tentative,
            "OOF" => Busy::Away,
            "WorkingElsewhere" => Busy::Elsewhere,
            _ => Busy::Busy,
        },
        standing: event_standing(item),
        location: location(item),
        organizer: organizer(item),
        join_url: join_url(item),
    })
}

fn event_standing(item: &Value) -> Standing {
    if flag(item, "IsOrganizer") == Some(true) {
        Standing::Organizer
    } else {
        own_standing(item)
    }
}

/// Reads the answer of [`get_calendar_event_request`].
pub fn parse_event_details(answer: &Value) -> Result<EventDetails, BridgeError> {
    let item = first_item(answer)?;
    let invited = |key: &str, optional: bool| {
        let listed = item.get(key).and_then(Value::as_array);
        listed
            .into_iter()
            .flatten()
            .map(move |attendee| Attendee {
                person: person(attendee),
                optional,
                standing: meetings::standing(text(attendee, "ResponseType")),
            })
            .filter(|attendee| *attendee.person.name != *"" || *attendee.person.address != *"")
            .collect::<Vec<_>>()
    };
    let mut attendees = invited("RequiredAttendees", false);
    attendees.extend(invited("OptionalAttendees", true));
    let notes = item.get("Body").and_then(|body| {
        let value = text(body, "Value");
        (!value.trim().is_empty()).then(|| match text(body, "BodyType") {
            "Text" => Notes::Text(value.to_owned()),
            _ => Notes::Html(value.to_owned()),
        })
    });
    Ok(EventDetails {
        attendees,
        location: location(item),
        organizer: organizer(item),
        join_url: join_url(item),
        notes,
    })
}

/// What is in the calendar between two moments, in Unix milliseconds.
pub async fn view(bridge: &dyn Bridge, from: i64, to: i64) -> Result<Vec<Event>, BridgeError> {
    let answer = bridge.send(get_calendar_view_request(from, to)?).await?;
    parse_calendar_view(&answer.body)
}

/// Who attends an event, and what it is about.
pub async fn details(bridge: &dyn Bridge, id: &str) -> Result<EventDetails, BridgeError> {
    let answer = bridge.send(get_calendar_event_request(id)).await?;
    parse_event_details(&answer.body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::MockBridge;
    use crate::owa::tests::fixture;
    use crate::request::Response;

    /// 2027-01-11T00:00:00Z, a Monday.
    const MONDAY: i64 = 1_799_625_600_000;
    const HOUR: i64 = 3_600_000;

    fn view_of(items: Value) -> Value {
        json!({"Body": {"ResponseClass": "Success", "ResponseCode": "NoError", "Items": items}})
    }

    #[tokio::test]
    async fn a_week_is_asked_in_utc_and_read_as_events() {
        let bridge = MockBridge::new(|request| {
            assert_eq!(request.headers["Action"], "GetCalendarView");
            assert!(request.idempotent && request.with_session);
            let body = &request.body.as_ref().unwrap()["Body"];
            assert_eq!(body["CalendarId"]["BaseFolderId"]["Id"], "calendar");
            assert_eq!(body["RangeStart"], "2027-01-11T00:00:00.000");
            assert_eq!(body["RangeEnd"], "2027-01-18T00:00:00.000");
            Ok(Response::ok(fixture("get-calendar-view.json")))
        });
        let events = view(&bridge, MONDAY, MONDAY + 7 * 24 * HOUR).await.unwrap();
        let subjects: Vec<&str> = events.iter().map(|event| event.subject.as_str()).collect();
        assert_eq!(
            subjects,
            [
                "Revue du plan de livraison",
                "Point hebdomadaire",
                "Congés",
                "Atelier annulé"
            ],
            "the rule of the series is not an event"
        );
        let review = &events[0];
        assert_eq!(review.start, MONDAY + 13 * HOUR);
        assert_eq!(review.end, MONDAY + 14 * HOUR);
        assert_eq!(review.location, "Salle Turing");
        assert_eq!(review.organizer.address, "grace.hopper@example.com");
        assert_eq!(review.standing, Standing::Tentative);
        assert_eq!(review.busy, Busy::Tentative);
        assert!(review.meeting && !review.recurring && !review.all_day);
        assert_eq!(
            review.join_url.as_deref(),
            Some("https://teams.microsoft.com/l/meetup-join/example")
        );
        assert!(events[1].recurring);
        assert_eq!(events[1].standing, Standing::Organizer);
        assert!(events[2].all_day && !events[2].meeting);
        assert_eq!(events[2].busy, Busy::Away);
        assert!(events[3].cancelled);
    }

    #[test]
    fn an_empty_calendar_is_not_an_answer_without_events() {
        assert_eq!(parse_calendar_view(&view_of(json!([]))).unwrap(), []);
        assert_eq!(parse_calendar_view(&view_of(json!(null))).unwrap(), []);
        let without = json!({"Body": {"ResponseClass": "Success"}});
        assert!(parse_calendar_view(&without).is_err());
        let refused =
            json!({"Body": {"ResponseClass": "Error", "ResponseCode": "ErrorAccessDenied"}});
        let error = parse_calendar_view(&refused).unwrap_err();
        assert!(
            matches!(&error, BridgeError::Service { code, .. } if code == "ErrorAccessDenied"),
            "{error}"
        );
    }

    #[test]
    fn an_event_that_does_not_say_when_is_left_out_but_not_all_of_them() {
        let good = json!({"ItemId": {"Id": "a"}, "Start": "2027-01-11T09:00:00"});
        let bad = json!({"ItemId": {"Id": "b"}, "Subject": "?"});
        let events = parse_calendar_view(&view_of(json!([good, bad]))).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(
            (events[0].start, events[0].end),
            (MONDAY + 9 * HOUR, MONDAY + 9 * HOUR),
            "a date without an offset is in UTC, and an event without an end has no length"
        );
        assert!(parse_calendar_view(&view_of(json!([bad]))).is_err());
    }

    #[tokio::test]
    async fn an_opened_event_says_who_attends_and_what_it_is_about() {
        let bridge = MockBridge::new(|request| {
            assert_eq!(request.headers["Action"], "GetCalendarEvent");
            let mut answer = fixture("get-calendar-event.json");
            let item = answer
                .pointer_mut("/Body/ResponseMessages/Items/0/Items/0")
                .and_then(Value::as_object_mut)
                .unwrap();
            let mailbox =
                |name: &str, address: &str| json!({"Name": name, "EmailAddress": address});
            item.insert(
                "RequiredAttendees".into(),
                json!([
                    {"Mailbox": mailbox("Ada Lovelace", "ada@example.com"), "ResponseType": "Accept"},
                    {"Mailbox": {}},
                ]),
            );
            item.insert(
                "OptionalAttendees".into(),
                json!([{"Mailbox": mailbox("Alan Turing", "alan@example.com"), "ResponseType": "Unknown"}]),
            );
            item.insert(
                "Body".into(),
                json!({"BodyType": "HTML", "Value": "<p>Ordre du jour</p>"}),
            );
            Ok(Response::ok(answer))
        });
        let details = details(&bridge, "event").await.unwrap();
        let people: Vec<(&str, bool, Standing)> = details
            .attendees
            .iter()
            .map(|it| (it.person.name.as_str(), it.optional, it.standing))
            .collect();
        assert_eq!(
            people,
            [
                ("Ada Lovelace", false, Standing::Accepted),
                ("Alan Turing", true, Standing::Unanswered)
            ]
        );
        assert_eq!(details.location, "Salle Turing");
        assert_eq!(
            details.notes,
            Some(Notes::Html("<p>Ordre du jour</p>".into()))
        );
    }

    #[test]
    fn an_event_that_only_says_little_still_opens() {
        let details = parse_event_details(&fixture("get-calendar-event.json")).unwrap();
        assert!(details.attendees.is_empty() && details.notes.is_none());
        assert_eq!(details.organizer.name, "Grace Hopper");
    }
}

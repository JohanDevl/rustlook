//! The meeting behind a message: invitations, answers to them and cancellations.
//!
//! What a message is about is told by its class (`IPM.Schedule.Meeting.Request`...) or its
//! `__type`. The details of the meeting are asked in calls of their own, never with the body:
//! if Outlook Web refused them, the message would still open.
//!
//! The details use a whole base shape rather than a list of properties, so that no property
//! name has to be guessed: whatever Outlook Web leaves out is simply not known. `GetItem`
//! never says where a meeting takes place, even when asked: `GetCalendarEvent` does, which
//! reads the meeting in the calendar.

use serde_json::{Value, json};

use crate::bridge::Bridge;
use crate::error::BridgeError;
use crate::owa::ews::{envelope, item_id, parse_date, response_message};
use crate::owa::items::{Person, RawMailbox};
use crate::owa::service_request;
use crate::request::Request;

/// What a message is to a calendar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ItemKind {
    /// Mail like any other.
    #[default]
    Message,
    /// An invitation, or the new version of one.
    Request,
    /// Somebody's answer to an invitation.
    Response,
    /// The meeting is called off.
    Cancellation,
}

/// What an item of a list or of `GetItem` is. `None` when the item does not say.
pub fn kind_of(item: &Value) -> Option<ItemKind> {
    let text = |key: &str| item.get(key).and_then(Value::as_str);
    kind_of_class(text("ItemClass")).or_else(|| {
        let name = text("__type")?;
        Some(if name.starts_with("MeetingRequest") {
            ItemKind::Request
        } else if name.starts_with("MeetingResponse") {
            ItemKind::Response
        } else if name.starts_with("MeetingCancellation") {
            ItemKind::Cancellation
        } else {
            ItemKind::Message
        })
    })
}

/// The same from the class alone, which is all the search gives.
pub fn kind_of_class(class: Option<&str>) -> Option<ItemKind> {
    let class = class.filter(|class| !class.is_empty())?.to_lowercase();
    let is = |family: &str| {
        class
            .strip_prefix(family)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    Some(if is("ipm.schedule.meeting.request") {
        ItemKind::Request
    } else if is("ipm.schedule.meeting.resp") {
        ItemKind::Response
    } else if is("ipm.schedule.meeting.canceled") {
        ItemKind::Cancellation
    } else {
        ItemKind::Message
    })
}

/// How Outlook Web numbers following a meeting, among the ways to attend one.
pub(crate) const FOLLOW: u64 = 3;

/// Where someone stands with a meeting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Standing {
    /// No answer yet, or not known.
    #[default]
    Unanswered,
    Organizer,
    Accepted,
    Tentative,
    /// Not attending, but kept posted. To the organizer, a tentative answer.
    Followed,
    Declined,
}

pub(super) fn standing(word: &str) -> Standing {
    match word {
        "Organizer" => Standing::Organizer,
        "Accept" => Standing::Accepted,
        "Tentative" => Standing::Tentative,
        "Decline" => Standing::Declined,
        _ => Standing::Unanswered,
    }
}

/// What may be done with the message, as Outlook Web lists it (`ResponseObjects`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Possible {
    pub answer: bool,
    pub propose_time: bool,
    /// Following the meeting without attending it.
    pub follow: bool,
    /// Taking a meeting that was called off out of the calendar.
    pub remove: bool,
}

/// A meeting, as the message about it and the calendar tell it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MeetingDetails {
    pub kind: ItemKind,
    /// Unix milliseconds.
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub all_day: bool,
    pub recurring: bool,
    pub location: String,
    pub organizer: Person,
    /// The answer the owner of the mailbox gave. In an answer somebody sent: theirs.
    pub standing: Standing,
    /// A newer version of the invitation was sent since.
    pub out_of_date: bool,
    /// What else is in the calendar at that time.
    pub conflicts: Vec<String>,
    /// How many there are, which may be more than those named.
    pub conflict_count: usize,
    /// The new time somebody proposes in their answer.
    pub proposed: Option<(i64, i64)>,
    /// Where to join the meeting, when the server says. It comes from the organizer.
    pub join_url: Option<String>,
    pub possible: Possible,
    /// The meeting in the calendar.
    pub calendar_item: Option<String>,
}

/// Asks for everything the server tells of an item.
pub fn get_meeting_request(id: &str) -> Request {
    let body = json!({
        "ItemShape": {
            "__type": "ItemResponseShape:#Exchange",
            "BaseShape": "AllProperties",
            "BodyType": "Text",
        },
        "ItemIds": [item_id(id)],
    });
    service_request("GetItem", envelope("GetItem", body), true)
}

/// Asks for a meeting of the calendar.
pub fn get_calendar_event_request(id: &str) -> Request {
    let body = json!({
        "EventIds": [item_id(id)],
        "ItemShape": {
            "__type": "ItemResponseShape:#Exchange",
            "BaseShape": "AllProperties",
        },
    });
    service_request("GetCalendarEvent", envelope("GetCalendarEvent", body), true)
}

pub(super) fn text<'a>(item: &'a Value, key: &str) -> &'a str {
    item.get(key).and_then(Value::as_str).unwrap_or_default()
}

pub(super) fn flag(item: &Value, key: &str) -> Option<bool> {
    item.get(key).and_then(Value::as_bool)
}

pub(super) fn date(item: &Value, key: &str) -> Option<i64> {
    parse_date(text(item, key))
}

/// The places of a meeting, by name. A link is no place: it is where to join online.
pub(super) fn location(item: &Value) -> String {
    let name = |place: &Value| {
        let name = place
            .as_str()
            .or_else(|| place.get("DisplayName")?.as_str())?
            .trim();
        let link = name.starts_with("https://") || name.starts_with("http://");
        (!name.is_empty() && !link).then(|| name.to_owned())
    };
    let listed = item.get("Locations").and_then(Value::as_array);
    let names: Vec<String> = listed.into_iter().flatten().filter_map(name).collect();
    if names.is_empty() {
        item.get("Location").and_then(name).unwrap_or_default()
    } else {
        names.join("; ")
    }
}

pub(super) fn organizer(item: &Value) -> Person {
    item.get("Organizer").map(person).unwrap_or_default()
}

/// Who a `{"Mailbox": {...}}` stands for.
pub(super) fn person(item: &Value) -> Person {
    item.get("Mailbox")
        .and_then(|mailbox| serde_json::from_value::<RawMailbox>(mailbox.clone()).ok())
        .map(Person::from)
        .unwrap_or_default()
}

pub(super) fn recurring(item: &Value) -> bool {
    flag(item, "IsRecurring") == Some(true)
        || item.get("Recurrence").is_some_and(Value::is_object)
        || matches!(
            text(item, "CalendarItemType"),
            "Occurrence" | "Exception" | "RecurringMaster"
        )
}

/// The subjects of what else is in the calendar at that time, and how many there are.
fn conflicts(item: &Value) -> Option<(Vec<String>, usize)> {
    let listed = item.get("ConflictingMeetings");
    // A list of its own, or the EWS array wrapped in an object.
    let listed = listed
        .and_then(Value::as_array)
        .or_else(|| listed?.get("Items")?.as_array());
    let count = item.get("ConflictingMeetingCount").and_then(Value::as_u64);
    if listed.is_none() && count.is_none() {
        return None;
    }
    let names: Vec<String> = listed
        .into_iter()
        .flatten()
        .map(|meeting| text(meeting, "Subject").trim().to_owned())
        .filter(|subject| !subject.is_empty())
        .collect();
    let count = count
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or_default()
        .max(listed.map_or(0, Vec::len));
    Some((names, count))
}

fn possible(item: &Value, details: &MeetingDetails) -> Possible {
    let may_propose = flag(item, "AllowNewTimeProposal") != Some(false) && !details.recurring;
    if let Some(objects) = item.get("ResponseObjects").and_then(Value::as_array) {
        let offers = |name: &str| {
            objects
                .iter()
                .any(|object| text(object, "__type").starts_with(name))
        };
        let answer = details.kind == ItemKind::Request && offers("AcceptItem");
        return Possible {
            answer,
            propose_time: answer && may_propose,
            // Only the calendar says it.
            follow: false,
            remove: details.kind == ItemKind::Cancellation && offers("RemoveItem"),
        };
    }
    // The server does not list them: what an invitation usually allows.
    let answer = details.kind == ItemKind::Request
        && !details.out_of_date
        && details.standing != Standing::Organizer;
    Possible {
        answer,
        propose_time: answer && may_propose,
        follow: false,
        remove: details.kind == ItemKind::Cancellation,
    }
}

/// Reads the answer of [`get_meeting_request`] for a message about a meeting.
pub fn parse_meeting(answer: &Value) -> Result<MeetingDetails, BridgeError> {
    let item = first_item(answer)?;
    let kind = kind_of(item).unwrap_or_default();
    if kind == ItemKind::Message {
        return Err(BridgeError::Decode(
            "the message is not about a meeting".into(),
        ));
    }
    let mut details = MeetingDetails {
        kind,
        start: date(item, "Start"),
        end: date(item, "End"),
        all_day: flag(item, "IsAllDayEvent") == Some(true),
        recurring: recurring(item),
        location: location(item),
        organizer: organizer(item),
        standing: match kind {
            ItemKind::Response => sent_standing(item),
            _ => own_standing(item),
        },
        out_of_date: flag(item, "IsOutOfDate") == Some(true),
        proposed: date(item, "ProposedStart").zip(date(item, "ProposedEnd")),
        join_url: join_url(item),
        calendar_item: item
            .pointer("/AssociatedCalendarItemId/Id")
            .and_then(Value::as_str)
            .map(str::to_owned),
        ..MeetingDetails::default()
    };
    (details.conflicts, details.conflict_count) = conflicts(item).unwrap_or_default();
    details.possible = possible(item, &details);
    Ok(details)
}

pub(super) fn first_item(answer: &Value) -> Result<&Value, BridgeError> {
    response_message(answer)?
        .pointer("/Items/0")
        .ok_or_else(|| BridgeError::Decode("the answer has no item".into()))
}

pub(super) fn own_standing(item: &Value) -> Standing {
    let known = match standing(text(item, "MyResponseType")) {
        Standing::Unanswered => standing(text(item, "ResponseType")),
        known => known,
    };
    if known == Standing::Tentative && followed(item) {
        Standing::Followed
    } else {
        known
    }
}

/// Whether a tentative answer was to follow the meeting. Outlook Web reads it in either
/// property, which are left out of a meeting that has none.
fn followed(item: &Value) -> bool {
    ["Attendance", "ResponseMode"]
        .iter()
        .filter_map(|key| item.get(key))
        .any(|mode| mode.as_u64() == Some(FOLLOW) || mode.as_str() == Some("Follow"))
}

/// The answer somebody sent. The class of the message says it too.
fn sent_standing(item: &Value) -> Standing {
    match standing(text(item, "ResponseType")) {
        Standing::Unanswered => {
            let class = text(item, "ItemClass").to_lowercase();
            if class.ends_with(".pos") {
                Standing::Accepted
            } else if class.ends_with(".tent") {
                Standing::Tentative
            } else if class.ends_with(".neg") {
                Standing::Declined
            } else {
                Standing::Unanswered
            }
        }
        known => known,
    }
}

pub(super) fn join_url(item: &Value) -> Option<String> {
    ["OnlineMeetingJoinUrl", "JoinOnlineMeetingUrl"]
        .iter()
        .map(|key| text(item, key))
        .find(|url| !url.is_empty())
        .map(str::to_owned)
}

/// What the calendar knows better than the message: the answer given since, maybe from
/// another device, and what else is there at that time.
fn complete(details: &mut MeetingDetails, calendar_item: &Value) {
    if details.kind != ItemKind::Response {
        match own_standing(calendar_item) {
            Standing::Unanswered => {}
            known => details.standing = known,
        }
    }
    if let Some((names, count)) = conflicts(calendar_item) {
        (details.conflicts, details.conflict_count) = (names, count);
    }
    if details.join_url.is_none() {
        details.join_url = join_url(calendar_item);
    }
    if details.location.is_empty() {
        details.location = location(calendar_item);
    }
    details.recurring |= recurring(calendar_item);
    if details.recurring || flag(calendar_item, "AllowNewTimeProposal") == Some(false) {
        details.possible.propose_time = false;
    }
    details.possible.follow =
        details.possible.answer && flag(calendar_item, "IsFollowableMeeting") == Some(true);
}

/// The meeting a message is about.
pub async fn meeting(bridge: &dyn Bridge, id: &str) -> Result<MeetingDetails, BridgeError> {
    let answer = bridge.send(get_meeting_request(id)).await?;
    let mut details = parse_meeting(&answer.body)?;
    if let Some(calendar_item) = details.calendar_item.clone() {
        // The message alone is enough to show the meeting: one that was declined or removed
        // is no longer in the calendar.
        let found = bridge
            .send(get_calendar_event_request(&calendar_item))
            .await;
        match found.as_ref().map(|answer| first_item(&answer.body)) {
            Ok(Ok(item)) => complete(&mut details, item),
            Ok(Err(error)) => tracing::debug!(%error, "the calendar does not have the meeting"),
            Err(error) => tracing::debug!(%error, "the calendar could not be read"),
        }
    }
    Ok(details)
}

/// Where the owner of the mailbox stands with a meeting of the calendar.
pub async fn calendar_standing(
    bridge: &dyn Bridge,
    calendar_item: &str,
) -> Result<Standing, BridgeError> {
    let answer = bridge
        .send(get_calendar_event_request(calendar_item))
        .await?;
    Ok(own_standing(first_item(&answer.body)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::MockBridge;
    use crate::owa::tests::fixture;
    use crate::request::Response;

    /// The answer for one item, made of the invitation of the fixture with some changes.
    fn changed(changes: Value) -> Value {
        changed_in("get-meeting-request.json", changes)
    }

    /// The same for the meeting in the calendar.
    fn changed_event(changes: Value) -> Value {
        changed_in("get-calendar-event.json", changes)
    }

    fn changed_in(name: &str, changes: Value) -> Value {
        let mut answer = fixture(name);
        let item = answer
            .pointer_mut("/Body/ResponseMessages/Items/0/Items/0")
            .and_then(Value::as_object_mut)
            .unwrap();
        for (key, value) in changes.as_object().unwrap() {
            item.insert(key.clone(), value.clone());
        }
        answer
    }

    #[test]
    fn the_class_or_the_type_tells_what_a_message_is() {
        for (item, kind) in [
            (json!({"ItemClass": "IPM.Note"}), Some(ItemKind::Message)),
            (
                json!({"ItemClass": "IPM.Schedule.Meeting.Request"}),
                Some(ItemKind::Request),
            ),
            (
                json!({"ItemClass": "IPM.Schedule.Meeting.Resp.Tent"}),
                Some(ItemKind::Response),
            ),
            (
                json!({"ItemClass": "IPM.Schedule.Meeting.Canceled"}),
                Some(ItemKind::Cancellation),
            ),
            // Somebody forwarded the invitation: only news of it.
            (
                json!({"ItemClass": "IPM.Schedule.Meeting.Notification.Forward"}),
                Some(ItemKind::Message),
            ),
            (
                json!({"__type": "MeetingRequest:#Exchange"}),
                Some(ItemKind::Request),
            ),
            (
                json!({"__type": "MeetingCancellationMessageType:#Exchange"}),
                Some(ItemKind::Cancellation),
            ),
            (
                json!({"__type": "Message:#Exchange"}),
                Some(ItemKind::Message),
            ),
            (json!({"Subject": "?"}), None),
        ] {
            assert_eq!(kind_of(&item), kind, "{item}");
        }
    }

    #[test]
    fn an_invitation_is_read_with_its_time_its_place_and_what_may_be_done() {
        let meeting = parse_meeting(&fixture("get-meeting-request.json")).unwrap();
        assert_eq!(meeting.kind, ItemKind::Request);
        assert_eq!(meeting.start, parse_date("2026-12-17T13:00:00Z"));
        assert_eq!(meeting.end, parse_date("2026-12-17T14:00:00Z"));
        assert!(!meeting.all_day && !meeting.recurring && !meeting.out_of_date);
        assert_eq!(meeting.location, "", "only the calendar knows the place");
        assert_eq!(meeting.organizer.address, "grace.hopper@example.com");
        assert_eq!(meeting.standing, Standing::Unanswered);
        assert_eq!(meeting.conflicts, ["Point hebdomadaire"]);
        assert_eq!(meeting.conflict_count, 1);
        assert_eq!(
            meeting.possible,
            Possible {
                answer: true,
                propose_time: true,
                follow: false,
                remove: false
            }
        );
        assert!(meeting.calendar_item.is_some());
    }

    #[test]
    fn only_what_the_server_offers_is_possible() {
        let read = |changes: Value| parse_meeting(&changed(changes)).unwrap().possible;
        assert_eq!(read(json!({"ResponseObjects": []})), Possible::default());
        let no_proposal = read(json!({"AllowNewTimeProposal": false}));
        assert!(no_proposal.answer && !no_proposal.propose_time);
        let series = read(json!({"Recurrence": {}}));
        assert!(
            series.answer && !series.propose_time,
            "a series has no one time"
        );
        // Without a list, an invitation can be answered, except by who made it.
        assert!(read(json!({"ResponseObjects": null})).answer);
        assert!(!read(json!({"ResponseObjects": null, "MyResponseType": "Organizer"})).answer);
        assert!(!read(json!({"ResponseObjects": null, "IsOutOfDate": true})).answer);
        let cancelled = read(json!({
            "ItemClass": "IPM.Schedule.Meeting.Canceled",
            "ResponseObjects": [{"__type": "RemoveItem:#Exchange"}],
        }));
        assert!(cancelled.remove && !cancelled.answer);
    }

    #[test]
    fn an_answer_says_what_its_sender_chose_and_the_time_they_propose() {
        let answer = parse_meeting(&changed(json!({
            "ItemClass": "IPM.Schedule.Meeting.Resp.Neg",
            "ResponseType": "Unknown",
            "ProposedStart": "2026-12-18T13:00:00Z",
            "ProposedEnd": "2026-12-18T14:00:00Z",
        })))
        .unwrap();
        assert_eq!(answer.kind, ItemKind::Response);
        assert_eq!(answer.standing, Standing::Declined);
        assert_eq!(
            answer.proposed,
            parse_date("2026-12-18T13:00:00Z").zip(parse_date("2026-12-18T14:00:00Z"))
        );
        assert_eq!(answer.possible, Possible::default());
    }

    #[test]
    fn what_the_server_leaves_out_is_not_known() {
        let bare = json!({"Body": {"ResponseMessages": {"Items": [{
            "ResponseClass": "Success",
            "Items": [{"__type": "MeetingRequest:#Exchange", "Location": {"DisplayName": " Salle B "}}]
        }]}}});
        let meeting = parse_meeting(&bare).unwrap();
        assert_eq!((meeting.start, meeting.end), (None, None));
        assert_eq!(meeting.location, "Salle B");
        assert_eq!(meeting.conflict_count, 0);
        assert!(parse_meeting(&changed(json!({"ItemClass": "IPM.Note"}))).is_err());
    }

    #[test]
    fn the_places_are_named_and_a_link_is_not_one() {
        let place = |item: Value| location(&item);
        assert_eq!(place(json!({"Location": " Salle B "})), "Salle B");
        assert_eq!(
            place(json!({"Location": {"DisplayName": "Salle B"}, "Locations": []})),
            "Salle B"
        );
        assert_eq!(
            place(json!({
                "Location": {"DisplayName": "Salle B"},
                "Locations": [
                    {"DisplayName": "Salle B"},
                    {"DisplayName": "https://teams.microsoft.com/l/meetup-join/x"},
                    {"DisplayName": ""},
                    {"DisplayName": "Salle C"},
                ],
            })),
            "Salle B; Salle C"
        );
        assert_eq!(
            place(json!({"Location": {"DisplayName": "https://example.com"}})),
            ""
        );
    }

    /// Outlook Web with the invitation of the fixture, and `event` in the calendar.
    fn outlook(event: Result<Value, BridgeError>) -> MockBridge {
        let event = std::sync::Mutex::new(Some(event));
        MockBridge::new(move |request| {
            assert!(request.idempotent);
            let body = &request.body.as_ref().unwrap()["Body"];
            match request.headers["Action"].as_str() {
                "GetItem" => {
                    assert_eq!(body["ItemIds"][0]["Id"], "INVITATION");
                    Ok(Response::ok(fixture("get-meeting-request.json")))
                }
                "GetCalendarEvent" => {
                    assert_eq!(body["__type"], "GetCalendarEventRequest:#Exchange");
                    let id = body["EventIds"][0]["Id"].as_str().unwrap();
                    assert!(id.contains("calendar"), "{id}");
                    event.lock().unwrap().take().unwrap().map(Response::ok)
                }
                other => panic!("unexpected call to {other}"),
            }
        })
    }

    #[tokio::test]
    async fn the_calendar_knows_the_place_and_whether_the_meeting_can_be_followed() {
        let read = async |event: Value| meeting(&outlook(Ok(event)), "INVITATION").await.unwrap();
        let known = read(fixture("get-calendar-event.json")).await;
        assert_eq!(known.location, "Salle Turing");
        assert_eq!(known.standing, Standing::Unanswered);
        assert_eq!(known.conflicts, ["Point hebdomadaire"]);
        assert!(known.join_url.is_some());
        assert!(known.possible.answer && known.possible.follow);
        let other = read(changed_event(json!({"IsFollowableMeeting": false}))).await;
        assert!(other.possible.answer && !other.possible.follow);
    }

    #[tokio::test]
    async fn the_calendar_knows_the_answer_given_since() {
        for (changes, standing) in [
            (json!({"ResponseType": "Accept"}), Standing::Accepted),
            (json!({"ResponseType": "Tentative"}), Standing::Tentative),
            (
                json!({"ResponseType": "Tentative", "Attendance": 0}),
                Standing::Tentative,
            ),
            (
                json!({"ResponseType": "Tentative", "Attendance": 3}),
                Standing::Followed,
            ),
            (
                json!({"ResponseType": "Tentative", "ResponseMode": "Follow"}),
                Standing::Followed,
            ),
            (
                json!({"ResponseType": "Accept", "Attendance": 3}),
                Standing::Accepted,
            ),
        ] {
            let bridge = outlook(Ok(changed_event(changes.clone())));
            let meeting = meeting(&bridge, "INVITATION").await.unwrap();
            assert_eq!(meeting.standing, standing, "{changes}");
            assert_eq!(bridge.requests().len(), 2);
        }
    }

    #[tokio::test]
    async fn a_meeting_gone_from_the_calendar_still_shows() {
        let gone = json!({"Body": {"ResponseMessages": {"Items": [
            {"ResponseClass": "Error", "ResponseCode": "ErrorItemNotFound"}
        ]}}});
        for event in [Ok(gone), Err(BridgeError::http(500, "gone", None))] {
            let meeting = meeting(&outlook(event), "INVITATION").await.unwrap();
            assert_eq!(meeting.organizer.address, "grace.hopper@example.com");
            assert!(meeting.possible.answer && !meeting.possible.follow);
        }
    }
}

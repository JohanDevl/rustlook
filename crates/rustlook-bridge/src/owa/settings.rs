//! The settings of the mailbox in Outlook Web: how each area is read and written.
//!
//! The settings live in several places of the service, each with its own pair of calls:
//!
//! - `Get`/`SetMailbox<Something>Configuration`: an `Options` object with one field per
//!   setting. For messages and the calendar, a write only carries what changes; for junk mail
//!   and automatic replies, it carries everything.
//! - `Get`/`UpdateUserConfiguration`: a dictionary kept in a hidden item of the mailbox.
//!   `OWA.UserOptions` has what shapes the window, `OWA.ViewStateConfiguration` its finer
//!   choices, some of them packed as bits of one number.
//!
//! The shapes were read in the public scripts of Outlook Web, and those of the reads were
//! checked on a real mailbox with `rustlook-dev settings-check`. The writes were tried there
//! with `rustlook-dev write-check --settings`, one setting of each area, **except those of the
//! automatic replies**, which stay closed until they are.
//!
//! `GetOwaUserConfiguration` would give most of them at once, but its answer also carries
//! download tokens, so Rustlook never asks for it.

use serde_json::{Map, Value as Json, json};

use crate::bridge::Bridge;
use crate::error::BridgeError;
use crate::owa::ews::{distinguished_folder, envelope, parse_date, response_message};
use crate::owa::{request_header, service_request};
use crate::redact::redact;
use crate::request::Request;
use crate::settings::{Area, Key, Settings, Value};

/// The fields of an area, as the server names them.
pub type Fields = Map<String, Json>;

/// A word of a choice, the number the server keeps for it, and the name some answers have
/// in place of the number.
type Word = (&'static str, i64, &'static str);

/// How the value of a setting is kept in its field.
#[derive(Debug, Clone, Copy)]
enum Codec {
    Toggle,
    /// A toggle kept as one of two numbers: off, on.
    Pair(i64, i64),
    /// A toggle kept as a bit of a number, with whether the bit means on.
    Bit(i64, bool),
    Choice(&'static [Word]),
    /// A choice the server keeps by name: the word, and that name.
    Name(&'static [(&'static str, &'static str)]),
    Number,
    /// Plain text, kept as HTML in this field and as text in the other one.
    Html(&'static str),
    List,
    Moment,
}

const SWIPES: &[Word] = &[
    ("none", 0, "None"),
    ("delete", 1, "Delete"),
    ("archive", 2, "Archive"),
    ("pin", 3, "TogglePin"),
    ("read", 4, "ToggleRead"),
    ("flag", 5, "ToggleFlag"),
];

/// The field a setting is kept in, and how.
fn field(key: Key) -> (&'static str, Codec) {
    use Codec::*;
    match key {
        Key::AfterRemoval => (
            "AfterMoveOrDeleteBehavior",
            Choice(&[
                ("next", 1, "OpenNextItem"),
                ("previous", 0, "OpenPreviousItem"),
                ("list", 2, "ReturnToView"),
            ]),
        ),
        Key::MarkAsRead => (
            "PreviewMarkAsReadBehavior",
            Choice(&[
                ("delayed", 0, "Delayed"),
                ("on_leaving", 1, "OnSelectionChange"),
                ("never", 2, "Never"),
            ]),
        ),
        Key::MarkAsReadDelay => ("PreviewMarkAsReadDelaytime", Number),
        Key::AlwaysShowBcc => ("AlwaysShowBcc", Toggle),
        Key::AlwaysShowFrom => ("AlwaysShowFrom", Toggle),
        Key::ComposeFormat => (
            "DefaultFormat",
            Choice(&[("html", 0, "Html"), ("text", 1, "PlainText")]),
        ),
        Key::EmptyDeletedItems => ("EmptyDeletedItemsOnLogoff", Toggle),
        Key::ReadReceipts => (
            "ReadReceiptResponse",
            Choice(&[
                ("ask", 0, "DoNotAutomaticallySend"),
                ("always", 1, "AlwaysSend"),
                ("never", 2, "NeverSend"),
            ]),
        ),
        Key::AccessibleContent => ("PreferAccessibleContent", Toggle),

        Key::FocusedInbox => ("IsFocusedInboxEnabled", Toggle),
        Key::Density => (
            "DisplayDensityMode",
            Choice(&[
                ("full", 0, "Full"),
                ("medium", 1, "Simple"),
                ("compact", 2, "Compact"),
            ]),
        ),
        Key::Grouping => (
            "GlobalListViewTypeReact",
            Choice(&[
                ("conversations", 0, "Conversation"),
                ("messages", 1, "Message"),
            ]),
        ),
        Key::ConversationOrder => (
            "ConversationSortOrderReact",
            Choice(&[
                ("newest_first", 5, "ChronologicalNewestOnTop"),
                ("newest_last", 9, "ChronologicalNewestOnBottom"),
            ]),
        ),
        Key::SenderFirst => ("ShowSenderOnTopInListView", Toggle),
        Key::MessagePreview => ("ShowPreviewTextInListView", Toggle),
        Key::AttachmentPreviews => ("ShowInlinePreviews", Toggle),
        Key::LinkPreviews => ("LinkPreviewEnabled", Toggle),
        Key::ForgottenAttachments => ("CheckForForgottenAttachments", Toggle),
        Key::ReadingPane => (
            "GlobalReadingPanePositionReact",
            Choice(&[
                ("right", 1, "Right"),
                ("bottom", 2, "Bottom"),
                ("off", 0, "Off"),
            ]),
        ),
        Key::ReplyAll => ("IsReplyAllTheDefaultResponse", Toggle),
        Key::UndoSend => ("MailSendUndoInterval", Number),
        Key::ActionConfirmations => ("ShowNotificationBar", Toggle),
        Key::SuggestedReplies => ("WebSuggestedRepliesEnabledForUser", Toggle),
        Key::Shortcuts => (
            "KeyboardShortcutsMode",
            Choice(&[
                ("outlook", 4, "Owa"),
                ("outlook_com", 0, "Hotmail"),
                ("gmail", 3, "Gmail"),
                ("yahoo", 2, "Yahoo"),
                ("off", 1, "Off"),
            ]),
        ),

        Key::DateHeaders => ("ListViewBitFlags", Bit(2, false)),
        Key::SenderPictures => ("ListViewBitFlags", Bit(8, false)),
        Key::KeepUnreadInFilter => ("ListViewBitFlags", Bit(64, false)),
        Key::ShowFavorites => ("ListViewBitFlags", Bit(16384, false)),
        Key::SwipeLeft => ("MailLeftSwipeAction", Choice(SWIPES)),
        Key::SwipeRight => ("MailRightSwipeAction", Choice(SWIPES)),
        Key::KeepNotifications => ("AccessibilityBitFlags", Bit(2, true)),

        Key::WeekStart => (
            "WeekStartDay",
            Choice(&[
                ("monday", 1, "Monday"),
                ("tuesday", 2, "Tuesday"),
                ("wednesday", 3, "Wednesday"),
                ("thursday", 4, "Thursday"),
                ("friday", 5, "Friday"),
                ("saturday", 6, "Saturday"),
                ("sunday", 0, "Sunday"),
            ]),
        ),
        Key::WorksSunday => ("WorkDays", Bit(1, true)),
        Key::WorksMonday => ("WorkDays", Bit(2, true)),
        Key::WorksTuesday => ("WorkDays", Bit(4, true)),
        Key::WorksWednesday => ("WorkDays", Bit(8, true)),
        Key::WorksThursday => ("WorkDays", Bit(16, true)),
        Key::WorksFriday => ("WorkDays", Bit(32, true)),
        Key::WorksSaturday => ("WorkDays", Bit(64, true)),
        Key::WorkStarts => ("WorkingHoursStartTime", Number),
        Key::WorkEnds => ("WorkingHoursEndTime", Number),
        Key::WeekNumbers => ("ShowWeekNumbers", Toggle),
        Key::FirstWeek => (
            "FirstWeekOfYear",
            Choice(&[
                ("first_day", 0, "FirstDay"),
                ("four_days", 1, "FirstFourDayWeek"),
                ("full_week", 2, "FirstFullWeek"),
            ]),
        ),
        Key::DefaultReminder => ("DefaultReminderTime", Number),
        Key::DefaultDuration => ("DefaultMeetingDuration", Number),
        Key::DeleteAnsweredInvitations => ("DeleteMeetingRequestOnRespond", Toggle),
        Key::DeclineConflicts => ("AutoDeclineWhenBusy", Toggle),
        Key::ShowDeclinedEvents => ("PreserveDeclinedMeetings", Toggle),
        // 0 is the state before the user chose, in which Outlook shows the weather.
        Key::Weather => ("WeatherEnabled", Pair(1, 2)),
        Key::WeatherUnit => (
            "WeatherUnit",
            Choice(&[
                ("local", 0, "Default"),
                ("celsius", 1, "Celsius"),
                ("fahrenheit", 2, "Fahrenheit"),
            ]),
        ),
        Key::AgendaMail => ("AgendaMailEnabled", Toggle),
        Key::SharedLocation => (
            "LocationDetailsInFreeBusy",
            Name(&[
                ("nothing", "None"),
                ("general", "Building"),
                ("desk", "Desk"),
            ]),
        ),

        Key::SafeSendersOnly => ("TrustedListsOnly", Toggle),
        Key::TrustContacts => ("ContactsTrusted", Toggle),
        Key::BlockedSenders => ("BlockedSendersAndDomains", List),
        Key::SafeSenders => ("TrustedSendersAndDomains", List),
        Key::SafeMailingLists => ("TrustedRecipientsAndDomains", List),

        Key::ReplyState => (
            "AutoReplyState",
            Choice(&[
                ("off", 0, "Disabled"),
                ("on", 1, "Enabled"),
                ("scheduled", 2, "Scheduled"),
            ]),
        ),
        Key::ReplyFrom => ("StartTime", Moment),
        Key::ReplyUntil => ("EndTime", Moment),
        Key::ReplyInside => ("InternalMessage", Html("InternalMessageText")),
        Key::ReplyAudience => (
            "ExternalAudience",
            Choice(&[
                ("nobody", 0, "None"),
                ("contacts", 1, "Known"),
                ("everybody", 2, "All"),
            ]),
        ),
        Key::ReplyOutside => ("ExternalMessage", Html("ExternalMessageText")),
        Key::ReplyBlocksCalendar => ("CreateOOFEvent", Toggle),
        Key::ReplyDeclinesNew => ("AutoDeclineFutureRequestsWhenOOF", Toggle),
        Key::ReplyCancelsMeetings => ("DeclineEventsForScheduledOOF", Toggle),
    }
}

/// What the server has for an automatic reply. Anything else in the answer is not sent back.
const REPLY_FIELDS: [&str; 17] = [
    "AutoReplyState",
    "StartTime",
    "EndTime",
    "InternalMessage",
    "InternalMessageText",
    "ExternalAudience",
    "ExternalMessage",
    "ExternalMessageText",
    "CreateOOFEvent",
    "OOFEventSubject",
    "AutoDeclineFutureRequestsWhenOOF",
    "DeclineEventsForScheduledOOF",
    "DeclineAllEventsForScheduledOOF",
    "DeclineMeetingMessage",
    "DeclineMeetingMessageText",
    "ReminderMinutesBeforeStart",
    "ReminderMessage",
];

fn integer(field: &Json) -> Option<i64> {
    match field {
        Json::Number(number) => number.as_i64(),
        Json::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn boolean(field: &Json) -> Option<bool> {
    match field {
        Json::Bool(on) => Some(*on),
        Json::String(text) if text.eq_ignore_ascii_case("true") => Some(true),
        Json::String(text) if text.eq_ignore_ascii_case("false") => Some(false),
        _ => None,
    }
}

/// The text of a reply written as HTML: enough for what people write there.
fn plain_text(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            rest = "";
            break;
        };
        let tag = rest[start + 1..start + end].to_lowercase();
        let name: String = tag
            .chars()
            .take_while(|character| *character == '/' || character.is_ascii_alphanumeric())
            .collect();
        if matches!(name.as_str(), "br" | "/p" | "/div" | "/li") {
            text.push('\n');
        }
        rest = &rest[start + end + 1..];
        if matches!(name.as_str(), "style" | "script") {
            rest = rest.find("</").map_or("", |close| &rest[close..]);
        }
    }
    text.push_str(rest);
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .trim()
        .to_owned()
}

fn html(text: &str) -> String {
    if text.trim().is_empty() {
        return String::new();
    }
    let lines: String = text
        .trim_end()
        .lines()
        .map(|line| {
            let line = line
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            match line.is_empty() {
                true => "<div><br></div>".to_owned(),
                false => format!("<div>{line}</div>"),
            }
        })
        .collect();
    format!("<html><body>{lines}</body></html>")
}

/// What a setting is when its field is missing. The hidden items only have what was changed
/// at least once: for the rest, Outlook Web has these numbers in its scripts.
fn unset(key: Key) -> Option<i64> {
    match key {
        Key::Density | Key::Grouping => Some(0),
        Key::ReadingPane => Some(1),
        Key::DateHeaders
        | Key::SenderPictures
        | Key::KeepUnreadInFilter
        | Key::ShowFavorites
        | Key::KeepNotifications => Some(0),
        Key::SwipeLeft => Some(1),
        Key::SwipeRight => Some(4),
        _ => None,
    }
}

/// The setting in the fields of its area. `None` when the server has no such setting, or
/// has something this version does not know in its place.
fn decode(key: Key, fields: &Fields) -> Option<Value> {
    let (name, codec) = field(key);
    let unset = unset(key).map(|number| json!(number));
    let found = fields
        .get(name)
        .filter(|found| !found.is_null())
        .or(unset.as_ref());
    let value = match codec {
        Codec::Toggle => Value::Toggle(boolean(found?)?),
        Codec::Pair(off, _) => Value::Toggle(match boolean(found?) {
            Some(on) => on,
            None => integer(found?)? != off,
        }),
        Codec::Bit(bit, on) => Value::Toggle((integer(found?)? & bit != 0) == on),
        Codec::Choice(words) => {
            let found = found?;
            let number = integer(found);
            let (word, ..) = words.iter().find(|(_, code, name)| {
                number == Some(*code) || found.as_str().is_some_and(|text| text == *name)
            })?;
            Value::Choice(word)
        }
        Codec::Name(words) => {
            let name = found?.as_str()?;
            Value::Choice(words.iter().find(|(_, known)| *known == name)?.0)
        }
        // Some mailboxes have -1 for a delay nobody ever chose.
        Codec::Number => Value::Number(integer(found?)?.max(0)),
        Codec::Html(plain) => {
            let text = fields
                .get(plain)
                .and_then(Json::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned);
            Value::Text(match text {
                Some(text) => text.replace("\r\n", "\n"),
                None => plain_text(found?.as_str()?),
            })
        }
        Codec::List => Value::List(match found {
            // An empty list is sometimes not sent at all.
            None if fields.contains_key(name) => Vec::new(),
            found => found?
                .as_array()?
                .iter()
                .filter_map(|entry| entry.as_str().map(str::to_owned))
                .collect(),
        }),
        Codec::Moment => Value::Moment(parse_date(found?.as_str()?)?),
    };
    Some(value)
}

/// Every setting of `area` the server has.
pub fn settings_of(area: Area, fields: &Fields) -> Settings {
    Key::ALL
        .iter()
        .filter(|key| key.area() == area)
        .filter_map(|key| Some((*key, decode(*key, fields)?)))
        .collect()
}

/// Puts a setting in the fields of its area, and says which fields that changed.
fn encode(key: Key, value: &Value, fields: &mut Fields) -> Result<Vec<&'static str>, BridgeError> {
    let (name, codec) = field(key);
    let wrong = || BridgeError::Decode(format!("{} cannot be {value:?}", key.name()));
    if !key.kind().accepts(value) {
        return Err(wrong());
    }
    let mut changed = vec![name];
    let encoded = match (codec, value) {
        (Codec::Toggle, Value::Toggle(on)) => json!(on),
        (Codec::Pair(off, set), Value::Toggle(on)) => json!(if *on { set } else { off }),
        (Codec::Bit(bit, means_on), Value::Toggle(on)) => {
            let bits = fields.get(name).and_then(integer).unwrap_or_default();
            json!(if *on == means_on {
                bits | bit
            } else {
                bits & !bit
            })
        }
        (Codec::Choice(words), Value::Choice(word)) => {
            let (_, code, _) = words
                .iter()
                .find(|(known, ..)| known == word)
                .ok_or_else(wrong)?;
            json!(code)
        }
        (Codec::Name(words), Value::Choice(word)) => {
            let (_, name) = words
                .iter()
                .find(|(known, _)| known == word)
                .ok_or_else(wrong)?;
            json!(name)
        }
        (Codec::Number, Value::Number(number)) => json!(number),
        (Codec::Html(plain), Value::Text(text)) => {
            fields.insert(plain.to_owned(), json!(text));
            changed.push(plain);
            json!(html(text))
        }
        (Codec::List, Value::List(entries)) => json!(entries),
        (Codec::Moment, Value::Moment(at)) => {
            let at = jiff::Timestamp::from_millisecond(*at).map_err(|_| wrong())?;
            json!(at.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
        }
        _ => return Err(wrong()),
    };
    fields.insert(name.to_owned(), encoded);
    Ok(changed)
}

/// The hidden item an area is kept in, for those kept that way.
fn dictionary_name(area: Area) -> Option<&'static str> {
    match area {
        Area::Display => Some("OWA.UserOptions"),
        Area::View => Some("OWA.ViewStateConfiguration"),
        _ => None,
    }
}

/// The part of the action name that says which configuration it is about.
fn configuration(area: Area) -> &'static str {
    match area {
        Area::Mail => "MailboxMessageConfiguration",
        Area::Calendar => "MailboxCalendarConfiguration",
        Area::Junk => "MailboxJunkEmailConfiguration",
        Area::Replies => "MailboxAutoReplyConfiguration",
        Area::Display | Area::View => "UserConfiguration",
    }
}

fn configuration_name(name: &str) -> Json {
    json!({
        "__type": "UserConfigurationNameType:#Exchange",
        "BaseFolderId": distinguished_folder("root"),
        "Name": name,
    })
}

/// Asks for the settings of an area. Only reads.
pub fn read_request(area: Area) -> Request {
    let action = format!("Get{}", configuration(area));
    let payload = match dictionary_name(area) {
        Some(name) => envelope(
            &action,
            json!({
                "UserConfigurationName": configuration_name(name),
                "UserConfigurationProperties": "Dictionary",
            }),
        ),
        None => json!({}),
    };
    service_request(&action, payload, true)
}

/// One entry of a dictionary, or the value of one: a type and its texts.
fn dictionary_object(object: &Json) -> Option<Json> {
    let texts = object.get("Value")?.as_array()?;
    let first = || texts.first().and_then(Json::as_str);
    Some(match object.get("Type")?.as_str()? {
        "Boolean" => json!(first()?.eq_ignore_ascii_case("true")),
        "Integer32" | "Integer64" | "UnsignedInteger32" | "UnsignedInteger64" | "Byte" => {
            json!(first()?.trim().parse::<i64>().ok()?)
        }
        "StringArray" => json!(texts),
        _ => json!(first()?),
    })
}

fn refusal(answer: &Json) -> BridgeError {
    let text = |key: &str| match answer.get(key) {
        Some(Json::String(text)) => text.clone(),
        Some(Json::Number(number)) => number.to_string(),
        _ => String::new(),
    };
    BridgeError::Service {
        code: text("ErrorCode"),
        message: redact(&text("ErrorMessage")),
    }
}

/// The fields of an area in the answer to [`read_request`].
pub fn parse_fields(area: Area, answer: &Json) -> Result<Fields, BridgeError> {
    if dictionary_name(area).is_none() {
        if answer.get("WasSuccessful") == Some(&json!(false)) {
            return Err(refusal(answer));
        }
        return answer
            .get("Options")
            .and_then(Json::as_object)
            .cloned()
            .ok_or_else(|| BridgeError::Decode("the answer has no options".into()));
    }
    let message = response_message(answer)?;
    let entries = message
        .pointer("/UserConfiguration/Dictionary")
        .and_then(Json::as_array)
        .ok_or_else(|| BridgeError::Decode("the answer has no dictionary".into()))?;
    Ok(entries
        .iter()
        .filter_map(|entry| {
            let name = dictionary_object(entry.get("DictionaryKey")?)?;
            let value = dictionary_object(entry.get("DictionaryValue")?)?;
            Some((name.as_str()?.to_owned(), value))
        })
        .collect())
}

fn dictionary_value(value: &Json) -> Json {
    let (kind, texts) = match value {
        Json::Bool(on) => ("Boolean", json!([on.to_string()])),
        Json::Number(number) => ("Integer32", json!([number.to_string()])),
        Json::Array(texts) => ("StringArray", json!(texts)),
        other => (
            "String",
            json!([other.as_str().map_or(other.to_string(), str::to_owned)]),
        ),
    };
    json!({
        "__type": "UserConfigurationDictionaryObject:#Exchange",
        "Type": kind,
        "Value": texts,
    })
}

/// The request that makes `changes` in an area whose fields are `current`, or `None` when
/// nothing would change.
pub fn write_request(
    area: Area,
    current: &Fields,
    changes: &Settings,
) -> Result<Option<Request>, BridgeError> {
    let mut fields = current.clone();
    let mut changed = Vec::new();
    for (key, value) in changes.iter().filter(|(key, _)| key.area() == area) {
        if decode(*key, current).as_ref() == Some(value) {
            continue;
        }
        changed.extend(encode(*key, value, &mut fields)?);
    }
    if changed.is_empty() {
        return Ok(None);
    }
    changed.sort_unstable();
    changed.dedup();
    let only_changed = |fields: &Fields| -> Fields {
        fields
            .iter()
            .filter(|(name, _)| changed.contains(&name.as_str()))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    };

    let set = |options: Fields| {
        let action = format!("Set{}", configuration(area));
        let payload = json!({
            "__type": format!("{action}Request:#Exchange"),
            "Header": request_header(),
            "Options": options,
        });
        service_request(&action, payload, false)
    };
    let request = match area {
        Area::Display | Area::View => {
            let name = dictionary_name(area).unwrap_or_default();
            let entries: Vec<Json> = only_changed(&fields)
                .iter()
                .map(|(name, value)| {
                    json!({
                        "__type": "UserConfigurationDictionaryEntry:#Exchange",
                        "DictionaryKey": dictionary_value(&json!(name)),
                        "DictionaryValue": dictionary_value(value),
                    })
                })
                .collect();
            let body = json!({
                "__type": "UpdateUserConfigurationOwaRequest:#Exchange",
                "UserConfiguration": {
                    "__type": "ServiceUserConfiguration:#Exchange",
                    "UserConfigurationName": configuration_name(name),
                    "Dictionary": entries,
                },
            });
            service_request(
                "UpdateUserConfiguration",
                envelope("UpdateUserConfiguration", body),
                false,
            )
        }
        Area::Mail => {
            let mut options = only_changed(&fields);
            // Outlook Web replaces a delay below zero whenever it writes here.
            let undo = field(Key::UndoSend).0;
            if current
                .get(undo)
                .and_then(integer)
                .is_some_and(|delay| delay < 0)
            {
                options.entry(undo).or_insert(json!(0));
            }
            options.insert(
                "__type".into(),
                json!("MailboxMessageConfigurationOptions:#Exchange"),
            );
            set(options)
        }
        Area::Calendar => set(only_changed(&fields)),
        Area::Junk => set(fields),
        Area::Replies => set(fields
            .into_iter()
            .filter(|(name, value)| REPLY_FIELDS.contains(&name.as_str()) && !value.is_null())
            .collect()),
    };
    Ok(Some(request))
}

/// Tells the server to sort mail for the Focused Inbox, which Outlook Web does on top of
/// showing it.
pub fn focused_inbox_request() -> Request {
    let payload = json!({"request": {
        "__type": "SetFocusedInboxConfigurationRequest:#Exchange",
        "Header": request_header(),
        "IsFocusedInboxCapable": true,
    }});
    service_request("SetFocusedInboxConfiguration", payload, false)
}

/// Checks the answer to a [`write_request`].
pub fn check_written(area: Area, answer: &Json) -> Result<(), BridgeError> {
    if dictionary_name(area).is_some() {
        return response_message(answer).map(|_| ());
    }
    match answer.get("WasSuccessful").and_then(Json::as_bool) {
        Some(true) => Ok(()),
        Some(false) => Err(refusal(answer)),
        None => Err(BridgeError::Decode(
            "the answer does not say whether the settings were saved".into(),
        )),
    }
}

/// Reads the fields of an area.
pub async fn fields(bridge: &dyn Bridge, area: Area) -> Result<Fields, BridgeError> {
    let answer = bridge.send(read_request(area)).await?.body;
    parse_fields(area, &answer)
}

/// Reads the settings of an area.
pub async fn settings(bridge: &dyn Bridge, area: Area) -> Result<Settings, BridgeError> {
    Ok(settings_of(area, &fields(bridge, area).await?))
}

/// Changes settings of an area, from what the server has now: another device may have
/// changed the rest since it was last read.
pub async fn change(
    bridge: &dyn Bridge,
    area: Area,
    changes: &Settings,
) -> Result<(), BridgeError> {
    let current = fields(bridge, area).await?;
    if let Some(request) = write_request(area, &current, changes)? {
        check_written(area, &bridge.send(request).await?.body)?;
        if changes.get(&Key::FocusedInbox) == Some(&Value::Toggle(true)) && area == Area::Display {
            bridge.send(focused_inbox_request()).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::MockBridge;
    use crate::owa::tests::fixture;
    use crate::request::Response;
    use crate::settings::Kind;

    fn changes(changes: &[(Key, Value)]) -> Settings {
        changes.iter().cloned().collect()
    }

    fn body(request: Option<Request>) -> Json {
        request.expect("a request").body.expect("a body")
    }

    #[test]
    fn the_words_of_a_choice_are_those_of_the_setting() {
        for key in Key::ALL {
            let (_, codec) = field(*key);
            match (key.kind(), codec) {
                (Kind::Choice(words), Codec::Choice(codes)) => {
                    let known: Vec<&str> = codes.iter().map(|(word, ..)| *word).collect();
                    assert_eq!(known, words, "{key:?}");
                }
                (Kind::Choice(words), Codec::Name(names)) => {
                    let known: Vec<&str> = names.iter().map(|(word, _)| *word).collect();
                    assert_eq!(known, words, "{key:?}");
                }
                (Kind::Toggle, Codec::Toggle | Codec::Pair(..) | Codec::Bit(..))
                | (Kind::Number { .. }, Codec::Number)
                | (Kind::Text, Codec::Html(_))
                | (Kind::List, Codec::List)
                | (Kind::Moment, Codec::Moment) => {}
                (kind, codec) => panic!("{key:?}: {kind:?} is kept as {codec:?}"),
            }
        }
    }

    #[test]
    fn every_setting_reads_back_as_it_was_written() {
        for key in Key::ALL {
            let values = match key.kind() {
                Kind::Toggle => vec![Value::Toggle(true), Value::Toggle(false)],
                Kind::Choice(words) => words.iter().map(|word| Value::Choice(word)).collect(),
                Kind::Number { min, max } => vec![Value::Number(min), Value::Number(max)],
                Kind::Text => vec![Value::Text("Away & <busy>\n\nBack \"soon\"".into())],
                Kind::List => vec![Value::List(vec!["@example.com".into()])],
                Kind::Moment => vec![Value::Moment(1_797_412_620_000)],
            };
            for value in values {
                let mut fields = Fields::new();
                encode(*key, &value, &mut fields).unwrap();
                assert_eq!(decode(*key, &fields), Some(value), "{key:?}");
            }
        }
    }

    #[test]
    fn options_are_read_by_number_or_by_name() {
        let answer = fixture("settings-mail.json");
        let fields = parse_fields(Area::Mail, &answer).unwrap();
        let settings = settings_of(Area::Mail, &fields);
        assert_eq!(settings[&Key::AfterRemoval], Value::Choice("next"));
        assert_eq!(settings[&Key::MarkAsRead], Value::Choice("on_leaving"));
        assert_eq!(settings[&Key::MarkAsReadDelay], Value::Number(5));
        assert_eq!(settings[&Key::ReadReceipts], Value::Choice("never"));
        assert!(
            !settings.contains_key(&Key::AccessibleContent),
            "what the server does not have is not made up"
        );
    }

    #[test]
    fn a_dictionary_is_read_by_its_types() {
        let answer = fixture("settings-display.json");
        let fields = parse_fields(Area::Display, &answer).unwrap();
        let settings = settings_of(Area::Display, &fields);
        assert_eq!(settings[&Key::FocusedInbox], Value::Toggle(true));
        assert_eq!(settings[&Key::Density], Value::Choice("compact"));
        assert_eq!(
            settings[&Key::ConversationOrder],
            Value::Choice("newest_first")
        );
        assert_eq!(
            settings[&Key::ReadingPane],
            Value::Choice("right"),
            "what was never changed is as Outlook Web starts"
        );
    }

    #[test]
    fn a_delay_below_zero_is_replaced_along_with_any_other_change() {
        let mut current = Fields::new();
        current.insert("MailSendUndoInterval".into(), json!(-1));
        assert_eq!(
            settings_of(Area::Mail, &current)[&Key::UndoSend],
            Value::Number(0)
        );
        let wanted = changes(&[(Key::ReplyAll, Value::Toggle(true))]);
        let body = body(write_request(Area::Mail, &current, &wanted).unwrap());
        assert_eq!(body["Options"]["MailSendUndoInterval"], 0);
        assert_eq!(body["Options"]["IsReplyAllTheDefaultResponse"], true);
    }

    #[test]
    fn only_what_changes_is_written() {
        let current = parse_fields(Area::Mail, &fixture("settings-mail.json")).unwrap();
        let wanted = changes(&[
            (Key::AfterRemoval, Value::Choice("list")),
            (Key::ReadReceipts, Value::Choice("never")),
            (Key::Density, Value::Choice("full")),
        ]);
        let body = body(write_request(Area::Mail, &current, &wanted).unwrap());
        assert_eq!(
            body["Options"],
            json!({
                "__type": "MailboxMessageConfigurationOptions:#Exchange",
                "AfterMoveOrDeleteBehavior": 2,
            })
        );
        let same = changes(&[(Key::ReadReceipts, Value::Choice("never"))]);
        assert!(
            write_request(Area::Mail, &current, &same)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_bit_leaves_the_others_as_they_are() {
        let mut current = Fields::new();
        current.insert("ListViewBitFlags".into(), json!(16384 | 8));
        let wanted = changes(&[
            (Key::SenderPictures, Value::Toggle(true)),
            (Key::DateHeaders, Value::Toggle(false)),
        ]);
        let body = body(write_request(Area::View, &current, &wanted).unwrap());
        let configuration = &body["Body"]["UserConfiguration"];
        assert_eq!(
            configuration["UserConfigurationName"]["Name"],
            "OWA.ViewStateConfiguration"
        );
        assert_eq!(configuration["Dictionary"].as_array().unwrap().len(), 1);
        let entry = &configuration["Dictionary"][0];
        assert_eq!(entry["DictionaryKey"]["Value"], json!(["ListViewBitFlags"]));
        assert_eq!(entry["DictionaryValue"]["Type"], "Integer32");
        assert_eq!(entry["DictionaryValue"]["Value"], json!(["16386"]));
    }

    #[test]
    fn junk_settings_go_back_whole() {
        let current = parse_fields(Area::Junk, &fixture("settings-junk.json")).unwrap();
        let blocked = Value::List(vec!["spam.example.com".into(), "ads@example.org".into()]);
        let wanted = changes(&[(Key::BlockedSenders, blocked)]);
        let body = body(write_request(Area::Junk, &current, &wanted).unwrap());
        assert_eq!(
            body["Options"]["BlockedSendersAndDomains"],
            json!(["spam.example.com", "ads@example.org"])
        );
        for (name, value) in &current {
            if name != "BlockedSendersAndDomains" {
                assert_eq!(&body["Options"][name], value, "{name}");
            }
        }
    }

    #[test]
    fn a_reply_is_text_here_and_html_there() {
        let current = parse_fields(Area::Replies, &fixture("settings-replies.json")).unwrap();
        let settings = settings_of(Area::Replies, &current);
        assert_eq!(settings[&Key::ReplyState], Value::Choice("off"));
        assert_eq!(
            settings[&Key::ReplyInside],
            Value::Text("I am away.\nBack on Monday.".into())
        );
        let wanted = changes(&[(Key::ReplyInside, Value::Text("Away <3".into()))]);
        let body = body(write_request(Area::Replies, &current, &wanted).unwrap());
        let options = &body["Options"];
        assert_eq!(options["InternalMessageText"], "Away <3");
        assert_eq!(
            options["InternalMessage"],
            "<html><body><div>Away &lt;3</div></body></html>"
        );
        assert!(options.get("SomethingNew").is_none());
        assert!(options.get("OOFEventSubject").is_none(), "null is not sent");
    }

    #[test]
    fn a_value_out_of_range_is_not_sent() {
        let wanted = changes(&[(Key::UndoSend, Value::Number(600))]);
        assert!(write_request(Area::Mail, &Fields::new(), &wanted).is_err());
    }

    #[tokio::test]
    async fn a_change_starts_from_what_the_server_has_now() {
        let bridge = MockBridge::new(|request| {
            Ok(Response::ok(match request.headers["Action"].as_str() {
                "GetUserConfiguration" => fixture("settings-display.json"),
                "UpdateUserConfiguration" => {
                    assert!(!request.idempotent, "a write is never sent twice");
                    json!({"Body": {"ResponseMessages": {"Items": [{"ResponseClass": "Success"}]}}})
                }
                action => panic!("{action}"),
            }))
        });
        let wanted = changes(&[(Key::ReadingPane, Value::Choice("off"))]);
        change(&bridge, Area::Display, &wanted).await.unwrap();
        assert_eq!(bridge.requests().len(), 2);
    }

    #[tokio::test]
    async fn a_refusal_is_an_error() {
        let bridge = MockBridge::new(|_| {
            Ok(Response::ok(
                json!({"WasSuccessful": false, "ErrorCode": 7, "ErrorMessage": "not allowed"}),
            ))
        });
        let error = settings(&bridge, Area::Calendar).await.unwrap_err();
        assert!(error.to_string().contains("not allowed"), "{error}");
    }
}

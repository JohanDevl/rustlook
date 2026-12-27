//! The calls that change the mailbox: drafts, sending, read and flag marks, moves, deletes.
//!
//! Creating, updating and sending a draft follow the shapes captured from Outlook Web
//! (`CreateItem`, `UpdateItem`). The per-message marks, moves and deletes are the plain
//! Exchange Web Services operations: Outlook Web itself uses conversation-wide actions for
//! these, which would touch more messages than the one the user picked. Replies and forwards
//! are the response objects of Exchange Web Services, which Outlook Web lists on each message
//! (`ResponseObjects`).
//!
//! The Outlook Web source only calls this module for the kinds of writes it was explicitly
//! allowed, and the app only allows a request once it has been tried on a real mailbox with
//! its owner watching (`PROVEN` and `THREADED_REPLIES_PROVEN` in `rustlook-core`). Answers to
//! invitations are the one exception, allowed before their trial.

use serde_json::{Value, json};

use crate::error::BridgeError;
use crate::owa::ews::{envelope, folder_id, item_id, property, response_message};
use crate::owa::items::Person;
use crate::owa::meetings::FOLLOW;
use crate::owa::service_request;
use crate::request::Request;

/// A message to save as a draft or to send.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outgoing {
    pub subject: String,
    pub html: String,
    pub to: Vec<Person>,
    pub cc: Vec<Person>,
    pub bcc: Vec<Person>,
}

/// An item on the server, with the version it is at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemRef {
    pub id: String,
    pub change_key: Option<String>,
}

fn versioned_item_id(item: &ItemRef) -> Value {
    let mut id = item_id(&item.id);
    if let Some(change_key) = &item.change_key {
        id["ChangeKey"] = json!(change_key);
    }
    id
}

fn mailbox(person: &Person) -> Value {
    json!({
        "Name": if person.name.is_empty() { &person.address } else { &person.name },
        "EmailAddress": person.address,
        "RoutingType": "SMTP",
    })
}

fn mailboxes(people: &[Person]) -> Value {
    Value::Array(people.iter().map(mailbox).collect())
}

fn body(html: &str) -> Value {
    json!({"__type": "BodyContentType:#Exchange", "BodyType": "HTML", "Value": html})
}

/// The fields of a message Rustlook writes, as `(FieldURI, value)`.
fn fields(message: &Outgoing) -> [(&'static str, Value); 5] {
    [
        ("Subject", json!(message.subject)),
        ("Body", body(&message.html)),
        ("ToRecipients", mailboxes(&message.to)),
        ("CcRecipients", mailboxes(&message.cc)),
        ("BccRecipients", mailboxes(&message.bcc)),
    ]
}

/// The shape asked back from a write: the id and its new version, nothing else.
fn id_only() -> Value {
    json!({"__type": "ItemResponseShape:#Exchange", "BaseShape": "IdOnly"})
}

/// Saves a new draft in the Drafts folder. Never sends: the disposition is `SaveOnly`.
pub fn create_draft_request(message: &Outgoing) -> Request {
    save_new_item(json!({"__type": "Message:#Exchange"}), message)
}

/// How a message answers another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseKind {
    Reply,
    ReplyAll,
    Forward,
}

impl ResponseKind {
    fn item_type(self) -> &'static str {
        match self {
            ResponseKind::Reply => "ReplyToItem:#Exchange",
            ResponseKind::ReplyAll => "ReplyAllToItem:#Exchange",
            ResponseKind::Forward => "ForwardItem:#Exchange",
        }
    }
}

/// Saves a new draft that answers or forwards `original`: the server files it in the
/// conversation of the original, marks the original as answered once it is sent, and puts the
/// files of the original in a forward. Never sends: the disposition is `SaveOnly`.
///
/// `message` says everything the draft holds, quoted original included: its `Body` takes the
/// place of the one the server would write (`NewBodyContent` would be put above that one).
/// `original` needs its current version: take it from a `GetItem` made just before, since a
/// read mark is enough to change it.
///
/// Once created, the draft is updated and sent like any other.
pub fn create_response_request(
    kind: ResponseKind,
    original: &ItemRef,
    message: &Outgoing,
) -> Request {
    let item = json!({
        "__type": kind.item_type(),
        "ReferenceItemId": versioned_item_id(original),
    });
    save_new_item(item, message)
}

/// The answer to an invitation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeetingAnswer {
    Accept,
    Tentative,
    /// Not attending, but kept posted.
    Follow,
    Decline,
}

/// Answers an invitation, the way the reading pane of Outlook Web does: the calendar
/// follows, and the server files the invitation away if the mailbox is set to.
///
/// With `notify`, the answer leaves for the organizer, with `html` as its text and the new
/// time `proposed` (Unix milliseconds), if any. Otherwise only the calendar changes. Like a
/// send, it is never retried. [`check_flat_answer`](crate::owa::ews::check_flat_answer)
/// reads what comes back.
pub fn answer_meeting_request(
    invitation: &ItemRef,
    answer: MeetingAnswer,
    html: Option<&str>,
    proposed: Option<(i64, i64)>,
    notify: bool,
) -> Result<Request, BridgeError> {
    // Outlook Web sends empty texts for what the answer goes without.
    let (start, end) = match proposed {
        Some((start, end)) => (proposed_date(start)?, proposed_date(end)?),
        None => (String::new(), String::new()),
    };
    let mut fields = json!({
        "MeetingMessageId": versioned_item_id(invitation),
        "Response": match answer {
            MeetingAnswer::Accept => "Accept",
            // Following is a tentative answer that says how one attends.
            MeetingAnswer::Tentative | MeetingAnswer::Follow => "Tentative",
            MeetingAnswer::Decline => "Decline",
        },
        "SendResponse": notify,
        "Notes": body(html.unwrap_or_default()),
        "ProposedStartTime": start,
        "ProposedEndTime": end,
    });
    if answer == MeetingAnswer::Follow {
        fields["Attendance"] = json!(FOLLOW);
        fields["Mode"] = json!(FOLLOW);
    }
    let action = "RespondToMeetingMessage";
    Ok(service_request(action, envelope(action, fields), false))
}

/// Takes a meeting that was called off out of the calendar, from the message that says so.
/// Tells nobody.
pub fn remove_meeting_request(cancellation: &ItemRef) -> Request {
    let item = json!({
        "__type": "RemoveItem:#Exchange",
        "ReferenceItemId": versioned_item_id(cancellation),
    });
    // Outlook Web asks for it this way. There is nothing to send, and nobody to tell.
    let body = json!({"Items": [item], "MessageDisposition": "SendAndSaveCopy"});
    service_request("CreateItem", envelope("CreateItem", body), false)
}

/// A proposed time as Outlook Web writes it: without a zone, in the one the header of the
/// call names, which is UTC.
fn proposed_date(millis: i64) -> Result<String, BridgeError> {
    jiff::Timestamp::from_millisecond(millis)
        .map(|at| at.strftime("%Y-%m-%dT%H:%M:%S%.3f").to_string())
        .map_err(|error| BridgeError::Decode(format!("not a date: {error}")))
}

fn save_new_item(mut item: Value, message: &Outgoing) -> Request {
    for (name, value) in fields(message) {
        item[name] = value;
    }
    let body = json!({
        "Items": [item],
        "ItemShape": id_only(),
        "MessageDisposition": "SaveOnly",
    });
    service_request("CreateItem", envelope("CreateItem", body), false)
}

fn update_item_request(item: &ItemRef, updates: Vec<Value>, disposition: &str) -> Request {
    let body = json!({
        "ItemChanges": [{
            "__type": "ItemChange:#Exchange",
            "ItemId": versioned_item_id(item),
            "Updates": updates,
        }],
        "ItemShape": id_only(),
        "ConflictResolution": "AlwaysOverwrite",
        "MessageDisposition": disposition,
        "SendCalendarInvitationsOrCancellations": "SendToNone",
        // A read mark set from Rustlook does not send a read receipt.
        "SuppressReadReceipts": true,
    });
    service_request("UpdateItem", envelope("UpdateItem", body), false)
}

fn set_field(name: &str, value: Value) -> Value {
    let mut item = json!({"__type": "Message:#Exchange"});
    item[name] = value;
    json!({"__type": "SetItemField:#Exchange", "Path": property(name), "Item": item})
}

fn message_updates(message: &Outgoing) -> Vec<Value> {
    fields(message)
        .into_iter()
        .map(|(name, value)| set_field(name, value))
        .collect()
}

/// Updates a draft in place. Never sends: the disposition is `SaveOnly`.
pub fn update_draft_request(draft: &ItemRef, message: &Outgoing) -> Request {
    update_item_request(draft, message_updates(message), "SaveOnly")
}

/// Sends a draft as it is written in `message`, keeping a copy in the sent items.
///
/// This is the one request mail leaves with. It is not idempotent: it is never retried.
pub fn send_draft_request(draft: &ItemRef, message: &Outgoing) -> Request {
    update_item_request(draft, message_updates(message), "SendAndSaveCopy")
}

/// A file to add to a draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileToAttach<'a> {
    pub name: &'a str,
    pub content_type: &'a str,
    pub content: &'a [u8],
}

/// How long adding a file may take: the content goes up in the request itself.
const ATTACH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

/// Adds one file to a draft (`CreateAttachment`). The content travels in base64 inside the
/// request, as `GetAttachment` brings it back. Never sends anything.
pub fn create_attachment_request(draft: &ItemRef, file: &FileToAttach<'_>) -> Request {
    use base64::Engine as _;
    let body = json!({
        "ParentItemId": versioned_item_id(draft),
        "Attachments": [{
            "__type": "FileAttachment:#Exchange",
            "Name": file.name,
            "ContentType": file.content_type,
            "IsInline": false,
            "Content": base64::engine::general_purpose::STANDARD.encode(file.content),
        }],
        "RequireImageType": false,
        "IncludeContentIdInResponse": false,
    });
    service_request(
        "CreateAttachment",
        envelope("CreateAttachment", body),
        false,
    )
    .timeout(ATTACH_TIMEOUT)
}

/// The draft a `CreateAttachment` added to, in its new version. `None` when the answer does
/// not say.
pub fn parse_created_attachment(answer: &Value) -> Result<Option<ItemRef>, BridgeError> {
    let message = response_message(answer)?;
    let Some(id) = message.pointer("/Attachments/0/AttachmentId") else {
        return Ok(None);
    };
    let text = |key: &str| id.get(key).and_then(Value::as_str).map(str::to_owned);
    Ok(text("RootItemId").map(|root| ItemRef {
        id: root,
        change_key: text("RootItemChangeKey"),
    }))
}

/// Marks one message as read or unread.
pub fn set_read_request(item: &ItemRef, read: bool) -> Request {
    update_item_request(item, vec![set_field("IsRead", json!(read))], "SaveOnly")
}

/// Flags one message for follow-up, or clears its flag.
pub fn set_flag_request(item: &ItemRef, flagged: bool) -> Request {
    let status = if flagged { "Flagged" } else { "NotFlagged" };
    let flag = json!({"__type": "FlagType:#Exchange", "FlagStatus": status});
    update_item_request(item, vec![set_field("Flag", flag)], "SaveOnly")
}

/// Moves messages to a folder.
pub fn move_items_request(ids: &[String], to_folder: &str) -> Request {
    let body = json!({
        "ItemIds": ids.iter().map(|id| item_id(id)).collect::<Vec<_>>(),
        "ToFolderId": {
            "__type": "TargetFolderId:#Exchange",
            "BaseFolderId": folder_id(to_folder),
        },
        "ReturnNewItemIds": true,
    });
    service_request("MoveItem", envelope("MoveItem", body), false)
}

/// Moves messages to the deleted items. Nothing is ever deleted for good from Rustlook.
pub fn delete_items_request(ids: &[String]) -> Request {
    let body = json!({
        "ItemIds": ids.iter().map(|id| item_id(id)).collect::<Vec<_>>(),
        "DeleteType": "MoveToDeletedItems",
        "SendMeetingCancellations": "SendToNone",
        "AffectedTaskOccurrences": "AllOccurrences",
        "SuppressReadReceipts": true,
    });
    service_request("DeleteItem", envelope("DeleteItem", body), false)
}

/// The item a `CreateItem`, an `UpdateItem` or a `GetItem` answers with: its id and version.
/// `None` when the answer has no item, as after a send.
pub fn parse_written_item(answer: &Value) -> Result<Option<ItemRef>, BridgeError> {
    let message = response_message(answer)?;
    let Some(id) = message.pointer("/Items/0/ItemId") else {
        return Ok(None);
    };
    let text = |key: &str| id.get(key).and_then(Value::as_str).map(str::to_owned);
    Ok(Some(ItemRef {
        id: text("Id").ok_or_else(|| BridgeError::Decode("the written item has no id".into()))?,
        change_key: text("ChangeKey"),
    }))
}

/// The new ids of moved messages, in the order they were given. A message whose new id the
/// server did not give has `None`.
pub fn parse_moved_items(answer: &Value, count: usize) -> Result<Vec<Option<String>>, BridgeError> {
    let messages = crate::owa::ews::response_messages(answer)?;
    let mut ids: Vec<Option<String>> = messages
        .iter()
        .map(|message| {
            message
                .pointer("/Items/0/ItemId/Id")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .collect();
    ids.resize(count, None);
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owa::tests::fixture;

    fn message() -> Outgoing {
        Outgoing {
            subject: "Plan de livraison".into(),
            html: "<p>Bonjour</p>".into(),
            to: vec![Person {
                name: "Ada Lovelace".into(),
                address: "ada.lovelace@example.com".into(),
            }],
            cc: vec![Person {
                name: String::new(),
                address: "equipe@example.com".into(),
            }],
            bcc: Vec::new(),
        }
    }

    fn draft() -> ItemRef {
        ItemRef {
            id: "DRAFT".into(),
            change_key: Some("CK1".into()),
        }
    }

    fn body_of(request: &Request) -> &Value {
        &request.body.as_ref().unwrap()["Body"]
    }

    #[test]
    fn a_draft_is_created_without_ever_being_sent() {
        let request = create_draft_request(&message());
        assert_eq!(request.headers["Action"], "CreateItem");
        assert!(
            !request.idempotent,
            "a second draft must never appear by a retry"
        );
        let body = body_of(&request);
        assert_eq!(body["__type"], "CreateItemRequest:#Exchange");
        assert_eq!(body["MessageDisposition"], "SaveOnly");
        let item = &body["Items"][0];
        assert_eq!(item["__type"], "Message:#Exchange");
        assert_eq!(item["Subject"], "Plan de livraison");
        assert_eq!(item["Body"]["BodyType"], "HTML");
        assert_eq!(item["Body"]["Value"], "<p>Bonjour</p>");
        assert_eq!(
            item["ToRecipients"][0]["EmailAddress"],
            "ada.lovelace@example.com"
        );
        assert_eq!(item["ToRecipients"][0]["Name"], "Ada Lovelace");
        assert_eq!(item["ToRecipients"][0]["RoutingType"], "SMTP");
        assert_eq!(
            item["CcRecipients"][0]["Name"], "equipe@example.com",
            "no name: the address"
        );
        assert_eq!(item["BccRecipients"], json!([]));
    }

    #[test]
    fn a_response_names_its_original_and_is_saved_without_being_sent() {
        let original = ItemRef {
            id: "ORIGINAL".into(),
            change_key: Some("CK-original".into()),
        };
        for (kind, item_type) in [
            (ResponseKind::Reply, "ReplyToItem:#Exchange"),
            (ResponseKind::ReplyAll, "ReplyAllToItem:#Exchange"),
            (ResponseKind::Forward, "ForwardItem:#Exchange"),
        ] {
            let request = create_response_request(kind, &original, &message());
            assert_eq!(request.headers["Action"], "CreateItem");
            assert!(!request.idempotent, "{item_type}: never created twice");
            let body = body_of(&request);
            assert_eq!(body["MessageDisposition"], "SaveOnly");
            let item = &body["Items"][0];
            assert_eq!(item["__type"], item_type);
            assert_eq!(item["ReferenceItemId"]["Id"], "ORIGINAL");
            assert_eq!(item["ReferenceItemId"]["ChangeKey"], "CK-original");
            // Said in full, empty lists included: the server adds nobody and quotes nothing.
            assert_eq!(item["Body"]["Value"], "<p>Bonjour</p>");
            assert!(item.get("NewBodyContent").is_none());
            assert_eq!(
                item["ToRecipients"][0]["EmailAddress"],
                "ada.lovelace@example.com"
            );
            assert_eq!(item["BccRecipients"], json!([]));
        }
    }

    #[test]
    fn an_invitation_is_answered_once_and_the_organizer_only_told_when_asked() {
        let invitation = ItemRef {
            id: "INVITATION".into(),
            change_key: Some("CK-now".into()),
        };
        for (answer, response, attendance) in [
            (MeetingAnswer::Accept, "Accept", None),
            (MeetingAnswer::Tentative, "Tentative", None),
            (MeetingAnswer::Follow, "Tentative", Some(3)),
            (MeetingAnswer::Decline, "Decline", None),
        ] {
            let told = answer_meeting_request(&invitation, answer, Some("<p>Oui</p>"), None, true);
            let told = told.unwrap();
            assert_eq!(told.headers["Action"], "RespondToMeetingMessage");
            assert!(!told.idempotent, "an answer never leaves twice");
            let body = body_of(&told);
            assert_eq!(body["__type"], "RespondToMeetingMessageRequest:#Exchange");
            assert_eq!(body["MeetingMessageId"]["Id"], "INVITATION");
            assert_eq!(body["MeetingMessageId"]["ChangeKey"], "CK-now");
            assert_eq!(body["Response"], response);
            assert_eq!(body["SendResponse"], true);
            assert_eq!(body["Notes"]["Value"], "<p>Oui</p>");
            assert_eq!(body["ProposedStartTime"], "");
            for key in ["Attendance", "Mode"] {
                let sent = body.get(key).and_then(Value::as_u64);
                assert_eq!(sent, attendance, "{answer:?} {key}");
            }

            let quiet = answer_meeting_request(&invitation, answer, None, None, false).unwrap();
            let body = body_of(&quiet);
            assert_eq!(body["SendResponse"], false);
            assert_eq!(body["Notes"]["Value"], "");
        }
    }

    #[test]
    fn another_time_is_proposed_in_utc() {
        let request = answer_meeting_request(
            &draft(),
            MeetingAnswer::Tentative,
            None,
            Some((1_797_412_620_000, 1_797_416_220_000)),
            true,
        )
        .unwrap();
        let body = &request.body.as_ref().unwrap()["Body"];
        assert_eq!(body["ProposedStartTime"], "2026-12-16T09:17:00.000");
        assert_eq!(body["ProposedEndTime"], "2026-12-16T10:17:00.000");
    }

    #[test]
    fn a_meeting_called_off_is_removed_without_telling_anybody() {
        let request = remove_meeting_request(&draft());
        let body = body_of(&request);
        assert_eq!(body["Items"][0]["__type"], "RemoveItem:#Exchange");
        assert_eq!(body["MessageDisposition"], "SendAndSaveCopy");
        assert!(!request.idempotent);
    }

    #[test]
    fn a_draft_is_updated_field_by_field_in_its_known_version() {
        let request = update_draft_request(&draft(), &message());
        assert_eq!(request.headers["Action"], "UpdateItem");
        assert!(!request.idempotent);
        let body = body_of(&request);
        assert_eq!(body["MessageDisposition"], "SaveOnly");
        assert_eq!(body["ConflictResolution"], "AlwaysOverwrite");
        let change = &body["ItemChanges"][0];
        assert_eq!(change["ItemId"]["Id"], "DRAFT");
        assert_eq!(change["ItemId"]["ChangeKey"], "CK1");
        let updates = change["Updates"].as_array().unwrap();
        let paths: Vec<&str> = updates
            .iter()
            .map(|update| update["Path"]["FieldURI"].as_str().unwrap())
            .collect();
        assert_eq!(
            paths,
            [
                "Subject",
                "Body",
                "ToRecipients",
                "CcRecipients",
                "BccRecipients"
            ]
        );
        for update in updates {
            assert_eq!(update["__type"], "SetItemField:#Exchange");
            let name = update["Path"]["FieldURI"].as_str().unwrap();
            assert!(
                update["Item"].get(name).is_some(),
                "{name} carries its value"
            );
        }
    }

    #[test]
    fn sending_is_the_only_request_with_a_sending_disposition() {
        let send = send_draft_request(&draft(), &message());
        assert_eq!(body_of(&send)["MessageDisposition"], "SendAndSaveCopy");
        assert!(!send.idempotent, "a send is never retried");
        for request in [
            create_draft_request(&message()),
            update_draft_request(&draft(), &message()),
            set_read_request(&draft(), true),
            set_flag_request(&draft(), true),
        ] {
            assert_eq!(
                body_of(&request)["MessageDisposition"],
                "SaveOnly",
                "{}",
                request.label
            );
        }
        for request in [
            move_items_request(&["A".into()], "FOLDER"),
            delete_items_request(&["A".into()]),
        ] {
            assert!(
                !request
                    .body
                    .as_ref()
                    .unwrap()
                    .to_string()
                    .contains("Send\""),
                "{}",
                request.label
            );
        }
    }

    #[test]
    fn marks_touch_one_message_and_one_field() {
        let read = set_read_request(&draft(), true);
        let updates = body_of(&read)["ItemChanges"][0]["Updates"]
            .as_array()
            .unwrap();
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0]["Path"]["FieldURI"], "IsRead");
        assert_eq!(updates[0]["Item"]["IsRead"], true);
        assert_eq!(body_of(&read)["SuppressReadReceipts"], true);

        let flag = set_flag_request(&draft(), true);
        let update = &body_of(&flag)["ItemChanges"][0]["Updates"][0];
        assert_eq!(update["Item"]["Flag"]["FlagStatus"], "Flagged");
        let clear = set_flag_request(&draft(), false);
        assert_eq!(
            body_of(&clear)["ItemChanges"][0]["Updates"][0]["Item"]["Flag"]["FlagStatus"],
            "NotFlagged"
        );
    }

    #[test]
    fn a_delete_only_moves_to_the_deleted_items() {
        let request = delete_items_request(&["A".into(), "B".into()]);
        assert_eq!(request.headers["Action"], "DeleteItem");
        let body = body_of(&request);
        assert_eq!(body["DeleteType"], "MoveToDeletedItems");
        assert_eq!(body["ItemIds"].as_array().unwrap().len(), 2);
        assert!(!request.idempotent);

        let moved = move_items_request(&["A".into()], "FOLDER");
        assert_eq!(moved.headers["Action"], "MoveItem");
        assert_eq!(
            body_of(&moved)["ToFolderId"]["BaseFolderId"]["Id"],
            "FOLDER"
        );
        assert_eq!(body_of(&moved)["ItemIds"][0]["Id"], "A");
    }

    #[test]
    fn the_answer_of_a_write_gives_the_new_version_of_the_item() {
        let written = parse_written_item(&fixture("create-item.json"))
            .unwrap()
            .unwrap();
        assert_eq!(written.id.len(), 68);
        assert!(written.change_key.is_some());

        // After a send there is no item to give back.
        let sent = json!({"Body": {"ResponseMessages": {"Items": [
            {"ResponseClass": "Success", "ResponseCode": "NoError", "Items": null}
        ]}}});
        assert_eq!(parse_written_item(&sent).unwrap(), None);

        let refused = json!({"Body": {"ResponseMessages": {"Items": [
            {"ResponseClass": "Error", "ResponseCode": "ErrorIrresolvableConflict", "MessageText": "The send or update operation could not be performed because the change key passed in the request does not match the current change key for the item."}
        ]}}});
        let error = parse_written_item(&refused).unwrap_err();
        assert!(
            matches!(&error, BridgeError::Service { code, .. } if code == "ErrorIrresolvableConflict"),
            "{error}"
        );
    }

    #[test]
    fn moved_messages_come_back_with_their_new_ids_in_order() {
        let answer = json!({"Body": {"ResponseMessages": {"Items": [
            {"ResponseClass": "Success", "Items": [{"ItemId": {"Id": "NEW-A"}}]},
            {"ResponseClass": "Success", "Items": []}
        ]}}});
        assert_eq!(
            parse_moved_items(&answer, 3).unwrap(),
            [Some("NEW-A".to_owned()), None, None]
        );
    }

    #[test]
    fn a_file_is_added_to_the_draft_in_its_version_and_never_retried() {
        let request = create_attachment_request(
            &draft(),
            &FileToAttach {
                name: "plan.pdf",
                content_type: "application/pdf",
                content: b"%PDF-1.7",
            },
        );
        assert_eq!(request.headers["Action"], "CreateAttachment");
        assert!(
            !request.idempotent,
            "a file must never be added twice by a retry"
        );
        assert!(request.timeout >= std::time::Duration::from_secs(60));
        let body = body_of(&request);
        assert_eq!(body["__type"], "CreateAttachmentRequest:#Exchange");
        assert_eq!(body["ParentItemId"]["Id"], draft().id);
        assert_eq!(body["ParentItemId"]["ChangeKey"], "CK1");
        let file = &body["Attachments"][0];
        assert_eq!(file["__type"], "FileAttachment:#Exchange");
        assert_eq!(file["Name"], "plan.pdf");
        assert_eq!(file["ContentType"], "application/pdf");
        assert_eq!(file["IsInline"], false);
        assert_eq!(file["Content"], "JVBERi0xLjc=");
        assert!(
            !request.body.as_ref().unwrap().to_string().contains("Send"),
            "adding a file sends nothing"
        );
    }

    #[test]
    fn the_answer_of_an_added_file_gives_the_new_version_of_the_draft() {
        let answer = json!({"Body": {"ResponseMessages": {"Items": [
            {"ResponseClass": "Success", "ResponseCode": "NoError", "Attachments": [
                {"__type": "FileAttachment:#Exchange", "AttachmentId": {"Id": "ATT", "RootItemId": "DRAFT", "RootItemChangeKey": "CK2"}, "Name": "plan.pdf"}
            ]}
        ]}}});
        assert_eq!(
            parse_created_attachment(&answer).unwrap(),
            Some(ItemRef {
                id: "DRAFT".into(),
                change_key: Some("CK2".into())
            })
        );
        let refused = json!({"Body": {"ResponseMessages": {"Items": [
            {"ResponseClass": "Error", "ResponseCode": "ErrorAttachmentSizeLimitExceeded", "MessageText": "too large"}
        ]}}});
        assert!(matches!(
            parse_created_attachment(&refused).unwrap_err(),
            BridgeError::Service { code, .. } if code == "ErrorAttachmentSizeLimitExceeded"
        ));
    }
}

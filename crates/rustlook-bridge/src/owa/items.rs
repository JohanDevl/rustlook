//! The messages of a folder: `FindItem` with the list shape of Outlook Web.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::bridge::Bridge;
use crate::error::BridgeError;
use crate::owa::ews::{envelope, folder_id, parse_date, property, response_message};
use crate::owa::meetings::{self, ItemKind};
use crate::owa::service_request;
use crate::request::Request;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawId {
    id: String,
    #[serde(default)]
    change_key: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct RawMailbox {
    #[serde(default)]
    pub(crate) name: Option<String>,
    #[serde(default)]
    pub(crate) email_address: Option<String>,
    /// `Mailbox` for a mailbox of the directory, `OneOff` for an outside address.
    #[serde(default)]
    pub(crate) mailbox_type: Option<String>,
}

impl RawMailbox {
    /// Whether the address is a mailbox of the organization's own directory.
    pub(crate) fn is_internal(&self) -> bool {
        self.mailbox_type.as_deref() == Some("Mailbox")
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct RawPerson {
    #[serde(default)]
    pub(crate) mailbox: RawMailbox,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawFlag {
    #[serde(default)]
    flag_status: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawMessage {
    item_id: RawId,
    #[serde(default)]
    parent_folder_id: Option<RawId>,
    #[serde(default)]
    conversation_id: Option<RawId>,
    #[serde(default)]
    subject: Option<String>,
    #[serde(default)]
    preview: Option<String>,
    #[serde(default)]
    display_to: Option<String>,
    #[serde(default)]
    from: Option<RawPerson>,
    #[serde(default)]
    sender: Option<RawPerson>,
    #[serde(default)]
    date_time_received: Option<String>,
    #[serde(default)]
    date_time_sent: Option<String>,
    #[serde(default)]
    is_read: bool,
    #[serde(default)]
    is_draft: bool,
    #[serde(default)]
    has_attachments: bool,
    #[serde(default)]
    importance: Option<String>,
    #[serde(default)]
    flag: Option<RawFlag>,
    #[serde(default)]
    size: i64,
}

/// A name and an address.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub address: String,
}

impl From<RawMailbox> for Person {
    fn from(mailbox: RawMailbox) -> Self {
        Person {
            name: mailbox.name.unwrap_or_default(),
            address: mailbox.email_address.unwrap_or_default(),
        }
    }
}

/// A line of the message list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageSummary {
    pub id: String,
    pub change_key: Option<String>,
    pub folder_id: Option<String>,
    pub conversation_id: Option<String>,
    pub subject: String,
    pub preview: String,
    pub from: Person,
    /// Whether the sender is a mailbox of the organization's own directory.
    pub from_internal: bool,
    /// The names of the recipients as the list shows them, separated by `;`.
    pub display_to: String,
    /// Unix milliseconds.
    pub received_at: Option<i64>,
    pub sent_at: Option<i64>,
    pub is_read: bool,
    pub is_draft: bool,
    /// Flagged for follow-up and not completed yet.
    pub is_flagged: bool,
    pub has_attachments: bool,
    /// `Low`, `Normal` or `High`.
    pub importance: String,
    pub size: i64,
    /// Whether it is about a meeting. `None` when the answer does not say.
    pub kind: Option<ItemKind>,
}

impl From<RawMessage> for MessageSummary {
    fn from(raw: RawMessage) -> Self {
        let date = |text: Option<String>| text.as_deref().and_then(parse_date);
        MessageSummary {
            id: raw.item_id.id,
            change_key: raw.item_id.change_key,
            folder_id: raw.parent_folder_id.map(|folder| folder.id),
            conversation_id: raw.conversation_id.map(|conversation| conversation.id),
            subject: raw.subject.unwrap_or_default(),
            preview: raw.preview.unwrap_or_default(),
            display_to: raw.display_to.unwrap_or_default(),
            from_internal: raw
                .from
                .as_ref()
                .or(raw.sender.as_ref())
                .is_some_and(|person| person.mailbox.is_internal()),
            from: raw
                .from
                .or(raw.sender)
                .map(|person| Person::from(person.mailbox))
                .unwrap_or_default(),
            received_at: date(raw.date_time_received),
            sent_at: date(raw.date_time_sent),
            is_read: raw.is_read,
            is_draft: raw.is_draft,
            is_flagged: raw.flag.is_some_and(|flag| flag.flag_status == "Flagged"),
            has_attachments: raw.has_attachments,
            importance: raw.importance.unwrap_or_else(|| "Normal".to_owned()),
            size: raw.size,
            kind: None,
        }
    }
}

/// A slice of a folder, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagePage {
    pub messages: Vec<MessageSummary>,
    /// How many messages the folder has in all.
    pub total: Option<i64>,
    /// Whether this slice reaches the oldest message of the folder.
    pub is_last: bool,
}

/// Asks for `limit` messages of a folder from `offset`, newest first, with what the list
/// shows: sender, subject, preview, dates and flags.
pub fn find_items_request(folder: &str, offset: usize, limit: usize) -> Request {
    let body = json!({
        "ItemShape": {"__type": "ItemResponseShape:#Exchange", "BaseShape": "IdOnly"},
        "ShapeName": "MailListItem",
        "Traversal": "Shallow",
        "ViewFilter": "All",
        "ParentFolderIds": [folder_id(folder)],
        "Paging": {
            "__type": "IndexedPageView:#Exchange",
            "BasePoint": "Beginning",
            "Offset": offset,
            "MaxEntriesReturned": limit,
        },
        "SortOrder": [{
            "__type": "SortResults:#Exchange",
            "Order": "Descending",
            "Path": property("DateTimeReceived"),
        }],
    });
    service_request("FindItem", envelope("FindItem", body), true)
}

/// Reads the answer of [`find_items_request`]. Items that are not mail (meeting requests are
/// mail; contacts or tasks dropped into a mail folder are not) are skipped.
pub fn parse_items(answer: &Value) -> Result<MessagePage, BridgeError> {
    let root = response_message(answer)?
        .get("RootFolder")
        .filter(|root| root.is_object())
        .ok_or_else(|| BridgeError::Decode("FindItem gave no root folder".into()))?;
    let mut messages = Vec::new();
    for item in root
        .get("Items")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        if item.get("ItemId").is_none() {
            continue;
        }
        let message = serde_json::from_value::<RawMessage>(item.clone())
            .map_err(|error| BridgeError::Decode(format!("message: {error}")))?;
        messages.push(MessageSummary {
            kind: meetings::kind_of(item),
            ..MessageSummary::from(message)
        });
    }
    Ok(MessagePage {
        messages,
        total: root.get("TotalItemsInView").and_then(Value::as_i64),
        is_last: root
            .get("IncludesLastItemInRange")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// A page of the messages of a folder.
pub async fn messages(
    bridge: &dyn Bridge,
    folder: &str,
    offset: usize,
    limit: usize,
) -> Result<MessagePage, BridgeError> {
    let answer = bridge
        .send(find_items_request(folder, offset, limit))
        .await?;
    parse_items(&answer.body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::MockBridge;
    use crate::owa::tests::fixture;
    use crate::request::Response;

    #[test]
    fn the_request_pages_through_a_folder_newest_first() {
        let request = find_items_request("FOLDER", 100, 50);
        assert_eq!(request.headers["Action"], "FindItem");
        assert!(request.idempotent && request.with_session);
        let body = &request.body.as_ref().unwrap()["Body"];
        assert_eq!(body["ShapeName"], "MailListItem");
        assert_eq!(body["ParentFolderIds"][0]["Id"], "FOLDER");
        assert_eq!(body["Paging"]["Offset"], 100);
        assert_eq!(body["Paging"]["MaxEntriesReturned"], 50);
        assert_eq!(body["SortOrder"][0]["Order"], "Descending");
        assert_eq!(body["SortOrder"][0]["Path"]["FieldURI"], "DateTimeReceived");
    }

    #[test]
    fn a_page_is_read_with_everything_the_list_shows() {
        let page = parse_items(&fixture("find-item.json")).unwrap();
        assert_eq!(page.messages.len(), 4);
        assert_eq!(page.total, Some(1240));
        assert!(!page.is_last);

        let first = &page.messages[0];
        assert_eq!(first.subject, "Plan de livraison 0.2");
        assert_eq!(first.from.name, "Grace Hopper");
        assert_eq!(first.from.address, "grace.hopper@example.com");
        assert_eq!(first.display_to, "Ada Lovelace");
        assert_eq!(first.received_at, Some(1_797_412_620_000));
        assert!(!first.is_read && first.is_flagged && !first.has_attachments);
        assert_eq!(first.importance, "High");
        assert!(first.change_key.is_some() && first.conversation_id.is_some());

        assert_eq!(first.kind, Some(ItemKind::Message));

        assert!(!first.from_internal, "an outside address");
        assert!(page.messages[1].has_attachments);
        assert!(
            page.messages[1].from_internal,
            "a mailbox of the organization's directory"
        );
        assert!(
            !page.messages[2].is_flagged,
            "a completed flag is not a pending one"
        );
    }

    #[test]
    fn a_draft_without_sender_or_subject_is_still_a_message() {
        let page = parse_items(&fixture("find-item.json")).unwrap();
        let draft = &page.messages[3];
        assert!(draft.is_draft);
        assert_eq!(draft.subject, "");
        assert_eq!(draft.from, Person::default());
        assert_eq!(draft.importance, "Low");
    }

    #[test]
    fn a_refused_call_says_why() {
        let error = parse_items(&fixture("find-item-error.json")).unwrap_err();
        assert!(
            matches!(&error, BridgeError::Service { code, .. } if code == "ErrorFolderNotFound"),
            "{error}"
        );
    }

    #[test]
    fn an_empty_folder_is_an_empty_last_page() {
        let answer = json!({"Body": {"ResponseMessages": {"Items": [{
            "ResponseClass": "Success",
            "RootFolder": {"Items": [], "TotalItemsInView": 0, "IncludesLastItemInRange": true}
        }]}}});
        let page = parse_items(&answer).unwrap();
        assert!(page.messages.is_empty() && page.is_last);
        assert_eq!(page.total, Some(0));
    }

    #[tokio::test]
    async fn messages_sends_the_request_and_reads_the_answer() {
        let bridge = MockBridge::new(|request| {
            assert_eq!(
                request.body.as_ref().unwrap()["Body"]["Paging"]["Offset"],
                0
            );
            Ok(Response::ok(fixture("find-item.json")))
        });
        let page = messages(&bridge, "FOLDER", 0, 50).await.unwrap();
        assert_eq!(page.messages.len(), 4);
    }
}

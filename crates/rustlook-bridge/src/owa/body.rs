//! One message in full: `GetItem` with its body, its recipients and its attachment list.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::bridge::Bridge;
use crate::error::BridgeError;
use crate::owa::ews::{envelope, item_id, property, response_message};
use crate::owa::items::{Person, RawMailbox, RawPerson};
use crate::owa::meetings::{self, ItemKind};
use crate::owa::service_request;
use crate::request::Request;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawBody {
    #[serde(default)]
    body_type: String,
    #[serde(default)]
    value: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawAttachmentId {
    id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawAttachment {
    attachment_id: RawAttachmentId,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    content_type: Option<String>,
    #[serde(default)]
    size: i64,
    #[serde(default)]
    is_inline: bool,
    #[serde(default)]
    content_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawItem {
    #[serde(default)]
    body: Option<RawBody>,
    #[serde(default)]
    unique_body: Option<RawBody>,
    #[serde(default)]
    to_recipients: Vec<RawMailbox>,
    #[serde(default)]
    cc_recipients: Vec<RawMailbox>,
    #[serde(default)]
    bcc_recipients: Vec<RawMailbox>,
    #[serde(default)]
    attachments: Vec<RawAttachment>,
    #[serde(default)]
    from: Option<RawPerson>,
}

/// A file attached to a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentInfo {
    pub id: String,
    pub name: String,
    pub content_type: String,
    pub size: i64,
    pub is_inline: bool,
    /// What `cid:` references in the body use for an inline picture.
    pub content_id: Option<String>,
}

/// The body of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyText {
    Html(String),
    Plain(String),
}

/// What opening a message needs beyond its line in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageDetails {
    pub body: BodyText,
    pub to: Vec<Person>,
    pub cc: Vec<Person>,
    pub bcc: Vec<Person>,
    pub attachments: Vec<AttachmentInfo>,
    /// Whether the sender is a mailbox of the organization's own directory. Only the
    /// message says it: its line in the list calls every sender an outside address.
    /// `None` when the answer has no sender.
    pub from_internal: Option<bool>,
    /// Whether the message is about a meeting.
    pub kind: ItemKind,
}

/// Asks for the body of a message as HTML, with recipients and attachments.
pub fn get_item_request(id: &str) -> Request {
    let properties = [
        "Body",
        "ToRecipients",
        "CcRecipients",
        "BccRecipients",
        "Attachments",
        "From",
    ];
    let body = json!({
        "ItemShape": {
            "__type": "ItemResponseShape:#Exchange",
            "BaseShape": "IdOnly",
            "BodyType": "HTML",
            // Outlook Web strips scripts on its side too. Rustlook sanitizes again anyway.
            "FilterHtmlContent": true,
            "AdditionalProperties": properties.map(property),
        },
        "ItemIds": [item_id(id)],
    });
    service_request("GetItem", envelope("GetItem", body), true)
}

/// Reads the answer of [`get_item_request`].
pub fn parse_item(answer: &Value) -> Result<MessageDetails, BridgeError> {
    let item = response_message(answer)?
        .pointer("/Items/0")
        .ok_or_else(|| BridgeError::Decode("GetItem gave no item".into()))?;
    let raw: RawItem = serde_json::from_value(item.clone())
        .map_err(|error| BridgeError::Decode(format!("item: {error}")))?;
    let body = match raw.body.or(raw.unique_body) {
        Some(body) if body.body_type.eq_ignore_ascii_case("text") => BodyText::Plain(body.value),
        Some(body) => BodyText::Html(body.value),
        None => BodyText::Plain(String::new()),
    };
    let people = |mailboxes: Vec<RawMailbox>| mailboxes.into_iter().map(Person::from).collect();
    Ok(MessageDetails {
        kind: meetings::kind_of(item).unwrap_or_default(),
        from_internal: raw.from.map(|from| from.mailbox.is_internal()),
        body,
        to: people(raw.to_recipients),
        cc: people(raw.cc_recipients),
        bcc: people(raw.bcc_recipients),
        attachments: raw
            .attachments
            .into_iter()
            .map(|attachment| AttachmentInfo {
                id: attachment.attachment_id.id,
                name: attachment.name.unwrap_or_default(),
                content_type: attachment.content_type.unwrap_or_default(),
                size: attachment.size,
                is_inline: attachment.is_inline,
                content_id: attachment.content_id.filter(|id| !id.is_empty()),
            })
            .collect(),
    })
}

/// The body, recipients and attachment list of a message.
pub async fn details(bridge: &dyn Bridge, id: &str) -> Result<MessageDetails, BridgeError> {
    let answer = bridge.send(get_item_request(id)).await?;
    parse_item(&answer.body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owa::tests::fixture;

    #[test]
    fn the_request_asks_for_an_html_body_recipients_and_attachments() {
        let request = get_item_request("ITEM");
        assert_eq!(request.headers["Action"], "GetItem");
        assert!(request.idempotent && request.with_session);
        let body = &request.body.as_ref().unwrap()["Body"];
        assert_eq!(body["ItemIds"][0]["Id"], "ITEM");
        assert_eq!(body["ItemShape"]["BodyType"], "HTML");
        let asked = body["ItemShape"]["AdditionalProperties"].to_string();
        for property in [
            "Body",
            "ToRecipients",
            "CcRecipients",
            "Attachments",
            "From",
        ] {
            assert!(asked.contains(property), "{property}");
        }
    }

    #[test]
    fn a_message_is_read_with_body_recipients_and_attachments() {
        let details = parse_item(&fixture("get-item.json")).unwrap();
        assert!(
            matches!(&details.body, BodyText::Html(html) if html.contains("<p>Bonjour Ada,</p>"))
        );
        assert_eq!(details.from_internal, Some(true), "a colleague");
        assert_eq!(details.kind, ItemKind::Message);
        assert_eq!(details.to.len(), 2);
        assert_eq!(details.to[0].name, "Ada Lovelace");
        assert_eq!(details.to[0].address, "ada.lovelace@example.com");
        assert_eq!(details.cc.len(), 1);
        assert!(details.bcc.is_empty());
        assert_eq!(details.attachments.len(), 2);
        let file = &details.attachments[0];
        assert_eq!(
            (file.name.as_str(), file.size, file.is_inline),
            ("rapport.pdf", 48_213, false)
        );
        let logo = &details.attachments[1];
        assert!(logo.is_inline);
        assert_eq!(logo.content_id.as_deref(), Some("logo@example"));
    }

    #[test]
    fn a_plain_text_body_and_a_missing_body_are_plain() {
        let plain = json!({"Body": {"ResponseMessages": {"Items": [{"ResponseClass": "Success", "Items": [
            {"Body": {"BodyType": "Text", "Value": "Bonjour"}}
        ]}]}}});
        assert_eq!(
            parse_item(&plain).unwrap().body,
            BodyText::Plain("Bonjour".into())
        );
        let empty = json!({"Body": {"ResponseMessages": {"Items": [{"ResponseClass": "Success", "Items": [{}]}]}}});
        assert_eq!(
            parse_item(&empty).unwrap().body,
            BodyText::Plain(String::new())
        );
    }

    #[test]
    fn a_message_that_is_gone_is_a_refusal() {
        let gone = json!({"Body": {"ResponseMessages": {"Items": [
            {"ResponseClass": "Error", "ResponseCode": "ErrorItemNotFound", "MessageText": "The specified object was not found in the store."}
        ]}}});
        let error = parse_item(&gone).unwrap_err();
        assert!(
            matches!(&error, BridgeError::Service { code, .. } if code == "ErrorItemNotFound"),
            "{error}"
        );
    }

    #[test]
    fn an_outside_sender_or_none_at_all_is_told_apart() {
        let answer = |from: Value| {
            json!({"Body": {"ResponseMessages": {"Items": [{
                "ResponseClass": "Success",
                "Items": [{"Body": {"BodyType": "HTML", "Value": "<p>x</p>"}, "From": from}]
            }]}}})
        };
        let outside =
            json!({"Mailbox": {"EmailAddress": "news@example.net", "MailboxType": "OneOff"}});
        assert_eq!(
            parse_item(&answer(outside)).unwrap().from_internal,
            Some(false)
        );
        assert_eq!(
            parse_item(&answer(Value::Null)).unwrap().from_internal,
            None
        );
    }
}

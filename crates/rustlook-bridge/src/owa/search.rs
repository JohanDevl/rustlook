//! Searching the whole mailbox on the server: the search service Outlook Web itself uses.
//!
//! Verified on a real mailbox (2026-12-16): the page's own session is enough, and a result
//! names its message by the same id as the message lists do, and its folder likewise.

use std::hash::{BuildHasher, Hasher};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::bridge::Bridge;
use crate::error::BridgeError;
use crate::owa::ews::parse_date;
use crate::owa::items::{MessageSummary, Person};
use crate::owa::meetings::kind_of_class;
use crate::request::Request;

pub const SEARCH_PATH: &str = "/searchservice/api/v2/query";

/// A random id in the shape the service expects for a request, e.g.
/// `3f2b8c1e-9a4d-4e6f-8b1a-2c3d4e5f6a7b`. It only ties the log lines of one search
/// together on Microsoft's side.
pub(crate) fn request_id() -> String {
    let random = || {
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
    };
    let (high, low) = (random(), random());
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        high >> 32,
        (high >> 16) & 0xffff,
        high & 0x0fff,
        0x8000 | (low >> 48) & 0x3fff,
        low & 0xffff_ffff_ffff
    )
}

/// Asks for the `limit` best messages matching `text` anywhere in the mailbox, the deleted
/// items included, newest first after the top results.
pub fn search_request(text: &str, limit: usize) -> Request {
    let body = json!({
        "Cvid": request_id(),
        "LogicalId": request_id(),
        "Scenario": {"Name": "owa.react"},
        "TimeZone": "UTC",
        "TextDecorations": "Off",
        "EntityRequests": [{
            "EntityType": "Message",
            "ContentSources": ["Exchange"],
            "Filter": {"Or": [
                {"Term": {"DistinguishedFolderName": "msgfolderroot"}},
                {"Term": {"DistinguishedFolderName": "DeletedItems"}},
            ]},
            "From": 0,
            "Size": limit,
            "Query": {"QueryString": text},
            "RefiningQueries": null,
            "Sort": [
                {"Field": "Score", "SortDirection": "Desc", "Count": 3},
                {"Field": "Time", "SortDirection": "Desc"},
            ],
            "EnableTopResults": true,
            "TopResultsCount": 3,
        }],
        // The words are searched as typed: no "did you mean".
        "QueryAlterationOptions": {"EnableSuggestion": false, "EnableAlteration": false},
    });
    Request::post_read(SEARCH_PATH, body)
        .with_session()
        .label("Search")
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawId {
    id: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawAddress {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    address: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawPerson {
    #[serde(default)]
    email_address: RawAddress,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawSource {
    /// The id the message lists use. `Id` and `ItemId` are in another format.
    immutable_id: String,
    parent_folder_id: RawId,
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
    flag_status: Option<String>,
    #[serde(default)]
    size: i64,
    #[serde(default)]
    item_class: Option<String>,
}

/// The id of a search result as the message lists write it. The search service writes the
/// same id in Exchange's URL-safe alphabet (`-` for `/`, `_` for `+`), the mailbox service
/// in standard base64: without this, a message found by the search would not be recognized
/// as one the cache already has. Checked on a real mailbox.
fn list_id(id: &str) -> String {
    id.replace('-', "/").replace('_', "+")
}

/// A message the search found, as a line of a message list.
pub fn parse_search(answer: &Value) -> Result<Vec<MessageSummary>, BridgeError> {
    let sets = answer
        .get("EntitySets")
        .and_then(Value::as_array)
        .ok_or_else(|| BridgeError::Decode("the search gave no entity sets".into()))?;
    let mut found = Vec::new();
    let results = sets
        .iter()
        .filter_map(|set| set.get("ResultSets").and_then(Value::as_array))
        .flatten()
        .filter_map(|set| set.get("Results").and_then(Value::as_array))
        .flatten();
    for result in results {
        // Results of other kinds (files, people) have no message behind them.
        let Some(source) = result.get("Source").filter(|source| {
            source.get("ImmutableId").is_some() && source.get("ParentFolderId").is_some()
        }) else {
            continue;
        };
        let raw: RawSource = serde_json::from_value(source.clone())
            .map_err(|error| BridgeError::Decode(format!("search result: {error}")))?;
        let date = |text: Option<String>| text.as_deref().and_then(parse_date);
        let person = raw.from.or(raw.sender).unwrap_or_default().email_address;
        found.push(MessageSummary {
            id: list_id(&raw.immutable_id),
            // The search does not give the version of the message: the next sync will.
            change_key: None,
            folder_id: Some(list_id(&raw.parent_folder_id.id)),
            conversation_id: raw.conversation_id.map(|conversation| conversation.id),
            subject: raw.subject.unwrap_or_default(),
            preview: raw.preview.unwrap_or_default(),
            from: Person {
                name: person.name.unwrap_or_default(),
                address: person.address.unwrap_or_default(),
            },
            // The search does not say; the next sync of the folder does.
            from_internal: false,
            display_to: raw.display_to.unwrap_or_default(),
            received_at: date(raw.date_time_received),
            sent_at: date(raw.date_time_sent),
            is_read: raw.is_read,
            is_draft: raw.is_draft,
            is_flagged: raw.flag_status.as_deref() == Some("Flagged"),
            has_attachments: raw.has_attachments,
            importance: raw.importance.unwrap_or_else(|| "Normal".to_owned()),
            size: raw.size,
            kind: kind_of_class(raw.item_class.as_deref()),
        });
    }
    Ok(found)
}

/// The messages of the whole mailbox matching `text`.
pub async fn search(
    bridge: &dyn Bridge,
    text: &str,
    limit: usize,
) -> Result<Vec<MessageSummary>, BridgeError> {
    let answer = bridge.send(search_request(text, limit)).await?;
    parse_search(&answer.body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::MockBridge;
    use crate::owa::tests::fixture;
    use crate::request::{Method, Response};

    #[test]
    fn the_request_is_a_read_of_the_whole_mailbox_with_the_session_of_the_page() {
        let request = search_request("plan de livraison", 25);
        assert_eq!(request.method, Method::Post);
        assert_eq!(request.url, SEARCH_PATH);
        assert!(request.idempotent && request.with_session);
        assert!(request.headers["Content-Type"].starts_with("application/json"));
        let body = request.body.as_ref().unwrap();
        let entity = &body["EntityRequests"][0];
        assert_eq!(entity["EntityType"], "Message");
        assert_eq!(entity["Query"]["QueryString"], "plan de livraison");
        assert_eq!(entity["Size"], 25);
        assert_eq!(
            entity["Filter"]["Or"][0]["Term"]["DistinguishedFolderName"],
            "msgfolderroot"
        );
    }

    #[test]
    fn request_ids_look_like_uuids_and_differ() {
        let (first, second) = (request_id(), request_id());
        assert_ne!(first, second);
        for id in [first, second] {
            let parts: Vec<&str> = id.split('-').collect();
            let lengths: Vec<usize> = parts.iter().map(|part| part.len()).collect();
            assert_eq!(lengths, [8, 4, 4, 4, 12], "{id}");
            assert!(
                id.chars().all(|c| c == '-' || c.is_ascii_hexdigit()),
                "{id}"
            );
            assert!(parts[2].starts_with('4'), "{id}");
        }
    }

    #[test]
    fn results_become_lines_of_a_message_list_in_their_folder() {
        let found = parse_search(&fixture("search.json")).unwrap();
        assert_eq!(
            found.len(),
            2,
            "the result that is not a message is left out"
        );
        let first = &found[0];
        assert_eq!(first.subject, "Contrat de maintenance signé");
        assert_eq!(first.from.name, "Hélène Dupont");
        assert_eq!(first.from.address, "helene.dupont@example.org");
        assert_eq!(first.received_at, Some(1_719_823_500_000));
        assert_eq!(
            first.id.len(),
            68,
            "the id of the message lists, not the REST one"
        );
        assert_eq!(first.folder_id.as_ref().map(String::len), Some(120));
        assert!(first.is_read && first.has_attachments && !first.is_flagged);
        assert_eq!(first.display_to, "Ada Lovelace");
        assert_eq!(first.change_key, None);
        assert!(found[1].is_flagged);
        assert_eq!(found[1].importance, "High");
    }

    #[test]
    fn ids_come_back_in_the_alphabet_of_the_message_lists() {
        assert_eq!(list_id("AAkALgAA-EWg0A_x-y"), "AAkALgAA/EWg0A+x/y");
        assert_eq!(list_id("AAMkAD+x/y="), "AAMkAD+x/y=");
        let answer = json!({"EntitySets": [{"ResultSets": [{"Results": [
            {"Source": {"ImmutableId": "AAkA-B_C", "ParentFolderId": {"Id": "F-1_2"}}}
        ]}]}]});
        let found = parse_search(&answer).unwrap();
        assert_eq!(found[0].id, "AAkA/B+C");
        assert_eq!(found[0].folder_id.as_deref(), Some("F/1+2"));
    }

    #[test]
    fn no_result_and_another_shape_are_told_apart() {
        let none = json!({"EntitySets": [{"EntityType": "Message", "ResultSets": [{"Results": [], "Total": 0}]}]});
        assert!(parse_search(&none).unwrap().is_empty());
        assert!(parse_search(&json!({"EntitySets": []})).unwrap().is_empty());
        assert!(matches!(
            parse_search(&json!({"error": {}})),
            Err(BridgeError::Decode(_))
        ));
        let broken = json!({"EntitySets": [{"ResultSets": [{"Results": [
            {"Source": {"ImmutableId": 3, "ParentFolderId": {"Id": "F"}}}
        ]}]}]});
        assert!(matches!(parse_search(&broken), Err(BridgeError::Decode(_))));
    }

    #[tokio::test]
    async fn search_sends_the_request_and_reads_the_answer() {
        let bridge = MockBridge::new(|request| {
            assert_eq!(request.label, "Search");
            Ok(Response::ok(fixture("search.json")))
        });
        assert_eq!(search(&bridge, "contrat", 10).await.unwrap().len(), 2);
    }
}

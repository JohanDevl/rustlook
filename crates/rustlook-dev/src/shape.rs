//! Turning captured traffic into shapes: key names and value types, never the values.
//!
//! The discovery log must be safe to keep and to read: no mail content, no names, no
//! addresses, no ids, no credentials. A string is replaced by a description of what it looks
//! like, unless its key is one of the few that only ever hold protocol constants.

use rustlook_bridge::redact::{REDACTED, is_sensitive_header, redact};
use serde_json::{Map, Value, json};

/// Keys whose string values are protocol constants (type tags, enum names), kept as they are
/// when they also look like an identifier.
const CONSTANT_KEYS: [&str; 22] = [
    "__type",
    "Action",
    "BaseShape",
    "BodyType",
    "Traversal",
    "ViewFilter",
    "Basepoint",
    "BasePoint",
    "FieldURI",
    "Order",
    "RequestServerVersion",
    "ConversationShapeName",
    "ItemShapeName",
    "ShapeName",
    "SortOrder",
    "FocusedViewFilter",
    "MessageDisposition",
    "DeleteType",
    "ResponseClass",
    "ResponseCode",
    "EntityType",
    "Scenario",
];

/// Request headers whose values describe the call and hold nothing personal.
const STRUCTURAL_HEADERS: [&str; 9] = [
    "action",
    "accept",
    "content-type",
    "prefer",
    "x-req-source",
    "x-owa-hosted-ux",
    "x-owa-actionsource",
    "x-requested-with",
    "x-ms-appname",
];

/// Query parameters whose values name the call.
const STRUCTURAL_QUERY: [&str; 4] = ["action", "app", "n", "api-version"];

const MAX_DEPTH: usize = 14;
const MAX_KEYS: usize = 300;
const ARRAY_SAMPLE: usize = 20;

fn is_identifier(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 80
        && text
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "_:#.-".contains(character))
}

/// The names `typeof` gives. They say nothing about anybody, and exploring the page with
/// `typeof` is how its API surface is mapped.
const TYPE_NAMES: [&str; 8] = [
    "function",
    "object",
    "string",
    "number",
    "boolean",
    "undefined",
    "symbol",
    "bigint",
];

/// What a string looks like, without giving it away.
fn describe(text: &str) -> String {
    if TYPE_NAMES.contains(&text) {
        return text.to_owned();
    }
    let length = text.chars().count();
    let digits = text.chars().filter(char::is_ascii_digit).count();
    let kind = if text.is_empty() {
        "empty"
    } else if text.len() >= 19 && text.as_bytes()[4] == b'-' && text.contains('T') && digits >= 12 {
        "date"
    } else if text.contains('@') && !text.contains(' ') {
        "email"
    } else if text.starts_with("http://") || text.starts_with("https://") {
        "url"
    } else if text.trim_start().starts_with('<') {
        "markup"
    } else if text.starts_with('{') || text.starts_with('[') {
        "json"
    } else if length >= 24 && !text.contains(' ') {
        "id"
    } else {
        "string"
    };
    format!("<{kind}:{length}>")
}

/// The shape of `value`: the same structure, with every value replaced by its type.
pub fn shape(value: &Value) -> Value {
    shape_at(value, None, 0)
}

fn shape_at(value: &Value, key: Option<&str>, depth: usize) -> Value {
    if depth > MAX_DEPTH {
        return json!("<deeper>");
    }
    match value {
        Value::Null => json!("<null>"),
        Value::Bool(_) => json!("<bool>"),
        Value::Number(_) => json!("<number>"),
        Value::String(text) => {
            let constant = key.is_some_and(|key| CONSTANT_KEYS.contains(&key));
            if constant && is_identifier(text) {
                json!(text)
            } else {
                json!(describe(text))
            }
        }
        Value::Array(items) => {
            let merged = items
                .iter()
                .take(ARRAY_SAMPLE)
                .map(|item| shape_at(item, key, depth + 1))
                .reduce(merge)
                .unwrap_or(Value::Null);
            json!({"<array>": items.len(), "of": merged})
        }
        Value::Object(fields) => {
            let mut shaped = Map::new();
            for (name, field) in fields.iter().take(MAX_KEYS) {
                shaped.insert(safe_key(name), shape_at(field, Some(name), depth + 1));
            }
            if fields.len() > MAX_KEYS {
                shaped.insert("<more keys>".into(), json!(fields.len() - MAX_KEYS));
            }
            Value::Object(shaped)
        }
    }
}

/// Object keys are field names, but some answers key objects by id or address.
fn safe_key(name: &str) -> String {
    if name.contains('@') || name.chars().count() > 60 || name.contains(' ') {
        describe(name)
    } else {
        name.to_owned()
    }
}

/// The union of two shapes, so that optional fields of array elements all show up.
fn merge(left: Value, right: Value) -> Value {
    match (left, right) {
        (Value::Object(mut left), Value::Object(right)) => {
            for (name, value) in right {
                let merged = match left.remove(&name) {
                    Some(existing) => merge(existing, value),
                    None => value,
                };
                left.insert(name, merged);
            }
            Value::Object(left)
        }
        (left, right) if left == right => left,
        (Value::String(left), Value::String(right)) => {
            // Two different constants or two different descriptions: keep both, once.
            let mut kinds: Vec<&str> = left.split(" | ").chain(right.split(" | ")).collect();
            kinds.sort_unstable();
            kinds.dedup();
            // Lengths differ from one element to the next: drop them when types agree.
            let generic: Vec<String> = kinds
                .iter()
                .map(|kind| match kind.split_once(':') {
                    Some((prefix, _)) if prefix.starts_with('<') => format!("{prefix}>"),
                    _ => (*kind).to_owned(),
                })
                .collect();
            let mut generic = generic;
            generic.sort_unstable();
            generic.dedup();
            Value::String(generic.join(" | "))
        }
        (left, _) => left,
    }
}

/// The shape of a body given as text: JSON when it parses, a description otherwise.
pub fn shape_of_text(text: &str) -> Value {
    match serde_json::from_str::<Value>(text) {
        Ok(value) => shape(&value),
        Err(_) => json!(describe(text)),
    }
}

/// Request headers with credentials removed and personal values described.
pub fn shape_headers(headers: &Value) -> Value {
    let Some(headers) = headers.as_object() else {
        return json!({});
    };
    let mut shaped = Map::new();
    for (name, value) in headers {
        let lower = name.to_ascii_lowercase();
        let text = value.as_str().unwrap_or_default();
        let shown = if is_sensitive_header(&lower) {
            json!(REDACTED)
        } else if lower == "x-owa-urlpostdata" {
            // The JSON payload of the call, URL-encoded into a header.
            shape_of_text(&percent_decode(text))
        } else if STRUCTURAL_HEADERS.contains(&lower.as_str()) {
            json!(redact(text).chars().take(200).collect::<String>())
        } else if text.starts_with(['{', '[']) && serde_json::from_str::<Value>(text).is_ok() {
            // Outlook Web passes some parameters as JSON in headers of their own.
            shape_of_text(text)
        } else {
            json!(describe(text))
        };
        shaped.insert(lower, shown);
    }
    Value::Object(shaped)
}

/// Only the names of the response headers.
pub fn header_names(headers: &Value) -> Value {
    let mut names: Vec<String> = headers
        .as_object()
        .map(|headers| {
            headers
                .keys()
                .map(|name| name.to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default();
    names.sort_unstable();
    names.dedup();
    json!(names)
}

/// Host, path and query of a URL. Query values are described unless they name the call.
pub fn shape_url(url: &str) -> Value {
    let Ok(parsed) = url::Url::parse(url) else {
        return json!({"host": "<invalid>", "path": "", "query": {}});
    };
    let mut query = Map::new();
    for (name, value) in parsed.query_pairs() {
        let lower = name.to_ascii_lowercase();
        let shown = if is_sensitive_header(&lower) {
            REDACTED.to_owned()
        } else if STRUCTURAL_QUERY.contains(&lower.as_str()) && is_identifier(&value) {
            value.into_owned()
        } else {
            describe(&value)
        };
        query.insert(name.into_owned(), json!(shown));
    }
    json!({
        "scheme": parsed.scheme(),
        "host": parsed.host_str().unwrap_or_default(),
        "path": shape_path(parsed.path()),
        "query": query,
    })
}

/// A path with its id-like segments described, e.g. `/api/v2/me/messages/<id:152>`.
fn shape_path(path: &str) -> String {
    path.split('/')
        .map(|segment| {
            let decoded = percent_decode(segment);
            if decoded.chars().count() >= 24 || decoded.contains('@') || decoded.contains(' ') {
                describe(&decoded)
            } else {
                segment.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = (bytes[index] == b'%')
            .then(|| bytes.get(index + 1..index + 3))
            .flatten()
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match hex {
            Some(byte) => {
                decoded.push(byte);
                index += 3;
            }
            None => {
                decoded.push(bytes[index]);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_become_types_and_structure_stays() {
        let shaped = shape(&json!({
            "Subject": "Quarterly numbers for Ada",
            "IsRead": false,
            "Size": 1234,
            "Sender": {"Mailbox": {"Name": "Ada Lovelace", "EmailAddress": "ada@example.com"}},
            "Nothing": null,
        }));
        assert_eq!(
            shaped,
            json!({
                "Subject": "<string:25>",
                "IsRead": "<bool>",
                "Size": "<number>",
                "Sender": {"Mailbox": {"Name": "<string:12>", "EmailAddress": "<email:15>"}},
                "Nothing": "<null>",
            })
        );
    }

    #[test]
    fn nothing_personal_survives() {
        let secret = json!({
            "Subject": "Salary",
            "Body": {"Value": "<html><body>Dear Ada, your salary is 1</body></html>"},
            "ItemId": {"Id": "AAMkAGI2TG93AAA=AAMkAGI2TG93AAA=AAMkAGI2TG93AAA="},
            "From": "ada@example.com",
            "Token": "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiIxIn0.c2ln",
            "People": {"ada@example.com": {"Name": "Ada"}},
        });
        let text = shape(&secret).to_string();
        for leaked in [
            "Salary",
            "Dear Ada",
            "AAMkAG",
            "ada@example.com",
            "eyJ",
            "\"Ada\"",
        ] {
            assert!(!text.contains(leaked), "{leaked} leaked in {text}");
        }
        assert!(text.contains("<markup:"), "{text}");
        assert!(text.contains("<id:"), "{text}");
    }

    #[test]
    fn protocol_constants_are_kept() {
        let shaped = shape(&json!({
            "__type": "FindItemJsonRequest:#Exchange",
            "Body": {"Traversal": "Shallow", "ItemShape": {"BaseShape": "IdOnly"}},
            "FieldURI": "item:Subject",
        }));
        assert_eq!(shaped["__type"], "FindItemJsonRequest:#Exchange");
        assert_eq!(shaped["Body"]["Traversal"], "Shallow");
        assert_eq!(shaped["Body"]["ItemShape"]["BaseShape"], "IdOnly");
        assert_eq!(shaped["FieldURI"], "item:Subject");
    }

    #[test]
    fn a_constant_key_with_free_text_is_still_described() {
        let shaped = shape(&json!({"Action": "Send this to Ada please"}));
        assert_eq!(shaped["Action"], "<string:23>");
    }

    #[test]
    fn arrays_show_their_length_and_the_union_of_their_elements() {
        let shaped = shape(&json!([
            {"Subject": "a", "HasAttachments": true},
            {"Subject": "bcd", "Flag": {"FlagStatus": 1}},
        ]));
        assert_eq!(shaped["<array>"], 2);
        assert_eq!(
            shaped["of"],
            json!({"Subject": "<string>", "HasAttachments": "<bool>", "Flag": {"FlagStatus": "<number>"}})
        );
        assert_eq!(shape(&json!([])), json!({"<array>": 0, "of": null}));
    }

    #[test]
    fn dates_urls_and_ids_are_told_apart() {
        assert_eq!(describe("2026-12-16T10:06:19+01:00"), "<date:25>");
        assert_eq!(describe("https://example.com/a?b=c"), "<url:25>");
        assert_eq!(describe("AAMkAGI2TG93AAAAAAAAAAAAAA=="), "<id:28>");
        assert_eq!(describe(""), "<empty:0>");
        assert_eq!(describe("hello there"), "<string:11>");
    }

    #[test]
    fn credentials_in_headers_are_redacted_and_the_rest_described() {
        let shaped = shape_headers(&json!({
            "Authorization": "Bearer abc.def.ghi",
            "Cookie": "a=b",
            "X-AnchorMailbox": "PUID:123@456",
            "X-OWA-CANARY": "canary-value",
            "Action": "FindConversation",
            "Content-Type": "application/json; charset=utf-8",
            "X-OWA-CorrelationId": "0f8fad5b-d9cb-469f-a165-70867728950e",
            "FolderParams": "{\"TimeZoneStr\":\"Romance Standard Time\",\"Owner\":\"Ada\"}",
            "X-OWA-UrlPostData": "%7B%22__type%22%3A%22FindFolderJsonRequest%3A%23Exchange%22%2C%22Name%22%3A%22Ada%22%7D",
        }));
        assert_eq!(shaped["authorization"], REDACTED);
        assert_eq!(shaped["cookie"], REDACTED);
        assert_eq!(shaped["x-anchormailbox"], REDACTED);
        assert_eq!(shaped["x-owa-canary"], REDACTED);
        assert_eq!(shaped["action"], "FindConversation");
        assert_eq!(shaped["content-type"], "application/json; charset=utf-8");
        assert_eq!(shaped["x-owa-correlationid"], "<id:36>");
        assert_eq!(
            shaped["folderparams"],
            json!({"TimeZoneStr": "<string:21>", "Owner": "<string:3>"})
        );
        assert_eq!(
            shaped["x-owa-urlpostdata"],
            json!({"__type": "FindFolderJsonRequest:#Exchange", "Name": "<string:3>"})
        );
        let text = shaped.to_string();
        for leaked in ["abc.def.ghi", "a=b", "PUID", "canary-value", "Ada"] {
            assert!(!text.contains(leaked), "{leaked} leaked in {text}");
        }
    }

    #[test]
    fn typeof_names_are_kept_for_mapping_the_page() {
        let shaped =
            shape(&json!({"acquireTokenSilent": "function", "config": "object", "name": "Ada"}));
        assert_eq!(
            shaped,
            json!({"acquireTokenSilent": "function", "config": "object", "name": "<string:3>"})
        );
    }

    #[test]
    fn response_headers_are_names_only() {
        let names = header_names(&json!({"Set-Cookie": "a=b", "Content-Type": "application/json"}));
        assert_eq!(names, json!(["content-type", "set-cookie"]));
    }

    #[test]
    fn urls_keep_the_call_name_and_lose_ids_and_tokens() {
        let shaped = shape_url(
            "https://outlook.office.com/owa/service.svc?action=FindConversation&app=Mail&n=12&access_token=SECRET&q=ada%40example.com",
        );
        assert_eq!(shaped["host"], "outlook.office.com");
        assert_eq!(shaped["path"], "/owa/service.svc");
        assert_eq!(shaped["query"]["action"], "FindConversation");
        assert_eq!(shaped["query"]["app"], "Mail");
        assert_eq!(shaped["query"]["n"], "12");
        assert_eq!(shaped["query"]["access_token"], REDACTED);
        assert_eq!(shaped["query"]["q"], "<email:15>");
        let text = shaped.to_string();
        assert!(!text.contains("SECRET") && !text.contains("ada"), "{text}");
    }

    #[test]
    fn id_like_path_segments_are_described() {
        let shaped = shape_url(
            "https://outlook.office.com/api/v2.0/me/messages/AAMkAGI2TG93AAAAAAAAAAAAAAAAAAAA%3D/attachments/ada@example.com",
        );
        assert_eq!(
            shaped["path"],
            "/api/v2.0/me/messages/<id:33>/attachments/<email:15>"
        );
    }

    #[test]
    fn a_body_that_is_not_json_is_only_described() {
        assert_eq!(shape_of_text("<html>secret</html>"), json!("<markup:19>"));
        assert_eq!(shape_of_text("{\"a\": 1}"), json!({"a": "<number>"}));
    }

    #[test]
    fn very_deep_values_are_cut() {
        let mut value = json!("leaf");
        for _ in 0..40 {
            value = json!({"next": value});
        }
        assert!(shape(&value).to_string().contains("<deeper>"));
    }
}

//! The Exchange Web Services dialect of `service.svc`: envelopes in, response messages out.

use serde_json::{Value, json};

use crate::error::BridgeError;
use crate::owa::request_header;
use crate::redact::redact;

/// `{"__type": "<Action>JsonRequest:#Exchange", "Header": ..., "Body": {...}}`.
pub fn envelope(action: &str, mut body: Value) -> Value {
    if let Some(fields) = body.as_object_mut() {
        fields
            .entry("__type")
            .or_insert_with(|| json!(format!("{action}Request:#Exchange")));
    }
    json!({
        "__type": format!("{action}JsonRequest:#Exchange"),
        "Header": request_header(),
        "Body": body,
    })
}

/// `{"__type": "PropertyUri:#Exchange", "FieldURI": name}`. Outlook Web's JSON uses bare
/// names (`TotalCount`), not the prefixed ones of EWS XML (`folder:TotalCount`).
pub fn property(name: &str) -> Value {
    json!({"__type": "PropertyUri:#Exchange", "FieldURI": name})
}

pub fn folder_id(id: &str) -> Value {
    json!({"__type": "FolderId:#Exchange", "Id": id})
}

pub fn distinguished_folder(name: &str) -> Value {
    json!({"__type": "DistinguishedFolderId:#Exchange", "Id": name})
}

pub fn item_id(id: &str) -> Value {
    json!({"__type": "ItemId:#Exchange", "Id": id})
}

/// The response messages of an answer, one per requested thing. A message that is not a
/// success becomes a [`BridgeError::Service`] with the code Exchange gave.
pub fn response_messages(answer: &Value) -> Result<Vec<&Value>, BridgeError> {
    let messages = answer
        .pointer("/Body/ResponseMessages/Items")
        .and_then(Value::as_array)
        .ok_or_else(|| BridgeError::Decode("the answer has no response messages".into()))?;
    for message in messages {
        let class = message
            .get("ResponseClass")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if class != "Success" {
            let text = |key: &str| {
                message
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            return Err(BridgeError::Service {
                code: text("ResponseCode"),
                message: redact(&text("MessageText")),
            });
        }
    }
    Ok(messages.iter().collect())
}

/// The first, and usually only, response message.
pub fn response_message(answer: &Value) -> Result<&Value, BridgeError> {
    response_messages(answer)?
        .into_iter()
        .next()
        .ok_or_else(|| BridgeError::Decode("the answer has no response message".into()))
}

/// Checks an answer that says how it went in its body itself, without response messages.
pub fn check_flat_answer(answer: &Value) -> Result<(), BridgeError> {
    let text = |key: &str| {
        answer
            .pointer(&format!("/Body/{key}"))
            .and_then(Value::as_str)
    };
    match text("ResponseClass") {
        Some("Success") => Ok(()),
        Some(_) => Err(BridgeError::Service {
            code: text("ResponseCode").unwrap_or_default().to_owned(),
            message: redact(text("MessageText").unwrap_or_default()),
        }),
        None => Err(BridgeError::Decode(
            "the answer does not say how it went".into(),
        )),
    }
}

/// A date of Exchange (`2026-12-16T10:17:00+01:00`) as Unix milliseconds.
pub fn parse_date(text: &str) -> Option<i64> {
    let timestamp = text.parse::<jiff::Timestamp>().or_else(|_| {
        // Without an offset: every request asks for times in UTC.
        text.parse::<jiff::civil::DateTime>()?
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .map(|zoned| zoned.timestamp())
    });
    timestamp.ok().map(|timestamp| timestamp.as_millisecond())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_envelope_names_the_action_twice() {
        let envelope = envelope("FindItem", json!({"Traversal": "Shallow"}));
        assert_eq!(envelope["__type"], "FindItemJsonRequest:#Exchange");
        assert_eq!(envelope["Body"]["__type"], "FindItemRequest:#Exchange");
        assert_eq!(envelope["Body"]["Traversal"], "Shallow");
        assert_eq!(envelope["Header"]["RequestServerVersion"], "V2018_01_08");
    }

    #[test]
    fn a_refusal_carries_the_code_of_exchange() {
        let answer = json!({"Body": {"ResponseMessages": {"Items": [
            {"ResponseClass": "Error", "ResponseCode": "ErrorItemNotFound", "MessageText": "The specified object was not found in the store."}
        ]}}});
        let error = response_message(&answer).unwrap_err();
        assert!(
            matches!(&error, BridgeError::Service { code, message } if code == "ErrorItemNotFound" && message.contains("not found")),
            "{error}"
        );
        assert!(!error.is_retryable());
    }

    #[test]
    fn an_answer_without_messages_says_how_it_went_itself() {
        let done = json!({"Body": {"ResponseClass": "Success", "ResponseCode": "NoError"}});
        assert!(check_flat_answer(&done).is_ok());
        let refused = json!({"Body": {
            "ResponseClass": "Error", "ResponseCode": "ErrorCalendarIsCancelledForAccept"
        }});
        let error = check_flat_answer(&refused).unwrap_err();
        assert!(
            matches!(&error, BridgeError::Service { code, .. } if code.ends_with("ForAccept")),
            "{error}"
        );
        let unknown = check_flat_answer(&json!({"Body": null}));
        assert!(matches!(unknown, Err(BridgeError::Decode(_))));
    }

    #[test]
    fn an_answer_of_another_shape_is_a_decode_error() {
        for answer in [
            json!({}),
            json!({"Body": {}}),
            json!({"Body": {"ResponseMessages": {"Items": []}}}),
        ] {
            assert!(
                matches!(response_message(&answer), Err(BridgeError::Decode(_))),
                "{answer}"
            );
        }
    }

    #[test]
    fn dates_with_any_offset_become_utc_milliseconds() {
        assert_eq!(
            parse_date("2026-12-16T10:17:00+01:00"),
            Some(1_797_412_620_000)
        );
        assert_eq!(parse_date("2026-12-16T09:17:00Z"), Some(1_797_412_620_000));
        assert_eq!(
            parse_date("2026-12-16T09:17:00.123Z"),
            Some(1_797_412_620_123)
        );
        assert_eq!(parse_date("yesterday"), None);
        assert_eq!(parse_date(""), None);
    }
}

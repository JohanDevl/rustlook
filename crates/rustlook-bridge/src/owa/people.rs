//! People of the mailbox and of the directory, to complete a recipient: the suggestions
//! Outlook Web itself asks for while an address is typed.
//!
//! Verified on a real mailbox (2026-12-16). Only names and addresses are asked for.

use serde_json::{Value, json};

use crate::bridge::Bridge;
use crate::error::BridgeError;
use crate::owa::items::Person;
use crate::owa::search::request_id;
use crate::request::Request;

pub const SUGGESTIONS_PATH: &str = "/search/api/v1/suggestions";

/// Asks for up to `limit` people whose name or address starts with `text`.
pub fn people_request(text: &str, limit: usize) -> Request {
    let body = json!({
        // The service refuses a request without an id of its own.
        "Cvid": request_id(),
        "AppName": "OWA",
        "Scenario": {"Name": "owa.react.compose"},
        "EntityRequests": [{
            "EntityType": "People",
            "Fields": ["DisplayName", "EmailAddresses"],
            "Filter": {"Term": {"Flags": "NonHidden"}},
            "Provenances": ["Mailbox", "Directory"],
            "Query": {"QueryString": text},
            "Size": limit,
        }],
    });
    Request::post_read(SUGGESTIONS_PATH, body)
        .with_session()
        .label("People")
}

/// Reads the answer of [`people_request`]. People without address are left out.
pub fn parse_people(answer: &Value) -> Result<Vec<Person>, BridgeError> {
    let groups = answer
        .get("Groups")
        .and_then(Value::as_array)
        .ok_or_else(|| BridgeError::Decode("the suggestions have no groups".into()))?;
    let mut people: Vec<Person> = Vec::new();
    let suggestions = groups
        .iter()
        .filter_map(|group| group.get("Suggestions").and_then(Value::as_array))
        .flatten();
    for suggestion in suggestions {
        let Some(address) = suggestion
            .pointer("/EmailAddresses/0")
            .and_then(Value::as_str)
            .filter(|address| address.contains('@'))
        else {
            continue;
        };
        let name = suggestion
            .get("DisplayName")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let known = people
            .iter()
            .any(|person| person.address.eq_ignore_ascii_case(address));
        if !known {
            people.push(Person {
                name: name.to_owned(),
                address: address.to_owned(),
            });
        }
    }
    Ok(people)
}

/// People whose name or address starts with `text`.
pub async fn people(
    bridge: &dyn Bridge,
    text: &str,
    limit: usize,
) -> Result<Vec<Person>, BridgeError> {
    let answer = bridge.send(people_request(text, limit)).await?;
    parse_people(&answer.body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_asks_for_names_and_addresses_only() {
        let request = people_request("ad", 6);
        assert_eq!(request.url, SUGGESTIONS_PATH);
        assert!(request.idempotent && request.with_session);
        assert_eq!(
            request.body.as_ref().unwrap()["Cvid"]
                .as_str()
                .unwrap()
                .len(),
            36
        );
        let entity = &request.body.as_ref().unwrap()["EntityRequests"][0];
        assert_eq!(entity["EntityType"], "People");
        assert_eq!(entity["Query"]["QueryString"], "ad");
        assert_eq!(entity["Size"], 6);
        assert_eq!(entity["Fields"], json!(["DisplayName", "EmailAddresses"]));
    }

    #[test]
    fn people_are_read_once_each_and_only_with_an_address() {
        let answer = json!({"Groups": [{"Type": "People", "Suggestions": [
            {"DisplayName": "Ada Lovelace", "EmailAddresses": ["ada.lovelace@example.com"], "Text": "Ada Lovelace"},
            {"DisplayName": "Ada L.", "EmailAddresses": ["ADA.LOVELACE@example.com"]},
            {"DisplayName": "Room 4", "EmailAddresses": []},
            {"DisplayName": "Broken", "EmailAddresses": ["not an address"]},
            {"EmailAddresses": ["alan.turing@example.com"]}
        ]}], "Instrumentation": {"TraceId": "x"}});
        let people = parse_people(&answer).unwrap();
        assert_eq!(people.len(), 2);
        assert_eq!(people[0].name, "Ada Lovelace");
        assert_eq!(people[0].address, "ada.lovelace@example.com");
        assert_eq!(people[1].name, "");
        assert_eq!(people[1].address, "alan.turing@example.com");
        assert!(parse_people(&json!({"Groups": []})).unwrap().is_empty());
        assert!(matches!(
            parse_people(&json!({"error": 1})),
            Err(BridgeError::Decode(_))
        ));
    }
}

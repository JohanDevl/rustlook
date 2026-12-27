//! What the mailbox and the directory know of a person, as the card of Outlook Web shows it:
//! `GetPersona`.
//!
//! Verified on a real mailbox (2026-12-27): job, department, company, office, chat address,
//! mobile phone and work address. The other lists have the names Exchange Web Services
//! documents, and are read when they are there. Someone unknown gets `ErrorItemNotFound`.

use serde_json::{Value, json};

use crate::bridge::Bridge;
use crate::error::BridgeError;
use crate::owa::{ews, service_request};
use crate::redact::redact;
use crate::request::Request;

/// What one line of the card of a person is about, in the order of the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DetailKind {
    JobTitle,
    Department,
    Company,
    Manager,
    Assistant,
    Office,
    WorkPhone,
    MobilePhone,
    HomePhone,
    OtherPhone,
    Fax,
    /// An address other than the one the person was asked by.
    Email,
    Chat,
    WorkAddress,
    HomeAddress,
    OtherAddress,
    Website,
}

/// One thing known of a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail {
    pub kind: DetailKind,
    pub value: String,
}

impl Detail {
    pub fn new(kind: DetailKind, value: impl Into<String>) -> Self {
        Detail {
            kind,
            value: value.into(),
        }
    }
}

/// The lists of a persona that are shown.
const LISTS: [(DetailKind, &str); 27] = [
    (DetailKind::JobTitle, "TitlesArray"),
    (DetailKind::Department, "DepartmentsArray"),
    (DetailKind::Company, "CompanyNamesArray"),
    (DetailKind::Manager, "ManagersArray"),
    (DetailKind::Assistant, "AssistantNamesArray"),
    (DetailKind::Office, "OfficeLocationsArray"),
    (DetailKind::WorkPhone, "BusinessPhoneNumbersArray"),
    (DetailKind::WorkPhone, "BusinessPhoneNumbers2Array"),
    (DetailKind::MobilePhone, "MobilePhonesArray"),
    (DetailKind::MobilePhone, "MobilePhones2Array"),
    (DetailKind::HomePhone, "HomePhonesArray"),
    (DetailKind::HomePhone, "HomePhones2Array"),
    (DetailKind::OtherPhone, "OrganizationMainPhonesArray"),
    (DetailKind::OtherPhone, "AssistantPhoneNumbersArray"),
    (DetailKind::OtherPhone, "OtherTelephonesArray"),
    (DetailKind::Fax, "WorkFaxesArray"),
    (DetailKind::Fax, "HomeFaxesArray"),
    (DetailKind::Fax, "OtherFaxesArray"),
    (DetailKind::Email, "Emails1Array"),
    (DetailKind::Email, "Emails2Array"),
    (DetailKind::Email, "Emails3Array"),
    (DetailKind::Chat, "ImAddressesArray"),
    (DetailKind::WorkAddress, "BusinessAddressesArray"),
    (DetailKind::HomeAddress, "HomeAddressesArray"),
    (DetailKind::OtherAddress, "OtherAddressesArray"),
    (DetailKind::Website, "BusinessHomePagesArray"),
    (DetailKind::Website, "PersonalHomePagesArray"),
];

/// Asks for the persona of `address`.
pub fn persona_request(address: &str) -> Request {
    let body = json!({
        "EmailAddress": {
            "__type": "EmailAddress:#Exchange",
            "EmailAddress": address.trim(),
        },
    });
    service_request("GetPersona", ews::envelope("GetPersona", body), true)
}

/// A postal address on one line: street, code and city, state, country.
fn postal_address(place: &Value) -> String {
    let part = |key: &str| place.get(key).and_then(Value::as_str).unwrap_or_default();
    let city = format!("{} {}", part("PostalCode").trim(), part("City").trim());
    // A street may hold several lines.
    let lines = part("Street").lines();
    lines
        .chain([part("PostOfficeBox"), &city, part("State"), part("Country")])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a value of a persona says: a text, a phone number, an email or a postal address.
fn text_of(value: &Value) -> String {
    let text = value
        .as_str()
        .or_else(|| value.get("Number").and_then(Value::as_str))
        .or_else(|| value.get("EmailAddress").and_then(Value::as_str));
    match text {
        // Chat addresses may say how they are reached.
        Some(text) => {
            let text = text.trim();
            text.strip_prefix("sip:").unwrap_or(text).to_owned()
        }
        None => postal_address(value),
    }
}

/// The phone numbers of the lists that are not in [`LISTS`]: only some of their names were
/// seen, but every number says what kind of phone it is.
fn other_phones(persona: &Value) -> impl Iterator<Item = (DetailKind, &Value)> {
    persona
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, _)| LISTS.iter().all(|(_, list)| list != name))
        .filter_map(|(_, values)| values.as_array())
        .flatten()
        .filter_map(|entry| {
            let value = entry.get("Value")?;
            value.get("Number")?.as_str()?;
            let kind = match value.get("Type").and_then(Value::as_str) {
                Some(kind) if kind.contains("Fax") => DetailKind::Fax,
                Some(kind) if kind.starts_with("Business") => DetailKind::WorkPhone,
                Some(kind) if kind.starts_with("Mobile") => DetailKind::MobilePhone,
                Some(kind) if kind.starts_with("Home") => DetailKind::HomePhone,
                _ => DetailKind::OtherPhone,
            };
            Some((kind, value))
        })
}

/// Reads the answer of [`persona_request`] made for `address`: what is known, in the order to
/// show it. Nothing for someone neither the mailbox nor the directory knows.
pub fn parse_persona(answer: &Value, address: &str) -> Result<Vec<Detail>, BridgeError> {
    let body = answer
        .get("Body")
        .ok_or_else(|| BridgeError::Decode("GetPersona gave no answer".into()))?;
    let text = |key: &str| body.get(key).and_then(Value::as_str).unwrap_or_default();
    match (text("ResponseClass"), text("ResponseCode")) {
        ("Success", _) => {}
        (_, "ErrorItemNotFound") => return Ok(Vec::new()),
        (_, code) => {
            return Err(BridgeError::Service {
                code: code.to_owned(),
                message: redact(text("MessageText")),
            });
        }
    }
    let persona = body.get("Persona").unwrap_or(&Value::Null);
    let mut details: Vec<Detail> = Vec::new();
    let listed = LISTS.iter().flat_map(|(kind, list)| {
        let entries = persona.get(list).and_then(Value::as_array);
        entries
            .into_iter()
            .flatten()
            .filter_map(|entry| Some((*kind, entry.get("Value")?)))
    });
    for (kind, value) in listed.chain(other_phones(persona)) {
        let text = text_of(value);
        // The address asked for is on the card already, and the contacts and the directory
        // often say the same thing.
        let repeats_address = matches!(kind, DetailKind::Email | DetailKind::Chat)
            && text.eq_ignore_ascii_case(address.trim());
        let known = details
            .iter()
            .any(|other| other.kind == kind && other.value.eq_ignore_ascii_case(&text));
        if !text.is_empty() && !repeats_address && !known {
            details.push(Detail::new(kind, text));
        }
    }
    details.sort_by_key(|detail| detail.kind);
    Ok(details)
}

/// What is known of the person at `address`.
pub async fn persona(bridge: &dyn Bridge, address: &str) -> Result<Vec<Detail>, BridgeError> {
    let answer = bridge.send(persona_request(address)).await?;
    parse_persona(&answer.body, address)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owa::tests::fixture;

    const ADA: &str = "ada.lovelace@example.com";

    #[test]
    fn the_request_names_the_person_by_address() {
        let request = persona_request(" ada.lovelace@example.com ");
        assert_eq!(request.url, "/owa/service.svc?action=GetPersona&app=Mail");
        assert!(request.idempotent && request.with_session);
        let body = &request.body.as_ref().unwrap()["Body"];
        assert_eq!(body["__type"], "GetPersonaRequest:#Exchange");
        assert_eq!(body["EmailAddress"]["EmailAddress"], ADA);
    }

    #[test]
    fn the_details_are_read_in_the_order_of_the_card_each_once() {
        let details = parse_persona(&fixture("get-persona.json"), ADA).unwrap();
        let expected = [
            (DetailKind::JobTitle, "Analyst"),
            (DetailKind::Department, "Engines"),
            (DetailKind::Company, "Example Ltd"),
            (DetailKind::Office, "B-204"),
            (DetailKind::WorkPhone, "+44 20 5550 0100"),
            (DetailKind::MobilePhone, "+44 7700 900123"),
            // From lists of names nobody has seen yet.
            (DetailKind::HomePhone, "+44 20 7946 0111"),
            (DetailKind::OtherPhone, "+44 20 7946 0222"),
            (DetailKind::Email, "ada@example.org"),
            (
                DetailKind::WorkAddress,
                "12 Example Street, Building B, 1000 London, United Kingdom",
            ),
        ];
        assert_eq!(
            details,
            expected.map(|(kind, value)| Detail::new(kind, value))
        );
    }

    #[test]
    fn someone_unknown_has_no_details_and_a_refusal_is_an_error() {
        let refused = |code: &str| {
            json!({"Body": {"Persona": null, "ResponseClass": "Error", "ResponseCode": code,
                "MessageText": "No."}})
        };
        assert_eq!(
            parse_persona(&refused("ErrorItemNotFound"), ADA).unwrap(),
            []
        );
        assert!(matches!(
            parse_persona(&refused("ErrorAccessDenied"), ADA),
            Err(BridgeError::Service { code, .. }) if code == "ErrorAccessDenied"
        ));
        assert!(matches!(
            parse_persona(&json!({}), ADA),
            Err(BridgeError::Decode(_))
        ));
    }
}

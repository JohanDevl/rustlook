//! Everything Rustlook knows about the API of Outlook Web.
//!
//! This is the only module that names URLs, actions and JSON shapes of Outlook Web. They are
//! not public and change without notice: when Microsoft changes them, the fix is here.
//!
//! Two families of endpoints, both on the origin of the page:
//!
//! - `POST /owa/service.svc?action=<Action>`: Exchange Web Services with JSON payloads. The
//!   payload is `{"__type": "<Action>JsonRequest:#Exchange", "Header": {...}, "Body": {...}}`
//!   and the action is repeated in the `Action` header.
//! - `/api/beta/...`: the REST flavour of the same mailbox.
//!
//! Every call is marked `with_session`: the page adds the credentials, Rust never sees them.

use serde::Deserialize;
use serde_json::{Value, json};

pub mod attachments;
pub mod body;
pub mod calendar;
pub mod ews;
pub mod folders;
pub mod items;
pub mod meetings;
pub mod people;
pub mod personas;
pub mod photos;
pub mod search;
pub mod settings;
pub mod write;

use crate::bridge::{Bridge, BridgeExt};
use crate::error::BridgeError;
use crate::request::Request;

/// The Exchange schema version Outlook Web asks for.
pub const SERVER_VERSION: &str = "V2018_01_08";

/// The `Header` every `service.svc` payload carries. Times come back in UTC.
pub fn request_header() -> Value {
    json!({
        "__type": "JsonRequestHeaders:#Exchange",
        "RequestServerVersion": SERVER_VERSION,
        "TimeZoneContext": {
            "__type": "TimeZoneContext:#Exchange",
            "TimeZoneDefinition": {
                "__type": "TimeZoneDefinitionType:#Exchange",
                "Id": "UTC",
            },
        },
    })
}

/// A call to `service.svc`. `read_only` says whether sending it twice is harmless.
pub fn service_request(action: &str, payload: Value, read_only: bool) -> Request {
    let url = format!("/owa/service.svc?action={action}&app=Mail");
    let request = if read_only {
        Request::post_read(url, payload)
    } else {
        Request::post(url, payload)
    };
    request
        .header("Action", action)
        .header("Content-Type", "application/json; charset=utf-8")
        .header("X-OWA-ActionSource", action)
        .with_session()
        .label(action)
}

/// The owner of the mailbox.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mailbox {
    pub display_name: String,
    /// Empty when Outlook Web would not say.
    pub address: String,
}

/// `GET /api/beta/me`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RestUser {
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    email_address: String,
}

/// `GetAccountInformation`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AccountInformation {
    #[serde(default)]
    account_info: Option<AccountInfo>,
    #[serde(default)]
    was_successful: bool,
    #[serde(default)]
    error_message: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AccountInfo {
    #[serde(default)]
    display_name: String,
}

/// The name and address of the signed-in user: the first real call Rustlook makes.
///
/// The REST profile gives both. If it is not available, `GetAccountInformation` still gives
/// the name. `GetOwaUserConfiguration` would give both too, but its answer also carries
/// download tokens, so Rustlook never asks for it.
pub async fn whoami(bridge: &dyn Bridge) -> Result<Mailbox, BridgeError> {
    let profile = Request::get("/api/beta/me").with_session().label("me");
    match bridge.call::<RestUser>(profile).await {
        Ok(user) if !user.email_address.is_empty() => {
            return Ok(Mailbox {
                display_name: user.display_name,
                address: user.email_address,
            });
        }
        Ok(_) => {}
        // Without a session there is nothing else to try.
        Err(BridgeError::SignInRequired) => return Err(BridgeError::SignInRequired),
        Err(error) => tracing::debug!(%error, "the REST profile is not available"),
    }
    let payload = json!({
        "__type": "GetAccountInformationRequest:#Exchange",
        "Header": request_header(),
    });
    let information: AccountInformation = bridge
        .call(service_request("GetAccountInformation", payload, true))
        .await?;
    match information.account_info {
        Some(account) if information.was_successful => Ok(Mailbox {
            display_name: account.display_name,
            address: String::new(),
        }),
        _ => Err(BridgeError::Decode(format!(
            "GetAccountInformation failed: {}",
            information.error_message.unwrap_or_default()
        ))),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::bridge::MockBridge;
    use crate::request::{Method, Response};

    pub(crate) fn fixture(name: &str) -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/owa")
            .join(name);
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{name}: {error}"))
    }

    #[test]
    fn a_service_request_names_its_action_and_borrows_the_session() {
        let request = service_request("FindFolder", json!({"x": 1}), true);
        assert_eq!(request.method, Method::Post);
        assert_eq!(request.url, "/owa/service.svc?action=FindFolder&app=Mail");
        assert_eq!(request.headers["Action"], "FindFolder");
        assert_eq!(
            request.headers["Content-Type"],
            "application/json; charset=utf-8"
        );
        assert!(request.with_session && request.idempotent);
        assert_eq!(request.label, "FindFolder");
        assert!(request.check_url().is_ok());
        assert!(!service_request("CreateItem", json!({}), false).idempotent);
    }

    #[test]
    fn the_header_asks_for_the_known_schema_in_utc() {
        let header = request_header();
        assert_eq!(header["RequestServerVersion"], "V2018_01_08");
        assert_eq!(header["TimeZoneContext"]["TimeZoneDefinition"]["Id"], "UTC");
    }

    #[tokio::test]
    async fn whoami_reads_the_rest_profile() {
        let bridge = MockBridge::new(|request| {
            assert_eq!(request.url, "/api/beta/me");
            assert!(request.with_session);
            Ok(Response::ok(fixture("me.json")))
        });
        let mailbox = whoami(&bridge).await.unwrap();
        assert_eq!(mailbox.display_name, "Ada Lovelace");
        assert_eq!(mailbox.address, "ada.lovelace@example.com");
        assert_eq!(bridge.requests().len(), 1);
    }

    #[tokio::test]
    async fn whoami_falls_back_to_the_account_information_for_the_name() {
        let bridge = MockBridge::new(|request| match request.url.as_str() {
            "/api/beta/me" => Err(BridgeError::http(404, "not found", None)),
            _ => {
                assert_eq!(request.headers["Action"], "GetAccountInformation");
                let body = request.body.as_ref().unwrap();
                assert_eq!(body["__type"], "GetAccountInformationRequest:#Exchange");
                assert_eq!(body["Header"]["RequestServerVersion"], SERVER_VERSION);
                Ok(Response::ok(fixture("get-account-information.json")))
            }
        });
        let mailbox = whoami(&bridge).await.unwrap();
        assert_eq!(mailbox.display_name, "Ada Lovelace");
        assert_eq!(mailbox.address, "");
    }

    #[tokio::test]
    async fn whoami_without_a_session_asks_for_a_sign_in_at_once() {
        let bridge = MockBridge::new(|_| Err(BridgeError::SignInRequired));
        let error = whoami(&bridge).await.unwrap_err();
        assert!(matches!(error, BridgeError::SignInRequired), "{error}");
        assert_eq!(bridge.requests().len(), 1);
    }

    #[tokio::test]
    async fn a_failed_account_information_is_an_error() {
        let bridge = MockBridge::new(|request| match request.url.as_str() {
            "/api/beta/me" => Ok(Response::ok(json!({"DisplayName": "No address"}))),
            _ => Ok(Response::ok(
                json!({"WasSuccessful": false, "ErrorMessage": "mailbox moved", "AccountInfo": null}),
            )),
        });
        let error = whoami(&bridge).await.unwrap_err().to_string();
        assert!(error.contains("mailbox moved"), "{error}");
    }
}

//! The Outlook Web page as seen through a DevTools channel.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::cdp::CdpChannel;
use crate::engine::BoxFuture;
use crate::error::BridgeError;
use crate::request::{Request, Response};
use crate::session::{PageLocation, classify_url};

/// The script injected into the page. Its version is in its first line and in `VERSION`.
pub const SCRIPT: &str = include_str!("script/rustlook.js");
pub const SCRIPT_VERSION: u32 = 1;

/// What the evaluate call gets beyond the fetch timeout, for the round trip.
const EVALUATE_MARGIN: Duration = Duration::from_secs(5);

/// Runs one request as a `fetch` and gives the raw answer, without retries.
pub trait Fetch: Send + Sync {
    fn fetch<'a>(&'a self, request: &'a Request) -> BoxFuture<'a, Result<Response, BridgeError>>;
}

/// What `__rustlook.call` returns.
#[derive(Debug, Deserialize)]
struct PageAnswer {
    status: u16,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    json: Value,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// The expression behind [`Page::snapshot`].
pub const SNAPSHOT_EXPRESSION: &str = "({url: location.href, loaded: document.readyState === 'complete', ageMs: Math.round(performance.now())})";

/// What the page shows at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSnapshot {
    pub url: String,
    /// Whether the document finished loading.
    pub loaded: bool,
    /// Milliseconds since the document started loading.
    pub age_ms: u64,
}

impl PageSnapshot {
    pub fn location(&self) -> PageLocation {
        classify_url(&self.url)
    }
}

/// The page of the engine, with the Rustlook script injected.
#[derive(Clone)]
pub struct Page {
    channel: CdpChannel,
}

impl Page {
    /// Injects the script into the current document and into every later one.
    pub async fn attach(channel: CdpChannel) -> Result<Page, BridgeError> {
        channel.call("Page.enable", json!({})).await?;
        channel.inject_script(SCRIPT).await?;
        Ok(Page { channel })
    }

    pub fn channel(&self) -> &CdpChannel {
        &self.channel
    }

    /// The URL of the top document.
    pub async fn url(&self) -> Result<String, BridgeError> {
        Ok(self.snapshot().await?.url)
    }

    /// Where the page is and how long its document has been there.
    pub async fn snapshot(&self) -> Result<PageSnapshot, BridgeError> {
        let value = self.channel.evaluate(SNAPSHOT_EXPRESSION).await?;
        serde_json::from_value(value)
            .map_err(|error| BridgeError::Decode(format!("page snapshot: {error}")))
    }

    /// The version of the injected script in the current document, if it is there.
    pub async fn script_version(&self) -> Result<Option<u64>, BridgeError> {
        let value = self
            .channel
            .evaluate("window.__rustlook ? window.__rustlook.version : null")
            .await?;
        Ok(value.as_u64())
    }

    async fn call_script(&self, request: &Request) -> Result<Value, BridgeError> {
        let argument = json!({
            "method": request.method.as_str(),
            "url": request.url,
            "headers": request.headers,
            "body": request.body,
            "timeoutMs": request.timeout.as_millis() as u64,
        });
        let expression = format!("window.__rustlook.call({argument})");
        self.channel
            .evaluate_within(&expression, request.timeout + EVALUATE_MARGIN)
            .await
    }
}

impl Fetch for Page {
    fn fetch<'a>(&'a self, request: &'a Request) -> BoxFuture<'a, Result<Response, BridgeError>> {
        Box::pin(async move {
            request.check_url()?;
            let value = match self.call_script(request).await {
                // A document that loaded before the script was registered: inject and retry.
                Err(BridgeError::Protocol(text)) if text.contains("__rustlook") => {
                    self.channel.evaluate(SCRIPT).await?;
                    self.call_script(request).await?
                }
                outcome => outcome?,
            };
            let answer: PageAnswer = serde_json::from_value(value)
                .map_err(|error| BridgeError::Decode(format!("page script answer: {error}")))?;
            answer_to_response(answer, request.timeout)
        })
    }
}

fn answer_to_response(answer: PageAnswer, timeout: Duration) -> Result<Response, BridgeError> {
    if answer.status == 0 {
        return match answer.error.as_deref() {
            Some("timeout") => Err(BridgeError::Timeout(timeout)),
            reason => Err(BridgeError::Network(crate::redact::redact(
                reason.unwrap_or("the request did not go out"),
            ))),
        };
    }
    let body = match (answer.json, answer.text) {
        (Value::Null, Some(text)) => Value::String(text),
        (json, _) => json,
    };
    Ok(Response {
        status: answer.status,
        headers: answer.headers,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cdp::test_support::serve;

    fn answer(value: Value) -> PageAnswer {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn the_script_carries_its_version_and_returns_no_credentials() {
        assert!(SCRIPT.contains(&format!("const VERSION = {SCRIPT_VERSION};")));
        assert!(SCRIPT.contains("credentials: 'include'"));
        // The script reads neither cookies nor storage, and passes on a fixed list of headers.
        for forbidden in [
            "document.cookie",
            "localStorage",
            "sessionStorage",
            "set-cookie",
        ] {
            assert!(!SCRIPT.contains(forbidden), "{forbidden}");
        }
        let listed = SCRIPT
            .lines()
            .find(|line| line.contains("USEFUL_HEADERS ="))
            .unwrap();
        assert!(
            !listed.contains("authorization") && !listed.contains("cookie"),
            "{listed}"
        );
    }

    #[test]
    fn a_json_answer_becomes_a_response() {
        let response = answer_to_response(
            answer(json!({"status": 200, "headers": {"content-type": "application/json"}, "json": {"a": 1}})),
            Duration::from_secs(1),
        )
        .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, json!({"a": 1}));
        assert_eq!(response.headers["content-type"], "application/json");
    }

    #[test]
    fn a_text_answer_is_kept_as_a_string() {
        let response = answer_to_response(
            answer(
                json!({"status": 500, "headers": {}, "json": null, "text": "<html>oops</html>"}),
            ),
            Duration::from_secs(1),
        )
        .unwrap();
        assert_eq!(response.status, 500);
        assert_eq!(response.body, json!("<html>oops</html>"));
    }

    #[test]
    fn a_request_that_did_not_go_out_is_a_network_error_or_a_timeout() {
        let error = answer_to_response(
            answer(json!({"status": 0, "error": "TypeError: Failed to fetch"})),
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(
            matches!(&error, BridgeError::Network(text) if text.contains("Failed to fetch")),
            "{error}"
        );
        let error = answer_to_response(
            answer(json!({"status": 0, "error": "timeout"})),
            Duration::from_secs(3),
        )
        .unwrap_err();
        assert!(
            matches!(error, BridgeError::Timeout(timeout) if timeout == Duration::from_secs(3)),
            "{error}"
        );
    }

    #[tokio::test]
    async fn fetch_evaluates_the_script_call_and_decodes_the_answer() {
        let url = serve(|method, params| {
            assert_eq!(method, "Runtime.evaluate");
            let expression = params["expression"].as_str().unwrap();
            assert!(
                expression.starts_with("window.__rustlook.call({"),
                "{expression}"
            );
            assert!(expression.contains(r#""method":"POST""#), "{expression}");
            assert!(
                expression.contains(r#""url":"/owa/service.svc?action=FindFolder""#),
                "{expression}"
            );
            assert!(
                expression.contains(r#""Action":"FindFolder""#),
                "{expression}"
            );
            assert!(expression.contains(r#""timeoutMs":30000"#), "{expression}");
            Ok(json!({"result": {"value": {"status": 200, "headers": {}, "json": {"ok": true}}}}))
        })
        .await;
        let (channel, _) = CdpChannel::connect(&url, false).await.unwrap();
        let page = Page { channel };
        let request = Request::post_read("/owa/service.svc?action=FindFolder", json!({"x": 1}))
            .header("Action", "FindFolder");
        let response = page.fetch(&request).await.unwrap();
        assert_eq!(response.body, json!({"ok": true}));
    }

    #[tokio::test]
    async fn a_url_outside_outlook_web_never_reaches_the_page() {
        let url = serve(|_, _| panic!("nothing may be evaluated")).await;
        let (channel, _) = CdpChannel::connect(&url, false).await.unwrap();
        let page = Page { channel };
        let error = page
            .fetch(&Request::get("https://evil.example/"))
            .await
            .unwrap_err();
        assert!(matches!(error, BridgeError::Protocol(_)), "{error}");
    }

    #[tokio::test]
    async fn a_missing_script_is_injected_again_once() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = calls.clone();
        let url = serve(move |_, params| {
            let expression = params["expression"].as_str().unwrap();
            match counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                0 => Ok(json!({"result": {}, "exceptionDetails": {"text": "Uncaught", "exception": {"description": "TypeError: Cannot read properties of undefined (reading 'call')\n    at window.__rustlook.call"}}})),
                1 => {
                    assert!(expression.contains("const VERSION = 1;"), "the script is injected");
                    Ok(json!({"result": {}}))
                }
                _ => Ok(json!({"result": {"value": {"status": 204, "headers": {}, "json": null}}})),
            }
        })
        .await;
        let (channel, _) = CdpChannel::connect(&url, false).await.unwrap();
        let page = Page { channel };
        let response = page.fetch(&Request::get("/x")).await.unwrap();
        assert_eq!(response.status, 204);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
    }
}

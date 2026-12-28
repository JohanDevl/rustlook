//! `rustlook-dev call`: sends read-only calls to Outlook Web through the signed-in page and
//! prints the *shape* of each answer.
//!
//! This is how a guess about an endpoint is checked against the real service without mail
//! content leaving the page: key names and value types are shown, values are not. The one
//! exception is the text of an error, which is what makes a refused call understandable.
//!
//! Only actions known to read are accepted.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, bail};
use rustlook_bridge::engine::{self, EngineConfig, EngineKind};
use rustlook_bridge::{Bridge, BridgeError, LiveBridge, LiveOptions, Request, SessionState, owa};
use serde::Deserialize;
use serde_json::Value;

use crate::shape::shape;

/// Actions of `service.svc` that only read.
const READ_ONLY_ACTIONS: [&str; 15] = [
    "FindFolder",
    "GetFolder",
    "FindItem",
    "GetItem",
    "FindConversation",
    "GetConversationItems",
    "GetCalendarEvent",
    "GetCalendarView",
    "GetOwaUserConfiguration",
    "GetAccountInformation",
    "GetFolderChangeDigest",
    "GetMailboxByIdentity",
    "FindPeople",
    "GetPersona",
    "ResolveNames",
];

/// Keys whose text explains a failure. They hold server diagnostics, not mail.
const ERROR_KEYS: [&str; 6] = [
    "MessageText",
    "ErrorMessage",
    "FaultMessage",
    "ExceptionName",
    "ErrorCode",
    "message",
];

pub struct Options {
    pub kind: EngineKind,
    pub browser_path: Option<PathBuf>,
    pub profile_dir: PathBuf,
    /// A JSON file: an array of steps.
    pub script: PathBuf,
    /// Leaves the browser running for the next run to take over, which starts faster.
    pub keep_browser: bool,
    pub sign_in_timeout: Duration,
}

/// One call of the script.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Step {
    /// `{"action": "FindFolder", "payload": {...}}`
    Service { action: String, payload: Value },
    /// `{"get": "/api/beta/me"}`
    Get { get: String },
    /// `{"post": "/searchservice/api/v2/query", "body": {...}}`: a query, on the short list
    /// of paths that only read.
    Post { post: String, body: Value },
}

/// Paths that take a `POST` and only read.
const READ_ONLY_POSTS: [&str; 2] = ["/searchservice/api/v2/query", "/search/api/v1/suggestions"];

fn error_texts(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            for (key, field) in fields {
                match field {
                    Value::String(text) if ERROR_KEYS.contains(&key.as_str()) => {
                        found.push(format!("{key}: {}", rustlook_bridge::redact::redact(text)));
                    }
                    Value::Number(number) if key == "ErrorCode" => {
                        found.push(format!("{key}: {number}"));
                    }
                    other => error_texts(other, found),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| error_texts(item, found)),
        _ => {}
    }
}

fn request_for(step: &Step) -> anyhow::Result<(String, Request)> {
    match step {
        Step::Service { action, payload } => {
            if !READ_ONLY_ACTIONS.contains(&action.as_str()) {
                bail!("`{action}` is not on the list of read-only actions");
            }
            Ok((
                action.clone(),
                owa::service_request(action, payload.clone(), true),
            ))
        }
        Step::Get { get } => {
            if !get.starts_with('/') {
                bail!("`{get}` is not a path on the origin of the page");
            }
            Ok((get.clone(), Request::get(get.clone()).with_session()))
        }
        Step::Post { post, body } => {
            if !READ_ONLY_POSTS.contains(&post.as_str()) {
                bail!("`{post}` is not on the list of read-only queries");
            }
            Ok((
                post.clone(),
                Request::post_read(post.clone(), body.clone()).with_session(),
            ))
        }
    }
}

pub async fn run(options: Options) -> anyhow::Result<()> {
    let text = std::fs::read_to_string(&options.script)
        .with_context(|| format!("cannot read {}", options.script.display()))?;
    let steps: Vec<Step> = serde_json::from_str(&text).context("the script is not valid")?;
    // Refuse the whole script before anything is sent.
    let requests = steps
        .iter()
        .map(request_for)
        .collect::<anyhow::Result<Vec<_>>>()?;

    let mut config = EngineConfig::new(&options.profile_dir);
    config.kind = options.kind;
    config.browser_path = options.browser_path.clone();
    let live = LiveOptions {
        expect_session: true,
        ..LiveOptions::default()
    };
    let bridge = LiveBridge::new(engine::create(config), live);
    let outcome = async {
        if bridge.start().await? != SessionState::SignedIn {
            println!("Sign in to Microsoft 365 in the browser window that just opened.");
            bridge.sign_in(options.sign_in_timeout).await?;
        }
        for (name, request) in requests {
            println!("=== {name}");
            match bridge.send(request).await {
                Ok(response) => {
                    let mut errors = Vec::new();
                    error_texts(&response.body, &mut errors);
                    println!("status {}", response.status);
                    for error in errors.iter().filter(|error| !error.ends_with(": 0")) {
                        println!("  {error}");
                    }
                    println!("{}", serde_json::to_string_pretty(&shape(&response.body))?);
                }
                // Error texts are scrubbed of credentials by the bridge.
                Err(error @ BridgeError::Http { .. }) => println!("refused: {error}"),
                Err(error) => println!("failed: {error}"),
            }
        }
        anyhow::Ok(())
    }
    .await;
    if options.keep_browser {
        // Leaving without stopping the engine keeps the browser for the next run.
        outcome?;
        std::process::exit(0);
    }
    bridge.shutdown().await?;
    outcome
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn step(value: Value) -> Step {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn only_reading_actions_are_accepted() {
        assert!(request_for(&step(json!({"action": "FindItem", "payload": {}}))).is_ok());
        for action in [
            "CreateItem",
            "UpdateItem",
            "DeleteItem",
            "MoveItem",
            "SendItem",
            "ApplyConversationAction",
        ] {
            let refused = request_for(&step(json!({"action": action, "payload": {}})));
            assert!(refused.is_err(), "{action}");
        }
    }

    #[test]
    fn a_get_stays_on_the_origin_of_the_page_and_borrows_the_session() {
        let (_, request) = request_for(&step(json!({"get": "/api/beta/me"}))).unwrap();
        assert!(request.with_session && request.idempotent);
        assert!(request_for(&step(json!({"get": "https://example.com/"}))).is_err());
    }

    #[test]
    fn a_post_is_only_accepted_for_the_queries_that_read() {
        let query = json!({"post": "/searchservice/api/v2/query", "body": {}});
        let (_, request) = request_for(&step(query)).unwrap();
        assert!(request.with_session && request.idempotent);
        for path in [
            "/owa/service.svc",
            "/api/v2.0/me/sendmail",
            "https://example.com/",
        ] {
            assert!(
                request_for(&step(json!({"post": path, "body": {}}))).is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn error_texts_are_found_wherever_they_are() {
        let mut found = Vec::new();
        error_texts(
            &json!({"Body": {"ResponseMessages": {"Items": [{"ResponseClass": "Error", "MessageText": "The property is not valid.", "Subject": "secret"}]}}, "ErrorCode": 0}),
            &mut found,
        );
        assert_eq!(
            found,
            ["MessageText: The property is not valid.", "ErrorCode: 0"]
        );
    }
}

//! `rustlook-dev discover`: logs the shape of the API calls Outlook Web makes.
//!
//! The user signs in and uses Outlook Web in the visible window; every XHR, fetch and
//! WebSocket frame to a Microsoft host is written to a JSON Lines file as a shape: URL, method,
//! action, header names, and the structure of the payloads. Values never reach the disk:
//! credentials are redacted and everything else is replaced by its type (see `shape`).
//!
//! The network log is only ever enabled here, never in the app.

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Context;
use rustlook_bridge::cdp::CdpEvent;
use rustlook_bridge::engine::{self, EngineConfig, EngineKind};
use rustlook_bridge::page::Page;
use rustlook_bridge::request::is_allowed_url;
use rustlook_bridge::{LiveBridge, LiveOptions, SessionState};
use serde_json::{Map, Value, json};

use crate::shape::{header_names, shape_headers, shape_of_text, shape_url};

pub struct Options {
    pub kind: EngineKind,
    pub browser_path: Option<PathBuf>,
    pub profile_dir: PathBuf,
    pub output_dir: PathBuf,
    /// Stops after this long. Without it, runs until the window is closed or Ctrl-C.
    pub duration: Option<Duration>,
    pub sign_in_timeout: Duration,
    /// Reloads Outlook Web once the log is on, to capture its start-up calls.
    pub reload: bool,
    /// Starts the log without waiting for a session. Only calls to Outlook Web's own hosts
    /// are logged in any case; this exists to test the tool without an account.
    pub without_session: bool,
}

/// Resource types worth logging. Scripts, styles, images and fonts are not API calls.
const API_RESOURCE_TYPES: [&str; 5] = ["XHR", "Fetch", "EventSource", "WebSocket", "Other"];
/// Bodies larger than this are not fetched from the browser.
const MAX_BODY_BYTES: u64 = 8 * 1024 * 1024;
const MAX_FRAMES_PER_SOCKET: usize = 40;

struct Pending {
    started: Instant,
    record: Map<String, Value>,
    mime: String,
}

/// A request is known by its id within the page or within one of its workers.
type RequestKey = (Option<String>, String);

/// Runs `method` where the event came from: the page, or the worker session.
async fn call_where(
    page: &Page,
    session_id: Option<&str>,
    method: &str,
    params: Value,
) -> Result<Value, rustlook_bridge::BridgeError> {
    match session_id {
        Some(session_id) => {
            page.channel()
                .call_in_session(session_id, method, params)
                .await
        }
        None => page.channel().call(method, params).await,
    }
}

fn network_enable() -> Value {
    json!({"maxPostDataSize": 1024 * 1024})
}

/// Workers attach to the session automatically and do not wait for a debugger.
fn auto_attach() -> Value {
    json!({"autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true})
}

struct Log {
    file: std::fs::File,
    path: PathBuf,
    started: Instant,
    written: usize,
    calls: HashMap<String, usize>,
}

impl Log {
    fn create(directory: &PathBuf) -> anyhow::Result<Log> {
        std::fs::create_dir_all(directory)
            .with_context(|| format!("cannot create {}", directory.display()))?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or_default();
        let path = directory.join(format!("discover-{stamp}.jsonl"));
        let file = std::fs::File::create(&path)
            .with_context(|| format!("cannot create {}", path.display()))?;
        Ok(Log {
            file,
            path,
            started: Instant::now(),
            written: 0,
            calls: HashMap::new(),
        })
    }

    fn write(&mut self, mut record: Map<String, Value>, summary: String) -> anyhow::Result<()> {
        record.insert("t".into(), json!(self.started.elapsed().as_secs_f64()));
        writeln!(self.file, "{}", Value::Object(record))?;
        self.written += 1;
        *self.calls.entry(summary.clone()).or_default() += 1;
        println!("{:>7.1}s  {summary}", self.started.elapsed().as_secs_f64());
        Ok(())
    }
}

pub async fn run(options: Options) -> anyhow::Result<()> {
    let mut config = EngineConfig::new(&options.profile_dir);
    config.kind = options.kind;
    config.browser_path = options.browser_path.clone();
    let bridge = LiveBridge::new(engine::create(config), LiveOptions::default());
    let outcome = capture(&bridge, &options).await;
    let stopped = bridge.shutdown().await;
    outcome?;
    stopped.context("the engine did not stop")?;
    Ok(())
}

async fn capture(bridge: &LiveBridge, options: &Options) -> anyhow::Result<()> {
    let state = bridge.start().await?;
    if options.without_session {
        println!("Logging without waiting for a session.");
    } else if state != SessionState::SignedIn {
        println!("Sign in to Microsoft 365 in the browser window that just opened.");
        println!("Nothing is logged until Outlook Web is back.");
        bridge
            .sign_in(options.sign_in_timeout)
            .await
            .context("the sign-in did not finish")?;
    }
    println!("Logging the shape of Outlook Web's API calls.");
    let (page, mut events) = bridge.open_events().await?;
    page.channel()
        .call("Network.enable", network_enable())
        .await?;
    // Outlook Web makes most of its mail calls from a web worker: follow the workers too.
    page.channel()
        .call("Target.setAutoAttach", auto_attach())
        .await?;
    bridge.engine().show().await?;
    if options.reload {
        if state == SessionState::SignedIn || !options.without_session {
            page.channel().call("Page.reload", json!({})).await?;
        } else {
            // The page already left for the sign-in: load Outlook Web again to see its calls.
            page.channel()
                .call(
                    "Page.navigate",
                    json!({"url": rustlook_bridge::OWA_START_URL}),
                )
                .await?;
        }
    }
    let mut log = Log::create(&options.output_dir)?;
    println!("Use Outlook Web in the window. Close the window or press Ctrl-C to stop.");
    println!("Writing to {}", log.path.display());

    let deadline = options
        .duration
        .map(|duration| tokio::time::Instant::now() + duration);
    let mut pending: HashMap<RequestKey, Pending> = HashMap::new();
    let mut sockets: HashMap<RequestKey, (String, usize)> = HashMap::new();
    loop {
        let sleep = async {
            match deadline {
                Some(deadline) => tokio::time::sleep_until(deadline).await,
                None => std::future::pending().await,
            }
        };
        let event = tokio::select! {
            event = events.recv() => event,
            _ = sleep => None,
            _ = tokio::signal::ctrl_c() => None,
        };
        let Some(event) = event else { break };
        handle(&page, &event, &mut pending, &mut sockets, &mut log).await?;
    }
    log.file.flush()?;
    println!();
    println!("{} records in {}", log.written, log.path.display());
    let mut calls: Vec<(String, usize)> = log.calls.into_iter().collect();
    calls.sort();
    for (call, count) in calls {
        println!("{count:>5}  {call}");
    }
    Ok(())
}

fn text<'a>(value: &'a Value, pointer: &str) -> &'a str {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// The action of a call: the `Action` header of `service.svc`, else the `action` parameter.
fn action_of(headers: &Value, url: &Value) -> Option<String> {
    headers
        .as_object()
        .and_then(|headers| {
            headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("action"))
                .and_then(|(_, value)| value.as_str())
        })
        .or_else(|| url.pointer("/query/action").and_then(Value::as_str))
        .filter(|action| !action.starts_with('<'))
        .map(str::to_owned)
}

async fn handle(
    page: &Page,
    event: &CdpEvent,
    pending: &mut HashMap<RequestKey, Pending>,
    sockets: &mut HashMap<RequestKey, (String, usize)>,
    log: &mut Log,
) -> anyhow::Result<()> {
    let params = &event.params;
    let session = event.session_id.as_deref();
    let request_id = text(params, "/requestId").to_owned();
    let id: RequestKey = (event.session_id.clone(), request_id.clone());
    match event.method.as_str() {
        "Target.attachedToTarget" => {
            // A worker of the page (or of another worker): log its network too.
            let worker = text(params, "/sessionId");
            let kind = text(params, "/targetInfo/type");
            if !worker.is_empty() && kind.contains("worker") {
                let channel = page.channel();
                let _ = channel
                    .call_in_session(worker, "Network.enable", network_enable())
                    .await;
                let _ = channel
                    .call_in_session(worker, "Target.setAutoAttach", auto_attach())
                    .await;
                let _ = channel
                    .call_in_session(worker, "Runtime.runIfWaitingForDebugger", json!({}))
                    .await;
                println!(
                    "{:>7.1}s  following a {kind}",
                    log.started.elapsed().as_secs_f64()
                );
            }
        }
        "Network.requestWillBeSent" => {
            let url = text(params, "/request/url");
            let kind = text(params, "/type");
            if !is_allowed_url(url) || !API_RESOURCE_TYPES.contains(&kind) {
                tracing::debug!(
                    host = text(&shape_url(url), "/host"),
                    kind,
                    "not an API call of Outlook Web, skipped"
                );
                return Ok(());
            }
            let shaped_url = shape_url(url);
            let headers = params
                .pointer("/request/headers")
                .cloned()
                .unwrap_or_default();
            let mut record = Map::new();
            record.insert("kind".into(), json!("http"));
            record.insert(
                "context".into(),
                json!(if session.is_some() { "worker" } else { "page" }),
            );
            record.insert("resource".into(), json!(kind));
            record.insert("method".into(), json!(text(params, "/request/method")));
            if let Some(action) = action_of(&headers, &shaped_url) {
                record.insert("action".into(), json!(action));
            }
            record.insert("url".into(), shaped_url);
            record.insert("request_headers".into(), shape_headers(&headers));
            let body = match params.pointer("/request/postData").and_then(Value::as_str) {
                Some(body) => Some(body.to_owned()),
                None if params.pointer("/request/hasPostData") == Some(&json!(true)) => {
                    let asked = json!({"requestId": request_id});
                    call_where(page, session, "Network.getRequestPostData", asked)
                        .await
                        .ok()
                        .and_then(|answer| answer.get("postData")?.as_str().map(str::to_owned))
                }
                None => None,
            };
            if let Some(body) = body {
                record.insert("request_body".into(), shape_of_text(&body));
            }
            pending.insert(
                id,
                Pending {
                    started: Instant::now(),
                    record,
                    mime: String::new(),
                },
            );
        }
        "Network.responseReceived" => {
            if let Some(entry) = pending.get_mut(&id) {
                entry.mime = text(params, "/response/mimeType").to_owned();
                entry.record.insert(
                    "status".into(),
                    params
                        .pointer("/response/status")
                        .cloned()
                        .unwrap_or_default(),
                );
                entry.record.insert("mime".into(), json!(entry.mime));
                entry.record.insert(
                    "response_headers".into(),
                    header_names(params.pointer("/response/headers").unwrap_or(&Value::Null)),
                );
            }
        }
        "Network.loadingFinished" => {
            let Some(mut entry) = pending.remove(&id) else {
                return Ok(());
            };
            let size = params
                .pointer("/encodedDataLength")
                .and_then(Value::as_f64)
                .unwrap_or_default() as u64;
            entry.record.insert("bytes".into(), json!(size));
            // The start-up data comes as `application/x-javascript` although it is JSON.
            let textual = ["json", "text", "javascript"]
                .iter()
                .any(|kind| entry.mime.contains(kind));
            if textual && size <= MAX_BODY_BYTES {
                let asked = json!({"requestId": request_id});
                let body = call_where(page, session, "Network.getResponseBody", asked).await;
                if let Ok(body) = body
                    && body.get("base64Encoded") != Some(&json!(true))
                {
                    entry
                        .record
                        .insert("response_body".into(), shape_of_text(text(&body, "/body")));
                }
            }
            finish(entry, log)?;
        }
        "Network.loadingFailed" => {
            if let Some(mut entry) = pending.remove(&id) {
                entry
                    .record
                    .insert("failed".into(), json!(text(params, "/errorText")));
                finish(entry, log)?;
            }
        }
        "Network.webSocketCreated" => {
            let url = text(params, "/url");
            // wss:// is checked as https://: same hosts.
            let as_https = url.replacen("wss://", "https://", 1);
            if !is_allowed_url(&as_https) {
                return Ok(());
            }
            let shaped = shape_url(&as_https);
            let summary = format!("WS   {}{}", text(&shaped, "/host"), text(&shaped, "/path"));
            sockets.insert(id, (summary.clone(), 0));
            let mut record = Map::new();
            record.insert("kind".into(), json!("websocket"));
            record.insert("url".into(), shaped);
            log.write(record, summary)?;
        }
        "Network.webSocketFrameSent" | "Network.webSocketFrameReceived" => {
            let Some((summary, frames)) = sockets.get_mut(&id) else {
                return Ok(());
            };
            if *frames >= MAX_FRAMES_PER_SOCKET {
                return Ok(());
            }
            *frames += 1;
            let direction = if event.method.ends_with("Sent") {
                "sent"
            } else {
                "received"
            };
            // SignalR separates its JSON messages with the record separator.
            let payloads: Vec<Value> = text(params, "/response/payloadData")
                .split('\u{1e}')
                .filter(|part| !part.is_empty())
                .map(shape_of_text)
                .collect();
            let mut record = Map::new();
            record.insert("kind".into(), json!("websocket-frame"));
            record.insert("direction".into(), json!(direction));
            record.insert("payloads".into(), json!(payloads));
            let summary = format!("{summary} frame {direction}");
            log.write(record, summary)?;
        }
        _ => {}
    }
    Ok(())
}

fn finish(mut entry: Pending, log: &mut Log) -> anyhow::Result<()> {
    entry.record.insert(
        "ms".into(),
        json!(entry.started.elapsed().as_millis() as u64),
    );
    let record = &entry.record;
    let action = record
        .get("action")
        .and_then(Value::as_str)
        .map(|action| format!(" [{action}]"))
        .unwrap_or_default();
    let summary = format!(
        "{:<4} {}{}{} -> {}",
        record
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        text(&record["url"], "/host"),
        text(&record["url"], "/path"),
        action,
        record
            .get("status")
            .map(Value::to_string)
            .or_else(|| record.get("failed").map(Value::to_string))
            .unwrap_or_else(|| "?".into()),
    );
    log.write(entry.record, summary)
}

#[cfg(test)]
mod tests {
    use rustlook_bridge::cdp::CdpChannel;

    use super::*;

    /// A page whose DevTools answer `Network.getResponseBody` with `body`.
    async fn page_answering(body: &'static str) -> Page {
        let mut endpoints = CdpChannel::endpoints(false);
        tokio::spawn(async move {
            while let Some(command) = endpoints.commands.recv().await {
                let answer = match command.method.as_str() {
                    "Network.getResponseBody" => json!({"body": body, "base64Encoded": false}),
                    "Network.getRequestPostData" => json!({"postData": "{\"late\": \"body\"}"}),
                    _ => json!({"result": {}}),
                };
                command.respond(Ok(answer));
            }
        });
        Page::attach(endpoints.channel).await.unwrap()
    }

    fn event(method: &str, params: Value) -> CdpEvent {
        CdpEvent::new(method, params)
    }

    async fn replay(page: &Page, events: Vec<CdpEvent>) -> (Vec<Value>, String) {
        let directory = tempfile::tempdir().unwrap();
        let mut log = Log::create(&directory.path().to_path_buf()).unwrap();
        let mut pending = HashMap::new();
        let mut sockets = HashMap::new();
        for event in &events {
            handle(page, event, &mut pending, &mut sockets, &mut log)
                .await
                .unwrap();
        }
        log.file.flush().unwrap();
        let raw = std::fs::read_to_string(&log.path).unwrap();
        let records = raw
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        (records, raw)
    }

    const ANSWER: &str = r#"{"Body":{"ResponseMessages":{"Items":[{"__type":"FindItemResponseMessage:#Exchange","ResponseClass":"Success","RootFolder":{"Items":[{"Subject":"Salary of Ada","From":{"Mailbox":{"EmailAddress":"ada@example.com"}}}]}}]}}}"#;

    #[tokio::test]
    async fn a_call_is_logged_as_shapes_without_values_or_credentials() {
        let page = page_answering(ANSWER).await;
        let (records, raw) = replay(
            &page,
            vec![
                event(
                    "Network.requestWillBeSent",
                    json!({
                        "requestId": "1",
                        "type": "Fetch",
                        "request": {
                            "url": "https://outlook.cloud.microsoft/owa/service.svc?action=FindItem&app=Mail&n=7",
                            "method": "POST",
                            "headers": {
                                "Action": "FindItem",
                                "Authorization": "Bearer abc.def.ghi",
                                "X-AnchorMailbox": "PUID:1@2",
                                "Content-Type": "application/json; charset=utf-8",
                            },
                            "postData": "{\"__type\":\"FindItemJsonRequest:#Exchange\",\"Body\":{\"Traversal\":\"Shallow\",\"QueryString\":\"salary ada\"}}",
                        }
                    }),
                ),
                event(
                    "Network.responseReceived",
                    json!({
                        "requestId": "1",
                        "response": {
                            "status": 200,
                            "mimeType": "application/json",
                            "headers": {"Set-Cookie": "session=secret", "Content-Type": "application/json"},
                        }
                    }),
                ),
                event(
                    "Network.loadingFinished",
                    json!({"requestId": "1", "encodedDataLength": 512}),
                ),
            ],
        )
        .await;
        assert_eq!(records.len(), 1);
        let record = &records[0];
        assert_eq!(record["kind"], "http");
        assert_eq!(record["method"], "POST");
        assert_eq!(record["action"], "FindItem");
        assert_eq!(record["status"], 200);
        assert_eq!(record["url"]["path"], "/owa/service.svc");
        assert_eq!(record["request_headers"]["authorization"], "[REDACTED]");
        assert_eq!(record["request_headers"]["x-anchormailbox"], "[REDACTED]");
        assert_eq!(
            record["request_body"]["__type"],
            "FindItemJsonRequest:#Exchange"
        );
        assert_eq!(record["request_body"]["Body"]["Traversal"], "Shallow");
        assert_eq!(
            record["response_headers"],
            json!(["content-type", "set-cookie"])
        );
        assert_eq!(
            record["response_body"]["Body"]["ResponseMessages"]["Items"]["of"]["__type"],
            "FindItemResponseMessage:#Exchange"
        );
        for leaked in [
            "abc.def.ghi",
            "PUID",
            "session=secret",
            "Salary",
            "salary",
            "ada",
        ] {
            assert!(!raw.contains(leaked), "{leaked} leaked in {raw}");
        }
    }

    #[tokio::test]
    async fn calls_made_by_a_worker_are_logged_with_their_own_request_ids() {
        let page = page_answering(ANSWER).await;
        let in_worker = |method: &str, params: Value| CdpEvent {
            session_id: Some("W1".into()),
            ..event(method, params)
        };
        let request = json!({
            "requestId": "1",
            "type": "Fetch",
            "request": {
                "url": "https://outlook.cloud.microsoft/owa/service.svc?action=FindConversation",
                "method": "POST",
                "headers": {"Action": "FindConversation"},
            }
        });
        let (records, _) = replay(
            &page,
            vec![
                event(
                    "Target.attachedToTarget",
                    json!({"sessionId": "W1", "targetInfo": {"type": "worker", "url": "blob:x"}}),
                ),
                // The same request id in the page and in the worker: two different calls.
                event("Network.requestWillBeSent", request.clone()),
                in_worker("Network.requestWillBeSent", request),
                in_worker(
                    "Network.responseReceived",
                    json!({"requestId": "1", "response": {"status": 200, "mimeType": "application/x-javascript", "headers": {}}}),
                ),
                in_worker(
                    "Network.loadingFinished",
                    json!({"requestId": "1", "encodedDataLength": 10}),
                ),
            ],
        )
        .await;
        assert_eq!(records.len(), 1, "only the worker's call finished");
        assert_eq!(records[0]["context"], "worker");
        assert_eq!(records[0]["action"], "FindConversation");
        assert!(
            records[0]["response_body"].is_object(),
            "a JavaScript mime type is read as JSON"
        );
    }

    #[tokio::test]
    async fn scripts_and_foreign_hosts_are_not_logged() {
        let page = page_answering("{}").await;
        let request = |id: &str, kind: &str, url: &str| {
            event(
                "Network.requestWillBeSent",
                json!({"requestId": id, "type": kind, "request": {"url": url, "method": "GET", "headers": {}}}),
            )
        };
        let finished = |id: &str| {
            event(
                "Network.loadingFinished",
                json!({"requestId": id, "encodedDataLength": 1}),
            )
        };
        let (records, _) = replay(
            &page,
            vec![
                request("1", "Script", "https://outlook.cloud.microsoft/mail/app.js"),
                request(
                    "2",
                    "XHR",
                    "https://login.microsoftonline.com/common/oauth2/v2.0/token",
                ),
                request(
                    "3",
                    "XHR",
                    "https://browser.events.data.microsoft.com/OneCollector/1.0/",
                ),
                finished("1"),
                finished("2"),
                finished("3"),
            ],
        )
        .await;
        assert!(records.is_empty(), "{records:?}");
    }

    #[tokio::test]
    async fn a_post_body_the_event_left_out_is_fetched_and_a_failure_is_logged() {
        let page = page_answering("{}").await;
        let (records, _) = replay(
            &page,
            vec![
                event(
                    "Network.requestWillBeSent",
                    json!({"requestId": "1", "type": "XHR", "request": {
                        "url": "https://outlook.office.com/owa/service.svc?action=CreateItem",
                        "method": "POST", "headers": {}, "hasPostData": true,
                    }}),
                ),
                event(
                    "Network.loadingFailed",
                    json!({"requestId": "1", "errorText": "net::ERR_INTERNET_DISCONNECTED"}),
                ),
            ],
        )
        .await;
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["request_body"], json!({"late": "<string:4>"}));
        assert_eq!(records[0]["failed"], "net::ERR_INTERNET_DISCONNECTED");
        assert_eq!(records[0]["action"], "CreateItem");
    }

    #[tokio::test]
    async fn websocket_frames_are_logged_as_shapes() {
        let page = page_answering("{}").await;
        let (records, raw) = replay(
            &page,
            vec![
                event(
                    "Network.webSocketCreated",
                    json!({"requestId": "9", "url": "wss://outlook.office.com/notificationchannel/hub?access_token=SECRET"}),
                ),
                event(
                    "Network.webSocketFrameReceived",
                    json!({"requestId": "9", "response": {"opcode": 1, "payloadData": "{\"type\":1,\"target\":\"NewMail\",\"arguments\":[{\"Subject\":\"Hi Ada\"}]}\u{1e}{\"type\":6}\u{1e}"}}),
                ),
                event(
                    "Network.webSocketFrameReceived",
                    json!({"requestId": "unknown", "response": {"payloadData": "{}"}}),
                ),
            ],
        )
        .await;
        assert_eq!(records.len(), 2);
        assert_eq!(records[0]["kind"], "websocket");
        assert_eq!(records[0]["url"]["path"], "/notificationchannel/hub");
        assert_eq!(records[1]["direction"], "received");
        assert_eq!(records[1]["payloads"].as_array().unwrap().len(), 2);
        assert!(!raw.contains("SECRET") && !raw.contains("Hi Ada"), "{raw}");
    }

    #[test]
    fn the_action_comes_from_the_header_then_the_query() {
        let url = shape_url("https://outlook.office.com/owa/service.svc?action=FindItem&app=Mail");
        assert_eq!(
            action_of(&json!({"Action": "GetItem"}), &url).as_deref(),
            Some("GetItem")
        );
        assert_eq!(action_of(&json!({}), &url).as_deref(), Some("FindItem"));
        let plain = shape_url("https://outlook.office.com/search/api/v2/query");
        assert_eq!(action_of(&json!({}), &plain), None);
    }

    #[test]
    fn a_free_text_action_parameter_is_not_an_action() {
        let url = shape_url("https://outlook.office.com/x?action=hello%20ada%40example.com");
        assert_eq!(action_of(&json!({}), &url), None);
    }
}

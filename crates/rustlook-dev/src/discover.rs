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
    wanted: bool,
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
    if bridge.start().await? != SessionState::SignedIn {
        println!("Sign in to Microsoft 365 in the browser window that just opened.");
        println!("Nothing is logged until Outlook Web is back.");
        bridge
            .sign_in(options.sign_in_timeout)
            .await
            .context("the sign-in did not finish")?;
    }
    println!("Signed in. Logging the shape of Outlook Web's API calls.");
    let (page, mut events) = bridge.open_events().await?;
    page.channel()
        .call("Network.enable", json!({"maxPostDataSize": 1024 * 1024}))
        .await?;
    bridge.engine().show().await?;
    if options.reload {
        page.channel().call("Page.reload", json!({})).await?;
    }
    let mut log = Log::create(&options.output_dir)?;
    println!("Use Outlook Web in the window. Close the window or press Ctrl-C to stop.");
    println!("Writing to {}", log.path.display());

    let deadline = options
        .duration
        .map(|duration| tokio::time::Instant::now() + duration);
    let mut pending: HashMap<String, Pending> = HashMap::new();
    let mut sockets: HashMap<String, (String, usize)> = HashMap::new();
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
    pending: &mut HashMap<String, Pending>,
    sockets: &mut HashMap<String, (String, usize)>,
    log: &mut Log,
) -> anyhow::Result<()> {
    let params = &event.params;
    let id = text(params, "/requestId").to_owned();
    match event.method.as_str() {
        "Network.requestWillBeSent" => {
            let url = text(params, "/request/url");
            let kind = text(params, "/type");
            if !is_allowed_url(url) || !API_RESOURCE_TYPES.contains(&kind) {
                return Ok(());
            }
            let shaped_url = shape_url(url);
            let headers = params
                .pointer("/request/headers")
                .cloned()
                .unwrap_or_default();
            let mut record = Map::new();
            record.insert("kind".into(), json!("http"));
            record.insert("resource".into(), json!(kind));
            record.insert("method".into(), json!(text(params, "/request/method")));
            if let Some(action) = action_of(&headers, &shaped_url) {
                record.insert("action".into(), json!(action));
            }
            record.insert("url".into(), shaped_url);
            record.insert("request_headers".into(), shape_headers(&headers));
            let body = match params.pointer("/request/postData").and_then(Value::as_str) {
                Some(body) => Some(body.to_owned()),
                None if params.pointer("/request/hasPostData") == Some(&json!(true)) => page
                    .channel()
                    .call("Network.getRequestPostData", json!({"requestId": id}))
                    .await
                    .ok()
                    .and_then(|answer| answer.get("postData")?.as_str().map(str::to_owned)),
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
                    wanted: true,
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
            let textual = entry.mime.contains("json") || entry.mime.contains("text");
            if entry.wanted && textual && size <= MAX_BODY_BYTES {
                let body = page
                    .channel()
                    .call("Network.getResponseBody", json!({"requestId": id}))
                    .await;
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
    use super::*;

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
